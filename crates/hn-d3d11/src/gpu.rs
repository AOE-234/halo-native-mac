//! One Metal 4 queue and what is being recorded for it. No game knowledge here, and no way to compile anything.
//!
//! Metal 4 keeps nothing alive and orders nothing by itself. So: everything the GPU may touch is in one residency set,
//! everything the game lets go of waits until the GPU has passed the last submission that could use it, and views share their resource’s
//! history of reads and writes. Only conflicting stages wait for each other.
use crate::{Res, com::locked, say};
use block2::RcBlock;
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_metal::*;
use std::io::Write as _;
use std::{
    cell::Cell,
    collections::VecDeque,
    ptr::NonNull,
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};

pub(crate) type Device = Retained<Obj<dyn MTLDevice>>;
pub(crate) type MetalBuffer = Retained<Obj<dyn MTLBuffer>>;
pub(crate) type MetalTexture = Retained<Obj<dyn MTLTexture>>;
pub(crate) type Event = Retained<Obj<dyn MTLSharedEvent>>;
type Commands = Retained<Obj<dyn MTL4CommandBuffer>>;
type Allocator = Retained<Obj<dyn MTL4CommandAllocator>>;
type Feedback = RcBlock<dyn Fn(NonNull<Obj<dyn MTL4CommitFeedback>>)>;
/// What the GPU did: submission, first and last moment in seconds. In the order Metal tells it.
pub(crate) type Times = Arc<Mutex<Vec<(u64, f64, f64)>>>;
pub(crate) type RenderEncoder = Retained<Obj<dyn MTL4RenderCommandEncoder>>;
pub(crate) type ComputeEncoder = Retained<Obj<dyn MTL4ComputeCommandEncoder>>;
pub(crate) type Table = Retained<Obj<dyn MTL4ArgumentTable>>;

/// Where a converted vertex shader finds its vertex buffers, and every shader its constants and the rest.
pub(crate) const AT_VERTICES: usize = 16;
pub(crate) const AT_CONSTANTS: usize = 29;
pub(crate) const AT_RESOURCES: usize = 30;

/// Direct3D's largest constant buffer.
pub(crate) const LARGEST_CONSTANTS: usize = 65536;

/// Something the GPU may still be using although the game has let go of it.
pub(crate) enum Trash {
    Buffer(MetalBuffer),
    Texture(MetalTexture),
    Depth(Retained<Obj<dyn MTLDepthStencilState>>),
}
// SAFETY: only held here until it is dropped, with the device locked.
unsafe impl Send for Trash {}

/// What was let go of since the last submission. Objects can end on any thread, so this has a lock of its own.
#[derive(Clone, Default)]
pub(crate) struct Retire(Arc<Mutex<Vec<Trash>>>);
impl Retire {
    pub fn push(&self, t: Trash) {
        locked(&self.0).push(t);
    }
}

/// The first error the GPU reported. It ends the program at the next submission or wait.
static BROKEN: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn broken() -> Res<()> {
    match &*locked(&BROKEN) {
        Some(e) => Err(format!("GPU error: {e}")),
        None => Ok(()),
    }
}

/// Time spent recording and handing over since the last picture, in [`ticks`].
pub(crate) static ENCODING: AtomicU64 = AtomicU64::new(0);

/// The processor's own counter. `Instant` costs 12 ns and this a third of one, twice for each of thousands of draws.
#[inline(always)]
pub(crate) fn ticks() -> u64 {
    let t: u64;
    // SAFETY: reads a counter that every program may read, and changes nothing.
    unsafe {
        std::arch::asm!("mrs {}, cntvct_el0", out(reg) t, options(nomem, nostack, preserves_flags))
    };
    t
}
pub(crate) fn duration(ticks: u64) -> Duration {
    let a_second: u64;
    // SAFETY: as above: how often the counter counts in a second.
    unsafe {
        std::arch::asm!("mrs {}, cntfrq_el0", out(reg) a_second, options(nomem, nostack, preserves_flags))
    };
    let nanos = u128::from(ticks) * 1_000_000_000 / u128::from(a_second.max(1));
    Duration::from_nanos(nanos as u64)
}

/// Waits until the GPU has finished submission `serial`. Callers outside this file do it without the device locked and
/// without the turn; `commit` below waits with the device locked, when uploads have run far ahead or before a large
/// change of GPU memory.
pub(crate) fn wait(event: &Obj<dyn MTLSharedEvent>, serial: u64) -> Res<()> {
    if event.signaledValue() < serial && !event.waitUntilSignaledValue_timeoutMS(serial, 20_000) {
        broken()?;
        return Err("the GPU gave no answer in 20 s".into());
    }
    broken()
}

/// All views, including typed buffers and texture copies, share one history on
/// the underlying resource. A read after a write needs visibility. A write
/// after outstanding reads needs execution order even when there is no writer.
#[derive(Default)]
pub(crate) struct Hazard(Cell<History>);
#[derive(Clone, Copy, Default)]
struct History {
    writer: Option<(u64, MTLStages)>,
    // A vertex shader may read a different mip of an attachment in the same pass.
    prior_writer: usize,
    readers: usize,
    local_reads: usize,
    read_pass: u64,
    visible: usize,
}
#[derive(Default, Debug, PartialEq)]
struct Dependency {
    queue: usize,
    local: usize,
    flush: bool,
}
impl Hazard {
    #[cfg(test)]
    fn access(&self, pass: u64, stage: MTLStages, write: bool, render: bool) -> Dependency {
        self.after(0, pass, stage, write, render)
    }
    fn after(
        &self,
        done: u64,
        pass: u64,
        stage: MTLStages,
        write: bool,
        render: bool,
    ) -> Dependency {
        let mut h = self.0.get();
        // A write always clears local_reads. A repeated read by this stage in the
        // same encoder therefore already has visibility and is tracked for later writes.
        if !write && h.read_pass == pass && pass > done && h.local_reads & stage.0 == stage.0 {
            return Dependency::default();
        }
        if h.read_pass <= done {
            h = History::default();
        }
        if h.writer.is_some_and(|(p, _)| p <= done) {
            h.writer = None;
        }
        let mut d = Dependency::default();
        if h.read_pass != pass {
            h.readers |= h.local_reads;
            h.local_reads = 0;
            h.read_pass = pass;
            h.visible = 0;
            h.prior_writer = 0;
        }
        if let Some((producer, from)) = h.writer
            && (write || h.visible & stage.0 != stage.0)
        {
            if producer != pass {
                d.queue |= from.0;
            } else if !render {
                d.local |= from.0;
            } else if stage != from {
                d.queue |= h.prior_writer;
            }
            d.flush = d.queue | d.local != 0;
            h.visible |= stage.0;
        }
        if write {
            let prior_writer = h.prior_writer | d.queue;
            d.queue |= h.readers;
            if !render {
                d.local |= h.local_reads;
            }
            h = History {
                writer: Some((pass, stage)),
                prior_writer,
                read_pass: pass,
                ..History::default()
            };
        } else {
            h.local_reads |= stage.0;
        }
        self.0.set(h);
        d
    }
}

pub(crate) enum Pass {
    None,
    Render(RenderEncoder),
    Compute(ComputeEncoder),
}

const CHUNK: usize = 8 << 20;

/// From here on a change of the residency set waits until the GPU is idle: allocations, or bytes. A map that has loaded
/// brings 10,000 allocations and 900 MB at once; play changes a few at a time, and those need no wait.
const MANY_CHANGES: usize = 256;
const LARGE_CHANGE: usize = 64 << 20;

/// A piece of memory both sides see, good for one submission.
#[derive(Clone)]
pub(crate) struct Slice {
    pub buffer: MetalBuffer,
    pub offset: usize,
    pub at: NonNull<u8>,
    pub gpu: u64,
    pub len: usize,
}
/// The same without a hold on the buffer, for what is only named by its address. Most memory is given out like this,
/// several times for each draw.
#[derive(Clone, Copy)]
pub(crate) struct Bytes {
    pub at: NonNull<u8>,
    pub gpu: u64,
    pub len: usize,
}
impl Bytes {
    #[inline]
    pub fn fill(&self, at: usize, from: &[u8]) {
        assert!(at + from.len() <= self.len, "a write past a slice");
        // SAFETY: inside the slice, which nothing else uses before it is handed to the GPU.
        unsafe {
            self.at
                .add(at)
                .as_ptr()
                .copy_from_nonoverlapping(from.as_ptr(), from.len())
        }
    }
    #[inline]
    pub fn zero(&self, at: usize) {
        assert!(at <= self.len);
        if at < self.len {
            // SAFETY: as above.
            unsafe { self.at.add(at).as_ptr().write_bytes(0, self.len - at) }
        }
    }
}
impl Slice {
    fn bytes(&self) -> Bytes {
        Bytes {
            at: self.at,
            gpu: self.gpu,
            len: self.len,
        }
    }
    pub fn fill(&self, at: usize, from: &[u8]) {
        self.bytes().fill(at, from);
    }
    pub fn zero(&self, at: usize) {
        self.bytes().zero(at);
    }
}

/// Memory that is given out piece by piece.
struct Chunk {
    buffer: MetalBuffer,
    used: usize,
    // Asking Metal costs more than the piece itself.
    at: NonNull<u8>,
    gpu: u64,
}
impl Chunk {
    fn new(buffer: MetalBuffer) -> Self {
        Self {
            at: buffer.contents().cast(),
            gpu: buffer.gpuAddress(),
            buffer,
            used: 0,
        }
    }
}

/// The game must see addresses from its own allocator. Metal wraps these
/// pages, never the reverse. The pool holds the last reference for device life.
const MAP_PAGE: usize = 256 << 10;
struct GamePage {
    buffer: MetalBuffer,
    block: crate::com::Block,
    base: u64,
    last: AtomicU64,
}
// SAFETY: the pool is mutated only under the device lock. A page remains
// pinned by every live slice, and the GPU only reads published bytes.
unsafe impl Send for GamePage {}
unsafe impl Sync for GamePage {}

pub(crate) struct MappedSlice {
    page: Arc<GamePage>,
    offset: usize,
    len: usize,
}
impl MappedSlice {
    pub fn at(&self) -> NonNull<u8> {
        // SAFETY: allocated within this page by discard().
        unsafe { self.page.block.at.add(self.offset) }
    }
    pub fn address(&self, serial: u64) -> u64 {
        self.page
            .last
            .store(serial, std::sync::atomic::Ordering::Relaxed);
        self.page.base + self.offset as u64
    }
    pub fn source(&self, serial: u64, from: usize) -> (MetalBuffer, usize) {
        self.address(serial);
        (self.page.buffer.clone(), self.offset + from)
    }
    /// SAFETY: only between Unmap and the next Map, with the device locked.
    pub unsafe fn bytes(&self) -> &[u8] {
        // SAFETY: retained allocation, caller guarantees the game cannot write.
        unsafe { std::slice::from_raw_parts(self.at().as_ptr(), self.len) }
    }
}

/// Metal consumes the handler registration on each commit. Retain the block
/// and register it again before reusing the options. The event can
/// advance before Metal invokes the block, so reuse requires a separate ticket.
struct FeedbackSlot {
    feedback: Feedback,
    options: Retained<MTL4CommitOptions>,
    ticket: Arc<AtomicU64>,
}
impl FeedbackSlot {
    fn new(times: Option<Times>) -> Self {
        let ticket = Arc::new(AtomicU64::new(0));
        let active = ticket.clone();
        let feedback: Feedback = RcBlock::new(move |f: NonNull<Obj<dyn MTL4CommitFeedback>>| {
            // SAFETY: Metal passes a live object for the length of this call.
            let f = unsafe { f.as_ref() };
            if let Some(e) = f.error() {
                locked(&BROKEN).get_or_insert(say(&e));
            }
            if let Some(times) = &times {
                let serial = active.load(std::sync::atomic::Ordering::Acquire);
                locked(times).push((serial, f.GPUStartTime(), f.GPUEndTime()));
            }
            active.store(0, std::sync::atomic::Ordering::Release);
        });
        let options = MTL4CommitOptions::new();
        Self {
            ticket,
            options,
            feedback,
        }
    }
}

pub(crate) struct Gpu {
    feedback: Vec<FeedbackSlot>,
    pages: Vec<Arc<GamePage>>,
    map_used: usize,
    pub device: Device,
    queue: Retained<Obj<dyn MTL4CommandQueue>>,
    residency: Retained<Obj<dyn MTLResidencySet>>,
    pub retire: Retire,
    changed: bool,
    removed: usize,
    /// New memory owners, and total bytes of residency churn, including removals.
    changes: (usize, usize),
    /// How often such a change had to wait for the GPU.
    pub settled: u64,
    pub event: Event,
    pub times: Times,
    /// The submission being recorded. The event has this value once the GPU has finished it.
    pub serial: u64,
    commands: Option<(Commands, Allocator)>,
    allocators: VecDeque<(u64, Allocator, Commands)>,
    pass_number: u64,
    waited: [usize; 4],
    pub pass: Pass,
    pub rebound: bool,
    /// Counts the times that something could be recorded.
    pub recorded: u64,
    chunk: Option<Chunk>,
    /// Chunks the GPU may still read, by last submission, and those that are free again.
    full: VecDeque<(u64, MetalBuffer)>,
    empty: Vec<MetalBuffer>,
    trash: VecDeque<(u64, Vec<Trash>)>,
    /// Bytes given out for this submission.
    given: usize,
    in_flight: VecDeque<(u64, usize, u64)>,
    finished_pass: u64,
    /// Argument tables for vertex, pixel and compute shaders. Metal reads them when a draw is recorded.
    pub tables: [Table; 3],
    /// Stands in for a buffer the game has not bound: zeros.
    nothing: MetalBuffer,
    pub nothing_at: u64,
    /// Only kept alive.
    _no_sampler: Retained<Obj<dyn MTLSamplerState>>,
    pub no_sampler_id: u64,
}
// SAFETY: it lives inside the device's lock, and Metal's objects may be used from any thread, one at a time.
unsafe impl Send for Gpu {}

fn new_buffer(device: &Device, len: usize) -> Res<MetalBuffer> {
    device
        .newBufferWithLength_options(len, MTLResourceOptions::StorageModeShared)
        .ok_or_else(|| format!("no buffer of {len} bytes"))
}

impl Gpu {
    pub fn new(device: Device) -> Res<Self> {
        let queue = device.newMTL4CommandQueue().ok_or("no Metal 4 queue")?;
        let residency = device
            .newResidencySetWithDescriptor_error(&MTLResidencySetDescriptor::new())
            .map_err(|e| say(&e))?;
        queue.addResidencySet(&residency);
        let event = device.newSharedEvent().ok_or("no shared event")?;
        let table = || {
            let d = MTL4ArgumentTableDescriptor::new();
            d.setMaxBufferBindCount(31);
            d.setInitializeBindings(true);
            device
                .newArgumentTableWithDescriptor_error(&d)
                .map_err(|e| say(&e))
        };
        let tables = [table()?, table()?, table()?];
        // A new buffer from Metal is all zeros.
        let nothing = new_buffer(&device, LARGEST_CONSTANTS)?;
        let d = MTLSamplerDescriptor::new();
        d.setSupportArgumentBuffers(true);
        let no_sampler = device
            .newSamplerStateWithDescriptor(&d)
            .ok_or("no sampler")?;
        let mut gpu = Self {
            feedback: Vec::new(),
            pages: Vec::new(),
            map_used: MAP_PAGE,
            device,
            queue,
            residency,
            retire: Retire::default(),
            changed: false,
            removed: 0,
            changes: (0, 0),
            settled: 0,
            event,
            times: Times::default(),
            serial: 1,
            commands: None,
            allocators: VecDeque::new(),
            pass_number: 0,
            waited: [0; 4],
            pass: Pass::None,
            rebound: false,
            recorded: 0,
            chunk: None,
            full: VecDeque::new(),
            empty: vec![],
            trash: VecDeque::new(),
            given: 0,
            in_flight: VecDeque::new(),
            finished_pass: 0,
            tables,
            nothing_at: nothing.gpuAddress(),
            nothing,
            no_sampler_id: no_sampler.gpuResourceID().to_raw(),
            _no_sampler: no_sampler,
        };
        gpu.keep(Obj::from_ref(&*gpu.nothing.clone()));
        Ok(gpu)
    }

    /// Metal 4 has to be told about everything the GPU will touch.
    pub fn keep(&mut self, what: &Obj<dyn MTLAllocation>) {
        self.keep_view(what);
        self.changes.0 += 1;
        self.changes.1 += what.allocatedSize();
    }

    pub fn keep_view(&mut self, what: &Obj<dyn MTLAllocation>) {
        self.residency.addAllocation(what);
        self.changed = true;
    }

    /// Whether [`keep`](Self::keep) was called for it and nobody has let go of it. A write to anything else makes the GPU
    /// start over, which macOS hides four times out of five.
    pub fn may_touch(&self, what: &Obj<dyn MTLAllocation>) -> bool {
        self.residency.containsAllocation(what)
    }

    /// Game-addressable pages. Metal owns the block until its final reference goes
    /// away, including the residency set and pending submissions after Release.
    pub fn staging(&mut self, len: usize) -> Res<MetalBuffer> {
        let block = crate::com::Block::pages(len)?;
        let (at, size) = (block.at.cast(), block.len);
        let free = RcBlock::new(move |_: NonNull<std::ffi::c_void>, _: usize| {
            // The copied block's capture drops with the callback, even on creation failure.
            let _keep = &block;
        });
        // SAFETY: dedicated whole pages, retained above. The game allocator is thread-safe.
        let b = unsafe {
            self.device
                .newBufferWithBytesNoCopy_length_options_deallocator(
                    at,
                    size,
                    MTLResourceOptions::StorageModeShared,
                    Some(&free),
                )
        }
        .ok_or("no staging buffer")?;
        self.keep(Obj::from_ref(&*b));
        Ok(b)
    }

    /// A buffer that stays until it is let go of. All zeros.
    pub fn buffer(&mut self, len: usize) -> Res<MetalBuffer> {
        let b = new_buffer(&self.device, len.max(16))?;
        self.keep(Obj::from_ref(&*b));
        Ok(b)
    }

    /// Slot reuse waits on the GPU, after the current picture was handed
    /// over and before any submission that can overwrite the next slot.
    pub fn order_picture(&self, ready: &Event, number: u64, reuse: Option<(Event, u64)>) {
        self.queue
            .signalEvent_value(Obj::from_ref(&**ready), number);
        if let Some((copied, value)) = reuse {
            self.queue
                .waitForEvent_value(Obj::from_ref(&*copied), value);
        }
    }

    pub fn done(&self) -> u64 {
        self.event.signaledValue()
    }

    /// Whether everything that was handed over is finished.
    pub fn is_idle(&self) -> bool {
        self.done() + 1 >= self.serial
    }

    fn commands(&mut self) -> Res<&Commands> {
        if self.commands.is_none() {
            let (allocator, c) = match self.allocators.front() {
                Some((serial, ..)) if *serial <= self.done() => {
                    let (_, a, c) = self.allocators.pop_front().expect("just seen");
                    a.reset();
                    (a, c)
                }
                _ => (
                    self.device
                        .newCommandAllocator()
                        .ok_or("no command allocator")?,
                    self.device.newCommandBuffer().ok_or("no command buffer")?,
                ),
            };
            c.beginCommandBufferWithAllocator(&allocator);
            self.commands = Some((c, allocator));
        }
        Ok(&self.commands.as_ref().expect("just made").0)
    }

    pub fn is_recording(&self) -> bool {
        self.commands.is_some()
    }

    pub fn end_pass(&mut self) {
        match std::mem::replace(&mut self.pass, Pass::None) {
            Pass::None => {}
            Pass::Render(e) => e.endEncoding(),
            Pass::Compute(e) => e.endEncoding(),
        }
    }

    pub fn render(&self) -> &RenderEncoder {
        let Pass::Render(e) = &self.pass else {
            unreachable!("no render encoder")
        };
        e
    }
    fn new_pass(&mut self) {
        self.end_pass();
        self.recorded += 1;
        self.pass_number += 1;
        self.waited = [0; 4];
    }

    pub fn begin_render(&mut self, d: &MTL4RenderPassDescriptor) -> Res<()> {
        self.new_pass();
        let e = self
            .commands()?
            .renderCommandEncoderWithDescriptor(d)
            .ok_or("no render encoder")?;
        self.pass = Pass::Render(e);
        Ok(())
    }

    pub fn compute(&mut self) -> Res<ComputeEncoder> {
        self.recorded += 1;
        if let Pass::Compute(e) = &self.pass {
            return Ok(e.clone());
        }
        self.new_pass();
        let e = objc2::rc::autoreleasepool(|_| {
            self.commands()?
                .computeCommandEncoder()
                .ok_or_else(|| String::from("no compute encoder"))
        })?;
        self.pass = Pass::Compute(e.clone());
        Ok(e)
    }

    /// Queue barriers cover earlier encoders only. Reuse a device-visible
    /// wait in this encoder, but never across two commands of the same encoder.
    #[inline]
    pub fn access(&mut self, resource: &Hazard, stage: MTLStages, write: bool) {
        let render = matches!(self.pass, Pass::Render(_));
        let dep = resource.after(self.finished_pass, self.pass_number, stage, write, render);
        let visibility = if dep.flush {
            MTL4VisibilityOptions::Device
        } else {
            MTL4VisibilityOptions::None
        };
        if dep.queue != 0 {
            let slot = match stage {
                MTLStages::Vertex => 0,
                MTLStages::Fragment => 1,
                MTLStages::Blit => 2,
                MTLStages::Dispatch => 3,
                _ => unreachable!("one consumer stage"),
            };
            let from = dep.queue & !self.waited[slot];
            if from != 0 {
                let e: &Obj<dyn MTL4CommandEncoder> = match &self.pass {
                    Pass::Render(e) => Obj::from_ref(&**e),
                    Pass::Compute(e) => Obj::from_ref(&**e),
                    Pass::None => unreachable!("resource outside an encoder"),
                };
                e.barrierAfterQueueStages_beforeStages_visibilityOptions(
                    MTLStages(from),
                    stage,
                    visibility,
                );
                if dep.flush {
                    self.waited[slot] |= from;
                }
            }
        }
        if dep.local != 0
            && let Pass::Compute(e) = &self.pass
        {
            e.barrierAfterEncoderStages_beforeEncoderStages_visibilityOptions(
                MTLStages(dep.local),
                stage,
                visibility,
            );
        }
    }

    /// A DISCARD may outlive its first submission. Never recycle while a
    /// view still names a slice or a submission still reads the page. Bound
    /// retention for rarely updated buffers, then fall back to ordinary Map.
    pub fn discard(&mut self, len: usize) -> Res<Option<MappedSlice>> {
        if len > MAP_PAGE {
            return Ok(None);
        }
        if self.map_used + len > MAP_PAGE {
            let done = self.done();
            if let Some(i) = self.pages.iter().position(|p| {
                Arc::strong_count(p) == 1
                    && p.last.load(std::sync::atomic::Ordering::Relaxed) <= done
            }) {
                let last = self.pages.len() - 1;
                self.pages.swap(i, last);
            } else {
                if self.pages.len() >= 64 {
                    return Ok(None);
                }
                let block = crate::com::Block::new(MAP_PAGE)?;
                if !(block.at.as_ptr() as usize).is_multiple_of(16384) {
                    return Ok(None);
                }
                // SAFETY: a dedicated, page-aligned region, kept by the pool
                // for the lifetime of the device and never handed back early.
                let Some(buffer) = (unsafe {
                    self.device
                        .newBufferWithBytesNoCopy_length_options_deallocator(
                            block.at.cast(),
                            MAP_PAGE,
                            MTLResourceOptions::StorageModeShared,
                            None,
                        )
                }) else {
                    return Ok(None);
                };
                self.keep(Obj::from_ref(&*buffer));
                self.pages.push(Arc::new(GamePage {
                    base: buffer.gpuAddress(),
                    buffer,
                    block,
                    last: AtomicU64::new(0),
                }));
            }
            self.map_used = 0;
        }
        let offset = self.map_used;
        self.map_used += len.next_multiple_of(16);
        Ok(Some(MappedSlice {
            page: self.pages.last().expect("a live page").clone(),
            offset,
            len,
        }))
    }

    /// Memory for this submission only, on a 256-byte line. The contents are anything.
    pub fn slice(&mut self, len: usize) -> Res<Slice> {
        if len > CHUNK / 4 {
            self.given += len;
            let buffer = self.buffer(len)?;
            self.full.push_back((self.serial, buffer.clone()));
            return Ok(Slice {
                offset: 0,
                at: buffer.contents().cast(),
                gpu: buffer.gpuAddress(),
                buffer,
                len,
            });
        }
        let Bytes { at, gpu, len } = self.aligned(len, 256)?;
        let chunk = self.chunk.as_ref().expect("just given out of it");
        Ok(Slice {
            offset: (gpu - chunk.gpu) as usize,
            buffer: chunk.buffer.clone(),
            at,
            gpu,
            len,
        })
    }

    /// The same as an address only.
    #[inline]
    pub fn bytes(&mut self, len: usize) -> Res<Bytes> {
        self.aligned(len, 16)
    }
    #[inline]
    fn aligned(&mut self, len: usize, alignment: usize) -> Res<Bytes> {
        if let Some(c) = &mut self.chunk {
            let from = c.used.next_multiple_of(alignment);
            if len <= CHUNK / 4 && from + len <= CHUNK {
                self.given += len;
                c.used = from + len;
                return Ok(Bytes {
                    // SAFETY: `len` bytes from there are inside the buffer.
                    at: unsafe { c.at.add(from) },
                    gpu: c.gpu + from as u64,
                    len,
                });
            }
        }
        self.bytes_elsewhere(len, alignment)
    }
    #[cold]
    fn bytes_elsewhere(&mut self, len: usize, alignment: usize) -> Res<Bytes> {
        if len > CHUNK / 4 {
            return Ok(self.slice(len)?.bytes());
        }
        let fresh = match self.empty.pop() {
            Some(b) => b,
            None => self.buffer(CHUNK)?,
        };
        if let Some(old) = self.chunk.replace(Chunk::new(fresh)) {
            self.full.push_back((self.serial, old.buffer));
        }
        self.aligned(len, alignment)
    }

    /// Hands over what was recorded. Returns the number to wait for; nothing new is handed over if there is nothing.
    pub fn submit(&mut self) -> Res<u64> {
        objc2::rc::autoreleasepool(|_| self.commit())
    }
    fn commit(&mut self) -> Res<u64> {
        broken()?;
        self.end_pass();
        let Some((commands, allocator)) = self.commands.take() else {
            return Ok(self.serial - 1);
        };
        commands.endCommandBuffer();
        self.commit_residency()?;
        let serial = self.serial;
        let i = self
            .feedback
            .iter()
            .position(|s| s.ticket.load(std::sync::atomic::Ordering::Acquire) == 0)
            .unwrap_or_else(|| {
                // Device errors are mandatory even for warm-up and tests. Timestamps
                // are recorded while somebody else holds `times`: `Direct3D` always
                // does, so only tests with a bare `Gpu` go without.
                let times = (Arc::strong_count(&self.times) > 1).then(|| self.times.clone());
                self.feedback.push(FeedbackSlot::new(times));
                self.feedback.len() - 1
            });
        let slot = &self.feedback[i];
        slot.ticket
            .store(serial, std::sync::atomic::Ordering::Release);
        let mut list = [NonNull::from(&*commands)];
        // SAFETY: the commands are ended, the list lives for the call, and
        // Metal copies the block, whose captures are thread-safe.
        unsafe {
            slot.options
                .addFeedbackHandler(RcBlock::as_ptr(&slot.feedback));
            self.queue
                .commit_count_options(NonNull::from(&mut list[0]), 1, &slot.options);
        }
        self.queue
            .signalEvent_value(Obj::from_ref(&*self.event), serial);
        self.allocators.push_back((serial, allocator, commands));
        // Whatever was let go of until now was last used by this submission or an earlier one.
        let gone = std::mem::take(&mut *locked(&self.retire.0));
        if !gone.is_empty() {
            self.trash.push_back((serial, gone));
        }
        self.in_flight
            .push_back((serial, std::mem::take(&mut self.given), self.pass_number));
        self.serial += 1;
        self.tidy();
        // While a map loads, uploads can outrun the GPU by gigabytes.
        while self.in_flight.iter().map(|f| f.1).sum::<usize>() > 1 << 30 {
            wait(&self.event, self.in_flight[0].0)?;
            self.tidy();
        }
        Ok(serial)
    }

    /// A submission in the middle of loading, so that upload memory comes back.
    pub fn is_heavy(&self) -> bool {
        self.given > 128 << 20
    }

    /// Takes back what the GPU has finished with.
    pub(crate) fn tidy(&mut self) {
        let done = self.done();
        while self.in_flight.front().is_some_and(|f| f.0 <= done) {
            self.finished_pass = self.in_flight.pop_front().expect("just seen").2;
        }
        while self.removed < 64 && self.full.front().is_some_and(|f| f.0 <= done) {
            let (_, b) = self.full.pop_front().expect("just seen");
            if b.length() == CHUNK && self.empty.len() < 16 {
                self.empty.push(b);
            } else {
                self.forget(Obj::from_ref(&*b));
            }
        }
        while self.removed < 64 && self.trash.front().is_some_and(|t| t.0 <= done) {
            let batch = &mut self.trash.front_mut().unwrap().1;
            let item = batch.pop().unwrap();
            if batch.is_empty() {
                self.trash.pop_front();
            }
            match item {
                Trash::Buffer(b) => self.forget(Obj::from_ref(&*b)),
                Trash::Texture(t) => self.forget(Obj::from_ref(&*t)),
                Trash::Depth(d) => drop(d),
            }
        }
    }

    fn forget(&mut self, what: &Obj<dyn MTLAllocation>) {
        self.residency.removeAllocation(what);
        self.removed += 1;
        self.changed = true;
        self.changes.1 += what.allocatedSize();
    }

    /// Makes the set's changes count, for the submission that comes next. Apple says that single allocations may come and
    /// go while the GPU works, and nothing about how long a large change takes. The one GPU page fault in ODST fell on the
    /// change after its map had loaded, in a picture that was never taken off the set. So the GPU is idle for those.
    fn commit_residency(&mut self) -> Res<()> {
        let (count, bytes) = std::mem::take(&mut self.changes);
        self.removed = 0;
        if !std::mem::take(&mut self.changed) {
            return Ok(());
        }
        let large = count >= MANY_CHANGES || bytes >= LARGE_CHANGE;
        if large && self.done() < self.serial - 1 {
            wait(&self.event, self.serial - 1)?;
            self.settled += 1;
            let _ = writeln!(
                std::io::stderr(),
                "[d3d11] {count} changes of GPU memory waited for the GPU"
            );
        }
        self.residency.commit();
        if large {
            // Now, and not while the next submission starts.
            self.residency.requestResidency();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_resources_and_repeated_reads_do_not_wait() {
        let (a, b) = (Hazard::default(), Hazard::default());
        let (blit, frag, vs, cs) = (
            MTLStages::Blit,
            MTLStages::Fragment,
            MTLStages::Vertex,
            MTLStages::Dispatch,
        );
        assert_eq!(a.access(1, blit, true, false), Dependency::default());
        assert_eq!(b.access(2, frag, true, true), Dependency::default());
        assert_eq!(
            a.access(2, vs, false, true),
            Dependency {
                queue: blit.0,
                local: 0,
                flush: true
            }
        );
        assert_eq!(a.access(2, vs, false, true), Dependency::default());
        assert_eq!(a.access(2, frag, false, true).queue, blit.0);
        assert_eq!(a.access(3, cs, true, false).queue, (blit | vs | frag).0);
        assert_eq!(
            a.access(3, blit, false, false),
            Dependency {
                queue: 0,
                local: cs.0,
                flush: true
            }
        );
        assert_eq!(b.access(3, cs, false, false).queue, frag.0);
        let c = Hazard::default();
        c.access(3, blit, false, false);
        assert_eq!(
            c.access(3, cs, true, false),
            Dependency {
                queue: 0,
                local: blit.0,
                flush: false
            }
        );
    }

    #[test]
    fn a_completed_upload_needs_no_barrier() {
        let a = Hazard::default();
        a.access(1, MTLStages::Blit, true, false);
        assert_eq!(
            a.after(1, 2, MTLStages::Vertex, false, true),
            Dependency::default()
        );
    }

    #[test]
    fn reused_options_report_every_submission_exactly_once() {
        let mut gpu = Gpu::new(MTLCreateSystemDefaultDevice().unwrap()).unwrap();
        let times = gpu.times.clone();
        let to = gpu.buffer(16).unwrap();
        for serial in 1..=12 {
            let from = gpu.slice(16).unwrap();
            let e = gpu.compute().unwrap();
            // SAFETY: both allocations have 16 bytes and stay resident through the wait.
            unsafe {
                e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                    &from.buffer,
                    from.offset,
                    &to,
                    0,
                    16,
                );
            }
            assert_eq!(gpu.submit().unwrap(), serial);
            wait(&gpu.event, serial).unwrap();
            // The completion event can reach the CPU slightly before the callback.
            let until = std::time::Instant::now() + Duration::from_secs(2);
            while gpu.feedback[0]
                .ticket
                .load(std::sync::atomic::Ordering::Acquire)
                != 0
                && std::time::Instant::now() < until
            {
                std::thread::park_timeout(Duration::from_millis(1));
            }
            let reported = locked(&times);
            assert_eq!(reported.len(), serial as usize);
            assert_eq!(reported.last().unwrap().0, serial);
        }
        assert_eq!(gpu.feedback.len(), 1);
    }

    /// Work that the GPU cannot finish before `gate` opens, then `buffers` new buffers and the next submission. Returns
    /// whether that was handed over while the GPU still had the earlier work.
    fn handed_over_early(buffers: usize, len: usize) -> bool {
        let device = MTLCreateSystemDefaultDevice().unwrap();
        let gate = device.newSharedEvent().unwrap();
        let mut gpu = Gpu::new(device).unwrap();
        let copy = |gpu: &mut Gpu| {
            let (from, to) = (gpu.slice(16).unwrap(), gpu.buffer(16).unwrap());
            let e = gpu.compute().unwrap();
            // SAFETY: both have 16 bytes.
            unsafe {
                e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                    &from.buffer,
                    from.offset,
                    &to,
                    0,
                    16,
                )
            };
        };
        copy(&mut gpu);
        let first = gpu.submit().unwrap();
        wait(&gpu.event, first).unwrap();

        gpu.queue.waitForEvent_value(Obj::from_ref(&*gate), 1);
        copy(&mut gpu);
        let held = gpu.submit().unwrap();
        let event = gpu.event.clone();
        for _ in 0..buffers {
            gpu.buffer(len).unwrap();
        }
        copy(&mut gpu);
        let next = std::thread::spawn(move || {
            let serial = gpu.submit().unwrap();
            (gpu, serial)
        });
        for _ in 0..50 {
            if next.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(event.signaledValue() < held, "the gate held nothing back");
        let early = next.is_finished();
        gate.setSignaledValue(1);
        let (gpu, serial) = next.join().unwrap();
        wait(&gpu.event, serial).unwrap();
        assert_eq!(gpu.settled, u64::from(!early));
        early
    }

    /// What a loaded map brings must not change the set under work that still runs (GPU page fault, report 60).
    #[test]
    fn a_large_change_of_the_residency_set_waits_for_the_gpu() {
        assert!(!handed_over_early(MANY_CHANGES, 16), "many allocations");
        assert!(!handed_over_early(1, LARGE_CHANGE), "many bytes");
    }

    /// In play a few buffers come and go every few pictures. Waiting there would cost pictures.
    #[test]
    fn a_small_change_does_not_wait() {
        assert!(handed_over_early(4, 256 << 10));
    }
}

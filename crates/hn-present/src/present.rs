//! Hands finished pictures to the screen, or to a function when there is none.
#[path = "../../hn-d3d11/src/frame_order.rs"]
mod frame_order;
use crate::{
    Mode,
    framelog::{Counts, Entry, FrameLog},
    minimum_duration, now,
};
use block2::RcBlock;
use dispatch2::DispatchData;
use frame_order::Signal;
use hn_abi::{
    HostError, HostResult, Presenter,
    services::{Frame, FrameRecord},
};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::ns_string;
use objc2_metal::*;
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use std::{
    ptr::NonNull,
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

pub type Queue = ProtocolObject<dyn MTLCommandQueue>;
pub type Texture = ProtocolObject<dyn MTLTexture>;
pub type CommandBuffer = ProtocolObject<dyn MTLCommandBuffer>;
pub type Drawable = ProtocolObject<dyn CAMetalDrawable>;
type Device = ProtocolObject<dyn MTLDevice>;
type Pipeline = ProtocolObject<dyn MTLRenderPipelineState>;
type SharedEvent = ProtocolObject<dyn MTLSharedEvent>;

/// The screen's own order of colours, and the only one used for it.
const SCREEN_FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;

/// What a presenter is made with.
pub struct Setup {
    /// Copies run on this queue. If the game's pictures are drawn on the same queue, Metal keeps the order by itself.
    /// Otherwise wait for a picture to be finished before handing it over.
    pub queue: Retained<Queue>,
    pub mode: Mode,
    pub width: u32,
    pub height: u32,
    /// What the screen runs at. Not used off screen.
    pub hz: f64,
    /// The game's picture: `RGBA8Unorm` (Halo 3's) or `BGRA8Unorm`.
    pub format: MTLPixelFormat,
    /// Pictures the log has room for between two calls of `take_log`.
    pub log_room: usize,
}

thread_local! {
    static DEFAULT_LOG_ROOM: std::cell::Cell<usize> = const { std::cell::Cell::new(4096) };
}

impl Setup {
    /// Zero disables presentation timestamps for matches without a log. The
    /// standalone checkers retain their normal default.
    pub fn set_default_log_room(room: usize) {
        DEFAULT_LOG_ROOM.set(room);
    }

    /// 3840 x 2160 at 120 Hz, the default mode, and Halo 3's kind of picture.
    pub fn new(queue: Retained<Queue>) -> Self {
        Self {
            queue,
            mode: Mode::default(),
            width: 3840,
            height: 2160,
            hz: 120.0,
            format: MTLPixelFormat::RGBA8Unorm,
            log_room: DEFAULT_LOG_ROOM.get(),
        }
    }
}

/// What the log keeps about a picture that is not in the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameInfo {
    pub number: u64,
    pub game_step: u64,
    pub turn: Duration,
    pub encode: Duration,
}
impl From<&Frame> for FrameInfo {
    fn from(f: &Frame) -> Self {
        Self {
            number: f.number,
            game_step: f.game_step,
            turn: f.turn,
            encode: f.encode,
        }
    }
}

/// A finished picture, read back off screen exactly as the screen would have got it.
pub struct Picture<'a> {
    pub info: FrameInfo,
    pub width: u32,
    pub height: u32,
    /// Blue, green, red, alpha; rows from the top with nothing between them.
    pub bgra: &'a [u8],
}

impl Picture<'_> {
    /// Red, green and blue of one dot.
    pub fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let at = (y as usize * self.width as usize + x as usize) * 4;
        [self.bgra[at + 2], self.bgra[at + 1], self.bgra[at]]
    }
    /// As a PPM file, for looking at and comparing.
    pub fn write_ppm(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        write!(out, "P6\n{} {}\n255\n", self.width, self.height)?;
        let rgb: Vec<u8> = self
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        out.write_all(&rgb)
    }
}

type Sink = Box<dyn FnMut(&Picture) + Send>;

struct OffScreen {
    target: Retained<Texture>,
    bgra: Vec<u8>,
    sink: Sink,
}

enum Target {
    Screen(Retained<CAMetalLayer>),
    OffScreen(Box<OffScreen>),
}

/// How a picture gets into the drawable.
enum Way {
    /// Same colours in the same order: a plain copy, no pipeline.
    Copy,
    Convert(Retained<Pipeline>),
}

/// A drawable to draw into directly, for whoever wants to save the copy.
pub struct NextDrawable {
    pub drawable: Retained<Drawable>,
    asked: f64,
    got: f64,
}

struct State {
    target: Target,
    /// Graphics errors that `present` has already looked at.
    errors_told: u64,
    /// Goes up with each of them, and down with each picture that brings none.
    failing: u64,
}
/// So many lost pictures more than good ones, and the screen is as good as frozen: a quarter of a second at 120 a second.
const MOST_FAILING: u64 = 30;

/// Holds pictures back while the window is still on its way to the screen.
#[derive(Default)]
struct Curtain {
    /// `Some`: closed. Says whether the match has begun, so that a picture must not get lost any more.
    closed: Mutex<Option<Box<dyn Fn() -> bool + Send>>>,
    opened: Condvar,
}
/// A picture waits so long for the window. Behind a question of macOS that can take minutes, and the drawing of later
/// pictures, which waits for this one, may not stand still for more than 20 s. So one is let go then, and the next waits.
const PATIENCE: Duration = Duration::from_secs(5);

impl Curtain {
    /// Comes back when a picture may go to the screen, or with `false` when it is dropped, as every one is while the game
    /// is still loading.
    fn pass(&self) -> bool {
        let since = Instant::now();
        let mut closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(begun) = &*closed {
            let left = PATIENCE.saturating_sub(since.elapsed());
            if left.is_zero() || !begun() {
                return false;
            }
            let waited = self.opened.wait_timeout(closed, left);
            closed = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        true
    }
    fn set(&self, to: Option<Box<dyn Fn() -> bool + Send>>) {
        *self.closed.lock().unwrap_or_else(PoisonError::into_inner) = to;
        self.opened.notify_all();
    }
}

pub struct MetalPresenter {
    curtain: Curtain,
    queue: Retained<Queue>,
    way: Way,
    mode: Mode,
    /// Shortest time on screen, in the mode that has one.
    hold: Option<f64>,
    width: u32,
    height: u32,
    format: MTLPixelFormat,
    log: Arc<FrameLog>,
    timestamps: bool,
    /// When the first picture was on the glass, as bits of [`now`]'s seconds. 0: none was yet.
    first: Arc<AtomicU64>,
    state: Mutex<State>,
}

// SAFETY: Metal's queues, pipelines, events and textures may be used from any thread. CAMetalLayer lets another thread
// take drawables; `state` lets one thread at a time do it, and nobody changes the layer's settings after `on_screen`
// except `GameWindow::open`, which comes before the first picture: by the start order in lib.rs, or because of
// `close_curtain`.
unsafe impl Send for MetalPresenter {}
// SAFETY: as above.
unsafe impl Sync for MetalPresenter {}

fn error(what: impl Into<String>) -> HostError {
    HostError(what.into())
}

/// The pipeline for pictures that cannot be plainly copied, in full. The presenter builds it when it is made.
/// Its shader was put into Apple's format when the app was built.
pub fn convert_descriptor(device: &Device) -> HostResult<Retained<MTLRenderPipelineDescriptor>> {
    let bytes = DispatchData::from_static_bytes(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/convert.metallib"
    )));
    let library = device
        .newLibraryWithData_error(&bytes)
        .map_err(|e| error(format!("hn-present's shaders: {e}")))?;
    let function = |name| {
        library
            .newFunctionWithName(name)
            .ok_or_else(|| error(format!("no shader {name}")))
    };
    let d = MTLRenderPipelineDescriptor::new();
    d.setLabel(Some(ns_string!("hn-present convert")));
    d.setVertexFunction(Some(&*function(ns_string!("hn_present_vs"))?));
    d.setFragmentFunction(Some(&*function(ns_string!("hn_present_fs"))?));
    // SAFETY: index 0 always exists.
    unsafe { d.colorAttachments().objectAtIndexedSubscript(0) }.setPixelFormat(SCREEN_FORMAT);
    Ok(d)
}

fn new_layer(device: &Device, setup: &Setup, way: &Way) -> Retained<CAMetalLayer> {
    let layer = CAMetalLayer::new();
    layer.setDevice(Some(device));
    layer.setPixelFormat(SCREEN_FORMAT);
    // A plain copy needs more than a drawable that can only be drawn to.
    layer.setFramebufferOnly(matches!(way, Way::Convert(_)));
    layer.setDrawableSize(CGSize {
        width: f64::from(setup.width),
        height: f64::from(setup.height),
    });
    layer.setMaximumDrawableCount(setup.mode.drawables());
    layer.setDisplaySyncEnabled(true);
    layer.setPresentsWithTransaction(false);
    layer.setOpaque(true);
    layer
}

fn new_texture(
    device: &Device,
    (width, height): (u32, u32),
    format: MTLPixelFormat,
    usage: MTLTextureUsage,
    storage: MTLStorageMode,
) -> HostResult<Retained<Texture>> {
    // SAFETY: a plain 2D size, checked in `new`.
    let d = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            format,
            width as usize,
            height as usize,
            false,
        )
    };
    d.setUsage(usage);
    d.setStorageMode(storage);
    device
        .newTextureWithDescriptor(&d)
        .ok_or_else(|| error("no memory for a texture"))
}

impl MetalPresenter {
    /// Shows pictures through [`layer`](Self::layer), which [`GameWindow::open`](crate::GameWindow::open) puts on the
    /// screen.
    pub fn on_screen(setup: Setup) -> HostResult<Self> {
        let hold = minimum_duration(setup.hz)?;
        let hold = setup.mode.holds_each_picture().then_some(hold);
        Self::new(setup, hold, |device, setup, way| {
            Ok(Target::Screen(new_layer(device, setup, way)))
        })
    }

    /// Opens nothing and shows nothing. Each picture goes the same way as to the screen, then to `sink`, on the calling
    /// thread, before `present` returns. The log says 0, "never shown", for every one of them.
    ///
    /// `sink` must not call the presenter.
    pub fn off_screen(
        setup: Setup,
        sink: impl FnMut(&Picture) + Send + 'static,
    ) -> HostResult<Self> {
        Self::new(setup, None, |device, setup, _| {
            Ok(Target::OffScreen(Box::new(OffScreen {
                target: new_texture(
                    device,
                    (setup.width, setup.height),
                    SCREEN_FORMAT,
                    MTLTextureUsage::RenderTarget,
                    MTLStorageMode::Shared,
                )?,
                bgra: vec![0; setup.width as usize * setup.height as usize * 4],
                sink: Box::new(sink),
            })))
        })
    }

    fn new(
        setup: Setup,
        hold: Option<f64>,
        target: impl FnOnce(&Device, &Setup, &Way) -> HostResult<Target>,
    ) -> HostResult<Self> {
        if !(1..=16384).contains(&setup.width) || !(1..=16384).contains(&setup.height) {
            return Err(error(format!(
                "a picture cannot be {} x {}",
                setup.width, setup.height
            )));
        }
        let device = setup.queue.device();
        let way = match setup.format {
            MTLPixelFormat::BGRA8Unorm => Way::Copy,
            MTLPixelFormat::RGBA8Unorm => Way::Convert(
                device
                    .newRenderPipelineStateWithDescriptor_error(&*convert_descriptor(&device)?)
                    .map_err(|e| error(format!("hn-present's pipeline: {e}")))?,
            ),
            other => {
                return Err(error(format!(
                    "pictures in Metal format {} cannot be shown",
                    other.0
                )));
            }
        };
        let target = target(&device, &setup, &way)?;
        let this = Self {
            curtain: Curtain::default(),
            way,
            mode: setup.mode,
            hold,
            width: setup.width,
            height: setup.height,
            format: setup.format,
            log: Arc::new(FrameLog::new(setup.log_room)),
            timestamps: setup.log_room != 0,
            first: Arc::default(),
            state: Mutex::new(State {
                target,
                errors_told: 0,
                failing: 0,
            }),
            queue: setup.queue,
        };
        this.warm_up(&device)?;
        Ok(this)
    }

    /// One blank picture into a texture nobody sees, so that whatever Apple's driver builds for its first copy or pass
    /// is built now and not in play.
    fn warm_up(&self, device: &Device) -> HostResult<()> {
        let size = (self.width, self.height);
        let (read, draw) = (MTLTextureUsage::ShaderRead, MTLTextureUsage::RenderTarget);
        let picture = new_texture(device, size, self.format, read, MTLStorageMode::Private)?;
        let target = new_texture(device, size, SCREEN_FORMAT, draw, MTLStorageMode::Private)?;
        autoreleasepool(|_| {
            let cb = self.command_buffer()?;
            self.encode(&cb, &picture, &target)?;
            cb.commit();
            cb.waitUntilCompleted();
            finished(&cb).map_err(|e| error(format!("the first copy failed: {e}")))
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }
    /// From now on the layer is left alone: the game may start while [`GameWindow::open`](crate::GameWindow::open) is
    /// still at work. A picture is dropped until `begun` says that the match has begun, and then waits, and the game
    /// with it, for [`open_curtain`](Self::open_curtain).
    pub fn close_curtain(&self, begun: impl Fn() -> bool + Send + 'static) {
        self.curtain.set(Some(Box::new(begun)));
    }
    pub fn open_curtain(&self) {
        self.curtain.set(None);
    }
    /// The layer to open the window with. `None` off screen.
    pub fn layer(&self) -> Option<Retained<CAMetalLayer>> {
        match &self.lock().target {
            Target::Screen(layer) => Some(layer.clone()),
            Target::OffScreen(_) => None,
        }
    }
    /// The frame log. Its entries are the same ones [`take_log`](Presenter::take_log) gives out: use one or the other.
    pub fn log(&self) -> &FrameLog {
        &self.log
    }
    /// When the first picture was on the glass, on the clock of [`now`]. macOS says so a moment later.
    pub fn first_shown(&self) -> Option<f64> {
        match self.first.load(Relaxed) {
            0 => None,
            bits => Some(f64::from_bits(bits)),
        }
    }
    pub fn counts(&self) -> Counts {
        self.log.counts()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn command_buffer(&self) -> HostResult<Retained<CommandBuffer>> {
        self.queue
            .commandBuffer()
            .ok_or_else(|| error("Metal gave no command buffer"))
    }

    fn check(&self, picture: &Texture) -> HostResult<()> {
        let (w, h, f) = (picture.width(), picture.height(), picture.pixelFormat());
        if (w, h, f) != (self.width as usize, self.height as usize, self.format) {
            return Err(error(format!(
                "a picture of {w} x {h} in Metal format {}, where {} x {} in {} was agreed",
                f.0, self.width, self.height, self.format.0
            )));
        }
        if (picture.textureType(), picture.sampleCount()) != (MTLTextureType::Type2D, 1) {
            return Err(error("the picture is not a plain 2D texture"));
        }
        if matches!(self.way, Way::Convert(_))
            && !picture.usage().contains(MTLTextureUsage::ShaderRead)
        {
            return Err(error(
                "the picture's texture was made without MTLTextureUsage::ShaderRead",
            ));
        }
        Ok(())
    }

    fn encode(&self, cb: &CommandBuffer, picture: &Texture, target: &Texture) -> HostResult<()> {
        let pipeline = match &self.way {
            Way::Copy => {
                let enc = cb
                    .blitCommandEncoder()
                    .ok_or_else(|| error("Metal gave no copy encoder"))?;
                // SAFETY: same size and format (`check`), and the command buffer keeps both alive.
                unsafe { enc.copyFromTexture_toTexture(picture, target) };
                enc.endEncoding();
                return Ok(());
            }
            Way::Convert(pipeline) => pipeline,
        };
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 always exists.
        let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        color.setTexture(Some(target));
        color.setLoadAction(MTLLoadAction::DontCare);
        color.setStoreAction(MTLStoreAction::Store);
        let enc = cb
            .renderCommandEncoderWithDescriptor(&pass)
            .ok_or_else(|| error("Metal gave no render encoder"))?;
        enc.setRenderPipelineState(pipeline);
        // SAFETY: the shader reads texture 0 inside its size, which is the target's, and makes three corners itself.
        unsafe {
            enc.setFragmentTexture_atIndex(Some(picture), 0);
            enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        enc.endEncoding();
        Ok(())
    }

    /// Shows a picture at the next free refresh; may wait for the screen. When `present` returns, the command that reads
    /// `picture` is on its way: see [`Setup::queue`] for when it may be drawn over.
    ///
    /// Without a drawable (a hidden window) the picture is dropped, which the log and [`Counts::no_drawable`] show. A
    /// graphics error of an *earlier* picture, which Metal reports late, is only counted ([`Counts::gpu_errors`]): that
    /// picture is gone, and play goes on. Only when hardly any picture arrives is it an error here.
    pub fn present_texture(&self, picture: &Texture, info: FrameInfo) -> HostResult<()> {
        self.present_inner(picture, info, false)
    }
    fn present_inner(&self, picture: &Texture, info: FrameInfo, borrowed: bool) -> HostResult<()> {
        self.check(picture)?;
        let on_stage = self.curtain.pass();
        let mut state = self.lock();
        let earlier = self.tell_errors(&mut state);
        autoreleasepool(|_| match &mut state.target {
            Target::Screen(layer) => {
                let (next, asked) = self.take_drawable(layer, on_stage);
                let cb = self.command_buffer()?;
                let copied = if borrowed && let Some(ready) = Signal::Ready.get(picture) {
                    cb.encodeWaitForEvent_value((*ready).as_ref(), info.number);
                    let copied = match Signal::Copied.get(picture) {
                        Some(event) => event,
                        None => {
                            let event = picture
                                .device()
                                .newSharedEvent()
                                .ok_or_else(|| error("no picture completion event"))?;
                            Signal::Copied.attach(picture, &event);
                            event
                        }
                    };
                    Some(copied)
                } else {
                    None
                };
                let announce = || {
                    if let Some(event) = &copied {
                        cb.encodeSignalEvent_value((**event).as_ref(), info.number);
                        tell_if_lost(&cb, event.clone(), info.number);
                    }
                };
                let Some(next) = next else {
                    announce();
                    cb.commit();
                    self.log.begin(Entry {
                        wake: now(),
                        drawable_wait_ms: (now() - asked) * 1e3,
                        committed: now(),
                        gpu_start: 0.0,
                        gpu_end: 0.0,
                        presented: 0.0,
                        ..entry(info)
                    });
                    return HostResult::Ok(());
                };
                self.encode(&cb, picture, &next.drawable.texture())?;
                announce();
                self.hand_over(&cb, &next, info);
                Ok(())
            }
            Target::OffScreen(off) => {
                let wake = now();
                let cb = self.command_buffer()?;
                self.encode(&cb, picture, &off.target)?;
                let committed = now();
                cb.commit();
                cb.waitUntilCompleted();
                self.log.begin(Entry {
                    wake,
                    drawable_wait_ms: 0.0,
                    committed,
                    gpu_start: cb.GPUStartTime(),
                    gpu_end: cb.GPUEndTime(),
                    presented: 0.0,
                    ..entry(info)
                });
                finished(&cb)?;
                off.show(self.width, self.height, info);
                Ok(())
            }
        })?;
        earlier
    }

    fn tell_errors(&self, state: &mut State) -> HostResult<()> {
        let Some((errors, last)) = self.log.new_errors(state.errors_told) else {
            state.failing = state.failing.saturating_sub(1);
            return Ok(());
        };
        if state.errors_told == 0 {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "[present] an earlier picture failed on the graphics chip: {last}"
            );
        }
        state.failing += errors - state.errors_told;
        state.errors_told = errors;
        if state.failing < MOST_FAILING {
            return Ok(());
        }
        Err(error(format!(
            "{errors} earlier pictures failed on the graphics chip: {last}"
        )))
    }

    fn take_drawable(&self, layer: &CAMetalLayer, on_stage: bool) -> (Option<NextDrawable>, f64) {
        let asked = now();
        let next = if !on_stage || layer.isHidden() {
            None
        } else {
            layer.nextDrawable()
        }
        .map(|drawable| NextDrawable {
            drawable,
            asked,
            got: now(),
        });
        if next.is_none() {
            self.log.count(|c| c.no_drawable += 1);
        }
        (next, asked)
    }

    /// The next free drawable, to draw into without a copy. Waits for the screen, up to a second. `None` when there is
    /// none to be had, and off screen.
    pub fn next_drawable(&self) -> Option<NextDrawable> {
        let on_stage = self.curtain.pass();
        match &self.lock().target {
            Target::Screen(layer) => autoreleasepool(|_| self.take_drawable(layer, on_stage).0),
            Target::OffScreen(_) => None,
        }
    }

    /// Shows a drawable the caller has drawn into with `cb`, and commits `cb`. All encoders are ended, and alpha is 1
    /// everywhere.
    pub fn present_drawable(
        &self,
        cb: &CommandBuffer,
        next: NextDrawable,
        info: FrameInfo,
    ) -> HostResult<()> {
        let mut state = self.lock();
        let earlier = self.tell_errors(&mut state);
        autoreleasepool(|_| self.hand_over(cb, &next, info));
        earlier
    }

    fn hand_over(&self, cb: &CommandBuffer, next: &NextDrawable, info: FrameInfo) {
        let drawable = &*next.drawable;
        let ticket = self.log.begin(Entry {
            wake: next.got,
            drawable_wait_ms: (next.got - next.asked) * 1e3,
            drawable: drawable.drawableID() as u64,
            ..entry(info)
        });
        // For everybody only until the first one is seen: nothing is asked for in play.
        if self.timestamps || self.first.load(Relaxed) == 0 {
            let (log, first) = (self.log.clone(), self.first.clone());
            let shown = RcBlock::new(move |d: NonNull<ProtocolObject<dyn MTLDrawable>>| {
                // SAFETY: Metal passes a live drawable.
                let at = unsafe { d.as_ref() }.presentedTime();
                if at > 0. {
                    let _ = first.compare_exchange(0, at.to_bits(), Relaxed, Relaxed);
                }
                log.update(ticket, |e| e.presented = at);
            });
            // SAFETY: the drawable copies this block before returning.
            unsafe {
                drawable.addPresentedHandler(RcBlock::as_ptr(&shown));
            }
        }
        let log = self.log.clone();
        let timestamps = self.timestamps;
        let done = RcBlock::new(move |cb: NonNull<CommandBuffer>| {
            // SAFETY: Metal passes a live command buffer.
            let cb = unsafe { cb.as_ref() };
            if let Err(e) = finished(cb) {
                log.count(|c| {
                    c.gpu_errors += 1;
                    c.last_error = e.0;
                });
            }
            if !timestamps {
                return;
            }
            let (start, end) = (cb.GPUStartTime(), cb.GPUEndTime());
            log.update(ticket, |e| (e.gpu_start, e.gpu_end) = (start, end));
        });
        // SAFETY: the completion block is valid and Metal copies it.
        unsafe {
            cb.addCompletedHandler(RcBlock::as_ptr(&done));
        }
        match self.hold {
            Some(seconds) => cb.presentDrawable_afterMinimumDuration(drawable.as_ref(), seconds),
            None => cb.presentDrawable(drawable.as_ref()),
        }
        let committed = now();
        self.log.update(ticket, |e| e.committed = committed);
        cb.commit();
    }
}

fn entry(info: FrameInfo) -> Entry {
    let FrameInfo {
        number,
        game_step,
        turn,
        encode,
    } = info;
    Entry {
        number,
        game_step,
        turn,
        encode,
        ..Entry::default()
    }
}

/// The game draws into this picture again only after `event`, which `cb` signals. Metal does not promise that commands which
/// failed still do so, and without it the game would wait for the graphics chip until it gives up.
fn tell_if_lost(cb: &CommandBuffer, event: Retained<SharedEvent>, number: u64) {
    let done = RcBlock::new(move |cb: NonNull<CommandBuffer>| {
        // SAFETY: Metal passes a live command buffer.
        let lost = finished(unsafe { cb.as_ref() }).is_err();
        let_go(&event, number, lost);
    });
    // SAFETY: the completion block is valid and Metal copies it.
    unsafe { cb.addCompletedHandler(RcBlock::as_ptr(&done)) };
}
fn let_go(event: &SharedEvent, number: u64, lost: bool) {
    if lost && event.signaledValue() < number {
        event.setSignaledValue(number);
    }
}

fn finished(cb: &CommandBuffer) -> HostResult<()> {
    if cb.status() == MTLCommandBufferStatus::Completed {
        return Ok(());
    }
    Err(error(cb.error().map_or_else(
        || format!("status {}", cb.status().0),
        |e| e.to_string(),
    )))
}

impl OffScreen {
    fn show(&mut self, width: u32, height: u32, info: FrameInfo) {
        let (w, h) = (width as usize, height as usize);
        let region = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width: w,
                height: h,
                depth: 1,
            },
        };
        // SAFETY: `bgra` holds the whole picture, and the graphics chip is done with the texture.
        unsafe {
            self.target.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::from(&mut self.bgra[..]).cast(),
                w * 4,
                region,
                0,
            );
        }
        (self.sink)(&Picture {
            info,
            width,
            height,
            bgra: &self.bgra,
        });
    }
}

impl Presenter for MetalPresenter {
    /// [`present_texture`](Self::present_texture) with the frame's texture. The Direct3D layer calls this from its
    /// `IDXGISwapChain::Present`, on the encoder thread.
    fn present(&self, frame: Frame) -> HostResult<()> {
        if (frame.width, frame.height) != (self.width, self.height) {
            return Err(error(format!(
                "a frame of {} x {}, where {} x {} was agreed",
                frame.width, frame.height, self.width, self.height
            )));
        }
        // SAFETY: `Frame` promises an `id<MTLTexture>` that lives until this returns.
        let picture = unsafe { frame.texture.cast::<Texture>().as_ref() };
        self.present_inner(picture, FrameInfo::from(&frame), true)
    }
    fn drawn(&self, number: u64, gpu: Duration) {
        self.log.drawn(number, gpu);
    }
    fn take_log(&self) -> Vec<FrameRecord> {
        self.log.take().iter().map(Entry::record).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layer gives out drawables without any window, so a picture that takes one was not held back.
    #[test]
    fn no_picture_goes_to_the_screen_before_the_window_is_there() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
        let device = MTLCreateSystemDefaultDevice().unwrap();
        let setup = Setup {
            width: 64,
            height: 64,
            ..Setup::new(device.newCommandQueue().unwrap())
        };
        let (read, format) = (MTLTextureUsage::ShaderRead, setup.format);
        let picture = new_texture(&device, (64, 64), format, read, MTLStorageMode::Private);
        let picture = picture.unwrap();
        let presenter = MetalPresenter::on_screen(setup).unwrap();
        let begun = Arc::new(AtomicBool::new(false));
        let plays = begun.clone();
        presenter.close_curtain(move || plays.load(SeqCst));
        let present = |number| {
            let info = FrameInfo {
                number,
                ..FrameInfo::default()
            };
            presenter.present_texture(&picture, info).unwrap();
        };
        // The game loads. Its pictures are dropped, and it does not wait for the window.
        (0..10).for_each(present);
        assert_eq!(presenter.counts().no_drawable, 10);
        // Now it plays: its first picture waits, and is not lost.
        begun.store(true, SeqCst);
        let shown = AtomicU64::new(0);
        struct Shared<T>(T);
        // SAFETY: a texture may be used from any thread.
        unsafe impl<T> Sync for Shared<T> {}
        let present = Shared(&present);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let present = &present;
                (present.0)(10);
                shown.store(1, SeqCst);
            });
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(shown.load(SeqCst), 0, "before the window");
            presenter.open_curtain();
        });
        assert_eq!(shown.load(SeqCst), 1);
        assert_eq!(presenter.counts().no_drawable, 10, "it got its drawable");
    }

    #[test]
    fn nobody_waits_for_a_picture_that_was_lost() {
        let device = MTLCreateSystemDefaultDevice().unwrap();
        let event = device.newSharedEvent().unwrap();
        let waits = |number| !event.waitUntilSignaledValue_timeoutMS(number, 1);
        let_go(&event, 7, false);
        assert!(waits(7), "that one says so itself");
        let_go(&event, 7, true);
        assert!(!waits(7) && waits(8));
        // A later one has arrived already.
        event.setSignaledValue(9);
        let_go(&event, 8, true);
        assert_eq!(event.signaledValue(), 9);
    }

    #[test]
    fn one_lost_picture_does_not_end_a_match_but_a_frozen_screen_does() {
        let device = MTLCreateSystemDefaultDevice().unwrap();
        let setup = Setup {
            width: 64,
            height: 64,
            ..Setup::new(device.newCommandQueue().unwrap())
        };
        let (read, format) = (MTLTextureUsage::ShaderRead, setup.format);
        let picture = new_texture(&device, (64, 64), format, read, MTLStorageMode::Private);
        let picture = picture.unwrap();
        let presenter = MetalPresenter::off_screen(setup, |_| {}).unwrap();
        // As Metal reports it, some pictures later.
        let lose = || presenter.log.count(|c| c.gpu_errors += 1);
        let mut number = 0;
        let mut present = || {
            number += 1;
            let info = FrameInfo {
                number,
                ..FrameInfo::default()
            };
            presenter.present_texture(&picture, info)
        };
        present().unwrap();
        // Now and then one is lost, for as long as anybody plays.
        for _ in 0..100 {
            lose();
            for _ in 0..5 {
                present().unwrap();
            }
        }
        assert_eq!(presenter.counts().gpu_errors, 100, "all are counted");
        let ends = (0..120).position(|_| {
            lose();
            present().is_err()
        });
        assert!(ends.is_some_and(|n| n > 10), "{ends:?}");
    }
}

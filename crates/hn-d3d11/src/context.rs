//! `ID3D11DeviceContext`: what is bound, and everything that makes the GPU do something.
use crate::{
    Res,
    abi::*,
    archive::{Argument, Bindings, PipelineBinding, ShaderBinding, place},
    com::{
        Object, What, add_ref, get_device, get_private_data, methods, query_interface,
        release_object, set_private_data, set_private_interface, sure,
    },
    formats,
    gpu::{self, *},
    layer,
    resource::*,
};
use hn_abi::{
    ShaderArchive, host_fn,
    pipeline::{
        Blend, BlendTarget, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc,
        Shortcuts,
    },
    services::Pipeline,
};
use objc2::runtime::ProtocolObject as Obj;
use objc2_metal::*;
pub use quads::SPARED;
use quads::Screen;
use std::io::Write as _;
use std::{
    collections::{HashMap, VecDeque},
    hash::{BuildHasherDefault, Hasher},
    sync::{Arc, atomic::Ordering::Relaxed},
};

#[path = "beside.rs"]
mod beside;
#[path = "h2_particles.rs"]
mod h2_particles;
#[path = "later.rs"]
mod later;
#[path = "left_out.rs"]
mod left_out;
#[path = "quads.rs"]
mod quads;
#[path = "stamps.rs"]
mod stamps;

type Slotted = Option<Arc<Object>>;

// Stages, also the numbers of the argument tables in `Gpu`.
const VS: usize = 0;
const PS: usize = 1;
const CS: usize = 2;
const HS: usize = 3;
const DS: usize = 4;
const STAGES: usize = 5;

/// What changed since the last draw.
mod dirty {
    pub const PIPELINE: u32 = 1;
    pub const TARGETS: u32 = 2;
    pub const RASTER: u32 = 4;
    pub const DEPTH: u32 = 8;
    pub const BLEND: u32 = 16;
    pub const VERTICES: u32 = 32;
    /// Viewport and scissor.
    pub const PORT: u32 = 64;
    /// A new encoder has no pipeline and no argument tables. What the tables say stays.
    pub const ENCODER: u32 = 128;
    /// Constants of the vertex shader; shifted by the stage for the others.
    pub const CONSTANTS: u32 = 256;
    /// Its textures, buffers and samplers.
    pub const OTHERS: u32 = CONSTANTS << super::STAGES;
    /// Both.
    pub const STAGE: u32 = CONSTANTS | OTHERS;
    pub const COUNT: u32 = OTHERS << super::STAGES;
    pub const ALL: u32 = 2 * COUNT - 1;
    /// What a new pass has to be told, whatever changed.
    pub const PASS: u32 = RASTER | PORT | DEPTH | BLEND | ENCODER | COUNT;
}

/// For keys that are a few numbers of ours: nobody chooses them to make them collide.
#[derive(Default)]
struct Quick(u64);
impl Hasher for Quick {
    fn finish(&self) -> u64 {
        // The map takes the lowest and the highest bits, and a product has its best ones in the middle.
        self.0 ^ self.0 >> 32
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..b.len()].copy_from_slice(b);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n.into());
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}
type Quickly<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;

#[derive(Default)]
struct Stage {
    shader: Slotted,
    constants: [Slotted; 14],
    /// As long as the highest slot that was ever used.
    views: Vec<Slotted>,
    samplers: [Slotted; 16],
}

#[derive(Clone, Default)]
struct VertexBuffer {
    buffer: Slotted,
    stride: u32,
    offset: u32,
}

#[derive(Default)]
struct State {
    stages: [Stage; STAGES],
    writable: [Slotted; 8],
    /// What the pixel shader may write into.
    pixel_writable: [Slotted; 8],
    layout: Slotted,
    vertices: [VertexBuffer; 32],
    indices: Option<(Arc<Object>, u32, u32)>,
    topology: u32,
    colors: [Slotted; 8],
    depth: Slotted,
    blend: Slotted,
    blend_factor: [f32; 4],
    sample_mask: u32,
    depth_state: Slotted,
    stencil_ref: u32,
    rasterizer: Slotted,
    viewport: Option<Viewport>,
    scissor: Option<Rect>,
    /// All that were set, for a game that asks. Only the first of each counts.
    viewports: Vec<Viewport>,
    scissors: Vec<Rect>,
    predicate: Slotted,
    /// What a predicate that is no hint said: nothing is drawn, cleared or copied until the next one.
    skip: bool,
}
impl State {
    fn new() -> Self {
        Self {
            blend_factor: [1.0; 4],
            sample_mask: u32::MAX,
            ..Self::default()
        }
    }
    fn raster(&self) -> RasterizerDesc {
        let set = self
            .rasterizer
            .as_ref()
            .and_then(|r| r.what.rasterizer().ok().copied());
        set.unwrap_or_default()
    }
}

/// What decides about a pipeline, by the numbers of the objects, which are never used twice.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    /// Vertex, pixel, hull, domain.
    shaders: [u32; 4],
    layout: u32,
    blend: u32,
    sample_mask: u32,
    topology: u32,
    colors: [u32; 8],
    depth: u32,
}

/// What one shader's two tables hold. Equal ones are one and the same, so that a change of the pipeline alone is seen to
/// leave the tables as they are.
#[derive(PartialEq)]
struct Layout {
    constants: Vec<Argument>,
    /// Words in the table of constants.
    constant_words: usize,
    others: Vec<Argument>,
    other_words: usize,
}
impl Layout {
    fn new(f: &ShaderBinding) -> Self {
        let (constants, others): (Vec<_>, Vec<_>) = f.arguments.iter().partition(|a| a.kind == 0);
        let last = constants.iter().map(|a: &Argument| a.offset as usize + 1);
        Self {
            constant_words: last.max().unwrap_or(0),
            constants,
            others,
            other_words: f.argument_table_qwords as usize,
        }
    }
}

struct Ready {
    pipeline: Pipeline,
    binding: PipelineBinding,
    /// Of the vertex or compute shader, and of the pixel shader.
    first: Arc<Layout>,
    pixel: Option<Arc<Layout>>,
    /// The vertex buffer slots the shader reads, in order.
    slots: Vec<(usize, Slot)>,
    /// What comes before a draw of Halo 2's lit smoke.
    lit: Option<Box<h2_particles::Lit>>,
}

/// What the targets that are bound say, looked up once and not at every draw.
#[derive(Clone, Copy)]
struct Room {
    /// The smallest target, as Metal limits the pass. `None` without any.
    size: Option<(usize, usize)>,
    colors: [u32; 8],
    depth: u32,
}

/// One level of one or more slices, as a render target.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TargetKey {
    texture: u32,
    range: Range,
    format: u32,
}

/// A clear that waits to become the start of the pass that draws there. That costs nothing, a pass of its own does.
struct Clear {
    view: Arc<Object>,
    key: TargetKey,
    color: Option<[f32; 4]>,
    depth: Option<f32>,
    stencil: Option<u8>,
    /// Bits that are written over the cleared stencil at once.
    stamps: Vec<stamps::Stamp>,
}

struct Call {
    count: u32,
    instances: u32,
    /// First vertex or first index.
    start: u32,
    base: i32,
    first_instance: u32,
    indexed: bool,
    /// Where on the GPU the four numbers are, if a shader writes them; the ones here are then not used.
    indirect: Option<u64>,
}

/// A piece of an occlusion count that the GPU has yet to deliver.
struct Piece {
    serial: u64,
    memory: Slice,
    at: usize,
    query: Arc<Object>,
    round: u32,
}
const PIECES: usize = 4096;
/// Apple's GPUs count nothing, without a word, beyond a certain offset: 256 KiB on an M5 Pro, 64 KiB on older ones.
const COUNTERS: usize = 64 << 10;

/// Draws that are worth handing over before the picture is finished, if the GPU has nothing else to do. It then works
/// while the game still draws, and what the game waits for (counts of the last picture) is there sooner.
const EARLY: u32 = 128;

pub(crate) struct Core {
    pub gpu: Gpu,
    pub archive: Option<&'static dyn ShaderArchive>,
    bindings: &'static dyn Bindings,
    /// Somebody made a query, so passes need a place to count into.
    pub counts: bool,
    state: State,
    dirty: u32,
    /// `None`: not built ahead, and left out.
    pipelines: Quickly<Key, Option<Arc<Ready>>>,
    programs: Quickly<u32, Arc<Ready>>,
    layouts: Vec<Arc<Layout>>,
    ready: Option<Arc<Ready>>,
    samplers: HashMap<[u32; 13], SamplerPair>,
    clears: Vec<Clear>,
    /// `None` until the next draw asks.
    room: Option<Room>,
    /// The vertex buffer table of the last draw, as long as it is good.
    listed: Vec<u64>,
    /// One of its buffers lies in game memory, so what is copied depends on the draw.
    listed_varies: bool,
    /// Draws since something was handed over.
    draws: u32,
    /// The query that had no answer yet, if nothing was drawn since.
    asked: u32,
    /// Compare vertex bindings before allocating a fresh table.
    scratch_vertices: Vec<u64>,
    counting: Vec<Arc<Object>>,
    count_into: Option<(Slice, usize)>,
    /// Buffers to count into: last submission that used it, the buffer, bytes given out.
    counters: VecDeque<(u64, MetalBuffer, usize)>,
    pieces: VecDeque<Piece>,
    default_depth: DepthStencilState,
    cuts: Option<h2_particles::Cuts>,
    smoke: Hazard,
    pub shortcuts: &'static Shortcuts,
    press: stamps::Press,
    later: Vec<later::Later>,
    beside: Option<beside::Beside>,
    /// `None`: what is missing ends the program.
    left_out: Option<left_out::LeftOut>,
    reach: left_out::Reach,
}
// SAFETY: it lives inside the device's lock, and Metal's objects may be used from any thread, one at a time.
unsafe impl Send for Core {}

fn target_key(view: &Object) -> Res<TargetKey> {
    let v = view.what.view()?;
    Ok(TargetKey {
        texture: v.of.id,
        range: v.range().ok_or("a buffer as a target")?,
        format: v.format,
    })
}

fn overlap(a: Range, b: Range) -> bool {
    let meet = |a: usize, an: usize, b: usize, bn: usize| a < b + bn && b < a + an;
    meet(a.mip, a.mips, b.mip, b.mips) && meet(a.slice, a.slices, b.slice, b.slices)
}

/// Says once per shader that it samples with a border colour Metal does not have.
fn name_close_border(shader: &Slotted, slot: usize) -> Res<()> {
    static NAMED: std::sync::Mutex<Vec<(hn_abi::pipeline::ShaderId, usize)>> =
        std::sync::Mutex::new(vec![]);
    let id = shader.as_ref().ok_or("no shader")?.what.shader()?.id;
    let mut named = NAMED.lock().map_err(|_| "a thread stopped")?;
    if !named.contains(&(id, slot)) {
        named.push((id, slot));
        let _ = writeln!(
            std::io::stderr(),
            "[d3d11] {id} samples s{slot} with a border whose alpha is only close"
        );
    }
    Ok(())
}

/// Depth and stencil are two planes: a shader may read the one that a depth view leaves alone. The flags are
/// `D3D11_DSV_READ_ONLY_DEPTH` (1) and `D3D11_DSV_READ_ONLY_STENCIL` (2); other views have none.
fn writes_what_it_reads(read_format: u32, flags: u32) -> bool {
    let stencil = matches!(read_format, 22 | 47);
    flags & if stencil { 2 } else { 1 } == 0
}

/// Read-only DSV flags limit writes in this pass. They never promise the
/// contents are dead afterwards. Only a following full clear can promise that.
fn discarded_planes(active: TargetKey, next: TargetKey, clear: u32) -> u32 {
    if active.texture == next.texture && active.range == next.range {
        clear
    } else {
        0
    }
}

/// Whether a shader could see through `read` what the GPU writes through `written`.
fn collide(read: &View, written: &View) -> bool {
    std::ptr::eq(&*read.of, &*written.of)
        && writes_what_it_reads(read.format, written.flags)
        && match (read.range(), written.range()) {
            (Some(a), Some(b)) => overlap(a, b),
            _ => true,
        }
}

enum Got {
    Ready(Mapped),
    /// Wait for this submission and ask again.
    Wait(u64),
}

/// The pipelines of our own that every [`Core`] has. For the warm-up: the driver keeps them, and no match makes them anew.
pub fn own_pipelines(device: Device) -> Res<()> {
    stamps::Press::new(&Gpu::new(device)?).map(drop)
}

impl Core {
    pub fn new(device: Device, bindings: &'static dyn Bindings) -> Res<Self> {
        let gpu = Gpu::new(device)?;
        Ok(Self {
            default_depth: DepthStencilState::new(&gpu, DepthStencilDesc::default())?,
            shortcuts: &Shortcuts::NONE,
            press: stamps::Press::new(&gpu)?,
            gpu,
            archive: None,
            bindings,
            counts: false,
            state: State::new(),
            dirty: dirty::ALL,
            pipelines: HashMap::default(),
            programs: HashMap::default(),
            layouts: vec![],
            ready: None,
            samplers: HashMap::new(),
            clears: vec![],
            room: None,
            listed: vec![],
            listed_varies: false,
            draws: 0,
            asked: 0,
            scratch_vertices: vec![],
            counting: vec![],
            count_into: None,
            counters: VecDeque::new(),
            pieces: VecDeque::new(),
            cuts: None,
            smoke: Hazard::default(),
            later: vec![],
            beside: None,
            left_out: None,
            reach: Default::default(),
        })
    }

    pub fn sampler_ids(&mut self, desc: &SamplerDesc) -> Res<[u64; 2]> {
        let key = sampler_key(desc);
        if !self.samplers.contains_key(&key) {
            self.samplers.insert(key, make_samplers(&self.gpu, desc)?);
        }
        Ok(self.samplers[&key]
            .each_ref()
            .map(|s| s.gpuResourceID().to_raw()))
    }

    // --- passes ---

    pub fn submit(&mut self) -> Res<u64> {
        self.flush_clears()?;
        self.hand_over()
    }

    /// As [`submit`](Self::submit), but clears go on waiting for the pass that draws there.
    fn hand_over(&mut self) -> Res<u64> {
        let serial = self.gpu.submit()?;
        // Before any memory of a finished submission is given out again.
        self.collect();
        self.dirty = dirty::ALL;
        self.listed.clear();
        self.draws = 0;
        Ok(serial)
    }

    /// Between two passes: gives the GPU something to do if it has nothing. Nobody may hold a piece of this submission's
    /// memory for the next pass.
    fn hand_over_early(&mut self) -> Res<()> {
        // Draws that wait have their numbers in this submission's memory, and may turn out not to be needed.
        if self.draws >= EARLY && self.later.is_empty() && self.gpu.is_idle() {
            self.hand_over()?;
        }
        Ok(())
    }

    /// The encoder for copies and dispatches. Clears that wait come first.
    pub fn copies(&mut self) -> Res<ComputeEncoder> {
        self.flush_clears()?;
        self.gpu.compute()
    }

    fn attach(
        gpu: &mut Gpu,
        d: &MTL4RenderPassDescriptor,
        slot: usize,
        view: &View,
        clear: Option<&Clear>,
    ) -> Res<()> {
        let Seen::Texture { range, .. } = &view.seen else {
            return Err("a buffer as a target".into());
        };
        let plain = view.plain(gpu)?;
        let set = |a: &MTLRenderPassAttachmentDescriptor, clears: bool| {
            a.setTexture(Some(&plain));
            a.setLevel(range.mip);
            a.setSlice(range.slice);
            a.setLoadAction(match clears {
                true => MTLLoadAction::Clear,
                false => MTLLoadAction::Load,
            });
            a.setStoreAction(MTLStoreAction::Store);
        };
        if slot < 8 {
            // SAFETY: there are 8 places.
            let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(slot) };
            let color = clear.and_then(|c| c.color);
            set(&a, color.is_some());
            if let Some([red, green, blue, alpha]) = color.map(|c| c.map(f64::from)) {
                a.setClearColor(MTLClearColor {
                    red,
                    green,
                    blue,
                    alpha,
                });
            }
        } else {
            let a = d.depthAttachment();
            let depth = clear.and_then(|c| c.depth);
            set(&a, depth.is_some());
            a.setClearDepth(depth.unwrap_or(1.0).into());
            if formats::view_format(view.format)?.has_stencil() {
                let a = d.stencilAttachment();
                let stencil = clear.and_then(|c| c.stencil);
                set(&a, stencil.is_some());
                a.setClearStencil(stencil.unwrap_or(0).into());
            }
        }
        Ok(())
    }

    /// Draws that wait, and passes that only clear.
    fn flush_clears(&mut self) -> Res<()> {
        self.do_later()?;
        if self.clears.is_empty() {
            return Ok(());
        }
        objc2::rc::autoreleasepool(|_| {
            for c in std::mem::take(&mut self.clears) {
                self.clear_now(&c)?;
            }
            Ok(())
        })
    }
    fn clear_now(&mut self, c: &Clear) -> Res<()> {
        let d = MTL4RenderPassDescriptor::new();
        Self::attach(
            &mut self.gpu,
            &d,
            if c.color.is_some() { 0 } else { 8 },
            c.view.what.view()?,
            Some(c),
        )?;
        if c.key.range.slices > 1 {
            d.setRenderTargetArrayLength(c.key.range.slices);
        }
        self.gpu.begin_render(&d)?;
        self.gpu
            .access(c.view.what.view()?.hazard()?, MTLStages::Fragment, true);
        if !c.stamps.is_empty() {
            self.press(c)?;
        }
        self.gpu.end_pass();
        self.dirty |= dirty::TARGETS;
        Ok(())
    }

    fn clear(
        &mut self,
        view: Arc<Object>,
        color: Option<[f32; 4]>,
        depth: Option<f32>,
        stencil: Option<u8>,
    ) -> Res<()> {
        let key = target_key(&view)?;
        if let Pass::Render(e) = &self.gpu.pass {
            // A clear of an unrelated resource can wait until it is actually read.
            // Only a full, matching overwrite makes the old attachment disposable.
            let mut bound = self.dirty & dirty::TARGETS != 0;
            if !bound {
                for (slot, o) in self
                    .state
                    .colors
                    .iter()
                    .chain([&self.state.depth])
                    .enumerate()
                {
                    let Some(o) = o else { continue };
                    let active = target_key(o)?;
                    if key.texture != active.texture || !overlap(key.range, active.range) {
                        continue;
                    }
                    bound = true;
                    if active.range == key.range {
                        if slot < 8 && color.is_some() {
                            // SAFETY: a color attachment of this encoder, immediately overwritten.
                            unsafe {
                                e.setColorStoreAction_atIndex(MTLStoreAction::DontCare, slot);
                            }
                        } else if slot == 8 {
                            let planes = discarded_planes(
                                active,
                                key,
                                (u32::from(depth.is_some()) * CLEAR_DEPTH)
                                    | (u32::from(stencil.is_some()) * CLEAR_STENCIL),
                            );
                            if planes & CLEAR_DEPTH != 0 {
                                e.setDepthStoreAction(MTLStoreAction::DontCare);
                            }
                            if planes & CLEAR_STENCIL != 0
                                && formats::view_format(active.format)?.has_stencil()
                            {
                                e.setStencilStoreAction(MTLStoreAction::DontCare);
                            }
                        }
                    }
                }
            }
            if bound {
                self.gpu.end_pass();
                self.dirty |= dirty::TARGETS;
            }
        }
        if let Some(c) = self.clears.iter_mut().find(|c| c.key == key) {
            c.color = color.or(c.color);
            c.depth = depth.or(c.depth);
            if stencil.is_some() {
                c.stencil = stencil;
                c.stamps.clear();
            }
            return Ok(());
        }
        // Two different views of the same pixels: the order counts.
        let twice = |c: &Clear| c.key.texture == key.texture && overlap(c.key.range, key.range);
        if self.clears.iter().any(twice) {
            self.flush_clears()?;
        }
        self.clears.push(Clear {
            view,
            key,
            color,
            depth,
            stencil,
            stamps: vec![],
        });
        Ok(())
    }

    fn begin_render(&mut self) -> Res<()> {
        objc2::rc::autoreleasepool(|_| self.open_render())
    }
    fn open_render(&mut self) -> Res<()> {
        let mut waiting = std::mem::take(&mut self.clears);
        let mut bound: [Option<(usize, Arc<Object>)>; 9] = std::array::from_fn(|_| None);
        {
            let s = &self.state;
            for (slot, view) in s.colors.iter().chain([&s.depth]).enumerate() {
                if let Some(v) = view {
                    bound[slot] = Some((slot, v.clone()));
                }
            }
        }
        for c in &waiting {
            let mut mine = bound.iter().flatten();
            if !mine.any(|(_, v)| target_key(v).is_ok_and(|k| k == c.key)) {
                self.clear_now(c)?;
            }
        }
        let d = MTL4RenderPassDescriptor::new();
        for (slot, view) in bound.iter().flatten() {
            let key = target_key(view)?;
            let mine = waiting
                .iter()
                .position(|c| c.key == key)
                .map(|i| waiting.swap_remove(i));
            // Stamps are a pass of their own: a pipeline of ours fits no pass of the game's.
            let mine = match mine {
                Some(c) if c.key.range.slices > 1 || !c.stamps.is_empty() => {
                    self.clear_now(&c)?;
                    None
                }
                c => c,
            };
            Self::attach(&mut self.gpu, &d, *slot, view.what.view()?, mine.as_ref())?;
        }
        self.count_into = None;
        if self.counts && !self.counting.is_empty() {
            let s = self.counter()?;
            // SAFETY: the buffer stays in the residency set and lives until the pieces are collected.
            unsafe { d.setVisibilityResultBuffer(Some(&s.buffer)) };
            self.count_into = Some((s, 0));
        }
        self.gpu.begin_render(&d)?;
        self.reach.is_noted = false;
        for (_, o) in bound.iter().flatten() {
            let view = o.what.view()?;
            // A read-only plane may also be sampled by a vertex shader.
            if view.flags != 0 {
                self.gpu.access(view.hazard()?, MTLStages::Vertex, false);
            }
            self.gpu.access(view.hazard()?, MTLStages::Fragment, true);
        }
        self.dirty |= dirty::PASS;
        self.dirty &= !dirty::TARGETS;
        Ok(())
    }

    // --- pipelines ---

    /// For `draw`, or a step of it. `None` if it was not built ahead and is to be left out, which is then written down.
    fn find(
        &self,
        desc: &PipelineDesc,
        draw: &PipelineDesc,
    ) -> Res<Option<(Pipeline, PipelineBinding)>> {
        if let (Some(l), Some(archive)) = (&self.left_out, self.archive)
            && archive.find(desc).is_none()
        {
            l.pipeline(desc, draw);
            return Ok(None);
        }
        self.require(desc).map(Some)
    }
    fn require(&self, desc: &PipelineDesc) -> Res<(Pipeline, PipelineBinding)> {
        let archive = self.archive.ok_or("drawing before the archive is there")?;
        // Ends the program with exit code 71 if it was not built ahead.
        let pipeline = archive.require(desc);
        let binding = self
            .bindings
            .bindings(desc)
            .ok_or_else(|| format!("no bindings for {desc:?}"))?;
        Ok((pipeline, binding))
    }

    /// The one layout that is equal to what a shader has.
    fn layout(&mut self, f: &ShaderBinding) -> Arc<Layout> {
        let new = Layout::new(f);
        if let Some(l) = self.layouts.iter().find(|l| ***l == new) {
            return l.clone();
        }
        let new = Arc::new(new);
        self.layouts.push(new.clone());
        new
    }
    fn ready(
        &mut self,
        (pipeline, binding): (Pipeline, PipelineBinding),
        slots: Vec<(usize, Slot)>,
        lit: Option<Box<h2_particles::Lit>>,
    ) -> Ready {
        Ready {
            first: self.layout(&binding.first),
            pixel: binding.pixel.as_ref().map(|p| self.layout(p)),
            pipeline,
            binding,
            slots,
            lit,
        }
    }

    fn room(&mut self) -> Res<Room> {
        if let Some(r) = self.room {
            return Ok(r);
        }
        let s = &self.state;
        let mut room = Room {
            size: None,
            colors: [0; 8],
            depth: 0,
        };
        for (slot, v) in s.colors.iter().chain([&s.depth]).enumerate() {
            let Some(v) = v else { continue };
            let v = v.what.view()?;
            let range = v.range().ok_or("a buffer as a target")?;
            let l = v.of.what.texture()?.shape.level(range.mip);
            let (w, h) = room.size.unwrap_or((l.width, l.height));
            room.size = Some((w.min(l.width), h.min(l.height)));
            *room.colors.get_mut(slot).unwrap_or(&mut room.depth) = v.format;
        }
        self.room = Some(room);
        Ok(room)
    }

    /// `None` for a draw that is left out.
    fn pipeline(&mut self, topology: u32) -> Res<Option<Arc<Ready>>> {
        let Room { colors, depth, .. } = self.room()?;
        let s = &self.state;
        let id = |o: &Slotted| o.as_ref().map_or(0, |o| o.id);
        let key = Key {
            shaders: [VS, PS, HS, DS].map(|n| id(&s.stages[n].shader)),
            layout: id(&s.layout),
            blend: id(&s.blend),
            sample_mask: s.sample_mask,
            topology,
            colors,
            depth,
        };
        if let Some(r) = self.pipelines.get(&key) {
            return Ok(r.clone());
        }
        let Some(vertex) = &s.stages[VS].shader else {
            self.not_drawn("a draw without a vertex shader".into())?;
            self.pipelines.insert(key, None);
            return Ok(None);
        };
        let vertex = vertex.what.shader()?;
        let pixel = s.stages[PS]
            .shader
            .as_ref()
            .map(|p| p.what.shader())
            .transpose()?;
        let named = |stage: usize| -> Res<_> {
            let o = s.stages[stage].shader.as_ref();
            o.map(|o| o.what.shader().map(|s| s.id)).transpose()
        };
        let (hull, domain) = (named(HS)?, named(DS)?);
        let layout = s
            .layout
            .as_ref()
            .map(|l| l.what.input_layout())
            .transpose()?;
        let blend = match &s.blend {
            Some(b) => b.what.blend()?.desc,
            None => BlendDesc::default(),
        };
        // Elements that the shader does not read are no part of the pipeline.
        let mut next = [0; 32];
        let placed = layout
            .iter()
            .flat_map(|l| &l.elements)
            .map(|e| InputElement {
                offset: place(e.slot, e.offset, e.format, &mut next),
                ..e.clone()
            });
        let desc = PipelineDesc::Render(Box::new(RenderDesc {
            vs: vertex.id,
            hs: hull,
            ds: domain,
            ps: pixel.map(|p| p.id),
            input_layout: placed.filter(|e| vertex.reads(e)).collect(),
            topology,
            rtv_formats: colors[..colors.iter().rposition(|c| *c != 0).map_or(0, |i| i + 1)]
                .to_vec(),
            dsv_format: key.depth,
            sample_count: 1,
            sample_mask: s.sample_mask,
            blend: Blend {
                alpha_to_coverage: blend.alpha_to_coverage != 0,
                independent: blend.independent != 0,
                targets: blend.targets.iter().map(blend_target).collect(),
            },
            depth_output: DepthOutput::Metal,
        }));
        // Three steps for lit smoke: all of them or none, but each that is missing is written down.
        let (last, lit, whole) = match self.lit(&desc)? {
            Some((last, lit)) => (last, lit.map(Box::new), false),
            None => (desc.clone(), None, true),
        };
        let found = self.find(&last, &desc)?;
        let Some(found) = found.filter(|_| whole || lit.is_some()) else {
            self.pipelines.insert(key, None);
            return Ok(None);
        };
        let read = (0..32).filter(|n| found.1.first.vertex_slots >> n & 1 == 1);
        let slot = |n: u32| {
            layout.map_or(Err("a shader with inputs but no input layout"), |l| {
                Ok(l.slot(n))
            })
        };
        let slots = read
            .map(|n| slot(n).map(|s| (n as usize, s)))
            .collect::<Result<_, _>>()?;
        let made = Arc::new(self.ready(found, slots, lit));
        self.pipelines.insert(key, Some(made.clone()));
        Ok(Some(made))
    }

    // --- binding ---

    /// The table of a stage's constants. 0 if the shader has none.
    fn constants_table(&mut self, stage: usize, f: &Layout) -> Res<u64> {
        if f.constants.is_empty() {
            return Ok(0);
        }
        let Self { gpu, state, .. } = self;
        let s = &state.stages[stage];
        let mut table = gpu.bytes(8 * f.constant_words)?;
        // SAFETY: fresh memory for this submission. Buffer::address cannot submit.
        let words = unsafe { table_words(&mut table) };
        let shader = s.shader.as_ref().ok_or("no shader")?.what.shader()?;
        for a in &f.constants {
            let slot = a.slot as usize;
            let named = |e: String| format!("cb{slot}: {e}");
            words[a.offset as usize] = match s.constants.get(slot).and_then(Option::as_ref) {
                Some(o) => {
                    let b = o.what.buffer().map_err(named)?;
                    let declared = shader.constants.get(slot).copied().unwrap_or(0) as usize;
                    {
                        let mut live = b.live.borrow_mut();
                        if live.declared < declared {
                            live.declared = declared;
                            live.copied = None;
                        }
                    }
                    let end = if declared == 0 || shader.indexed >> slot & 1 == 1 {
                        b.desc.bytes as usize
                    } else {
                        declared
                    };
                    b.address(gpu, 0, end).map_err(named)?
                }
                None => gpu.nothing_at,
            };
        }
        Ok(table.gpu)
    }

    /// The table of a stage's textures, buffers and samplers. 0 if the shader has none, `None` for a draw that is left out.
    fn others_table(&mut self, stage: usize, f: &Layout) -> Res<Option<u64>> {
        let Self { gpu, state, .. } = self;
        let s = &state.stages[stage];
        if f.other_words == 0 && f.others.is_empty() {
            return Ok(Some(0));
        }
        let mut table = gpu.bytes(8 * f.other_words)?;
        // SAFETY: fresh memory for this submission. Resolving views and addresses can
        // allocate more memory but never submits or recycles the current allocation.
        let others = unsafe { table_words(&mut table) };
        for a in &f.others {
            let slot = a.slot as usize;
            let named = |e: String| {
                let kind = ["cb", "s", "t", "u"][a.kind.min(3) as usize];
                format!("{kind}{slot}: {e}")
            };
            let at = a.offset as usize;
            if a.kind == 1 {
                let words = match s.samplers.get(slot).and_then(Option::as_ref) {
                    Some(o) => {
                        let shader = &s.shader;
                        let s = o.what.sampler().map_err(named)?;
                        if s.close_border {
                            name_close_border(shader, slot)?;
                        }
                        [s.ids[0], s.ids[1], s.desc.lod_bias.to_bits().into()]
                    }
                    None => [gpu.no_sampler_id, gpu.no_sampler_id, 0],
                };
                others
                    .get_mut(at..at + 3)
                    .ok_or("the table is too short")?
                    .copy_from_slice(&words);
                continue;
            }
            // DXMT's flags: 1 buffer, 2 texture, 8 counter, 0x10 has a level clamp, 0x20 typed buffer, 0x40 array
            if a.flags & 0x8 != 0 || (a.kind == 3 && !matches!(stage, PS | CS)) {
                return Err(named(format!(
                    "argument kind {}, flags {:#x}",
                    a.kind, a.flags
                )));
            }
            let bound = match a.kind {
                2 => s.views.get(slot).and_then(Option::as_ref),
                3 if stage == PS => state.pixel_writable.get(slot).and_then(Option::as_ref),
                3 => state.writable.get(slot).and_then(Option::as_ref),
                n => return Err(named(format!("argument kind {n}"))),
            };
            let words = match bound.map(|o| o.what.view()).transpose()? {
                None if a.flags & 1 != 0 => [gpu.nothing_at, 0],
                None => [0, 0],
                Some(v) if a.flags & 0x20 != 0 => {
                    let Seen::Typed(..) = &v.seen else {
                        let what = named("no typed buffer where the shader has one".into());
                        return self.wrong_kind(stage, what);
                    };
                    v.for_shader(gpu, false).map_err(named)?.into()
                }
                Some(v) if a.flags & 1 != 0 => {
                    let Seen::Buffer(from, len) = v.seen else {
                        let what = named("a texture where the shader reads a buffer".into());
                        return self.wrong_kind(stage, what);
                    };
                    let b = v.of.what.buffer()?;
                    let base = b.address(gpu, from, from + len).map_err(named)?;
                    [base.wrapping_add(from as u64), len as u64]
                }
                Some(v) => {
                    let Seen::Texture { .. } = &v.seen else {
                        let what = named("a buffer where the shader reads a texture".into());
                        return self.wrong_kind(stage, what);
                    };
                    let (t, slices) = v.for_shader(gpu, a.flags & 0x40 != 0).map_err(named)?;
                    let lod = match a.flags & 0x10 {
                        0 => 0,
                        _ => v.of.what.texture()?.live.borrow().min_lod.to_bits(),
                    };
                    [t, slices << 32 | u64::from(lod)]
                }
            };
            others
                .get_mut(at..at + 2)
                .ok_or("the table is too short")?
                .copy_from_slice(&words);
        }
        Ok(Some(table.gpu))
    }

    /// Both.
    fn stage_tables(&mut self, stage: usize, f: &Layout) -> Res<Option<[u64; 2]>> {
        let constants = self.constants_table(stage, f)?;
        Ok(self.others_table(stage, f)?.map(|o| [constants, o]))
    }

    fn set_table(&self, stage: usize, tables: [u64; 2]) {
        for (address, at) in tables.into_iter().zip([AT_CONSTANTS, AT_RESOURCES]) {
            if address != 0 {
                // SAFETY: both places are below 31, and the memory is in the residency set.
                unsafe { self.gpu.tables[stage].setAddress_atIndex(address, at) };
            }
        }
    }

    /// The table of vertex buffers: address, then length and stride in one word. Only what `call` reads is copied.
    fn vertex_table(&mut self, ready: &Ready, call: &Call, strip: bool) -> Res<()> {
        let Self {
            gpu,
            state,
            listed,
            listed_varies,
            scratch_vertices,
            ..
        } = self;
        scratch_vertices.clear();
        *listed_varies = false;
        let mut vertices = None;
        for (n, slot) in &ready.slots {
            let v = &state.vertices[*n];
            let Some(o) = &v.buffer else {
                scratch_vertices.extend([gpu.nothing_at, 0]);
                continue;
            };
            let b = o.what.buffer()?;
            let (offset, len) = (v.offset as usize, b.desc.bytes as usize);
            let left = len.saturating_sub(offset) as u64;
            *listed_varies |= matches!(b.store, Store::Game);
            let base = match b.whole_address(gpu.serial) {
                Some(base) => base,
                None => {
                    let (low, high) = if slot.per_instance {
                        let first = call.first_instance as usize;
                        (
                            first,
                            first
                                + (call.instances as usize - 1)
                                    .checked_div(slot.step_rate as usize)
                                    .unwrap_or(0),
                        )
                    } else {
                        *vertices.get_or_insert_with(|| vertex_range(state, call, strip))
                    };
                    let at = |n: usize| offset.saturating_add(n.saturating_mul(v.stride as usize));
                    b.address(gpu, at(low), at(high).saturating_add(slot.extent as usize))?
                }
            };
            scratch_vertices.extend([
                base.wrapping_add(offset as u64),
                left << 32 | u64::from(v.stride),
            ]);
        }
        if *scratch_vertices != *listed {
            let address = put(gpu, scratch_vertices)?;
            if address != 0 {
                // SAFETY: the place is below 31, and the memory is in the residency set.
                unsafe { gpu.tables[VS].setAddress_atIndex(address, AT_VERTICES) };
            }
            std::mem::swap(listed, scratch_vertices);
        }
        Ok(())
    }

    // Tables are often reused across passes. Track their resources even when
    // no addresses needed to be encoded again. `beside`: what it writes, the
    // dispatches just before write too, and none of them the same place.
    fn use_views(&mut self, stage: usize, layout: &Layout, at: MTLStages, beside: bool) -> Res<()> {
        let s = &self.state.stages[stage];
        for a in &layout.others {
            let n = a.slot as usize;
            let place = match a.kind {
                2 => s.views.get(n),
                3 if beside => continue,
                3 if stage == PS => self.state.pixel_writable.get(n),
                3 => self.state.writable.get(n),
                _ => continue,
            };
            if let Some(Some(o)) = place {
                let view = o.what.view()?;
                if a.kind == 2
                    && matches!(&view.of.what, What::Buffer(b) if matches!(b.store, Store::Game))
                {
                    continue;
                }
                self.gpu.access(view.hazard()?, at, a.kind == 3);
            }
        }
        Ok(())
    }
    fn use_vertices(&mut self, ready: &Ready, stage: MTLStages) -> Res<()> {
        for (slot, _) in &ready.slots {
            if let Some(o) = &self.state.vertices[*slot].buffer {
                o.what.buffer()?.read(&mut self.gpu, stage);
            }
        }
        Ok(())
    }
    fn clear_is_read(&self) -> bool {
        self.clears.iter().any(|c| {
            self.state.stages[VS]
                .views
                .iter()
                .chain(&self.state.stages[PS].views)
                .chain(&self.state.pixel_writable)
                .flatten()
                .any(|o| {
                    o.what.view().is_ok_and(|v| {
                        v.of.id == c.key.texture
                            && v.range().is_some_and(|r| overlap(r, c.key.range))
                    })
                })
        })
    }

    // --- drawing ---

    fn draw(&mut self, call: Call) -> Res<()> {
        self.draw_from(call, None)
    }
    fn draw_from(&mut self, call: Call, numbers: Option<&Buffer>) -> Res<()> {
        if call.count == 0 || call.instances == 0 {
            return Ok(());
        }
        self.asked = 0;
        self.draws += 1;
        let Room {
            size, depth: dsv, ..
        } = self.room()?;
        let s = &self.state;
        let raster = s.raster();
        let (Some((width, height)), Some(port)) = (size, s.viewport) else {
            return Ok(()); // nowhere to draw to: Direct3D draws nothing
        };
        let cut = match raster.scissor {
            0 => Some(Rect {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            }),
            _ => s.scissor,
        };
        let Some(cut) = cut.and_then(|r| scissor(r, width, height)) else {
            return Ok(());
        };
        if port.width <= 0.0 || port.height <= 0.0 {
            return Ok(());
        }
        let screen = Screen {
            size: (width, height),
            port,
            cut,
        };
        if self.stamp(&call, &screen)? {
            self.draws();
            return Ok(());
        }
        let s = &self.state;
        // Metal has no patches of control points. The only ones there are become three steps (`h2_particles`).
        let patches = s.topology >= 33;
        if patches != s.stages[HS].shader.is_some() || patches != s.stages[DS].shader.is_some() {
            return self.not_drawn(format!(
                "topology {} with hull shader {}, domain shader {}",
                s.topology,
                s.stages[HS].shader.is_some(),
                s.stages[DS].shader.is_some()
            ));
        }
        let (primitive, class) = match patches {
            true => (MTLPrimitiveType::Triangle, s.topology),
            false => match formats::primitive(s.topology) {
                // As it is after `ClearState`.
                Err(why) if s.topology == 0 => return self.not_drawn(why),
                other => other?,
            },
        };
        if self.postpone(&call, class, &screen)? {
            self.draws();
            return Ok(());
        }
        // Before anything is recorded for this draw: one that is left out leaves nothing behind, and takes no place for
        // counting.
        if self.dirty & dirty::PIPELINE != 0 || self.ready.is_none() {
            let Some(ready) = self.pipeline(class)? else {
                self.misses();
                return Ok(());
            };
            match &self.ready {
                Some(old) if Arc::ptr_eq(old, &ready) => {}
                Some(old) => {
                    self.dirty |= dirty::VERTICES;
                    if !Arc::ptr_eq(&old.first, &ready.first) {
                        self.dirty |= dirty::STAGE;
                    }
                    let same = match (&old.pixel, &ready.pixel) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        _ => false,
                    };
                    if !same {
                        self.dirty |= dirty::STAGE << PS;
                    }
                }
                None => self.dirty |= dirty::VERTICES | dirty::STAGE | dirty::STAGE << PS,
            }
            self.ready = Some(ready);
            self.dirty |= dirty::PIPELINE;
        }
        self.before_draw()?;
        let call = match patches {
            true => self.expand(call)?,
            false => call,
        };
        if call.instances == 0 {
            return Ok(());
        }

        if std::mem::take(&mut self.gpu.rebound) {
            self.dirty |= dirty::ALL;
        }
        if !matches!(self.gpu.pass, Pass::Render(_))
            || self.dirty & dirty::TARGETS != 0
            || self.clear_is_read()
        {
            if !patches && call.indirect.is_none() {
                self.hand_over_early()?;
            }
            self.begin_render()?;
        }
        if let Some(b) = numbers {
            b.read(&mut self.gpu, MTLStages::Vertex);
        }
        if patches {
            self.gpu.access(&self.smoke, MTLStages::Vertex, false);
        }
        if self.dirty & dirty::COUNT != 0 && !self.counting.is_empty() {
            if self.count_into.as_ref().is_none_or(|c| c.1 == PIECES) {
                self.begin_render()?;
            }
            self.count_piece();
        } else if self.dirty & dirty::COUNT != 0
            && self.count_into.as_ref().is_some_and(|c| c.1 > 0)
        {
            // SAFETY: counting is switched off, so the place does not matter.
            unsafe {
                self.gpu
                    .render()
                    .setVisibilityResultMode_offset(MTLVisibilityResultMode::Disabled, 0)
            };
        }

        let ready = self.ready.take().expect("just found");
        let e = self.gpu.render();
        // A new encoder knows nothing, whether or not the pipeline changed.
        if self.dirty & (dirty::PIPELINE | dirty::ENCODER) != 0 {
            // SAFETY: the archive keeps it alive, and this is a render pipeline: it was asked for with a `RenderDesc`.
            e.setRenderPipelineState(unsafe {
                ready
                    .pipeline
                    .0
                    .cast::<Obj<dyn MTLRenderPipelineState>>()
                    .as_ref()
            });
        }
        let s = &self.state;
        if self.dirty & (dirty::RASTER | dirty::PORT) != 0 {
            let bias = hn_shaders::depth::metal_bias(
                dsv,
                &hn_shaders::depth::Raster {
                    bias: raster.depth_bias,
                    slope: raster.slope_bias,
                    clamp: raster.depth_bias_clamp,
                    depth_clip: raster.depth_clip != 0,
                },
            )?;
            e.setViewport(MTLViewport {
                originX: port.x.into(),
                originY: port.y.into(),
                width: port.width.into(),
                height: port.height.into(),
                znear: f64::from(port.min_depth) + bias.shift,
                zfar: f64::from(port.max_depth) + bias.shift,
            });
            e.setScissorRect(cut);
            if self.dirty & dirty::RASTER != 0 {
                e.setCullMode(match raster.cull {
                    2 => MTLCullMode::Front,
                    3 => MTLCullMode::Back,
                    _ => MTLCullMode::None,
                });
                e.setFrontFacingWinding(match raster.front_ccw {
                    0 => MTLWinding::Clockwise,
                    _ => MTLWinding::CounterClockwise,
                });
                e.setTriangleFillMode(match raster.fill {
                    2 => MTLTriangleFillMode::Lines,
                    _ => MTLTriangleFillMode::Fill,
                });
                e.setDepthClipMode(match raster.depth_clip {
                    0 => MTLDepthClipMode::Clamp,
                    _ => MTLDepthClipMode::Clip,
                });
                e.setDepthBias_slopeScale_clamp(bias.constant, bias.slope, bias.clamp);
            }
        }
        if self.dirty & dirty::DEPTH != 0 && dsv != 0 {
            let d = match &s.depth_state {
                Some(d) => d.what.depth_stencil()?,
                None => &self.default_depth,
            };
            let stencil = formats::view_format(dsv)?.has_stencil();
            e.setDepthStencilState(Some(if stencil { &d.with_stencil } else { &d.without }));
            e.setStencilReferenceValue(s.stencil_ref);
        }
        if self.dirty & dirty::BLEND != 0 {
            let [r, g, b, a] = s.blend_factor;
            e.setBlendColorRed_green_blue_alpha(r, g, b, a);
        }
        if self.dirty & (dirty::ENCODER | dirty::VERTICES) != 0 {
            self.use_vertices(&ready, MTLStages::Vertex)?;
        }
        if self.listed_varies || self.dirty & dirty::VERTICES != 0 {
            self.vertex_table(&ready, &call, matches!(self.state.topology, 3 | 5))?;
        }
        for (stage, layout, at) in [
            (VS, Some(&ready.first), MTLRenderStages::Vertex),
            (PS, ready.pixel.as_ref(), MTLRenderStages::Fragment),
        ] {
            if let Some(f) = layout {
                let changed = self.dirty >> stage;
                let shader = if stage == VS {
                    MTLStages::Vertex
                } else {
                    MTLStages::Fragment
                };
                // A new pass must see both tables. Within one pass the resources of
                // the unchanged table were already tracked, even if the other changed.
                let fresh = self.dirty & dirty::ENCODER != 0;
                if fresh || changed & dirty::OTHERS != 0 {
                    self.use_views(stage, f, shader, false)?;
                }
                if changed & dirty::CONSTANTS != 0 {
                    let table = self.constants_table(stage, f)?;
                    self.set_table(stage, [table, 0]);
                }
                if changed & dirty::OTHERS != 0 {
                    let Some(table) = self.others_table(stage, f)? else {
                        // The next draw is told everything again but this: the place to count into is taken already.
                        self.dirty &= !dirty::COUNT;
                        self.ready = Some(ready.clone());
                        return Ok(());
                    };
                    self.set_table(stage, [0, table]);
                }
            }
            // Metal reads the table at every draw, so an encoder is told about it once.
            if self.dirty & dirty::ENCODER != 0 {
                self.gpu
                    .render()
                    .setArgumentTable_atStages(&self.gpu.tables[stage], at);
            }
        }
        self.dirty = 0;
        self.ready = Some(ready);
        if !self.reach.is_noted && !(call.indexed && self.state.indices.is_none()) {
            self.draws();
        }
        self.emit(primitive, &call)
    }

    fn emit(&mut self, primitive: MTLPrimitiveType, call: &Call) -> Res<()> {
        let (count, copies) = (call.count as usize, call.instances as usize);
        let first = call.first_instance as usize;
        if let Some(at) = call.indirect {
            if self.ready.as_ref().is_some_and(|r| !r.slots.is_empty()) {
                return Err("a draw with a shader's own numbers that reads vertex buffers".into());
            }
            // The four numbers are inside their buffer, which is in the residency set.
            self.gpu
                .render()
                .drawPrimitives_indirectBuffer(primitive, at);
            return Ok(());
        }
        if !call.indexed {
            // SAFETY: counts and ranges are the game's own; the shader checks them against the buffers' lengths.
            unsafe {
                self.gpu
                    .render()
                    .drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                        primitive,
                        call.start as usize,
                        count,
                        copies,
                        first,
                    );
            }
            return Ok(());
        }
        let Some((o, format, offset)) = &self.state.indices else {
            return self.not_drawn("an indexed draw without an index buffer".into());
        };
        let b = o.what.buffer()?;
        let (kind, each) = index_kind(*format)?;
        let at = *offset as usize + call.start as usize * each;
        let left = (b.desc.bytes as usize).saturating_sub(at);
        if left < each {
            return Ok(()); // Direct3D reads zeros there: one and the same vertex, so nothing to see
        }
        b.read(&mut self.gpu, MTLStages::Vertex);
        let base = b.address(&mut self.gpu, at, at + count * each)?;
        // SAFETY: as above, and the indices are inside their buffer.
        unsafe {
            self.gpu.render().drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferLength_instanceCount_baseVertex_baseInstance(
                primitive,
                count.min(left / each),
                kind,
                base.wrapping_add(at as u64),
                left.min(count * each),
                copies,
                call.base as isize,
                first,
            );
        }
        Ok(())
    }

    fn dispatch(&mut self, groups: [u32; 3]) -> Res<()> {
        if groups.contains(&0) {
            return Ok(());
        }
        let o = self.state.stages[CS]
            .shader
            .as_ref()
            .ok_or("a dispatch without a compute shader")?;
        let ready = match self.programs.get(&o.id) {
            Some(r) => r.clone(),
            None => {
                let desc = PipelineDesc::Compute(ComputeDesc {
                    cs: o.what.shader()?.id,
                });
                let (id, found) = (o.id, self.require(&desc)?);
                let made = Arc::new(self.ready(found, vec![], None));
                self.programs.insert(id, made.clone());
                made
            }
        };
        let (e, beside) = self.compute_beside(&ready, groups)?;
        self.use_views(CS, &ready.first, MTLStages::Dispatch, beside)?;
        let tables = self.stage_tables(CS, &ready.first)?;
        self.set_table(CS, tables.ok_or("a dispatch that was left out")?);
        // SAFETY: the archive keeps it alive, and this is a compute pipeline: it was asked for with a `ComputeDesc`.
        e.setComputePipelineState(unsafe {
            ready
                .pipeline
                .0
                .cast::<Obj<dyn MTLComputePipelineState>>()
                .as_ref()
        });
        e.setArgumentTable(Some(&self.gpu.tables[CS]));
        let size = |v: [u32; 3]| MTLSize {
            width: v[0] as usize,
            height: v[1] as usize,
            depth: v[2] as usize,
        };
        e.dispatchThreadgroups_threadsPerThreadgroup(
            size(groups),
            size(ready.binding.first.threadgroup),
        );
        self.works_out();
        Ok(())
    }

    // --- queries ---

    /// `PIECES` places for one pass, all zero.
    fn counter(&mut self) -> Res<Slice> {
        let (serial, len) = (self.gpu.serial, 8 * PIECES);
        if !self
            .counters
            .back()
            .is_some_and(|c| c.0 == serial && c.2 + len <= COUNTERS)
        {
            // The oldest again, once the GPU is done with it and its counts were read, or a new one.
            self.collect();
            let old = self
                .counters
                .front()
                .is_some_and(|c| c.0 <= self.gpu.done());
            let uncollected = self.pieces.front().map_or(serial, |p| p.serial);
            let buffer = match self.counters.pop_front_if(|c| old && c.0 < uncollected) {
                Some(c) => c.1,
                None => self.gpu.buffer(COUNTERS)?,
            };
            self.counters.push_back((serial, buffer, 0));
        }
        let (_, buffer, used) = self.counters.back_mut().expect("just seen");
        let offset = std::mem::replace(used, *used + len);
        let s = Slice {
            // SAFETY: the offset is inside the buffer.
            at: unsafe { buffer.contents().cast::<u8>().add(offset) },
            gpu: buffer.gpuAddress() + offset as u64,
            buffer: buffer.clone(),
            offset,
            len,
        };
        s.zero(0);
        Ok(s)
    }

    /// Counts from here on into the next free place, for all active queries.
    fn count_piece(&mut self) {
        let e = self.gpu.render();
        let (s, used) = self
            .count_into
            .as_mut()
            .expect("the pass was made with a place to count into");
        let at = 8 * *used;
        *used += 1;
        // SAFETY: there are `PIECES` places in the slice.
        unsafe {
            e.setVisibilityResultMode_offset(MTLVisibilityResultMode::Counting, s.offset + at)
        };
        for q in &self.counting {
            if let Ok(query) = q.what.query() {
                let mut live = query.live.borrow_mut();
                live.open += 1;
                self.pieces.push_back(Piece {
                    serial: self.gpu.serial,
                    memory: s.clone(),
                    at,
                    query: q.clone(),
                    round: live.round,
                });
            }
        }
    }

    /// Adds up what the GPU has delivered.
    fn collect(&mut self) {
        let done = self.gpu.done();
        while self.pieces.front().is_some_and(|p| p.serial <= done) {
            let p = self.pieces.pop_front().expect("just seen");
            if let Ok(query) = p.query.what.query() {
                let mut live = query.live.borrow_mut();
                if live.round == p.round {
                    // SAFETY: the place is inside the slice, on an 8-byte line, and the GPU has finished with it.
                    live.sum += unsafe { p.memory.at.add(p.at).cast::<u64>().as_ptr().read() };
                    live.open -= 1;
                }
            }
        }
    }

    fn begin_query(&mut self, o: Arc<Object>) -> Res<()> {
        let q = o.what.query()?;
        if q.desc.kind == QUERY_EVENT {
            return Err("Begin on an event query".into());
        }
        {
            let mut live = q.live.borrow_mut();
            let round = live.round.wrapping_add(1);
            *live = Counting {
                active: true,
                round,
                ..Counting::default()
            };
        }
        self.counting.retain(|c| c.id != o.id);
        self.counting.push(o);
        self.dirty |= dirty::COUNT;
        Ok(())
    }

    fn end_query(&mut self, o: Arc<Object>) -> Res<()> {
        let q = o.what.query()?;
        let mut live = q.live.borrow_mut();
        if q.desc.kind != QUERY_EVENT && !live.active {
            // As Direct3D does: an End without a Begin counts nothing.
            *live = Counting {
                round: live.round.wrapping_add(1),
                ..Counting::default()
            };
        }
        live.active = false;
        let recording =
            self.gpu.is_recording() || !self.clears.is_empty() || !self.later.is_empty();
        live.ended = Some(self.gpu.serial - u64::from(!recording));
        self.counting.retain(|c| c.id != o.id);
        self.dirty |= dirty::COUNT;
        Ok(())
    }

    /// The result, or `None` if the GPU is not there yet.
    fn query_result(&mut self, o: &Object, flush: bool) -> Res<Option<u64>> {
        self.collect();
        let q = o.what.query()?;
        let (ended, open, sum) = {
            let live = q.live.borrow();
            (live.ended, live.open, live.sum)
        };
        let ended = ended.ok_or("GetData before End")?;
        if self.gpu.done() >= ended && open == 0 {
            broken()?;
            return Ok(Some(sum));
        }
        if flush && ended == self.gpu.serial {
            self.submit()?;
        }
        Ok(None)
    }

    /// The same query again, with nothing drawn since: Halo CE goes round until the last picture's counts are there. The
    /// submission to wait for, so that the processor is free meanwhile. The first time the answer is "not yet".
    fn asks_again(&mut self, o: &Object) -> Res<Option<u64>> {
        let again = std::mem::replace(&mut self.asked, o.id) == o.id;
        let ended = o.what.query()?.live.borrow().ended;
        Ok(ended.filter(|e| again && *e < self.gpu.serial))
    }

    // --- copying ---

    /// Puts pixels as the game has them into one part of a texture, or into a box of it.
    ///
    /// # Safety
    /// `from` has as many rows and slices, `row` and `slice` bytes apart, as the box has.
    pub unsafe fn upload(
        &mut self,
        t: &Texture,
        part: usize,
        bounds: Option<Bounds>,
        from: *const u8,
        row: usize,
        slice: usize,
    ) -> Res<()> {
        let level = t.shape.level(part % t.shape.mips);
        let (origin, size) = match bounds {
            None => (MTLOrigin { x: 0, y: 0, z: 0 }, level),
            Some(b) => region(b, level, t)?,
        };
        let f = &t.format;
        let (tight, lines) = f.rows(size.width, size.height);
        let line = |z: usize, y: usize| {
            // SAFETY: the caller's promise.
            unsafe { std::slice::from_raw_parts(from.add(z * slice + y * row), tight) }
        };
        let lines = (0..size.depth).flat_map(|z| (0..lines).map(move |y| (z, y)));
        let direct = !f.has_stencil() && matches!(t.pixels, Pixels::Metal(_));
        let (mut first, mut stencil) = (vec![], vec![]);
        if !direct {
            first.reserve(tight * lines.clone().count());
            for (z, y) in lines.clone() {
                split_row(f.layout, line(z, y), &mut first, &mut stencil);
            }
        }
        if let Pixels::Linear(b, places) = &t.pixels {
            // Initial contents or a writable staging map.
            if let Some(valid) = t.live.borrow_mut().read_valid.get_mut(part) {
                *valid = false;
            }
            let p = &places[part];
            write_plane(b, p.at, p.rows, &first, size, f.side);
            if let Some((at, rows)) = p.stencil {
                write_plane(b, at, rows, &stencil, size, f.side);
            }
            return Ok(());
        }
        let count = size.height.div_ceil(f.side);
        let contiguous = row == tight && (size.depth == 1 || slice == tight * count);
        for ((bytes, option), data) in planes(f).into_iter().zip([&first, &stencil]) {
            let row = size.width.div_ceil(f.side) * bytes;
            let s = self.gpu.slice(row * count * size.depth)?;
            if direct && contiguous {
                // SAFETY: the rows and slices in the source are tightly packed.
                s.fill(0, unsafe {
                    std::slice::from_raw_parts(from, tight * count * size.depth)
                });
            } else if direct {
                for (n, (z, y)) in lines.clone().enumerate() {
                    s.fill(n * tight, line(z, y));
                }
            } else {
                s.fill(0, data);
            }
            let e = self.copies()?;
            self.gpu.access(&t.hazard, MTLStages::Blit, true);
            crate::uploads::note(&t.metal()?, part % t.shape.mips, size, option, row);
            // SAFETY: the slice holds exactly these rows, and the box was compared with the level.
            unsafe {
                e.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
                    &s.buffer, s.offset, row, row * count, size, &*t.metal()?, part / t.shape.mips, part % t.shape.mips, origin, option,
                );
            }
        }
        if self.gpu.is_heavy() {
            self.submit()?;
        }
        Ok(())
    }

    fn copy_buffer(
        &mut self,
        target: &Object,
        at: usize,
        from: &Buffer,
        range: std::ops::Range<usize>,
    ) -> Res<()> {
        let to = target.what.buffer()?;
        let range = range.start..range.end.min(from.desc.bytes as usize);
        let len = range.len().min((to.desc.bytes as usize).saturating_sub(at));
        if len == 0 {
            return Ok(());
        }
        if matches!(to.desc.usage, IMMUTABLE | DYNAMIC) {
            return Err(format!("a copy into a buffer of usage {}", to.desc.usage));
        }
        let Store::Metal(target) = &to.store else {
            // Constants stay on our side, so they can only come from there.
            let Store::Game = from.store else {
                return Err("a copy from the GPU into a constant buffer".into());
            };
            let data = {
                let live = from.live.borrow();
                // SAFETY: the game is in this call, so it does not write now.
                let all = unsafe { live.bytes()? };
                all[range.start..range.start + len].to_vec()
            };
            return self.write_game(target, at, &data);
        };
        // The drawing thread often follows this copy immediately with a blocking
        // Map(READ). Avoid a submission and round trip for each piece of geometry.
        // Draws can read the source concurrently. A pending update or copy on
        // either side must stay in GPU order, including earlier staging reads.
        if to.desc.usage == STAGING
            && to.desc.bind == 0
            && shared_geometry(&from.desc)
            && let Store::Metal(source) = &from.store
        {
            let used = from.live.borrow().used.max(to.live.borrow().used);
            if used == 0 || used <= self.gpu.done() {
                // SAFETY: distinct DEFAULT and STAGING shared allocations, both
                // ranges clipped above. Neither is mapped during a copy, and no
                // outstanding GPU work can write the source or use the target.
                unsafe {
                    source
                        .contents()
                        .cast::<u8>()
                        .as_ptr()
                        .add(range.start)
                        .copy_to_nonoverlapping(
                            target.contents().cast::<u8>().as_ptr().add(at),
                            len,
                        );
                }
                return Ok(());
            }
        }
        let (source, offset) = from.source(&mut self.gpu, range.start, range.start + len)?;
        let e = self.copies()?;
        from.read(&mut self.gpu, MTLStages::Blit);
        self.gpu.access(&to.hazard, MTLStages::Blit, true);
        // SAFETY: both ranges were cut to their buffers.
        unsafe {
            e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                &source, offset, target, at, len,
            )
        };
        let serial = self.gpu.serial;
        {
            let mut live = to.live.borrow_mut();
            live.used = serial;
        }
        from.live.borrow_mut().used = serial;
        Ok(())
    }

    fn write_game(&mut self, o: &Object, at: usize, data: &[u8]) -> Res<()> {
        let b = o.what.buffer()?;
        let mut live = b.live.borrow_mut();
        live.keep_own()?.fill(at, data);
        live.version += 1;
        self.touched(o, b);
        Ok(())
    }

    /// A buffer in game memory changed: whoever reads it needs a new copy. Vertices and indices are looked at in every
    /// draw anyway, and compute shaders get new tables each time.
    fn touched(&mut self, o: &Object, b: &Buffer) {
        for stage in [VS, PS] {
            if self.dirty & (dirty::CONSTANTS << stage) != 0 {
                continue;
            }
            let mut bound = self.state.stages[stage].constants.iter().flatten();
            if bound.any(|c| std::ptr::eq(&**c, o)) {
                self.dirty |= dirty::CONSTANTS << stage;
            }
        }
        if b.desc.bind & BIND_SHADER != 0 {
            for stage in [VS, PS] {
                let bit = dirty::OTHERS << stage;
                if self.dirty & bit == 0
                    && self.state.stages[stage]
                        .views
                        .iter()
                        .flatten()
                        .any(|v| v.what.view().is_ok_and(|v| std::ptr::eq(&*v.of, o)))
                {
                    self.dirty |= bit;
                }
            }
        }
    }

    fn copy_part(
        &mut self,
        (to, to_part, at): (&Object, usize, MTLOrigin),
        (from, from_part, bounds): (&Object, usize, Option<Bounds>),
    ) -> Res<()> {
        if let (What::Buffer(_), What::Buffer(f)) = (&to.what, &from.what) {
            let range = bounds.map_or(0..f.desc.bytes as usize, |b| {
                b.left as usize..b.right.max(b.left) as usize
            });
            return self.copy_buffer(to, at.x, f, range);
        }
        let (t, f) = (to.what.texture()?, from.what.texture()?);
        self.copied(to.what.texture_root()?, from.what.texture_root()?);
        if to_part >= t.shape.parts() || from_part >= f.shape.parts() {
            return Err(format!(
                "part {from_part} to part {to_part}, which are not there"
            ));
        }
        if matches!(t.usage, IMMUTABLE | DYNAMIC) {
            return Err(format!("a copy into a texture of usage {}", t.usage));
        }
        if t.format.bytes != f.format.bytes
            || t.format.side != f.format.side
            || t.format.layout != f.format.layout
        {
            return Err(format!("a copy from DXGI_FORMAT {} to {}", f.dxgi, t.dxgi));
        }
        let from_level = f.shape.level(from_part % f.shape.mips);
        let to_level = t.shape.level(to_part % t.shape.mips);
        let (origin, mut size) = match bounds {
            Some(b) if b.left >= b.right || b.top >= b.bottom || b.front >= b.back => return Ok(()),
            Some(b) => region(b, from_level, f)?,
            None => (MTLOrigin { x: 0, y: 0, z: 0 }, from_level),
        };
        size.width = size.width.min(to_level.width.saturating_sub(at.x));
        size.height = size.height.min(to_level.height.saturating_sub(at.y));
        size.depth = size.depth.min(to_level.depth.saturating_sub(at.z));
        if size.width == 0 || size.height == 0 || size.depth == 0 {
            return Ok(());
        }
        let whole = |l: MTLSize, o: MTLOrigin| (o.x, o.y, o.z) == (0, 0, 0) && size == l;
        if f.format.is_depth() && !(whole(from_level, origin) && whole(to_level, at)) {
            return Err("a copy of part of a depth texture".into());
        }
        let place = |p: usize, t: &Texture| (p / t.shape.mips, p % t.shape.mips);
        let ((fs, fl), (ts, tl)) = (place(from_part, f), place(to_part, t));
        let e = self.copies()?;
        if matches!((&t.pixels, &f.pixels), (Pixels::Metal(_), Pixels::Metal(_))) {
            from.what
                .texture_root()?
                .allow_format(&mut self.gpu, t.format.metal)?;
        }
        self.gpu.access(&f.hazard, MTLStages::Blit, false);
        self.gpu.access(&t.hazard, MTLStages::Blit, true);
        // SAFETY, for all three: slices and levels are there, and the region was cut to both sides.
        match (&t.pixels, &f.pixels) {
            (Pixels::Metal(target), Pixels::Metal(_)) => {
                let source = f.copy_view(&mut self.gpu, t.format.metal)?;
                let target = target.borrow();
                unsafe {
                    e.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        &source, fs, fl, origin, size, &target, ts, tl, at,
                    );
                }
            }
            (Pixels::Linear(b, places), Pixels::Metal(source)) => {
                // Even a partial copy invalidates the old host copy of this entire part.
                if let Some(valid) = t.live.borrow_mut().read_valid.get_mut(to_part) {
                    *valid = false;
                }
                for ((bytes, option), (start, rows)) in
                    planes(&f.format).into_iter().zip(places[to_part].all())
                {
                    let to = start
                        + at.z * rows.image
                        + at.y / f.format.side * rows.row
                        + at.x / f.format.side * bytes;
                    unsafe {
                        e.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage_options(
                            &source.borrow(), fs, fl, origin, size, b, to, rows.row, rows.image, option,
                        );
                    }
                }
            }
            (Pixels::Metal(target), Pixels::Linear(b, places)) => {
                for ((bytes, option), (start, rows)) in
                    planes(&f.format).into_iter().zip(places[from_part].all())
                {
                    let side = f.format.side;
                    let from = start
                        + origin.z * rows.image
                        + origin.y / side * rows.row
                        + origin.x / side * bytes;
                    let target = &*target.borrow();
                    crate::uploads::note(target, tl, size, option, rows.row);
                    unsafe {
                        e.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
                            b, from, rows.row, rows.image, size, target, ts, tl, at, option,
                        );
                    }
                }
            }
            (Pixels::Linear(..), Pixels::Linear(..)) => {
                return Err("a copy between two staging textures".into());
            }
        }
        let serial = self.gpu.serial;
        t.live.borrow_mut().used[to_part] = serial;
        f.live.borrow_mut().used[from_part] = serial;
        Ok(())
    }

    fn copy_all(&mut self, to: &Object, from: &Object) -> Res<()> {
        let zero = MTLOrigin { x: 0, y: 0, z: 0 };
        let parts = match (&to.what, &from.what) {
            (What::Buffer(t), What::Buffer(f)) if t.desc.bytes == f.desc.bytes => 1,
            (What::Texture2D(t), What::Texture2D(f)) | (What::Texture3D(t), What::Texture3D(f))
                if t.shape == f.shape =>
            {
                t.shape.parts()
            }
            _ => return Err("CopyResource between different shapes".into()),
        };
        (0..parts).try_for_each(|p| self.copy_part((to, p, zero), (from, p, None)))
    }

    /// # Safety
    /// `data` holds what the bounds or the whole part need.
    unsafe fn update(
        &mut self,
        to: &Object,
        part: usize,
        bounds: Option<Bounds>,
        data: u64,
        row: u32,
        slice: u32,
    ) -> Res<()> {
        let b = match &to.what {
            What::Buffer(b) => b,
            what => {
                let t = what.texture()?;
                if t.usage != DEFAULT || t.format.is_depth() || part >= t.shape.parts() {
                    return Err(format!(
                        "part {part} of a texture of usage {}, DXGI_FORMAT {}",
                        t.usage, t.dxgi
                    ));
                }
                if bounds
                    .is_some_and(|b| b.left >= b.right || b.top >= b.bottom || b.front >= b.back)
                {
                    return Ok(());
                }
                // SAFETY: the caller's promise.
                return unsafe {
                    self.upload(
                        t,
                        part,
                        bounds,
                        data as *const u8,
                        row as usize,
                        slice as usize,
                    )
                };
            }
        };
        let range = bounds.map_or(0..b.desc.bytes as usize, |b| {
            b.left as usize..b.right as usize
        });
        if b.desc.usage != DEFAULT || range.end > b.desc.bytes as usize {
            return Err(format!(
                "bytes {range:?} of a buffer of {}, usage {}",
                b.desc.bytes, b.desc.usage
            ));
        }
        if range.is_empty() {
            return Ok(());
        }
        // SAFETY: the caller's promise.
        let data = unsafe { std::slice::from_raw_parts(data as *const u8, range.len()) };
        let Store::Metal(target) = &b.store else {
            return self.write_game(to, range.start, data);
        };
        let s = self.gpu.slice(range.len())?;
        s.fill(0, data);
        let e = self.copies()?;
        self.gpu.access(&b.hazard, MTLStages::Blit, true);
        // SAFETY: the range was compared with the buffer.
        unsafe {
            e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                &s.buffer,
                s.offset,
                target,
                range.start,
                range.len(),
            );
        }
        b.live.borrow_mut().used = self.gpu.serial;
        Ok(())
    }

    /// `ClearUnorderedAccessViewUint` of a buffer that is seen as raw, as structures or as single whole numbers:
    /// there the first number goes into every four bytes.
    fn fill_numbers(&mut self, view: &View, number: u32) -> Res<()> {
        let range = match &view.seen {
            Seen::Buffer(from, len) => *from..*from + *len,
            Seen::Typed(t, first, count)
                if matches!(
                    t.pixelFormat(),
                    MTLPixelFormat::R32Uint | MTLPixelFormat::R32Sint
                ) =>
            {
                *first as usize * 4..(*first as usize + *count as usize) * 4
            }
            _ => return Err(format!("a view of DXGI_FORMAT {}", view.format)),
        };
        let b = view.of.what.buffer()?;
        let Store::Metal(target) = &b.store else {
            return Err("a buffer that the game changes itself".into());
        };
        if range.end > b.desc.bytes as usize || range.start % 4 != 0 || range.len() % 4 != 0 {
            return Err(format!("bytes {range:?} of {}", b.desc.bytes));
        }
        if range.is_empty() {
            return Ok(());
        }
        let byte = number as u8;
        if number == u32::from_ne_bytes([byte; 4]) {
            let e = self.copies()?;
            self.gpu.access(&b.hazard, MTLStages::Blit, true);
            // SAFETY: the range is word-aligned and was checked against the target.
            unsafe {
                e.fillBuffer_range_value(
                    target,
                    objc2_foundation::NSRange::new(range.start, range.len()),
                    byte,
                );
            }
            b.live.borrow_mut().used = self.gpu.serial;
            return Ok(());
        }
        let s = self.gpu.slice(range.len())?;
        // SAFETY: a fresh, aligned allocation of exactly this many whole words.
        unsafe { std::slice::from_raw_parts_mut(s.at.cast::<u32>().as_ptr(), range.len() / 4) }
            .fill(number);
        let e = self.copies()?;
        self.gpu.access(&b.hazard, MTLStages::Blit, true);
        // SAFETY: the range was compared with the buffer.
        unsafe {
            e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                &s.buffer,
                s.offset,
                target,
                range.start,
                range.len(),
            );
        }
        b.live.borrow_mut().used = self.gpu.serial;
        Ok(())
    }

    // --- mapping ---

    fn map(&mut self, o: &Object, part: usize, mode: u32) -> Res<Got> {
        let on_staging = (MAP_READ..=MAP_READ_WRITE).contains(&mode);
        match &o.what {
            What::Buffer(b) => {
                if part != 0 || b.live.borrow().mapped != 0 {
                    return Err(format!(
                        "part {part} of a buffer, mapped already: {}",
                        b.live.borrow().mapped != 0
                    ));
                }
                match (b.desc.usage, mode) {
                    (DYNAMIC, MAP_WRITE | MAP_WRITE_DISCARD | MAP_WRITE_NO_OVERWRITE) => {}
                    (STAGING, _) if on_staging => {
                        let used = b.live.borrow().used;
                        if let Some(wait) = self.not_done(used)? {
                            return Ok(Got::Wait(wait));
                        }
                    }
                    (usage, _) => {
                        return Err(format!("D3D11_MAP {mode} on a buffer of usage {usage}"));
                    }
                }
                let mut live = b.live.borrow_mut();
                if mode == MAP_WRITE_DISCARD {
                    live.direct = self.gpu.discard(b.desc.bytes as usize)?;
                    if let Some(s) = &live.direct {
                        let data = s.at().as_ptr() as u64;
                        live.mapped = mode;
                        return Ok(Got::Ready(Mapped {
                            data,
                            row: b.desc.bytes,
                            slice: b.desc.bytes,
                        }));
                    }
                }
                let data = match &b.store {
                    Store::Metal(m) => m.contents().as_ptr() as u64,
                    Store::Game => live.keep_own()?.at.as_ptr() as u64,
                };
                let mapped = Mapped {
                    data,
                    row: b.desc.bytes,
                    slice: b.desc.bytes,
                };
                live.mapped = mode;
                Ok(Got::Ready(mapped))
            }
            what => {
                let t = what.texture()?;
                if part >= t.shape.parts() || t.live.borrow().mapped[part] != 0 {
                    return Err(format!(
                        "part {part}, which is not there or is mapped already"
                    ));
                }
                match (t.usage, mode) {
                    (DYNAMIC, MAP_WRITE_DISCARD) => {}
                    (STAGING, _) if on_staging => {
                        let used = t.live.borrow().used[part];
                        if let Some(wait) = self.not_done(used)? {
                            return Ok(Got::Wait(wait));
                        }
                    }
                    (usage, _) => {
                        return Err(format!("D3D11_MAP {mode} on a texture of usage {usage}"));
                    }
                }
                let size = t.shape.level(part % t.shape.mips);
                let rows = Rows::mapped(&t.format, size);
                let mut live = t.live.borrow_mut();
                let live = &mut *live;
                if let Pixels::Linear(b, places) = &t.pixels
                    && places[part].stencil.is_none()
                {
                    let p = &places[part];
                    live.mapped[part] = mode;
                    return Ok(Got::Ready(Mapped {
                        data: b.contents().as_ptr() as u64 + p.at as u64,
                        row: p.rows.row as u32,
                        slice: p.rows.image as u32,
                    }));
                }
                let game = match &mut live.game[part] {
                    Some(g) => g,
                    none => none.insert(crate::com::Block::new(rows.bytes)?),
                };
                if let Pixels::Linear(b, places) = &t.pixels {
                    let cached = mode == MAP_READ && live.read_valid[part];
                    if !cached {
                        read_linear(b, &places[part], &t.format, size, rows, game);
                    }
                    live.read_valid[part] = mode == MAP_READ;
                }
                live.mapped[part] = mode;
                Ok(Got::Ready(Mapped {
                    data: game.at.as_ptr() as u64,
                    row: rows.row as u32,
                    slice: rows.image as u32,
                }))
            }
        }
    }

    /// The submission to wait for, handed over if it was not yet.
    fn not_done(&mut self, used: u64) -> Res<Option<u64>> {
        if used == self.gpu.serial {
            self.submit()?;
        }
        Ok((used > self.gpu.done()).then_some(used))
    }

    fn unmap(&mut self, o: &Object, part: usize) -> Res<()> {
        match &o.what {
            What::Buffer(b) => {
                let mut live = b.live.borrow_mut();
                let mode = std::mem::take(&mut live.mapped);
                if mode == 0 || mode == MAP_READ {
                    return Ok(());
                }
                live.version += 1;
                if matches!(b.store, Store::Game) {
                    self.touched(o, b);
                }
            }
            what => {
                let t = what.texture()?;
                let (mode, at) = {
                    let mut live = t.live.borrow_mut();
                    let mode = live.mapped.get_mut(part).map_or(0, std::mem::take);
                    (
                        mode,
                        live.game.get(part).and_then(Option::as_ref).map(|g| g.at),
                    )
                };
                if mode == 0 || mode == MAP_READ {
                    return Ok(());
                }
                if matches!(&t.pixels, Pixels::Linear(_, places) if places[part].stencil.is_none())
                {
                    return Ok(());
                }
                let rows = Rows::mapped(&t.format, t.shape.level(part % t.shape.mips));
                // SAFETY: the block was made for exactly this part, and stays with the texture.
                unsafe {
                    self.upload(
                        t,
                        part,
                        None,
                        at.ok_or("never mapped")?.as_ptr(),
                        rows.row,
                        rows.image,
                    )?;
                }
            }
        }
        Ok(())
    }
}

fn blend_target(t: &TargetBlendDesc) -> BlendTarget {
    BlendTarget {
        enable: t.enable != 0,
        src: t.src,
        dst: t.dst,
        op: t.op,
        src_alpha: t.src_alpha,
        dst_alpha: t.dst_alpha,
        op_alpha: t.op_alpha,
        write_mask: t.write_mask.into(),
    }
}

/// Fill the final table in place. Padding and unbound entries must still start at zero.
///
/// # Safety
/// A fresh, exclusive, whole-word region from Gpu::bytes, before submission.
unsafe fn table_words(table: &mut Bytes) -> &mut [u64] {
    table.zero(0);
    // SAFETY: the allocator gives out 16-byte aligned memory, initialized above.
    unsafe { std::slice::from_raw_parts_mut(table.at.cast().as_ptr(), table.len / 8) }
}

fn put(gpu: &mut Gpu, table: &[u64]) -> Res<u64> {
    if table.is_empty() {
        return Ok(0);
    }
    let s = gpu.bytes(8 * table.len())?;
    // SAFETY: whole numbers may be read as bytes.
    s.fill(0, unsafe {
        std::slice::from_raw_parts(table.as_ptr().cast(), 8 * table.len())
    });
    Ok(s.gpu)
}

/// A box, compared with the level it is in and the size of a block.
fn region(b: Bounds, level: MTLSize, t: &Texture) -> Res<(MTLOrigin, MTLSize)> {
    let [x, y, z, right, bottom, back] =
        [b.left, b.top, b.front, b.right, b.bottom, b.back].map(|v| v as usize);
    let side = t.format.side;
    // The last block of a small level sticks out.
    let inside = |v: usize, max: usize| v <= max.next_multiple_of(side);
    let ends = |v: usize, max: usize| v.is_multiple_of(side) || v >= max;
    if !inside(right, level.width)
        || !inside(bottom, level.height)
        || back > level.depth
        || x > right
        || y > bottom
    {
        return Err(format!(
            "{b:?} in a level of {} x {} x {}",
            level.width, level.height, level.depth
        ));
    }
    if !(x | y).is_multiple_of(side) || !ends(right, level.width) || !ends(bottom, level.height) {
        return Err(format!("{b:?} cuts through blocks"));
    }
    Ok((
        MTLOrigin { x, y, z },
        MTLSize {
            width: right.min(level.width) - x,
            height: bottom.min(level.height) - y,
            depth: back - z,
        },
    ))
}

impl Place {
    fn all(&self) -> impl Iterator<Item = (usize, Rows)> {
        [Some((self.at, self.rows)), self.stencil]
            .into_iter()
            .flatten()
    }
}

/// Tight rows into a plane of a staging texture.
fn write_plane(b: &MetalBuffer, at: usize, rows: Rows, data: &[u8], size: MTLSize, side: usize) {
    let lines = size.height.div_ceil(side) * size.depth;
    let tight = data.len() / lines;
    for (n, line) in data.chunks_exact(tight).enumerate() {
        assert!(at + n * rows.row + tight <= b.length());
        // SAFETY: inside the buffer, as just checked, and the GPU is not using it.
        unsafe {
            let to = b.contents().cast::<u8>().as_ptr().add(at + n * rows.row);
            to.copy_from_nonoverlapping(line.as_ptr(), tight);
        }
    }
}

/// A part of a staging texture as the game sees it.
fn read_linear(
    b: &MetalBuffer,
    p: &Place,
    f: &formats::Format,
    size: MTLSize,
    rows: Rows,
    game: &crate::com::Block,
) {
    let lines = size.height.div_ceil(f.side) * size.depth;
    let wide = size.width.div_ceil(f.side);
    let line = |at: usize, r: Rows, n: usize, len: usize| {
        assert!(at + n * r.row + len <= b.length());
        // SAFETY: inside the buffer, as just checked, and the GPU has finished with it.
        unsafe {
            std::slice::from_raw_parts(b.contents().cast::<u8>().as_ptr().add(at + n * r.row), len)
        }
    };
    let first = planes(f)[0].0;
    let (at, r) = p
        .stencil
        .expect("only split depth and stencil need joining");
    for n in 0..lines {
        let color = line(p.at, p.rows, n, wide * first);
        game.fill(
            n * rows.row,
            &join_row(f.layout, color, line(at, r, n, wide)),
        );
    }
}

/// A scissor rectangle inside the target, or nothing. Metal refuses one that sticks out.
fn scissor(r: Rect, width: usize, height: usize) -> Option<MTLScissorRect> {
    let clip = |v: i32, max: usize| v.clamp(0, max as i32) as usize;
    let (x, y) = (clip(r.left, width), clip(r.top, height));
    let (right, bottom) = (clip(r.right, width), clip(r.bottom, height));
    (right > x && bottom > y).then(|| MTLScissorRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

fn index_kind(format: u32) -> Res<(MTLIndexType, usize)> {
    match format {
        57 => Ok((MTLIndexType::UInt16, 2)),
        42 => Ok((MTLIndexType::UInt32, 4)),
        n => Err(format!("index format {n}")),
    }
}

/// First and last vertex that a draw reads. If the indices cannot be seen from here, everything.
fn vertex_range(s: &State, call: &Call, strip: bool) -> (usize, usize) {
    let all = (0, u32::MAX as usize);
    if !call.indexed {
        return (
            call.start as usize,
            call.start as usize + call.count as usize - 1,
        );
    }
    let Some((o, format, offset)) = &s.indices else {
        return all;
    };
    let (Ok(b), Ok((_, each))) = (o.what.buffer(), index_kind(*format)) else {
        return all;
    };
    let live = b.live.borrow();
    let bytes = match &b.store {
        // SAFETY: the game is in this call, so it does not write now.
        Store::Game => unsafe { live.bytes().ok() },
        // SAFETY: nobody ever writes to it again.
        Store::Metal(m)
            if b.desc.usage == IMMUTABLE && m.storageMode() == MTLStorageMode::Shared =>
        {
            Some(unsafe {
                std::slice::from_raw_parts(m.contents().cast().as_ptr(), b.desc.bytes as usize)
            })
        }
        Store::Metal(_) => None,
    };
    let from = *offset as usize + call.start as usize * each;
    let Some(bytes) = bytes
        .and_then(|b| b.get(from.min(b.len())..(from + call.count as usize * each).min(b.len())))
    else {
        return all;
    };
    let (low, high) = if each == 2 {
        let all = bytes.as_chunks::<2>().0.iter();
        spread(all.map(|b| u16::from_le_bytes(*b).into()), strip, 0xffff)
    } else {
        let all = bytes.as_chunks::<4>().0.iter();
        spread(all.map(|b| u32::from_le_bytes(*b)), strip, u32::MAX)
    };
    let shifted = |i: u32| (i64::from(i) + i64::from(call.base)).max(0) as usize;
    (shifted(low), shifted(high))
}
/// The lowest and the highest index. In a strip `cut` is no index but its end. (0, 0) if there are none. Without a
/// branch in the loop, so that the processor does several at once.
#[inline(always)]
fn spread(all: impl Iterator<Item = u32>, strip: bool, cut: u32) -> (u32, u32) {
    let (mut low, mut high) = (u32::MAX, 0);
    if strip {
        for i in all {
            low = low.min(if i == cut { u32::MAX } else { i });
            high = high.max(if i == cut { 0 } else { i });
        }
    } else {
        for i in all {
            (low, high) = (low.min(i), high.max(i));
        }
    }
    if low > high { (0, 0) } else { (low, high) }
}

// --- the methods ---

/// Changes what is bound. No Metal call happens here.
fn with<T>(method: &str, f: impl FnOnce(&mut Core) -> Res<T>) -> T {
    sure(method, f(&mut layer().core.lock()))
}
/// Gives Metal something to do.
fn record<T>(method: &str, f: impl FnOnce(&mut Core) -> Res<T>) -> T {
    let start = ticks();
    let r = f(&mut layer().core.lock());
    ENCODING.fetch_add(ticks().wrapping_sub(start), Relaxed);
    sure(method, r)
}

/// Whether a place holds the object with this address already. What is held lives, so nobody else can have its address.
#[inline]
fn holds(slot: &Slotted, address: u64) -> bool {
    slot.as_ref().map_or(0, |o| o.address()) == address
}
/// Object `i` of an array of `count` that the game gives; no array means none are bound.
unsafe fn given(array: u64, i: u32) -> Res<Slotted> {
    // SAFETY: the game's promise.
    unsafe { Object::keep(entry(array, i).unwrap_or(0)) }
}
/// For everything a predicate can switch off.
fn unless_skipped(method: &str, f: impl FnOnce(&mut Core) -> Res<()>) {
    record(method, |c| if c.state.skip { Ok(()) } else { f(c) });
}
fn same(a: &Slotted, b: &Slotted) -> bool {
    a.as_ref().map(|o| o.id) == b.as_ref().map(|o| o.id)
}

impl Core {
    /// Puts `count` things from slot `start` on into a stage. Returns a bit for each place of the first 128 that changed.
    unsafe fn bind(
        slots: &mut [Slotted],
        start: u32,
        count: u32,
        array: u64,
        check: impl Fn(&What) -> bool,
    ) -> Res<u128> {
        let mut changed = 0;
        for i in 0..count {
            let slot = slots
                .get_mut((start + i) as usize)
                .ok_or_else(|| format!("slot {}", start + i))?;
            // SAFETY: the game gives `count` objects.
            let address = unsafe { entry(array, i) }.unwrap_or(0);
            if holds(slot, address) {
                continue;
            }
            // SAFETY: as above.
            let o = unsafe { Object::keep(address) }?;
            if o.as_ref().is_some_and(|o| !check(&o.what)) {
                return Err(format!("slot {}: an object of another kind", start + i));
            }
            *slot = o;
            changed |= 1 << (start + i);
        }
        Ok(changed)
    }

    unsafe fn bind_views(&mut self, stage: usize, start: u32, count: u32, array: u64) -> Res<()> {
        if start + count > 128 {
            return Err(format!("slots {start} to {}", start + count));
        }
        let Self { state, dirty, .. } = self;
        let views = &mut state.stages[stage].views;
        if views.len() < (start + count) as usize {
            views.resize((start + count) as usize, None);
        }
        // SAFETY: the game gives `count` views.
        let mut changed = unsafe {
            Self::bind(views, start, count, array, |w| {
                matches!(w, What::ShaderView(_))
            })
        }?;
        if changed == 0 {
            return Ok(());
        }
        *dirty |= dirty::OTHERS << stage;
        // Direct3D does not let a shader read what is being written: such a view stays unbound. The others were looked at
        // when they came or when what is written did.
        while changed != 0 {
            let slot = &mut views[changed.trailing_zeros() as usize];
            changed &= changed - 1;
            let Some(r) = slot else { continue };
            let r = r.what.view()?;
            let written = state.colors.iter().chain([&state.depth]);
            let written = written.chain(&state.writable).chain(&state.pixel_writable);
            let mut written = written.flatten();
            if written.any(|w| w.what.view().is_ok_and(|w| collide(r, w))) {
                *slot = None;
            }
        }
        Ok(())
    }

    /// Unbinds every shader view of what is about to be written, as Direct3D does.
    fn stop_reading(&mut self, written: &Object) -> Res<()> {
        let w = written.what.view()?;
        for (n, stage) in self.state.stages.iter_mut().enumerate() {
            for slot in &mut stage.views {
                if slot
                    .as_ref()
                    .is_some_and(|r| r.what.view().is_ok_and(|r| collide(r, w)))
                {
                    *slot = None;
                    self.dirty |= dirty::OTHERS << n;
                }
            }
        }
        Ok(())
    }

    /// # Safety
    /// `shader` is an object of the game's, or null.
    unsafe fn set_shader(&mut self, stage: usize, shader: u64, instances: u32) -> Res<()> {
        if instances != 0 {
            return Err("class instances".into());
        }
        if holds(&self.state.stages[stage].shader, shader) {
            return Ok(());
        }
        // SAFETY: the caller's promise.
        let shader = unsafe { Object::keep(shader) }?;
        let right = |w: &What| {
            matches!(
                (stage, w),
                (VS, What::VertexShader(_))
                    | (PS, What::PixelShader(_))
                    | (CS, What::ComputeShader(_))
                    | (HS, What::HullShader(_))
                    | (DS, What::DomainShader(_))
            )
        };
        if shader.as_ref().is_some_and(|s| !right(&s.what)) {
            return Err("a shader of another kind".into());
        }
        self.state.stages[stage].shader = shader;
        self.dirty |= dirty::PIPELINE | dirty::STAGE << stage;
        Ok(())
    }

    fn set_targets(&mut self, colors: [Slotted; 8], depth: Slotted) -> Res<()> {
        let kinds = colors
            .iter()
            .flatten()
            .all(|o| matches!(o.what, What::TargetView(_)));
        if !kinds
            || depth
                .as_ref()
                .is_some_and(|o| !matches!(o.what, What::DepthView(_)))
        {
            return Err("a view of another kind".into());
        }
        let s = &mut self.state;
        if colors.iter().zip(&s.colors).all(|(a, b)| same(a, b)) && same(&depth, &s.depth) {
            return Ok(());
        }
        s.colors = colors.clone();
        s.depth = depth.clone();
        self.room = None;
        // Metal limits scissors to the targets, and the depth bias depends on the depth format.
        self.dirty |= dirty::TARGETS | dirty::PIPELINE | dirty::RASTER | dirty::DEPTH;
        colors
            .iter()
            .chain([&depth])
            .flatten()
            .try_for_each(|o| self.stop_reading(o))
    }

    /// What pixel shaders may write into from here on. A change starts a new pass, which waits for everything before
    /// it: what one pass writes is there for the next to read.
    fn set_pixel_writable(&mut self, views: [Slotted; 8]) -> Res<()> {
        let old = &self.state.pixel_writable;
        if views.iter().zip(old).all(|(a, b)| same(a, b)) {
            return Ok(());
        }
        self.state.pixel_writable = views.clone();
        self.dirty |= dirty::TARGETS | dirty::OTHERS << PS;
        views
            .iter()
            .flatten()
            .try_for_each(|o| self.stop_reading(o))
    }

    fn clear_state(&mut self) {
        self.state = State::new();
        self.room = None;
        self.dirty = dirty::ALL;
    }
}

macro_rules! accepts {
    (Buffer, $w:expr) => { matches!($w, What::Buffer(b) if b.desc.bind & BIND_CONSTANT != 0) };
    (Sampler, $w:expr) => { matches!($w, What::Sampler(_)) };
}
macro_rules! per_stage {
    ($($name:ident($stage:ident, $slots:ident, $method:literal, $kind:ident, $dirty:ident);)*) => {$(
        host_fn! {
            pub fn $name(_this: u64, start: u32, count: u32, array: u64) {
                with($method, |c| {
                    let slots = &mut c.state.stages[$stage].$slots;
                    // SAFETY: the game gives `count` objects.
                    if unsafe { Core::bind(slots, start, count, array, |w| accepts!($kind, w)) }? != 0 {
                        c.dirty |= dirty::$dirty << $stage;
                    }
                    Ok(())
                });
            }
        }
    )*};
}
per_stage! {
    vs_constants(VS, constants, "VSSetConstantBuffers", Buffer, CONSTANTS);
    ps_constants(PS, constants, "PSSetConstantBuffers", Buffer, CONSTANTS);
    cs_constants(CS, constants, "CSSetConstantBuffers", Buffer, CONSTANTS);
    vs_samplers(VS, samplers, "VSSetSamplers", Sampler, OTHERS);
    ps_samplers(PS, samplers, "PSSetSamplers", Sampler, OTHERS);
    cs_samplers(CS, samplers, "CSSetSamplers", Sampler, OTHERS);
    hs_constants(HS, constants, "HSSetConstantBuffers", Buffer, CONSTANTS);
    hs_samplers(HS, samplers, "HSSetSamplers", Sampler, OTHERS);
    ds_constants(DS, constants, "DSSetConstantBuffers", Buffer, CONSTANTS);
    ds_samplers(DS, samplers, "DSSetSamplers", Sampler, OTHERS);
}
macro_rules! per_stage_views {
    ($($name:ident($stage:ident, $method:literal);)*) => {$(
        host_fn! {
            pub fn $name(_this: u64, start: u32, count: u32, array: u64) {
                // SAFETY: the game gives `count` views.
                with($method, |c| unsafe { c.bind_views($stage, start, count, array) });
            }
        }
    )*};
}
per_stage_views! {
    vs_views(VS, "VSSetShaderResources");
    ps_views(PS, "PSSetShaderResources");
    cs_views(CS, "CSSetShaderResources");
    hs_views(HS, "HSSetShaderResources");
    ds_views(DS, "DSSetShaderResources");
}
macro_rules! per_stage_shader {
    ($($name:ident($stage:ident, $method:literal);)*) => {$(
        host_fn! {
            pub fn $name(_this: u64, shader: u64, _instances: u64, count: u32) {
                // SAFETY: the game gives a shader or null.
                with($method, |c| unsafe { c.set_shader($stage, shader, count) });
            }
        }
    )*};
}
per_stage_shader! {
    vs_shader(VS, "VSSetShader");
    ps_shader(PS, "PSSetShader");
    cs_shader(CS, "CSSetShader");
    hs_shader(HS, "HSSetShader");
    ds_shader(DS, "DSSetShader");
}

/// Stages that are not supported: switching them off is fine, anything else ends the program with exit code 70.
macro_rules! absent {
    ($($shader:ident $many:ident $stage:literal;)*) => {$(
        host_fn! {
            pub fn $shader(_this: u64, shader: u64, _instances: u64, _count: u32) {
                if shader != 0 {
                    hn_abi::loud_stop(concat!("ID3D11DeviceContext::", $stage, "SetShader: this stage is not supported"));
                }
            }
        }
        host_fn! {
            /// What a stage without a shader would read does not matter.
            pub fn $many(_this: u64, _start: u32, _count: u32, _array: u64) {}
        }
    )*};
}
absent! {
    gs_shader gs_many "GS";
}

host_fn! {
    pub fn cs_writable(_this: u64, start: u32, count: u32, array: u64, counters: u64) {
        with("CSSetUnorderedAccessViews", |c| {
            // SAFETY: the game gives `count` views, and as many numbers or null.
            unsafe {
                if (0..count).any(|i| entry::<u32>(counters, i).is_some_and(|n| n != u32::MAX && n != 0)) {
                    return Err("a hidden counter".into());
                }
                let kind = |w: &What| matches!(w, What::UnorderedView(_));
                if Core::bind(&mut c.state.writable, start, count, array, kind)? == 0 {
                    return Ok(());
                }
                c.dirty |= dirty::STAGE << CS;
            }
            for o in c.state.writable.clone().iter().flatten() {
                c.stop_reading(o)?;
            }
            Ok(())
        });
    }
}

host_fn! {
    pub fn draw_indexed(_this: u64, count: u32, start: u32, base: i32) {
        unless_skipped("DrawIndexed", |c| {
            c.draw(Call { count, instances: 1, start, base, first_instance: 0, indexed: true, indirect: None })
        });
    }
}
host_fn! {
    pub fn draw(_this: u64, count: u32, start: u32) {
        unless_skipped("Draw", |c| {
            c.draw(Call { count, instances: 1, start, base: 0, first_instance: 0, indexed: false, indirect: None })
        });
    }
}
host_fn! {
    pub fn draw_indexed_instanced(_this: u64, count: u32, instances: u32, start: u32, base: i32, first: u32) {
        unless_skipped("DrawIndexedInstanced", |c| {
            c.draw(Call { count, instances, start, base, first_instance: first, indexed: true, indirect: None })
        });
    }
}
host_fn! {
    pub fn draw_instanced(_this: u64, count: u32, instances: u32, start: u32, first: u32) {
        unless_skipped("DrawInstanced", |c| {
            c.draw(Call { count, instances, start, base: 0, first_instance: first, indexed: false, indirect: None })
        });
    }
}
host_fn! {
    pub fn draw_instanced_indirect(_this: u64, numbers: u64, offset: u32) {
        unless_skipped("DrawInstancedIndirect", |c| {
            // SAFETY: the game gives a buffer.
            let o = unsafe { Object::at(numbers) }?;
            let b = o.what.buffer()?;
            // Direct3D's and Metal's four numbers are the same: vertices, instances, first vertex, first instance.
            let (from, end) = (offset as usize, offset as usize + 16);
            if b.desc.misc & MISC_INDIRECT == 0 || from % 4 != 0 || end > b.desc.bytes as usize {
                return Err(format!("numbers at {from} of {} bytes", b.desc.bytes));
            }
            let at = Some(b.address(&mut c.gpu, from, end)? + u64::from(offset));
            c.draw_from(Call { count: 1, instances: 1, start: 0, base: 0, first_instance: 0, indexed: false, indirect: at },Some(b))
        });
    }
}
host_fn! {
    pub fn dispatch(_this: u64, x: u32, y: u32, z: u32) {
        unless_skipped("Dispatch", |c| c.dispatch([x, y, z]));
    }
}

/// Apply an entire queued dynamic-buffer replacement under a single device lock. Use the
/// same mapping and unmapping paths as synchronous callers, including direct-page fallback.
/// No address returned by DISCARD survives this call.
///
/// # Safety
/// The queue keeps the dynamic buffer and `len` initialized source bytes alive through the
/// call. The source must not alias the buffer. The reader supplies an autorelease pool.
pub unsafe fn write_discard(resource: u64, source: *const u8, len: usize) {
    // SAFETY: the queue holds the last release behind this call.
    let object = sure("Map", unsafe { Object::at(resource) });
    let mut core = layer().core.lock();
    let mapped = sure("Map", core.map(object, 0, MAP_WRITE_DISCARD));
    let Got::Ready(mapped) = mapped else {
        hn_abi::loud_stop("Map: queued dynamic buffer would wait")
    };
    if mapped.row as usize != len {
        hn_abi::loud_stop("Map: queued dynamic buffer changed size")
    }
    // SAFETY: the map covers the whole buffer. The producer owns a separate ring.
    unsafe { (mapped.data as *mut u8).copy_from_nonoverlapping(source, len) };
    // As for separate Map/Unmap, only the Unmap is charged to encoding.
    let start = ticks();
    let result = core.unmap(object, 0);
    drop(core);
    ENCODING.fetch_add(ticks().wrapping_sub(start), Relaxed);
    sure("Unmap", result);
}

/// # Safety
/// The caller holds a live reference. Usage never changes.
pub unsafe fn staging(resource: u64) -> bool {
    // SAFETY: promised by the caller.
    let o = sure("Map", unsafe { Object::at(resource) });
    match &o.what {
        What::Buffer(b) => b.desc.usage == STAGING,
        What::Texture2D(t) | What::Texture3D(t) => t.usage == STAGING,
        _ => false,
    }
}

/// # Safety
/// A live dynamic buffer. The producer may only write an inactive block after the
/// reader has finished its previous swap away from it.
pub unsafe fn dynamic_blocks(resource: u64) -> [u64; 3] {
    // SAFETY: the caller holds the resource.
    let o = sure("dynamic blocks", unsafe { Object::at(resource) });
    with("dynamic blocks", |_| {
        let b = o.what.buffer()?;
        if b.desc.usage != DYNAMIC {
            return Err("not dynamic".into());
        }
        let mut live = b.live.borrow_mut();
        let mut blocks = [0; 3];
        blocks[0] = live.game.as_ref().ok_or("no dynamic block")?.at.as_ptr() as u64;
        for (slot, address) in live.spare.iter_mut().zip(&mut blocks[1..]) {
            if slot.is_none() {
                *slot = Some(crate::com::Block::new(b.desc.bytes as usize)?);
            }
            *address = slot.as_ref().unwrap().at.as_ptr() as u64;
        }
        Ok(blocks)
    })
}

/// # Safety
/// The queue owns the resource and orders all writes before this call.
pub unsafe fn swap_dynamic(resource: u64, address: u64) {
    // SAFETY: the queued Release follows this note.
    let o = sure("dynamic swap", unsafe { Object::at(resource) });
    record("dynamic swap", |core| {
        let b = o.what.buffer()?;
        let mut live = b.live.borrow_mut();
        let BufferLive { game, spare, .. } = &mut *live;
        let next = spare
            .iter_mut()
            .find(|s| s.as_ref().is_some_and(|x| x.at.as_ptr() as u64 == address))
            .ok_or("not a spare block of this buffer")?;
        std::mem::swap(game, next);
        live.direct = None;
        live.copied = None;
        live.version += 1;
        core.touched(o, b);
        Ok(())
    });
}

/// # Safety
/// A live dynamic buffer whose private memory the producer has finished writing.
pub unsafe fn touch_dynamic(resource: u64) {
    // SAFETY: the queued Release follows this note.
    let o = sure("dynamic write", unsafe { Object::at(resource) });
    record("dynamic write", |core| {
        let b = o.what.buffer()?;
        let mut live = b.live.borrow_mut();
        if b.desc.usage != DYNAMIC || live.direct.is_some() || live.mapped != 0 {
            return Err("not a private dynamic block".into());
        }
        live.version += 1;
        core.touched(o, b);
        Ok(())
    });
}

host_fn! {
    pub fn map(_this: u64, resource: u64, part: u32, mode: u32, flags: u32, out: u64) -> u32 {
        loop {
            let got = objc2::rc::autoreleasepool(|_| {
                // SAFETY: the game gives a resource.
                let o = unsafe { Object::at(resource) }?;
                layer().core.lock().map(o, part as usize, mode)
            });
            match sure("Map", got) {
                Got::Ready(mapped) => {
                    // SAFETY: the game gives room for the answer, or null.
                    unsafe { store(out, mapped) };
                    return S_OK;
                }
                Got::Wait(_) if flags & MAP_FLAG_DO_NOT_WAIT != 0 => return DXGI_ERROR_WAS_STILL_DRAWING,
                Got::Wait(serial) => {
                    // Without the lock and without the turn, so that the game's other threads go on.
                    let l = layer();
                    let mut waited = Ok(());
                    (l.game.blocking)(&mut || waited = gpu::wait(&l.event, serial));
                    sure("Map", waited);
                }
            }
        }
    }
}
host_fn! {
    pub fn unmap(_this: u64, resource: u64, part: u32) {
        // SAFETY: the game gives a resource.
        let o = sure("Unmap", unsafe { Object::at(resource) });
        record("Unmap", |c| c.unmap(o, part as usize));
    }
}

host_fn! {
    pub fn input_layout(_this: u64, layout: u64) {
        with("IASetInputLayout", |c| {
            if holds(&c.state.layout, layout) {
                return Ok(());
            }
            // SAFETY: the game gives a layout or null.
            let o = unsafe { Object::keep(layout) }?;
            o.as_ref().map(|o| o.what.input_layout().map(drop)).transpose()?;
            c.state.layout = o;
            c.dirty |= dirty::PIPELINE;
            Ok(())
        });
    }
}
host_fn! {
    pub fn vertex_buffers(_this: u64, start: u32, count: u32, buffers: u64, strides: u64, offsets: u64) {
        with("IASetVertexBuffers", |c| {
            for i in 0..count {
                let slot = c.state.vertices.get_mut((start + i) as usize).ok_or("more than 32 slots")?;
                // SAFETY: the game gives `count` of each, or null.
                let (buffer, stride, offset) = unsafe {
                    (entry(buffers, i).unwrap_or(0), entry(strides, i).unwrap_or(0), entry(offsets, i).unwrap_or(0))
                };
                if !holds(&slot.buffer, buffer) {
                    // SAFETY: as above.
                    let buffer = unsafe { Object::keep(buffer) }?;
                    buffer.as_ref().map(|b| b.what.buffer().map(drop)).transpose()?;
                    slot.buffer = buffer;
                } else if (slot.stride, slot.offset) == (stride, offset) {
                    continue;
                }
                (slot.stride, slot.offset) = (stride, offset);
                c.dirty |= dirty::VERTICES;
            }
            Ok(())
        });
    }
}
host_fn! {
    pub fn index_buffer(_this: u64, buffer: u64, format: u32, offset: u32) {
        with("IASetIndexBuffer", |c| {
            if let Some(i) = &mut c.state.indices
                && i.0.address() == buffer
            {
                index_kind(format)?;
                (i.1, i.2) = (format, offset);
                return Ok(());
            }
            // SAFETY: the game gives a buffer or null.
            let o = unsafe { Object::keep(buffer) }?;
            if let Some(o) = &o {
                o.what.buffer()?;
                index_kind(format)?;
            }
            c.state.indices = o.map(|o| (o, format, offset));
            Ok(())
        });
    }
}
host_fn! {
    pub fn topology(_this: u64, topology: u32) {
        with("IASetPrimitiveTopology", |c| {
            if topology != c.state.topology {
                c.state.topology = topology;
                c.dirty |= dirty::PIPELINE;
            }
            Ok(())
        });
    }
}

host_fn! {
    pub fn render_targets(_this: u64, count: u32, colors: u64, depth: u64) {
        with("OMSetRenderTargets", |c| {
            if count > 8 {
                return Err(format!("{count} targets"));
            }
            let mut all = [const { None }; 8];
            for i in 0..count {
                // SAFETY: the game gives `count` views.
                all[i as usize] = unsafe { given(colors, i) }?;
            }
            // SAFETY: the game gives a view or null.
            c.set_targets(all, unsafe { Object::keep(depth) }?)?;
            c.set_pixel_writable(Default::default())
        });
    }
}
host_fn! {
    pub fn render_targets_and_writable(_this: u64, count: u32, colors: u64, depth: u64, first: u32, buffers: u32,
        views: u64, counters: u64) {
        with("OMSetRenderTargetsAndUnorderedAccessViews", |c| {
            // Also refuses the two numbers that mean "leave as it is".
            if count > 8 || first.checked_add(buffers).is_none_or(|end| end > 8) {
                return Err(format!("{count} targets, {buffers} writable views from {first}"));
            }
            let mut all = [const { None }; 8];
            for i in 0..count {
                // SAFETY: the game gives `count` views.
                all[i as usize] = unsafe { given(colors, i) }?;
            }
            let mut writable: [Slotted; 8] = Default::default();
            for i in 0..buffers {
                // SAFETY: the game gives `buffers` views, and as many numbers or null.
                let (view, number) = unsafe { (given(views, i)?, entry::<u32>(counters, i)) };
                let Some(v) = view else { continue };
                if !matches!(v.what, What::UnorderedView(_)) {
                    return Err("a view of another kind".into());
                }
                if number.is_some_and(|n| n != u32::MAX && n != 0) {
                    return Err("a hidden counter".into());
                }
                writable[(first + i) as usize] = Some(v);
            }
            // SAFETY: the game gives a view or null.
            c.set_targets(all, unsafe { Object::keep(depth) }?)?;
            c.set_pixel_writable(writable)
        });
    }
}
host_fn! {
    pub fn blend_state(_this: u64, state: u64, factor: u64, sample_mask: u32) {
        with("OMSetBlendState", |c| {
            // SAFETY: the game gives a state or null, and four floats or null.
            let (o, factor) = unsafe { (Object::keep(state)?, entry(factor, 0)) };
            o.as_ref().map(|o| o.what.blend().map(drop)).transpose()?;
            let s = &mut c.state;
            if !same(&o, &s.blend) || sample_mask != s.sample_mask {
                s.blend = o;
                s.sample_mask = sample_mask;
                c.dirty |= dirty::PIPELINE;
            }
            let factor = factor.unwrap_or([1.0; 4]);
            if factor != s.blend_factor {
                s.blend_factor = factor;
                c.dirty |= dirty::BLEND;
            }
            Ok(())
        });
    }
}
host_fn! {
    pub fn depth_state(_this: u64, state: u64, stencil_ref: u32) {
        with("OMSetDepthStencilState", |c| {
            if holds(&c.state.depth_state, state) && c.state.stencil_ref == stencil_ref & 0xff {
                return Ok(());
            }
            // SAFETY: the game gives a state or null.
            let o = unsafe { Object::keep(state) }?;
            o.as_ref().map(|o| o.what.depth_stencil().map(drop)).transpose()?;
            c.state.depth_state = o;
            c.state.stencil_ref = stencil_ref & 0xff;
            c.dirty |= dirty::DEPTH;
            Ok(())
        });
    }
}
host_fn! {
    pub fn rasterizer_state(_this: u64, state: u64) {
        with("RSSetState", |c| {
            if holds(&c.state.rasterizer, state) {
                return Ok(());
            }
            // SAFETY: the game gives a state or null.
            let o = unsafe { Object::keep(state) }?;
            o.as_ref().map(|o| o.what.rasterizer().map(drop)).transpose()?;
            c.state.rasterizer = o;
            c.dirty |= dirty::RASTER;
            Ok(())
        });
    }
}
host_fn! {
    /// Only the first counts: without a geometry shader nothing can choose another.
    pub fn viewports(_this: u64, count: u32, all: u64) {
        with("RSSetViewports", |c| {
            // SAFETY: the game gives `count` viewports.
            unsafe { relist(&mut c.state.viewports, count, all) };
            let first = c.state.viewports.first().copied();
            if first != c.state.viewport {
                c.state.viewport = first;
                c.dirty |= dirty::PORT;
            }
            Ok(())
        });
    }
}
host_fn! {
    pub fn scissors(_this: u64, count: u32, all: u64) {
        with("RSSetScissorRects", |c| {
            // SAFETY: the game gives `count` rectangles.
            unsafe { relist(&mut c.state.scissors, count, all) };
            let first = c.state.scissors.first().copied();
            if first != c.state.scissor {
                c.state.scissor = first;
                c.dirty |= dirty::PORT;
            }
            Ok(())
        });
    }
}

host_fn! {
    pub fn clear_target(_this: u64, view: u64, color: u64) {
        unless_skipped("ClearRenderTargetView", |c| {
            // SAFETY: the game gives a view and four floats.
            let (o, color) = unsafe { (Object::keep(view)?.ok_or("no view")?, entry(color, 0).ok_or("no color")?) };
            if !matches!(o.what, What::TargetView(_)) {
                return Err("not a render target view".into());
            }
            c.clear(o, Some(color), None, None)
        });
    }
}
host_fn! {
    pub fn clear_writable_uint(_this: u64, view: u64, numbers: u64) {
        unless_skipped("ClearUnorderedAccessViewUint", |c| {
            // SAFETY: the game gives a view and four numbers.
            let (o, number) = unsafe { (Object::at(view)?, entry::<u32>(numbers, 0).ok_or("no numbers")?) };
            let What::UnorderedView(v) = &o.what else {
                return Err("not an unordered access view".into());
            };
            c.fill_numbers(v, number)
        });
    }
}
host_fn! {
    pub fn clear_depth(_this: u64, view: u64, flags: u32, depth: f32, stencil: u8) {
        unless_skipped("ClearDepthStencilView", |c| {
            // SAFETY: the game gives a view.
            let o = unsafe { Object::keep(view) }?.ok_or("no view")?;
            let What::DepthView(v) = &o.what else {
                return Err("not a depth view".into());
            };
            let depth = (flags & CLEAR_DEPTH != 0).then_some(depth.clamp(0.0, 1.0));
            let stencil = (flags & CLEAR_STENCIL != 0 && formats::view_format(v.format)?.has_stencil()).then_some(stencil);
            if depth.is_none() && stencil.is_none() {
                return Ok(());
            }
            c.clear(o, None, depth, stencil)
        });
    }
}
host_fn! {
    pub fn copy_region(_this: u64, to: u64, part: u32, x: u32, y: u32, z: u32, from: u64, from_part: u32, bounds: u64) {
        unless_skipped("CopySubresourceRegion", |c| {
            let at = MTLOrigin { x: x as usize, y: y as usize, z: z as usize };
            // SAFETY: the game gives two resources, and a box or null.
            unsafe {
                c.copy_part(
                    (Object::at(to)?, part as usize, at),
                    (Object::at(from)?, from_part as usize, load(bounds)),
                )
            }
        });
    }
}
host_fn! {
    pub fn copy_resource(_this: u64, to: u64, from: u64) {
        // SAFETY: the game gives two resources.
        unless_skipped("CopyResource", |c| unsafe { c.copy_all(Object::at(to)?, Object::at(from)?) });
    }
}
host_fn! {
    pub fn update_resource(_this: u64, to: u64, part: u32, bounds: u64, data: u64, row: u32, slice: u32) {
        // SAFETY: the game gives a resource.
        let o = sure("UpdateSubresource", unsafe { Object::at(to) });
        record("UpdateSubresource", |c| match c.state.skip {
            true => Ok(()),
            // SAFETY: and a box or null, and the bytes for it.
            false => unsafe { c.update(o, part as usize, load(bounds), data, row, slice) },
        });
    }
}
host_fn! {
    pub fn set_min_lod(_this: u64, resource: u64, lod: f32) {
        with("SetResourceMinLOD", |c| {
            // SAFETY: the game gives a resource.
            let o = unsafe { Object::at(resource) }?;
            o.what.texture()?.live.borrow_mut().min_lod = lod.max(0.0);
            c.dirty |= dirty::OTHERS | dirty::OTHERS << PS;
            Ok(())
        });
    }
}
host_fn! {
    pub fn generate_mips(_this: u64, view: u64) {
        with("GenerateMips", |c| {
            // SAFETY: the game gives a shader view.
            let o = unsafe { Object::at(view) }?;
            let v = o.what.view()?;
            let t = v.of.what.texture()?;
            if t.misc & crate::abi::MISC_MIPS == 0 {
                return Ok(()); // as Direct3D: nothing happens without the flag
            }
            let crate::resource::Seen::Texture { range, .. } = &v.seen else {
                return Err("not a texture".into());
            };
            if range.mips > 1 {
                let e = c.copies()?;
                let plain = v.plain(&mut c.gpu)?;
                c.gpu.access(&t.hazard,MTLStages::Blit,true);
                // SAFETY: a colour target with more than one level.
                unsafe { e.generateMipmapsForTexture(&plain) };
                t.live.borrow_mut().used.fill(c.gpu.serial);
            }
            Ok(())
        });
    }
}
host_fn! {
    pub fn get_min_lod(_this: u64, resource: u64) -> f32 {
        // SAFETY: the game gives a resource.
        with("GetResourceMinLOD", |_| Ok(unsafe { Object::at(resource) }?.what.texture()?.live.borrow().min_lod))
    }
}

host_fn! {
    pub fn begin(_this: u64, query: u64) {
        // SAFETY: the game gives a query.
        with("Begin", |c| c.begin_query(unsafe { Object::keep(query) }?.ok_or("no query")?));
    }
}
host_fn! {
    pub fn end(_this: u64, query: u64) {
        // SAFETY: the game gives a query.
        with("End", |c| c.end_query(unsafe { Object::keep(query) }?.ok_or("no query")?));
    }
}
host_fn! {
    pub fn get_data(_this: u64, query: u64, out: u64, len: u32, flags: u32) -> u32 {
        loop {
            let (status, wait) = record("GetData", |c| {
                // SAFETY: the game gives a query and room for `len` bytes, or null.
                unsafe {
                    let o = Object::at(query)?;
                    let q = o.what.query()?;
                    let wide = q.desc.kind == QUERY_OCCLUSION;
                    if out != 0 && len != if wide { 8 } else { 4 } {
                        return Err(format!("{len} bytes for D3D11_QUERY {}", q.desc.kind));
                    }
                    let flush = flags & GETDATA_DONOTFLUSH == 0;
                    let Some(sum) = c.query_result(o, flush)? else {
                        return Ok((S_FALSE, c.asks_again(o)?.filter(|_| flush)));
                    };
                    match q.desc.kind {
                        QUERY_OCCLUSION => store(out, sum),
                        QUERY_EVENT => store(out, 1u32),
                        _ => store(out, u32::from(sum != 0)),
                    }
                    Ok((S_OK, None))
                }
            });
            let Some(serial) = wait else { return status };
            // The game asks in a circle. As in `Map`: without the lock and without the turn.
            let l = layer();
            let mut waited = Ok(());
            (l.game.blocking)(&mut || waited = gpu::wait(&l.event, serial));
            sure("GetData", waited);
        }
    }
}
host_fn! {
    /// Halo 3's one predicate is a hint (`D3D11_QUERY_MISC_PREDICATEHINT`): skipping draws is allowed, not demanded, and
    /// the original on this Mac does not skip either. Halo 2's are no hints and are obeyed: Metal has nothing like it, so
    /// the answer is waited for here. While it equals `value`, everything that would write a picture is left out.
    pub fn predication(_this: u64, predicate: u64, value: u32) {
        let method = "SetPredication";
        // SAFETY: the game gives a predicate or null.
        let o = sure(method, unsafe { Object::keep(predicate) });
        let binding = match &o {
            Some(o) => sure(method, o.what.query()).desc.misc & 1 == 0,
            None => false,
        };
        let mut skip = false;
        while let (true, Some(o)) = (binding, &o) {
            let (answer, serial) = record(method, |c| {
                let answer = c.query_result(o, true)?;
                Ok((answer, o.what.query()?.live.borrow().ended.unwrap_or(0)))
            });
            if let Some(sum) = answer {
                skip = (sum != 0) == (value != 0);
                break;
            }
            // As in `Map`: without the lock and without the turn.
            let l = layer();
            let mut waited = Ok(());
            (l.game.blocking)(&mut || waited = gpu::wait(&l.event, serial));
            sure(method, waited);
        }
        with(method, |c| {
            c.state.predicate = o;
            c.state.skip = skip;
            Ok(())
        });
    }
}

host_fn! {
    pub fn clear_state(_this: u64) {
        with("ClearState", |c| {
            c.clear_state();
            Ok(())
        });
    }
}
host_fn! {
    pub fn flush(_this: u64) {
        record("Flush", |c| c.submit().map(drop));
    }
}
host_fn! {
    /// `D3D11_DEVICE_CONTEXT_IMMEDIATE`
    pub fn context_type(_this: u64) -> u32 {
        0
    }
}
host_fn! {
    pub fn context_flags(_this: u64) -> u32 {
        0
    }
}

// --- What is bound, for a game that puts it back later. Every object is given with a reference of its own. ---

/// # Safety
/// The game gives `count` things of this kind.
unsafe fn relist<T: Copy>(list: &mut Vec<T>, count: u32, at: u64) {
    list.clear();
    // SAFETY: the caller's promise.
    list.extend((0..count.min(16)).filter_map(|i| unsafe { entry::<T>(at, i) }));
}

/// Writes place `i` of an array of the game, unless it does not want it.
///
/// # Safety
/// `array` is null or has more than `i` places for a `T`.
unsafe fn tell<T: Copy>(array: u64, i: u32, value: T) {
    if array != 0 {
        // SAFETY: the caller's promise.
        unsafe { store(array + u64::from(i) * size_of::<T>() as u64, value) };
    }
}

/// # Safety
/// `array` is null or has more than `i` places for a pointer.
unsafe fn hand(array: u64, i: u32, o: Option<&Arc<Object>>) {
    if array != 0 {
        let address = o.map_or(0, |o| {
            o.add_ref();
            o.address()
        });
        // SAFETY: the caller's promise.
        unsafe { tell(array, i, address) };
    }
}

macro_rules! told {
    ($($shader:ident $views:ident $samplers:ident $constants:ident $stage:ident $name:literal;)*) => {$(
        host_fn! {
            pub fn $shader(_this: u64, out: u64, _instances: u64, count: u64) {
                with(concat!($name, "GetShader"), |c| {
                    // SAFETY: the game gives a place for each, or null. There are never class instances.
                    unsafe {
                        hand(out, 0, c.state.stages[$stage].shader.as_ref());
                        tell(count, 0, 0u32);
                    }
                    Ok(())
                });
            }
        }
        told!(@slots $views views $stage $name "GetShaderResources");
        told!(@slots $samplers samplers $stage $name "GetSamplers");
        told!(@slots $constants constants $stage $name "GetConstantBuffers");
    )*};
    (@slots $function:ident $slots:ident $stage:ident $name:literal $method:literal) => {
        host_fn! {
            pub fn $function(_this: u64, start: u32, count: u32, out: u64) {
                with(concat!($name, $method), |c| {
                    for i in 0..count {
                        let o = c.state.stages[$stage].$slots.get((start + i) as usize);
                        // SAFETY: the game gives `count` places.
                        unsafe { hand(out, i, o.and_then(Option::as_ref)) };
                    }
                    Ok(())
                });
            }
        }
    };
}
told! {
    get_vs_shader get_vs_views get_vs_samplers get_vs_constants VS "VS";
    get_ps_shader get_ps_views get_ps_samplers get_ps_constants PS "PS";
    get_cs_shader get_cs_views get_cs_samplers get_cs_constants CS "CS";
    get_hs_shader get_hs_views get_hs_samplers get_hs_constants HS "HS";
    get_ds_shader get_ds_views get_ds_samplers get_ds_constants DS "DS";
}
macro_rules! asked {
    ($($(#[$note:meta])* $function:ident $method:literal ($($arg:ident: $kind:ty),*) |$s:ident| $body:block)*) => {$(
        host_fn! {
            $(#[$note])*
            pub fn $function(_this: u64, $($arg: $kind),*) {
                with($method, |c| {
                    let $s = &c.state;
                    // SAFETY: the game gives a place for each answer, or null.
                    unsafe { $body }
                    Ok(())
                });
            }
        }
    )*};
}
asked! {
    get_input_layout "IAGetInputLayout" (out: u64) |s| { hand(out, 0, s.layout.as_ref()); }
    get_vertex_buffers "IAGetVertexBuffers" (start: u32, count: u32, buffers: u64, strides: u64, offsets: u64) |s| {
        for i in 0..count {
            let v = s.vertices.get((start + i) as usize).ok_or("more than 32 slots")?;
            hand(buffers, i, v.buffer.as_ref());
            tell(strides, i, v.stride);
            tell(offsets, i, v.offset);
        }
    }
    get_index_buffer "IAGetIndexBuffer" (out: u64, format: u64, offset: u64) |s| {
        let (o, f, at) = s.indices.as_ref().map_or((None, 0, 0), |(o, f, at)| (Some(o), *f, *at));
        hand(out, 0, o);
        tell(format, 0, f);
        tell(offset, 0, at);
    }
    get_topology "IAGetPrimitiveTopology" (out: u64) |s| { tell(out, 0, s.topology); }
    get_render_targets "OMGetRenderTargets" (count: u32, colors: u64, depth: u64) |s| {
        for i in 0..count {
            hand(colors, i, s.colors.get(i as usize).and_then(Option::as_ref));
        }
        hand(depth, 0, s.depth.as_ref());
    }
    get_blend_state "OMGetBlendState" (out: u64, factor: u64, mask: u64) |s| {
        hand(out, 0, s.blend.as_ref());
        tell(factor, 0, s.blend_factor);
        tell(mask, 0, s.sample_mask);
    }
    get_depth_state "OMGetDepthStencilState" (out: u64, stencil_ref: u64) |s| {
        hand(out, 0, s.depth_state.as_ref());
        tell(stencil_ref, 0, s.stencil_ref);
    }
    get_rasterizer_state "RSGetState" (out: u64) |s| { hand(out, 0, s.rasterizer.as_ref()); }
    get_viewports "RSGetViewports" (count: u64, out: u64) |s| { tell_all(count, out, &s.viewports); }
    get_scissors "RSGetScissorRects" (count: u64, out: u64) |s| { tell_all(count, out, &s.scissors); }
}
/// The count goes in as the room there is and comes back as how many are set; places beyond that become 0.
///
/// # Safety
/// `count` is null or a number, and `out` null or as many places as that number says.
unsafe fn tell_all<T: Plain>(count: u64, out: u64, all: &[T]) {
    // SAFETY: the caller's promise.
    unsafe {
        let room: u32 = entry(count, 0).unwrap_or(0);
        for i in 0..room.min(16) {
            let none = || std::mem::zeroed::<T>(); // numbers only, so 0 is one of its values
            tell(out, i, all.get(i as usize).copied().unwrap_or_else(none));
        }
        tell(count, 0, all.len() as u32);
    }
}

methods! { pub(crate) CONTEXT = "ID3D11DeviceContext" {
    QueryInterface: query_interface, AddRef: add_ref, Release: release_object, GetDevice: get_device,
    GetPrivateData: get_private_data, SetPrivateData: set_private_data, SetPrivateDataInterface: set_private_interface,
    VSSetConstantBuffers: vs_constants, PSSetShaderResources: ps_views, PSSetShader: ps_shader,
    PSSetSamplers: ps_samplers, VSSetShader: vs_shader, DrawIndexed: draw_indexed, Draw: draw, Map: map, Unmap: unmap,
    PSSetConstantBuffers: ps_constants, IASetInputLayout: input_layout, IASetVertexBuffers: vertex_buffers,
    IASetIndexBuffer: index_buffer, DrawIndexedInstanced: draw_indexed_instanced, DrawInstanced: draw_instanced,
    GSSetConstantBuffers: gs_many, GSSetShader: gs_shader, IASetPrimitiveTopology: topology,
    VSSetShaderResources: vs_views, VSSetSamplers: vs_samplers, Begin: begin, End: end, GetData: get_data,
    SetPredication: predication, GSSetShaderResources: gs_many, GSSetSamplers: gs_many,
    OMSetRenderTargets: render_targets, OMSetRenderTargetsAndUnorderedAccessViews: render_targets_and_writable, OMSetBlendState: blend_state,
    OMSetDepthStencilState: depth_state, SOSetTargets: -, DrawAuto: -, DrawIndexedInstancedIndirect: -,
    DrawInstancedIndirect: draw_instanced_indirect, Dispatch: dispatch, DispatchIndirect: -, RSSetState: rasterizer_state,
    RSSetViewports: viewports, RSSetScissorRects: scissors, CopySubresourceRegion: copy_region,
    CopyResource: copy_resource, UpdateSubresource: update_resource, CopyStructureCount: -,
    ClearRenderTargetView: clear_target, ClearUnorderedAccessViewUint: clear_writable_uint, ClearUnorderedAccessViewFloat: -,
    ClearDepthStencilView: clear_depth, GenerateMips: generate_mips, SetResourceMinLOD: set_min_lod,
    GetResourceMinLOD: get_min_lod, ResolveSubresource: -, ExecuteCommandList: -, HSSetShaderResources: hs_views,
    HSSetShader: hs_shader, HSSetSamplers: hs_samplers, HSSetConstantBuffers: hs_constants, DSSetShaderResources: ds_views,
    DSSetShader: ds_shader, DSSetSamplers: ds_samplers, DSSetConstantBuffers: ds_constants, CSSetShaderResources: cs_views,
    CSSetUnorderedAccessViews: cs_writable, CSSetShader: cs_shader, CSSetSamplers: cs_samplers,
    CSSetConstantBuffers: cs_constants, VSGetConstantBuffers: get_vs_constants, PSGetShaderResources: get_ps_views, PSGetShader: get_ps_shader,
    PSGetSamplers: get_ps_samplers, VSGetShader: get_vs_shader, PSGetConstantBuffers: get_ps_constants, IAGetInputLayout: get_input_layout, IAGetVertexBuffers: get_vertex_buffers,
    IAGetIndexBuffer: get_index_buffer, GSGetConstantBuffers: -, GSGetShader: -, IAGetPrimitiveTopology: get_topology, VSGetShaderResources: get_vs_views,
    VSGetSamplers: get_vs_samplers, GetPredication: -, GSGetShaderResources: -, GSGetSamplers: -, OMGetRenderTargets: get_render_targets,
    OMGetRenderTargetsAndUnorderedAccessViews: -, OMGetBlendState: get_blend_state, OMGetDepthStencilState: get_depth_state, SOGetTargets: -,
    RSGetState: get_rasterizer_state, RSGetViewports: get_viewports, RSGetScissorRects: get_scissors, HSGetShaderResources: get_hs_views, HSGetShader: get_hs_shader, HSGetSamplers: get_hs_samplers,
    HSGetConstantBuffers: get_hs_constants, DSGetShaderResources: get_ds_views, DSGetShader: get_ds_shader, DSGetSamplers: get_ds_samplers, DSGetConstantBuffers: get_ds_constants,
    CSGetShaderResources: get_cs_views, CSGetUnorderedAccessViews: -, CSGetShader: get_cs_shader, CSGetSamplers: get_cs_samplers, CSGetConstantBuffers: get_cs_constants,
    ClearState: clear_state, Flush: flush, GetType: context_type, GetContextFlags: context_flags, FinishCommandList: -,
} }
const _: () = assert!(CONTEXT.len() == 115);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plane_that_is_only_read_may_be_read() {
        // Depth, seen as format 21 or 46, and stencil, as 22 or 47.
        for (format, flags, writes) in [
            (21, 0, true),
            (21, 1, false),
            (21, 2, true),
            (46, 3, false),
            (22, 1, true),
            (47, 2, false),
        ] {
            assert_eq!(
                writes_what_it_reads(format, flags),
                writes,
                "{format} {flags}"
            );
        }
    }

    #[test]
    fn read_only_depth_survives_unrelated_or_stencil_only_clears() {
        let key = TargetKey {
            texture: 1,
            format: 45,
            range: Range {
                mip: 0,
                mips: 1,
                slice: 0,
                slices: 1,
            },
        };
        assert!(!writes_what_it_reads(46, 1));
        assert_eq!(discarded_planes(key, key, 0), 0);
        assert_eq!(discarded_planes(key, key, CLEAR_STENCIL), CLEAR_STENCIL);
        assert_eq!(
            discarded_planes(key, TargetKey { texture: 2, ..key }, CLEAR_DEPTH),
            0
        );
        assert_eq!(discarded_planes(key, key, CLEAR_DEPTH), CLEAR_DEPTH);
    }

    #[test]
    fn indices_spread_from_the_lowest_to_the_highest() {
        let of = |all: &[u32], strip| spread(all.iter().copied(), strip, 0xffff);
        assert_eq!(of(&[7, 3, 0xffff, 9], true), (3, 9));
        assert_eq!(of(&[7, 3, 0xffff, 9], false), (3, 0xffff));
        assert_eq!(of(&[0xffff], true), (0, 0));
        assert_eq!(of(&[], false), (0, 0));
        assert_eq!(of(&[0], true), (0, 0));
    }

    /// Keys that differ in one number only must not end in one place of the map.
    #[test]
    fn quick_numbers_of_close_keys_differ() {
        use std::{collections::BTreeSet, hash::BuildHasher};
        let hasher = BuildHasherDefault::<Quick>::default();
        let key = |n: [u32; 4]| hasher.hash_one(n);
        let mut low = BTreeSet::new();
        for i in 0..4096u32 {
            low.insert(key([i, 7, 0, 0]) & 0xffff);
            low.insert(key([7, i, 1, 0]) & 0xffff);
        }
        assert!(low.len() > 7000, "{} places for 8192 keys", low.len());
    }

    #[test]
    fn scissors_stay_inside() {
        let r = |left, top, right, bottom| Rect {
            left,
            top,
            right,
            bottom,
        };
        let s = scissor(r(-5, 10, 2000, 400), 960, 360).expect("not empty");
        assert_eq!((s.x, s.y, s.width, s.height), (0, 10, 960, 350));
        assert!(scissor(r(5, 5, 5, 90), 960, 360).is_none());
        assert!(scissor(r(970, 0, 990, 9), 960, 360).is_none());
    }

    #[test]
    fn parts_of_textures_collide_only_where_they_meet() {
        let r = |mip, mips, slice, slices| Range {
            mip,
            mips,
            slice,
            slices,
        };
        assert!(overlap(r(0, 4, 0, 1), r(3, 1, 0, 1)));
        assert!(!overlap(r(0, 3, 0, 1), r(3, 1, 0, 1)));
        assert!(!overlap(r(0, 1, 0, 2), r(0, 1, 2, 1)));
    }
}

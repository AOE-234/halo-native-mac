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
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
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

/// Who may touch the game's picture when, for a queue that Metal does not watch over, such as a Metal 4 queue.
///
/// Picture `n` is read after `ready` has reached `n + 1`, and may be drawn over once `copied` has reached `n + 1`. So
/// the numbers of the pictures must rise. A picture whose `ready` never comes holds up everything after it.
pub struct Order {
    pub ready: Retained<SharedEvent>,
    pub copied: Retained<SharedEvent>,
}

/// What a presenter is made with.
pub struct Setup {
    /// Copies run on this queue. If the game's pictures are drawn on the same queue, Metal keeps the order by itself.
    /// Otherwise either wait for a picture to be finished before handing it over, or set `order`.
    pub queue: Retained<Queue>,
    pub order: Option<Order>,
    pub mode: Mode,
    pub width: u32,
    pub height: u32,
    /// What the screen runs at. Not used off screen.
    pub hz: f64,
    /// The game's picture: `RGBA8Unorm` (Halo 3's) or `BGRA8Unorm`.
    pub format: MTLPixelFormat,
    /// The pipeline of [`convert_descriptor`], if the app's archive has it. `None` builds it now, before the menu.
    pub convert: Option<Retained<Pipeline>>,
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
            order: None,
            mode: Mode::default(),
            width: 3840,
            height: 2160,
            hz: 120.0,
            format: MTLPixelFormat::RGBA8Unorm,
            convert: None,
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
    /// Graphics errors `present` has already returned.
    errors_told: u64,
}

pub struct MetalPresenter {
    queue: Retained<Queue>,
    order: Option<Order>,
    way: Way,
    mode: Mode,
    /// Shortest time on screen, in the mode that has one.
    hold: Option<f64>,
    width: u32,
    height: u32,
    format: MTLPixelFormat,
    log: Arc<FrameLog>,
    timestamps: bool,
    state: Mutex<State>,
}

// SAFETY: Metal's queues, pipelines, events and textures may be used from any thread. CAMetalLayer lets another thread
// take drawables; `state` lets one thread at a time do it, and nobody changes the layer's settings after `on_screen`
// except `GameWindow::open`, which the start order in lib.rs puts before the first picture.
unsafe impl Send for MetalPresenter {}
// SAFETY: as above.
unsafe impl Sync for MetalPresenter {}

fn error(what: impl Into<String>) -> HostError {
    HostError(what.into())
}

/// The pipeline for pictures that cannot be plainly copied, in full, so that it can be built ahead into an archive.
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
    layer.setOpaque(setup.mode.opaque());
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
            // The composited mode needs alpha 1, which a plain copy does not give.
            MTLPixelFormat::BGRA8Unorm if setup.mode.opaque() => Way::Copy,
            MTLPixelFormat::BGRA8Unorm | MTLPixelFormat::RGBA8Unorm => {
                Way::Convert(match &setup.convert {
                    Some(built) => built.clone(),
                    None => device
                        .newRenderPipelineStateWithDescriptor_error(&*convert_descriptor(&device)?)
                        .map_err(|e| error(format!("hn-present's pipeline: {e}")))?,
                })
            }
            other => {
                return Err(error(format!(
                    "pictures in Metal format {} cannot be shown",
                    other.0
                )));
            }
        };
        let target = target(&device, &setup, &way)?;
        let this = Self {
            way,
            mode: setup.mode,
            hold,
            width: setup.width,
            height: setup.height,
            format: setup.format,
            log: Arc::new(FrameLog::new(setup.log_room)),
            timestamps: setup.log_room != 0,
            state: Mutex::new(State {
                target,
                errors_told: 0,
            }),
            order: setup.order,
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

    fn wait_for(&self, cb: &CommandBuffer, number: u64) {
        if let Some(o) = &self.order {
            cb.encodeWaitForEvent_value((*o.ready).as_ref(), number + 1);
        }
    }
    fn announce(&self, cb: &CommandBuffer, number: u64) {
        if let Some(o) = &self.order {
            cb.encodeSignalEvent_value((*o.copied).as_ref(), number + 1);
        }
    }

    /// Shows a picture at the next free refresh; may wait for the screen. When `present` returns, the command that reads
    /// `picture` is on its way: see [`Setup::queue`] for when it may be drawn over.
    ///
    /// Without a drawable (a hidden window) the picture is dropped, which the log and [`Counts::no_drawable`] show. A
    /// graphics error of an *earlier* picture is returned here, once, because Metal reports it late; this one is shown.
    pub fn present_texture(&self, picture: &Texture, info: FrameInfo) -> HostResult<()> {
        self.present_inner(picture, info, false)
    }
    fn present_inner(&self, picture: &Texture, info: FrameInfo, borrowed: bool) -> HostResult<()> {
        self.check(picture)?;
        let mut state = self.lock();
        let earlier = self.tell_errors(&mut state);
        autoreleasepool(|_| match &mut state.target {
            Target::Screen(layer) => {
                let (next, asked) = self.take_drawable(layer);
                let cb = self.command_buffer()?;
                self.wait_for(&cb, info.number);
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
                    }
                    self.announce(&cb, info.number);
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
                self.wait_for(&cb, info.number);
                self.encode(&cb, picture, &off.target)?;
                self.announce(&cb, info.number);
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
            return Ok(());
        };
        let new = errors - state.errors_told;
        state.errors_told = errors;
        Err(error(format!(
            "{new} earlier pictures failed on the graphics chip: {last}"
        )))
    }

    fn take_drawable(&self, layer: &CAMetalLayer) -> (Option<NextDrawable>, f64) {
        let asked = now();
        let next = if layer.isHidden() {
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
        match &self.lock().target {
            Target::Screen(layer) => autoreleasepool(|_| self.take_drawable(layer).0),
            Target::OffScreen(_) => None,
        }
    }

    /// Shows a drawable the caller has drawn into with `cb`, and commits `cb`. All encoders are ended, and alpha is 1
    /// everywhere. [`Order`] is not used here: the caller has the command buffer.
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
        if self.timestamps {
            let log = self.log.clone();
            let shown = RcBlock::new(move |d: NonNull<ProtocolObject<dyn MTLDrawable>>| {
                // SAFETY: Metal passes a live drawable.
                let at = unsafe { d.as_ref() }.presentedTime();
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

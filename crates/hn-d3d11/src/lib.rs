//! Direct3D 11 and DXGI as the seven games call them, answered with Metal 4.
//!
//! * [`com`]: objects in game memory with method tables. A method that is not written ends the program with exit code 70
//!   and its name. So does anything a game asks for that cannot be done exactly.
//! * [`archive`]: pipelines come ready-built or not at all; a missing one ends the program with exit code 71, or its
//!   drawing is left out where [`Direct3D::leave_out`] was called.
//! * `device`, `resource`: making buffers, textures, views, shaders and states.
//! * `context`: what is bound, and draws, dispatches, copies, clears, maps and queries.
//! * `gpu`: the Metal 4 queue.
//! * [`dxgi`]: factory, adapter and swap chain. Every finished picture goes to an [`hn_abi::Presenter`]; [`PresentWith`]
//!   makes one from a closure.
//!
//! Which methods: first read from the calls in `halo3.dll` itself, through its device (`0x1846bb830`, `0x1846bba28`), context
//! (`0x1846bb828`), swap chain (`0x1846bb878`) and DXGI factory (`0x1846bb860`) pointers.
//!
//! Mapped pointers always belong to game memory. Metal shares the game's dedicated staging pages. A dynamic buffer of
//! up to 256 KB mapped with DISCARD is written into a page that the GPU reads directly; otherwise draws take a snapshot,
//! only of the range they read.
#![deny(unsafe_op_in_unsafe_fn)]

pub mod abi;
pub mod archive;
pub mod com;
mod context;
mod device;
pub mod dxgi;
pub mod formats;
mod gpu;
mod metal;
mod resource;
pub mod uploads;
pub use context::{SPARED, dynamic_blocks, staging, swap_dynamic, touch_dynamic, write_discard};
pub use device::PATCH_SHADERS;
pub mod shader;

use archive::Bindings;
use com::{GameSide, Lock, Object, Pool, TABLES, What};
use context::Core;
pub use context::own_pipelines;
use hn_abi::{
    D3D11Backend, HostError, HostResult, Presenter, ShaderArchive,
    services::{Frame, FrameRecord, GraphicsObjects},
};
use objc2_foundation::NSError;
use objc2_metal::MTLCreateSystemDefaultDevice;
use std::sync::{Arc, Mutex, OnceLock, atomic::Ordering::Relaxed};

/// Why something was refused, in a sentence a person can read.
pub type Res<T> = Result<T, String>;

pub(crate) fn say(e: &NSError) -> String {
    format!("{} {}: {}", e.domain(), e.code(), e.localizedDescription())
}

pub(crate) struct Layer {
    pub game: GameSide,
    /// Game addresses of the method tables.
    pub tables: [u64; TABLES.len()],
    pub pool: Mutex<Pool>,
    pub core: Lock<Core>,
    /// For waiting without the lock.
    pub event: gpu::Event,
    pub times: gpu::Times,
    pub pictures: dxgi::Pictures,
    objects: OnceLock<[Arc<Object>; 2]>,
}
// SAFETY: the event may be used from any thread; everything else has its own lock or never changes.
unsafe impl Send for Layer {}
// SAFETY: as above.
unsafe impl Sync for Layer {}

static LAYER: OnceLock<Layer> = OnceLock::new();

pub(crate) fn layer() -> &'static Layer {
    LAYER
        .get()
        .expect("Direct3D is made before anything calls it")
}

impl Layer {
    pub fn device(&self) -> &Object {
        &self.objects.get().expect("made together with the layer")[0]
    }
    pub fn context(&self) -> &Object {
        &self.objects.get().expect("made together with the layer")[1]
    }
}

/// Direct3D for one program. There can be only one: the game's objects find it without being told.
pub struct Direct3D(());

impl Direct3D {
    /// `bindings` belongs to the archive that [`create`](D3D11Backend::create) will get.
    pub fn new(game: GameSide, bindings: &'static dyn Bindings) -> HostResult<Self> {
        let error = |e: String| HostError(e);
        let metal = MTLCreateSystemDefaultDevice()
            .ok_or_else(|| error("this Mac has no Metal device".into()))?;
        let entries: usize = TABLES.iter().map(|t| t.len()).sum();
        let mut at = (game.allocate)(8 * entries)?.cast::<u64>();
        let tables = TABLES.map(|table| {
            let start = at.as_ptr() as u64;
            for method in table {
                // SAFETY: room for every entry was asked for.
                unsafe {
                    at.write((game.address_of)(method));
                    at = at.add(1);
                }
            }
            start
        });
        let core = Core::new(metal, bindings).map_err(error)?;
        let made = Layer {
            game,
            tables,
            pool: Mutex::new(Pool::new()),
            event: core.gpu.event.clone(),
            times: core.gpu.times.clone(),
            core: Lock::new(core),
            pictures: dxgi::Pictures::default(),
            objects: OnceLock::new(),
        };
        if LAYER.set(made).is_err() {
            return Err(error("Direct3D was made twice".into()));
        }
        let keep = |what| -> Res<Arc<Object>> {
            let address = Object::create(what)?;
            // SAFETY: just made. The first reference is never given back, so both live as long as the program.
            Ok(unsafe { Object::keep(address) }?.expect("not null"))
        };
        let objects = [
            keep(What::Device).map_err(error)?,
            keep(What::Context).map_err(error)?,
        ];
        assert!(layer().objects.set(objects).is_ok());
        Ok(Self(()))
    }

    /// What may be done in a shorter way for this engine. Without it, everything is done as the game asks.
    pub fn take_shortcuts(&self, known: &'static hn_abi::pipeline::Shortcuts) {
        layer().core.lock().shortcuts = known;
    }

    /// From here on a drawing that cannot be made, because its pipeline was not built ahead or because something left over
    /// from another drawing is bound, is left out, and `tell` hears of each kind once. Nothing is compiled, and nothing is
    /// drawn in its place. Without this it ends the program, as every check wants it. A missing compute step always does:
    /// what it did not work out would be read by a later drawing.
    pub fn leave_out(&self, tell: impl Fn(&str) + Send + 'static) {
        layer().core.lock().leave_out(Box::new(tell));
    }

    /// For three seconds of play nothing has reached the picture that is shown, and a drawing that should have was left
    /// out. Until something reaches it again.
    pub fn is_blind(&self) -> bool {
        layer().pictures.blind.load(Relaxed)
    }

    /// Has `source` asked, on the game's own thread, at every `Present`: the step the finished picture shows. In place of
    /// [`begin_game_step`](D3D11Backend::begin_game_step), for an app that can read the engine's clock but is not told
    /// when a step begins. Only once.
    pub fn ask_for_step(&self, source: fn() -> u64) -> HostResult<()> {
        match layer().pictures.ask_for_step(source) {
            true => Ok(()),
            false => Err(HostError("the pictures have their clock already".into())),
        }
    }
}

impl D3D11Backend for Direct3D {
    fn create(
        &self,
        width: u32,
        height: u32,
        archive: &'static dyn ShaderArchive,
        presenter: &'static dyn Presenter,
    ) -> HostResult<GraphicsObjects> {
        let l = layer();
        l.core.lock().archive = Some(archive);
        l.pictures.start(presenter)?;
        let swap_chain = objc2::rc::autoreleasepool(|_| dxgi::create_swap_chain(width, height, 28))
            .map_err(HostError)?;
        l.device().add_ref();
        l.context().add_ref();
        Ok(GraphicsObjects {
            device: l.device().address(),
            context: l.context().address(),
            swap_chain,
        })
    }

    fn begin_game_step(&self, step: u64) {
        layer().pictures.begin_game_step(step);
    }

    fn finish(&self) {
        let l = layer();
        let serial = l.core.lock().submit();
        com::sure("finish", serial.and_then(|s| gpu::wait(&l.event, s)));
        l.pictures.wait_until_shown();
    }
}

/// A [`Presenter`] from a closure, for programs without a window.
pub struct PresentWith<F>(pub F);

impl<F: Fn(Frame) -> HostResult<()> + Send + Sync> Presenter for PresentWith<F> {
    fn present(&self, frame: Frame) -> HostResult<()> {
        (self.0)(frame)
    }
    fn take_log(&self) -> Vec<FrameRecord> {
        vec![]
    }
}

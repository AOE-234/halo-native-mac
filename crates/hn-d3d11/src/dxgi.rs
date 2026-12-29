//! DXGI: GetBuffer keeps one game identity, while its storage rotates through
//! three resident textures. The presenter owns a slot until it finishes reading.
#[path = "frame_order.rs"]
mod frame_order;
use crate::{
    Res,
    abi::*,
    com::{
        FACTORY as FACTORY_ID, FACTORY1, Object, TEXTURE2D, What, add_ref, locked, methods,
        query_interface, release, release_object, sure,
    },
    gpu::{self, ENCODING},
    layer,
    resource::*,
};
use frame_order::Signal;
use hn_abi::{HostFunction, HostResult, Presenter, host_fn, services::Frame};
use objc2::runtime::ProtocolObject as Obj;
use objc2_metal::MTLDevice;
use std::io::Write as _;
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    ptr::NonNull,
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

const PICTURES: usize = 3;

/// The textures that finished pictures lie in.
struct Outputs {
    /// Keep all allocations resident, including across ResizeBuffers.
    back: Arc<Object>,
    free: Mutex<VecDeque<Slot>>,
    freed: Condvar,
}
struct Slot {
    index: usize,
    copied: Option<(gpu::Event, u64)>,
}
// SAFETY: Metal shared events are thread-safe.
unsafe impl Send for Slot {}
struct Chain {
    /// What `GetBuffer(0)` gives: always the same texture, until the size changes.
    back: Arc<Object>,
    outputs: Arc<Outputs>,
    windowed: u32,
    window: u64,
}

pub(crate) struct SwapChain(RefCell<Chain>);

struct Job {
    outputs: Arc<Outputs>,
    which: usize,
    texture: gpu::MetalTexture,
    serial: u64,
    size: (u32, u32),
    number: u64,
    step: u64,
    encode: Duration,
}

// SAFETY: Metal textures are thread-safe. The slot is held until presentation returns.
unsafe impl Send for Job {}

#[derive(Default)]
struct Queue {
    jobs: Mutex<(VecDeque<Job>, usize)>,
    changed: Condvar,
}

/// Adds up what the GPU did for each picture: all submissions after the last picture's, up to its own. Metal tells the
/// times a moment after the work is done, so a picture may have to wait for them.
#[derive(Default)]
struct Drawn {
    /// Times of submissions no picture has taken yet.
    known: BTreeMap<u64, (f64, f64)>,
    /// Pictures without their time: number and last submission.
    open: VecDeque<(u64, u64)>,
    /// The last submission that was counted, and when the GPU ended it.
    counted: u64,
    until: f64,
}
impl Drawn {
    /// The pictures whose time is known now, oldest first.
    fn add(&mut self, told: Vec<(u64, f64, f64)>) -> Vec<(u64, Duration)> {
        self.known.extend(
            told.into_iter()
                .map(|(serial, from, to)| (serial, (from, to))),
        );
        let mut done = vec![];
        while let Some(&(number, last)) = self.open.front() {
            let missing = |s: &u64| !self.known.contains_key(s);
            if (self.counted + 1..=last).any(|s| missing(&s)) {
                break;
            }
            self.open.pop_front();
            let mut seconds = 0.0;
            while self.counted < last {
                self.counted += 1;
                let Some((from, to)) = self.known.remove(&self.counted) else {
                    break;
                };
                // Two submissions may overlap. What both used counts once.
                seconds += (to - from.max(self.until)).max(0.0);
                self.until = self.until.max(to);
            }
            let time = Duration::try_from_secs_f64(seconds).unwrap_or_default();
            done.push((number, time));
        }
        done
    }
}

/// The way of the pictures to the presenter.
#[derive(Default)]
pub(crate) struct Pictures {
    queue: Arc<Queue>,
    started: OnceLock<()>,
    step: AtomicU64,
    /// Asked at every `Present`, if the app set one.
    ask_step: OnceLock<fn() -> u64>,
    number: AtomicU64,
    /// The players see nothing, because something was left out.
    pub blind: AtomicBool,
}

impl Pictures {
    pub fn start(&self, presenter: &'static dyn Presenter) -> HostResult<()> {
        if self.started.set(()).is_err() {
            return Err(hn_abi::HostError(
                "the pictures already have a presenter".into(),
            ));
        }
        let queue = self.queue.clone();
        let thread = std::thread::Builder::new().name("hn-d3d11 pictures".into());
        let run = move || {
            unsafe extern "C" {
                fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
            }
            const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
            // SAFETY: sets the QoS of the calling thread only.
            if unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) } != 0 {
                let _ = writeln!(
                    std::io::stderr(),
                    "[d3d11] macOS refused interactive picture priority"
                );
            }
            let mut drawn = Drawn::default();
            loop {
                let job = {
                    let mut jobs = locked(&queue.jobs);
                    loop {
                        match jobs.0.pop_front() {
                            Some(j) => break j,
                            None => {
                                jobs = queue
                                    .changed
                                    .wait(jobs)
                                    .unwrap_or_else(PoisonError::into_inner)
                            }
                        }
                    }
                };
                objc2::rc::autoreleasepool(|_| sure("Present", show(presenter, &job)));
                drawn.open.push_back((job.number, job.serial));
                let told = std::mem::take(&mut *locked(&layer().times));
                for (number, time) in drawn.add(told) {
                    presenter.drawn(number, time);
                }
                let copied = Signal::Copied
                    .get(&job.texture)
                    .map(|event| (event, job.number));
                locked(&job.outputs.free).push_back(Slot {
                    index: job.which,
                    copied,
                });
                job.outputs.freed.notify_all();
                locked(&queue.jobs).1 -= 1;
                queue.changed.notify_all();
            }
        };
        let started = thread.spawn(run);
        started
            .map(drop)
            .map_err(|e| hn_abi::HostError(format!("no thread for the pictures: {e}")))
    }
    pub fn begin_game_step(&self, step: u64) {
        self.step.store(step, Relaxed);
    }
    pub fn ask_for_step(&self, source: fn() -> u64) -> bool {
        self.ask_step.set(source).is_ok()
    }
    fn hand_over(&self, job: Job) {
        let mut jobs = locked(&self.queue.jobs);
        jobs.0.push_back(job);
        jobs.1 += 1;
        self.queue.changed.notify_all();
    }
    pub fn wait_until_shown(&self) {
        let mut jobs = locked(&self.queue.jobs);
        while jobs.1 > 0 {
            jobs = self
                .queue
                .changed
                .wait(jobs)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn show(presenter: &dyn Presenter, job: &Job) -> Res<()> {
    if Signal::Copied.get(&job.texture).is_none() {
        gpu::wait(&layer().event, job.serial)?;
    } else {
        gpu::broken()?;
    }
    let texture = &job.texture;
    let frame = Frame {
        texture: NonNull::from(&**texture).cast(),
        width: job.size.0,
        height: job.size.1,
        number: job.number,
        game_step: job.step,
        // Only the app knows how long it held the turn.
        turn: Duration::ZERO,
        encode: job.encode,
    };
    presenter.present(frame).map_err(|e| e.0)
}

impl SwapChain {
    fn chain(width: u32, height: u32, format: u32) -> Res<(Arc<Object>, Arc<Outputs>)> {
        let make = |usage, bind| {
            Texture::new(
                &mut layer().core.lock().gpu,
                TextureDesc {
                    line: false,
                    shape: Shape {
                        width: width as usize,
                        height: height as usize,
                        depth: 1,
                        mips: 1,
                        array: 1,
                    },
                    flat: true,
                    format,
                    usage,
                    bind,
                    cpu: 0,
                    misc: 0,
                },
            )
        };
        let slot = || make(DEFAULT, BIND_SHADER | BIND_TARGET | BIND_UNORDERED);
        let mut texture = slot()?;
        texture.ring = (1..PICTURES).map(|_| slot()).collect::<Res<_>>()?;
        let back = Object::create(What::Texture2D(texture))?;
        // SAFETY: just made. It is ours; the game gets references of its own from `GetBuffer`.
        let back = unsafe {
            let ours = Object::keep(back)?.expect("not null");
            release(&ours)?;
            ours
        };
        Ok((
            back.clone(),
            Arc::new(Outputs {
                back,
                free: Mutex::new(
                    (1..PICTURES)
                        .map(|index| Slot {
                            index,
                            copied: None,
                        })
                        .collect(),
                ),
                freed: Condvar::new(),
            }),
        ))
    }
}

pub(crate) fn create_swap_chain(width: u32, height: u32, format: u32) -> Res<u64> {
    let (back, outputs) = SwapChain::chain(width, height, format)?;
    Object::create(What::SwapChain(SwapChain(RefCell::new(Chain {
        back,
        outputs,
        windowed: 1,
        window: 0,
    }))))
}

/// The swap chain at a game address. Only used with the device locked.
unsafe fn chain<'a>(this: u64) -> Res<&'a RefCell<Chain>> {
    // SAFETY: the caller's promise.
    match unsafe { &Object::at(this)?.what } {
        What::SwapChain(s) => Ok(&s.0),
        _ => Err("not a swap chain".into()),
    }
}

unsafe fn picture(this: u64) -> Res<()> {
    let l = layer();
    let outputs = {
        let _device = l.core.lock();
        // SAFETY: the caller's promise.
        unsafe { chain(this) }?.borrow().outputs.clone()
    };
    // Acquire the next drawing slot without the lock or the turn.
    let mut which = locked(&outputs.free).pop_front();
    if which.is_none() {
        (l.game.blocking)(&mut || {
            let mut free = locked(&outputs.free);
            while free.is_empty() {
                free = outputs
                    .freed
                    .wait(free)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            which = free.pop_front();
        });
    }
    let next = which.ok_or("no free picture")?;
    let mut core = l.core.lock();
    // SAFETY: the caller's promise.
    let chain = unsafe { chain(this) }?.borrow();
    if !Arc::ptr_eq(&chain.back, &outputs.back) {
        return Err("resize during Present".into());
    }
    let What::Texture2D(back) = &chain.back.what else {
        return Err("no back buffer".into());
    };
    let serial = core.submit()?;
    let texture = back.current().metal()?;
    if !core.gpu.may_touch(Obj::from_ref(&*texture)) {
        return Err("a finished picture's texture is not on the GPU's list".into());
    }
    let which = back.active.replace(next.index);
    let p = &l.pictures;
    p.blind.store(core.is_blind(back), Relaxed);
    let number = p.number.fetch_add(1, Relaxed) + 1;
    let ready = match Signal::Ready.get(&texture) {
        Some(event) => event,
        None => {
            let event = core.gpu.device.newSharedEvent().ok_or("no picture event")?;
            Signal::Ready.attach(&texture, &event);
            event
        }
    };
    core.gpu.order_picture(&ready, number, next.copied);
    p.hand_over(Job {
        outputs: outputs.clone(),
        which,
        texture,
        serial,
        size: (back.shape.width as u32, back.shape.height as u32),
        number,
        step: p
            .ask_step
            .get()
            .map_or_else(|| p.step.load(Relaxed), |ask| ask()),
        encode: gpu::duration(ENCODING.swap(0, Relaxed)),
    });
    Ok(())
}

host_fn! {
    /// The presenter decides when a picture is shown, so the interval is not used.
    pub fn present(this: u64, _interval: u32, flags: u32) -> u32 {
        const TEST: u32 = 1;
        if flags & TEST == 0 {
            // SAFETY: the game gives a swap chain.
            objc2::rc::autoreleasepool(|_| sure("Present", unsafe { picture(this) }));
        }
        S_OK
    }
}
host_fn! {
    pub fn get_buffer(this: u64, n: u32, iid: u64, out: u64) -> u32 {
        let _device = layer().core.lock();
        // SAFETY: the game gives a swap chain, a GUID and a place for a pointer.
        unsafe {
            let chain = sure("GetBuffer", chain(this)).borrow();
            store(out, 0u64);
            if n != 0 {
                return DXGI_ERROR_INVALID_CALL;
            }
            if load::<Guid>(iid) != Some(TEXTURE2D) {
                return E_NOINTERFACE;
            }
            chain.back.add_ref();
            store(out, chain.back.address());
        }
        S_OK
    }
}
host_fn! {
    pub fn swap_chain_desc(this: u64, out: u64) -> u32 {
        let _device = layer().core.lock();
        // SAFETY: the game gives a swap chain and room for its description.
        unsafe {
            let chain = sure("GetDesc", chain(this)).borrow();
            let t = sure("GetDesc", chain.back.what.texture());
            store(out, SwapChainDesc {
                mode: ModeDesc {
                    width: t.shape.width as u32,
                    height: t.shape.height as u32,
                    refresh: 0,
                    refresh_per: 0,
                    format: t.dxgi,
                    scan_order: 0,
                    scaling: 0,
                },
                samples: 1,
                quality: 0,
                usage: 0x20 | 0x10 | 0x400,
                buffers: 2,
                unused: 0,
                window: chain.window,
                windowed: chain.windowed,
                swap_effect: 0,
                flags: 0,
                unused2: 0,
            });
        }
        S_OK
    }
}
host_fn! {
    pub fn resize_buffers(this: u64, _count: u32, width: u32, height: u32, format: u32, _flags: u32) -> u32 {
        let result = objc2::rc::autoreleasepool(|_| {
            let (old, was) = {
                let _device = layer().core.lock();
                // SAFETY: the game gives a swap chain.
                let chain = unsafe { chain(this) }?.borrow();
                let t = chain.back.what.texture()?;
                (chain.back.count(), (t.shape.width as u32, t.shape.height as u32, t.dxgi))
            };
            if old != 0 {
                return Ok(DXGI_ERROR_INVALID_CALL); // the game still holds the old buffer
            }
            let or = |new, old| if new == 0 { old } else { new };
            let (back, outputs) = SwapChain::chain(or(width, was.0), or(height, was.1), or(format, was.2))?;
            let _device = layer().core.lock();
            // SAFETY: as above.
            let mut chain = unsafe { chain(this) }?.borrow_mut();
            chain.back = back;
            chain.outputs = outputs;
            Ok(S_OK)
        });
        sure("ResizeBuffers", result)
    }
}
host_fn! {
    pub fn swap_chain_parent(_this: u64, iid: u64, out: u64) -> u32 {
        // SAFETY: the game gives a GUID and a place for a pointer.
        sure("GetParent", unsafe { give_factory(iid, out) })
    }
}

unsafe fn give_factory(iid: u64, out: u64) -> Res<u32> {
    // SAFETY: the caller's promise.
    unsafe {
        store(out, 0u64);
        if !load::<Guid>(iid).is_some_and(|i| i == FACTORY_ID || i == FACTORY1) {
            return Ok(E_NOINTERFACE);
        }
        store(out, Object::create(What::Factory)?);
    }
    Ok(S_OK)
}

host_fn! {
    /// There is one adapter: this Mac's GPU.
    pub fn enum_adapters(_this: u64, n: u32, out: u64) -> u32 {
        // SAFETY: the game gives a place for a pointer.
        unsafe {
            if n != 0 {
                store(out, 0u64);
                return DXGI_ERROR_NOT_FOUND;
            }
            store(out, sure("EnumAdapters", Object::create(What::Adapter)));
        }
        S_OK
    }
}
host_fn! {
    pub fn is_current(_this: u64) -> u32 {
        1
    }
}
host_fn! {
    pub fn factory_swap_chain(_this: u64, _device: u64, desc: u64, out: u64) -> u32 {
        // SAFETY: the game gives a description and a place for a pointer.
        unsafe {
            let made = objc2::rc::autoreleasepool(|_| {
                let d: SwapChainDesc = load(desc).ok_or("no description")?;
                if d.samples != 1 {
                    return Err(format!("{} samples", d.samples));
                }
                let made = create_swap_chain(d.mode.width, d.mode.height, d.mode.format)?;
                let _device = layer().core.lock();
                let mut chain = chain(made)?.borrow_mut();
                (chain.window, chain.windowed) = (d.window, d.windowed);
                Ok(made)
            });
            store(out, sure("CreateSwapChain", made));
        }
        S_OK
    }
}

fn adapter() -> AdapterDesc1 {
    let device = layer().core.lock().gpu.device.clone();
    let mut description = [0; 128];
    for (to, from) in description[..127]
        .iter_mut()
        .zip(device.name().to_string().encode_utf16())
    {
        *to = from;
    }
    AdapterDesc1 {
        description,
        vendor: 0x106B, // Apple
        device: 0,
        subsystem: 0,
        revision: 0,
        video_memory: device.recommendedMaxWorkingSetSize(),
        system_memory: 0,
        shared_memory: 0,
        luid: device.registryID(),
        flags: 0,
        unused: 0,
    }
}
host_fn! {
    pub fn adapter_desc(_this: u64, out: u64) -> u32 {
        // The older description is the same without its last 8 bytes.
        let d = adapter();
        // SAFETY: the game gives room for 304 bytes.
        unsafe { store(out, std::mem::transmute_copy::<_, [u8; 304]>(&d)) };
        S_OK
    }
}
host_fn! {
    pub fn adapter_desc1(_this: u64, out: u64) -> u32 {
        // SAFETY: the game gives room for the description.
        unsafe { store(out, adapter()) };
        S_OK
    }
}
host_fn! {
    pub fn device_adapter(_this: u64, out: u64) -> u32 {
        // SAFETY: the game gives a place for a pointer.
        unsafe { store(out, sure("GetAdapter", Object::create(What::Adapter))) };
        S_OK
    }
}
host_fn! {
    /// Three pictures may wait, whatever is asked for.
    pub fn set_latency(_this: u64, _frames: u32) -> u32 {
        S_OK
    }
}
host_fn! {
    pub fn get_latency(_this: u64, out: u64) -> u32 {
        // SAFETY: the game gives a place for a number.
        unsafe { store(out, PICTURES as u32) };
        S_OK
    }
}

methods! { pub(crate) SWAP_CHAIN = "IDXGISwapChain" {
    QueryInterface: query_interface, AddRef: add_ref, Release: release_object, SetPrivateData: -,
    SetPrivateDataInterface: -, GetPrivateData: -, GetParent: swap_chain_parent, GetDevice: -, Present: present,
    GetBuffer: get_buffer, SetFullscreenState: -, GetFullscreenState: -, GetDesc: swap_chain_desc,
    ResizeBuffers: resize_buffers, ResizeTarget: -, GetContainingOutput: -, GetFrameStatistics: -,
    GetLastPresentCount: -,
} }
methods! { pub(crate) FACTORY = "IDXGIFactory1" {
    QueryInterface: query_interface, AddRef: add_ref, Release: release_object, SetPrivateData: -,
    SetPrivateDataInterface: -, GetPrivateData: -, GetParent: -, EnumAdapters: enum_adapters,
    MakeWindowAssociation: -, GetWindowAssociation: -, CreateSwapChain: factory_swap_chain, CreateSoftwareAdapter: -,
    EnumAdapters1: enum_adapters, IsCurrent: is_current,
} }
methods! { pub(crate) ADAPTER = "IDXGIAdapter1" {
    QueryInterface: query_interface, AddRef: add_ref, Release: release_object, SetPrivateData: -,
    SetPrivateDataInterface: -, GetPrivateData: -, GetParent: swap_chain_parent, EnumOutputs: -, GetDesc: adapter_desc,
    CheckInterfaceSupport: -, GetDesc1: adapter_desc1,
} }
methods! { pub(crate) DEVICE = "IDXGIDevice1" {
    QueryInterface: query_interface, AddRef: add_ref, Release: release_object, SetPrivateData: -,
    SetPrivateDataInterface: -, GetPrivateData: -, GetParent: -, GetAdapter: device_adapter, CreateSurface: -,
    QueryResourceResidency: -, SetGPUThreadPriority: -, GetGPUThreadPriority: -, SetMaximumFrameLatency: set_latency,
    GetMaximumFrameLatency: get_latency,
} }

host_fn! {
    /// The engine makes a device only when it was started without one. There is one device, so it gets that.
    pub fn D3D11CreateDevice(
        _adapter: u64, _driver: u32, _software: u64, _flags: u32, _levels: u64, _count: u32, _version: u32, device: u64,
        level: u64, context: u64,
    ) -> u32 {
        let l = layer();
        // SAFETY: the game gives places for two pointers and a number, or null.
        unsafe {
            if device != 0 {
                l.device().add_ref();
                store(device, l.device().address());
            }
            if context != 0 {
                l.context().add_ref();
                store(context, l.context().address());
            }
            store(level, FEATURE_LEVEL_11_0);
        }
        S_OK
    }
}
host_fn! {
    pub fn CreateDXGIFactory1(iid: u64, out: u64) -> u32 {
        // SAFETY: the game gives a GUID and a place for a pointer.
        sure("CreateDXGIFactory1", unsafe { give_factory(iid, out) })
    }
}

/// What `halo3.dll` looks up by name in `d3d11.dll`, for hn-win32.
pub static D3D11_DLL: &[HostFunction] = hn_abi::host_table! { "d3d11.dll": D3D11CreateDevice };
/// And in `dxgi.dll`.
pub static DXGI_DLL: &[HostFunction] = hn_abi::host_table! { "dxgi.dll": CreateDXGIFactory1 };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_the_time_of_all_its_submissions() {
        let ms = |n| Duration::from_millis(n);
        let mut d = Drawn::default();
        d.open.push_back((1, 2));
        // The second submission of picture 1 is still missing.
        assert!(d.add(vec![(1, 1.000, 1.004)]).is_empty());
        d.open.push_back((2, 5));
        let told = vec![(4, 1.010, 1.012), (2, 1.003, 1.006), (3, 1.008, 1.009)];
        // Three to four thousandths are in both of its submissions and count once.
        assert_eq!(d.add(told), [(1, ms(6))]);
        assert_eq!(d.add(vec![(5, 1.012, 1.015)]), [(2, ms(6))]);
        // A picture that handed nothing over, and times that Metal does not have.
        d.open.extend([(3, 5), (4, 6)]);
        assert_eq!(d.add(vec![(6, 0.0, 0.0)]), [(3, ms(0)), (4, ms(0))]);
        assert!(d.known.is_empty() && d.open.is_empty());
    }
}

//! Direct3D objects as the game sees them: a small cell in game memory that starts with the address of a method table,
//! whose entries are addresses of host functions. Everything else about an object stays on our side.
use crate::{Res, abi::*, dxgi, layer, resource::*};
use hn_abi::{HostFunction, HostResult};
use std::{
    cell::{RefCell, UnsafeCell},
    marker::PhantomData,
    ops::{Deref, DerefMut},
    ptr::NonNull,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, AtomicUsize, Ordering::*},
    },
};

/// Registers of the thread, address of the function, arguments; gives back rax.
type CallGame = dyn Fn(*mut hn_abi::GuestCtx, u64, &[u64]) -> u64 + Send + Sync;
type Blocking = dyn Fn(&mut dyn FnMut()) + Send + Sync;

/// What this crate needs from the parts that own game memory and game addresses.
pub struct GameSide {
    /// The address game code calls a host function by: `ImageLoader::address_of`.
    pub address_of: Box<dyn Fn(&HostFunction) -> u64 + Send + Sync>,
    /// Zeroed game memory in whole pages, never Metal's (plan 1.3): `Win32Host::allocate`.
    pub allocate: Box<dyn Fn(usize) -> HostResult<NonNull<u8>> + Send + Sync>,
    /// Gives back what `allocate` gave, with the same size.
    pub free: Box<dyn Fn(NonNull<u8>, usize) + Send + Sync>,
    /// Runs something that waits without holding the turn: `hn_abi::services::blocking`.
    pub blocking: Box<Blocking>,
    /// Calls a method of an object the game has attached to one of ours: `hn_abi::hooks::call_guest_at`.
    pub call: Box<CallGame>,
}

pub(crate) fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic ends the program (exit 72), so a poisoned lock is never seen by anyone who could be harmed.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A lock that is taken for each of the thousands of calls a picture is made of, almost never by two threads at once:
/// macOS's smallest, a third of a `Mutex`'s cost. A thread that waits lends its priority to the one that has it.
pub(crate) struct Lock<T> {
    raw: UnsafeCell<u32>,
    what: UnsafeCell<T>,
}
// SAFETY: only who holds the lock gets at what is inside.
unsafe impl<T: Send> Send for Lock<T> {}
// SAFETY: as above.
unsafe impl<T: Send> Sync for Lock<T> {}
pub(crate) struct Held<'a, T>(&'a Lock<T>, PhantomData<*const ()>);

unsafe extern "C" {
    fn os_unfair_lock_lock(lock: *mut u32);
    fn os_unfair_lock_unlock(lock: *mut u32);
}
impl<T> Lock<T> {
    pub const fn new(what: T) -> Self {
        Self {
            raw: UnsafeCell::new(0), // OS_UNFAIR_LOCK_INIT
            what: UnsafeCell::new(what),
        }
    }
    #[inline]
    pub fn lock(&self) -> Held<'_, T> {
        // SAFETY: a lock of its own that never moves while it is used: the reference holds it in place.
        unsafe { os_unfair_lock_lock(self.raw.get()) };
        Held(self, PhantomData)
    }
}
impl<T> Drop for Held<'_, T> {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: this thread has it, as the marker keeps the guard from going to another.
        unsafe { os_unfair_lock_unlock(self.0.raw.get()) };
    }
}
impl<T> Deref for Held<'_, T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &T {
        // SAFETY: nobody else has the lock.
        unsafe { &*self.0.what.get() }
    }
}
impl<T> DerefMut for Held<'_, T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above.
        unsafe { &mut *self.0.what.get() }
    }
}

const SLAB: usize = 1 << 20;
const SMALLEST: usize = 64;
/// Blocks up to 64 KiB come from slabs, larger ones are pages of their own.
const CLASSES: usize = 11;

/// Game memory for cells and mapped data. Slabs are kept for good; their pieces are used again.
pub(crate) struct Pool {
    free: [Vec<NonNull<u8>>; CLASSES],
    rest: Option<(NonNull<u8>, usize)>,
}
// SAFETY: plain memory that nothing else knows about.
unsafe impl Send for Pool {}

impl Pool {
    pub fn new() -> Self {
        Self {
            free: [const { Vec::new() }; CLASSES],
            rest: None,
        }
    }
}

/// A piece of game memory that goes back when it is dropped.
#[derive(Debug)]
pub(crate) struct Block {
    pub at: NonNull<u8>,
    pub len: usize,
    class: Option<usize>,
}

impl Block {
    pub fn pages(len: usize) -> Res<Self> {
        let len = len.next_multiple_of(16384);
        let at = (layer().game.allocate)(len).map_err(|e| e.0)?;
        let block = Self {
            at,
            len,
            class: None,
        };
        if !(at.as_ptr() as usize).is_multiple_of(16384) {
            return Err("staging memory is not page aligned".into());
        }
        Ok(block)
    }
    /// Aligned to 64 bytes. The contents are anything.
    pub fn new(len: usize) -> Res<Self> {
        let l = layer();
        let size = len.max(SMALLEST).next_power_of_two();
        let class = (size / SMALLEST).trailing_zeros() as usize;
        if class >= CLASSES {
            let at = (l.game.allocate)(len).map_err(|e| e.0)?;
            return Ok(Self {
                at,
                len,
                class: None,
            });
        }
        let mut pool = locked(&l.pool);
        let at = match pool.free[class].pop() {
            Some(at) => at,
            None => {
                let (at, left) = match pool.rest {
                    Some(r) if r.1 >= size => r,
                    _ => ((l.game.allocate)(SLAB).map_err(|e| e.0)?, SLAB),
                };
                // SAFETY: `size` bytes are left in the slab, so the end is inside or one past it.
                pool.rest = Some((unsafe { at.add(size) }, left - size));
                at
            }
        };
        Ok(Self {
            at,
            len,
            class: Some(class),
        })
    }
    /// The game may write here at any time, so this is only for a moment, with the device locked.
    ///
    /// # Safety
    /// Nobody writes to the block while the slice is used.
    pub unsafe fn bytes(&self) -> &[u8] {
        // SAFETY: the block has `len` bytes; the caller promises the rest.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len) }
    }
    pub fn fill(&self, at: usize, from: &[u8]) {
        assert!(at + from.len() <= self.len, "a write past a block");
        // SAFETY: inside the block, as just checked; `from` is ours and elsewhere.
        unsafe {
            self.at
                .add(at)
                .as_ptr()
                .copy_from_nonoverlapping(from.as_ptr(), from.len())
        }
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        match self.class {
            Some(c) => locked(&layer().pool).free[c].push(self.at),
            None => (layer().game.free)(self.at, self.len),
        }
    }
}

const MAGIC: u32 = 0x4833_4458;

/// The part of an object that lies in game memory.
#[repr(C)]
pub(crate) struct Cell {
    table: u64,
    refs: AtomicU32,
    magic: u32,
    body: *const Object,
}

/// What the game has attached to an object under a name.
enum Private {
    Bytes(Vec<u8>),
    /// An object of the game's or of another part, with one reference for us.
    Interface(u64),
}

impl Drop for Private {
    fn drop(&mut self) {
        // Its `Release` is game code, which needs a thread's registers: see `give_back`.
        if let Self::Interface(address) = self {
            locked(&TO_RELEASE).push(*address);
        }
    }
}
static TO_RELEASE: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Calls `AddRef` (1) or `Release` (2) of any COM object.
///
/// # Safety
/// A living object, the registers of this thread, the turn, and nothing locked.
unsafe fn count(ctx: *mut hn_abi::GuestCtx, object: u64, method: u64) {
    // SAFETY: the caller's promise; every COM object begins with the address of its methods.
    unsafe {
        let table = *(object as *const u64);
        let function = *((table + 8 * method) as *const u64);
        (layer().game.call)(ctx, function, &[object]);
    }
}
/// Releases the attached objects of everything that is gone.
///
/// # Safety
/// As for [`count`].
unsafe fn give_back(ctx: *mut hn_abi::GuestCtx) {
    let all = std::mem::take(&mut *locked(&TO_RELEASE));
    for object in all {
        // SAFETY: the reference was ours.
        unsafe { count(ctx, object, 2) };
    }
}

/// Any Direct3D or DXGI object. The game's references together own one `Arc`; whatever the context has bound and
/// whatever a view was made of owns another, as Direct3D's own private references do.
pub(crate) struct Object {
    cell: Block,
    /// Never used twice, unlike the address.
    pub id: u32,
    pub what: What,
    private: RefCell<Vec<([u8; 16], Private)>>,
}
// SAFETY: everything that changes is a `RefCell` or a Metal object that is only touched with the device locked, or an
// atomic number. `create` and `drop` touch nothing shared without a lock.
unsafe impl Send for Object {}
// SAFETY: as above.
unsafe impl Sync for Object {}

pub(crate) enum What {
    Device,
    Context,
    SwapChain(dxgi::SwapChain),
    Factory,
    Adapter,
    DxgiDevice,
    Buffer(Buffer),
    Texture2D(Texture),
    Texture3D(Texture),
    ShaderView(View),
    TargetView(View),
    DepthView(View),
    UnorderedView(View),
    VertexShader(ShaderBody),
    PixelShader(ShaderBody),
    ComputeShader(ShaderBody),
    HullShader(ShaderBody),
    DomainShader(ShaderBody),
    InputLayout(InputLayout),
    Blend(BlendState),
    DepthStencil(DepthStencilState),
    Rasterizer(RasterizerDesc),
    Sampler(Sampler),
    Query(Query),
    Predicate(Query),
}

static NEXT: AtomicU32 = AtomicU32::new(1);
/// Objects that exist now. For tests: it is back where it was when everything is released.
pub static LIVE: AtomicUsize = AtomicUsize::new(0);

impl Object {
    /// A new object with one reference, and its game address.
    pub fn create(what: What) -> Res<u64> {
        let cell = Block::new(size_of::<Cell>())?;
        let at = cell.at.cast::<Cell>();
        let table = layer().tables[what.table()];
        let object = Arc::new(Self {
            cell,
            id: NEXT.fetch_add(1, Relaxed),
            what,
            private: RefCell::default(),
        });
        LIVE.fetch_add(1, Relaxed);
        // SAFETY: the block is large enough, aligned to 64 and only ours until the address is given out.
        unsafe {
            at.write(Cell {
                table,
                refs: AtomicU32::new(1),
                magic: MAGIC,
                body: Arc::into_raw(object),
            });
        }
        Ok(at.as_ptr() as u64)
    }

    pub fn address(&self) -> u64 {
        self.cell.at.as_ptr() as u64
    }

    /// The object at a game address.
    ///
    /// # Safety
    /// The address is one that `create` gave out and that the game may still use.
    pub unsafe fn at<'a>(address: u64) -> Res<&'a Self> {
        if address == 0 || !address.is_multiple_of(SMALLEST as u64) {
            return Err(format!("{address:#x} is not a Direct3D object"));
        }
        // SAFETY: the caller's promise. The magic number catches what is only almost right.
        unsafe {
            let cell = &*(address as *const Cell);
            if cell.magic != MAGIC {
                return Err(format!("{address:#x} is not a living Direct3D object"));
            }
            Ok(&*cell.body)
        }
    }

    /// A reference of our own; `None` for a null address.
    ///
    /// # Safety
    /// As for [`at`](Self::at), or null.
    pub unsafe fn keep(address: u64) -> Res<Option<Arc<Self>>> {
        if address == 0 {
            return Ok(None);
        }
        // SAFETY: the caller's promise; the body came from `Arc::into_raw`.
        unsafe {
            let body: *const Self = Self::at(address)?;
            Arc::increment_strong_count(body);
            Ok(Some(Arc::from_raw(body)))
        }
    }

    fn refs(&self) -> &AtomicU32 {
        // SAFETY: the cell lives as long as the object.
        unsafe { &self.cell.at.cast::<Cell>().as_ref().refs }
    }
    pub fn add_ref(&self) -> u32 {
        let before = self.refs().fetch_add(1, AcqRel);
        if before == 0 {
            // It lives because something of ours holds it, and is given back to the game.
            // SAFETY: the body came from `Arc::into_raw` and is alive.
            unsafe { Arc::increment_strong_count(std::ptr::from_ref(self)) };
        }
        before + 1
    }
    /// The references the game holds.
    pub fn count(&self) -> u32 {
        self.refs().load(Acquire)
    }
}

/// Takes one of the game's references away. With the last one the object is gone, unless we still use it.
pub(crate) fn release(o: &Object) -> Res<u32> {
    let before = o.refs().load(Acquire);
    if before == 0 {
        return Err("released more often than referenced".into());
    }
    let left = o.refs().fetch_sub(1, AcqRel) - 1;
    if left == 0 {
        // SAFETY: the game's references together owned this one.
        unsafe { Arc::decrement_strong_count(std::ptr::from_ref(o)) };
    }
    Ok(left)
}

impl Drop for Object {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Relaxed);
        // SAFETY: nobody has the object any more. A stale address is caught by the missing number.
        unsafe { (&raw mut (*self.cell.at.cast::<Cell>().as_ptr()).magic).write(0) };
    }
}

macro_rules! guid {
    ($a:literal $b:literal $c:literal $($d:literal)*) => { Guid { a: $a, b: $b, c: $c, d: [$($d),*] } };
}
const UNKNOWN: Guid = guid!(0 0 0 0xc0 0 0 0 0 0 0 0x46);
const CHILD: Guid = guid!(0x1841e5c8 0x16b0 0x489b 0xbc 0xc8 0x44 0xcf 0xb0 0xd5 0xde 0xae);
const RESOURCE: Guid = guid!(0xdc8e63f3 0xd12b 0x4952 0xb4 0x7b 0x5e 0x45 0x02 0x6a 0x86 0x2d);
const VIEW: Guid = guid!(0x839d1216 0xbb2e 0x412b 0xb7 0xf4 0xa9 0xdb 0xeb 0xe0 0x8e 0xd1);
const ASYNCHRONOUS: Guid = guid!(0x4b35d0cd 0x1e15 0x4258 0x9c 0x98 0x1b 0x13 0x33 0xf6 0xdd 0x3b);
const QUERY: Guid = guid!(0xd6c00747 0x87b7 0x425e 0xb8 0x4d 0x44 0xd1 0x08 0x56 0x0a 0xfd);
const DXGI_OBJECT: Guid = guid!(0xaec22fb8 0x76f3 0x4639 0x9b 0xe0 0x28 0xeb 0x43 0xa6 0x7a 0x2e);
const DXGI_SUB_OBJECT: Guid =
    guid!(0x3d3e0379 0xf9de 0x4d58 0xbb 0x6c 0x18 0xd6 0x29 0x92 0xf1 0xa6);
pub(crate) const DXGI_DEVICE: Guid =
    guid!(0x54ec77fa 0x1377 0x44e6 0x8c 0x32 0x88 0xfd 0x5f 0x44 0xc8 0x4c);
pub(crate) const DXGI_DEVICE1: Guid =
    guid!(0x77db970f 0x6276 0x48ba 0xba 0x28 0x07 0x01 0x43 0xb4 0x39 0x2c);
pub(crate) const FACTORY: Guid =
    guid!(0x7b7166ec 0x21c7 0x44ae 0xb2 0x1a 0xc9 0xae 0x32 0x1a 0xe3 0x69);
pub(crate) const FACTORY1: Guid =
    guid!(0x770aae78 0xf26f 0x4dba 0xa8 0x29 0x25 0x3c 0x83 0xd1 0xb3 0x87);
pub(crate) const TEXTURE2D: Guid =
    guid!(0x6f15aaf2 0xd208 0x4e89 0x9a 0xb4 0x48 0x95 0x35 0xd3 0x4f 0x9c);

/// The method tables, in the order of [`What::table`].
pub(crate) const TABLES: [&[HostFunction]; 17] = [
    crate::device::DEVICE,
    crate::context::CONTEXT,
    dxgi::SWAP_CHAIN,
    dxgi::FACTORY,
    dxgi::ADAPTER,
    dxgi::DEVICE,
    crate::resource::BUFFER,
    crate::resource::TEXTURE_2D,
    crate::resource::TEXTURE_3D,
    crate::resource::VIEW,
    crate::resource::SHADER,
    crate::resource::INPUT_LAYOUT,
    crate::resource::BLEND,
    crate::resource::DEPTH_STENCIL,
    crate::resource::RASTERIZER,
    crate::resource::SAMPLER,
    crate::resource::QUERY,
];

/// Every table with its methods in order, `Interface::Method`, and whether each is finished.
pub fn tables() -> Vec<Vec<(&'static str, bool)>> {
    TABLES
        .iter()
        .map(|t| t.iter().map(|m| (m.name, m.finished)).collect())
        .collect()
}

impl What {
    fn table(&self) -> usize {
        match self {
            Self::Device => 0,
            Self::Context => 1,
            Self::SwapChain(_) => 2,
            Self::Factory => 3,
            Self::Adapter => 4,
            Self::DxgiDevice => 5,
            Self::Buffer(_) => 6,
            Self::Texture2D(_) => 7,
            Self::Texture3D(_) => 8,
            Self::ShaderView(_)
            | Self::TargetView(_)
            | Self::DepthView(_)
            | Self::UnorderedView(_) => 9,
            Self::VertexShader(_)
            | Self::PixelShader(_)
            | Self::ComputeShader(_)
            | Self::HullShader(_)
            | Self::DomainShader(_) => 10,
            Self::InputLayout(_) => 11,
            Self::Blend(_) => 12,
            Self::DepthStencil(_) => 13,
            Self::Rasterizer(_) => 14,
            Self::Sampler(_) => 15,
            Self::Query(_) | Self::Predicate(_) => 16,
        }
    }

    /// The interfaces an object answers to besides `IUnknown`.
    fn interfaces(&self) -> &'static [Guid] {
        match self {
            Self::Device => {
                &[guid!(0xdb6f6ddb 0xac77 0x4e88 0x82 0x53 0x81 0x9d 0xf9 0xbb 0xf1 0x40)]
            }
            Self::Context => &[
                guid!(0xc0bfa96c 0xe089 0x44fb 0x8e 0xaf 0x26 0xf8 0x79 0x61 0x90 0xda),
                CHILD,
            ],
            Self::SwapChain(_) => &[
                guid!(0x310d36a0 0xd2e7 0x4c0a 0xaa 0x04 0x6a 0x9d 0x23 0xb8 0x88 0x6a),
                DXGI_OBJECT,
                DXGI_SUB_OBJECT,
            ],
            Self::Factory => &[FACTORY, FACTORY1, DXGI_OBJECT],
            Self::Adapter => &[
                guid!(0x2411e7e1 0x12ac 0x4ccf 0xbd 0x14 0x97 0x98 0xe8 0x53 0x4d 0xc0),
                guid!(0x29038f61 0x3839 0x4626 0x91 0xfd 0x08 0x68 0x79 0x01 0x1a 0x05),
                DXGI_OBJECT,
            ],
            Self::DxgiDevice => &[DXGI_DEVICE, DXGI_DEVICE1, DXGI_OBJECT],
            Self::Buffer(_) => &[
                guid!(0x48570b85 0xd1ee 0x4fcd 0xa2 0x50 0xeb 0x35 0x07 0x22 0xb0 0x37),
                RESOURCE,
                CHILD,
            ],
            Self::Texture2D(t) if t.line => &[
                guid!(0xf8fb5c27 0xc6b3 0x4f75 0xa4 0xc8 0x43 0x9a 0xf2 0xef 0x56 0x4c),
                RESOURCE,
                CHILD,
            ],
            Self::Texture2D(_) => &[TEXTURE2D, RESOURCE, CHILD],
            Self::Texture3D(_) => &[
                guid!(0x037e866e 0xf56d 0x4357 0xa8 0xaf 0x9d 0xab 0xbe 0x6e 0x25 0x0e),
                RESOURCE,
                CHILD,
            ],
            Self::ShaderView(_) => &[
                guid!(0xb0e06fe0 0x8192 0x4e1a 0xb1 0xca 0x36 0xd7 0x41 0x47 0x10 0xb2),
                VIEW,
                CHILD,
            ],
            Self::TargetView(_) => &[
                guid!(0xdfdba067 0x0b8d 0x4865 0x87 0x5b 0xd7 0xb4 0x51 0x6c 0xc1 0x64),
                VIEW,
                CHILD,
            ],
            Self::DepthView(_) => &[
                guid!(0x9fdac92a 0x1876 0x48c3 0xaf 0xad 0x25 0xb9 0x4f 0x84 0xa9 0xb6),
                VIEW,
                CHILD,
            ],
            Self::UnorderedView(_) => &[
                guid!(0x28acf509 0x7f5c 0x48f6 0x86 0x11 0xf3 0x16 0x01 0x0a 0x63 0x80),
                VIEW,
                CHILD,
            ],
            Self::VertexShader(_) => &[
                guid!(0x3b301d64 0xd678 0x4289 0x88 0x97 0x22 0xf8 0x92 0x8b 0x72 0xf3),
                CHILD,
            ],
            Self::PixelShader(_) => &[
                guid!(0xea82e40d 0x51dc 0x4f33 0x93 0xd4 0xdb 0x7c 0x91 0x25 0xae 0x8c),
                CHILD,
            ],
            Self::ComputeShader(_) => &[
                guid!(0x4f5b196e 0xc2bd 0x495e 0xbd 0x01 0x1f 0xde 0xd3 0x8e 0x49 0x69),
                CHILD,
            ],
            Self::HullShader(_) => &[
                guid!(0x8e5c6061 0x628a 0x4c8e 0x82 0x64 0xbb 0xe4 0x5c 0xb3 0xd5 0xdd),
                CHILD,
            ],
            Self::DomainShader(_) => &[
                guid!(0xf582c508 0x0f36 0x490c 0x99 0x77 0x31 0xee 0xce 0x26 0x8c 0xfa),
                CHILD,
            ],
            Self::InputLayout(_) => &[
                guid!(0xe4819ddc 0x4cf0 0x4025 0xbd 0x26 0x5d 0xe8 0x2a 0x3e 0x07 0xb7),
                CHILD,
            ],
            Self::Blend(_) => &[
                guid!(0x75b68faa 0x347d 0x4159 0x8f 0x45 0xa0 0x64 0x0f 0x01 0xcd 0x9a),
                CHILD,
            ],
            Self::DepthStencil(_) => &[
                guid!(0x03823efb 0x8d8f 0x4e1c 0x9a 0xa2 0xf6 0x4b 0xb2 0xcb 0xfd 0xf1),
                CHILD,
            ],
            Self::Rasterizer(_) => &[
                guid!(0x9bb4ab81 0xab1a 0x4d8f 0xb5 0x06 0xfc 0x04 0x20 0x0b 0x6e 0xe7),
                CHILD,
            ],
            Self::Sampler(_) => &[
                guid!(0xda6fea51 0x564c 0x4487 0x98 0x10 0xf0 0xd0 0xf9 0xb4 0xe3 0xa5),
                CHILD,
            ],
            Self::Query(_) => &[QUERY, ASYNCHRONOUS, CHILD],
            Self::Predicate(_) => &[
                guid!(0x9eb576dd 0x9f77 0x4d86 0x81 0xaa 0x8b 0xab 0x5f 0xe4 0x90 0xe2),
                QUERY,
                ASYNCHRONOUS,
                CHILD,
            ],
        }
    }
}

/// Ends the program with exit code 70 and the method's name if something could not be done. Nothing here ever makes up
/// an answer or goes on half done.
pub(crate) fn sure<T>(method: &str, result: Res<T>) -> T {
    result.unwrap_or_else(|why| hn_abi::loud_stop(&format!("{method}: {why}")))
}

/// One method table: every method in the order of the Windows header. `-` is one that is not written here: it ends the
/// program with exit code 70 and its name, unless another crate puts its own in that place.
macro_rules! methods {
    (@one $i:literal, $n:ident, -) => {
        hn_abi::HostFunction {
            dll: "d3d11.dll",
            name: concat!($i, "::", stringify!($n)),
            call: {
                unsafe extern "C-unwind" fn unfinished(_: *mut hn_abi::GuestCtx) {
                    hn_abi::loud_stop(concat!("unfinished method ", $i, "::", stringify!($n)))
                }
                unfinished
            },
            finished: false,
        }
    };
    (@one $i:literal, $n:ident, $f:ident) => {
        hn_abi::HostFunction { dll: "d3d11.dll", name: concat!($i, "::", stringify!($n)), call: $f, finished: true }
    };
    ($(#[$m:meta])* $vis:vis $table:ident = $i:literal { $($n:ident: $f:tt),* $(,)? }) => {
        $(#[$m])*
        $vis const $table: &[hn_abi::HostFunction] = &[$(crate::com::methods!(@one $i, $n, $f)),*];
    };
}
pub(crate) use methods;

// The methods that all objects share.

hn_abi::host_fn! {
    pub fn query_interface(this: u64, iid: u64, out: u64) -> u32 {
        // SAFETY: the game gives an object, a GUID and a place for a pointer.
        sure("QueryInterface", unsafe { answer_interface(this, iid, out) })
    }
}
unsafe fn answer_interface(this: u64, iid: u64, out: u64) -> Res<u32> {
    // SAFETY: the caller's promise.
    unsafe {
        let o = Object::at(this)?;
        let wanted: Guid = load(iid).ok_or("no interface asked for")?;
        store(out, 0u64);
        if matches!(o.what, What::Device) && (wanted == DXGI_DEVICE || wanted == DXGI_DEVICE1) {
            store(out, Object::create(What::DxgiDevice)?);
            return Ok(S_OK);
        }
        // Direct3D 11.1 and later are asked for by name and may be missing: this is the honest answer.
        if wanted != UNKNOWN && !o.what.interfaces().contains(&wanted) {
            return Ok(E_NOINTERFACE);
        }
        if out != 0 {
            o.add_ref();
            store(out, this);
        }
        Ok(S_OK)
    }
}
hn_abi::host_fn! {
    pub fn add_ref(this: u64) -> u32 {
        // SAFETY: the game gives an object.
        sure("AddRef", unsafe { Object::at(this) }).add_ref()
    }
}
hn_abi::host_fn! {
    pub fn release_object[ctx](this: u64) -> u32 {
        // SAFETY: the game gives an object.
        let left = objc2::rc::autoreleasepool(|_| release(unsafe { Object::at(this) }?));
        // SAFETY: a host function's registers, and nothing is locked here.
        unsafe { give_back(ctx) };
        sure("Release", left)
    }
}
hn_abi::host_fn! {
    pub fn get_device(_this: u64, out: u64) {
        let device = layer().device();
        device.add_ref();
        // SAFETY: the game gives a place for a pointer.
        unsafe { store(out, device.address()) }
    }
}
hn_abi::host_fn! {
    pub fn set_private_data(this: u64, name: u64, len: u32, data: u64) -> u32 {
        // SAFETY: the game gives an object, a GUID and `len` bytes.
        unsafe {
            let o = sure("SetPrivateData", Object::at(this));
            let name = sure("SetPrivateData", read_name(name));
            let _device = layer().core.lock();
            let mut all = o.private.borrow_mut();
            all.retain(|e| e.0 != name);
            if data != 0 {
                let bytes = std::slice::from_raw_parts(data as *const u8, len as usize).to_vec();
                all.push((name, Private::Bytes(bytes)));
            }
        }
        S_OK
    }
}
hn_abi::host_fn! {
    pub fn set_private_interface[ctx](this: u64, name: u64, object: u64) -> u32 {
        // SAFETY: the game gives an object, a GUID and another object or null.
        unsafe {
            let o = sure("SetPrivateDataInterface", Object::at(this));
            let name = sure("SetPrivateDataInterface", read_name(name));
            if object != 0 {
                count(ctx, object, 1);
            }
            {
                let _device = layer().core.lock();
                let mut all = o.private.borrow_mut();
                all.retain(|e| e.0 != name);
                if object != 0 {
                    all.push((name, Private::Interface(object)));
                }
            }
            give_back(ctx);
        }
        S_OK
    }
}
hn_abi::host_fn! {
    pub fn get_private_data[ctx](this: u64, name: u64, len: u64, data: u64) -> u32 {
        // SAFETY: the game gives an object, a GUID, a length and room for as many bytes.
        unsafe {
            let o = sure("GetPrivateData", Object::at(this));
            let name = sure("GetPrivateData", read_name(name));
            let room: u32 = entry(len, 0).unwrap_or(0);
            let mut attached = None;
            {
                let _device = layer().core.lock();
                let all = o.private.borrow();
                let address;
                let found = match all.iter().find(|e| e.0 == name) {
                    None => {
                        store(len, 0u32);
                        return DXGI_ERROR_NOT_FOUND;
                    }
                    Some((_, Private::Bytes(bytes))) => &bytes[..],
                    Some((_, Private::Interface(object))) => {
                        attached = Some(*object);
                        address = object.to_le_bytes();
                        &address[..]
                    }
                };
                store(len, found.len() as u32);
                if data == 0 {
                    return S_OK;
                }
                if (room as usize) < found.len() {
                    return DXGI_ERROR_MORE_DATA;
                }
                (data as *mut u8).copy_from_nonoverlapping(found.as_ptr(), found.len());
            }
            // Whoever gets an attached object gets a reference with it.
            if let Some(object) = attached {
                count(ctx, object, 1);
            }
        }
        S_OK
    }
}
unsafe fn read_name(at: u64) -> Res<[u8; 16]> {
    // SAFETY: the caller has a GUID there, or null.
    unsafe { entry(at, 0) }.ok_or_else(|| "no name".into())
}

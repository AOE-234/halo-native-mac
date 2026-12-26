//! The GPU timers of Direct3D 11 (`D3D11_QUERY_TIMESTAMP` and `_TIMESTAMP_DISJOINT`), which `hn-d3d11` does not have.
//!
//! The engines time each picture on the GPU (0x36e284 and 0x36e3f4 in halo4.dll) and read the result only if Direct3D
//! says that the timer ran evenly meanwhile. Ours always says that it did not (`Disjoint` is TRUE), which Direct3D allows
//! at any time and which is true: nothing measures here. The engine then keeps the value it starts with, so what it draws
//! does not depend on how busy this Mac is.
use hn_abi::{
    GuestCtx, HostFunction, HostResult, ImageLoader, Win32Host, host_fn, loud_stop,
    memory::Protection,
};
use std::sync::{Mutex, OnceLock, PoisonError};

const TIMESTAMP: u32 = 2;
const TIMESTAMP_DISJOINT: u32 = 3;

/// In game memory. 16 bytes.
#[repr(C)]
struct Timer {
    table: u64,
    references: u32,
    kind: u32,
}
/// The engines make 15.
const MOST: usize = 256;

struct Timers {
    table: u64,
    free: Mutex<Vec<u64>>,
}
static TIMERS: OnceLock<Timers> = OnceLock::new();

/// The timer at an address, if it is one of ours and no query of `hn-d3d11`.
///
/// # Safety
/// `query` is null or a living COM object, and the thread holds the turn.
unsafe fn timer<'a>(query: u64) -> Option<&'a mut Timer> {
    let timers = TIMERS.get()?;
    // SAFETY: the caller's promise; every COM object begins with the address of its methods.
    unsafe {
        (query != 0 && *(query as *const u64) == timers.table).then(|| &mut *(query as *mut Timer))
    }
}
/// The same, for a method of the timer itself.
unsafe fn own<'a>(this: u64) -> &'a mut Timer {
    // SAFETY: the caller's promise.
    unsafe { timer(this) }.unwrap_or_else(|| loud_stop("a method of a GPU timer without one"))
}

host_fn! {
    fn AddRef(this: u64) -> u32 {
        // SAFETY: called by game code, with the turn.
        let timer = unsafe { own(this) };
        timer.references += 1;
        timer.references
    }
}
host_fn! {
    fn Release(this: u64) -> u32 {
        // SAFETY: called by game code, with the turn.
        let timer = unsafe { own(this) };
        timer.references -= 1;
        if timer.references == 0 {
            timer.table = 0;
            if let Some(timers) = TIMERS.get() {
                timers.free.lock().unwrap_or_else(PoisonError::into_inner).push(this);
            }
            return 0;
        }
        timer.references
    }
}
macro_rules! unfinished {
    ($($name:literal)*) => { [$(HostFunction {
        dll: "d3d11.dll",
        name: $name,
        call: {
            unsafe extern "C-unwind" fn stop(_: *mut GuestCtx) {
                loud_stop(concat!("unfinished method ", $name, " of a GPU timer"))
            }
            stop
        },
        finished: false,
    }),*] };
}

pub(crate) fn install(images: &dyn ImageLoader, windows: &dyn Win32Host) -> HostResult<()> {
    let mut methods = unfinished! {
        "ID3D11Query::QueryInterface" "ID3D11Query::AddRef" "ID3D11Query::Release" "ID3D11Query::GetDevice"
        "ID3D11Query::GetPrivateData" "ID3D11Query::SetPrivateData" "ID3D11Query::SetPrivateDataInterface"
        "ID3D11Query::GetDataSize" "ID3D11Query::GetDesc"
    };
    for (n, call) in [(1, AddRef as hn_abi::GuestFn), (2, Release)] {
        (methods[n].call, methods[n].finished) = (call, true);
    }
    let bytes = 8 * methods.len().next_multiple_of(2);
    let room = windows.allocate(
        None,
        (bytes + MOST * size_of::<Timer>()) as u64,
        Protection::ReadWrite,
    )?;
    for (n, method) in methods.iter().enumerate() {
        // SAFETY: new memory with room for every method.
        unsafe {
            (room.address as *mut u64)
                .add(n)
                .write(images.address_of(method))
        };
    }
    let first = room.address + bytes as u64;
    let free = (0..MOST as u64)
        .rev()
        .map(|n| first + n * size_of::<Timer>() as u64);
    let made = Timers {
        table: room.address,
        free: Mutex::new(free.collect()),
    };
    if TIMERS.set(made).is_err() {
        loud_stop("the GPU timers are installed already");
    }
    Ok(())
}

/// `CreateQuery` for a timer. `None`: it is another kind of query.
///
/// # Safety
/// The game's own arguments, with the turn.
pub(crate) unsafe fn create(description: u64, out: u64) -> Option<u32> {
    let timers = TIMERS.get()?;
    // SAFETY: the caller's promise: a description or null, and a place for a pointer or null.
    unsafe {
        if description == 0 {
            return None;
        }
        let kind = *(description as *const u32);
        if !matches!(kind, TIMESTAMP | TIMESTAMP_DISJOINT) {
            return None;
        }
        if out != 0 {
            let mut free = timers.free.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(at) = free.pop() else {
                loud_stop(&format!("more than {MOST} GPU timers"));
            };
            (at as *mut Timer).write(Timer {
                table: timers.table,
                references: 1,
                kind,
            });
            (out as *mut u64).write(at);
        }
    }
    Some(0)
}

/// Is this query a timer? Then `Begin` and `End` have nothing to do.
///
/// # Safety
/// As for [`timer`].
pub(crate) unsafe fn is_timer(query: u64) -> bool {
    // SAFETY: the caller's promise.
    unsafe { timer(query) }.is_some()
}

/// `GetData` of a timer. `None`: it is another kind of query.
///
/// # Safety
/// As for [`timer`]; `out` is null or has room for `length` bytes.
pub(crate) unsafe fn data(query: u64, out: u64, length: u32) -> Option<u32> {
    const INVALID: u32 = 0x8007_0057;
    // SAFETY: the caller's promise.
    unsafe {
        let timer = timer(query)?;
        if out == 0 {
            return Some(0);
        }
        match (timer.kind, length) {
            (TIMESTAMP, 8) => (out as *mut u64).write_unaligned(0),
            // Ticks in a second, and `Disjoint`.
            (TIMESTAMP_DISJOINT, 16) => (out as *mut [u64; 2]).write_unaligned([1_000_000_000, 1]),
            _ => return Some(INVALID),
        }
    }
    Some(0)
}

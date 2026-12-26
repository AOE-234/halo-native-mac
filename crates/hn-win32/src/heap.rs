//! The memory functions the game calls: C runtime, `HeapAlloc`, `GlobalAlloc`, `VirtualAlloc`.
use crate::{
    asked_by,
    glue::{hn_w32_memory_status, set_errno, set_error},
    memory::{self, HEAP, HeapNumber, Refusal},
};
use hn_abi::{
    GuestCtx, HostFunction,
    hooks::SeeAllocationFn,
    host_fn, host_table, loud_stop,
    memory::{HOST_FUNCTIONS, IMAGE_SLOT, IMAGES, MemoryRange},
};
use hn_image::{Loader, PAGE, page_flags};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    sync::{Mutex, PoisonError},
};

const NOT_ENOUGH_MEMORY: u32 = 8;
const INVALID_HANDLE: u32 = 6;
const INVALID_PARAMETER: u32 = 87;
const INVALID_ADDRESS: u32 = 487;
const ENOMEM: i32 = 12;
const EINVAL: i32 = 22;

host_fn! {
    /// Declared and explained in `hn_abi::hooks`.
    native pub fn hn_live_allocations(see: SeeAllocationFn, context: *mut c_void) {
        // SAFETY: the caller's function and its own context.
        memory::live(&mut |allocation| unsafe { see(context, &raw const allocation) });
    }
}

// --- the C runtime ---

fn or_errno(address: Option<u64>) -> u64 {
    address.unwrap_or_else(|| {
        set_errno(ENOMEM);
        0
    })
}
fn known(address: u64, what: &str) {
    if memory::size_of(address).is_none() {
        loud_stop(&format!("{what}({address:#x}): not a live block"));
    }
}

host_fn! {
    fn malloc[ctx](size: u64) -> u64 {
        or_errno(memory::allocate(size, 16, false, 0, asked_by(ctx)))
    }
}
host_fn! {
    fn calloc[ctx](count: u64, size: u64) -> u64 {
        let size = count.checked_mul(size);
        or_errno(size.and_then(|size| memory::allocate(size, 16, true, 0, asked_by(ctx))))
    }
}
host_fn! {
    fn realloc[ctx](address: u64, size: u64) -> u64 {
        if address == 0 {
            return or_errno(memory::allocate(size, 16, false, 0, asked_by(ctx)));
        }
        known(address, "realloc");
        if size == 0 {
            memory::free(address);
            return 0;
        }
        or_errno(memory::reallocate(address, size, 16, false, false, asked_by(ctx)))
    }
}
host_fn! {
    fn free(address: u64) {
        if address != 0 && !memory::free(address) {
            loud_stop(&format!("free({address:#x}): not a live block"));
        }
    }
}
host_fn! {
    fn _aligned_malloc[ctx](size: u64, align: u64) -> u64 {
        if !align.is_power_of_two() || size == 0 {
            set_errno(EINVAL);
            return 0;
        }
        or_errno(memory::allocate(size, align, false, 0, asked_by(ctx)))
    }
}
host_fn! {
    fn _aligned_free(address: u64) {
        if address != 0 && !memory::free(address) {
            loud_stop(&format!("_aligned_free({address:#x}): not a live block"));
        }
    }
}

// --- HeapAlloc ---

/// `GetProcessHeap`. The heap with number n has the handle (n + 1) times this.
const PROCESS_HEAP: u64 = 0x1_0000;
const ZERO_MEMORY: u32 = 8;
const IN_PLACE_ONLY: u32 = 0x10;
static HEAPS: Mutex<BTreeSet<HeapNumber>> = Mutex::new(BTreeSet::new());

fn heap_number(handle: u64) -> Option<HeapNumber> {
    let number = u16::try_from((handle / PROCESS_HEAP).checked_sub(1)?).ok()?;
    let heaps = HEAPS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = handle.is_multiple_of(PROCESS_HEAP) && (number == 0 || heaps.contains(&number));
    if !known {
        set_error(INVALID_HANDLE);
    }
    known.then_some(number)
}

host_fn! {
    fn GetProcessHeap() -> u64 {
        PROCESS_HEAP
    }
}
host_fn! {
    fn HeapCreate(_options: u32, _initial: u64, most: u64) -> u64 {
        if most != 0 {
            loud_stop("unfinished function KERNEL32.dll!HeapCreate with a largest size");
        }
        let mut heaps = HEAPS.lock().unwrap_or_else(PoisonError::into_inner);
        match (1..HeapNumber::MAX).find(|n| !heaps.contains(n)) {
            Some(number) => {
                heaps.insert(number);
                (u64::from(number) + 1) * PROCESS_HEAP
            }
            None => {
                set_error(NOT_ENOUGH_MEMORY);
                0
            }
        }
    }
}
host_fn! {
    fn HeapDestroy(heap: u64) -> u32 {
        match heap_number(heap) {
            // Windows does not let a program destroy its own first heap.
            None | Some(0) => {
                set_error(INVALID_HANDLE);
                0
            }
            Some(number) => {
                memory::free_heap(number);
                HEAPS.lock().unwrap_or_else(PoisonError::into_inner).remove(&number);
                1
            }
        }
    }
}
host_fn! {
    fn HeapAlloc[ctx](heap: u64, flags: u32, size: u64) -> u64 {
        let Some(heap) = heap_number(heap) else { return 0 };
        let address = memory::allocate(size, 16, flags & ZERO_MEMORY != 0, heap, asked_by(ctx));
        address.unwrap_or_else(|| {
            set_error(NOT_ENOUGH_MEMORY);
            0
        })
    }
}
host_fn! {
    fn HeapReAlloc[ctx](heap: u64, flags: u32, address: u64, size: u64) -> u64 {
        if heap_number(heap).is_none() {
            return 0;
        }
        if address == 0 {
            set_error(INVALID_PARAMETER);
            return 0;
        }
        known(address, "HeapReAlloc");
        let (zero, in_place) = (flags & ZERO_MEMORY != 0, flags & IN_PLACE_ONLY != 0);
        let new = memory::reallocate(address, size, 16, zero, in_place, asked_by(ctx));
        new.unwrap_or_else(|| {
            set_error(NOT_ENOUGH_MEMORY);
            0
        })
    }
}
host_fn! {
    fn HeapFree(heap: u64, _flags: u32, address: u64) -> u32 {
        if heap_number(heap).is_none() {
            return 0;
        }
        if address != 0 && !memory::free(address) {
            loud_stop(&format!("HeapFree({address:#x}): not a live block"));
        }
        1
    }
}
host_fn! {
    fn HeapSize(heap: u64, _flags: u32, address: u64) -> u64 {
        if address==0{return u64::MAX;}
        match heap_number(heap) {
            Some(_) => memory::size_of(address).unwrap_or(u64::MAX),
            None => u64::MAX,
        }
    }
}
host_fn! {
    /// Only advice to Windows' own allocator.
    fn HeapSetInformation(_heap: u64, _class: u32, _data: u64, _size: u64) -> u32 {
        1
    }
}

// --- GlobalAlloc ---

/// How often each movable block is locked. Our handles are the addresses, because nothing ever moves.
static LOCKS: Mutex<BTreeMap<u64, u32>> = Mutex::new(BTreeMap::new());

host_fn! {
    fn GlobalAlloc[ctx](flags: u32, size: u64) -> u64 {
        const MOVABLE: u32 = 2;
        const ZERO: u32 = 0x40;
        match memory::allocate(size, 16, flags & ZERO != 0, 0, asked_by(ctx)) {
            Some(address) => {
                if flags & MOVABLE != 0 {
                    LOCKS.lock().unwrap_or_else(PoisonError::into_inner).insert(address, 0);
                }
                address
            }
            None => {
                set_error(NOT_ENOUGH_MEMORY);
                0
            }
        }
    }
}
host_fn! {
    fn GlobalLock(handle: u64) -> u64 {
        if memory::size_of(handle).is_none() {
            set_error(INVALID_HANDLE);
            return 0;
        }
        if let Some(locks) = LOCKS.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&handle) {
            *locks += 1;
        }
        handle
    }
}
host_fn! {
    fn GlobalUnlock(handle: u64) -> u32 {
        const NOT_LOCKED: u32 = 158;
        match LOCKS.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&handle) {
            None => 1, // a fixed block
            Some(0) => {
                set_error(NOT_LOCKED);
                0
            }
            Some(locks) => {
                *locks -= 1;
                set_error(0);
                (*locks > 0).into()
            }
        }
    }
}
host_fn! {
    /// Gives back null when it worked and the handle when it did not.
    fn LocalFree(handle: u64) -> u64 {
        if handle == 0 || memory::free(handle) {
            LOCKS.lock().unwrap_or_else(PoisonError::into_inner).remove(&handle);
            return 0;
        }
        set_error(INVALID_HANDLE);
        handle
    }
}
host_fn! {
    fn GlobalMemoryStatus(status: *mut [u64; 7]) {
        if status.is_null(){return;}
        let (mut total, mut free) = (0, 0);
        // SAFETY: MEMORYSTATUS is 56 bytes: two 32-bit numbers and six 64-bit ones.
        unsafe {
            hn_w32_memory_status(&mut total, &mut free);
            let load = 100 - free.min(total) * 100 / total;
            let addresses = HEAP.end - HEAP.start;
            status.write([56 | load << 32, total, free, total * 2, total + free, addresses, addresses]);
        }
    }
}

// --- VirtualAlloc ---

const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const DECOMMIT: u32 = 0x4000;
const RELEASE: u32 = 0x8000;
const FREE: u32 = 0x1_0000;
const TOP_DOWN: u32 = 0x10_0000;

fn refuse<T: Default>(why: Refusal) -> T {
    set_error(match why {
        Refusal::Address => INVALID_ADDRESS,
        Refusal::Parameter => INVALID_PARAMETER,
        Refusal::Memory => NOT_ENOUGH_MEMORY,
    });
    T::default()
}

/// Windows' flags are one of eight protections, with "no cache" or "write combine" beside it.
fn sensible(flags: u32) -> bool {
    if flags & 0x100 != 0 {
        loud_stop("unfinished: a guard page (PAGE_GUARD)");
    }
    (flags & 0xff).is_power_of_two() && flags & !0x6ff == 0
}

host_fn! {
    fn VirtualAlloc[ctx](address: u64, size: u64, kind: u32, flags: u32) -> u64 {
        let copy_on_write = page_flags::WRITE_COPY | page_flags::EXECUTE_WRITE_COPY;
        if kind & !(COMMIT | RESERVE | TOP_DOWN) != 0 {
            loud_stop(&format!("unfinished: VirtualAlloc of kind {kind:#x}"));
        }
        if size == 0 || kind & (COMMIT | RESERVE) == 0 || !sensible(flags) || flags & copy_on_write != 0 {
            return refuse(Refusal::Parameter);
        }
        let committed = (kind & COMMIT != 0).then_some(flags);
        let got = if address != 0 && kind & RESERVE == 0 {
            memory::commit(address, size, flags)
        } else {
            let at = (address != 0).then_some(address);
            memory::reserve(at, size, committed, flags, kind & TOP_DOWN != 0, asked_by(ctx))
        };
        got.map_or_else(refuse, |range| range.address)
    }
}
host_fn! {
    fn VirtualFree(address: u64, size: u64, kind: u32) -> u32 {
        let done = match (kind, size) {
            (RELEASE, 0) => memory::release(address),
            (DECOMMIT, _) => memory::decommit(address, size),
            _ => Err(Refusal::Parameter),
        };
        done.map_or_else(refuse, |()| 1)
    }
}
host_fn! {
    fn VirtualProtect(address: u64, size: u64, flags: u32, old: *mut u32) -> u32 {
        if size == 0 || !sensible(flags) {
            return refuse(Refusal::Parameter);
        }
        if old.is_null() {
            const NO_ACCESS: u32 = 998;
            set_error(NO_ACCESS);
            return 0;
        }
        let before = match Loader.image_at(address) {
            Some(image) => image.protect(address, size, flags).ok_or(Refusal::Address),
            None => memory::protect(address, size, flags),
        };
        before.map_or_else(refuse, |before| {
            // SAFETY: the game's own variable.
            unsafe { old.write(before) };
            1
        })
    }
}

/// `MEMORY_BASIC_INFORMATION`.
#[repr(C)]
#[derive(Debug, Default)]
struct BasicInformation {
    base: u64,
    allocation_base: u64,
    allocation_flags: u32,
    partition: u32,
    size: u64,
    state: u32,
    flags: u32,
    kind: u32,
    _end: u32,
}
const _: () = assert!(size_of::<BasicInformation>() == 48);

fn describe(address: u64, ctx: *const GuestCtx) -> BasicInformation {
    const PRIVATE: u32 = 0x2_0000;
    const IMAGE: u32 = 0x100_0000;
    let page = address / PAGE * PAGE;
    let free_until = |end: u64| BasicInformation {
        base: page,
        size: end - page,
        state: FREE,
        flags: page_flags::NO_ACCESS,
        ..Default::default()
    };
    if let Some(image) = Loader.image_at(address) {
        let pages = image.pages_at(address);
        return BasicInformation {
            base: pages.range.address,
            allocation_base: pages.image,
            allocation_flags: page_flags::EXECUTE_WRITE_COPY,
            size: pages.range.size,
            state: COMMIT,
            flags: pages.flags,
            kind: IMAGE,
            ..Default::default()
        };
    }
    if IMAGES.contains(&address) {
        return free_until(page / IMAGE_SLOT * IMAGE_SLOT + IMAGE_SLOT);
    }
    if HEAP.contains(&address) {
        let pages = memory::query(address);
        let Some((start, first_flags)) = pages.region else {
            return free_until(pages.range.address + pages.range.size);
        };
        return BasicInformation {
            base: page,
            allocation_base: start,
            allocation_flags: first_flags,
            size: pages.range.size,
            state: if pages.flags == 0 { RESERVE } else { COMMIT },
            flags: pages.flags,
            kind: PRIVATE,
            ..Default::default()
        };
    }
    // SAFETY: the running thread's registers and its environment block, which has its stack's end and start.
    let (end, start) = unsafe {
        let block = (*ctx).gs_base as *const u64;
        if block.is_null() {
            (0, 0)
        } else {
            (block.add(1).read(), block.add(2).read())
        }
    };
    if (start..end).contains(&address) {
        return BasicInformation {
            base: page,
            allocation_base: start,
            allocation_flags: page_flags::READ_WRITE,
            size: end.next_multiple_of(PAGE) - page,
            state: COMMIT,
            flags: page_flags::READ_WRITE,
            kind: PRIVATE,
            ..Default::default()
        };
    }
    // macOS maps nothing below 4 GB.
    const FIRST_MAPPED: u64 = 1 << 32;
    if address < FIRST_MAPPED {
        return free_until(FIRST_MAPPED);
    }
    if HOST_FUNCTIONS.contains(&address) {
        return free_until(HOST_FUNCTIONS.end);
    }
    loud_stop(&format!(
        "VirtualQuery of {address:#x}, which is not game memory"
    ))
}

host_fn! {
    fn VirtualQuery[ctx](address: u64, answer: *mut BasicInformation, size: u64) -> u64 {
        const BAD_LENGTH: u32 = 24;
        const LAST: u64 = 0x7FFF_FFFE_FFFF;
        if size < 48 {
            set_error(BAD_LENGTH);
            return 0;
        }
        if address > LAST || answer.is_null() {
            return refuse(Refusal::Parameter);
        }
        // SAFETY: the game's own structure.
        unsafe { answer.write(describe(address, ctx)) };
        48
    }
}

/// For the clipboard and other parts that keep a game block: its range.
pub fn block(handle: u64) -> Option<MemoryRange> {
    memory::size_of(handle).map(|size| MemoryRange {
        address: handle,
        size,
    })
}

pub static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": GetProcessHeap, HeapCreate, HeapDestroy, HeapAlloc, HeapReAlloc, HeapFree, HeapSize,
        HeapSetInformation, GlobalAlloc, GlobalLock, GlobalUnlock, LocalFree, GlobalMemoryStatus, VirtualAlloc,
        VirtualFree, VirtualProtect, VirtualQuery
};
pub static C_RUNTIME: &[HostFunction] = host_table! {
    "api-ms-win-crt-heap-l1-1-0.dll": malloc, calloc, realloc, free, _aligned_malloc, _aligned_free
};

//! Windows' thread environment block, and each image's own data for a thread.
//!
//! One cell of memory per thread: the block, the list of thread data that `gs:[58h]` leads to, Windows' extra slots, then
//! the data itself.
use hn_abi::{
    HostError, HostResult,
    memory::{MemoryRange, THREADS},
};
use std::{
    ops::Range,
    ptr::NonNull,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// The last 4 GB of [`THREADS`] are ours. Game stacks go below.
pub const ENVIRONMENTS: Range<u64> = if cfg!(hn_tsan) {
    0x1_1C00_0000..0x1_1E00_0000 // where ThreadSanitizer can follow it
} else {
    THREADS.end - (4 << 30)..THREADS.end
};

const CELL: u64 = 256 << 10;
const BLOCKS: u64 = 0x2000;
const MOST_IMAGES: usize = 512;
const EXTRA_SLOTS: u64 = BLOCKS + 8 * MOST_IMAGES as u64;
const DATA: u64 = EXTRA_SLOTS + 8 * 1024;

// Places in the thread environment block (Windows SDK `winternl.h` and the public symbols of ntdll).
const STACK_BASE: u64 = 0x08;
const STACK_LIMIT: u64 = 0x10;
const SELF: u64 = 0x30;
const PROCESS_ID: u64 = 0x40;
const THREAD_DATA_LIST: u64 = 0x58;
const PROCESS_BLOCK: u64 = 0x60;
const DEALLOCATION_STACK: u64 = 0x1478;
const EXTRA_SLOTS_LIST: u64 = 0x1780;

/// One image's thread data, as it is when a thread starts.
struct Template {
    bytes: Vec<u8>,
    zeros: usize,
}

struct State {
    /// By the index that the image's code uses.
    templates: Vec<Template>,
    /// Live cells by number, and how far each is filled. Cell 0 holds the process block.
    cells: Vec<Option<u64>>,
}

static STATE: Mutex<State> = Mutex::new(State {
    templates: Vec::new(),
    cells: Vec::new(),
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn address(cell: usize) -> u64 {
    ENVIRONMENTS.start + cell as u64 * CELL
}

/// # Safety
/// `at` is 8 bytes of mapped game memory.
unsafe fn put(at: u64, value: u64) {
    // SAFETY: the caller's promise.
    unsafe { (at as *mut u64).write_unaligned(value) }
}

/// Ordinary zeroed memory at exactly this address, or an error. Never replaces what is there.
pub(crate) fn map(at: u64, size: u64) -> HostResult<()> {
    // SAFETY: without MAP_FIXED this never touches memory in use.
    let got = unsafe {
        libc::mmap(
            at as *mut _,
            size as usize,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        )
    };
    if got as u64 == at {
        return Ok(());
    }
    if got != libc::MAP_FAILED {
        unmap(got as u64, size);
    }
    Err(HostError(format!(
        "macOS did not give {size:#x} bytes at {at:#x}"
    )))
}

pub(crate) fn unmap(at: u64, size: u64) {
    // SAFETY: only called for memory that `map` just got or that its owner gave back.
    unsafe { libc::munmap(at as *mut _, size as usize) };
}

/// Keeps the addresses of a cell and gives its memory back, or does so for all of [`ENVIRONMENTS`] at the start. Nobody
/// else may get a place in there: the next thread needs exactly the cell that this one had.
fn close(at: u64, size: u64, flags: i32) -> bool {
    // SAFETY: with MAP_FIXED only for a cell of ours that its thread is done with. Without it, nothing in use is touched.
    let got = unsafe {
        libc::mmap(
            at as *mut _,
            size as usize,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE | flags,
            -1,
            0,
        )
    };
    if got as u64 != at && got != libc::MAP_FAILED {
        unmap(got as u64, size); // another place is of no use
    }
    got as u64 == at
}

impl State {
    fn new_cell(&mut self) -> HostResult<usize> {
        let all = ENVIRONMENTS.end - ENVIRONMENTS.start;
        if self.cells.is_empty() && !close(ENVIRONMENTS.start, all, 0) {
            return Err(HostError(
                "macOS did not give the addresses for thread blocks".into(),
            ));
        }
        let free = self.cells.iter().position(Option::is_none);
        let cell = free.unwrap_or(self.cells.len());
        if address(cell) >= ENVIRONMENTS.end {
            return Err(HostError("too many game threads".into()));
        }
        // SAFETY: a closed cell in our own range, all zero.
        let opened = unsafe {
            let open = libc::PROT_READ | libc::PROT_WRITE;
            libc::mprotect(address(cell) as *mut _, CELL as usize, open) == 0
        };
        if !opened {
            return Err(HostError("macOS has no memory for a thread block".into()));
        }
        if free.is_none() {
            self.cells.push(None);
        }
        self.cells[cell] = Some(DATA);
        Ok(cell)
    }

    fn fill(&mut self, cell: usize, index: usize) -> HostResult<()> {
        let template = &self.templates[index];
        let Some(used) = self.cells[cell].as_mut() else {
            return Ok(());
        };
        let start = used.next_multiple_of(64);
        let end = start + (template.bytes.len() + template.zeros) as u64;
        if end > CELL {
            return Err(HostError("a thread's data does not fit its cell".into()));
        }
        *used = end;
        let base = address(cell);
        // SAFETY: the cell is mapped, and the part from `start` to `end` is unused and zero.
        unsafe {
            std::ptr::copy_nonoverlapping(
                template.bytes.as_ptr(),
                (base + start) as *mut u8,
                template.bytes.len(),
            );
            put(base + BLOCKS + 8 * index as u64, base + start);
        }
        Ok(())
    }
}

/// Gives an image its index, and every thread that already runs its copy of the data.
pub(crate) fn add_template(bytes: Vec<u8>, zeros: usize) -> HostResult<u32> {
    let mut state = state();
    let index = state.templates.len();
    if index == MOST_IMAGES {
        return Err(HostError("too many images with thread data".into()));
    }
    // Check the complete layout even before the first thread exists. All
    // active cells have identical layouts, so publication cannot fail halfway.
    let used = state.templates.iter().fold(DATA, |n, t| {
        n.next_multiple_of(64) + (t.bytes.len() + t.zeros) as u64
    });
    let room = CELL - used.next_multiple_of(64);
    if bytes
        .len()
        .checked_add(zeros)
        .is_none_or(|len| len as u64 > room)
    {
        return Err(HostError("a thread's data does not fit its cell".into()));
    }
    state.templates.push(Template { bytes, zeros });
    for cell in 1..state.cells.len() {
        state.fill(cell, index)?;
    }
    Ok(index as u32)
}

pub(crate) fn create(stack: MemoryRange) -> HostResult<NonNull<u8>> {
    let mut state = state();
    if state.cells.is_empty() {
        state.new_cell()?;
        // SAFETY: cell 0 is mapped and nobody else has it yet.
        unsafe { fill_process_block(address(0)) };
    }
    let cell = state.new_cell()?;
    let block = address(cell);
    // SAFETY: the cell is mapped, zero, and nobody else has it yet.
    unsafe {
        put(block + STACK_BASE, stack.address + stack.size);
        put(block + STACK_LIMIT, stack.address);
        put(block + DEALLOCATION_STACK, stack.address);
        put(block + SELF, block);
        put(block + PROCESS_ID, u64::from(std::process::id()));
        put(block + THREAD_DATA_LIST, block + BLOCKS);
        put(block + PROCESS_BLOCK, address(0));
        put(block + EXTRA_SLOTS_LIST, block + EXTRA_SLOTS);
    }
    for index in 0..state.templates.len() {
        if let Err(error) = state.fill(cell, index) {
            // Restore the reserved PROT_NONE mapping, just as free() does.
            state.cells[cell] = None;
            if !close(block, CELL, libc::MAP_FIXED) {
                hn_abi::loud_stop("macOS did not take a thread block back");
            }
            return Err(error);
        }
    }
    NonNull::new(block as *mut u8).ok_or_else(|| HostError("a block at 0".into()))
}

/// The few fields of the process environment block that code reads without asking a Windows function.
///
/// # Safety
/// `at` is a fresh cell.
unsafe fn fill_process_block(at: u64) {
    // SAFETY: the caller's promise.
    unsafe {
        put(at + 0x10, hn_abi::memory::image_base(0)); // ImageBaseAddress
        ((at + 0x118) as *mut [u32; 2]).write([10, 0]); // OSMajorVersion, OSMinorVersion
        ((at + 0x120) as *mut u16).write(19045); // OSBuildNumber
        ((at + 0x124) as *mut u32).write(2); // OSPlatformId: NT
    }
}

/// # Safety
/// As for [`ImageLoader::free_thread_environment`](hn_abi::ImageLoader::free_thread_environment).
pub(crate) unsafe fn free(block: NonNull<u8>) {
    let mut state = state();
    let at = block.as_ptr() as u64;
    let cell = (at.wrapping_sub(ENVIRONMENTS.start) / CELL) as usize;
    if cell == 0 || address(cell) != at || state.cells.get(cell).copied().flatten().is_none() {
        hn_abi::loud_stop(&format!("freeing {at:#x}, not a thread environment block"));
    }
    state.cells[cell] = None;
    if !close(at, CELL, libc::MAP_FIXED) {
        hn_abi::loud_stop("macOS did not take a thread block back");
    }
}

/// The blocks of all threads there are, for `TlsAlloc` and `TlsFree`, which clear a slot everywhere. The caller holds the
/// turn, so none of them can go away meanwhile.
pub fn live_environments() -> Vec<u64> {
    let state = state();
    let live = state.cells.iter().enumerate().skip(1);
    live.filter(|(_, used)| used.is_some())
        .map(|(cell, _)| address(cell))
        .collect()
}

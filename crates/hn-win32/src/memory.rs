//! All memory the game asks for, in [`HEAP`] and from one allocator.
//!
//! * Blocks up to [`LARGEST_SMALL`] come from slabs: 64 KiB each, cut into equal blocks, all in the first 64 GiB.
//! * Everything else, and every `VirtualAlloc`, is a region of its own above that, on Windows' 64 KiB steps.
//!
//! What we know about a block is kept outside game memory, so a stray write of the game cannot break the allocator. The
//! same calls in the same order give the same addresses, which the referee's twin run needs (plan 3).
//!
//! Nothing here waits, so the lock may be taken with or without the turn.
use hn_abi::{
    loud_stop,
    memory::{self, LiveAllocation, MemoryRange},
};
use hn_image::{HOST_PAGE, PAGE, page_flags};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    ops::Range,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

/// Where all of it lies.
pub const HEAP: Range<u64> = if cfg!(hn_tsan) {
    0x1_1400_0000..0x1_1C00_0000 // where ThreadSanitizer can follow it
} else {
    memory::HEAP
};
/// Where `VirtualAlloc` may start a region.
pub const STEP: u64 = 0x1_0000;
const SMALL: Range<u64> = HEAP.start..HEAP.start + (HEAP.end - HEAP.start) / 16;
const LARGE: Range<u64> = SMALL.end..HEAP.end;
const SLAB: u64 = STEP;
/// Slabs become usable in groups of this many bytes.
const GROUP: u64 = 1 << 20;
const LARGEST_SMALL: u64 = 0x8000;

/// 16 to 128 in steps of 16, then four sizes for every doubling.
const CLASSES: [u32; 40] = {
    let mut sizes = [0; 40];
    let mut n = 0;
    while n < 8 {
        sizes[n] = 16 * (n as u32 + 1);
        n += 1;
    }
    while n < 40 {
        let doubling = (n as u32 - 8) / 4;
        sizes[n] = (128 << doubling) + (32 << doubling) * ((n as u32 - 8) % 4 + 1);
        n += 1;
    }
    sizes
};
const _: () = assert!(CLASSES[39] as u64 == LARGEST_SMALL);

/// The heap a block belongs to, for `HeapDestroy`. 0 is the process heap, which the C runtime uses too.
pub type HeapNumber = u16;

#[derive(Clone, Copy)]
struct Block {
    size: u32,
    live: bool,
    heap: HeapNumber,
    asked_by: u64,
}

#[derive(Default)]
struct Slab {
    /// Place in [`CLASSES`]. Only right while there are blocks.
    class: usize,
    live: u32,
    /// Free blocks. The last one goes first.
    free: Vec<u16>,
    blocks: Vec<Block>,
}

enum Kind {
    Block(HeapNumber),
    /// `VirtualAlloc`: Windows' flags of every page, 0 where nothing is committed, and the flags it was asked for with.
    Pages {
        flags: Vec<u32>,
        first_flags: u32,
    },
}

struct Region {
    /// What the game asked for. The region takes the next multiple of [`STEP`].
    size: u64,
    asked_by: u64,
    kind: Kind,
}

struct Memory {
    slabs: Vec<Slab>,
    /// Slabs with room, by class.
    open: [BTreeSet<u32>; CLASSES.len()],
    empty: BTreeSet<u32>,
    regions: BTreeMap<u64, Region>,
    /// Address space in [`LARGE`] that no region has: start to size. Neighbours are always joined.
    gaps: BTreeMap<u64, u64>,
}

/// What `VirtualQuery` tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    pub range: MemoryRange,
    /// Start of the whole region and the flags it was made with. `None` where nothing is.
    pub region: Option<(u64, u32)>,
    /// 0 where nothing is committed.
    pub flags: u32,
}

/// Why `VirtualAlloc` and its family refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The address is not free, not ours, or not committed.
    Address,
    /// The numbers make no sense together.
    Parameter,
    Memory,
}

fn whole(size: u64, step: u64) -> Option<u64> {
    size.checked_next_multiple_of(step)
}

/// Gives `range` back to macOS and keeps the addresses. It is all zero when it is used again.
fn forget(range: Range<u64>) {
    if range.is_empty() {
        return;
    }
    // SAFETY: MAP_FIXED only ever replaces memory in HEAP, which `memory` reserved and this module alone hands out.
    let got = unsafe {
        libc::mmap(
            range.start as *mut c_void,
            (range.end - range.start) as usize,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE | libc::MAP_FIXED,
            -1,
            0,
        )
    };
    if got as u64 != range.start {
        loud_stop("macOS did not take game memory back");
    }
}

/// Makes whole macOS pages of [`HEAP`] readable and writable. False when macOS has no more.
fn open_pages(range: Range<u64>) -> bool {
    let size = (range.end - range.start) as usize;
    // SAFETY: pages in HEAP, which is ours.
    unsafe {
        libc::mprotect(
            range.start as *mut c_void,
            size,
            libc::PROT_READ | libc::PROT_WRITE,
        ) == 0
    }
}

fn memory() -> MutexGuard<'static, Memory> {
    static MEMORY: OnceLock<Mutex<Memory>> = OnceLock::new();
    let memory = MEMORY.get_or_init(|| {
        let size = (HEAP.end - HEAP.start) as usize;
        // SAFETY: without MAP_FIXED this never touches memory in use.
        let got = unsafe {
            libc::mmap(
                HEAP.start as *mut c_void,
                size,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if got as u64 != HEAP.start {
            loud_stop("macOS did not give the address space for game memory");
        }
        Mutex::new(Memory {
            slabs: Vec::new(),
            open: [const { BTreeSet::new() }; CLASSES.len()],
            empty: BTreeSet::new(),
            regions: BTreeMap::new(),
            gaps: BTreeMap::from([(LARGE.start, LARGE.end - LARGE.start)]),
        })
    });
    memory.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Memory {
    // --- slabs ---

    fn small(&mut self, size: u32, align: u32, heap: HeapNumber, asked_by: u64) -> Option<u64> {
        let fits = |&block: &u32| block >= size && block.is_multiple_of(align);
        let class = CLASSES.iter().position(fits)?;
        let number = match self.open[class].first() {
            Some(&number) => number,
            None => self.new_slab(class)?,
        };
        let slab = &mut self.slabs[number as usize];
        let index = slab.free.pop()?;
        slab.live += 1;
        slab.blocks[index as usize] = Block {
            size,
            live: true,
            heap,
            asked_by,
        };
        if slab.free.is_empty() {
            self.open[class].remove(&number);
        }
        Some(SMALL.start + u64::from(number) * SLAB + u64::from(index) * u64::from(CLASSES[class]))
    }

    fn new_slab(&mut self, class: usize) -> Option<u32> {
        if self.empty.is_empty() {
            let first = self.slabs.len() as u32;
            let start = SMALL.start + u64::from(first) * SLAB;
            if start + GROUP > SMALL.end || !open_pages(start..start + GROUP) {
                return None;
            }
            for number in first..first + (GROUP / SLAB) as u32 {
                self.slabs.push(Slab::default());
                self.empty.insert(number);
            }
        }
        let number = self.empty.pop_first()?;
        let slab = &mut self.slabs[number as usize];
        let count = (SLAB / u64::from(CLASSES[class])) as u16;
        let nothing = Block {
            size: 0,
            live: false,
            heap: 0,
            asked_by: 0,
        };
        slab.class = class;
        slab.free.clear();
        slab.free.extend((0..count).rev());
        slab.blocks.clear();
        slab.blocks.resize(count.into(), nothing);
        self.open[class].insert(number);
        Some(number)
    }

    /// The slab and block at an address, if a live block starts there.
    fn small_at(&self, address: u64) -> Option<(u32, u16)> {
        let offset = address.checked_sub(SMALL.start)?;
        let number = (offset / SLAB) as usize;
        let slab = self.slabs.get(number)?;
        let (offset, size) = (offset % SLAB, u64::from(CLASSES[slab.class]));
        let index = (offset / size) as usize;
        let live = slab.blocks.get(index)?.live;
        (live && offset.is_multiple_of(size)).then_some((number as u32, index as u16))
    }

    fn free_small(&mut self, (number, index): (u32, u16)) {
        let slab = &mut self.slabs[number as usize];
        slab.blocks[index as usize].live = false;
        slab.free.push(index);
        slab.live -= 1;
        let open = &mut self.open[slab.class];
        open.insert(number);
        // One slab of each size stays ready.
        if slab.live == 0 && open.len() > 1 {
            open.remove(&number);
            slab.blocks.clear();
            self.empty.insert(number);
        }
    }

    // --- regions ---

    /// Takes address space: at a fixed place, or the lowest or highest that fits.
    fn take(&mut self, at: Option<u64>, size: u64, align: u64, highest: bool) -> Option<u64> {
        let place = |(&gap, &room): (&u64, &u64)| {
            let start = match at {
                Some(at) => at,
                None if highest => (gap + room).checked_sub(size)? / align * align,
                None => gap.checked_next_multiple_of(align)?,
            };
            (start >= gap && start.checked_add(size)? <= gap + room).then_some((gap, room, start))
        };
        let (gap, room, start) = match at {
            Some(at) => self.gaps.range(..=at).next_back().and_then(place),
            None if highest => self.gaps.iter().rev().find_map(place),
            None => self.gaps.iter().find_map(place),
        }?;
        self.gaps.remove(&gap);
        if start > gap {
            self.gaps.insert(gap, start - gap);
        }
        if start + size < gap + room {
            self.gaps.insert(start + size, gap + room - start - size);
        }
        Some(start)
    }

    fn give_back(&mut self, start: u64, size: u64) {
        let (mut start, mut size) = (start, size);
        forget(start..start + size);
        if let Some(after) = self.gaps.remove(&(start + size)) {
            size += after;
        }
        if let Some((&before, &room)) = self.gaps.range(..start).next_back()
            && before + room == start
        {
            start = before;
            size += room;
        }
        self.gaps.insert(start, size);
    }

    fn large(&mut self, size: u64, align: u64, heap: HeapNumber, asked_by: u64) -> Option<u64> {
        let room = whole(size, STEP)?;
        let start = self.take(None, room, align.max(STEP), false)?;
        if !open_pages(start..start + room) {
            self.give_back(start, room);
            return None;
        }
        let kind = Kind::Block(heap);
        self.regions.insert(
            start,
            Region {
                size,
                asked_by,
                kind,
            },
        );
        Some(start)
    }

    fn drop_region(&mut self, start: u64) {
        if let Some(region) = self.regions.remove(&start) {
            self.give_back(start, region.size.next_multiple_of(STEP));
        }
    }

    /// The region an address lies in.
    fn region_at(&mut self, address: u64) -> Option<(u64, &mut Region)> {
        let (&start, region) = self.regions.range_mut(..=address).next_back()?;
        (address - start < region.size).then_some((start, region))
    }

    /// Start of the region, its pages, and the ones that `address..address + size` touches.
    fn pages_in(&mut self, address: u64, size: u64) -> Option<(u64, &mut Vec<u32>, Range<usize>)> {
        let (start, region) = self.region_at(address)?;
        let Kind::Pages { flags, .. } = &mut region.kind else {
            return None;
        };
        let first = ((address - start) / PAGE) as usize;
        let end = (address - start).checked_add(size.max(1))?.div_ceil(PAGE) as usize;
        (end <= flags.len()).then_some((start, flags, first..end))
    }

    // --- both ---

    fn size_of(&self, address: u64) -> Option<(u64, HeapNumber)> {
        if let Some((slab, index)) = self.small_at(address) {
            let block = &self.slabs[slab as usize].blocks[index as usize];
            return Some((block.size.into(), block.heap));
        }
        let region = self.regions.get(&address)?;
        match region.kind {
            Kind::Block(heap) => Some((region.size, heap)),
            Kind::Pages { .. } => None,
        }
    }

    fn allocate(&mut self, size: u64, align: u64, heap: HeapNumber, asked_by: u64) -> Option<u64> {
        if size <= LARGEST_SMALL && align <= LARGEST_SMALL {
            self.small(size as u32, align as u32, heap, asked_by)
        } else {
            self.large(size, align, heap, asked_by)
        }
    }

    fn free(&mut self, address: u64) -> bool {
        if let Some(place) = self.small_at(address) {
            self.free_small(place);
            true
        } else if self.size_of(address).is_some() {
            self.drop_region(address);
            true
        } else {
            false
        }
    }

    /// Changes a block's size where it is, if there is room.
    fn resize(&mut self, address: u64, size: u64) -> bool {
        if let Some((slab, index)) = self.small_at(address) {
            let slab = &mut self.slabs[slab as usize];
            let room = u64::from(CLASSES[slab.class]);
            // Not for a block that would waste more than half.
            let fits = size <= room && (size > room / 2 || room == 16);
            if fits {
                slab.blocks[index as usize].size = size as u32;
            }
            return fits;
        }
        match self.regions.get_mut(&address) {
            Some(region)
                if size > LARGEST_SMALL && whole(size, STEP) == whole(region.size, STEP) =>
            {
                region.size = size;
                true
            }
            _ => false,
        }
    }
}

/// `align` is a power of two. Null-sized blocks have an address of their own too.
pub fn allocate(size: u64, align: u64, zero: bool, heap: HeapNumber, asked_by: u64) -> Option<u64> {
    let address = memory().allocate(size, align.max(16), heap, asked_by)?;
    // Regions are zero already.
    if zero && address < SMALL.end {
        // SAFETY: a new block of at least this size.
        unsafe { std::ptr::write_bytes(address as *mut u8, 0, size as usize) };
    }
    Some(address)
}

/// `None` when there is no more memory; the old block is then as it was. The old block has to be live.
pub fn reallocate(
    address: u64,
    size: u64,
    align: u64,
    zero: bool,
    in_place: bool,
    asked_by: u64,
) -> Option<u64> {
    let mut memory = memory();
    let (old, heap) = memory.size_of(address)?;
    let fits = address.is_multiple_of(align) && memory.resize(address, size);
    let new = if fits {
        address
    } else if in_place {
        return None;
    } else {
        let new = memory.allocate(size, align.max(16), heap, asked_by)?;
        // Both blocks belong exclusively to this caller until realloc returns.
        drop(memory);
        let bytes = old.min(size) as usize;
        let mut copy = || unsafe {
            std::ptr::copy_nonoverlapping(address as *const u8, new as *mut u8, bytes)
        };
        if bytes >= 4096
            && crate::SETUP
                .get()
                .is_some_and(|s| hn_abi::TurnScheduler::holds_turn(s.turns))
        {
            hn_turn::outside(&mut copy);
        } else {
            copy();
        }
        free(address);
        new
    };
    if zero && size > old {
        // SAFETY: inside the block, after what it held before.
        unsafe { std::ptr::write_bytes((new + old) as *mut u8, 0, (size - old) as usize) };
    }
    Some(new)
}

/// False if no live block starts here.
pub fn free(address: u64) -> bool {
    memory().free(address)
}

pub fn size_of(address: u64) -> Option<u64> {
    memory().size_of(address).map(|(size, _)| size)
}

/// Frees every block of a heap.
pub fn free_heap(heap: HeapNumber) {
    let mut memory = memory();
    let mut blocks = Vec::new();
    for (number, slab) in memory.slabs.iter().enumerate() {
        let of_heap = slab.blocks.iter().enumerate();
        blocks.extend(
            of_heap
                .filter(|(_, block)| block.live && block.heap == heap)
                .map(|(index, _)| (number as u32, index as u16)),
        );
    }
    for place in blocks {
        memory.free_small(place);
    }
    let regions = memory.regions.iter();
    let regions: Vec<u64> = regions
        .filter(|(_, region)| matches!(region.kind, Kind::Block(h) if h == heap))
        .map(|(&start, _)| start)
        .collect();
    for start in regions {
        memory.drop_region(start);
    }
}

// --- whole pages ---

/// A new region. Its pages all have `flags`, or are only reserved when that is `None`.
pub fn reserve(
    at: Option<u64>,
    size: u64,
    flags: Option<u32>,
    first_flags: u32,
    highest: bool,
    asked_by: u64,
) -> Result<MemoryRange, Refusal> {
    let start = at.map(|at| at / STEP * STEP);
    let end = at
        .unwrap_or(0)
        .checked_add(size)
        .ok_or(Refusal::Parameter)?;
    let size = whole(end - start.unwrap_or(0), PAGE).ok_or(Refusal::Parameter)?;
    let room = whole(size, STEP).ok_or(Refusal::Parameter)?;
    if size == 0 {
        return Err(Refusal::Parameter);
    }
    let mut memory = memory();
    let Some(address) = memory.take(start, room, STEP, highest) else {
        return Err(match at {
            Some(_) => Refusal::Address,
            None => Refusal::Memory,
        });
    };
    let mut pages = vec![0; (size / PAGE) as usize];
    if let Some(flags) = flags {
        pages.fill(flags);
        // SAFETY: a new region, in whole macOS pages.
        unsafe { page_flags::apply(address, &pages, 0..pages.len()) };
    }
    let kind = Kind::Pages {
        flags: pages,
        first_flags,
    };
    memory.regions.insert(
        address,
        Region {
            size,
            asked_by,
            kind,
        },
    );
    Ok(MemoryRange { address, size })
}

/// Commits pages of a region. Those that were committed keep what they hold.
pub fn commit(address: u64, size: u64, flags: u32) -> Result<MemoryRange, Refusal> {
    let mut memory = memory();
    let (start, pages, touched) = memory.pages_in(address, size).ok_or(Refusal::Address)?;
    pages[touched.clone()].fill(flags);
    // SAFETY: a region of ours, in whole macOS pages.
    unsafe { page_flags::apply(start, pages, touched.clone()) };
    Ok(MemoryRange {
        address: start + touched.start as u64 * PAGE,
        size: touched.len() as u64 * PAGE,
    })
}

/// Gives pages back but keeps the region. `size` 0 means the whole region, from its start.
pub fn decommit(address: u64, size: u64) -> Result<(), Refusal> {
    let mut memory = memory();
    let (start, region) = memory.region_at(address).ok_or(Refusal::Address)?;
    let size = match size {
        0 if address != start => return Err(Refusal::Address),
        0 => region.size,
        size => size,
    };
    let (start, pages, touched) = memory.pages_in(address, size).ok_or(Refusal::Address)?;
    const PER_HOST: usize = (HOST_PAGE / PAGE) as usize;
    let committed: Vec<usize> = touched.clone().filter(|&page| pages[page] != 0).collect();
    pages[touched.clone()].fill(0);
    let at = |host: usize| start + host as u64 * HOST_PAGE;
    let shared = |host: usize| {
        let group = &pages[host * PER_HOST..pages.len().min((host + 1) * PER_HOST)];
        group.iter().any(|&flags| flags != 0)
    };
    // A macOS page that still has a page in use is cleaned by hand, the others go back whole.
    let (first, end) = (touched.start / PER_HOST, touched.end.div_ceil(PER_HOST));
    for page in committed.iter().filter(|&&page| shared(page / PER_HOST)) {
        let host = at(page / PER_HOST);
        if !open_pages(host..host + HOST_PAGE) {
            return Err(Refusal::Memory);
        }
        let page = (start + *page as u64 * PAGE) as *mut u8;
        // SAFETY: a page of ours that was just made writable, and that nobody uses any more.
        unsafe { std::ptr::write_bytes(page, 0, PAGE as usize) };
    }
    let mut from = first;
    while from < end {
        let kept = (from..end).take_while(|&host| !shared(host)).count();
        forget(at(from)..at(from + kept));
        from += kept.max(1);
    }
    // SAFETY: a region of ours, in whole macOS pages.
    unsafe { page_flags::apply(start, pages, touched) };
    Ok(())
}

/// Ends a region that `reserve` made. `address` is its start.
pub fn release(address: u64) -> Result<(), Refusal> {
    let mut memory = memory();
    match memory.regions.get(&address) {
        Some(region) if matches!(region.kind, Kind::Pages { .. }) => {
            memory.drop_region(address);
            Ok(())
        }
        _ => Err(Refusal::Address),
    }
}

/// New flags for committed pages. Gives back the old ones of the first page.
pub fn protect(address: u64, size: u64, flags: u32) -> Result<u32, Refusal> {
    let mut memory = memory();
    let (start, pages, touched) = memory.pages_in(address, size).ok_or(Refusal::Address)?;
    if pages[touched.clone()].contains(&0) {
        return Err(Refusal::Address);
    }
    let old = pages[touched.start];
    pages[touched.clone()].fill(flags);
    // SAFETY: a region of ours, in whole macOS pages.
    unsafe { page_flags::apply(start, pages, touched) };
    Ok(old)
}

/// The pages from this address in [`HEAP`] on that are alike.
pub fn query(address: u64) -> Pages {
    let mut memory = memory();
    let page = address / PAGE * PAGE;
    let used = SMALL.start + memory.slabs.len() as u64 * SLAB;
    let read_write = page_flags::READ_WRITE;
    let answer = |start: u64, end: u64, region, flags| Pages {
        range: MemoryRange {
            address: start,
            size: end - start,
        },
        region,
        flags,
    };
    if page < used {
        return answer(page, used, Some((SMALL.start, read_write)), read_write);
    }
    if let Some((start, region)) = memory.region_at(page) {
        return match &region.kind {
            Kind::Block(_) => {
                let end = start + region.size.next_multiple_of(PAGE);
                answer(page, end, Some((start, read_write)), read_write)
            }
            Kind::Pages { flags, first_flags } => {
                let first = ((page - start) / PAGE) as usize;
                let same = |flag: &&u32| **flag == flags[first];
                let end = page + flags[first..].iter().take_while(same).count() as u64 * PAGE;
                answer(page, end, Some((start, *first_flags)), flags[first])
            }
        };
    }
    let next = memory.regions.range(page..).next();
    answer(page, next.map_or(HEAP.end, |(&start, _)| start), None, 0)
}

/// Every live allocation, by rising address. `see` must not allocate.
pub fn live(see: &mut dyn FnMut(LiveAllocation)) {
    let memory = memory();
    for (number, slab) in memory.slabs.iter().enumerate() {
        for (index, block) in slab.blocks.iter().enumerate() {
            if block.live {
                see(LiveAllocation {
                    address: SMALL.start
                        + number as u64 * SLAB
                        + index as u64 * u64::from(CLASSES[slab.class]),
                    size: block.size.into(),
                    asked_by: block.asked_by,
                });
            }
        }
    }
    for (&address, region) in &memory.regions {
        see(LiveAllocation {
            address,
            size: region.size,
            asked_by: region.asked_by,
        });
    }
}

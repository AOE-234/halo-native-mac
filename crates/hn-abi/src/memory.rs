//! Where game memory lies, and what the loader and the Windows layer say about it.
use std::ops::Range;

/// All game addresses start here. The engines want `0x1_8000_0000`, but macOS keeps its own libraries there (plan 1.1).
pub const GUEST: Range<u64> = 0x5A00_0000_0000..0x5B00_0000_0000;

/// Converted images, one per [`IMAGE_SLOT`]. All of it fits a 32-bit offset, as Intel code expects of nearby images.
pub const IMAGES: Range<u64> = 0x5A00_0000_0000..0x5A01_0000_0000;
/// The largest image an engine or companion file may have. The largest of the seven engines has 79 MiB. This leaves 32
/// slots; all seven with their companions need 17 (audit 08r).
pub const IMAGE_SLOT: u64 = 0x0800_0000;

/// Fake addresses of host functions, [`HOST_FUNCTION_STEP`] apart. Never mapped, so never readable or executable.
pub const HOST_FUNCTIONS: Range<u64> = 0x5A01_0000_0000..0x5A01_0100_0000;
pub const HOST_FUNCTION_STEP: u64 = 16;
/// The return address game code sees when the host called it. The last host-function address, never given out.
pub const HOST_RETURN: u64 = HOST_FUNCTIONS.end - HOST_FUNCTION_STEP;

/// Thread environment blocks, thread blocks and game stacks.
pub const THREADS: Range<u64> = 0x5A02_0000_0000..0x5A10_0000_0000;
/// Everything the engine allocates. From one allocator, anonymous memory only, never a Metal buffer (plan 1.3).
pub const HEAP: Range<u64> = 0x5A10_0000_0000..0x5B00_0000_0000;

const _: () = {
    assert!(GUEST.start == IMAGES.start && IMAGES.end == HOST_FUNCTIONS.start);
    assert!(HOST_FUNCTIONS.end <= THREADS.start && THREADS.end == HEAP.start);
    assert!(79 << 20 <= IMAGE_SLOT && (IMAGES.end - IMAGES.start) / IMAGE_SLOT >= 17);
    assert!(HEAP.end == GUEST.end && GUEST.end < 0x7FFF_FE00_0000);
};

/// The fixed address of an image. Slot 0 is the engine.
pub const fn image_base(slot: u32) -> u64 {
    let base = IMAGES.start + slot as u64 * IMAGE_SLOT;
    assert!(base < IMAGES.end, "no such image slot");
    base
}

/// What the game may do with a page. Game code is only ever data to us, so there is no "execute", and memory that can be
/// both written and run cannot be asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    None,
    Read,
    ReadWrite,
}

/// A piece of game memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryRange {
    pub address: u64,
    pub size: u64,
}

impl MemoryRange {
    pub fn contains(self, address: u64) -> bool {
        address.wrapping_sub(self.address) < self.size
    }
}

/// One place in an image that holds an address and moves with the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relocation {
    pub rva: u32,
    pub kind: RelocationKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelocationKind {
    /// `IMAGE_REL_BASED_DIR64`: add the distance to a 64-bit address. The only kind 64-bit images use.
    Address64,
}

/// One live allocation, for the referee's address rule (plan 3): start, size, and the place in the engine that asked.
/// `hn_live_allocation` in C.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveAllocation {
    pub address: u64,
    pub size: u64,
    /// Return address of the call that asked for it.
    pub asked_by: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_slots_fill_the_image_range() {
        assert_eq!(image_base(0), 0x5A00_0000_0000);
        assert_eq!(image_base(31) + IMAGE_SLOT, IMAGES.end);
    }
}

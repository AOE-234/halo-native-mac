//! What the converter writes beside the converted code of one DLL, and what the loader makes of it.
//!
//! Everything else (sections, relocations, imports, start values) hn-image reads from the player's own file when it loads it.
//! `include/hn_abi.h` has the two C structures.
use crate::GuestFn;
use std::ffi::{CStr, c_char};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ConvertedFunction {
    pub rva: u32,
    pub reserved: u32,
    pub call: GuestFn,
}

/// The converter defines one `const hn_converted_image` per DLL.
#[repr(C)]
#[derive(Debug)]
pub struct ConvertedImage {
    /// File name in lower case, such as `halo3.dll`.
    pub name: *const c_char,
    /// SHA-256 of the file that was converted. The loader refuses any other.
    pub file_sha256: [u8; 32],
    /// The base the code was converted for: one of [`image_base`](crate::memory::image_base).
    pub base: u64,
    /// The base the file asks for.
    pub preferred_base: u64,
    /// `SizeOfImage` of the file.
    pub size: u32,
    /// Offset of the start-up code, or 0.
    pub entry_rva: u32,
    /// Every place that can be called, sorted by offset, none twice.
    pub functions: *const ConvertedFunction,
    pub function_count: usize,
}

// SAFETY: read-only data made when the program was built.
unsafe impl Sync for ConvertedImage {}

impl ConvertedImage {
    /// # Safety
    /// `name` and `functions` are valid, as the converter writes them.
    pub unsafe fn parts(&self) -> (&CStr, &[ConvertedFunction]) {
        // SAFETY: the caller's promise.
        unsafe {
            (
                CStr::from_ptr(self.name),
                std::slice::from_raw_parts(self.functions, self.function_count),
            )
        }
    }
}

const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<ConvertedFunction>() == 16 && offset_of!(ConvertedFunction, call) == 8);
    assert!(size_of::<ConvertedImage>() == 80);
    assert!(offset_of!(ConvertedImage, file_sha256) == 8);
    assert!(offset_of!(ConvertedImage, base) == 40);
    assert!(offset_of!(ConvertedImage, preferred_base) == 48);
    assert!(offset_of!(ConvertedImage, size) == 56);
    assert!(offset_of!(ConvertedImage, entry_rva) == 60);
    assert!(offset_of!(ConvertedImage, functions) == 64);
    assert!(offset_of!(ConvertedImage, function_count) == 72);
};

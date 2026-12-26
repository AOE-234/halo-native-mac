//! The game's registers. The layout is that of `y0_ctx` in decanter's `include/y0ctx.h` (d248e55), which the converter
//! writes C for. `include/hn_abi.h` has the same layout and both files check every offset.
use std::{ffi::c_void, mem::offset_of};

/// One 128-bit vector register. Aligned to 8, as in the C header.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Xmm(pub [u64; 2]);

impl Xmm {
    pub fn from_f32(v: f32) -> Self {
        Self([u64::from(v.to_bits()), 0])
    }
    pub fn from_f64(v: f64) -> Self {
        Self([v.to_bits(), 0])
    }
    /// The lowest of the four floats.
    pub fn f32(self) -> f32 {
        f32::from_bits(self.0[0] as u32)
    }
    /// The lower of the two doubles.
    pub fn f64(self) -> f64 {
        f64::from_bits(self.0[0])
    }
}

#[repr(C)]
#[derive(Clone, Debug)]
pub struct GuestCtx {
    pub rax: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rbx: u64,
    pub rsp: u64,
    pub rbp: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub rflags: u64,
    /// Flags Intel leaves undefined after the last instruction.
    pub fundef: u32,
    pub mxcsr: u32,
    /// Windows' thread environment block. `[gs_base + 0x58]` leads to the thread blocks.
    pub gs_base: u64,
    pub fs_base: u64,
    pub xmm: [Xmm; 16],
    /// `fxsave` layout.
    pub x87: [u8; 512],
    /// Free for the host. Converted code never reads it.
    pub host: *mut c_void,
    pub mm: [u64; 8],
    /// Upper halves of the 256-bit registers.
    pub ymmh: [Xmm; 16],
}

const _: () = {
    assert!(size_of::<Xmm>() == 16 && align_of::<Xmm>() == 8);
    assert!(size_of::<GuestCtx>() == 1264 && align_of::<GuestCtx>() == 8);
    assert!(offset_of!(GuestCtx, rsp) == 32);
    assert!(offset_of!(GuestCtx, r8) == 64);
    assert!(offset_of!(GuestCtx, rip) == 128);
    assert!(offset_of!(GuestCtx, rflags) == 136);
    assert!(offset_of!(GuestCtx, fundef) == 144);
    assert!(offset_of!(GuestCtx, mxcsr) == 148);
    assert!(offset_of!(GuestCtx, gs_base) == 152);
    assert!(offset_of!(GuestCtx, fs_base) == 160);
    assert!(offset_of!(GuestCtx, xmm) == 168);
    assert!(offset_of!(GuestCtx, x87) == 424);
    assert!(offset_of!(GuestCtx, host) == 936);
    assert!(offset_of!(GuestCtx, mm) == 944);
    assert!(offset_of!(GuestCtx, ymmh) == 1008);
};

impl GuestCtx {
    /// Everything zero, except `mxcsr`, which starts as Windows sets it for a new thread. The stack and `gs_base` are
    /// for whoever makes the thread.
    pub fn new() -> Self {
        Self {
            rax: 0,
            rcx: 0,
            rdx: 0,
            rbx: 0,
            rsp: 0,
            rbp: 0,
            rsi: 0,
            rdi: 0,
            r8: 0,
            r9: 0,
            r10: 0,
            r11: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
            rip: 0,
            rflags: 0,
            fundef: 0,
            mxcsr: 0x1f80,
            gs_base: 0,
            fs_base: 0,
            xmm: [Xmm([0; 2]); 16],
            x87: [0; 512],
            host: std::ptr::null_mut(),
            mm: [0; 8],
            ymmh: [Xmm([0; 2]); 16],
        }
    }
}

impl Default for GuestCtx {
    fn default() -> Self {
        Self::new()
    }
}

//! Numbers: the 22 maths functions that the games import from Windows' C runtime, and Intel's reciprocal estimates.
//!
//! The functions are ported from musl 1.2.3 (MIT). Today's app uses Wine's, which is musl's for most but changed for
//! `sinf`, `cosf`, `asinf` and `acosf`: **for these four our last digit sometimes differs from today's app** (measured
//! against its recording, 27 December 2026). The same bits matter more than the last digit: a different last digit
//! makes games drift apart. So every step that the C compiler fuses for Arm is written out here as [`fused`]. **Do not
//! simplify the arithmetic**, and do not swap in a library that is "just as accurate".
//!
//! Everything here is meant to run with `FPCR.AH` = 1, as all game threads do, and leaves that setting alone.
#![warn(clippy::undocumented_unsafe_blocks)]
pub mod double;
pub mod reciprocal;
mod reduce;
pub mod single;
mod tables;
pub mod windows;

/// a * b + c, rounded once.
#[inline(always)]
fn fused<T: Fused>(a: T, b: T, c: T) -> T {
    a.fused(b, c)
}

trait Fused {
    fn fused(self, b: Self, c: Self) -> Self;
}
impl Fused for f32 {
    #[inline(always)]
    fn fused(self, b: f32, c: f32) -> f32 {
        self.mul_add(b, c)
    }
}
impl Fused for f64 {
    #[inline(always)]
    fn fused(self, b: f64, c: f64) -> f64 {
        self.mul_add(b, c)
    }
}

/// The processor's floating-point settings (`FPCR`). hn-turn sets them for the app; this is for checks.
pub mod settings {
    /// `FPCR.AH`: not-a-numbers as Intel makes them.
    pub const INTEL_NANS: u64 = 1 << 1;

    pub fn read() -> u64 {
        let fpcr;
        // SAFETY: only reads a register.
        unsafe {
            std::arch::asm!("mrs {}, fpcr", out(reg) fpcr, options(nomem, nostack, preserves_flags))
        };
        fpcr
    }

    /// Turns [`INTEL_NANS`] on for this thread. The processor must have FEAT_AFP, as every M4 and M5 does.
    pub fn use_intel_nans() {
        // SAFETY: changes only which not-a-number an operation gives, and how tiny results are flagged.
        unsafe {
            std::arch::asm!("msr fpcr, {}", in(reg) read() | INTEL_NANS, options(nomem, nostack, preserves_flags))
        };
    }
}

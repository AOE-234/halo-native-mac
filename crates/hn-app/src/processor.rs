//! What converted code asks the program for by name (`convert/README.md`): calls through pointers, the ways it stops, and
//! the few Intel instructions that ask or change the processor itself.
use hn_abi::{GuestCtx, host_fn, loud_stop};
use hn_image::describe;
use std::ffi::{CStr, c_char};

host_fn! {
    native pub fn y0_dispatch(ctx: *mut GuestCtx, target: u64) {
        // SAFETY: passed on as it came.
        unsafe { hn_image::hn_dispatch(ctx, target) }
    }
}
host_fn! {
    native pub fn y0_trap(_ctx: *mut GuestCtx, at: u64, why: *const c_char) {
        // SAFETY: a constant of the converted code.
        loud_stop(&format!("{} at {}", unsafe { CStr::from_ptr(why) }.to_string_lossy(), describe(at)))
    }
}
host_fn! {
    native pub fn y0_fault(_ctx: *mut GuestCtx, at: u64, code: u32) {
        loud_stop(&format!("fault {code:#x} at {}", describe(at)))
    }
}
host_fn! {
    native pub fn y0_fastfail(_ctx: *mut GuestCtx, at: u64) {
        loud_stop(&format!("the game gives up at {}", describe(at)))
    }
}

/// eax, ebx, ecx and edx for one question. An Intel processor with everything the converter knows, up to AVX2; the same
/// answers as `IsProcessorFeaturePresent` in hn-win32 gives. After decanter's `host/rt.c` (d248e55, MIT).
fn processor(leaf: u32, sub: u32) -> [u32; 4] {
    let bits = |bits: &[u32]| bits.iter().fold(0, |all, bit| all | 1 << bit);
    let name = |n: usize| {
        let text = b"Apple Silicon";
        let word = |k: usize| {
            let at = |i: usize| text.get(16 * n + 4 * k + i).copied().unwrap_or(0);
            u32::from_le_bytes([at(0), at(1), at(2), at(3)])
        };
        [word(0), word(1), word(2), word(3)]
    };
    match (leaf, sub) {
        (0, _) => [0xd, 0x756e_6547, 0x6c65_746e, 0x4965_6e69], // "GenuineIntel"
        (1, _) => [
            0x0003_06c3,
            0x0010_0800,
            bits(&[0, 1, 9, 12, 13, 19, 20, 22, 23, 25, 26, 27, 28, 29]),
            0x178b_fbff,
        ],
        (7, 0) => [0, bits(&[3, 5, 8, 9, 19]), 0, 0],
        (0xd, 0) => [7, 832, 832, 0],
        (0xd, 1) => [3, 0, 0, 0],
        (0xd, 2) => [256, 576, 0, 0],
        (0x8000_0000, _) => [0x8000_0004, 0, 0, 0],
        (0x8000_0001, _) => [0, 0, bits(&[0, 5]), bits(&[11, 20, 29])],
        (0x8000_0002..=0x8000_0004, _) => name((leaf - 0x8000_0002) as usize),
        _ => [0; 4],
    }
}

host_fn! {
    native pub fn y0_cpuid(ctx: *mut GuestCtx) {
        // SAFETY: the registers of this thread.
        let ctx = unsafe { &mut *ctx };
        let [a, b, c, d] = processor(ctx.rax as u32, ctx.rcx as u32).map(u64::from);
        (ctx.rax, ctx.rbx, ctx.rcx, ctx.rdx) = (a, b, c, d);
    }
}

host_fn! {
    /// Intel's counter, which every engine but Halo 3's reads: ticks of a 3 GHz processor since this Mac started. The
    /// engines measure its speed against Windows' clock when they start, so any steady rate is right. It comes from the
    /// same count as `QueryPerformanceCounter`, so the two never drift apart.
    native pub fn y0_rdtsc(_ctx: *mut GuestCtx) -> u64 {
        hn_win32::uptime_ticks() * RDTSC_PER_TICK
    }
}
/// 3 GHz from 24 MHz.
const RDTSC_PER_TICK: u64 = 125;

/// The Arm setting for an Intel one: which way to round, and whether tiny numbers count as zero.
fn fpcr(before: u64, mxcsr: u32) -> u64 {
    const ROUNDING: u64 = 3 << 22;
    const TINY_IS_ZERO: u64 = 1 << 24;
    let rounding = [0, 2, 1, 3][(mxcsr >> 13 & 3) as usize] << 22;
    let tiny = if mxcsr & 0x8040 != 0 { TINY_IS_ZERO } else { 0 };
    before & !(ROUNDING | TINY_IS_ZERO) | rounding | tiny
}

host_fn! {
    /// `ldmxcsr` has put a new value in the registers. Leaves Intel's rule for "not a number" alone.
    native pub fn y0_set_mxcsr(ctx: *mut GuestCtx) {
        // SAFETY: the registers of this thread, and a setting of this thread that converted code expects to change here.
        unsafe {
            let mut value: u64;
            std::arch::asm!("mrs {}, fpcr", out(reg) value, options(nomem, nostack, preserves_flags));
            value = fpcr(value, (*ctx).mxcsr);
            std::arch::asm!("msr fpcr, {}", in(reg) value, options(nomem, nostack, preserves_flags));
        }
    }
}

host_fn! {
    /// `fxsave` (0) and `fxrstor` (1), for a thread that has nothing in Intel's old number registers, as 64-bit Windows
    /// code never does. The `xsave` family stops: no engine has been seen to use it.
    native pub fn y0_xsave(ctx: *mut GuestCtx, at: u64, kind: i32, _parts: u64) {
        const MXCSR: usize = 24;
        const MXCSR_MASK: usize = 28;
        const XMM: usize = 160;
        /// Where the converter keeps the control word, as the difference from what Windows starts with.
        const CONTROL: usize = 72;
        // SAFETY: the game's own 512 bytes, and the registers of this thread.
        unsafe {
            let (ctx, area) = (&mut *ctx, at as *mut u8);
            if ctx.x87[..CONTROL].iter().any(|&b| b != 0) {
                loud_stop("fxsave with something in the old number registers");
            }
            match kind {
                0 => {
                    let control = u16::from_le_bytes([ctx.x87[CONTROL], ctx.x87[CONTROL + 1]]) ^ 0x27f;
                    area.write_bytes(0, XMM);
                    area.cast::<u16>().write_unaligned(control);
                    area.add(MXCSR).cast::<u32>().write_unaligned(ctx.mxcsr);
                    area.add(MXCSR_MASK).cast::<u32>().write_unaligned(0xffff);
                    area.add(XMM).cast::<[hn_abi::Xmm; 16]>().write_unaligned(ctx.xmm);
                }
                1 => {
                    let control = (area.cast::<u16>().read_unaligned() ^ 0x27f).to_le_bytes();
                    ctx.x87[CONTROL..CONTROL + 2].copy_from_slice(&control);
                    ctx.mxcsr = area.add(MXCSR).cast::<u32>().read_unaligned();
                    ctx.xmm = area.add(XMM).cast::<[hn_abi::Xmm; 16]>().read_unaligned();
                    y0_set_mxcsr(ctx);
                }
                _ => loud_stop(&format!("unfinished Intel instruction of the xsave family, kind {kind}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processor_says_who_it_is() {
        let [most, b, c, d] = processor(0, 0);
        assert_eq!(most, 0xd);
        let name = [b, d, c].map(u32::to_le_bytes).concat();
        assert_eq!(name, b"GenuineIntel");
        assert_eq!(processor(0x8000_0002, 0)[0].to_le_bytes(), *b"Appl");
        assert_eq!(processor(99, 0), [0; 4]);
    }

    #[test]
    fn rdtsc_is_a_steady_3_ghz() {
        let mut ctx = GuestCtx::new();
        // SAFETY: it only reads a clock.
        let mut read = || unsafe { y0_rdtsc(&mut ctx) };
        let nanoseconds = || {
            let mut now = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: room for one time.
            unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut now) };
            now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64
        };
        // It is what it was, three times macOS' nanoseconds, now without their rounding: always between two readings of
        // macOS' clock, or one tick beside them (`uptime_ticks`). So the speed is right as well, however busy the Mac is.
        let mut last = 0;
        for round in 0..100_000 {
            if round % 10_000 == 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let (before, now) = (nanoseconds() * 3, read());
            let after = (nanoseconds() + 1) * 3;
            assert!(before <= now + RDTSC_PER_TICK && now <= after + RDTSC_PER_TICK);
            assert!(now >= last);
            last = now;
        }
    }

    #[test]
    fn rounding_and_tiny_numbers() {
        let keep = 1 << 1;
        assert_eq!(fpcr(keep, 0x1f80), keep);
        assert_eq!(fpcr(keep, 0x9fc0), keep | 1 << 24);
        // Down, up, toward zero.
        for (intel, arm) in [(1, 2), (2, 1), (3, 3)] {
            assert_eq!(fpcr(!0, 0x1f80 | intel << 13) >> 22 & 7, arm);
        }
    }

    #[test]
    fn fxsave_and_back() {
        let mut ctx = GuestCtx::new();
        ctx.xmm[3] = hn_abi::Xmm([7, 8]);
        let mut area = [0xffu8; 512];
        // SAFETY: room for all of it.
        unsafe {
            y0_xsave(&mut ctx, area.as_mut_ptr() as u64, 0, 0);
            assert_eq!(area[..2], 0x27fu16.to_le_bytes());
            assert_eq!(area[24..28], 0x1f80u32.to_le_bytes());
            ctx.xmm[3] = Default::default();
            y0_xsave(&mut ctx, area.as_mut_ptr() as u64, 1, 0);
        }
        assert_eq!(ctx.xmm[3], hn_abi::Xmm([7, 8]));
        assert_eq!(ctx.x87, [0; 512]);
    }
}

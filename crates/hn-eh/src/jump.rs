//! `setjmp` and `longjmp`. A jump takes the same way as an exception, so clean-up code runs, as Microsoft's does.
use crate::{
    frame::{open_functions, read, write},
    raise::{Flight, refuse_busy, return_address, throw},
};
use hn_abi::{GuestCtx, Xmm, host_fn, loud_stop};
use hn_image::describe;

/// `_JUMP_BUFFER`: the frame, rbx, rsp, rbp, rsi, rdi, r12 to r15, the place, the float rules, and xmm6 to xmm15.
#[derive(Clone, Copy)]
pub struct Buffer {
    words: [u64; 12],
    vectors: [Xmm; 10],
}
const FRAME: usize = 0;
const RSP: usize = 2;
const PLACE: usize = 10;
const FLOATS: usize = 11;
const VECTORS: u64 = 0x60;
/// The bits of `mxcsr` that change how numbers are worked out.
const RULES: u32 = 0xFFC0;

impl Buffer {
    pub fn cleans_up(&self) -> bool {
        self.words[FRAME] != 0
    }
    pub fn place(&self) -> u64 {
        self.words[PLACE]
    }
    /// Puts the registers back. Returns where the function goes on.
    pub fn restore(&self, ctx: *mut GuestCtx) -> u64 {
        // SAFETY: the running fiber's registers.
        let c = unsafe { &mut *ctx };
        [
            _,
            c.rbx,
            c.rsp,
            c.rbp,
            c.rsi,
            c.rdi,
            c.r12,
            c.r13,
            c.r14,
            c.r15,
            _,
            _,
        ] = self.words;
        c.xmm[6..].copy_from_slice(&self.vectors);
        self.place()
    }
}

host_fn! {
    /// Both names take a buffer and a frame. Without a frame, `longjmp` runs no clean-up code.
    pub fn __intrinsic_setjmp[ctx](buffer: u64, frame: u64) -> i32 {
        // SAFETY: the running fiber's registers, and the game's own buffer of 256 bytes.
        unsafe {
            let c = &*ctx;
            let floats = u64::from(c.mxcsr) | 0x027F << 32;
            write(buffer, [frame, c.rbx, c.rsp + 8, c.rbp, c.rsi, c.rdi, c.r12, c.r13, c.r14, c.r15, return_address(ctx), floats]);
            for (k, v) in c.xmm[6..].iter().enumerate() {
                write(buffer + VECTORS + 16 * k as u64, *v);
            }
        }
        0
    }
}

host_fn! {
    pub fn longjmp[ctx](at: u64, value: i32) {
        // SAFETY: the game's own buffer, filled by setjmp.
        let buffer = unsafe {
            Buffer {
                words: read(at),
                vectors: read(at + VECTORS),
            }
        };
        let from = return_address(ctx);
        // SAFETY: the running fiber's registers.
        let now = unsafe { (*ctx).mxcsr };
        if (now ^ buffer.words[FLOATS] as u32) & RULES != 0 {
            loud_stop(&format!("longjmp at {} to a place with other float rules", describe(from)));
        }
        // SAFETY: as above.
        let target = unsafe { open_functions(ctx).find(|f| (**f).rsp == buffer.words[RSP]) };
        let Some(target) = target else {
            loud_stop(&format!("longjmp at {} to {}, a function that has ended", describe(from), describe(buffer.place())));
        };
        // SAFETY: as above; the game's stack is free below the return address.
        unsafe {
            let mut flight = Flight::jump(target, buffer, if value == 0 { 1 } else { u64::from(value as u32) }, from);
            flight.free_below((*ctx).rsp);
            for f in open_functions(ctx).take_while(|f| *f != target) {
                refuse_busy((*f).cleaning, &flight);
            }
            throw(flight)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_keeps_every_register_windows_keeps() {
        let stack = [0x5A00_0000_1234u64, 0];
        let mut buffer = [0u64; 32];
        let mut c = GuestCtx::new();
        (c.rcx, c.rdx, c.rsp) = (buffer.as_mut_ptr() as u64, 0x77, stack.as_ptr() as u64);
        (c.rbx, c.rbp, c.rsi, c.rdi, c.r12, c.r13, c.r14, c.r15) = (1, 2, 3, 4, 5, 6, 7, 8);
        for (k, v) in c.xmm.iter_mut().enumerate() {
            *v = Xmm([k as u64, 100]);
        }
        let (before, rsp) = (c.clone(), c.rsp);
        // SAFETY: registers with a stack and a buffer.
        unsafe { __intrinsic_setjmp(&raw mut c) };
        assert_eq!((c.rax, c.rsp), (0, rsp + 8));
        assert_eq!(
            buffer[..12],
            [
                0x77,
                1,
                rsp + 8,
                2,
                3,
                4,
                5,
                6,
                7,
                8,
                0x5A00_0000_1234,
                0x027F_0000_1F80
            ]
        );
        // SAFETY: the buffer above.
        let read = unsafe {
            Buffer {
                words: read(before.rcx),
                vectors: read(before.rcx + VECTORS),
            }
        };
        let mut after = GuestCtx::new();
        assert!(read.cleans_up() && read.restore(&raw mut after) == 0x5A00_0000_1234);
        assert_eq!((after.rbx, after.r15, after.rsp), (1, 8, rsp + 8));
        assert_eq!(after.xmm[6..], before.xmm[6..]);
        assert_eq!(after.xmm[5], Xmm([0, 0]));
    }
}

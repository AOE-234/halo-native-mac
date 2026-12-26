//! `RtlCaptureContext`, `RtlLookupFunctionEntry` and `RtlVirtualUnwind`, which the engines only use to describe a failure
//! before they end. The last one is from decanter's host/unwind.c (d248e55, MIT, `convert/LICENSE-decanter`).
//!
//! They read the game's own stack. Converted functions keep every return address there, but not every saved register, so
//! the places are right and the registers of outer functions may not be.
use crate::{
    frame::{read, write},
    raise::return_address,
};
use hn_abi::{GuestCtx, Xmm, host_fn, loud_stop};
use hn_image::{Loader, describe};

/// Size of `CONTEXT`, and the places in it.
pub const CONTEXT_SIZE: u64 = 0x4D0;
const FLAGS: u64 = 0x30;
const MXCSR: u64 = 0x34;
const EFLAGS: u64 = 0x44;
const REGISTERS: u64 = 0x78;
const RIP: u64 = 0xF8;
const SAVED_FLOATS: u64 = 0x100;
const VECTORS: u64 = 0x1A0;

/// Fills a `CONTEXT` for the game code that called the host function running now.
///
/// # Safety
/// `ctx` is as it was when a host function began, and `to` has room for [`CONTEXT_SIZE`] bytes.
pub unsafe fn capture(ctx: *const GuestCtx, to: u64) {
    // SAFETY: the caller's promise.
    unsafe {
        let c = &*ctx;
        (to as *mut u8).write_bytes(0, CONTEXT_SIZE as usize);
        write(to + FLAGS, 0x0010_001F_u32);
        write(to + MXCSR, c.mxcsr);
        write(to + EFLAGS, c.rflags as u32 | 0x202);
        write(to + SAVED_FLOATS + 24, c.mxcsr);
        let registers = [
            c.rax,
            c.rcx,
            c.rdx,
            c.rbx,
            c.rsp + 8,
            c.rbp,
            c.rsi,
            c.rdi,
            c.r8,
            c.r9,
            c.r10,
            c.r11,
            c.r12,
            c.r13,
            c.r14,
            c.r15,
        ];
        write(to + REGISTERS, registers);
        write(to + RIP, return_address(ctx));
        write(to + VECTORS, c.xmm);
    }
}

host_fn! {
    pub fn RtlCaptureContext[ctx](to: u64) {
        // SAFETY: the game's own CONTEXT.
        unsafe { capture(ctx, to) }
    }
}

/// The `RUNTIME_FUNCTION` that covers an address, and the base of its image.
fn entry_for(place: u64) -> Option<(u64, u64)> {
    let base = Loader.image_at(place)?.base();
    let rva = (place - base) as u32;
    // SAFETY: a loaded image: its headers, and the table they name, sorted by start.
    unsafe {
        let headers = base + u64::from(read::<u32>(base + 0x3C));
        let [table, size]: [u32; 2] = read(headers + 0xA0);
        let (table, count) = (base + u64::from(table), u64::from(size / 12));
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            let [begin, end]: [u32; 2] = read(table + 12 * middle);
            if rva < begin {
                high = middle;
            } else if rva >= end {
                low = middle + 1;
            } else {
                return Some((table + 12 * middle, base));
            }
        }
    }
    None
}

host_fn! {
    pub fn RtlLookupFunctionEntry(place: u64, base: *mut u64, _history: u64) -> u64 {
        let (entry, image) = entry_for(place).unwrap_or((0, 0));
        if !base.is_null() {
            // SAFETY: the game's own variable.
            unsafe { base.write(image) };
        }
        entry
    }
}

/// A `CONTEXT` that is taken back one function.
struct Registers(u64);
impl Registers {
    fn get(&self, n: u8) -> u64 {
        // SAFETY: a CONTEXT; n is below 16.
        unsafe { read(self.0 + REGISTERS + 8 * u64::from(n)) }
    }
    fn set(&self, n: u8, value: u64) {
        // SAFETY: as above.
        unsafe { write(self.0 + REGISTERS + 8 * u64::from(n), value) }
    }
    fn pop(&self) -> u64 {
        let rsp = self.get(4);
        self.set(4, rsp + 8);
        // SAFETY: the game's stack.
        unsafe { read(rsp) }
    }
    fn set_vector(&self, n: u8, from: u64) {
        // SAFETY: a CONTEXT and the game's stack.
        unsafe { write(self.0 + VECTORS + 16 * u64::from(n), read::<Xmm>(from)) }
    }
}

host_fn! {
    pub fn RtlVirtualUnwind(wanted: u32, image: u64, place: u64, entry: u64, context: u64, data: *mut u64, frame: *mut u64, _saved: u64) -> u64 {
        let registers = Registers(context);
        let mut establisher = registers.get(4);
        let mut handler = 0;
        // SAFETY: the game's own variables, its image and its stack.
        unsafe {
            if entry != 0 {
                let mut info = image + u64::from(read::<u32>(entry + 8));
                let depth = place - image - u64::from(read::<u32>(entry));
                let mut first = true;
                loop {
                    let [head, prologue, count, pointer]: [u8; 4] = read(info);
                    let reached = |offset: u8| !first || depth >= u64::from(prologue) || u64::from(offset) <= depth;
                    let code = |k: u64| read::<u16>(info + 4 + 2 * k);
                    let long = |k: u64| u64::from(read::<u32>(info + 4 + 2 * k));
                    if pointer & 15 != 0 {
                        establisher = registers.get(pointer & 15) - 16 * u64::from(pointer >> 4);
                    }
                    let mut k = 0;
                    while k < u64::from(count) {
                        let (offset, step, more) = (code(k) as u8, code(k) >> 8 & 15, (code(k) >> 12) as u8);
                        if reached(offset) {
                            let rsp = registers.get(4);
                            match step {
                                0 => { let value = registers.pop(); registers.set(more, value) }
                                1 => registers.set(4, rsp + if more == 0 { 8 * u64::from(code(k + 1)) } else { long(k + 1) }),
                                2 => registers.set(4, rsp + 8 * u64::from(more) + 8),
                                3 => registers.set(4, registers.get(pointer & 15) - 16 * u64::from(pointer >> 4)),
                                4 => registers.set(more, read(establisher + 8 * u64::from(code(k + 1)))),
                                5 => registers.set(more, read(establisher + long(k + 1))),
                                8 => registers.set_vector(more, establisher + 16 * u64::from(code(k + 1))),
                                9 => registers.set_vector(more, establisher + long(k + 1)),
                                _ => loud_stop(&format!("RtlVirtualUnwind: step {step} at {}", describe(place))),
                            }
                        }
                        k += match (step, more) { (1, 0) | (4 | 8, _) => 2, (1 | 5 | 9, _) => 3, _ => 1 };
                    }
                    let tail = info + 4 + 2 * u64::from(count).next_multiple_of(2);
                    if head >> 3 & 4 != 0 {
                        info = image + u64::from(read::<u32>(tail + 8));
                        first = false;
                        continue;
                    }
                    if first && u32::from(head >> 3) & wanted & 3 != 0 {
                        handler = image + u64::from(read::<u32>(tail));
                        if !data.is_null() { data.write(tail + 4); }
                    }
                    break;
                }
            }
            let back = registers.pop();
            write(context + RIP, back);
            if !frame.is_null() { frame.write(establisher); }
        }
        handler
    }
}

#[test]
fn optional_unwind_outputs_may_be_null() {
    let mut regs = [0u64; CONTEXT_SIZE as usize / 8];
    let ret = 0x1234u64;
    regs[REGISTERS as usize / 8 + 4] = &raw const ret as u64;
    let entry = [0u32, 0, 0];
    let image = [9u32, 32];
    let base = image.as_ptr() as u64;
    let mut stack = [0u128; 32];
    let mut ctx = GuestCtx {
        rsp: stack.as_mut_ptr_range().end as u64,
        ..Default::default()
    };
    let result = unsafe {
        hn_abi::call_guest(
            &raw mut ctx,
            RtlVirtualUnwind,
            &[
                1,
                base,
                base,
                entry.as_ptr() as u64,
                regs.as_mut_ptr() as u64,
                0,
                0,
                0,
            ],
        )
    };
    assert_eq!(result, base + 32);
    assert_eq!(regs[RIP as usize / 8], ret);
}

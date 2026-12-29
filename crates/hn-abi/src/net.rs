//! The last net: a mistake ends with a sentence and an exit code instead of a macOS crash report. It is a net, not
//! permission. No test provokes it, and a caught fault still counts as a crash (plan 2).
//!
//! Before that sentence it says where the program was: the registers, the calls that led there, and what lay at every
//! address of game memory in a register. An address alone did not show who had spoiled the memory (report 98). A place in
//! the program is `program+0x...`, the same in the program before `bundle.zsh` strips its names.
use crate::exit::{EXIT_ABORT, EXIT_FAULT, EXIT_RUST_PANIC, end, loud_stop, stop, write_stderr};
use crate::memory::GUEST;
use libc::{SIGABRT, SIGBUS, SIGILL, SIGSEGV, SIGTRAP, c_int, c_void, sigaction, siginfo_t};
use std::{
    mem::zeroed,
    ptr::null_mut,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

const CAUGHT: [(c_int, &[u8]); 5] = [
    (SIGSEGV, b"SIGSEGV"),
    (SIGBUS, b"SIGBUS"),
    (SIGILL, b"SIGILL"),
    (SIGTRAP, b"SIGTRAP"),
    (SIGABRT, b"SIGABRT"),
];

/// Where the program itself lies, looked up before anything can go wrong.
static PROGRAM: AtomicU64 = AtomicU64::new(0);
/// No program of ours is larger.
const LARGEST: u64 = 1 << 30;
/// So many calls are followed back.
const CALLS: usize = 40;

unsafe extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_read_overwrite(task: u32, from: u64, bytes: u64, to: u64, read: *mut u64) -> c_int;
    fn _dyld_get_image_header(image: u32) -> *const c_void;
}

/// The exit code for a signal the net catches.
pub fn exit_code_for(signal: c_int) -> i32 {
    if signal == SIGABRT {
        EXIT_ABORT
    } else {
        EXIT_FAULT
    }
}

/// Every program we write calls this first. It covers panics on every thread, and SIGSEGV, SIGBUS, SIGILL, SIGTRAP and
/// SIGABRT. `std::set_terminate` belongs to hn-eh.
///
/// A stack overflow is caught only on threads that have a signal stack. Rust gives one to the threads it starts; hn-turn
/// has to do so (`sigaltstack`) for the threads it makes itself.
pub fn install_fault_net() {
    std::panic::set_hook(Box::new(|panic| stop(EXIT_RUST_PANIC, &panic.to_string())));
    // SAFETY: only asks; image 0 is the program.
    PROGRAM.store(unsafe { _dyld_get_image_header(0) } as u64, Relaxed);
    for (signal, _) in CAUGHT {
        // SAFETY: an all-zero `sigaction` is valid, and the handler has the form SA_SIGINFO asks for.
        let result = unsafe {
            let mut action: sigaction = zeroed();
            action.sa_sigaction = on_fault as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigfillset(&mut action.sa_mask);
            sigaction(signal, &action, null_mut())
        };
        if result != 0 {
            loud_stop("install_fault_net: macOS refused a signal handler")
        }
    }
}

/// True when all five signals lead to the net. Only asks macOS; raises nothing.
pub fn net_is_installed() -> bool {
    CAUGHT.iter().all(|&(signal, _)| {
        // SAFETY: with a null new action this only reads the current one.
        unsafe {
            let mut now: sigaction = zeroed();
            sigaction(signal, std::ptr::null(), &mut now) == 0
                && now.sa_sigaction == on_fault as *const () as usize
        }
    })
}

/// Only `write`, `_exit` and the kernel's own reading here: no memory, no locks, nothing that can panic.
extern "C" fn on_fault(signal: c_int, info: *mut siginfo_t, context: *mut c_void) {
    let address = if info.is_null() {
        0
    } else {
        // SAFETY: macOS passes a valid record with SA_SIGINFO.
        unsafe { (*info).si_addr() as u64 }
    };
    let context = context.cast::<libc::ucontext_t>();
    // SAFETY: macOS passes the thread's own registers with SA_SIGINFO.
    let registers = unsafe { context.as_ref().and_then(|c| c.uc_mcontext.as_ref()) };
    if let Some(all) = registers {
        let r = &all.__ss;
        let at = Place {
            x: r.__x,
            fp: r.__fp,
            lr: r.__lr,
            sp: r.__sp,
            pc: r.__pc,
        };
        at.tell(PROGRAM.load(Relaxed), &mut |line| {
            write_stderr(line.bytes());
        });
    }
    let mut line = Line::new();
    describe(&mut line, signal, address);
    write_stderr(line.bytes());
    end(exit_code_for(signal))
}

/// `N` words at an address, if all of them can be read. The kernel reads: a bad address is an answer and no second fault.
fn words<const N: usize>(from: u64) -> Option<[u64; N]> {
    let (mut to, mut read) = ([0; N], 0);
    let bytes = size_of_val(&to) as u64;
    // SAFETY: the kernel writes `bytes` to `to` or answers with an error.
    let error = unsafe {
        let place = to.as_mut_ptr() as u64;
        mach_vm_read_overwrite(mach_task_self_, from, bytes, place, &raw mut read)
    };
    (error == 0 && read == bytes).then_some(to)
}

/// A thread's registers at the moment it was stopped.
struct Place {
    x: [u64; 29],
    fp: u64,
    lr: u64,
    sp: u64,
    pc: u64,
}
impl Place {
    fn tell(&self, program: u64, say: &mut impl FnMut(&Line)) {
        let mut line = Line::new();
        line.push(b"[net] at ");
        line.code(self.pc, program);
        line.push(b" from ");
        line.code(self.lr, program);
        line.push(b" sp ");
        line.hex(self.sp);
        line.end(say);
        for (n, four) in self.x.chunks(4).enumerate() {
            line.push(b"[net] x");
            line.number(4 * n);
            for &x in four {
                line.push(b" ");
                line.hex(x);
            }
            line.end(say);
        }
        // Each frame begins with the one before it and the place to go back to. The stack grows down.
        let mut frame = self.fp;
        for _ in 0..CALLS {
            let Some([before, back]) = words::<2>(frame) else {
                break;
            };
            line.push(b"[net] called from ");
            line.code(back, program);
            line.end(say);
            if before <= frame {
                break;
            }
            frame = before;
        }
        for (n, &x) in self.x.iter().enumerate() {
            // Two words before it too: an allocator keeps the size of a block there.
            let from = (x & !7).wrapping_sub(16);
            if GUEST.contains(&x)
                && let Some(found) = words::<6>(from)
            {
                line.push(b"[net] x");
                line.number(n);
                line.push(b"-16:");
                for word in found {
                    line.push(b" ");
                    line.hex(word);
                }
                line.end(say);
            }
        }
    }
}

fn describe(line: &mut Line, signal: c_int, address: u64) {
    let name = CAUGHT.iter().find(|c| c.0 == signal);
    line.push(if signal == SIGABRT {
        b"stop 74: "
    } else {
        b"stop 75: "
    });
    line.push(name.map_or(b"signal", |c| c.1));
    line.push(b" at ");
    line.hex(address);
    line.push(b", caught by the net\n");
}

/// A line of text that needs no memory. What does not fit is left out.
struct Line {
    text: [u8; 160],
    used: usize,
}
impl Line {
    fn new() -> Self {
        Self {
            text: [0; 160],
            used: 0,
        }
    }
    fn push(&mut self, bytes: &[u8]) {
        for (to, from) in self.text.iter_mut().skip(self.used).zip(bytes) {
            *to = *from;
            self.used += 1;
        }
    }
    fn hex(&mut self, number: u64) {
        self.push(b"0x");
        for shift in (0..16).rev() {
            let digit = (number >> (shift * 4)) as u8 & 15;
            self.push(&[digit + if digit < 10 { b'0' } else { b'a' - 10 }]);
        }
    }
    /// Below 100.
    fn number(&mut self, n: usize) {
        if n > 9 {
            self.push(&[b'0' + (n / 10 % 10) as u8]);
        }
        self.push(&[b'0' + (n % 10) as u8]);
    }
    fn code(&mut self, address: u64, program: u64) {
        let offset = address.wrapping_sub(program);
        if offset < LARGEST {
            self.push(b"program+");
            self.hex(offset);
        } else {
            self.hex(address);
        }
    }
    /// Says the line and begins the next one.
    fn end(&mut self, say: &mut impl FnMut(&Line)) {
        self.push(b"\n");
        say(self);
        self.used = 0;
    }
    fn bytes(&self) -> &[u8] {
        self.text.get(..self.used).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(signal: c_int, address: u64) -> String {
        let mut line = Line::new();
        describe(&mut line, signal, address);
        String::from_utf8(line.bytes().to_vec()).unwrap()
    }

    // Calls the wording directly. No signal is raised.
    #[test]
    fn the_net_says_what_it_caught() {
        assert_eq!(
            text(SIGBUS, 0x5a00_0000_beef),
            "stop 75: SIGBUS at 0x00005a000000beef, caught by the net\n"
        );
        assert_eq!(
            text(SIGABRT, 0),
            "stop 74: SIGABRT at 0x0000000000000000, caught by the net\n"
        );
        for (signal, _) in CAUGHT {
            let code = exit_code_for(signal);
            assert!(text(signal, 0).starts_with(&format!("stop {code}: SIG")));
        }
    }

    // Registers made up here. The frames are this test's own memory, and nothing is mapped at the address behind them.
    #[test]
    fn the_net_says_where_and_who_called() {
        const PROGRAM: u64 = 0x1_0000_0000;
        let first = [0u64, PROGRAM + 0x30];
        let second = [first.as_ptr() as u64, PROGRAM + 0x20];
        let tell = |fp| {
            let mut x = [0; 29];
            (x[1], x[28]) = (0x77, GUEST.start + 0x20);
            let at = Place {
                x,
                fp,
                lr: PROGRAM + 0x10,
                sp: 0x99,
                pc: PROGRAM + 0xabc,
            };
            let mut said = Vec::new();
            at.tell(PROGRAM, &mut |line| said.extend_from_slice(line.bytes()));
            String::from_utf8(said).unwrap()
        };
        let said = tell(second.as_ptr() as u64);
        let has = |line: &str| assert!(said.lines().any(|l| l == line), "{line}\n{said}");
        has(
            "[net] at program+0x0000000000000abc from program+0x0000000000000010 sp 0x0000000000000099",
        );
        has(&format!(
            "[net] x0 0x{:016x} 0x{:016x} 0x{:016x} 0x{:016x}",
            0, 0x77, 0, 0
        ));
        has(&format!("[net] x28 0x{:016x}", GUEST.start + 0x20));
        has("[net] called from program+0x0000000000000020");
        // An address that cannot be read is left out: an answer of macOS, no second fault.
        assert!(words::<2>(8).is_none() && words::<6>(GUEST.start).is_none());
        assert!(!said.contains("-16:") && !tell(8).contains("called from"));
        assert_eq!(words::<2>(first.as_ptr() as u64), Some(first));
        // Every line is whole.
        assert!(said.ends_with('\n') && said.lines().all(|l| l.starts_with("[net] ")));
    }

    // The spoiled block itself: what lay at an address of game memory, and two words before it.
    #[test]
    fn the_net_says_what_lay_in_game_memory() {
        let at = GUEST.start + (64 << 20);
        // SAFETY: a free address asked for by name; macOS gives another one if it is taken, which the next line refuses.
        let page = unsafe {
            libc::mmap(
                at as *mut c_void,
                1 << 14,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        assert_eq!(page as u64, at);
        // SAFETY: just mapped, and nobody else knows of it.
        unsafe { page.cast::<[u64; 6]>().write([1, 2, 3, 4, 5, 6]) };
        let mut x = [0; 29];
        x[19] = at + 16;
        let (fp, lr, sp, pc) = (0, 0, 0, 0);
        let mut said = Vec::new();
        Place { x, fp, lr, sp, pc }.tell(0, &mut |line| said.extend_from_slice(line.bytes()));
        let words: String = (1..=6).map(|n| format!(" 0x{n:016x}")).collect();
        let said = String::from_utf8(said).unwrap();
        assert!(said.contains(&format!("[net] x19-16:{words}\n")), "{said}");
    }

    #[test]
    fn a_line_that_is_too_long_is_cut() {
        let mut line = Line::new();
        line.push(&[b'x'; 200]);
        line.push(b"y");
        assert_eq!(line.bytes(), [b'x'; 160]);
    }
}

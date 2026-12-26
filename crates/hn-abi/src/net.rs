//! The last net: a mistake ends with a sentence and an exit code instead of a macOS crash report. It is a net, not
//! permission. No test provokes it, and a caught fault still counts as a crash (plan 2).
use crate::exit::{EXIT_ABORT, EXIT_FAULT, EXIT_RUST_PANIC, end, loud_stop, stop, write_stderr};
use libc::{SIGABRT, SIGBUS, SIGILL, SIGSEGV, SIGTRAP, c_int, c_void, sigaction, siginfo_t};
use std::{mem::zeroed, ptr::null_mut};

const CAUGHT: [(c_int, &[u8]); 5] = [
    (SIGSEGV, b"SIGSEGV"),
    (SIGBUS, b"SIGBUS"),
    (SIGILL, b"SIGILL"),
    (SIGTRAP, b"SIGTRAP"),
    (SIGABRT, b"SIGABRT"),
];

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

/// Only `write` and `_exit` here: no memory, no locks, nothing that can panic.
extern "C" fn on_fault(signal: c_int, info: *mut siginfo_t, _: *mut c_void) {
    let address = if info.is_null() {
        0
    } else {
        // SAFETY: macOS passes a valid record with SA_SIGINFO.
        unsafe { (*info).si_addr() as u64 }
    };
    let mut line = Line::new();
    describe(&mut line, signal, address);
    write_stderr(line.bytes());
    end(exit_code_for(signal))
}

fn describe(line: &mut Line, signal: c_int, address: u64) {
    let name = CAUGHT.iter().find(|c| c.0 == signal);
    line.push(if signal == SIGABRT {
        b"stop 74: "
    } else {
        b"stop 75: "
    });
    line.push(name.map_or(b"signal", |c| c.1));
    line.push(b" at 0x");
    for shift in (0..16).rev() {
        let digit = (address >> (shift * 4)) as u8 & 15;
        line.push(&[digit + if digit < 10 { b'0' } else { b'a' - 10 }]);
    }
    line.push(b", caught by the net\n");
}

/// A line of text that needs no memory. What does not fit is left out.
struct Line {
    text: [u8; 96],
    used: usize,
}
impl Line {
    fn new() -> Self {
        Self {
            text: [0; 96],
            used: 0,
        }
    }
    fn push(&mut self, bytes: &[u8]) {
        for (to, from) in self.text.iter_mut().skip(self.used).zip(bytes) {
            *to = *from;
            self.used += 1;
        }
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

    #[test]
    fn a_line_that_is_too_long_is_cut() {
        let mut line = Line::new();
        line.push(&[b'x'; 200]);
        line.push(b"y");
        assert_eq!(line.bytes(), [b'x'; 96]);
    }
}

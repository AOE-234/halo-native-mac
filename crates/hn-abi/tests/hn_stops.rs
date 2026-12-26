//! Stops are tried in a child process: this test program starts itself again. Every one of them is a plain exit.
use std::process::{Command, Output};

const WHICH: &str = "HN_TEST_STOP";

/// Does nothing in a normal run. In the child it stops the program.
#[test]
fn child() {
    match std::env::var(WHICH).as_deref() {
        Ok("rust") => hn_abi::loud_stop("CreateFileW"),
        // SAFETY: a C string.
        Ok("c") => unsafe { hn_abi::hn_loud_stop(c"engine+1234 -> 0x5a0000001234".as_ptr()) },
        // SAFETY: null is allowed.
        Ok("null") => unsafe { hn_abi::hn_loud_stop(std::ptr::null()) },
        Ok("rsp") => {
            unsafe extern "C-unwind" fn forgets_to_return(_: *mut hn_abi::GuestCtx) {}
            let mut stack = [0u64; 16];
            let mut ctx = hn_abi::GuestCtx::new();
            ctx.rsp = stack.as_mut_ptr_range().end as u64;
            // SAFETY: the registers are valid and the stack has room.
            unsafe { hn_abi::call_guest(&mut ctx, forgets_to_return, &[]) };
        }
        Ok("pipeline") => hn_abi::stop(hn_abi::EXIT_MISSING_PIPELINE, "a pipeline"),
        _ => {}
    }
}

fn run(which: &str) -> (Option<i32>, String) {
    let Output { status, stderr, .. } = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture"])
        .env(WHICH, which)
        .output()
        .unwrap();
    (status.code(), String::from_utf8(stderr).unwrap())
}

#[test]
fn a_stop_names_itself_and_exits() {
    assert_eq!(run("rust"), (Some(70), "stop 70: CreateFileW\n".into()));
    assert_eq!(
        run("c"),
        (Some(70), "stop 70: engine+1234 -> 0x5a0000001234\n".into())
    );
    assert_eq!(run("null"), (Some(70), "stop 70: (no name)\n".into()));
    let (code, words) = run("rsp");
    assert_eq!(code, Some(70));
    assert!(
        words.starts_with("stop 70: game code came back with rsp "),
        "{words}"
    );
    assert_eq!(run("pipeline"), (Some(71), "stop 71: a pipeline\n".into()));
}

#[test]
fn exit_codes_are_those_of_the_plan() {
    use hn_abi::*;
    assert_eq!(
        [
            EXIT_SANITIZER,
            EXIT_UNKNOWN,
            EXIT_MISSING_PIPELINE,
            EXIT_RUST_PANIC,
            EXIT_STD_TERMINATE,
            EXIT_ABORT,
            EXIT_FAULT
        ],
        [66, 70, 71, 72, 73, 74, 75]
    );
}

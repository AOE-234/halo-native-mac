//! Runs the program itself.
use std::process::Command;

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_hn-app"))
        .args(args)
        .output()
        .unwrap();
    let text = |b| String::from_utf8(b).unwrap();
    (o.status.code(), text(o.stdout), text(o.stderr))
}

#[test]
fn self_test_passes() {
    assert_eq!(
        run(&["--self-test"]),
        (Some(0), "self-test passed\n".into(), "".into())
    );
}

#[test]
fn an_unfinished_function_names_itself() {
    assert_eq!(
        run(&["--test-loud-stop"]),
        (
            Some(70),
            "".into(),
            "stop 70: unfinished function TEST.dll!NotWrittenYet\n".into()
        )
    );
}

#[test]
fn an_unknown_option_is_refused() {
    let (code, _, err) = run(&["--what"]);
    assert_eq!(code, Some(2));
    assert!(err.starts_with("usage:"));
}

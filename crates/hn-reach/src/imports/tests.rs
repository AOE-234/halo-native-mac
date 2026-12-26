use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering::Relaxed},
};

/// What the stand-ins were asked, as `name argument`.
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Optional value returned by the `getenv` stand-in during `_dupenv_s` tests.
static ENV_VALUE: AtomicU64 = AtomicU64::new(0);

host_fn! { fn move_ex(from: *const c_char, to: *const c_char, flags: u32) -> u32 {
    // SAFETY: strings of the function under test.
    let from = unsafe { CStr::from_ptr(from) }.to_string_lossy();
    let to = unsafe { CStr::from_ptr(to) }.to_string_lossy();
    ASKED.lock().unwrap().push(format!("move_ex {from} -> {to} ({flags})"));
    1
} }
host_fn! { fn get_env(_name: *const c_char) -> u64 { ENV_VALUE.load(Relaxed) } }
host_fn! { fn nothing() -> u64 { 0 } }

fn stand_ins() -> Vec<HostFunction> {
    NEEDED
        .iter()
        .map(|&name| HostFunction {
            dll: "test",
            name,
            call: match name {
                "MoveFileExA" => move_ex,
                "getenv" => get_env,
                _ => nothing,
            },
            finished: true,
        })
        .collect()
}

fn call_with(ctx: &mut GuestCtx, name: &str, args: &[u64]) -> u64 {
    let function = table(&stand_ins())
        .into_iter()
        .find(|f| f.name == name)
        .unwrap();
    let mut stack = vec![0u128; 128];
    ctx.rsp = stack.as_mut_ptr() as u64 + 16 * 100;
    // SAFETY: valid registers and stack, and arguments as the function takes them.
    unsafe { call_guest(ctx, function.call, args) }
}
fn call(name: &str, args: &[u64]) -> u64 {
    call_with(&mut GuestCtx::new(), name, args)
}
fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[test]
fn every_function_once() {
    let all = table(&stand_ins());
    let names: std::collections::BTreeSet<_> = all.iter().map(|f| f.name).collect();
    assert_eq!((all.len(), names.len()), (33, 33));
    assert_eq!(all.iter().filter(|f| !f.finished).count(), 5);
}

#[test]
fn numbers() {
    assert_eq!(number_text(-255, 10), b"-255");
    assert_eq!(number_text(-1, 16), b"ffffffffffffffff");
    let mut to = [1u16; 12];
    call(
        "_itow_s",
        &[u64::from(-1i32 as u32), to.as_mut_ptr() as u64, 12, 16],
    );
    assert_eq!(to[..9], text("ffffffff"));
    assert_eq!(parse_i64(b"  -0x1Fz", 0), (-31, 7, false));
    assert_eq!(parse_i64(b"017", 0), (15, 3, false));
    assert_eq!(
        parse_i64(b"-9223372036854775808", 10),
        (i64::MIN, 20, false)
    );
    assert_eq!(parse_i64(b"9223372036854775808", 10), (i64::MAX, 19, true));
    assert_eq!(parse_i64(b"x", 10), (0, 0, false));
}

#[test]
fn wide_searches() {
    let (s, any) = (text("halo: reach"), text(" :"));
    let (s_at, any_at) = (s.as_ptr() as u64, any.as_ptr() as u64);
    assert_eq!(call("wcspbrk", &[s_at, any_at]), s_at + 8);
    assert_eq!(call("wcsspn", &[s_at + 8, any_at]), 2);
}

#[test]
fn dates() {
    // 2026-12-24 20:00:00.5 universal time was Thursday.
    let date = from_file_time(TO_1970 + 1_798_142_400 * 10_000_000 + 5_000_000).unwrap();
    assert_eq!(
        (
            date.year,
            date.month,
            date.day,
            date.weekday,
            date.hour,
            date.millisecond
        ),
        (2026, 12, 24, 4, 20, 500)
    );
    let mut tm = [0, 0, 36, 31, 11, 126, 0, 0, -1];
    assert!(call("_mktime64", &[tm.as_mut_ptr() as u64]) as i64 > 0);
    // 36 o'clock on the last day of 2026 is noon on the first of 2027.
    assert_eq!((tm[2], tm[3], tm[4], tm[5]), (12, 1, 0, 127));
}

#[test]
fn moving_over_a_file_forwards_atomically() {
    let (from, to) = (text("C:\\a"), text("C:\\b"));
    ASKED.lock().unwrap().clear();
    call(
        "MoveFileExW",
        &[from.as_ptr() as u64, to.as_ptr() as u64, 3],
    );
    assert_eq!(*ASKED.lock().unwrap(), ["move_ex C:\\a -> C:\\b (3)"]);
}

#[test]
fn dupenv_zeroes_output_on_oom() {
    let mut out = std::ptr::dangling_mut::<u8>();
    let mut count = 99usize;
    let value = c"some-value";
    let name = c"SOME_VAR";
    ENV_VALUE.store(value.as_ptr() as u64, Relaxed);
    let result = call(
        "_dupenv_s",
        &[
            &raw mut out as u64,
            &raw mut count as u64,
            name.as_ptr() as u64,
        ],
    ) as i32;
    ENV_VALUE.store(0, Relaxed);
    assert_eq!(result, 12);
    assert!(out.is_null());
    assert_eq!(count, 0);
}

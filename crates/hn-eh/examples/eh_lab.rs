//! Runs the converted test DLLs of `convert/tests/win` on real game threads and fibers. For `checks/P1.2.zsh`.
//!
//! ```text
//! eh_lab FOLDER language | windows    prints what the DLL reports
//! eh_lab FOLDER chain N               N throws through all kinds of frames, half of them in a fiber
//! eh_lab FOLDER bad NAME              one throw that nobody can catch: exit code 70
//! ```
use hn_abi::{
    GuestCtx, HostFunction, ImageLoader, TurnScheduler, finish,
    hooks::call_guest_at,
    host_fn,
    image::ConvertedImage,
    install_fault_net, loud_stop,
    memory::image_base,
    services::{FiberId, ThreadStart},
};
use hn_image::Loader;
use hn_turn::Turns;
use hn_win32::Windows;
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    path::PathBuf,
    ptr::null_mut,
    sync::{
        OnceLock,
        atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering::Relaxed},
    },
};

static TURNS: Turns = Turns::new();
static IMAGES: Loader = Loader;
static ARGUMENTS: OnceLock<Vec<String>> = OnceLock::new();

unsafe extern "C" {
    static hn_converted_throws: ConvertedImage;
    static hn_converted_windows: ConvertedImage;
}
unsafe extern "C-unwind" {
    /// hn-turn's trampoline at the bottom of every game thread.
    fn hn_turn_run(
        keep: *mut usize,
        function: unsafe extern "C-unwind" fn(*mut c_void),
        argument: *mut c_void,
    );
}

// --- what converted code needs from the program ---
host_fn! {
    native pub fn y0_dispatch(ctx: *mut GuestCtx, target: u64) {
        // SAFETY: passed on as it came.
        unsafe { hn_image::hn_dispatch(ctx, target) }
    }
}
host_fn! {
    native pub fn y0_trap(_ctx: *mut GuestCtx, at: u64, why: *const c_char) {
        // SAFETY: a constant of the converted code.
        loud_stop(&format!("{} at {}", unsafe { CStr::from_ptr(why) }.to_string_lossy(), hn_image::describe(at)))
    }
}
host_fn! {
    native pub fn y0_fault(_ctx: *mut GuestCtx, at: u64, code: u32) {
        loud_stop(&format!("fault {code:#x} at {}", hn_image::describe(at)))
    }
}
host_fn! {
    native pub fn y0_fastfail(_ctx: *mut GuestCtx, at: u64) {
        loud_stop(&format!("the game gives up at {}", hn_image::describe(at)))
    }
}

// --- what the test DLLs import ---
host_fn! {
    fn report(what: *const c_char, a: i64, b: i64) {
        // SAFETY: a constant of the DLL.
        println!("{} {a} {b}", unsafe { CStr::from_ptr(what) }.to_string_lossy());
    }
}

static OPENED: AtomicU32 = AtomicU32::new(0);
static CLOSED: AtomicU32 = AtomicU32::new(0);
struct Counted;
impl Drop for Counted {
    fn drop(&mut self) {
        CLOSED.fetch_add(1, Relaxed);
    }
}
struct Call {
    ctx: *mut GuestCtx,
    function: u64,
    n: u64,
    result: u64,
}
unsafe extern "C-unwind" fn through_the_trampoline(call: *mut c_void) {
    let _counted = Counted;
    // SAFETY: `call_back`'s own variable.
    unsafe {
        let call = call.cast::<Call>();
        (*call).result = call_guest_at((*call).ctx, (*call).function, &[(*call).n]);
    }
}
host_fn! {
    fn call_back[ctx](function: u64, n: i32) -> i32 {
        OPENED.fetch_add(1, Relaxed);
        let mut call = Call { ctx, function, n: n as u32 as u64, result: 0 };
        let mut keep = 0;
        // SAFETY: the trampoline calls the function with this argument and comes back.
        unsafe { hn_turn_run(&raw mut keep, through_the_trampoline, (&raw mut call).cast()) };
        call.result as i32
    }
}

// --- a second fiber, whose throws stay its own ---
static MAIN: AtomicU32 = AtomicU32::new(0);
static OTHER: AtomicU32 = AtomicU32::new(0);
static GOOD: AtomicU64 = AtomicU64::new(0);
static LEFT_OPEN: AtomicU64 = AtomicU64::new(0);
static BORROWED: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

fn export(name: &str) -> u64 {
    [0, 1]
        .iter()
        .find_map(|&slot| Loader.export(image_base(slot), name))
        .unwrap_or_else(|| loud_stop(&format!("no test DLL has {name}")))
}
unsafe extern "C-unwind" fn other_fiber(ctx: *mut GuestCtx) {
    // SAFETY: a new fiber with registers and a game stack of its own.
    unsafe {
        let throws = (*ctx).rcx;
        loop {
            if BORROWED.load(Relaxed).is_null() {
                GOOD.fetch_add(
                    call_guest_at(ctx, export("chain"), &[throws]) as u32 as u64,
                    Relaxed,
                );
                LEFT_OPEN.fetch_add(u64::from(!(*ctx).host.is_null()), Relaxed);
            } else {
                // As if the open functions of the first fiber were this one's: the tables say "caught", the stack does not.
                (*ctx).host = BORROWED.load(Relaxed);
                call_guest_at(ctx, export("nobody"), &[0]);
            }
            TURNS.switch_to_fiber(FiberId(MAIN.load(Relaxed)));
        }
    }
}
host_fn! {
    /// Called inside an open try block: lets the other fiber throw and catch, then throws here.
    fn switch_then_throw[ctx](n: i32) -> i32 {
        TURNS.switch_to_fiber(FiberId(OTHER.load(Relaxed)));
        // SAFETY: the running fiber's registers.
        unsafe { call_guest_at(ctx, export("nobody"), &[n as u64]) as i32 }
    }
}
fn address(name: &'static str, call: hn_abi::GuestFn) -> u64 {
    let dll = "report.dll";
    Loader.address_of(&HostFunction {
        dll,
        name,
        call,
        finished: true,
    })
}

unsafe extern "C-unwind" fn game(ctx: *mut GuestCtx) {
    let arguments: Vec<&str> = ARGUMENTS
        .get()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(String::as_str)
        .collect();
    // SAFETY: a new game thread with registers and a game stack of its own, and it has the turn.
    unsafe {
        let run = |name: &str, n: u64| call_guest_at(ctx, export(name), &[n]);
        let failed = match arguments[1..] {
            [what @ ("language" | "windows")] => {
                run(what, 0);
                !(*ctx).host.is_null()
            }
            ["chain", throws] => chain(ctx, throws.parse().unwrap_or(0)),
            ["bad", "end_of_the_stack"] => {
                make_fibers(0);
                (*ctx).host = null_mut();
                let borrow = address("borrow", borrow);
                call_guest_at(ctx, export("open_call"), &[borrow, 0]);
                true
            }
            ["bad", name] => {
                run(name, 0);
                true
            }
            _ => loud_stop("eh_lab: unknown words"),
        };
        finish(ctx, u32::from(failed));
    }
}
host_fn! {
    fn borrow[ctx](_n: i32) {
        // SAFETY: the running fiber's registers.
        BORROWED.store(unsafe { (*ctx).host }, Relaxed);
        TURNS.switch_to_fiber(FiberId(OTHER.load(Relaxed)));
    }
}
fn make_fibers(throws: u64) {
    let (Ok(main), Ok(other)) = (
        TURNS.convert_thread_to_fiber(0),
        TURNS.create_fiber(ThreadStart {
            entry: other_fiber,
            argument: throws,
            stack_size: 0,
            priority: 0,
            suspended: false,
        }),
    ) else {
        loud_stop("eh_lab: no fibers")
    };
    MAIN.store(main.0, Relaxed);
    OTHER.store(other.0, Relaxed);
}
/// True when something was not as it should be.
unsafe fn chain(ctx: *mut GuestCtx, throws: u64) -> bool {
    const SWITCHES: u64 = 50;
    let began = std::time::Instant::now();
    // SAFETY: as in `game`.
    unsafe {
        let here = call_guest_at(ctx, export("chain"), &[throws / 2]) as u32 as u64;
        make_fibers(throws / 2 / SWITCHES);
        let switch = address("switch_then_throw", switch_then_throw);
        let caught = (0..SWITCHES)
            .filter(|n| call_guest_at(ctx, export("open_call"), &[switch, n % 5]) as i32 == -21)
            .count() as u64;
        let there = GOOD.load(Relaxed);
        let (opened, closed) = (OPENED.load(Relaxed), CLOSED.load(Relaxed));
        let empty = (*ctx).host.is_null() && LEFT_OPEN.load(Relaxed) == 0;
        println!(
            "caught with 3 destructors each, in order: {here} of {} on the thread, {there} of {} in a fiber; {caught} of \
             {SWITCHES} throws after a switch in an open try block; {closed} of {opened} host functions left, lists empty: \
             {empty}; {} ms",
            throws / 2,
            throws / 2 / SWITCHES * SWITCHES,
            began.elapsed().as_millis()
        );
        !(empty
            && here == throws / 2
            && there == throws / 2 / SWITCHES * SWITCHES
            && caught == SWITCHES
            && opened == closed)
    }
}

fn main() {
    install_fault_net();
    hn_eh::install_net();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let folder = PathBuf::from(arguments.first().map_or("", String::as_str));
    let _ = ARGUMENTS.set(arguments);
    hn_win32::provide(&hn_eh::functions());
    let test = |name, call| HostFunction {
        dll: "report.dll",
        name,
        call,
        finished: true,
    };
    hn_win32::provide(&[test("report", report), test("call_back", call_back)]);
    // SAFETY: constants of the converted DLLs.
    let images = unsafe {
        [
            (&hn_converted_throws, "throws.dll"),
            (&hn_converted_windows, "windows.dll"),
        ]
    };
    for (image, file) in images {
        if let Err(e) = Loader.load(image, &folder.join(file), &Windows) {
            loud_stop(&format!("{file}: {e}"));
        }
    }
    TURNS.use_images(&IMAGES);
    let start = ThreadStart {
        entry: game,
        argument: 0,
        stack_size: 0,
        priority: 0,
        suspended: false,
    };
    let code: c_int = match TURNS.spawn(start) {
        Ok(thread) => TURNS.join(thread, None).map_or(99, |code| code as c_int),
        Err(e) => loud_stop(&format!("eh_lab: {e}")),
    };
    std::process::exit(code)
}

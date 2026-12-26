//! A made-up engine with Halo 3's nine places. Its simulation seed is mixed with everything a hook can change (step,
//! milliseconds, calendar, random numbers), so a recording repeats only if all of them are held still.
//!
//! `FAKE_FILMS` is the folder for its film. `FAKE_SEED_AT` and `FAKE_PICTURE_AT` change one tick on purpose,
//! `FAKE_ELSEWHERE` calls the tick from another place, `FAKE_NO_PICTURES` hands over no picture.
use hn_abi::{
    GuestCtx, GuestFn, Xmm, call_guest, enter_guest, hooks::HOOKS, host_fn, install_fault_net,
    loud_stop, memory::image_base, set_thread_environment,
};
#[cfg(feature = "default-hooks")]
use hn_hooks_default as _;
use std::{
    fs::File,
    io::Write,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(not(feature = "default-hooks"))]
unsafe extern "C" {
    fn hn_referee_wants_frame(tick: u32) -> bool;
    fn hn_referee_frame(tick: u32, w: u32, h: u32, row: usize, pixels: *const u8, rgba: bool);
}

const BASE: u64 = image_base(0);
const SIZE: usize = 0x4768000;
const LOADING: u32 = 5;
const FADE: u32 = 120;
const TICKS: u32 = 2100;

static RANDOM: AtomicU32 = AtomicU32::new(1);
static CALLS: [AtomicU32; 9] = [const { AtomicU32::new(0) }; 9];

fn at<T>(place: u64) -> *mut T {
    (BASE + place) as *mut T
}
fn count(n: usize) {
    CALLS[n].fetch_add(1, Relaxed);
}

host_fn! { fn elapsed() -> f32 { count(0); 0.25 } }
host_fn! { fn fade() { count(2); } }
host_fn! { fn new_seed() -> u32 { count(3); now() as u32 } }
host_fn! { fn milliseconds() -> u32 { count(4); (now() / 1_000_000) as u32 } }
host_fn! { fn time64(_out: *mut i64) -> i64 { count(5); (now() / 1_000) as i64 } }
host_fn! {
    fn take_drawing() -> u32 {
        count(6);
        // SAFETY: inside the made-up image.
        unsafe { at::<u32>(0x8ddf18).write(0) };
        3
    }
}
host_fn! { fn srand(seed: u32) { count(7); RANDOM.store(seed, Relaxed) } }
host_fn! {
    fn rand() -> u32 {
        count(8);
        let next = RANDOM.load(Relaxed).wrapping_mul(214_013).wrapping_add(2_531_011);
        RANDOM.store(next, Relaxed);
        next >> 16 & 0x7fff
    }
}
host_fn! {
    /// Moves the game time on, as halo3+ef120 does.
    fn game_tick() {
        count(1);
        // SAFETY: `main` made the thread block.
        unsafe { *hn_abi::hooks::hn_thread_block(1).add(0xc8).cast::<*mut u32>().read().add(3) += 1 }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros() as u64
}

host_fn! {
    /// hn-image's part. A call to a hooked function goes through its hook, as the converter's table does.
    native pub fn hn_call_guest(ctx: *mut GuestCtx, target: u64) {
        unsafe extern "C-unwind" fn hooked(ctx: *mut GuestCtx) {
            // SAFETY: passed on as given.
            unsafe { HOOKS[6](ctx, take_drawing) }
        }
        if target != BASE + 0xb1778 {
            loud_stop(&format!("unknown call target {target:#x}"))
        }
        // SAFETY: the caller has set the stack up.
        unsafe { enter_guest(ctx, hooked) }
    }
}

/// `call` at a hooked place that returns to `back`, as the converter writes it.
unsafe fn hooked(ctx: *mut GuestCtx, n: usize, back: u64, original: GuestFn) -> u64 {
    // SAFETY: `main` made the stack.
    unsafe {
        let before = (*ctx).rsp;
        (*ctx).rsp -= 8;
        ((*ctx).rsp as *mut u64).write(BASE + back);
        HOOKS[n](ctx, original);
        assert_eq!((*ctx).rsp, before, "hook {n} moved the stack");
        (*ctx).rax
    }
}

fn option(name: &str) -> u32 {
    std::env::var(name).map_or(0, |v| v.parse().unwrap())
}

fn main() {
    install_fault_net();
    let folder = std::env::var("FAKE_FILMS").expect("FAKE_FILMS");
    // SAFETY: a new mapping at an address nothing else uses; no MAP_FIXED, so nothing can be mapped over.
    let image = unsafe {
        let access = libc::PROT_READ | libc::PROT_WRITE;
        libc::mmap(
            at(0),
            SIZE,
            access,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        )
    };
    assert_eq!(image as u64, BASE, "the image's address is taken");
    let mut stack = vec![0u64; 4096];
    let mut time = [0u32; 8];
    let mut seed = [0u32; 2];
    let mut particles = vec![1.0f32; 0x8000];
    let mut slots = [0u64; 0x5e0 / 8];
    slots[0xc8 / 8] = time.as_mut_ptr() as u64;
    slots[0x550 / 8] = seed.as_mut_ptr() as u64;
    slots[0x4f0 / 8] = particles.as_mut_ptr() as u64;
    let blocks = [0, slots.as_mut_ptr() as u64];
    let mut environment = [0u64; 16];
    environment[0x58 / 8] = blocks.as_ptr() as u64;
    let mut c = GuestCtx::new();
    c.rsp = &raw mut stack[4000] as u64 & !15;
    let ctx = &raw mut c;
    let mut film = File::create(format!("{folder}/asq_fake.temp")).unwrap();
    film.write_all(&[0; 0xFE14]).unwrap();

    // SAFETY: everything the hooks and the made-up functions read was made above and lives until the end.
    unsafe {
        set_thread_environment(environment.as_mut_ptr().cast());
        at::<u32>(0xa39f9c).write(1); // the engine's thread index
        at::<u32>(0x8ddf18).write(1);
        at::<u32>(0x21b5ca8 + 0x68).write(124);
        at::<u32>(0x21b5ca8 + 0x6c).write(124);

        // Loading: four default emblems, then a seed.
        for _ in 0..4 {
            (*ctx).rcx = 0;
            (*ctx).rcx = hooked(ctx, 5, 0x2d9470, time64);
            hooked(ctx, 7, 0x2d9479, srand);
            let first = hooked(ctx, 8, 0x2d96f5, rand) % 80;
            let second = hooked(ctx, 8, 0x2d9721, rand) % 48;
            print!("emblem {first} {second}, ");
        }
        println!("random numbers at {}", RANDOM.load(Relaxed));
        seed[0] = hooked(ctx, 3, 0x215b9, new_seed) as u32;
        println!("first seed {}", seed[0]);
        for _ in 0..LOADING {
            hooked(ctx, 0, 0xb2755, elapsed);
        }
        for _ in 0..FADE {
            hooked(ctx, 2, 0x12f24c, fade);
        }
        println!("particle timer {:?}", &particles[0x1e004 / 4..][..2]);

        for t in 1..=TICKS {
            hooked(ctx, 0, 0xb2755, elapsed);
            let step = (*ctx).xmm[0].f32();
            if t == 1 {
                let ring = at::<u32>(0x21b5ca8 + 0x68).read();
                println!(
                    "step {step}, ring count {ring}, one thread {}",
                    at::<u32>(0x1e434a8).read()
                );
            }
            let ms = hooked(ctx, 4, 0xa476, milliseconds) as u32;
            let mut calendar = 0i64;
            (*ctx).rcx = &raw mut calendar as u64;
            let day = hooked(ctx, 5, 0x220f0, time64) as u32;
            let number = hooked(ctx, 8, 0x22436, rand) as u32;
            let mixed = seed[0] ^ step.to_bits() ^ ms ^ day ^ number;
            seed[0] = mixed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed[0] ^= u32::from(t == option("FAKE_SEED_AT"));
            film.write_all(&[8, t, seed[0]].map(u32::to_le_bytes).concat())
                .unwrap();
            #[cfg(not(feature = "default-hooks"))]
            if t > 1 && hn_referee_wants_frame(t - 1) && option("FAKE_NO_PICTURES") == 0 {
                picture(t - 1);
            }
            let back = if option("FAKE_ELSEWHERE") == t {
                0x393d8
            } else {
                0xef0ae
            };
            (*ctx).xmm[0] = Xmm::default();
            hooked(ctx, 1, back, game_tick);
        }
        // A plain call into game code still works beside the hooks.
        assert_eq!(call_guest(ctx, take_drawing, &[]), 3);
        set_thread_environment(std::ptr::null_mut());
    }
    println!(
        "originals ran {:?}",
        CALLS.each_ref().map(|c| c.load(Relaxed))
    );
}

/// The picture test_compare.py makes too, red first and with unused bytes after each row.
#[cfg(not(feature = "default-hooks"))]
unsafe fn picture(tick: u32) {
    const ROW: usize = 96 * 4 + 64;
    let mut data = vec![0xee; ROW * 64];
    for (i, p) in data.iter_mut().enumerate() {
        let (x, y) = (i % ROW / 4, i / ROW);
        let place = [tick as usize / 10, y * 3, x * 2, 7];
        if x < 96 {
            *p = place[i % ROW % 4] as u8;
        }
    }
    if tick == option("FAKE_PICTURE_AT") {
        data.fill(0);
    }
    // SAFETY: 64 rows of ROW bytes.
    unsafe { hn_referee_frame(tick, 96, 64, ROW, data.as_ptr(), true) }
}

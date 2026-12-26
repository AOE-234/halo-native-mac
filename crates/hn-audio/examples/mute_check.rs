//! The live, muted check: the game's own calls, the mixer's own thread and the silent output, in real time.
//! usage: mute_check --mute [SECONDS]      It opens no sound device, and does not start without --mute.
//! Exits 1 if a limit below is broken. The Mac may be doing other work, so the times are no benchmark.
#[path = "../tests/world/mod.rs"]
mod world;
use hn_abi::{AudioHost, ImageLoader, TurnScheduler, call_guest, services::AudioOutput};
use hn_audio::{Spread, XAudioHost, output_from_args};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicI64, Ordering::*},
    },
    time::{Duration, Instant},
};
use world::*;

/// How long the game here keeps the turn at a time. The mixer cannot start before.
const TURN: Duration = Duration::from_millis(3);
/// `TURN` and 2 ms. Without the class of sound threads, macOS alone made it 6.9 ms.
const LATEST_P99: Duration = Duration::from_millis(5);
const LATEST_MEDIAN: Duration = Duration::from_millis(1);
const MOST_DRIFT: Duration = Duration::from_millis(1);
const VOICES: usize = 24;

/// Bytes in use, to find what a round of making and ending everything leaves behind.
struct Counting;
static IN_USE: AtomicI64 = AtomicI64::new(0);
// SAFETY: the system's own, counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_USE.fetch_add(layout.size() as i64, Relaxed);
        // SAFETY: as asked.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size() as i64, Relaxed);
        // SAFETY: as asked.
        unsafe { System.dealloc(at, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn now() -> u64 {
    static BEGIN: OnceLock<Instant> = OnceLock::new();
    BEGIN.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

fn threads() -> i32 {
    // SAFETY: a struct of numbers, filled in for this process.
    unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let size = size_of_val(&info) as i32;
        assert_eq!(
            libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDTASKINFO,
                0,
                (&raw mut info).cast(),
                size
            ),
            size
        );
        info.pti_threadnum
    }
}

struct Live {
    world: World,
    game: Game,
    engine: u64,
}
impl Live {
    /// `XAudio2Create`, as the game imports it, and a last voice.
    fn new(world: World) -> Self {
        let mut live = Self {
            world,
            game: Game::new(),
            engine: 0,
        };
        let mut engine = 0u64;
        assert_eq!(live.game.export("#1", &[(&raw mut engine) as u64, 0, 1]), 0);
        live.engine = engine;
        live.make(slot::MASTER, &[6, 48_000, 0, 0, 0, 0]);
        live
    }
    fn make(&mut self, kind: u64, args: &[u64]) -> u64 {
        let mut voice = 0u64;
        let all: Vec<u64> = std::iter::once((&raw mut voice) as u64)
            .chain(args.iter().copied())
            .collect();
        assert_eq!(self.game.call(&self.world, self.engine, kind, &all), 0);
        voice
    }
    fn source(&mut self, rate: u32, callback: &Listener, sends: u64, effects: u64) -> u64 {
        let ratio = 2.0f32.to_bits().into();
        self.make(
            slot::SOURCE,
            &[
                at(&format(1, 1, rate, 16)),
                0,
                ratio,
                at(callback),
                sends,
                effects,
            ],
        )
    }
    fn ok(&mut self, object: u64, slot: u64, args: &[u64]) {
        assert_eq!(
            self.game.call(&self.world, object, slot, args),
            0,
            "method {slot}"
        );
    }
    /// The game's other work: it has the turn for this long.
    fn busy(&self, time: Duration) {
        let begin = Instant::now();
        while begin.elapsed() < time {
            std::hint::spin_loop();
        }
    }
    fn away(&self, time: Duration) {
        hn_abi::services::blocking(self.world.turns, || std::thread::sleep(time));
    }
    fn end(mut self) {
        assert_eq!(
            self.game.call(&self.world, self.engine, slot::RELEASE, &[]),
            0
        );
        assert_eq!(self.world.live(), 0, "game memory is left behind");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if output_from_args(&args) != AudioOutput::Silent {
        eprintln!("usage: mute_check --mute [SECONDS]: this check is only for silent runs");
        std::process::exit(2);
    }
    let seconds: u64 = args.iter().find_map(|a| a.parse().ok()).unwrap_or(4);
    let world = World::new();
    world.turns.enter();
    let host = XAudioHost::new(world.services())
        .install(AudioOutput::Silent)
        .unwrap();
    let mut good = true;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "ok    " } else { "BROKEN" });
        good &= ok;
    };

    // --- a game with 24 sounds, each through an effect and a submix of its own rate ---
    let mut live = Live::new(world);
    let mut playing = Vec::new();
    for n in 0..VOICES {
        let rate = [48_000u32, 44_100, 24_000, 32_000][n % 4];
        // Buffers of 20, 25, 30, 40 and 50 ms.
        let frames = rate as usize * [20, 25, 30, 40, 50][n % 5] / 1000;
        let sound: &'static [i16] = Vec::leak(
            sine(200.0 + 50.0 * n as f64, 0.03, rate.into(), frames)
                .iter()
                .map(|s| (s * 32767.0) as i16)
                .collect(),
        );
        let effect = Effect::new(&world, 0.5);
        let submix = live.make(slot::SUBMIX, &[1, rate.into(), 0, 1, 0, 0]);
        let listener = Listener::new(&world, now);
        let (sends, chain) = (Sends::to(&[(0, submix)]), Chain::of(&[(at(effect), 1, 1)]));
        let voice = live.source(rate, listener, sends.at(), chain.at());
        let mut next = 2;
        listener.then(move |ctx, told| {
            if told.0 == BUFFER_END {
                next += 1;
                let buffer = Buffer::new(sound, next);
                // SAFETY: the voice's own method, on the mixer's thread, as a game does it.
                unsafe {
                    let method = *((*(voice as *const u64) + 8 * slot::SUBMIT) as *const u64);
                    let submit = world.images.function_at(method).unwrap();
                    assert_eq!(call_guest(ctx, submit, &[voice, at(&buffer), 0]) as u32, 0);
                }
            }
        });
        for n in 1..=2 {
            live.ok(voice, slot::SUBMIT, &[at(&Buffer::new(sound, n)), 0]);
        }
        live.ok(voice, slot::START, &[0, 0]);
        playing.push((
            voice,
            submix,
            listener,
            effect,
            frames as f64 / f64::from(rate),
        ));
    }
    host.take_turn_report();
    host.take_gaps();
    let begin = Instant::now();
    let mut step = 0u32;
    while begin.elapsed() < Duration::from_secs(seconds) {
        // 120 pictures a second, 3 ms of the turn at a time, and a call or two into the sound.
        step += 1;
        let (voice, ..) = playing[step as usize % VOICES];
        let volume = 0.5 + 0.5 * (step as f32 * 0.1).sin().abs();
        assert_eq!(
            live.game
                .call_float(&world, voice, slot::SET_VOLUME, volume),
            0
        );
        live.busy(TURN);
        live.away((Duration::from_nanos(8_333_333) * step).saturating_sub(begin.elapsed()));
    }
    let elapsed = begin.elapsed();
    let (gaps, report) = (host.take_gaps(), host.take_turn_report());

    // --- were the callbacks right, and on time? ---
    let (mut late, mut ends, mut in_order) = (Vec::new(), 0, true);
    let (mut first, mut last) = (Vec::new(), Vec::new());
    let mut told = Vec::new();
    for (.., listener, _, length) in &playing {
        let all = listener.take_all();
        let times: Vec<_> = all
            .iter()
            .filter(|t| t.0 == BUFFER_END)
            .map(|t| (t.1, t.2))
            .collect();
        in_order &= times.iter().enumerate().all(|(n, t)| t.0 == n as u64 + 1);
        let expected = elapsed.as_secs_f64() / length;
        in_order &= (times.len() as f64 - expected).abs() <= 0.1 / length + 1.0;
        ends += times.len();
        // The pass that has the buffer's last frame, counted from the voice's first pass.
        told.extend(times.iter().enumerate().map(|(n, t)| {
            let pass = ((n + 1) as f64 * length * 100.0 - 1e-6).floor();
            (pass * 1e7, t.1 as f64)
        }));
    }
    // The grid begins where the earliest callback fits it: everything else is late by comparison.
    let origin = told.iter().map(|t| t.1 - t.0).fold(f64::INFINITY, f64::min);
    for (ideal, time) in &told {
        let off = time - ideal - origin;
        late.push(off as u64);
        if *ideal < 1e9 {
            first.push(off as u64)
        } else if *ideal > (seconds - 1) as f64 * 1e9 {
            last.push(off as u64)
        }
    }
    let late = Spread::of(late);
    let drift = Spread::of(last).median.abs_diff(Spread::of(first).median);
    println!(
        "{:.2} s, {VOICES} voices, {} passes, {ends} buffers ended",
        elapsed.as_secs_f64(),
        report.passes
    );
    check(
        in_order,
        "every buffer ended once, in order, and as many as the time allows".into(),
    );
    check(gaps == 0, format!("{gaps} gaps in the silent output"));
    check(
        late.p99 < LATEST_P99 && late.median < LATEST_MEDIAN,
        format!(
            "callbacks late by: median {:?}, 95% {:?}, 99% {:?}, longest {:?} (limits: median {LATEST_MEDIAN:?}, 99% {LATEST_P99:?})",
            late.median, late.p95, late.p99, late.longest
        ),
    );
    check(
        drift < MOST_DRIFT,
        format!("drift between the first and last second {drift:?} (under {MOST_DRIFT:?})"),
    );
    check(
        (report.passes as f64 / elapsed.as_secs_f64() - 100.0).abs() < 3.0,
        "100 passes a second".into(),
    );
    let (turn, effects) = report.per_game_step();
    println!(
        "       turn for a pass: median {:?}, 99% {:?}, longest {:?}",
        report.turn.median, report.turn.p99, report.turn.longest
    );
    println!(
        "       for a 60-a-second game step: {turn:?} of the turn, {effects:?} of it in the game's effects"
    );
    let effects_ran = playing.iter().all(|p| {
        p.3.processed.load(Relaxed) as usize + 25 >= report.passes && p.3.errors.load(Relaxed) == 0
    });
    check(
        effects_ran,
        "the game's effect ran in every pass of every voice, through its pointer".into(),
    );

    // --- a voice is ended while its callback has given the turn away ---
    static INSIDE: AtomicBool = AtomicBool::new(false);
    let (voice, submix, listener, ..) = playing.pop().unwrap();
    listener.then(move |_, told| {
        if told.0 == BUFFER_END {
            INSIDE.store(true, SeqCst);
            hn_abi::services::blocking(world.turns, || {
                std::thread::sleep(Duration::from_millis(5))
            });
            INSIDE.store(false, SeqCst);
        }
    });
    let limit = Instant::now();
    while !INSIDE.load(SeqCst) && limit.elapsed() < Duration::from_secs(2) {
        live.away(Duration::from_millis(1));
    }
    let was_inside = INSIDE.load(SeqCst);
    live.game.call(&world, voice, slot::DESTROY, &[]);
    check(
        was_inside && !INSIDE.load(SeqCst),
        "DestroyVoice waited for the voice's callback to return".into(),
    );
    listener.take_all();
    live.away(Duration::from_millis(50));
    check(
        listener.take_all().is_empty(),
        "and no callback came after it".into(),
    );
    live.game.call(&world, submix, slot::DESTROY, &[]);
    let kept: Vec<_> = playing.iter().map(|p| p.3).collect();
    live.end();
    check(
        kept.iter()
            .all(|e| e.refs() == 1 && e.locked.load(Relaxed) == 0),
        "every effect was let go".into(),
    );

    host.take_gaps();

    // --- what a round leaves behind ---
    let sound: &'static [i16] = Vec::leak(vec![100i16; 480]);
    let (listener, effect) = (Listener::new(&world, now), Effect::new(&world, 0.5));
    let chain = Chain::of(&[(at(effect), 1, 1)]);
    let round = || {
        let mut live = Live::new(world);
        for _ in 0..8 {
            let voice = live.source(48_000, listener, 0, chain.at());
            live.ok(voice, slot::SUBMIT, &[at(&Buffer::new(sound, 1)), 0]);
            live.ok(voice, slot::START, &[0, 0]);
        }
        live.away(Duration::from_millis(20));
        live.end();
        drop(listener.take_all());
        host.take_turn_report();
        // An ended thread leaves the Mac's own count a moment later.
        std::thread::sleep(Duration::from_millis(5));
        (IN_USE.load(SeqCst), threads())
    };
    for _ in 0..5 {
        round();
    }
    let before = round();
    for _ in 0..20 {
        round();
    }
    let after = round();
    check(
        after == before && effect.refs() == 1,
        format!(
            "20 rounds of making and ending an engine with 8 voices left {} bytes and {} threads",
            after.0 - before.0,
            after.1 - before.1
        ),
    );
    check(host.take_gaps() == 0, "no gap in any of them".into());
    world.turns.leave();
    println!(
        "{}",
        if good {
            "mute_check PASSED"
        } else {
            "mute_check FAILED"
        }
    );
    std::process::exit(i32::from(!good));
}

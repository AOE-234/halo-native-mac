//! What the game is told and when: buffers, loops, stops, throwing away, and a minute on a made-up clock.
mod world;
use hn_audio::pacer::{PASS as PASS_NS, Pacer};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use world::*;

const PASS: usize = 480;
fn no_clock() -> u64 {
    0
}
/// One channel of float at 48 kHz.
const FLOATS: [u16; 9] = [3, 1, 48_000, 0, 0xee00, 2, 4, 32, 0];

#[test]
fn buffers_start_and_end_in_order_and_in_the_right_pass() {
    assert_eq!(FLOATS, format(3, 1, 48_000, 32));
    let mut rig = Rig::new(2);
    let listener = Listener::new(&rig.world, no_clock);
    let voice = rig.source(&FLOATS, Some(listener), 0, 0);
    let sound: Vec<f32> = (0..4 * PASS).map(|n| n as f32 / 4000.0).collect();
    // One and a half passes, then exactly half a pass, then one that ends the stream.
    rig.submit(voice, &Buffer::new(&sound[..720], 11));
    rig.submit(voice, &Buffer::new(&sound[720..960], 12));
    rig.submit(
        voice,
        &Buffer {
            flags: 0x40,
            ..Buffer::new(&sound[960..1000], 13)
        },
    );
    rig.passes(3);
    assert_eq!(listener.take_all(), [], "it has not been started");
    assert_eq!(rig.state(voice), (11, 3, 0));
    rig.ok(voice, slot::START, &[0, 0]);
    let mut heard = rig.channel(1, 0);
    assert_eq!(
        listener.take_all(),
        [(0, 0, 0), (BUFFER_START, 11, 0), (1, 0, 0)]
    );
    assert_eq!(rig.state(voice), (11, 3, 480));
    heard.extend(rig.channel(1, 0));
    assert_eq!(
        listener.take(),
        [(BUFFER_END, 11), (BUFFER_START, 12), (BUFFER_END, 12)]
    );
    assert_eq!(rig.state(voice), (13, 1, 960));
    heard.extend(rig.channel(1, 0));
    // 440 of the 480 frames are missing, 4 bytes each.
    assert_eq!(listener.take_all()[0], (PASS_START, 1760, 0));
    assert_eq!(
        rig.state(voice),
        (0, 0, 0),
        "the end of a stream starts the count again"
    );
    assert!(heard[..1000] == sound[..1000] && heard[1000..].iter().all(|&s| s == 0.0));
    rig.finish();
}

#[test]
fn a_buffer_given_in_the_callback_follows_without_a_gap() {
    let mut rig = Rig::new(2);
    let listener = Listener::new(&rig.world, no_clock);
    let voice = rig.source(&FLOATS, Some(listener), 0, 0);
    // 100 frames, so that several end in one pass. The next one is given only when the last one has ended.
    let sound: &'static [f32] = Vec::leak((0..100).map(|n| 0.01 * (n + 1) as f32).collect());
    let world = rig.world;
    let mut given = 1u64;
    listener.then(move |ctx, told| {
        if told.0 == BUFFER_END && given < 50 {
            given += 1;
            let buffer = Buffer::new(sound, given);
            // SAFETY: the voice's own method, on the mixer's thread, as a game does it.
            unsafe {
                let method = *((*(voice as *const u64) + 8 * slot::SUBMIT) as *const u64);
                let submit = hn_abi::ImageLoader::function_at(world.images, method).unwrap();
                assert_eq!(
                    hn_abi::call_guest(ctx, submit, &[voice, at(&buffer), 0]) as u32,
                    0
                );
            }
        }
    });
    rig.submit(voice, &Buffer::new(sound, 1));
    rig.ok(voice, slot::START, &[0, 0]);
    let heard = rig.channel(11, 0);
    assert!(
        heard
            .iter()
            .take(5000)
            .enumerate()
            .all(|(n, &s)| s == sound[n % 100])
    );
    assert!(heard[5000..].iter().all(|&s| s == 0.0));
    let ends: Vec<u64> = listener
        .take()
        .into_iter()
        .filter(|t| t.0 == BUFFER_END)
        .map(|t| t.1)
        .collect();
    assert_eq!(ends, (1..=50).collect::<Vec<_>>());
    rig.finish();
}

#[test]
fn loops_play_their_part_again_and_can_be_left() {
    let mut rig = Rig::new(2);
    let listener = Listener::new(&rig.world, no_clock);
    let voice = rig.source(&FLOATS, Some(listener), 0, 0);
    let sound: Vec<f32> = (0..300).map(|n| n as f32 / 1000.0).collect();
    let looped = Buffer {
        play_begin: 10,
        play_length: 280,
        loop_begin: 50,
        loop_length: 100,
        loop_count: 2,
        ..Buffer::new(&sound, 5)
    };
    rig.submit(voice, &looped);
    rig.ok(voice, slot::START, &[0, 0]);
    let order: Vec<usize> = (10..150).chain(50..150).chain(50..290).collect();
    let heard = rig.channel(2, 0);
    assert!(
        order.iter().zip(&heard).all(|(&n, &s)| s == sound[n]),
        "the loop's part three times"
    );
    assert!(heard[order.len()..].iter().all(|&s| s == 0.0));
    assert_eq!(
        listener.take(),
        [
            (BUFFER_START, 5),
            (LOOP_END, 5),
            (LOOP_END, 5),
            (BUFFER_END, 5)
        ]
    );

    let forever = Buffer {
        loop_count: 255,
        ..Buffer::new(&sound, 6)
    };
    rig.submit(voice, &forever);
    rig.passes(50);
    assert_eq!(
        listener.take().iter().filter(|t| t.0 == LOOP_END).count(),
        80
    );
    rig.ok(voice, slot::EXIT_LOOP, &[0]);
    rig.passes(1);
    assert_eq!(listener.take(), [(BUFFER_END, 6)]);

    // What XAudio2 refuses.
    for bad in [
        Buffer {
            loop_count: 256,
            ..forever
        },
        Buffer {
            loop_begin: 10,
            ..Buffer::new(&sound, 0)
        },
        Buffer {
            loop_begin: 300,
            ..forever
        },
        Buffer {
            loop_begin: 100,
            loop_length: 201,
            ..forever
        },
        Buffer {
            play_begin: 100,
            play_length: 201,
            ..Buffer::new(&sound, 0)
        },
        Buffer {
            play_begin: u32::MAX,
            play_length: 2,
            ..Buffer::new(&sound, 0)
        },
        Buffer {
            bytes: 0,
            ..forever
        },
        Buffer {
            bytes: 7,
            ..forever
        },
        Buffer { data: 0, ..forever },
    ] {
        assert_eq!(rig.err(voice, slot::SUBMIT, &[at(&bad), 0]), 0x8896_0001);
    }
    for _ in 0..64 {
        rig.submit(voice, &forever);
    }
    assert_eq!(
        rig.err(voice, slot::SUBMIT, &[at(&forever), 0]),
        0x8896_0001,
        "64 at most"
    );
    rig.finish();
}

#[test]
fn stop_flush_and_start_as_halo_3_uses_them() {
    let mut rig = Rig::new(2);
    let listener = Listener::new(&rig.world, no_clock);
    let voice = rig.source(&FLOATS, Some(listener), 0, 0);
    let sound: Vec<f32> = (0..4 * PASS).map(|n| n as f32 / 4000.0).collect();
    (1..=3).for_each(|n| rig.submit(voice, &Buffer::new(&sound, n)));
    rig.ok(voice, slot::START, &[0, 0]);
    let before = rig.channel(1, 0);
    rig.ok(voice, slot::STOP, &[0, 0]);
    assert!(rig.passes(5).iter().all(|&s| s == 0.0));
    rig.ok(voice, slot::START, &[0, 0]);
    let after = rig.channel(1, 0);
    assert!(
        [before, after].concat() == sound[..2 * PASS],
        "it goes on where it stopped"
    );
    // While it runs, the buffer that is playing stays.
    listener.take();
    rig.ok(voice, slot::FLUSH, &[]);
    assert_eq!((rig.state(voice), listener.take()), ((1, 1, 960), vec![]));
    assert!(rig.channel(1, 0) == sound[2 * PASS..3 * PASS]);
    assert_eq!(listener.take(), [(BUFFER_END, 2), (BUFFER_END, 3)]);
    // While it is stopped, all go, and the game is told although nothing plays.
    rig.ok(voice, slot::STOP, &[0, 0]);
    rig.ok(voice, slot::FLUSH, &[]);
    assert_eq!(rig.state(voice), (0, 0, 1440));
    rig.passes(1);
    assert_eq!(listener.take(), [(BUFFER_END, 1)]);
    // And at once the voice takes new sound, from its first frame.
    rig.submit(voice, &Buffer::new(&sound, 4));
    rig.ok(voice, slot::START, &[0, 0]);
    assert!(rig.channel(1, 0) == sound[..PASS]);
    // Ended with sound waiting: nothing more is told.
    listener.take();
    rig.game.call(&rig.world, voice, slot::DESTROY, &[]);
    rig.passes(2);
    assert_eq!(listener.take_all(), []);
    rig.finish();
}

#[test]
fn a_set_of_changes_is_made_at_once() {
    let mut rig = Rig::new(2);
    let sound = vec![0.5f32; 20 * PASS];
    let voices: Vec<u64> = (0..3).map(|_| rig.source(&FLOATS, None, 0, 0)).collect();
    for &voice in &voices {
        rig.submit(voice, &Buffer::new(&sound, 0));
        rig.ok(voice, slot::START, &[0, 7]);
    }
    rig.ok(voices[2], slot::STOP, &[0, 8]);
    assert!(rig.passes(1).iter().all(|&s| s == 0.0));
    rig.ok(rig.engine, slot::COMMIT, &[7]);
    // Three times 0.5 is more than full level, but nothing is cut before the output.
    assert!(rig.passes(1).iter().all(|&s| s == 1.5));
    rig.ok(rig.engine, slot::COMMIT, &[0]);
    assert!(rig.passes(1).iter().all(|&s| s == 1.0));
    // The engine itself stops and goes on.
    rig.game
        .call(&rig.world, rig.engine, slot::STOP_ENGINE, &[]);
    // SAFETY: this thread's registers, and it has the turn.
    assert!(unsafe { rig.offline.pass(rig.game.ctx()) }.is_none());
    rig.ok(rig.engine, slot::START_ENGINE, &[]);
    assert!(rig.passes(1).iter().all(|&s| s == 1.0));
    rig.finish();
}

/// A minute of the real mixer, ring and pacer on a clock that only this test moves. The device's clock is 100 millionths
/// off, it asks for 512 frames at a time, and passes come up to 6 ms late. The mixer's every step is the live one.
#[test]
fn a_minute_of_callbacks_within_a_millisecond_and_without_a_gap() {
    static NOW: AtomicU64 = AtomicU64::new(0);
    const DRIFT: f64 = 1e-4;
    const SECONDS: u64 = 60;
    let mut rig = Rig::new(6);
    let ring = rig.offline.ring().unwrap();
    let sound: &'static [f32] = Vec::leak(sine(440.0, 0.25, 48_000.0, 48_000));
    // 25 ms at 48 kHz, 50 ms at 24 kHz (twice as fast), 33.3 ms: each voice always has two buffers waiting.
    let cases = [
        (48_000, 1.0f32, 1200usize),
        (24_000, 2.0, 2400),
        (48_000, 1.0, 1600),
    ];
    let world = rig.world;
    let mut listeners = Vec::new();
    for (rate, ratio, frames) in cases {
        let listener = Listener::new(&world, || NOW.load(Relaxed));
        let voice = rig.source(&format(3, 1, rate, 32), Some(listener), 0, 0);
        rig.ratio(voice, ratio);
        let mut next = 2;
        listener.then(move |ctx, told| {
            if told.0 == BUFFER_END {
                next += 1;
                let buffer = Buffer::new(&sound[..frames], next);
                // SAFETY: the voice's own method, on the mixer's thread, as a game does it.
                unsafe {
                    let method = *((*(voice as *const u64) + 8 * slot::SUBMIT) as *const u64);
                    let submit = hn_abi::ImageLoader::function_at(world.images, method).unwrap();
                    assert_eq!(
                        hn_abi::call_guest(ctx, submit, &[voice, at(&buffer), 0]) as u32,
                        0
                    );
                }
            }
        });
        (1..=2).for_each(|n| rig.submit(voice, &Buffer::new(&sound[..frames], n)));
        rig.ok(voice, slot::START, &[0, 0]);
        listeners.push((listener, f64::from(rate) * f64::from(ratio), frames));
    }
    let begin = 5_000_000_000u64;
    let mut pacer = Pacer::new(begin);
    let device =
        |n: u64| begin + 2_000_000 + (n as f64 * 512.0 / 48_000.0 * 1e9 * (1.0 - DRIFT)) as u64;
    let (mut asked, mut done, mut most) = (0, 0u64, 0);
    let mut heard = [0.0f32; 1024];
    while done < SECONDS * 100 {
        let late = if done % 13 == 5 { 6_000_000 } else { 0 };
        while device(asked) < pacer.due() + late {
            ring.render(&mut heard, 2, device(asked));
            asked += 1;
        }
        // The game's callbacks see the moment the pass is due; how late macOS lets it run is the live check's business.
        NOW.store(pacer.due(), Relaxed);
        rig.passes(1);
        done += 1;
        most = most.max(ring.waiting());
        pacer.passed(pacer.due() + late + 100_000, &ring);
    }
    assert_eq!(rig.host_gaps(), 0);
    assert!(most <= 1952 + 480 + 288, "{most} frames waiting");
    let mut furthest = 0.0f64;
    for (listener, rate, frames) in listeners {
        let ends: Vec<_> = listener
            .take_all()
            .into_iter()
            .filter(|t| t.0 == BUFFER_END)
            .collect();
        assert_eq!(
            ends.len() as u64,
            (SECONDS as f64 * rate / frames as f64) as u64
        );
        for (n, &(_, context, time)) in ends.iter().enumerate() {
            assert_eq!(context, n as u64 + 1);
            // The pass that has the buffer's last frame, on a grid with the device's speed.
            let pass = ((n + 1) as f64 * frames as f64 / rate * 100.0 - 1e-6).floor();
            let ideal = begin as f64 + pass * PASS_NS as f64 * (1.0 - DRIFT);
            furthest = furthest.max((time as f64 - ideal).abs());
        }
    }
    println!(
        "60 s: every buffer's end within {:.3} ms of the ideal",
        furthest / 1e6
    );
    assert!(furthest < 1e6, "{furthest} ns");
    rig.finish();
    assert_eq!(Arc::strong_count(&ring), 1);
}

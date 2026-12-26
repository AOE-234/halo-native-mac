//! What the game hears: every sample is compared with one worked out by hand. No device, no clock, no sound.
mod world;
use std::sync::atomic::Ordering::Relaxed;
use world::*;

const PASS: usize = 480;

#[track_caller]
fn same(heard: &[f32], wanted: impl IntoIterator<Item = f32>, limit: f32) {
    let wanted: Vec<f32> = wanted.into_iter().collect();
    assert_eq!(heard.len(), wanted.len());
    let furthest = heard
        .iter()
        .zip(&wanted)
        .map(|(a, b)| (a - b).abs())
        .enumerate();
    let (place, off) = furthest.fold(
        (0, 0.0),
        |m, f| if f.1 > m.1 || f.1.is_nan() { f } else { m },
    );
    assert!(
        off <= limit,
        "frame {place}: {} instead of {}",
        heard[place],
        wanted[place]
    );
}

#[test]
fn many_sines_add_up_to_what_they_should() {
    let mut rig = Rig::new(2);
    // 24 float voices of different pitch and level, mono and stereo, panned with their own levels.
    let mut wanted = [vec![0.0f64; 20 * PASS], vec![0.0f64; 20 * PASS]];
    let mut sounds = Vec::new();
    for n in 0..24 {
        let (hertz, level) = (110.0 * f64::from(n + 1), 0.02 + 0.001 * f64::from(n));
        let mono = sine(hertz, level, 48_000.0, 20 * PASS);
        let stereo = n % 2 == 1;
        let sound: Vec<f32> = if stereo {
            mono.iter().flat_map(|&s| [s, -0.5 * s]).collect()
        } else {
            mono.clone()
        };
        let voice = rig.source(
            &format(3, if stereo { 2 } else { 1 }, 48_000, 32),
            None,
            0,
            0,
        );
        let (left, right) = (0.1 * (n % 7) as f32, 1.0 - 0.1 * (n % 7) as f32);
        let levels = if stereo {
            vec![left, 0.25, 0.0, right]
        } else {
            vec![left, right]
        };
        rig.ok(
            voice,
            slot::SET_LEVELS,
            &[0, if stereo { 2 } else { 1 }, 2, at(&levels[..]), 0],
        );
        rig.volume(voice, 0.75);
        rig.submit(voice, &Buffer::new(&sound, 0));
        rig.ok(voice, slot::START, &[0, 0]);
        for (frame, &s) in mono.iter().enumerate() {
            let s = 0.75 * f64::from(s);
            let (l, r) = (f64::from(left), f64::from(right));
            wanted[0][frame] += s * if stereo { l - 0.125 } else { l };
            wanted[1][frame] += s * if stereo { -0.5 * r } else { r };
        }
        sounds.push(sound);
    }
    let heard = rig.passes(20);
    for (channel, wanted) in wanted.iter().enumerate() {
        let one: Vec<f32> = heard.iter().skip(channel).step_by(2).copied().collect();
        same(&one, wanted.iter().map(|&s| s as f32), 2e-6);
    }
    same(&rig.passes(1), [0.0; 2 * PASS], 0.0);
    rig.finish();
}

#[test]
fn every_format_of_whole_numbers_sounds_alike() {
    let tone = sine(440.0, 0.5, 48_000.0, 2 * PASS);
    let bytes =
        |f: &dyn Fn(f32) -> Vec<u8>| -> Vec<u8> { tone.iter().flat_map(|&s| f(s)).collect() };
    for (bits, sound, limit) in [
        (
            8,
            bytes(&|s| vec![(s * 128.0 + 128.0).round() as u8]),
            1.0 / 250.0,
        ),
        (
            16,
            bytes(&|s| ((s * 32768.0).round() as i16).to_le_bytes().to_vec()),
            1.0 / 65_000.0,
        ),
        (
            24,
            bytes(&|s| ((s * 8_388_608.0).round() as i32).to_le_bytes()[..3].to_vec()),
            1e-6,
        ),
        (
            32,
            bytes(&|s| ((s * 2_147_483_648.0) as i32).to_le_bytes().to_vec()),
            1e-6,
        ),
    ] {
        let mut rig = Rig::new(2);
        let voice = rig.source(&format(1, 1, 48_000, bits), None, 0, 0);
        rig.submit(voice, &Buffer::new(&sound, 0));
        rig.ok(voice, slot::START, &[0, 0]);
        same(&rig.channel(2, 1), tone.iter().copied(), limit);
        rig.finish();
    }
}

#[test]
fn pitch_and_rate_follow_a_straight_line_between_frames() {
    for (rate, ratio) in [
        (48_000u32, 1.5f32),
        (44_100, 1.0),
        (22_050, 0.7),
        (32_000, 2.0),
        (11_025, 1.0),
    ] {
        let mut rig = Rig::new(2);
        let sound = sine(200.0, 0.8, rate.into(), 40_000);
        let voice = rig.source(&format(3, 1, rate, 32), None, 0, 0);
        rig.ratio(voice, ratio);
        // In pieces of odd sizes, so that the places between two buffers count too.
        let pieces: Vec<&[f32]> = sound.chunks(997).collect();
        pieces
            .iter()
            .for_each(|p| rig.submit(voice, &Buffer::new(p, 0)));
        rig.ok(voice, slot::START, &[0, 0]);
        let step = f64::from(rate) * f64::from(ratio) / 48_000.0;
        let wanted = (0..30 * PASS).map(|n| {
            let place = n as f64 * step;
            let (a, b) = (
                f64::from(sound[place as usize]),
                f64::from(sound[place as usize + 1]),
            );
            (a + (b - a) * place.fract()) as f32
        });
        same(&rig.channel(30, 0), wanted, 2e-5);
        let played = rig.state(voice).2 as f64;
        assert!(
            (played - 30.0 * PASS as f64 * step).abs() <= 2.0,
            "{played} frames of the source"
        );
        rig.finish();
    }
}

#[test]
fn volume_changes_make_no_step() {
    let mut rig = Rig::new(2);
    let sound = vec![0.5f32; 10 * PASS];
    let voice = rig.source(&format(3, 1, 48_000, 32), None, 0, 0);
    rig.submit(voice, &Buffer::new(&sound, 0));
    rig.volume(voice, 0.5);
    rig.ok(voice, slot::START, &[0, 0]);
    same(&rig.channel(1, 0), [0.25; PASS], 0.0);
    rig.volume(voice, 1.0);
    same(
        &rig.channel(1, 0),
        (1..=PASS).map(|n| 0.25 + 0.25 * n as f32 / PASS as f32),
        1e-6,
    );
    same(&rig.channel(1, 0), [0.5; PASS], 0.0);
    // The last voice has a volume too, and one for each channel.
    rig.volume(rig.master, 0.5);
    rig.passes(1);
    rig.ok(rig.master, slot::SET_CHANNELS, &[2, at(&[1.0f32, 0.1]), 0]);
    rig.passes(1);
    same(&rig.passes(1), [0.25, 0.025].repeat(PASS), 1e-7);
    // Not a number, and too much, are refused and change nothing.
    for bad in [f32::NAN, f32::INFINITY, 2e7] {
        assert_eq!(
            rig.game
                .call_float(&rig.world, voice, slot::SET_VOLUME, bad),
            0x8896_0001
        );
    }
    same(&rig.passes(1), [0.25, 0.025].repeat(PASS), 1e-7);
    rig.finish();
}

#[test]
fn a_submix_works_at_its_own_rate() {
    let mut rig = Rig::new(2);
    // Halo 3 gives a voice a submix of its own at the sound's rate.
    let submix = rig.submix(1, 32_000, 0, 0, 0).unwrap();
    let sends = Sends::to(&[(0, submix)]);
    let voice = rig.source(&format(3, 1, 32_000, 32), None, sends.at(), 0);
    let sound = sine(300.0, 0.5, 32_000.0, 320 * 10);
    rig.submit(voice, &Buffer::new(&sound, 0));
    rig.ok(voice, slot::START, &[0, 0]);
    let wanted = (0..10 * PASS).map(|n| {
        // One frame of the slower side late.
        let place = n as f64 * 32.0 / 48.0 - 1.0;
        let get = |at: f64| {
            if at < 0.0 {
                0.0
            } else {
                f64::from(sound[at as usize])
            }
        };
        let (a, b) = (get(place.floor()), get(place.floor() + 1.0));
        (a + (b - a) * (place - place.floor())) as f32
    });
    same(&rig.channel(10, 0), wanted, 1e-6);
    // XAudio2 wants a whole number of frames in a pass; the game has another way ready for 22,050.
    assert_eq!(rig.submix(1, 22_050, 0, 0, 0), Err(0x8896_0001));
    rig.finish();
}

#[test]
fn surround_filters_and_two_targets() {
    let mut rig = Rig::new(6);
    let room = rig.submix(6, 48_000, 1, 0, 0).unwrap();
    // To the last voice as it is, and to the room through a filter of the send.
    let sends = Sends::to(&[(0, rig.master), (0x80, room)]);
    let voice = rig.source(&format(3, 1, 48_000, 32), None, sends.at(), 0);
    rig.ok(
        voice,
        slot::SET_LEVELS,
        &[rig.master, 1, 6, at(&[0.0f32, 0.0, 1.0, 0.0, 0.0, 0.0]), 0],
    );
    rig.ok(
        voice,
        slot::SET_LEVELS,
        &[room, 1, 6, at(&[0.0f32, 0.0, 0.0, 0.5, 0.0, 1.0]), 0],
    );
    // One pole, half way each frame.
    rig.ok(
        voice,
        10,
        &[room, at(&[4u32, 0.5f32.to_bits(), 1.0f32.to_bits()]), 0],
    );
    let mut sound = vec![0.0f32; 2 * PASS];
    sound[0] = 1.0;
    rig.submit(voice, &Buffer::new(&sound, 0));
    rig.ok(voice, slot::START, &[0, 0]);
    let heard = rig.passes(2);
    for (n, frame) in heard.chunks(6).enumerate() {
        let filtered = 0.5f32.powi(n as i32 + 1);
        same(
            frame,
            [
                0.0,
                0.0,
                f32::from(u8::from(n == 0)),
                0.5 * filtered,
                0.0,
                filtered,
            ],
            1e-7,
        );
    }
    // Wrong numbers of channels, an unknown target, and "the only one" where there are two.
    for args in [
        [rig.master, 1, 2],
        [rig.master, 2, 6],
        [voice, 1, 6],
        [0, 1, 6],
    ] {
        let [to, from, into] = args;
        assert_eq!(
            rig.err(
                voice,
                slot::SET_LEVELS,
                &[to, from, into, at(&[0.0f32; 12]), 0]
            ),
            0x8896_0001
        );
    }
    rig.finish();
}

/// Packs one channel as Microsoft ADPCM with the first pair, the usual way: the nearest of the 16 steps.
fn adpcm(sound: &[f32], frames: usize) -> Vec<u8> {
    const STEPS: [i32; 16] = [
        230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
    ];
    let mut out = Vec::new();
    for block in sound.chunks_exact(frames) {
        let s: Vec<i32> = block.iter().map(|s| (s * 32767.0) as i32).collect();
        let mut delta = 64;
        out.push(0);
        for v in [delta, s[1], s[0]] {
            out.extend((v as i16).to_le_bytes());
        }
        let mut newer = s[1];
        let halves: Vec<u8> = s[2..]
            .iter()
            .map(|&wanted| {
                let code = ((wanted - newer) as f32 / delta as f32)
                    .round()
                    .clamp(-8.0, 7.0) as i32;
                newer = (newer + code * delta).clamp(-32768, 32767);
                delta = (STEPS[(code & 15) as usize] * delta / 256).max(16);
                (code & 15) as u8
            })
            .collect();
        out.extend(halves.chunks(2).map(|h| h[0] << 4 | h[1]));
    }
    out
}

#[test]
fn packed_sound_unpacks_and_starts_in_the_middle_of_a_block() {
    let frames = 512;
    let bytes = 7 + (frames - 2) / 2;
    let tone = sine(300.0, 0.6, 48_000.0, 8 * frames);
    let packed = adpcm(&tone, frames);
    assert_eq!(packed.len(), 8 * bytes);
    let mut head = vec![
        2u16,
        1,
        48_000,
        0,
        0,
        0,
        bytes as u16,
        4,
        32,
        frames as u16,
        7,
    ];
    for pair in [
        [256i16, 0],
        [512, -256],
        [0, 0],
        [192, 64],
        [240, 0],
        [460, -208],
        [392, -232],
    ] {
        head.extend(pair.map(|v| v as u16));
    }
    let mut rig = Rig::new(2);
    let two = 2.0f32.to_bits().into();
    let voice = rig
        .make(slot::SOURCE, &[at(&head[..]), 0, two, 0, 0, 0])
        .unwrap();
    let buffer = Buffer {
        play_begin: 700,
        play_length: 2 * PASS as u32,
        ..Buffer::new(&packed, 0)
    };
    rig.submit(voice, &buffer);
    rig.ok(voice, slot::START, &[0, 0]);
    same(
        &rig.channel(2, 0),
        tone[700..][..2 * PASS].iter().copied(),
        0.02,
    );
    // A block that is not whole is refused, and so is a wrong size of block.
    let bad = Buffer {
        bytes: 100,
        ..buffer
    };
    assert_eq!(rig.err(voice, slot::SUBMIT, &[at(&bad), 0]), 0x8896_0001);
    head[6] += 1;
    assert_eq!(
        rig.make(slot::SOURCE, &[at(&head[..]), 0, two, 0, 0, 0]),
        Err(0x8896_0001)
    );
    rig.finish();
}

#[test]
fn the_games_own_effect_runs_in_the_pass() {
    let mut rig = Rig::new(2);
    let effect = Effect::new(&rig.world, 1.0);
    let chain = Chain::of(&[(at(effect), 1, 1)]);
    let sound = vec![0.5f32; 10 * PASS];
    let voice = rig.source(&format(3, 1, 48_000, 32), None, 0, chain.at());
    assert_eq!(
        (effect.refs(), effect.locked.load(Relaxed)),
        (3, 1),
        "one more for each interface"
    );
    rig.submit(voice, &Buffer::new(&sound, 0));
    rig.ok(voice, slot::START, &[0, 0]);
    same(&rig.channel(1, 0), [0.5; PASS], 0.0);
    // Settings reach the effect with the next pass, all of them in order, and not before.
    for gain in [0.1f32, 0.25] {
        rig.ok(voice, slot::SET_PARAMETERS, &[0, at(&gain), 4, 0]);
    }
    assert_eq!(effect.gain.load(Relaxed), 1.0f32.to_bits());
    same(&rig.channel(1, 1), [0.125; PASS], 0.0);
    // Switched off, it is still called and lets the sound through.
    rig.ok(voice, 4, &[0, 0]);
    same(&rig.channel(1, 1), [0.5; PASS], 0.0);
    assert_eq!(
        rig.err(voice, 4, &[1, 0]),
        0x8896_0001,
        "there is no second effect"
    );
    assert_eq!(effect.processed.load(Relaxed), 3);
    // A stopped voice stands still, unless its effects are to ring out.
    rig.ok(voice, slot::STOP, &[0, 0]);
    rig.passes(2);
    assert_eq!(effect.processed.load(Relaxed), 3);
    rig.ok(voice, slot::START, &[0, 0]);
    rig.ok(voice, slot::STOP, &[0x20, 0]);
    same(&rig.passes(80), vec![0.0; 80 * 2 * PASS], 0.0);
    assert_eq!(
        effect.processed.load(Relaxed),
        53,
        "half a second of silence"
    );
    // Another chain lets the first effect go.
    rig.ok(voice, slot::SET_EFFECTS, &[0]);
    assert_eq!(
        (
            effect.refs(),
            effect.locked.load(Relaxed),
            effect.errors.load(Relaxed)
        ),
        (1, 0, 0)
    );
    let report = rig.offline_report();
    assert!(report.0 > 0 && report.1 <= report.0, "{report:?}");
    rig.finish();
}

#[test]
fn effects_are_let_go_when_a_voice_cannot_be_made() {
    let mut rig = Rig::new(2);
    let good = Effect::new(&rig.world, 1.0);
    // The second one gets two channels and gives one, which the stand-in refuses to lock.
    let bad = Effect::new(&rig.world, 1.0);
    let chain = Chain::of(&[(at(good), 1, 2), (at(bad), 1, 1)]);
    let result = rig.make(
        slot::SOURCE,
        &[
            at(&format(3, 2, 48_000, 32)),
            0,
            1.0f32.to_bits().into(),
            0,
            0,
            chain.at(),
        ],
    );
    assert_eq!(result, Err(0x8897_0001));
    assert_eq!(
        (
            good.refs(),
            good.locked.load(Relaxed),
            bad.refs(),
            bad.locked.load(Relaxed)
        ),
        (1, 0, 1, 0)
    );
    rig.finish();
}

/// The calls Halo 3 makes at the start (`XAudio2Create` aside), in its order, with its numbers.
#[test]
fn halo_3s_own_chain_of_voices() {
    let mut rig = Rig::new(6);
    let mut details = [0u32; 4];
    rig.game.call(
        &rig.world,
        rig.master,
        slot::DETAILS,
        &[(&raw mut details) as u64],
    );
    assert_eq!(details, [0, 0, 6, 48_000]);
    let mut mask = 0u32;
    rig.ok(rig.master, slot::MASK, &[(&raw mut mask) as u64]);
    assert_eq!(mask, 0x3f);
    let engine_listener = Listener::new(&rig.world, || 0);
    rig.ok(rig.engine, slot::REGISTER, &[at(engine_listener)]);

    // A submix for six channels with one of its effects, then a one-channel submix with the reverb that feeds it.
    let effect = Effect::new(&rig.world, 1.0);
    let to_master = Sends::to(&[(0, rig.master)]);
    let last = rig
        .submix(
            6,
            48_000,
            4,
            to_master.at(),
            Chain::of(&[(at(effect), 1, 6)]).at(),
        )
        .unwrap();
    let reverb = rig.reverb();
    let to_last = Sends::to(&[(0, last)]);
    let first = rig
        .submix(
            1,
            48_000,
            3,
            to_last.at(),
            Chain::of(&[(reverb, 1, 1)]).at(),
        )
        .unwrap();
    assert_eq!(rig.err(reverb, slot::RELEASE, &[]), 1, "the voice keeps it");
    rig.ok(
        first,
        slot::SET_PARAMETERS,
        &[0, at(&reverb_settings(1.5)), 57, 0],
    );
    assert_eq!(
        rig.err(first, slot::SET_PARAMETERS, &[0, at(&[0u8; 52]), 52, 0]),
        0x8007_0057
    );
    rig.ok(first, slot::SET_LEVELS, &[last, 1, 6, at(&[0.5f32; 6]), 0]);

    let sends = Sends::to(&[(0, rig.master), (0, first)]);
    let voice = rig.source(&format(1, 1, 48_000, 16), None, sends.at(), 0);
    rig.ok(
        voice,
        slot::SET_LEVELS,
        &[rig.master, 1, 6, at(&[1.0f32, 0.0, 0.0, 0.0, 0.0, 0.0]), 0],
    );
    rig.ok(voice, slot::SET_LEVELS, &[first, 1, 1, at(&1.0f32), 0]);
    let click = [16384i16; 48];
    rig.submit(
        voice,
        &Buffer {
            flags: 0x40,
            ..Buffer::new(&click, 0)
        },
    );
    rig.ok(voice, slot::START, &[0, 0]);
    let heard = rig.passes(100);
    let level = |from: usize, channel: usize| {
        heard[from * 6 * PASS..][..20 * 6 * PASS]
            .iter()
            .skip(channel)
            .step_by(6)
            .fold(0.0f32, |m, s| m.max(s.abs()))
    };
    assert!(level(0, 0) >= 0.5 && level(10, 0) > 1e-3 && level(70, 5) > 1e-5);
    assert!(level(70, 5) < 0.2 * level(10, 5), "the tail gets quieter");
    assert_eq!(effect.errors.load(Relaxed), 0);
    let told = engine_listener.take_all();
    assert!(told.len() == 200 && told.chunks(2).all(|t| (t[0].0, t[1].0) == (0, 1)));

    // A voice that others send to stays; from the source on, all go.
    rig.game.call(&rig.world, last, slot::DESTROY, &[]);
    rig.ok(last, slot::SET_LEVELS, &[0, 6, 6, at(&[0.0f32; 36]), 0]);
    for voice in [voice, first, last, rig.master] {
        rig.game.call(&rig.world, voice, slot::DESTROY, &[]);
    }
    assert_eq!(effect.refs(), 1);
    // SAFETY: this thread's registers, and it has the turn.
    assert!(
        unsafe { rig.offline.pass(rig.game.ctx()) }.is_none(),
        "no last voice, no pass"
    );
    rig.finish();
}

#[test]
fn output_gain_changes_already_queued_audio() {
    let ring = hn_audio::ring::Ring::new(1, 48000, 0, std::sync::Arc::default());
    ring.push(&[0.5; 12]);
    let mut samples = [0.; 4];
    for (gain, want) in [(0.5, 0.25), (0., 0.), (1., 0.5)] {
        hn_audio::set_user_volume(gain);
        ring.render_output(&mut samples, 1, 0);
        assert_eq!(samples, [want; 4]);
    }
}

#[test]
fn null_voice_outputs_leave_the_voices_live() {
    let mut rig = Rig::new(2);
    let src = rig.source(&format(1, 1, 48000, 16), None, 0, 0);
    for method in [0, 5, 9, 11, 13, 15, 17, 25, 27] {
        rig.err(src, method, &[0, 0, 0, 0]);
    }
    assert_eq!(
        rig.err(rig.master, slot::MASK, &[0]),
        hn_audio::hresult::POINTER
    );
    assert_eq!(rig.state(src), (0, 0, 0));
    rig.finish();
}

#[test]
fn simultaneous_master_opens_keep_one_output() {
    use hn_abi::TurnScheduler;
    let mut rig = Rig::new(2);
    rig.err(rig.master, slot::DESTROY, &[]);
    let world = rig.world;
    let engine = rig.engine;
    *lock(&world.turns.on_leave) = Some(Box::new(move || {
        world.turns.enter();
        let mut master = 0u64;
        let result = Game::new().call(
            &world,
            engine,
            slot::MASTER,
            &[&raw mut master as u64, 2, 48000, 0, 0, 0, 0],
        );
        world.turns.leave();
        assert_eq!(result, 0);
        assert_ne!(master, 0);
    }));
    assert_eq!(
        rig.make(slot::MASTER, &[2, 48000, 0, 0, 0, 0]),
        Err(hn_audio::hresult::INVALID_CALL)
    );
    assert!(rig.offline.ring().is_some());
    rig.finish();
}

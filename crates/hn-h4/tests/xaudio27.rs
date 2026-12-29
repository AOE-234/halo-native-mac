//! XAudio 2.7 on `hn-audio`, driven as the game drives it: by class number, then through the method tables. The stand-ins
//! for the rest of the app are `hn-audio`'s. No device, no sound.
#[path = "../../hn-audio/tests/world/mod.rs"]
mod world;

use hn_abi::{TurnScheduler, call_guest, services::AudioOutput};
use hn_h4::xaudio27::{self, CLSID_XAUDIO2, DEVICE_DETAILS, IID_IXAUDIO2};
use world::{Buffer, Game, World, at, format, sine};

/// Places of 2.7's engine table.
const ADD_REF: u64 = 1;
const RELEASE: u64 = 2;
const DEVICE_COUNT: u64 = 3;
const GET_DEVICE: u64 = 4;
const INITIALIZE: u64 = 5;
const SOURCE: u64 = 8;
const SUBMIX: u64 = 9;
const MASTER: u64 = 10;
/// Places of the voices' tables.
const DETAILS: u64 = 0;
const START: u64 = 19;
const SUBMIT: u64 = 21;
const STATE: u64 = 25;

const PASS: usize = 480;

fn make(game: &mut Game, world: &World, engine: u64, kind: u64, args: &[u64]) -> u64 {
    let mut voice = 7u64;
    let mut all = vec![(&raw mut voice) as u64];
    all.extend(args);
    assert_eq!(game.call(world, engine, kind, &all), 0, "method {kind}");
    voice
}

fn details(game: &mut Game, world: &World, voice: u64) -> [u32; 4] {
    let mut told = [u32::MAX; 4];
    game.call(world, voice, DETAILS, &[(&raw mut told) as u64]);
    told
}

/// One test, because the adapter and the sound are installed once in a program.
#[test]
fn the_games_2_7_works_on_the_2_9_mixer() {
    let world = World::new();
    world.turns.enter();
    let host = hn_audio::XAudioHost::new(world.services())
        .install(AudioOutput::Silent)
        .unwrap();
    xaudio27::install(world.services());
    let mut game = Game::new();

    // By class number, as the engine asks.
    let create = xaudio27::OLE32[0];
    // {3901CC3F-84B5-4FA4-BA35-AA8172B8A09B}, DirectSound, as it lies in halo4.dll: what the engine tries when no sound
    // output can be opened. "Class not registered" lets it play on in silence.
    let direct_sound = *b"\x3f\xcc\x01\x39\xb5\x84\xa4\x4f\xba\x35\xaa\x81\x72\xb8\xa0\x9b";
    let mut none = 7u64;
    let args = [
        at(&direct_sound),
        0,
        1,
        at(&IID_IXAUDIO2),
        (&raw mut none) as u64,
    ];
    // SAFETY: the game's registers and stack, with the turn.
    let answer = unsafe { call_guest(game.ctx(), create.call, &args) };
    assert_eq!((answer as u32, none), (0x8004_0154, 0));
    let mut engine = 0u64;
    let args = [
        at(&CLSID_XAUDIO2),
        0,
        1,
        at(&IID_IXAUDIO2),
        (&raw mut engine) as u64,
    ];
    // SAFETY: the game's registers and stack, with the turn.
    assert_eq!(unsafe { call_guest(game.ctx(), create.call, &args) }, 0);
    assert_ne!(engine, 0);
    let mut count = 0u32;
    assert_eq!(
        game.call(&world, engine, DEVICE_COUNT, &[(&raw mut count) as u64]),
        0
    );
    assert_eq!(count, 1);
    let mut device = [0u8; DEVICE_DETAILS + 4];
    device[DEVICE_DETAILS..].fill(0xaa);
    assert_eq!(game.call(&world, engine, GET_DEVICE, &[0, at(&device)]), 0);
    assert_eq!(&device[..4], &[b'S', 0, b'p', 0]);
    assert_eq!(
        &device[1030..1036],
        &[2, 0, 0x80, 0xbb, 0, 0],
        "stereo, 48,000"
    );
    assert_eq!(
        &device[DEVICE_DETAILS..],
        &[0xaa; 4],
        "no byte past the end"
    );
    assert_eq!(game.call(&world, engine, INITIALIZE, &[0, 1]), 0);
    assert_eq!(game.call(&world, engine, ADD_REF, &[]), 2);
    assert_eq!(game.call(&world, engine, RELEASE, &[]), 1);
    assert_eq!(game.call(&world, engine, RELEASE, &[]), 0);

    // With passes taken by hand, so that every sample can be compared.
    let mut offline = host.create_offline().unwrap();
    let engine = offline.address();
    // SAFETY: a new engine, with the turn.
    unsafe { xaudio27::upgrade(engine) };
    // 2.7: channels, rate, flags, device number, effects.
    let master = make(&mut game, &world, engine, MASTER, &[2, 48_000, 0, 0, 0]);
    let submix = make(&mut game, &world, engine, SUBMIX, &[2, 48_000, 0, 0, 0, 0]);
    let float_mono = format(3, 1, 48_000, 32);
    let source = make(
        &mut game,
        &world,
        engine,
        SOURCE,
        &[at(&float_mono), 0, 2.0f32.to_bits().into(), 0, 0, 0],
    );
    // 12 bytes, the fourth word untouched.
    assert_eq!(details(&mut game, &world, master), [0, 2, 48_000, u32::MAX]);
    assert_eq!(details(&mut game, &world, submix), [0, 2, 48_000, u32::MAX]);
    assert_eq!(details(&mut game, &world, source), [0, 1, 48_000, u32::MAX]);

    let sound = sine(440.0, 0.25, 48_000.0, 2 * PASS);
    let buffer = Buffer::new(&sound, 77);
    assert_eq!(game.call(&world, source, SUBMIT, &[at(&buffer), 0]), 0);
    assert_eq!(game.call(&world, source, START, &[0, 0]), 0);
    // SAFETY: this thread's registers, and it has the turn.
    let heard = unsafe { offline.pass(game.ctx()) }
        .expect("a pass")
        .to_vec();
    for (frame, &wanted) in sound[..PASS].iter().enumerate() {
        assert!((heard[2 * frame] - wanted).abs() < 1e-6, "frame {frame}");
        assert!(
            (heard[2 * frame + 1] - wanted).abs() < 1e-6,
            "frame {frame}"
        );
    }
    // `GetState` with no flags, whatever the third register holds: context, queued, played.
    let mut state = [0u32; 5];
    game.call(&world, source, STATE, &[(&raw mut state) as u64, 0x100]);
    assert_eq!((state[0], state[2], state[3]), (77, 1, PASS as u32));

    assert_eq!(game.call(&world, engine, RELEASE, &[]), 0);
    assert_eq!(offline.others(), 0);
    world.turns.leave();
}

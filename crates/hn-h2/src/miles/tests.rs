use super::*;
use hn_abi::{ImageLoader, TurnScheduler, Win32Host, services::InFront};
use hn_image::Loader;

static TURNS: hn_turn::Turns = hn_turn::Turns::new();
static HEARD: Mutex<Vec<[u64; 4]>> = Mutex::new(Vec::new());
host_fn! {
    /// Miles' function for WinMM's messages.
    fn told(handle: u64, message: u64, user: u64, header: u64, _rest: u64) {
        lock(&HEARD).push([handle, message, user, header]);
    }
}

#[test]
fn the_worker_sleeps_until_the_next_buffer_ends() {
    let ms = Duration::from_millis;
    assert_eq!(next_look(None, 0, 48_000), LONGEST);
    assert_eq!(next_look(Some(960 + 480), 960, 48_000), ms(10));
    // A long buffer is still looked at often enough to notice a reset, one that is due not all the time.
    assert_eq!(next_look(Some(48_000), 0, 48_000), LONGEST);
    assert_eq!(next_look(Some(10), 10, 48_000), ms(2));
    assert_eq!(next_look(Some(10), 900, 48_000), ms(2));
}

#[test]
fn samples_keep_their_size() {
    let expected = [-1., 0.5, 0., 32767. / 32768.];
    assert_eq!(pcm(&[0, 128, 0, 64, 0, 0, 255, 127]), expected);
}

/// Without this Miles asks a DSOUND.DLL that is not there, and Halo 2 is silent.
#[test]
fn only_the_opening_of_miles_has_our_door_and_it_asks_for_stereo() {
    let host = crate::host::Host(&hn_win32::Windows);
    let door = host.in_front_of("MSS64.dll", "AIL_open_digital_driver");
    assert!(matches!(door, Some(InFront::Ours(f)) if f.finished));
    assert!(host.in_front_of("mss64.dll", "AIL_startup").is_none());
    assert!(host.in_front_of("bink2w64.dll", "BinkOpen").is_none());
    assert_eq!(
        [0x10, 2, 1, 0x20, 0x50].map(speakers),
        [2, 2, 1, 0x20, 0x50]
    );
}

struct Turn;
impl Drop for Turn {
    fn drop(&mut self) {
        TURNS.leave();
    }
}

#[test]
fn two_outputs_play_side_by_side_each_with_its_own_handle() {
    const MS: Duration = Duration::from_millis(1);
    let services = AudioServices {
        turns: &TURNS,
        images: &Loader,
        windows: &hn_win32::Windows,
    };
    assert!(CONFIG.set((services, AudioOutput::Silent)).is_ok());
    hn_turn::adopt_thread();
    TURNS.enter();
    let _turn = Turn;
    let mut stack = vec![0u128; 4096];
    let mut ctx = GuestCtx {
        rsp: stack.as_mut_ptr_range().end as u64,
        ..Default::default()
    };
    let ctx = &raw mut ctx;
    let call = |name: &str, args: &[u64]| {
        let f = FUNCTIONS.iter().find(|f| f.name == name).unwrap();
        // SAFETY: the test's own registers and stack, with the turn.
        unsafe { call_guest(ctx, f.call, args) as u32 }
    };
    let callback = Loader.address_of(&HostFunction {
        dll: "TEST.dll",
        name: "told",
        call: told,
        finished: true,
    });
    let short = [0x2_0001u32, 44_100, 176_400, 0x10_0004, 0];
    // What Miles asks for when it goes by Windows' speakers: 40 bytes.
    let long = [
        0x2_fffeu32,
        44_100,
        176_400,
        0x10_0004,
        0x10_0016,
        3,
        1,
        0x10_0000,
        0xaa00_0080,
        0x719b_3800,
    ];
    let device = u64::from(u32::MAX);
    let ask = [0, device, long.as_ptr() as u64, 0, 0, 1];
    assert_eq!(call("waveOutOpen", &ask), 0, "the long form");

    let open = |format: &[u32], user: u64| {
        let mut handle = 0u64;
        let at = &raw mut handle;
        let args = [
            at as u64,
            device,
            format.as_ptr() as u64,
            callback,
            user,
            0x30000,
        ];
        assert_eq!(call("waveOutOpen", &args), 0);
        // SAFETY: written by the function.
        unsafe { at.read_volatile() }
    };
    let (a, b) = (open(&short, 1), open(&long, 2));
    assert!(a != 0 && b != 0 && a != b);

    let sound = vec![0x4000_4000u32; 441]; // 10 ms
    let mut headers = [[0u64; 6]; 2];
    let place = headers.as_mut_ptr();
    for n in 0..2 {
        // SAFETY: one of the two headers.
        unsafe {
            place
                .add(n)
                .write([sound.as_ptr() as u64, 4 * 441, n as u64, 0, 0, 0])
        };
    }
    // SAFETY: as above.
    let at = |n: usize| unsafe { place.add(n) } as u64;
    let flag = |n: usize| unsafe { flags(at(n)).read_volatile() };
    let wait = |n: usize| {
        let tries = (0..2000).take_while(|_| {
            blocking(&TURNS, || std::thread::sleep(MS));
            flag(n) & DONE == 0
        });
        assert!(tries.count() < 2000, "buffer {n} never came back");
    };
    for (n, handle) in [a, b].into_iter().enumerate() {
        assert_eq!(call("waveOutPrepareHeader", &[handle, at(n), 48]), 0);
        assert_eq!(call("waveOutWrite", &[handle, at(n), 48]), 0);
        assert_eq!(call("waveOutClose", &[handle]), 33, "still playing");
    }
    wait(0);
    wait(1);
    let mut told = lock(&HEARD).clone();
    told.sort();
    let mut expected = [
        [a, OPEN, 1, 0],
        [b, OPEN, 2, 0],
        [a, COMPLETE, 1, at(0)],
        [b, COMPLETE, 2, at(1)],
    ];
    expected.sort();
    assert_eq!(told, expected);

    assert_eq!(call("waveOutClose", &[a]), 0);
    assert_eq!(call("waveOutWrite", &[a, at(0), 48]), 5, "closed");
    assert_eq!(call("waveOutWrite", &[b, at(1), 48]), 0);
    wait(1);
    // A reset gives the buffer back at once, and what comes next is played.
    assert_eq!(call("waveOutWrite", &[b, at(1), 48]), 0);
    assert_eq!(call("waveOutReset", &[b]), 0);
    assert_eq!(flag(1) & (DONE | QUEUED), DONE);
    assert_eq!(call("waveOutWrite", &[b, at(1), 48]), 0);
    wait(1);
    assert_eq!(call("waveOutUnprepareHeader", &[b, at(1), 48]), 0);
    assert_eq!(call("waveOutClose", &[b]), 0);
    assert_eq!(lock(&IDLE).len(), 2, "both lines wait for the next drivers");
    let again = open(&short, 3);
    assert_eq!(lock(&IDLE).len(), 1);
    assert_eq!(call("waveOutClose", &[again]), 0);
}

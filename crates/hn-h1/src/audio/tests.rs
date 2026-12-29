use super::*;
use hn_abi::{Win32Host, call_guest, hooks::call_guest_at};

static TURNS: hn_turn::Turns = hn_turn::Turns::new();

/// FMOD's calls in FMOD's order (116f050 to 116fcc0, then the feeder thread), with a made-up clock.
struct Fmod {
    ctx: *mut GuestCtx,
    out: [u64; 2],
    client: u64,
    render: u64,
    /// The kind of samples of this opening.
    floats: bool,
}
impl Fmod {
    fn ole(&mut self, name: &str, args: &[u64]) -> u32 {
        let f = hn_win32::Windows.function("ole32.dll", name).unwrap();
        // SAFETY: the test's own registers and stack.
        unsafe { call_guest(self.ctx, f.call, args) as u32 }
    }
    fn method(&mut self, object: u64, slot: usize, args: &[u64]) -> u32 {
        // SAFETY: a live object, and as above.
        unsafe {
            let target = (object as *const *const u64).read().add(slot).read();
            call_guest_at(self.ctx, target, &[&[object], args].concat()) as u32
        }
    }
    /// A method whose last argument is the place for its answer.
    fn get(&mut self, object: u64, slot: usize, args: &[u64]) -> u64 {
        self.out = [0; 2];
        let place = self.out.as_mut_ptr() as u64;
        assert_eq!(self.method(object, slot, &[args, &[place]].concat()), 0);
        // SAFETY: the method wrote it behind the compiler's back.
        unsafe { (place as *const u64).read_volatile() }
    }
    fn waiting(&mut self) -> u32 {
        self.get(self.client, 6, &[]) as u32
    }
    fn open(&mut self, floats: bool) {
        self.floats = floats;
        // As they lie in memory.
        const CLASS: [u32; 4] = [0xbcde0395, 0x467ce52f, 0x57c43d8e, 0x2e699192];
        const LIST: [u32; 4] = [0xa95664d2, 0x4f359614, 0x8dde46a7, 0xe61736b6];
        const CLIENT: [u32; 4] = [0x1cb9ad4c, 0x4c32dbfa, 0xf5c278b1, 0xb203a768];
        const RENDER: [u32; 4] = [0xf294acfc, 0x44833146, 0xdcadbfa7, 0xe260c2a7];
        let place = self.out.as_mut_ptr() as u64;
        let at = |id: &'static [u32; 4]| id.as_ptr() as u64;
        assert!(self.ole("CoInitializeEx", &[0, 2]) <= 1);
        assert_eq!(
            self.ole("CoCreateInstance", &[at(&CLASS), 0, 0x17, at(&LIST), place]),
            0
        );
        // SAFETY: as in `get`.
        let list = unsafe { (place as *const u64).read_volatile() };
        let device = self.get(list, 4, &[0, 0]);
        self.client = self.get(device, 3, &[at(&CLIENT), 0x17, 0]);

        let mix = self.get(self.client, 8, &[]);
        // SAFETY: the 40 bytes of the long form.
        let (tag, channels, rate, mask) = unsafe {
            (
                (mix as *const u16).read(),
                (mix as *const u16).add(1).read(),
                (mix as *const u32).add(1).read(),
                (mix as *const u32).add(5).read(),
            )
        };
        assert_eq!((tag, channels, rate, mask), (0xfffe, 2, 48_000, 3));
        let format = |rate: u32| -> [u32; 10] {
            let tail = [0x10_0000, 0xaa00_0080, 0x719b_3800];
            let bytes = if floats {
                [0x2_fffe, rate, 8 * rate, 0x20_0008, 0x20_0016, 3, 3]
            } else {
                [0x2_fffe, rate, 4 * rate, 0x10_0004, 0x10_0016, 3, 1]
            };
            [&bytes[..], &tail].concat().try_into().unwrap()
        };
        let (wanted, other) = (format(48_000), format(44_100));
        for (format, answer) in [(&other, 1), (&wanted, 0)] {
            self.out[0] = 7;
            assert_eq!(
                self.method(self.client, 7, &[0, format.as_ptr() as u64, place]),
                answer
            );
            // SAFETY: as in `get`.
            assert_eq!(unsafe { (place as *const u64).read_volatile() }, 0);
        }
        assert_eq!(self.method(self.client, 9, &[place, 0]), 0);
        // SAFETY: as in `get`.
        assert_eq!(unsafe { (place as *const u64).read_volatile() }, 100_000);
        let format = wanted.as_ptr() as u64;
        assert_eq!(
            self.method(self.client, 3, &[0, 0, 400_000, 100_000, format, 0]),
            0
        );
        assert_eq!(self.waiting(), 0, "nothing is left of the time before");
        assert_eq!(self.get(self.client, 4, &[]) as u32, 1920);
        self.render = self.get(self.client, 14, &[at(&RENDER)]);
        // It asks for all of it, and writes nothing.
        self.piece(1920, None);
        assert_eq!(self.method(self.client, 10, &[]), 0);
        assert_eq!(self.waiting(), 1920);
        for object in [device, list] {
            self.method(object, 2, &[]);
        }
        self.ole("CoTaskMemFree", &[mix]);
    }
    fn piece(&mut self, frames: u32, sound: Option<&mut dyn Iterator<Item = [i16; 2]>>) {
        let data = self.get(self.render, 3, &[frames.into()]);
        assert_ne!(data, 0, "also for no frames");
        let size = frames as usize * if self.floats { 8 } else { 4 };
        // SAFETY: `frames` frames that the game may write.
        let data = unsafe { std::slice::from_raw_parts_mut(data as *mut u8, size) };
        match sound {
            Some(sound) if self.floats => {
                for to in data.as_chunks_mut::<4>().0.chunks_mut(2) {
                    let frame = sound.next().unwrap();
                    to[0] = (f32::from(frame[0]) / 32768.0).to_le_bytes();
                    to[1] = (f32::from(frame[1]) / 32768.0).to_le_bytes();
                }
            }
            Some(sound) => {
                for to in data.as_chunks_mut::<2>().0.chunks_mut(2) {
                    let frame = sound.next().unwrap();
                    (to[0], to[1]) = (frame[0].to_le_bytes(), frame[1].to_le_bytes());
                }
            }
            None => assert!(data.iter().all(|b| *b == 0), "or the start is noise"),
        }
        assert_eq!(self.method(self.render, 4, &[frames.into(), 0]), 0);
    }
    fn close(&mut self) {
        assert_eq!(self.method(self.client, 11, &[]), 0);
        assert_eq!(self.method(self.render, 2, &[]), 0);
        assert_eq!(self.method(self.client, 2, &[]), 0);
        self.ole("CoUninitialize", &[]);
    }
}

#[test]
fn fmod_opens_it_three_times_and_plays_at_the_speed_of_the_device() {
    const MS: u64 = 1_000_000;
    configure(&TURNS, AudioOutput::Silent).unwrap();
    let mut stack = vec![0u128; 4096];
    let mut ctx = GuestCtx {
        rsp: stack.as_mut_ptr_range().end as u64,
        ..Default::default()
    };
    let mut fmod = Fmod {
        ctx: &raw mut ctx,
        out: [0; 2],
        client: 0,
        render: 0,
        floats: false,
    };
    let mut sound = (0i16..30_000).step_by(3).map(|n| [n, -n]).cycle();
    // As in the game: whole numbers the first time, floats from then on.
    for floats in [false, true] {
        fmod.open(floats);
        MADE_UP.fetch_add(20 * MS, Relaxed);
        assert_eq!(fmod.waiting(), 960);
        fmod.piece(960, Some(&mut sound));
        fmod.close();
    }
    fmod.open(true);
    let place = fmod.out.as_mut_ptr() as u64;
    let more = [1, place];
    assert_eq!(
        fmod.method(fmod.render, 3, &more),
        0x8889_0006,
        "it is full"
    );
    fmod.piece(0, Some(&mut sound));

    // The same samples come out, once the empty start is over, of either kind.
    for floats in [false, true] {
        fmod.close();
        fmod.open(floats);
        MADE_UP.fetch_add(40 * MS, Relaxed);
        assert_eq!(fmod.waiting(), 0);
        let mut three = [[i16::MIN, i16::MAX], [16_384, -8_192], [0, 1]].into_iter();
        fmod.piece(3, Some(&mut three));
        let mut heard = [9.0f32; 6];
        LINE.get().unwrap().ring().render(&mut heard, 2, now());
        assert_eq!(
            heard,
            [-1.0, 32_767.0 / 32_768.0, 0.5, -0.25, 0.0, 1.0 / 32_768.0],
            "floats {floats}"
        );
    }

    // Ten seconds of the feeder thread, woken up to 6 ms late.
    let begin = now();
    let mut taken = 0;
    for n in 1..=1000 {
        MADE_UP.store(begin + (10 * n + n % 7) * MS, Relaxed);
        let room = 1920 - fmod.waiting();
        fmod.piece(room, Some(&mut sound));
        taken += room;
    }
    assert!(
        taken.abs_diff(480_000) <= 1920,
        "{taken} frames in ten seconds"
    );
    fmod.close();
}

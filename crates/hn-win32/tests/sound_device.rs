//! The list of sound devices as Halo CE and Halo 2 get it, with one device. A program of its own, because the switch is
//! for the whole program: `wiring.rs` checks the empty list of the other games.
mod game;

use game::{Game, game, put, word};
use hn_abi::{GuestCtx, Win32Host};
use hn_win32::{Windows, sound_devices};
use std::sync::Once;

const NOT_FOUND: u32 = 0x8007_0490;
const NO_INTERFACE: u32 = 0x8000_4002;
/// Ids as two halves of 8 bytes, as they lie in memory.
const ENUMERATOR_CLASS: [u64; 2] = [0x467c_e52f_bcde_0395, 0x2e69_9192_57c4_3d8e];
const ENUMERATOR: [u64; 2] = [0x4f35_9614_a956_64d2, 0xe617_36b6_8dde_46a7];
const FRIENDLY: [u64; 2] = [0x4efd_df1c_a45c_254e, 0xe050_a846_d167_2080];
const INTERFACE_NAME: [u64; 2] = [0x414b_b814_026e_516e, 0x2248_ef6f_6d85_cd83];
/// 1da5d803-d492-4edd-8c23-e0c0ffee7f0e: with number 4, the number of the device.
const DEVICE_NUMBER: [u64; 2] = [0x4edd_d492_1da5_d803, 0x0e7f_eeff_c0e0_238c];

/// Stands for the sound interface of a game's crate: takes one id, and leaves a mark.
fn activate(_: *mut GuestCtx, iid: u128, out: *mut u64) -> u32 {
    if iid != 0x11 {
        return NO_INTERFACE;
    }
    // SAFETY: the test's variable.
    unsafe { out.write_unaligned(0x77) };
    0
}

struct List<'a> {
    g: &'a Game,
    /// Room for an id or a key.
    key: u64,
    out: u64,
    enumerator: u64,
}
impl List<'_> {
    fn call(&self, name: &str, args: &[u64]) -> u64 {
        let f = Windows.function("ole32.dll", name).expect(name);
        self.g
            .call_at(hn_abi::ImageLoader::address_of(&hn_image::Loader, &f), args)
    }
    fn id(&self, id: [u64; 2]) -> u64 {
        put(self.key, id[0]);
        put(self.key + 8, id[1]);
        self.key
    }
    fn get(&self, object: u64, slot: u64, args: &[u64]) -> u64 {
        put(self.out, 9);
        let all = [args, &[self.out]].concat();
        assert_eq!(self.g.method(object, slot, &all), 0, "method {slot}");
        assert_ne!(word(self.out), 9);
        word(self.out)
    }
    /// The answer, the kind of the value and the value.
    fn value(&self, store: u64, id: [u64; 2], number: u64) -> (u32, u64, u64) {
        self.id(id);
        put(self.key + 16, number);
        for n in 0..3 {
            put(self.out + 8 * n, u64::MAX);
        }
        let answer = self.g.method(store, 5, &[self.key, self.out]);
        (answer, word(self.out), word(self.out + 8))
    }
}
fn wide(at: u64) -> String {
    let units = (0..).map(|n| word(at + 2 * n) as u16);
    String::from_utf16(&units.take_while(|&u| u != 0).collect::<Vec<_>>()).expect("text")
}

fn list(work: impl FnOnce(List)) {
    static SWITCH: Once = Once::new();
    SWITCH.call_once(|| sound_devices::one_sound_device(activate).expect("once"));
    game(|g| {
        let mut list = List {
            g,
            key: g.call("calloc", &[4, 8]),
            out: g.call("calloc", &[4, 8]),
            enumerator: 0,
        };
        list.call("CoInitializeEx", &[0, 2]);
        let class = g.call("calloc", &[2, 8]);
        put(class, ENUMERATOR_CLASS[0]);
        put(class + 8, ENUMERATOR_CLASS[1]);
        let iid = list.id(ENUMERATOR);
        let made = list.call("CoCreateInstance", &[class, 0, 0x17, iid, list.out]);
        assert_eq!(made as u32, 0);
        list.enumerator = word(list.out);
        work(list);
    });
}

#[test]
fn there_is_one_device_to_play_on_and_none_to_record_with() {
    list(|l| {
        let device = l.get(l.enumerator, 4, &[0, 0]);
        assert_eq!(l.g.method(l.enumerator, 4, &[1, 0, l.out]), NOT_FOUND);
        assert_eq!(word(l.out), 0);
        // FMOD adds what is listed to the standard device, so the list itself stays empty.
        let others = l.get(l.enumerator, 3, &[2, 1]);
        put(l.out, 9);
        assert_eq!(l.g.method(others, 3, &[l.out]), 0);
        assert_eq!(word(l.out) as u32, 0);

        let state = l.get(device, 6, &[]) as u32;
        assert_eq!(state, 1, "DEVICE_STATE_ACTIVE");
        // Its text has the shape that FMOD reads at fixed places, is always the same, and finds the device again.
        let id = l.get(device, 5, &[]);
        let text = wide(id);
        assert_eq!(text.len(), 55);
        assert!(text.starts_with("{0.0.0.00000000}.{") && text.ends_with('}'));
        let digits: Vec<_> = text[18..54].split('-').map(str::len).collect();
        assert_eq!(digits, [8, 4, 4, 4, 12]);
        assert!(
            text[18..54]
                .chars()
                .all(|c| c == '-' || c.is_ascii_hexdigit())
        );
        let again = l.get(l.enumerator, 5, &[id]);
        assert_eq!(wide(l.get(again, 5, &[])), text);

        // The game's crate supplies the sound itself.
        let iid = l.id([0x11, 0]);
        assert_eq!(l.get(device, 3, &[iid, 0x17, 0]), 0x77);
        let iid = l.id([0x12, 0]);
        assert_eq!(l.g.method(device, 3, &[iid, 0x17, 0, l.out]), NO_INTERFACE);
        assert_eq!(word(l.out), 0);
    });
}

/// With the number Halo 2 makes Miles use DirectSound or nothing, and there is no DirectSound.
#[test]
fn the_device_has_names_but_its_number_is_refused() {
    list(|l| {
        let device = l.get(l.enumerator, 4, &[0, 0]);
        let store = l.get(device, 4, &[0]);
        for (key, name) in [(FRIENDLY, "Mac"), (INTERFACE_NAME, "Core Audio")] {
            let (answer, kind, text) = l.value(store, key, 2);
            assert_eq!((answer, kind as u16), (0, 31), "a wide text");
            assert_eq!(wide(text), name);
            l.call("PropVariantClear", &[l.out]);
        }
        for (key, number) in [(DEVICE_NUMBER, 4), (FRIENDLY, 14), ([1, 2], 2)] {
            assert_eq!(l.value(store, key, number), (NOT_FOUND, 0, 0));
        }
        assert_eq!(l.g.method(store, 2, &[]), 0, "nobody has it any more");
    });
}

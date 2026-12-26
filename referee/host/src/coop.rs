//! Offline couch party limits for the supported local game revision.
//! The startup path verifies the complete game image first. Changes affect only
//! this match and never write to the game installation. Player count rules are
//! adapted from WinterSquire's MIT-licensed Alpha Ring, see packaged notice.
use crate::options::Settings;
use windows::Win32::{
    Foundation::HMODULE,
    System::{
        Diagnostics::Debug::FlushInstructionCache,
        Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect},
        Threading::GetCurrentProcess,
    },
};
pub fn prepare(s: &Settings, module: HMODULE) {
    if !matches!(s.mode, 1 | 2) || s.seats <= 2 {
        return;
    }
    type Rule = (usize, &'static [u8], &'static [u8]);
    const LOCAL: &[u8] = &[0x31, 0xc0, 0xc3, 0x90];
    let rules: &[Rule] = match s.title.as_str() {
        "halo1" => &[(0x67492, &[0x75, 0x11], &[0xeb, 0x18])],
        "halo2" => &[
            (
                0x6a6c80,
                &[0x40, 0x53, 0x57, 0x41, 0x55, 0x48],
                &[0x31, 0xc0, 0xb0, 1, 0xc3, 0x90],
            ),
            (0x8940ca, &[2], &[4]),
            (0x894127, &[2], &[4]),
            (
                0x5153e,
                &[0x83, 0xf8, 2, 0x75, 4],
                &[0x83, 0xf8, 1, 0x74, 4],
            ),
        ],
        "halo3" => &[(0x11df8, &[0x33, 0xd2, 0xf6, 0x81], LOCAL)],
        "halo3odst" => &[(0x1258c, &[0x33, 0xd2, 0xf6, 0x81], LOCAL)],
        "haloreach" => &[
            (0x397354, &[0x40, 0x53, 0x48, 0x83], LOCAL),
            (0x394a2c, &[0x77], &[0xeb]),
        ],
        "halo4" => &[
            (0x56671c, &[0x48, 0x89, 0x5c, 0x24], LOCAL),
            (0x4e311b, &[0x77], &[0xeb]),
            (0x3f5d7, &[0x0f, 0x85, 0x82, 0, 0, 0], &[0x90; 6]),
        ],
        _ => return,
    };
    // SAFETY: supported game image, no match thread started, full list of
    // expected bytes checked before changing any of this instance's rules.
    unsafe {
        for &(slot, expected, change) in rules {
            let at = module.0.cast::<u8>().add(slot);
            if expected.len() != change.len()
                || std::slice::from_raw_parts(at, expected.len()) != expected
            {
                fail!(43, "Local co-op version mismatch");
            }
        }
        for &(slot, _, change) in rules {
            let at = module.0.cast::<u8>().add(slot);
            let mut was = PAGE_PROTECTION_FLAGS::default();
            let mut after = PAGE_PROTECTION_FLAGS::default();
            if VirtualProtect(at.cast(), change.len(), PAGE_READWRITE, &mut was).is_err() {
                fail!(44, "Cannot set local co-op rules")
            }
            change.as_ptr().copy_to_nonoverlapping(at, change.len());
            if VirtualProtect(at.cast(), change.len(), was, &mut after).is_err()
                || FlushInstructionCache(GetCurrentProcess(), Some(at.cast()), change.len())
                    .is_err()
            {
                fail!(44, "Cannot finish local co-op setup")
            }
        }
    }
    note!("Local group enabled for {}-player co-op", s.seats);
}

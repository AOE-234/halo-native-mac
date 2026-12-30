//! The campaign takes more than two players on one machine only if the function at [`PLACE`] answers 0. After WinterSquire's
//! Alpha Ring (MIT). The converter builds that answer in beside the function itself, and `hn-coop` says which one runs:
//! its `rules.txt` reads the two values below, because Halo 3's own numbers stay in this crate.

/// Offset of the function in `halo3.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x11df8;
pub const STARTS_WITH: [u8; 4] = [0x33, 0xd2, 0xf6, 0x81];

/// Going on from a saved game together: the jump behind "is this more than one player?", over the loading of the saved
/// game. A match of several players that begins at a saved game does not take it (`goes-on` in the same `rules.txt`).
pub const SAVED_PLACE: u32 = 0x12_eb00;
pub const SAVED_STARTS_WITH: [u8; 2] = [0x75, 0x31];

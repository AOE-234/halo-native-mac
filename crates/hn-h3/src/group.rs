//! The campaign takes more than two players on one machine only if the function at [`PLACE`] answers 0. After WinterSquire's
//! Alpha Ring (MIT). The converter builds that answer in beside the function itself, and `hn-coop` says which one runs:
//! its `rules.txt` reads the two values below, because Halo 3's own numbers stay in this crate.

/// Offset of the function in `halo3.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x11df8;
pub const STARTS_WITH: [u8; 4] = [0x33, 0xd2, 0xf6, 0x81];

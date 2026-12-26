//! Copies from a plain texture into a compressed one, which `hn-d3d11` does not have.
//!
//! Since Direct3D 10.1, `CopyResource` also goes between a texture whose pixels are as large as a compressed 4 x 4 block
//! and a compressed texture four times as wide and high. Groundhog compresses the lighting of a map that was built in the
//! editor that way (`forge_compressed_lightmap`), once while the match loads. Here the pixels go through game memory: that
//! waits for the GPU, which does not matter while loading.
//!
//! Both engines copy whole textures many times in each picture, and only one copy in a match is of this kind. So the
//! textures that could be part of one are remembered when they are made ([`Known`]), and no other copy has to ask what it
//! copies.
use crate::depth_views::{BIND, FORMAT, Texture};
use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
};

const LEVELS: usize = 2;
const SLICES: usize = 3;
const USAGE: usize = 7;
const CPU: usize = 9;
const MISC: usize = 10;

/// Bytes of a pixel of the plain formats that the rule names.
fn pixel(format: u32) -> Option<u32> {
    match format {
        1..=4 => Some(16),
        9..=18 => Some(8),
        _ => None,
    }
}
/// Bytes of a 4 x 4 block.
fn block(format: u32) -> Option<u32> {
    match format {
        70..=72 | 79..=81 => Some(8),
        73..=78 | 82..=84 | 94..=99 => Some(16),
        _ => None,
    }
}

/// How many parts to copy, if it is such a copy.
pub fn parts(to: &Texture, from: &Texture) -> Option<u32> {
    let sizes = (block(to[FORMAT])?, pixel(from[FORMAT])?);
    let fits = (0..2).all(|i| to[i].div_ceil(4) == from[i]);
    (sizes.0 == sizes.1 && fits && to[LEVELS..=SLICES] == from[LEVELS..=SLICES])
        .then(|| to[LEVELS] * to[SLICES])
}

/// Whether a texture of this format can be one of the two.
pub fn may_take_part(format: u32) -> bool {
    pixel(format).or(block(format)).is_some()
}

/// Addresses only, which are already different enough: their low bits are zero, so the high ones of a product decide.
#[derive(Default)]
pub struct ByAddress(u64);
impl Hasher for ByAddress {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only addresses")
    }
    fn write_u64(&mut self, address: u64) {
        self.0 = (address >> 4)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(32);
    }
}

/// The flat textures that [`may_take_part`], by address. Nobody says when one is gone, so another object may have the
/// address of one here: an answer of `Some` has to be looked at again. `None` is always right, because each texture made at
/// an address takes the place of the one before.
pub struct Known(HashMap<u64, Texture, BuildHasherDefault<ByAddress>>);
impl Known {
    pub const fn new() -> Self {
        Self(HashMap::with_hasher(BuildHasherDefault::new()))
    }
    /// A texture was made at this address. `None`: one that cannot take part.
    pub fn made(&mut self, address: u64, texture: Option<Texture>) {
        match texture {
            Some(texture) => self.0.insert(address, texture),
            None => self.0.remove(&address),
        };
    }
    /// [`parts`] of a copy between two addresses, if they still are what they were.
    pub fn parts(&self, to: u64, from: u64) -> Option<u32> {
        let to = self.0.get(&to)?;
        block(to[FORMAT])?;
        parts(to, self.0.get(&from)?)
    }
}

/// A texture like `from` that the processor can read.
pub fn readable(from: &Texture) -> Texture {
    const STAGING: u32 = 3;
    const CPU_ACCESS_READ: u32 = 0x2_0000;
    let mut t = *from;
    (t[USAGE], t[BIND], t[CPU], t[MISC]) = (STAGING, 0, CPU_ACCESS_READ, 0);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_pair_is_worth_a_look() {
        let t = |w, h, format| [w, h, 1, 1, format, 1, 0, 0, 0x28, 0, 0];
        let mut known = Known::new();
        assert_eq!(known.parts(0x1000, 0x2000), None);
        known.made(0x1000, Some(t(1024, 512, 98)));
        assert_eq!(known.parts(0x1000, 0x2000), None);
        known.made(0x2000, Some(t(256, 128, 3)));
        assert_eq!(known.parts(0x1000, 0x2000), Some(1));
        for (to, from) in [(0x2000, 0x1000), (0x1000, 0x1000), (0, 0x2000), (0x1000, 0)] {
            assert_eq!(known.parts(to, from), None);
        }
        // Another texture at the same address.
        known.made(0x2000, Some(t(1024, 512, 98)));
        assert_eq!(known.parts(0x1000, 0x2000), None);
        known.made(0x2000, Some(t(256, 128, 3)));
        known.made(0x1000, None);
        assert_eq!(known.parts(0x1000, 0x2000), None);
        // What the engines draw into and copy in each picture is not among them, apart from 8-byte colors.
        assert!(
            [28, 87, 24, 26, 39, 19, 44, 34]
                .iter()
                .all(|&f| !may_take_part(f))
        );
        assert!([2, 3, 10, 11, 71, 77, 98].iter().all(|&f| may_take_part(f)));
    }

    #[test]
    fn only_blocks_of_the_same_size_and_number() {
        let t = |w, h, levels, format| [w, h, levels, 1, format, 1, 0, 0, 0x28, 0, 0];
        assert_eq!(parts(&t(1024, 512, 1, 98), &t(256, 128, 1, 3)), Some(1));
        assert_eq!(parts(&t(1022, 510, 2, 71), &t(256, 128, 2, 11)), Some(2));
        for (to, from) in [
            (t(1024, 512, 1, 98), t(256, 128, 1, 11)),
            (t(1024, 512, 1, 98), t(512, 128, 1, 3)),
            (t(1024, 512, 2, 98), t(256, 128, 1, 3)),
            (t(256, 128, 1, 28), t(256, 128, 1, 28)),
        ] {
            assert_eq!(parts(&to, &from), None);
        }
        assert_eq!(
            readable(&t(4, 4, 1, 3)),
            [4, 4, 1, 1, 3, 1, 0, 3, 0, 0x2_0000, 0]
        );
    }
}

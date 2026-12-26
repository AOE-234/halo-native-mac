//! The tag data of one map file of version 13 as Halo 4 and Groundhog lay it out: Halo 3's container with its fields 8
//! bytes lower, and pointers that count from a place that depends on the size of the tag section.
use crate::Result;
use std::collections::BTreeMap;

/// A place in the tag section, as an offset from its start.
pub type At = usize;
/// Index of a tag in its map.
pub type TagId = usize;

pub struct Tag {
    /// Four letters, the right way round.
    pub kind: [u8; 4],
    pub at: At,
    pub name: String,
}

/// A list inside a tag: how many elements, and where the first is.
#[derive(Clone, Copy)]
pub struct Block {
    pub count: usize,
    pub first: At,
}

impl Block {
    pub fn each(self, size: usize) -> impl Iterator<Item = At> {
        (0..self.count).map(move |i| self.first + i * size)
    }
    pub fn at(self, index: usize, size: usize) -> Option<At> {
        (index < self.count).then(|| self.first + index * size)
    }
}

pub struct Map<'a> {
    data: &'a [u8],
    pub tags: BTreeMap<TagId, Tag>,
}

pub fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    let four = data.get(at..).and_then(|b| b.first_chunk::<4>());
    four.map(|b| u32::from_le_bytes(*b))
        .ok_or_else(|| format!("{at:#x} is outside the data"))
}
pub fn u64_at(data: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from(u32_at(data, at)?) | u64::from(u32_at(data, at + 4)?) << 32)
}

/// What a shortened pointer has to be multiplied by 4 and added to, less the section's own address (which the caller's
/// offsets do not have): the section ends at this address of the engine's.
const POINTERS_FROM: u64 = 0x1_8000_0000;

impl<'a> Map<'a> {
    /// None: a file of shared data without tags of its own (`shared.map`, `campaign.map`).
    pub fn read(file: &'a [u8]) -> Result<Option<Self>> {
        // An address plus its section's mask, cut to 32 bits, is a place in the file.
        let place = |address: u32, section: usize| -> Result<usize> {
            Ok(address.wrapping_add(u32_at(file, 0x4c4 + 4 * section)?) as usize)
        };
        let (address, size) = (u32_at(file, 0x4e4)?, u32_at(file, 0x4e8)? as usize);
        if size == 0 {
            return Ok(None);
        }
        let start = place(address, 2)?;
        let data = file
            .get(start..start.saturating_add(size))
            .ok_or("the tag section is outside the file")?;
        let base = u64_at(file, 0x2d8)?;
        let full = |address: u64| -> Result<At> {
            let at = address
                .checked_sub(base)
                .map(|a| a as usize)
                .filter(|&a| a < data.len());
            at.ok_or_else(|| format!("address {address:#x} is outside the tag data"))
        };
        let index = full(u64_at(file, 0x2e0)?)?;
        let kinds = Block {
            count: u32_at(data, index)? as usize,
            first: full(u64_at(data, index + 8)?)?,
        };
        let list = Block {
            count: u32_at(data, index + 16)? as usize,
            first: full(u64_at(data, index + 24)?)?,
        };
        let (names, starts) = (
            place(u32_at(file, 0x24)?, 0)?,
            place(u32_at(file, 0x2c)?, 0)?,
        );
        let mut map = Self {
            data,
            tags: BTreeMap::new(),
        };
        for (id, at) in list.each(8).enumerate() {
            let (kind, pointer) = (map.u32(at)? as u16, map.u32(at + 4)?);
            if kind == 0xffff || pointer == 0 {
                continue;
            }
            let kind = kinds
                .at(kind.into(), 16)
                .ok_or("a tag has an unknown kind number")?;
            let mut kind = map.u32(kind)?.to_le_bytes();
            kind.reverse();
            let text = file
                .get(names + u32_at(file, starts + 4 * id)? as usize..)
                .unwrap_or_default();
            let text = text.split(|&b| b == 0).next().unwrap_or_default();
            let name = String::from_utf8_lossy(text).into_owned();
            map.tags.insert(
                id,
                Tag {
                    kind,
                    at: map.follow(pointer)?,
                    name,
                },
            );
        }
        Ok(Some(map))
    }

    fn follow(&self, pointer: u32) -> Result<At> {
        let at = ((u64::from(pointer) << 2) + self.data.len() as u64).checked_sub(POINTERS_FROM);
        at.map(|a| a as usize)
            .filter(|&a| a < self.data.len())
            .ok_or_else(|| format!("pointer {pointer:#x} is outside the tag data"))
    }

    pub fn u8(&self, at: At) -> Result<u8> {
        self.data
            .get(at)
            .copied()
            .ok_or_else(|| format!("{at:#x} is outside the tag data"))
    }
    pub fn u32(&self, at: At) -> Result<u32> {
        u32_at(self.data, at)
    }
    pub fn i32(&self, at: At) -> Result<i32> {
        Ok(self.u32(at)?.cast_signed())
    }
    pub fn block(&self, at: At) -> Result<Block> {
        let count = self.u32(at)? as usize;
        let first = if count == 0 {
            0
        } else {
            self.follow(self.u32(at + 4)?)?
        };
        Ok(Block { count, first })
    }
    /// The bytes that a size and a pointer to them give.
    pub fn bytes(&self, size: At, pointer: At) -> Result<&'a [u8]> {
        let size = self.u32(size)? as usize;
        if size == 0 {
            return Ok(&[]);
        }
        let at = self.follow(self.u32(pointer)?)?;
        self.data
            .get(at..at.saturating_add(size))
            .ok_or_else(|| format!("{size} bytes at {at:#x} end outside"))
    }
    /// The tag that a reference names, if any.
    pub fn reference(&self, at: At) -> Result<Option<TagId>> {
        let id = self.u32(at + 12)?;
        Ok((id != u32::MAX).then_some((id & 0xffff) as TagId))
    }
    pub fn tag(&self, id: TagId) -> Result<&Tag> {
        self.tags
            .get(&id)
            .ok_or_else(|| format!("tag {id} is not in the map"))
    }
    pub fn of_kind(&self, kind: &[u8; 4]) -> impl Iterator<Item = (TagId, &Tag)> {
        self.tags
            .iter()
            .filter(move |(_, t)| t.kind == *kind)
            .map(|(&id, t)| (id, t))
    }
}

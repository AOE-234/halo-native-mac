//! Reads the tag data of one Halo 3 `.map` file (version 13, MCC). Read-only: only the header, the tag names and the
//! tag section are loaded, never textures or sound.
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub type Result<T> = std::result::Result<T, String>;

/// A tag's kind: four letters, stored backwards in the file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Kind(pub [u8; 4]);

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .try_for_each(|&b| write!(f, "{}", char::from(b)))
    }
}
impl fmt::Debug for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'{self}'")
    }
}

/// A place in the tag section, as an offset from its start.
pub type At = usize;

/// Index of a tag in its map.
pub type TagId = usize;

#[derive(Debug)]
pub struct Tag {
    pub kind: Kind,
    pub salt: u16,
    pub at: At,
    pub name: String,
}

/// A list inside a tag: how many elements, and where the first is.
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub count: usize,
    pub first: At,
}

impl Block {
    /// Where each element starts, given their size. A place too far for any file stays too far: reading there is an error.
    pub fn each(self, size: usize) -> impl Iterator<Item = At> {
        (0..self.count).map(move |i| self.first.saturating_add(i.saturating_mul(size)))
    }
}

pub struct Map {
    pub name: String,
    data: Vec<u8>,
    base: u64,
    /// None: an empty slot in the file's tag list.
    pub tags: Vec<Option<Tag>>,
}

fn le<const N: usize>(bytes: &[u8], at: usize, what: &str) -> Result<[u8; N]> {
    bytes
        .get(at..)
        .and_then(|b| b.first_chunk::<N>())
        .copied()
        .ok_or_else(|| format!("{what}: {at:#x} is outside its data"))
}

impl Map {
    pub fn open(path: &Path) -> Result<Self> {
        let name = path
            .file_stem()
            .ok_or("no file name")?
            .to_string_lossy()
            .into_owned();
        File::open(path)
            .map_err(|e| e.to_string())
            .and_then(|file| Self::read(file, &name))
            .map_err(|e| format!("{name}: {e}"))
    }

    fn read(mut file: impl Read + Seek, name: &str) -> Result<Self> {
        const HEADER: usize = 0x4fc;
        let whole = file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        let mut load = |at: u64, size: usize| -> Result<Vec<u8>> {
            if at.saturating_add(size as u64) > whole {
                return Err("the file is cut short".into());
            }
            let mut bytes = vec![0; size];
            file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
            file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
            Ok(bytes)
        };
        let header = load(0, HEADER)?;
        let u32_at = |at| -> Result<u32> { Ok(u32::from_le_bytes(le(&header, at, "the header")?)) };
        let u64_at = |at| -> Result<u64> { Ok(u64::from_le_bytes(le(&header, at, "the header")?)) };
        if &header[..4] != b"daeh" || u32_at(4)? != 13 {
            return Err("not a Halo 3 map of version 13".into());
        }
        // An address plus its section's mask, cut to 32 bits, is a place in the file.
        let place = |address: u32, section: usize| -> Result<u64> {
            Ok(u64::from(
                address.wrapping_add(u32_at(0x4cc + 4 * section)?),
            ))
        };
        let (names_buffer, names_index) = (u32_at(0x24)?, u32_at(0x2c)?);
        let (tags_address, tags_size) = (u32_at(0x4ec)?, u32_at(0x4f0)? as usize);
        let mut map = Self {
            name: name.into(),
            data: load(place(tags_address, 2)?, tags_size)?,
            base: u64_at(0x2e0)?,
            tags: Vec::new(),
        };

        let index = map.address(u64_at(0x2e8)?)?;
        let kinds = Block {
            count: map.u32(index)? as usize,
            first: map.address(map.u64(index + 8)?)?,
        };
        let tags = Block {
            count: map.u32(index + 16)? as usize,
            first: map.address(map.u64(index + 24)?)?,
        };
        let kinds = kinds
            .each(16)
            .map(|at| {
                let mut kind: [u8; 4] = le(&map.data, at, "a kind")?;
                kind.reverse();
                Ok(Kind(kind))
            })
            .collect::<Result<Vec<_>>>()?;
        let starts = load(place(names_index, 0)?, tags.count.saturating_mul(4))?;
        let names_size = u32_at(0x28)? as usize;
        let text = load(place(names_buffer, 0)?, names_size)?;
        let mut list = Vec::with_capacity(tags.count);
        for (i, at) in tags.each(8).enumerate() {
            let (kind, pointer) = (map.u16(at)?, map.u32(at + 4)?);
            if kind == 0xffff || pointer == 0 {
                list.push(None);
                continue;
            }
            let start = i32::from_le_bytes(le(&starts, 4 * i, "tag names")?);
            let name = usize::try_from(start)
                .ok()
                .and_then(|s| text.get(s..))
                .and_then(|t| t.split(|&b| b == 0).next())
                .map(|t| String::from_utf8_lossy(t).into_owned());
            list.push(Some(Tag {
                kind: *kinds
                    .get(usize::from(kind))
                    .ok_or("a tag has an unknown kind number")?,
                salt: map.u16(at + 2)?,
                at: map.follow(pointer)?,
                name: name.unwrap_or_else(|| format!("(tag {i} has no name)")),
            }));
        }
        map.tags = list;
        Ok(map)
    }

    fn address(&self, address: u64) -> Result<At> {
        address
            .checked_sub(self.base)
            .map(|a| a as usize)
            .filter(|&a| a < self.data.len())
            .ok_or_else(|| format!("address {address:#x} is outside the tag data"))
    }

    /// Pointers inside tags are a quarter of the address.
    fn follow(&self, pointer: u32) -> Result<At> {
        self.address(u64::from(pointer) << 2)
    }

    pub fn u8(&self, at: At) -> Result<u8> {
        Ok(le::<1>(&self.data, at, "tag data")?[0])
    }
    pub fn u16(&self, at: At) -> Result<u16> {
        Ok(u16::from_le_bytes(le(&self.data, at, "tag data")?))
    }
    pub fn u32(&self, at: At) -> Result<u32> {
        Ok(u32::from_le_bytes(le(&self.data, at, "tag data")?))
    }
    pub fn i32(&self, at: At) -> Result<i32> {
        Ok(i32::from_le_bytes(le(&self.data, at, "tag data")?))
    }
    fn u64(&self, at: At) -> Result<u64> {
        Ok(u64::from_le_bytes(le(&self.data, at, "tag data")?))
    }

    /// Do these words stand anywhere in the tags? The names a map's scripts call are kept as text.
    pub fn mentions(&self, words: &str) -> bool {
        let words = words.as_bytes();
        self.data.windows(words.len()).any(|w| w == words)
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

    /// `size` bytes behind the pointer at `at`.
    pub fn bytes(&self, at: At, size: usize) -> Result<&[u8]> {
        let start = self.follow(self.u32(at)?)?;
        start
            .checked_add(size)
            .and_then(|end| self.data.get(start..end))
            .ok_or_else(|| "data runs past the end of the tag section".into())
    }

    /// The tag a 16-byte reference names. None: the reference is empty.
    pub fn reference(&self, at: At) -> Result<Option<TagId>> {
        let datum = self.u32(at + 12)?;
        if datum == u32::MAX {
            return Ok(None);
        }
        let id = (datum & 0xffff) as usize;
        let tag = self.tag(id)?;
        let mut kind: [u8; 4] = le(&self.data, at, "a reference")?;
        kind.reverse();
        if kind != tag.kind.0 || u32::from(tag.salt) != datum >> 16 {
            return Err(format!(
                "a reference to a {} names tag {id}, which is a {}",
                Kind(kind),
                tag.kind
            ));
        }
        Ok(Some(id))
    }

    pub fn tag(&self, id: TagId) -> Result<&Tag> {
        self.tags
            .get(id)
            .and_then(Option::as_ref)
            .ok_or_else(|| format!("there is no tag {id}"))
    }

    pub fn of_kind(&self, kind: &[u8; 4]) -> impl Iterator<Item = (TagId, &Tag)> {
        let kind = Kind(*kind);
        self.tags
            .iter()
            .enumerate()
            .filter_map(|(i, t)| Some((i, t.as_ref()?)))
            .filter(move |(_, t)| t.kind == kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// The smallest map: one kind, one tag named "a", whose data is a list of two numbers.
    fn small() -> Vec<u8> {
        const BASE: u64 = 0x4000_0000;
        let mut file = vec![0; 0x700];
        let mut put = |at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, b"daeh");
        put(4, &13u32.to_le_bytes());
        put(0x24, &0x500u32.to_le_bytes()); // names
        put(0x28, &2u32.to_le_bytes());
        put(0x2c, &0x510u32.to_le_bytes());
        put(0x2e0, &BASE.to_le_bytes());
        put(0x2e8, &BASE.to_le_bytes()); // the tag index is first
        put(0x4ec, &0x600u32.to_le_bytes());
        put(0x4f0, &0x100u32.to_le_bytes());
        put(0x500, b"a");
        put(0x600, &1u32.to_le_bytes());
        put(0x608, &(BASE + 0x20).to_le_bytes());
        put(0x610, &1u32.to_le_bytes());
        put(0x618, &(BASE + 0x30).to_le_bytes());
        put(0x620, b"hsmr");
        put(0x632, &7u16.to_le_bytes());
        put(0x634, &(((BASE + 0x40) >> 2) as u32).to_le_bytes());
        put(0x640, &2u32.to_le_bytes());
        put(0x644, &(((BASE + 0x50) >> 2) as u32).to_le_bytes());
        put(0x650, &[5, 0, 0, 0, 6]);
        file
    }

    #[test]
    fn reads_a_small_map() {
        let map = Map::read(Cursor::new(small()), "small").unwrap();
        let (id, tag) = map.of_kind(b"rmsh").next().unwrap();
        assert_eq!((id, tag.salt, tag.name.as_str()), (0, 7, "a"));
        let numbers: Vec<_> = map.block(tag.at).unwrap().each(4).collect();
        assert_eq!(numbers.len(), 2);
        assert_eq!(map.u32(numbers[1]), Ok(6));
        assert!(map.u32(0xfe).is_err() && map.tag(1).is_err());
        assert!(map.bytes(tag.at + 4, usize::MAX).is_err());
        let far = Block {
            count: 3,
            first: usize::MAX - 1,
        };
        assert!(far.each(usize::MAX).all(|at| map.u32(at).is_err()));
    }

    #[test]
    fn a_damaged_map_is_an_error_not_a_crash() {
        let good = small();
        assert!(Map::read(Cursor::new(&good[..0x400]), "short").is_err());
        assert!(Map::read(Cursor::new(&good[..0x650]), "short").is_err());
        for (at, byte) in [
            (0, b'x'),
            (4, 12),
            (0x2eb, 0xff),
            (0x4f3, 0xff),
            (0x61b, 0xff),
        ] {
            let mut bad = good.clone();
            bad[at] = byte;
            assert!(Map::read(Cursor::new(bad), "bad").is_err(), "{at:#x}");
        }
    }
}

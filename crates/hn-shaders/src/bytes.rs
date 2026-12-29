//! Reading and writing little-endian files without ever running past the end.
use crate::{Res, sha256::Digest};

pub(crate) fn u32_at(b: &[u8], at: usize) -> Res<u32> {
    let end = at.checked_add(4);
    end.and_then(|end| b.get(at..end))
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("the data ends before byte {at}"))
}

pub(crate) fn u16_at(b: &[u8], at: usize) -> Res<u16> {
    let end = at.checked_add(2);
    end.and_then(|end| b.get(at..end))
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| format!("the data ends before byte {at}"))
}

/// A zero-ended text at `at`. Compilers write plain ASCII here; anything else stays readable, not exact.
pub(crate) fn text_at(b: &[u8], at: usize) -> Res<String> {
    let rest = b.get(at..).ok_or("a text starts past the end")?;
    let end = rest
        .iter()
        .position(|c| *c == 0)
        .ok_or("a text has no end")?;
    Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
}

#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes());
    }
    pub fn flag(&mut self, v: bool) {
        self.u8(v.into());
    }
    pub fn raw(&mut self, v: &[u8]) {
        self.0.extend(v);
    }
    /// Length, then the bytes.
    pub fn bytes(&mut self, v: &[u8]) {
        self.len(v.len());
        self.raw(v);
    }
    pub fn text(&mut self, v: &str) {
        self.bytes(v.as_bytes());
    }
    /// How many of something follow.
    ///
    /// # Panics
    /// Above four billion.
    pub fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).expect("fewer than four billion"));
    }
}

pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(rest: &'a [u8]) -> Self {
        Self { rest }
    }
    pub fn raw(&mut self, n: usize) -> Res<&'a [u8]> {
        let (head, rest) = self
            .rest
            .split_at_checked(n)
            .ok_or("the file ends too early")?;
        self.rest = rest;
        Ok(head)
    }
    fn array<const N: usize>(&mut self) -> Res<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.raw(N)?);
        Ok(out)
    }
    pub fn u8(&mut self) -> Res<u8> {
        self.array::<1>().map(|b| b[0])
    }
    pub fn u32(&mut self) -> Res<u32> {
        self.array().map(u32::from_le_bytes)
    }
    pub fn u64(&mut self) -> Res<u64> {
        self.array().map(u64::from_le_bytes)
    }
    pub fn flag(&mut self) -> Res<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            n => Err(format!("{n} is neither yes nor no")),
        }
    }
    pub fn digest(&mut self) -> Res<Digest> {
        self.array().map(Digest)
    }
    pub fn id(&mut self) -> Res<[u8; 16]> {
        self.array()
    }
    pub fn bytes(&mut self) -> Res<&'a [u8]> {
        let n = self.u32()? as usize;
        self.raw(n)
    }
    pub fn text(&mut self) -> Res<String> {
        String::from_utf8(self.bytes()?.to_vec()).map_err(|e| e.to_string())
    }
    /// A counted list. The count cannot make it ask for memory the file could not fill.
    pub fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Res<T>) -> Res<Vec<T>> {
        let n = self.u32()? as usize;
        if n > self.rest.len() {
            return Err(format!("a list of {n} things in {} bytes", self.rest.len()));
        }
        (0..n).map(|_| one(self)).collect()
    }
    /// How many bytes are not read yet.
    pub fn left(&self) -> usize {
        self.rest.len()
    }
    pub fn end(&self) -> Res<()> {
        match self.rest.len() {
            0 => Ok(()),
            n => Err(format!("{n} bytes too many")),
        }
    }
}

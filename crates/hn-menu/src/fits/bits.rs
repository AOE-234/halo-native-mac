//! Reading what the games' files hold: numbers at any bit, packed tables and texts.
pub(super) fn word_at(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(word.try_into().ok()?))
}

/// Numbers of any width, the highest bit first, from any place.
#[derive(Clone, Copy)]
pub(super) struct Bits<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) at: usize,
}
impl Bits<'_> {
    pub(super) fn end(&self) -> usize {
        self.bytes.len() * 8
    }
    pub(super) fn peek(&self, at: usize, count: usize) -> Option<u32> {
        if count > 32 || at.checked_add(count)? > self.end() {
            return None;
        }
        let rest = &self.bytes[at / 8..];
        let wide = match rest.first_chunk() {
            Some(eight) => u64::from_be_bytes(*eight),
            None => {
                let mut eight = [0; 8];
                eight[..rest.len()].copy_from_slice(rest);
                u64::from_be_bytes(eight)
            }
        };
        let shifted = wide << (at % 8);
        Some(if count == 0 {
            0
        } else {
            (shifted >> (64 - count)) as u32
        })
    }
    pub(super) fn take(&mut self, count: usize) -> Option<u32> {
        let value = self.peek(self.at, count)?;
        self.at += count;
        Some(value)
    }
    pub(super) fn flag(&mut self) -> Option<bool> {
        Some(self.take(1)? != 0)
    }
    pub(super) fn skip(&mut self, count: usize) -> Option<()> {
        self.at = self.at.checked_add(count).filter(|&at| at <= self.end())?;
        Some(())
    }
    pub(super) fn signed(&mut self, count: usize) -> Option<i32> {
        let shift = 32 - count as u32;
        Some((self.take(count)? << shift) as i32 >> shift)
    }
    /// A number that may be missing: a set bit says so.
    pub(super) fn maybe(&mut self, count: usize) -> Option<Option<u32>> {
        Some(if self.flag()? {
            None
        } else {
            Some(self.take(count)?)
        })
    }
    pub(super) fn bytes(&self, at: usize, count: usize) -> Option<Vec<u8>> {
        (0..count)
            .map(|i| Some(self.peek(at + 8 * i, 8)? as u8))
            .collect()
    }
    /// The first place from `from` on where these bytes stand, at any bit.
    pub(super) fn find(&self, bytes: &[u8], from: usize) -> Option<usize> {
        let head = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?);
        let last = self.end().checked_sub(bytes.len() * 8)?;
        (from..=last).find(|&at| {
            self.peek(at, 32) == Some(head)
                && (4..bytes.len()).all(|i| self.peek(at + 8 * i, 8) == Some(bytes[i].into()))
        })
    }
}

#[link(name = "z")]
unsafe extern "C" {
    // macOS' own zlib.
    pub(super) fn uncompress(to: *mut u8, room: *mut u64, from: *const u8, len: u64) -> i32;
}
/// Unpacks into exactly `size` bytes, or not at all. The first four bytes repeat the size.
pub(super) fn unpacked(packed: &[u8], size: usize) -> Option<Vec<u8>> {
    let packed = packed.get(4..)?;
    let (mut out, mut room) = (vec![0; size], size as u64);
    // SAFETY: valid pointers with the lengths given; zlib writes no more than `room`.
    let done = unsafe {
        uncompress(
            out.as_mut_ptr(),
            &mut room,
            packed.as_ptr(),
            packed.len() as u64,
        )
    };
    (done == 0 && room == size as u64).then_some(out)
}
pub(super) fn text(texts: &[u8], at: usize) -> Option<String> {
    let rest = texts.get(at..)?;
    let end = rest.iter().position(|&b| b == 0)?;
    String::from_utf8(rest[..end].to_vec()).ok()
}

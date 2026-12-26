//! SHA-256 from macOS's own CommonCrypto (part of libSystem, nothing to link).
//!
//! Metal can crash on a damaged archive instead of reporting it (work/reports/05), so nothing is opened before its
//! checksum was confirmed. [`read_confirmed`] and [`confirm_file`] are the only ways the runtime crates get at one.
use crate::Res;
use std::{ffi::c_void, fmt, fs::File, io::Read, path::Path};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Digest(pub [u8; 32]);

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}
impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl Digest {
    /// Reads 64 hex digits.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.as_bytes();
        let digit = |b: u8| char::from(b).to_digit(16).map(|d| d as u8);
        let mut out = [0; 32];
        if text.len() != 64 {
            return None;
        }
        for (o, pair) in out.iter_mut().zip(text.as_chunks::<2>().0) {
            *o = digit(pair[0])? << 4 | digit(pair[1])?;
        }
        Some(Self(out))
    }
}

/// `CC_SHA256_CTX` (CommonDigest.h): 2 + 8 + 16 words of 4 bytes.
#[repr(C)]
struct Context([u32; 26]);

unsafe extern "C" {
    fn CC_SHA256_Init(c: *mut Context) -> i32;
    fn CC_SHA256_Update(c: *mut Context, data: *const c_void, len: u32) -> i32;
    fn CC_SHA256_Final(md: *mut u8, c: *mut Context) -> i32;
}

/// Piece by piece, for files of any size.
pub struct Hasher(Context);

impl Default for Hasher {
    fn default() -> Self {
        let mut c = Context([0; 26]);
        // SAFETY: `c` is a context, and Init fills it.
        unsafe { CC_SHA256_Init(&mut c) };
        Self(c)
    }
}
impl Hasher {
    pub fn update(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(1 << 30) {
            // SAFETY: the pointer and length are those of a live slice of at most 1 GB.
            unsafe { CC_SHA256_Update(&mut self.0, part.as_ptr().cast(), part.len() as u32) };
        }
    }
    pub fn finish(mut self) -> Digest {
        let mut md = [0; 32];
        // SAFETY: Final writes exactly 32 bytes.
        unsafe { CC_SHA256_Final(md.as_mut_ptr(), &mut self.0) };
        Digest(md)
    }
}

pub fn sha256(bytes: &[u8]) -> Digest {
    let mut h = Hasher::default();
    h.update(bytes);
    h.finish()
}

pub fn file(path: &Path) -> Res<Digest> {
    let named = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut f = File::open(path).map_err(named)?;
    let (mut h, mut part) = (Hasher::default(), vec![0; 1 << 20]);
    loop {
        match f.read(&mut part).map_err(named)? {
            0 => return Ok(h.finish()),
            n => h.update(&part[..n]),
        }
    }
}

fn refused(path: &Path, got: Digest, want: Digest) -> String {
    let path = path.display();
    format!("{path}: does not match its checksum, not opened (is {got}, should be {want})")
}

/// Stops with a sentence unless the file is byte for byte the one that `want` was made from.
pub fn confirm_file(path: &Path, want: Digest) -> Res<()> {
    let got = file(path)?;
    if got == want {
        Ok(())
    } else {
        Err(refused(path, got, want))
    }
}

/// The file's bytes, if they are the ones that `want` was made from.
pub fn read_confirmed(path: &Path, want: Digest) -> Res<Vec<u8>> {
    let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let got = sha256(&raw);
    if got == want {
        Ok(raw)
    } else {
        Err(refused(path, got, want))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_answers() {
        // FIPS 180-2, appendix B.1 and B.3, and the empty message.
        let hex = |b: &[u8]| sha256(b).to_string();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let none = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let million = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";
        assert_eq!(hex(b"abc"), abc);
        assert_eq!(hex(b""), none);
        assert_eq!(hex(&vec![b'a'; 1_000_000]), million);
        assert_eq!(Digest::parse(abc), Some(sha256(b"abc")));
        assert_eq!(Digest::parse(&abc[1..]), None);
        assert_eq!(Digest::parse(&"g".repeat(64)), None);
    }

    #[test]
    fn a_changed_file_is_refused() {
        let path = std::env::temp_dir().join(format!("hn-sha-{}", std::process::id()));
        std::fs::write(&path, b"archive").unwrap();
        let want = sha256(b"archive");
        assert_eq!(read_confirmed(&path, want).unwrap(), b"archive");
        confirm_file(&path, want).unwrap();
        std::fs::write(&path, b"archivf").unwrap();
        assert!(
            read_confirmed(&path, want)
                .unwrap_err()
                .contains("not opened")
        );
        assert!(
            confirm_file(&path, want)
                .unwrap_err()
                .contains("not opened")
        );
        std::fs::remove_file(&path).unwrap();
        assert!(confirm_file(&path, want).is_err());
    }
}

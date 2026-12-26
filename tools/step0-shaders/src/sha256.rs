//! SHA-256 from macOS's own CommonCrypto (part of libSystem, nothing to link).
//! Names captured files, and guards archives: Metal crashes on a damaged one,
//! so nothing opens an archive whose checksum was not confirmed first.
use crate::Res;
use std::ffi::c_void;

unsafe extern "C" {
    fn CC_SHA256(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
}

pub fn hex(bytes: &[u8]) -> String {
    let len = u32::try_from(bytes.len()).expect("under 4 GB");
    let mut md = [0u8; 32];
    // SAFETY: CC_SHA256 reads `len` bytes and writes exactly 32.
    unsafe { CC_SHA256(bytes.as_ptr().cast(), len, md.as_mut_ptr()) };
    md.iter().map(|b| format!("{b:02x}")).collect()
}

/// Write `FILE.sha256` beside a file that was just built.
pub fn seal(path: &str) -> Res<()> {
    let raw = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let side = format!("{path}.sha256");
    std::fs::write(&side, hex(&raw)).map_err(|e| format!("{side}: {e}"))
}

/// Stop unless a file is byte for byte what `seal` saw.
pub fn confirm(path: &str) -> Res<()> {
    let side = format!("{path}.sha256");
    let want = std::fs::read_to_string(&side).map_err(|e| format!("{side}: {e}"))?;
    let raw = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    if hex(&raw) != want.trim() {
        return Err(format!("{path}: does not match its checksum, not opened"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_answers() {
        // FIPS 180-2, appendix B.1, and the empty message
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let none = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(hex(b"abc"), abc);
        assert_eq!(hex(b""), none);
    }

    #[test]
    fn a_changed_file_is_refused() {
        let path = std::env::temp_dir().join(format!("h3-seal-{}", std::process::id()));
        let path = path.display().to_string();
        std::fs::write(&path, b"archive").expect("write");
        assert!(confirm(&path).is_err(), "no checksum yet");
        seal(&path).expect("seal");
        confirm(&path).expect("unchanged");
        std::fs::write(&path, b"archivf").expect("write");
        assert!(confirm(&path).expect_err("changed").contains("not opened"));
        for f in [path.clone(), format!("{path}.sha256")] {
            std::fs::remove_file(f).expect("clean up");
        }
    }
}

//! SHA-256 of a file, by macOS's own library.
use hn_abi::{HostError, HostResult};
use std::{fs::File, io::Read, path::Path};

/// Room for `CC_SHA256_CTX`, which has 104 bytes.
#[repr(C, align(8))]
struct Context([u8; 128]);

// CommonCrypto/CommonDigest.h, part of libSystem.
unsafe extern "C" {
    fn CC_SHA256_Init(context: *mut Context) -> i32;
    fn CC_SHA256_Update(context: *mut Context, data: *const u8, len: u32) -> i32;
    fn CC_SHA256_Final(digest: *mut u8, context: *mut Context) -> i32;
}

pub fn sha256_file(path: &Path) -> HostResult<[u8; 32]> {
    let failed = |e| HostError(format!("cannot read {} ({e})", path.display()));
    let mut file = File::open(path).map_err(failed)?;
    let mut context = Context([0; 128]);
    let mut digest = [0; 32];
    let mut block = vec![0; 1 << 20];
    // SAFETY: a context with enough room, started here, and slices with their own lengths.
    unsafe {
        CC_SHA256_Init(&mut context);
        loop {
            let n = file.read(&mut block).map_err(failed)?;
            if n == 0 {
                break;
            }
            CC_SHA256_Update(&mut context, block.as_ptr(), n as u32);
        }
        CC_SHA256_Final(digest.as_mut_ptr(), &mut context);
    }
    Ok(digest)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_answer() {
        let path = std::env::temp_dir().join(format!("hn-mcc-sha-{}", std::process::id()));
        std::fs::write(&path, "abc").unwrap();
        let digest = sha256_file(&path);
        std::fs::remove_file(&path).unwrap();
        // FIPS 180-2, B.1.
        assert_eq!(
            hex(&digest.unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(sha256_file(&path).is_err());
    }
}

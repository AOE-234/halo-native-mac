//! A file that is looked into where it lies: macOS brings in the parts that are read, and nothing is copied. The packages
//! have up to 500 MB of converted shaders for one game, and a match needs a few hundred of its 40,000 to 230,000 pipelines.
use crate::{Res, seen::Seen};
use hn_shaders::{
    package::{self, Package},
    sha256::Digest,
};
use std::{fs::File, ops::Deref, os::fd::AsRawFd, path::Path, ptr::NonNull};

pub(crate) enum Bytes {
    Mapped(NonNull<u8>, usize),
    Own(Vec<u8>),
}
// SAFETY: nobody writes to them, and the mapping belongs to this value alone.
unsafe impl Send for Bytes {}
// SAFETY: as above.
unsafe impl Sync for Bytes {}

impl Bytes {
    pub fn map(path: &Path) -> Res<Self> {
        let named = |e: std::io::Error| format!("{}: {e}", path.display());
        let file = File::open(path).map_err(named)?;
        let len = file.metadata().map_err(named)?.len() as usize;
        if len == 0 {
            return Ok(Self::Own(vec![]));
        }
        // SAFETY: a new mapping of an open file, only to read. It outlives the file's handle.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        match NonNull::new(at.cast::<u8>()).filter(|_| at != libc::MAP_FAILED) {
            Some(at) => Ok(Self::Mapped(at, len)),
            None => Err(named(std::io::Error::last_os_error())),
        }
    }
}
impl Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            // SAFETY: mapped to be read, as long as this lives.
            Self::Mapped(at, len) => unsafe { std::slice::from_raw_parts(at.as_ptr(), *len) },
            Self::Own(all) => all,
        }
    }
}
impl Drop for Bytes {
    fn drop(&mut self) {
        if let Self::Mapped(at, len) = self {
            // SAFETY: what `map` got, once.
            unsafe { libc::munmap(at.as_ptr().cast(), *len) };
        }
    }
}

/// A package whose every byte was confirmed, now or when it was read before, and that stays where it lies.
pub struct Sealed {
    pub(crate) file: Bytes,
    pub digest: Digest,
}

impl Sealed {
    /// Reads and checks it in full, unless `seen` knows it and it has not changed since.
    pub fn open(path: &Path, seen: &Seen) -> Res<Self> {
        let named = |e: String| format!("{}: {e}", path.display());
        let before = Seen::before(path);
        let file = Bytes::map(path)?;
        if let Some(known) = seen.sum(path)
            && package::head(&file).is_ok_and(|(sum, _)| sum == known)
        {
            let digest = known;
            return Ok(Self { file, digest });
        }
        let digest = Package::read(&file).map_err(named)?.digest;
        seen.note(path, before, digest);
        Ok(Self { file, digest })
    }

    /// All of it, for those who need every shader.
    pub fn read(&self) -> Res<Package> {
        Package::read(&self.file)
    }

    /// How many pipelines it has, and how many names they have together.
    pub fn count(&self) -> Res<(usize, usize)> {
        let (mut entries, mut names) = (0, 0);
        package::walk(
            &self.file,
            |_, _, _| (),
            |_, e| {
                entries += 1;
                names += e.names.len();
            },
        )?;
        Ok((entries, names))
    }
}

impl From<Package> for Sealed {
    fn from(package: Package) -> Self {
        Self {
            digest: package.digest,
            file: Bytes::Own(package.write()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_shaders::sha256::sha256;
    use std::fs;

    /// A match does not go through 500 MB that nobody has changed. Here the contents are wrong under a note that knows the
    /// file, and only who reads it in full notices.
    #[test]
    fn a_package_that_is_known_is_not_checked_again() {
        let path = std::env::temp_dir().join(format!("hn-sealed-{}", std::process::id()));
        let mut file = crate::archive::tests::package(&[20]).write();
        file.truncate(file.len() - 1);
        fs::write(&path, &file).unwrap();
        let seen = Seen::default();
        assert!(Sealed::open(&path, &seen).is_err());
        assert!(seen.sum(&path).is_none(), "a damaged file is never known");
        let (named, _) = package::head(&file).unwrap();
        seen.note(&path, Seen::before(&path), sha256(b"another"));
        assert!(
            Sealed::open(&path, &seen).is_err(),
            "known with another sum"
        );
        seen.note(&path, Seen::before(&path), named);
        assert_eq!(Sealed::open(&path, &seen).unwrap().digest, named);
        fs::write(&path, b"").unwrap();
        assert!(Sealed::open(&path, &seen).is_err(), "an empty file");
        fs::remove_file(&path).unwrap();
    }
}

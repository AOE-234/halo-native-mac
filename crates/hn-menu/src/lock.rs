//! Files whose names may be taken by a link already.
//!
//! A lock only says whose turn it is. macOS frees such a lock by itself when the program that has it is gone, however
//! it ended, so nobody is ever locked out by a crash. A program that was started by the one with the lock does not have it.
use std::{fs::File, io, os::unix::fs::OpenOptionsExt, path::Path};

/// Opens the file for a lock, and makes it if it is not there. A link is refused, and whatever is there under this name
/// keeps every byte.
pub fn lock_file(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// A new and empty file with this name. The one before only loses the name: if that was a link, or has another name too,
/// what it leads to keeps every byte.
pub fn new_file(path: &Path) -> io::Result<File> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => File::create_new(path),
    }
}

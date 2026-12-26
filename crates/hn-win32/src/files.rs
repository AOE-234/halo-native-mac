//! Folders of `C:` that another part of the app looks after. The rest of the files is `c/k32_file.c`.
use crate::{glue::set_error, setup};
use hn_abi::{HostError, HostResult, host_fn};
use std::{
    ffi::{CStr, CString, c_char, c_int},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

const ACCESS_DENIED: u32 = 5;
const NAME_TOO_LONG: u32 = 206;

/// The place on this Mac for a full Windows path, or why there is none; the game then hears "access denied".
pub type PathMapper = Box<dyn Fn(&str) -> HostResult<PathBuf> + Send + Sync>;

/// Everything below `windows` goes through `on_this_mac`, which gets the path without `.`, `..` and `/`, starting with
/// `windows` exactly as it is written here. For the match host:
///
/// ```ignore
/// MappedFolder {
///     windows: r"C:\Couch\".into(),
///     root: folders.private().into(),
///     on_this_mac: Box::new(move |path| folders.on_this_mac(path)),
/// }
/// ```
pub struct MappedFolder {
    /// With a backslash at the end, such as `C:\Saves\`.
    pub windows: String,
    /// All of it lies in here, and the game may write here.
    pub root: PathBuf,
    pub on_this_mac: PathMapper,
}

/// Checks the folders and gives their real places, for `k32_may_write`.
pub fn roots(folders: &[MappedFolder]) -> HostResult<Vec<CString>> {
    let one = |folder: &MappedFolder| {
        let wrong = |why: &str| HostError(format!("{}: {why}", folder.windows));
        if !folder.windows.ends_with('\\') || folder.windows.len() < 4 {
            return Err(wrong("not a folder of a drive"));
        }
        let root = folder.root.canonicalize();
        let root = root.map_err(|e| wrong(&e.to_string()))?;
        CString::new(root.as_os_str().as_bytes()).map_err(|_| wrong("a zero in its path"))
    };
    folders.iter().map(one).collect()
}

/// The part of `full` below the folder, if it is the folder or lies in it.
fn below<'a>(folder: &str, full: &'a str) -> Option<&'a str> {
    let name = &folder[..folder.len() - 1];
    let start = full.get(..name.len())?;
    let rest = &full[name.len()..];
    let inside = rest.is_empty() || rest.starts_with('\\');
    (inside && start.eq_ignore_ascii_case(name)).then(|| rest.trim_start_matches('\\'))
}

host_fn! {
    /// See `c/k32_file.c`.
    native pub fn hn_w32_map_path(full: *const c_char, host: *mut c_char, room: u64) -> c_int {
        // SAFETY: the C passes a string.
        let full = unsafe { CStr::from_ptr(full) }.to_string_lossy();
        let found = setup().mapped.iter().find_map(|folder| {
            below(&folder.windows, &full).map(|rest| (folder, rest))
        });
        let Some((folder, rest)) = found else { return 0 };
        let path = match (folder.on_this_mac)(&format!("{}{rest}", folder.windows)) {
            Ok(path) => path,
            Err(_) => {
                set_error(ACCESS_DENIED);
                return -1;
            }
        };
        let bytes = path.as_os_str().as_bytes();
        if bytes.len() as u64 >= room {
            set_error(NAME_TOO_LONG);
            return -1;
        }
        // SAFETY: the C's buffer of `room` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), host.cast(), bytes.len());
            host.add(bytes.len()).write(0);
        }
        1
    }
}

/// Keep a partial count on failure. A zero-length read is EOF, whereas
/// accepting a zero-length write as success would silently truncate a save.
fn transfer(
    want: usize,
    writing: bool,
    mut step: impl FnMut(usize, usize) -> Result<usize, c_int>,
) -> (usize, c_int) {
    let mut done = 0;
    while done < want {
        match step(done, want - done) {
            Err(libc::EINTR) => continue,
            Err(error) => return (done, error),
            Ok(0) => return (done, if writing { libc::EIO } else { 0 }),
            Ok(n) => done += n,
        }
    }
    (done, 0)
}

/// # Safety
/// Called outside the turn with a retained descriptor, caller-owned data
/// for the duration of the operation, and a writable error code.
#[unsafe(no_mangle)]
unsafe extern "C" fn hn_w32_transfer(
    fd: c_int,
    data: *mut u8,
    want: usize,
    writing: c_int,
    positioned: c_int,
    off: libc::off_t,
    error: *mut c_int,
) -> usize {
    let (writing, positioned) = (writing != 0, positioned != 0);
    if positioned && (off < 0 || want > (i64::MAX - off) as usize) {
        unsafe { error.write(libc::EINVAL) };
        return 0;
    }
    let (count, code) = transfer(want, writing, |done, left| {
        // Terminal reads return one line at a time.
        if done != 0 && !writing && !positioned && unsafe { libc::isatty(fd) } != 0 {
            return Ok(0);
        }
        // SAFETY: the caller retains the buffer. The accumulated count stays
        // within it, and the sum of offset and length was checked above.
        let n = unsafe {
            let p = data.add(done).cast();
            match (writing, positioned) {
                (true, true) => libc::pwrite(fd, p, left, off + done as i64),
                (true, false) => libc::write(fd, p, left),
                (false, true) => libc::pread(fd, p, left, off + done as i64),
                (false, false) => libc::read(fd, p, left),
            }
        };
        if n < 0 {
            Err(std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO))
        } else {
            Ok(n as usize)
        }
    });
    unsafe { error.write(code) };
    count
}

#[cfg(test)]
mod tests {
    use super::transfer;

    #[test]
    fn short_writes_and_interruptions_resume_at_the_right_byte() {
        let mut steps = [Err(libc::EINTR), Ok(2), Err(libc::EINTR), Ok(3)].into_iter();
        let mut offsets = Vec::new();
        let result = transfer(5, true, |offset, left| {
            offsets.push((offset, left));
            steps.next().unwrap()
        });
        assert_eq!(result, (5, 0));
        assert_eq!(offsets, [(0, 5), (0, 5), (2, 3), (2, 3)]);
        assert_eq!(transfer(8, true, |_, _| Ok(0)), (0, libc::EIO));
        assert_eq!(transfer(8, false, |_, _| Ok(0)), (0, 0));
        assert_eq!(
            transfer(8, false, |_, _| Err(libc::EBADF)),
            (0, libc::EBADF)
        );
        assert_eq!(
            transfer(8, false, |offset, _| if offset == 0 {
                Ok(3)
            } else {
                Err(libc::EIO)
            }),
            (3, libc::EIO)
        );
    }
    use super::below;

    #[test]
    fn a_folder_is_a_whole_name() {
        let folder = r"C:\Saves\";
        assert_eq!(below(folder, r"c:\saves\a\b.bin"), Some(r"a\b.bin"));
        assert_eq!(below(folder, r"C:\Saves"), Some(""));
        assert_eq!(below(folder, r"C:\Saves\"), Some(""));
        for other in [r"C:\Saves2\a", r"C:\Save", r"D:\Saves\a", r"\\.\nul", ""] {
            assert_eq!(below(folder, other), None, "{other}");
        }
    }
}

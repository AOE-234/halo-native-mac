//! Which files were read and summed in full before, so that 7.7 GB are not read again at every start and match.
//!
//! A file counts as the same while its size, its number, and both of its dates are what they were: when its contents
//! were changed, and when macOS last noted any change to it. The second date cannot be set by a program, so contents
//! that were changed under the same size and date are noticed too. What is not: a disk that gives back other bytes than
//! were written, without anybody writing. For that everything is read again after an update of the app or of macOS, and
//! after a match that stopped ([`Seen::forget`]).
use hn_shaders::sha256::{Digest, confirm_file};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

const KIND: &str = "halo-native-seen 1";

/// Size, file number, disk, and both dates.
fn look(path: &Path) -> Option<String> {
    let m = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    Some(format!(
        "{}:{}:{}:{}.{:09}:{}.{:09}",
        m.len(),
        m.ino(),
        m.dev(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    ))
}

/// As it was just before it was read. Only what still looks like that afterwards is remembered.
pub struct Before(Option<String>);

/// The look and the sum of each file.
type Files = HashMap<PathBuf, (String, Digest)>;
/// And whether that is new since it was written.
type All = (Files, bool);

/// What is remembered of one game's files. The default remembers nothing and has nowhere to write.
#[derive(Default)]
pub struct Seen {
    file: Option<PathBuf>,
    /// The macOS and the app that it holds for.
    of: String,
    all: Mutex<All>,
}

impl Seen {
    /// `app`: this program's own file. Another one, or another macOS, begins anew.
    pub fn open(file: PathBuf, os: &str, app: &Path) -> Self {
        let of = format!("{os} {}", look(app).unwrap_or_default());
        let known = fs::read_to_string(&file).ok();
        let known = known.and_then(|text| parse(&text, &of)).unwrap_or_default();
        Self {
            file: Some(file),
            of,
            all: Mutex::new((known, false)),
        }
    }
    fn all(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The sum it had when it was read in full, if it has not changed since.
    pub fn sum(&self, path: &Path) -> Option<Digest> {
        let (was, sum) = self.all().0.get(path).cloned()?;
        (look(path)? == was).then_some(sum)
    }
    pub fn before(path: &Path) -> Before {
        Before(look(path))
    }
    /// It was read in full and has this sum.
    pub fn note(&self, path: &Path, before: Before, sum: Digest) {
        if let Some(was) = before.0
            && look(path).as_ref() == Some(&was)
        {
            let mut all = self.all();
            all.0.insert(path.to_owned(), (was, sum));
            all.1 = true;
        }
    }
    /// As [`confirm_file`], but a file that is known is not read.
    pub fn confirm(&self, path: &Path, want: Digest) -> crate::Res<()> {
        if self.sum(path) == Some(want) {
            return Ok(());
        }
        let before = Self::before(path);
        confirm_file(path, want)?;
        self.note(path, before, want);
        Ok(())
    }

    /// Writes down what is new. The old file is replaced in one step.
    pub fn keep(&self) -> crate::Res<()> {
        let mut all = self.all();
        let Some(file) = self.file.as_ref().filter(|_| all.1) else {
            return Ok(());
        };
        let mut text = format!("{KIND}\n{}\n", self.of);
        for (path, (look, sum)) in &all.0 {
            // A name with a line break in it is read in full each time.
            if let Some(path) = path.to_str().filter(|p| !p.contains('\n')) {
                text += &format!("{look} {sum} {path}\n");
            }
        }
        text += &format!("end {}\n", hn_shaders::sha256::sha256(text.as_bytes()));
        if leads_out(file) {
            return Err(format!("{}: its folder is a link", file.display()));
        }
        let new = file.with_extension(format!("{}.part", std::process::id()));
        // Only the name goes, also when it is a link.
        let _ = fs::remove_file(&new);
        let done = fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))
            .and_then(|()| fs::File::create_new(&new))
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .and_then(|()| fs::rename(&new, file));
        if done.is_err() {
            let _ = fs::remove_file(&new);
        }
        done.map_err(|e| format!("{}: {e}", file.display()))?;
        all.1 = false;
        Ok(())
    }
    /// The next one to look reads everything in full.
    pub fn forget(file: &Path) {
        if !leads_out(file) {
            let _ = fs::remove_file(file);
        }
    }
}
/// Behind a link lie somebody else's files.
fn leads_out(file: &Path) -> bool {
    file.parent().is_some_and(Path::is_symlink)
}

/// `None` for anything that is not word for word what [`Seen::keep`] wrote, for this macOS and app.
fn parse(text: &str, of: &str) -> Option<Files> {
    let (body, end) = text.strip_suffix('\n')?.rsplit_once('\n')?;
    let sum = Digest::parse(end.strip_prefix("end ")?)?;
    let body = text.get(..body.len() + 1)?;
    if hn_shaders::sha256::sha256(body.as_bytes()) != sum {
        return None;
    }
    let mut lines = body.lines();
    if lines.next()? != KIND || lines.next()? != of {
        return None;
    }
    let one = |line: &str| {
        let mut words = line.splitn(3, ' ');
        let (look, sum) = (words.next()?.to_owned(), Digest::parse(words.next()?)?);
        let path = std::ffi::OsStr::from_bytes(words.next()?.as_bytes());
        Some((path.into(), (look, sum)))
    };
    lines.map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_shaders::sha256::sha256;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hn-seen-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("app"), "one").unwrap();
            fs::write(path.join("big"), "good").unwrap();
            Self(path)
        }
        fn at(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
        fn open(&self, os: &str) -> Seen {
            Seen::open(self.at("Seen/halo3"), os, &self.at("app"))
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn everything_is_read_anew_after_an_update_of_macos_or_of_the_app() {
        let f = Folder::new("update");
        let (big, sum) = (f.at("big"), sha256(b"good"));
        let first = f.open("26C91");
        assert_eq!(first.sum(&big), None, "never read");
        first.confirm(&big, sum).unwrap();
        first.keep().unwrap();
        assert_eq!(f.open("26C91").sum(&big), Some(sum));
        assert_eq!(f.open("26D1").sum(&big), None, "another macOS");
        fs::write(f.at("app"), "two").unwrap();
        assert_eq!(f.open("26C91").sum(&big), None, "another app");
    }

    #[test]
    fn a_damaged_note_or_a_forgotten_one_counts_for_nothing() {
        let f = Folder::new("damaged");
        let (big, note) = (f.at("big"), f.at("Seen/halo3"));
        let seen = f.open("26C91");
        seen.confirm(&big, sha256(b"good")).unwrap();
        seen.keep().unwrap();
        let text = fs::read(&note).unwrap();
        for at in 0..text.len() {
            let mut bad = text.clone();
            bad[at] ^= 1;
            fs::write(&note, bad).unwrap();
            assert_eq!(f.open("26C91").sum(&big), None, "byte {at}");
        }
        fs::write(&note, &text).unwrap();
        assert!(f.open("26C91").sum(&big).is_some());
        Seen::forget(&note);
        assert_eq!(f.open("26C91").sum(&big), None);
    }
}

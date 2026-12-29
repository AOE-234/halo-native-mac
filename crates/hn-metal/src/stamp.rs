//! What an archive was built for. It is good only for the same macOS build, GPU, pipeline list and app version; the
//! graphics driver comes with macOS, so the build number stands for it (plan 1.4). Old archives are never opened "to see".
//!
//! `stamp` is a small text file beside the archive. It names the archive file and its checksum, and ends with a checksum
//! of itself.
use crate::{Res, seen::Seen};
use hn_shaders::sha256::{Digest, confirm_file, sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const FILE: &str = "stamp";

/// What has to be the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// `sysctl kern.osversion`, such as 26C91.
    pub os: String,
    pub gpu: String,
    /// The package's checksum, which covers every shader and every pipeline.
    pub package: Digest,
    pub app: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub key: Key,
    /// File name inside the same folder.
    pub archive: String,
    pub checksum: Digest,
    /// How many pipelines were put in.
    pub pipelines: usize,
}

/// The macOS build this Mac runs now.
pub fn os_build() -> Res<String> {
    let (name, mut text, mut size) = (c"kern.osversion", [0u8; 64], 64);
    // SAFETY: a C string, and a buffer of `size` bytes that lives through the call.
    let code = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            text.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    let text = text.split(|b| *b == 0).next().unwrap_or_default();
    match String::from_utf8(text.to_vec()) {
        Ok(text) if code == 0 && !text.is_empty() => Ok(text),
        _ => Err("macOS does not say its build number".into()),
    }
}

impl Stamp {
    fn text(&self) -> Res<String> {
        let k = &self.key;
        if [&k.os, &k.gpu, &k.app, &self.archive]
            .iter()
            .any(|v| v.is_empty() || v.contains(char::is_whitespace))
        {
            return Err(format!("an empty word or a space in {self:?}"));
        }
        let mut t = format!(
            "halo-native-archive 1\nos {}\ngpu {}\npackage {}\napp {}\n",
            k.os, k.gpu, k.package, k.app
        );
        t += &format!(
            "archive {}\nchecksum {}\npipelines {}\n",
            self.archive, self.checksum, self.pipelines
        );
        t += &format!("end {}\n", sha256(t.as_bytes()));
        Ok(t)
    }

    /// `None` for anything that is not word for word what [`write`](Self::write) wrote.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let mut next = |name: &str| {
            lines
                .next()?
                .strip_prefix(name)?
                .strip_prefix(' ')
                .map(String::from)
        };
        next("halo-native-archive")?;
        let key = Key {
            os: next("os")?,
            gpu: next("gpu")?,
            package: Digest::parse(&next("package")?)?,
            app: next("app")?,
        };
        let s = Self {
            key,
            archive: next("archive")?,
            checksum: Digest::parse(&next("checksum")?)?,
            pipelines: next("pipelines")?.parse().ok()?,
        };
        (s.text().ok()? == text && !s.archive.contains('/')).then_some(s)
    }

    pub fn read(dir: &Path) -> Res<Self> {
        let path = dir.join(FILE);
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text).ok_or_else(|| format!("{}: damaged", path.display()))
    }

    /// Replaces the old stamp in one step, so that a power cut leaves the old one or the new one.
    pub fn write(&self, dir: &Path) -> Res<()> {
        let (path, new) = (dir.join(FILE), dir.join("stamp.new"));
        let text = self.text()?;
        // One that was stopped may have left this name behind. Only the name goes, also when it is a link.
        let _ = fs::remove_file(&new);
        let done = fs::File::create_new(&new).and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            fs::rename(&new, &path)?;
            fs::File::open(dir)?.sync_all()
        });
        done.map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn archive_path(&self, dir: &Path) -> PathBuf {
        dir.join(&self.archive)
    }

    /// Confirms that the archive is the file that was built. Metal is not involved.
    pub fn confirm(&self, dir: &Path) -> Res<()> {
        confirm_file(&self.archive_path(dir), self.checksum)
    }
    /// The same, without reading a file that was read before and has not changed since.
    pub fn confirm_seen(&self, dir: &Path, seen: &Seen) -> Res<()> {
        seen.confirm(&self.archive_path(dir), self.checksum)
    }
}

impl Key {
    /// What changed since `old`, for the player to read. `None`: nothing.
    pub fn change(&self, old: &Self) -> Option<String> {
        Some(if self.os != old.os {
            format!("macOS changed from {} to {}", old.os, self.os)
        } else if self.gpu != old.gpu {
            format!("the graphics chip changed from {} to {}", old.gpu, self.gpu)
        } else if self.package != old.package {
            "the shaders changed".into()
        } else if self.app != old.app {
            format!("the app changed from {} to {}", old.app, self.app)
        } else {
            return None;
        })
    }
}

/// Why the archive in `dir` cannot be used for `key`. `None`: it is right, and its checksum was confirmed just now.
pub fn why_rebuild(dir: &Path, key: &Key) -> Option<String> {
    match Stamp::read(dir) {
        Err(why) if dir.join(FILE).exists() => Some(why),
        Err(_) => Some("nothing is prepared yet".into()),
        Ok(s) => key.change(&s.key).or_else(|| s.confirm(dir).err()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp() -> Stamp {
        Stamp {
            key: Key {
                os: "26C91".into(),
                gpu: "applegpu_x".into(),
                package: sha256(b"p"),
                app: "1".into(),
            },
            archive: "a.mtl4archive".into(),
            checksum: sha256(b"archive"),
            pipelines: 391,
        }
    }

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hn-stamp-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn this_mac_has_a_build_number() {
        let build = os_build().unwrap();
        assert!(
            build.starts_with(|c: char| c.is_ascii_digit()) && build.len() >= 4,
            "{build}"
        );
    }

    #[test]
    fn only_the_same_everything_is_good() {
        let (dir, s) = (Folder::new("same"), stamp());
        assert_eq!(
            why_rebuild(&dir.0, &s.key).unwrap(),
            "nothing is prepared yet"
        );
        fs::write(dir.0.join("a.mtl4archive"), b"archive").unwrap();
        s.write(&dir.0).unwrap();
        assert_eq!(Stamp::read(&dir.0).unwrap(), s);
        assert_eq!(why_rebuild(&dir.0, &s.key), None);
        let changed = |change: &dyn Fn(&mut Key)| {
            let mut k = s.key.clone();
            change(&mut k);
            why_rebuild(&dir.0, &k).unwrap()
        };
        assert_eq!(
            changed(&|k| k.os = "26D1".into()),
            "macOS changed from 26C91 to 26D1"
        );
        assert!(changed(&|k| k.gpu = "other".into()).contains("chip"));
        assert!(changed(&|k| k.package = sha256(b"q")).contains("shaders"));
        assert!(changed(&|k| k.app = "2".into()).contains("app"));
        fs::write(dir.0.join("a.mtl4archive"), b"archivf").unwrap();
        assert!(why_rebuild(&dir.0, &s.key).unwrap().contains("not opened"));
        fs::remove_file(dir.0.join("a.mtl4archive")).unwrap();
        assert!(why_rebuild(&dir.0, &s.key).is_some());
    }

    #[test]
    fn a_stamp_is_never_written_through_a_link() {
        let dir = Folder::new("link");
        let (new, precious) = (dir.0.join("stamp.new"), dir.0.join("precious"));
        fs::write(&precious, "the player's").unwrap();
        std::os::unix::fs::symlink(&precious, &new).unwrap();
        stamp().write(&dir.0).unwrap();
        assert_eq!(fs::read(&precious).unwrap(), b"the player's");
        assert_eq!(Stamp::read(&dir.0).unwrap(), stamp());
        assert!(!dir.0.join(FILE).is_symlink());
    }

    #[test]
    fn a_damaged_stamp_is_no_stamp() {
        let text = stamp().text().unwrap();
        assert_eq!(Stamp::parse(&text), Some(stamp()));
        for at in 0..text.len() {
            let mut bad = text.clone().into_bytes();
            bad[at] ^= 1;
            assert_eq!(
                Stamp::parse(&String::from_utf8(bad).unwrap()),
                None,
                "byte {at}"
            );
            assert_eq!(Stamp::parse(&text[..at]), None, "cut at {at}");
        }
        let outside = Stamp {
            archive: "../a".into(),
            ..stamp()
        };
        assert_eq!(Stamp::parse(&outside.text().unwrap()), None);
        assert!(
            Stamp {
                archive: "a b".into(),
                ..stamp()
            }
            .text()
            .is_err()
        );
    }
}

//! Which pipelines a map draws with: a text file for each map with one [`mark`](crate::archive::mark) a line, so that a
//! match can take exactly those out of the archives before it starts ([`Archive::open_for`]).
//!
//! The rules that list the pipelines are wide on purpose: they give one map of Halo 4 39,000 on average, and Apple's
//! driver keeps room for about 16,000 (work/reports/66). A real match draws with far fewer, and only a match knows which.
//! So there are two files for a map. One may come with the pipelines, made from recorded matches. The other is this
//! Mac's own and grows by what the first one lacked.
//!
//! The files are a hint and nothing more. Without them, or with a wrong line, the same pipelines are drawn with; they are
//! only taken out later or for nothing.
//!
//! [`Archive::open_for`]: crate::archive::Archive::open_for
use crate::Res;
use std::{
    collections::HashSet,
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{Sender, channel},
};

/// A map's file in a game's folder of pipelines, or in this Mac's own.
pub fn file(folder: &Path, map: i32) -> PathBuf {
    folder.join("drawn").join(format!("map-{map}.txt"))
}

/// The marks in these files, at most `most`: the first file's before the second's, each from its newest line back.
/// A file that is not there has none, and a line that is no mark is passed over: a power cut can leave half a line.
pub fn read(files: &[PathBuf], most: usize) -> HashSet<u64> {
    let mut all = HashSet::new();
    for file in files {
        let text = fs::read(file).unwrap_or_default();
        let marks = text.split(|b| *b == b'\n').rev().filter_map(|line| {
            let line = std::str::from_utf8(line).ok().filter(|l| l.len() == 16)?;
            u64::from_str_radix(line, 16).ok()
        });
        for mark in marks {
            if all.len() >= most {
                return all;
            }
            all.insert(mark);
        }
    }
    all
}

/// Adds marks to a map's file. The writing is done on a thread of its own, because the drawing thread sends them.
pub struct Notes(Sender<u64>);

impl Notes {
    pub fn open(file: &Path) -> Res<Self> {
        let named = |e: std::io::Error| format!("{}: {e}", file.display());
        fs::create_dir_all(file.parent().unwrap_or(file)).map_err(named)?;
        let mut out = fs::OpenOptions::new()
            .create(true)
            .append(true)
            // A link leads to somebody else's file.
            .custom_flags(libc::O_NOFOLLOW)
            .open(file)
            .map_err(named)?;
        // Older versions could leave short lines in the middle. Only trim
        // the unterminated tail, never any complete marks that follow them.
        let bytes = fs::read(file).map_err(named)?;
        if !bytes.ends_with(b"\n") && !bytes.is_empty() {
            let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
            out.set_len(end as u64).map_err(named)?;
        }
        let (send, receive) = channel::<u64>();
        let write = move || {
            for mark in receive {
                // A full disk costs the next match a few looks into the archive, nothing else.
                let _ = out.write_all(format!("{mark:016x}\n").as_bytes());
            }
        };
        std::thread::Builder::new()
            .name("drawn".into())
            .spawn(write)
            .map_err(named)?;
        Ok(Self(send))
    }

    pub fn add(&self, mark: u64) {
        let _ = self.0.send(mark);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maps_file_grows_and_survives_half_a_line() {
        let folder = std::env::temp_dir().join(format!("hn-drawn-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let (own, shipped) = (file(&folder, 118), folder.join("shipped"));
        assert!(read(std::slice::from_ref(&own), 10).is_empty());
        let wait_for = |n: usize| {
            for _ in 0..500 {
                if read(std::slice::from_ref(&own), 99).len() == n {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("{n} marks never came: {:?}", fs::read_to_string(&own));
        };
        let notes = Notes::open(&own).unwrap();
        notes.add(1);
        notes.add(u64::MAX);
        wait_for(2);
        drop(notes);
        // The power goes in the middle of a line.
        let half = [fs::read(&own).unwrap(), b"00000000".to_vec()].concat();
        fs::write(&own, half).unwrap();
        Notes::open(&own).unwrap().add(7);
        wait_for(3);
        assert_eq!(fs::metadata(&own).unwrap().len(), 3 * 17);
        assert_eq!(
            read(std::slice::from_ref(&own), 10),
            HashSet::from([1, 7, u64::MAX])
        );
        // The newest lines count when there is no room for all, and the first file goes before the second.
        assert_eq!(read(std::slice::from_ref(&own), 1), HashSet::from([7]));
        let link = file(&folder, 119);
        std::os::unix::fs::symlink(&own, &link).unwrap();
        assert!(Notes::open(&link).is_err(), "it writes through a link");
        fs::write(&shipped, "0000000000000002\nnot a mark at all\n").unwrap();
        assert_eq!(read(&[shipped, own], 2), HashSet::from([2, 7]));
        fs::remove_dir_all(folder).unwrap();
    }
}

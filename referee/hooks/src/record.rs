//! The settings and the files of a recording.
use std::{
    ffi::c_void,
    fmt::Write as _,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, PartialEq)]
pub struct Settings {
    pub folder: PathBuf,
    pub films: PathBuf,
    pub seed: u32,
    pub end_tick: u32,
    pub shots: Vec<u32>,
}

impl Settings {
    pub fn read(var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let text = |name: &str| {
            var(name)
                .filter(|v| !v.is_empty())
                .ok_or(format!("{name} is not set"))
        };
        let number = |name: &str| {
            text(name)?
                .parse::<u32>()
                .map_err(|_| format!("{name} is not a whole number"))
        };
        let shots = text("HN_REFEREE_SHOT_TICKS")?
            .split(',')
            .map(|t| t.trim().parse())
            .collect::<Result<Vec<u32>, _>>()
            .map_err(|_| "HN_REFEREE_SHOT_TICKS is not a list of whole numbers")?;
        let s = Self {
            folder: text("HN_REFEREE_DIR")?.into(),
            films: text("HN_REFEREE_FILMS")?.into(),
            seed: number("HN_REFEREE_SEED")?,
            end_tick: number("HN_REFEREE_END_TICK")?,
            shots,
        };
        // The original's host reads seed 0 as "leave the clock's seeds alone".
        if s.seed == 0 || s.end_tick == 0 {
            return Err("HN_REFEREE_SEED and HN_REFEREE_END_TICK may not be 0".into());
        }
        if !s.shots.is_sorted_by(|a, b| a < b) || s.shots.last() >= Some(&s.end_tick) {
            return Err("HN_REFEREE_SHOT_TICKS must rise and stay below the end tick".into());
        }
        Ok(s)
    }
}

pub struct Recording {
    folder: PathBuf,
    seeds: BufWriter<File>,
    now: u32,
    /// Ticks whose picture is still to come.
    shots: Vec<u32>,
    began: SystemTime,
}

fn say<T>(result: std::io::Result<T>, what: &Path) -> Result<T, String> {
    result.map_err(|e| format!("{}: {e}", what.display()))
}

impl Recording {
    /// Never writes over an earlier recording.
    pub fn begin(s: &Settings) -> Result<Self, String> {
        let folder = s.folder.join("ref");
        say(fs::create_dir(&folder), &folder)?;
        let file = folder.join("seeds.bin");
        Ok(Self {
            seeds: BufWriter::new(say(File::create_new(&file), &file)?),
            folder,
            now: 0,
            shots: s.shots.clone(),
            began: SystemTime::now(),
        })
    }

    pub fn tick(&mut self, tick: u32, seed: u32) -> Result<(), String> {
        self.now = tick;
        let words = [tick.to_le_bytes(), seed.to_le_bytes()].concat();
        say(self.seeds.write_all(&words), &self.folder)
    }

    pub fn wants(&self, tick: u32) -> bool {
        self.shots.first().is_some_and(|&due| tick >= due)
    }

    /// The same file as `write_bmp` of the original's host makes, named after the tick it shows.
    pub fn frame<'a>(
        &mut self,
        tick: u32,
        width: u32,
        height: u32,
        rows: impl Iterator<Item = &'a [u8]>,
        rgba: bool,
    ) -> Result<(), String> {
        let amount = width * height * 4;
        let mut data = Vec::with_capacity(54 + amount as usize);
        data.resize(54, 0);
        data[..2].copy_from_slice(b"BM");
        for (at, value) in [
            (2, 54 + amount),
            (10, 54),
            (14, 40),
            (18, width),
            (22, (height as i32).wrapping_neg() as u32),
            (26, 1 + 32 * 65536),
            (34, amount),
        ] {
            data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        for row in rows {
            for &[a, b, c, _] in row.as_chunks::<4>().0 {
                data.extend(if rgba { [c, b, a, 255] } else { [a, b, c, 255] });
            }
        }
        let file = self.folder.join(format!("frame-{tick:05}.bmp"));
        say(fs::write(&file, data), &file)?;
        self.shots.remove(0);
        Ok(())
    }

    pub fn end(&mut self, s: &Settings) -> Result<(), String> {
        say(self.seeds.flush(), &self.folder)?;
        let film = self.film(&s.films)?;
        let copy = self.folder.join("saved.film");
        let data = say(fs::read(&film), &film)?;
        say(fs::write(&copy, &data), &copy)?;
        let mut line = String::new();
        for byte in sha256(&data) {
            let _ = write!(line, "{byte:02x}");
        }
        line += "  saved.film\n";
        let sum = self.folder.join("saved.film.sha256");
        say(fs::write(&sum, line), &sum)?;
        if !self.shots.is_empty() {
            return Err(format!("no picture came for ticks {:?}", self.shots));
        }
        Ok(())
    }

    /// The one film written since the first tick. Films of earlier runs may lie beside it.
    fn film(&self, folder: &Path) -> Result<PathBuf, String> {
        let mut found = vec![];
        for entry in say(fs::read_dir(folder), folder)? {
            let entry = say(entry, folder)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let written = say(entry.metadata().and_then(|m| m.modified()), folder)?;
            if name.starts_with("asq_")
                && (name.ends_with(".film") || name.ends_with(".temp"))
                && written >= self.began
            {
                found.push(entry.path());
            }
        }
        match &found[..] {
            [one] => Ok(one.clone()),
            _ => Err(format!(
                "{} films were written to {} during this run, not 1",
                found.len(),
                folder.display()
            )),
        }
    }
}

/// Apple's own, from libSystem.
fn sha256(data: &[u8]) -> [u8; 32] {
    unsafe extern "C" {
        fn CC_SHA256(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
    }
    let mut out = [0; 32];
    let len = u32::try_from(data.len()).expect("a film under 4 GB");
    // SAFETY: `data` is a live slice of `len` bytes, and a SHA-256 is 32 bytes long.
    unsafe { CC_SHA256(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars<'a>(change: (&'a str, &'a str)) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            let value = match name {
                n if n == change.0 => change.1,
                "HN_REFEREE_DIR" => "/a",
                "HN_REFEREE_FILMS" => "/b",
                "HN_REFEREE_SEED" => "4660",
                "HN_REFEREE_END_TICK" => "2000",
                "HN_REFEREE_SHOT_TICKS" => "300, 900,1500",
                _ => return None,
            };
            Some(value.into())
        }
    }

    #[test]
    fn settings_are_complete_or_refused() {
        let good = Settings::read(vars(("", ""))).unwrap();
        assert_eq!(
            (good.seed, good.end_tick, &good.shots[..]),
            (4660, 2000, &[300, 900, 1500][..])
        );
        for (name, value) in [
            ("HN_REFEREE_DIR", ""),
            ("HN_REFEREE_FILMS", ""),
            ("HN_REFEREE_SEED", "0"),
            ("HN_REFEREE_SEED", "x"),
            ("HN_REFEREE_END_TICK", "0"),
            ("HN_REFEREE_END_TICK", "1500"),
            ("HN_REFEREE_SHOT_TICKS", "300,300"),
            ("HN_REFEREE_SHOT_TICKS", ""),
        ] {
            let why = Settings::read(vars((name, value))).unwrap_err();
            assert!(why.contains("HN_REFEREE_"), "{name}={value}: {why}");
        }
    }

    #[test]
    fn sha256_is_the_real_one() {
        let hex: String = sha256(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}

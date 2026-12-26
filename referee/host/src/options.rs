//! The allowed game titles, assets and engine launch options.
use sha2::{Digest, Sha256};
use std::{
    fs::{File, metadata},
    io::Read,
};
pub const RELEASE: [(&str, &str); 7] = [
    (
        "halo1",
        "0a12dc561780f449d3f4d0df10bb8d3bc7be7840a5beb2b236f672eb6cd42e6c",
    ),
    (
        "halo2",
        "de65b4f4fdbf3f0a5eab7431fe530da17dd815599182dfd6ae9b7e21cf171946",
    ),
    (
        "groundhog",
        "e51dda124799246a856af47d2888e057394424a0c9c8e92ae9099896164e6190",
    ),
    (
        "halo3",
        "b209d8454b12dc77e54ccd2c9924ec8d44b8619d21cf98e36ffaf601e67efb63",
    ),
    (
        "halo3odst",
        "5bb20976efdfd9e1ce59c589339804725fec239021027c8d65b2733eab94829a",
    ),
    (
        "haloreach",
        "738dd2d24ea3aea12e1ee9aa4a61094bf116027d42004c35a19e5048608b0894",
    ),
    (
        "halo4",
        "7c53e7d5bc9848545a1b70e2768242479336fba1b7630d7ab955f7fd0c34fa84",
    ),
];

#[derive(Default, Debug)]
pub struct Settings {
    pub width: u32,
    pub height: u32,
    pub quality: u8,
    pub volume: u8,
    pub fov: u32,
    pub hz: u32,
    pub sync: u8,
    pub seats: usize,
    pub mode: i32,
    pub map: i32,
    pub seconds: u32,
    pub insertion: i32,
    pub mission: i32,
    pub difficulty: i32,
    pub title: String,
    pub variant: String,
    pub layout: String,
    pub team_order: String,
    pub teams: bool,
    pub token: u32,
    pub fullscreen: bool,
    pub background: bool,
    pub catalog: bool,
    pub script: bool,
    pub proof: bool,
    pub shots: bool,
    pub sparse: bool,
    pub bench: bool,
    pub muted: bool,
    pub response: bool,
    pub queue: u32,
    pub record: String,
    pub input: String,
    pub fixed_step: bool,
    pub end_tick: u32,
    pub seed: u64,
    pub dump_ticks: Vec<u32>,
    pub shot_ticks: Vec<u32>,
    pub draws: bool,
    /// First and last game tick of the pictures to keep (R1.5).
    pub neighbours: Option<(u32, u32)>,
}
fn valid_asset(path: &str) -> bool {
    path.len() < 210
        && !path.starts_with('/')
        && !path.contains("..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_ -()./".contains(&b))
}
impl Settings {
    pub fn parse(input: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut s = Self {
            width: 1280,
            height: 720,
            quality: 1,
            volume: 80,
            hz: 60,
            sync: 1,
            fov: 78,
            mission: -1,
            difficulty: 1,
            queue: 1,
            ..Default::default()
        };
        let mut args = input.into_iter();
        while let Some(option) = args.next() {
            let mut value = || {
                args.next()
                    .ok_or_else(|| format!("Missing value for {option}"))
            };
            macro_rules! number {
                () => {
                    value()?
                        .parse()
                        .map_err(|_| format!("Invalid number for {option}"))?
                };
            }
            match option.as_str() {
                "--title" => s.title = value()?,
                "--link" => s.token = number!(),
                "--catalog" => s.catalog = true,
                "--mode" => s.mode = number!(),
                "--map" => s.map = number!(),
                "--players" => s.seats = number!(),
                "--difficulty" => s.difficulty = number!(),
                "--seconds" => s.seconds = number!(),
                "--insertion" => s.insertion = number!(),
                "--mission" => s.mission = number!(),
                "--variant" => s.variant = value()?,
                "--layout" => s.layout = value()?,
                "--team-order" => {
                    s.teams = true;
                    s.team_order = value()?
                }
                "--teams" => s.teams = true,
                "--volume" => s.volume = number!(),
                "--fov" => s.fov = number!(),
                "--proof" => s.proof = true,
                "--frames" => s.shots = true,
                "--samples" => {
                    s.sparse = true;
                    s.shots = true
                }
                "--benchmark" => s.bench = true,
                "--response" => s.response = true,
                "--queue" => s.queue = number!(),
                "--script" => s.script = true,
                "--mute" => s.muted = true,
                "--background" => s.background = true,
                "--fullscreen" => s.fullscreen = true,
                "--record" => s.record = value()?,
                "--input" => s.input = value()?,
                "--fixed-step" => s.fixed_step = true,
                "--end-tick" => s.end_tick = number!(),
                "--seed" => s.seed = number!(),
                "--draws" => s.draws = true,
                "--neighbours" => {
                    let range = value()?;
                    s.neighbours = range
                        .split_once(',')
                        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
                    if s.neighbours.is_none_or(|(a, b)| a == 0 || a >= b) {
                        return Err(format!("Invalid range for {option}"));
                    }
                }
                "--dump-ticks" | "--shot-ticks" => {
                    let list = value()?
                        .split(',')
                        .map(|v| v.parse().map_err(|_| format!("Invalid list for {option}")))
                        .collect::<Result<Vec<u32>, _>>()?;
                    if option == "--dump-ticks" {
                        s.dump_ticks = list
                    } else {
                        s.shot_ticks = list
                    }
                }
                "--width" => s.width = number!(),
                "--height" => s.height = number!(),
                "--quality" => s.quality = number!(),
                "--hz" => s.hz = number!(),
                "--vsync" => s.sync = number!(),
                _ => return Err(format!("Unknown option {option}")),
            }
        }
        if s.catalog {
            s.mode = 1;
            s.seats = 2;
        }
        if !RELEASE.iter().any(|(id, _)| *id == s.title)
            || !matches!(s.hz, 60 | 120)
            || s.sync > 1
            || s.queue > 3
            || (s.response && !s.bench)
            || !matches!(s.mode, 1 | 2 | 3 | 5)
            || !((2..=4).contains(&s.seats)
                || (s.seats == 1
                    && match s.mode {
                        1 => s.title != "groundhog",
                        2 => s.title == "halo4",
                        5 => {
                            matches!(s.title.as_str(), "halo3odst" | "haloreach")
                                && !s
                                    .variant
                                    .eq_ignore_ascii_case("game_variants/hr_ff_versus_2turns.bin")
                        }
                        _ => false,
                    }))
            || !(0..=230).contains(&s.map)
            || !valid_asset(&s.variant)
            || !valid_asset(&s.layout)
            || (s.mode == 3 && s.variant.is_empty())
            || s.quality > 2
            || !(640..=5120).contains(&s.width)
            || !(360..=2880).contains(&s.height)
            || !(-1..=50).contains(&s.mission)
            || !(0..=30).contains(&s.insertion)
            || !(0..=3).contains(&s.difficulty)
            || !(60..=110).contains(&s.fov)
            || s.volume > 100
            // The pictures are only worth something with the engine's own clock.
            || (s.neighbours.is_some()
                && (s.record.is_empty() || s.title != "halo3" || s.fixed_step || s.seed != 0))
            || (!s.team_order.is_empty()
                && (s.team_order.len() != s.seats
                    || !s.team_order.bytes().all(|b| (b'0'..=b'7').contains(&b))))
        {
            return Err("Unsupported match settings".into());
        }
        Ok(s)
    }
    pub fn classic(&self) -> bool {
        matches!(self.title.as_str(), "halo1" | "halo2")
    }
    pub fn team(&self, i: usize) -> i32 {
        if i >= self.seats {
            -1
        } else if !self.teams {
            0
        } else {
            self.team_order
                .as_bytes()
                .get(i)
                .map_or((i % 2) as i32, |b| i32::from(*b - b'0'))
        }
    }
    pub fn creation_prefix(&self) -> String {
        format!("Creations/{}-{}-", self.title, self.map)
    }
    pub fn valid_creation(&self, name: &str) -> bool {
        let Some(rest) = name
            .strip_prefix(&self.creation_prefix())
            .and_then(|s| s.strip_suffix(".mvar"))
        else {
            return false;
        };
        let Some((token, id)) = rest.split_once('-') else {
            return false;
        };
        [token, id].into_iter().all(|s| {
            (1..=10).contains(&s.len())
                && s.as_bytes().iter().all(u8::is_ascii_digit)
                && s.parse::<u32>().is_ok()
        })
    }
    pub fn verify(&self, path: &str) -> std::io::Result<bool> {
        let mut file = File::open(path)?;
        let mut digest = Sha256::new();
        let mut block = vec![0; 1024 * 1024];
        loop {
            let n = file.read(&mut block)?;
            if n == 0 {
                break;
            }
            digest.update(&block[..n]);
        }
        let hash = format!("{:x}", digest.finalize());
        Ok(RELEASE
            .iter()
            .any(|&(id, sha)| self.title == id && hash == sha))
    }
}

pub fn read_asset(path: &str) -> Vec<u8> {
    if !metadata(path).is_ok_and(|m| m.is_file() && (1..=4 * 1024 * 1024).contains(&m.len())) {
        fail!(31, "Missing or invalid asset {path}");
    }
    std::fs::read(path).unwrap_or_else(|e| fail!(33, "Cannot read {path} ({e})"))
}

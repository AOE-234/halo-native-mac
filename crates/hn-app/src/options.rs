//! The words on the command line.
use hn_abi::services::{MatchOptions, Title};
use hn_h3::presets;
use hn_mcc::Table;
use hn_menu::LaunchRequest;
use hn_present::Mode;
use std::{
    path::{Component, Path, PathBuf},
    process::Command,
};

pub const USAGE: &str = "\
usage: hn-app [--version | --self-test | --test-loud-stop]
       hn-app [lobby OPTIONS]       the menu; --seconds N closes it again
       hn-app play OPTIONS          a match, unseen and silent unless --window
       hn-app warm GAME,... OPTIONS the warm-up of these games
       hn-app look-up GAME:PART,... OPTIONS  finds every pipeline of these archives, or names what is missing
       hn-app offers OPTIONS        everything the lobby offers, as JSON
       hn-app files LISTING OPTIONS the engine reads its own 716 files; compared with today's LISTING
       hn-app prepare [--part N] OPTIONS  builds the pipelines for this Mac (the app does this itself when it has to)
       hn-app index FOLDER          writes the table of one game's pipelines into its folder; bundle.zsh does it
       hn-app get-ready OPTIONS     that, if it is needed, and the warm-up; tells the menu how far it is
Folders: --game DIR (the collection), --private DIR (all that is written), --archive DIR (pipelines), --fonts DIR, --menu DIR
Game:    --engine halo1|halo2|groundhog|halo3|halo3odst|haloreach|halo4, before the match options; without it halo3
Match:   --request FILE (what the menu chose, as JSON), or --mode N --map N --players N --variant FILE --layout FILE --difficulty N --mission N --insertion N --seed N --skulls N
         --resume FILE (a saved game of this map), --film FILE (inside the private folder), --save-forge-at STEP,
         --checkpoint-at STEP (for the checks: the game makes a checkpoint there)
Picture: --width N --height N --quality N --fov N --smooth
         --graphics-thread auto|on|off (Direct3D without the game's turn; auto: Halo 3, Reach, Halo 4 and Groundhog. Never Halo CE and 2)
Unseen:  --mute (always needed), --input SCRIPT, --end-tick N, --seconds N, --shots N,N,... --frames DIR
On screen: --window [--screen-mode NAME] at 3840 x 2160, or else all of the biggest screen, 120 Hz, with sound unless --mute; live controllers
Checking: --strict (what was not built ahead ends the match, as every check wants it; without it, it is left out of the
         picture and written down)
Measuring: --log FILE (every picture), --quiet-speakers (the whole sound, but nothing is heard), --yield (ends as soon as
         somebody touches the Mac), --menu-at STEP (with --request: opens the menu for 4 seconds, as Escape does)
Tests:   --lobby-script FILE, --pause-script FILE (scripted controller presses, `epoch,ms,seat,buttons`), --script-epoch N
         --over-at EPOCH:STEP (that match ends at this step, as if by itself)
         --ahead (loads and waits; a line on the input lets it go: `play`, or the request in one line)
Helpers: --report (prepare says how far it is, in lines that the menu reads), --verify-part SUM/DIGEST (with --part:
         checks a pack that was just built; prepare starts itself with it)";

/// Where everything lies.
#[derive(Clone, Debug)]
pub struct Folders {
    /// The collection. Only read.
    pub game: PathBuf,
    /// All that is written.
    pub private: PathBuf,
    pub archive: PathBuf,
    pub fonts: PathBuf,
    /// `Content.json`, `Assets` and `Fonts` of the menu.
    pub menu: PathBuf,
}

impl Folders {
    fn all(&self) -> [(&'static str, &PathBuf); 5] {
        [
            ("--game", &self.game),
            ("--private", &self.private),
            ("--archive", &self.archive),
            ("--fonts", &self.fonts),
            ("--menu", &self.menu),
        ]
    }
    /// The same folders for a helper process.
    pub fn words(&self, command: &mut Command) {
        for (name, folder) in self.all() {
            command.arg(name).arg(folder);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub folders: Folders,
    /// The game, by its folder in the collection.
    pub engine: String,
    /// What the menu chose, if it was the menu.
    pub request: Option<LaunchRequest>,
    pub start: hn_abi::services::MatchOptions,
    pub table: Table,
    pub skulls: u64,
    pub resume: Option<PathBuf>,
    pub film: Option<PathBuf>,
    pub save_forge_at: u32,
    pub checkpoint_at: u32,
    pub menu_at: u32,
    /// True when the player explicitly passed `--mute` on the command line.
    pub silent: bool,
    pub mute: bool,
    pub quiet_speakers: bool,
    pub volume: u8,
    pub input: Option<PathBuf>,
    pub end_tick: u32,
    pub seconds: u32,
    pub shots: Vec<u32>,
    pub frames: PathBuf,
    pub window: bool,
    /// A missing piece of the picture ends the match. For every check, never for a match that somebody plays.
    pub strict: bool,
    /// The size was given in words, so no other will do.
    pub exact_size: bool,
    pub screen_mode: Mode,
    pub log: Option<PathBuf>,
    pub log_turns: Option<PathBuf>,
    /// `None`: as the game needs it.
    pub graphics_thread: Option<bool>,
    pub give_way: bool,
    /// For `prepare`: tells the menu how far it is.
    pub report: bool,
    /// Nobody has pressed Play yet: [`crate::ahead`].
    pub ahead: bool,
    pub part: Option<usize>,
    pub verify_part: Option<String>,
    /// Test-only scripted controller CSV for the lobby (`epoch,ms,seat,buttons`).
    pub lobby_script: Option<PathBuf>,
    /// Test-only scripted controller CSV for the in-match pause menu (`epoch,ms,seat,buttons`).
    pub pause_script: Option<PathBuf>,
    /// Epoch index forwarded to `--pause-script` across lobby-launched matches.
    pub script_epoch: usize,
    /// For checks: the match with this epoch counts as over by itself at this step.
    pub over_at: Option<(usize, u32)>,
}

/// Inside `Halo Native.app` the pipelines and fonts lie in its own Resources.
fn resources() -> PathBuf {
    let me = std::env::current_exe().unwrap_or_default();
    me.parent()
        .and_then(|p| p.parent())
        .map_or_else(PathBuf::new, |contents| contents.join("Resources"))
}

impl Options {
    /// Everything the menu decided. Words after `--request` can still change it.
    fn take(&mut self, request: &LaunchRequest) -> Result<(), String> {
        request.check()?;
        // The skulls and the film go their own way: the start options have no place for them.
        self.engine = request.game.clone();
        self.skulls = request.skulls;
        self.film = request.film.clone();
        if request.film.is_none() {
            let plain = LaunchRequest {
                skulls: 0,
                ..request.clone()
            };
            self.start = plain.match_options()?;
        }
        self.folders.game = request.collection.clone();
        self.folders.private = request.private.clone();
        let settings = &mut self.table.settings;
        settings.width = request.picture.width;
        settings.height = request.picture.height;
        settings.quality = request.picture.quality;
        settings.field_of_view = request.picture.field_of_view;
        settings.smooth = request.picture.hz > 60;
        self.table.names = request.players.iter().map(|p| p.called.clone()).collect();
        self.table.teams = request.players.iter().map(|p| p.team).collect();
        self.volume = request.volume.unwrap_or(0);
        self.request = Some(request.clone());
        Ok(())
    }

    /// The same options with what the menu says now. For a match that was loaded ahead.
    pub fn with(&self, request: &LaunchRequest) -> Result<Self, String> {
        let mut o = self.clone();
        o.take(request)?;
        o.mute = o.silent || request.volume.is_none();
        o.table.settings.volume = Some(o.volume);
        Ok(o)
    }

    pub fn read(args: &[String]) -> Result<Self, String> {
        let (start, table) = presets::guardian_2p();
        let resources = resources();
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let mut o = Self {
            folders: Folders {
                // bundle.zsh writes down where the collection is.
                game: std::fs::read_to_string(resources.join("Collection.txt"))
                    .map_or_else(|_| PathBuf::new(), |path| path.trim_end().into()),
                private: home.join("Library/Application Support/Halo Native"),
                archive: resources.join("Pipelines"),
                fonts: resources.join("Fonts"),
                menu: resources,
            },
            engine: "halo3".into(),
            request: None,
            start,
            table,
            skulls: 0,
            resume: None,
            film: None,
            save_forge_at: 0,
            checkpoint_at: 0,
            menu_at: 0,
            silent: false,
            mute: false,
            quiet_speakers: false,
            volume: 80,
            input: None,
            end_tick: 0,
            seconds: 0,
            shots: vec![],
            frames: PathBuf::new(),
            window: false,
            strict: false,
            exact_size: false,
            screen_mode: Mode::default(),
            log: None,
            log_turns: None,
            graphics_thread: None,
            give_way: false,
            report: false,
            ahead: false,
            part: None,
            verify_part: None,
            lobby_script: None,
            pause_script: None,
            script_epoch: 0,
            over_at: None,
        };
        let mut size = None;
        let mut args = args.iter();
        while let Some(word) = args.next() {
            let switch = match word.as_str() {
                "--mute" => Some(&mut o.silent),
                "--quiet-speakers" => Some(&mut o.quiet_speakers),
                "--window" => Some(&mut o.window),
                "--strict" => Some(&mut o.strict),
                "--smooth" => Some(&mut o.table.settings.smooth),
                "--yield" => Some(&mut o.give_way),
                "--report" => Some(&mut o.report),
                "--ahead" => Some(&mut o.ahead),
                _ => None,
            };
            if let Some(switch) = switch {
                *switch = true;
                continue;
            }
            let value = args.next().ok_or_else(|| format!("{word} needs a value"))?;
            macro_rules! number {
                () => {
                    value
                        .parse()
                        .map_err(|_| format!("{word}: {value} is not a number that fits"))?
                };
            }
            let settings = &mut o.table.settings;
            match word.as_str() {
                "--request" => {
                    let text =
                        std::fs::read_to_string(value).map_err(|e| format!("{value}: {e}"))?;
                    o.take(&LaunchRequest::from_json(&text)?)?;
                    size = None;
                }
                "--engine" => {
                    o.start = first(value)?;
                    o.engine = value.clone();
                }
                "--game" => o.folders.game = value.into(),
                "--private" => o.folders.private = value.into(),
                "--archive" => o.folders.archive = value.into(),
                "--fonts" => o.folders.fonts = value.into(),
                "--menu" => o.folders.menu = value.into(),
                "--part" => o.part = Some(number!()),
                "--verify-part" => o.verify_part = Some(value.clone()),
                "--lobby-script" => o.lobby_script = Some(value.into()),
                "--pause-script" => o.pause_script = Some(value.into()),
                "--script-epoch" => o.script_epoch = number!(),
                "--over-at" => {
                    let (epoch, step) =
                        value.split_once(':').ok_or("--over-at needs EPOCH:STEP")?;
                    let number = |n: &str| n.parse().map_err(|_| format!("--over-at: {n}"));
                    o.over_at = Some((number(epoch)? as usize, number(step)?));
                }
                "--skulls" => o.skulls = number!(),
                "--resume" => o.resume = Some(value.into()),
                "--film" => o.film = Some(value.into()),
                "--save-forge-at" => o.save_forge_at = number!(),
                "--checkpoint-at" => o.checkpoint_at = number!(),
                "--menu-at" => o.menu_at = number!(),
                "--log-turns" => o.log_turns = Some(value.into()),
                "--log" => o.log = Some(value.into()),
                "--mode" => o.start.mode = number!(),
                "--map" => o.start.map = number!(),
                "--players" => o.start.players = number!(),
                "--variant" => o.start.variant = (!value.is_empty()).then(|| value.clone()),
                "--layout" => o.start.layout = Some(value.clone()),
                "--difficulty" => o.start.difficulty = number!(),
                "--mission" => o.start.mission = number!(),
                "--insertion" => o.start.insertion = number!(),
                "--seed" => o.start.seed = Some(number!()),
                "--width" => size.get_or_insert((settings.width, settings.height)).0 = number!(),
                "--height" => size.get_or_insert((settings.width, settings.height)).1 = number!(),
                "--quality" => settings.quality = number!(),
                "--fov" => settings.field_of_view = number!(),
                "--input" => o.input = Some(value.into()),
                "--end-tick" => o.end_tick = number!(),
                "--seconds" => o.seconds = number!(),
                "--frames" => o.frames = value.into(),
                "--graphics-thread" => {
                    o.graphics_thread = match value.as_str() {
                        "auto" => None,
                        "on" => Some(true),
                        "off" => Some(false),
                        _ => return Err(format!("{word} is auto, on or off, not {value}")),
                    };
                }
                "--screen-mode" => {
                    o.screen_mode = value.parse().map_err(|e: hn_abi::HostError| e.0)?;
                }
                "--shots" => {
                    o.shots = value
                        .split(',')
                        .map(|n| n.trim().parse())
                        .collect::<Result<_, _>>()
                        .map_err(|_| format!("--shots: {value} is not a list of numbers"))?;
                }
                _ => return Err(format!("not understood: {word}")),
            }
        }
        let settings = &mut o.table.settings;
        if o.window {
            if o.request.is_none() {
                o.exact_size = size.is_some();
                size = Some(size.unwrap_or((3840, 2160)));
                settings.smooth = true;
            }
            if !o.shots.is_empty() {
                return Err("--shots are for matches without a window".into());
            }
        }
        if o.film.is_some() && o.engine != "halo3" {
            return Err("only Halo 3's films can be shown yet".into());
        }
        if o.film.is_some() {
            // The film has its own map, mode and players inside. What counts here is that one person watches: only a
            // mission may have one, and two would see the same player twice.
            let start = &mut o.start;
            (start.mode, start.map, start.players) = (1, 70, 1);
            (start.variant, start.layout) = (None, None);
        }
        if let Some((width, height)) = size {
            (settings.width, settings.height) = (width, height);
        }
        if !o.shots.is_empty() && o.frames.as_os_str().is_empty() {
            return Err("--shots needs --frames".into());
        }
        o.mute = o.silent || o.request.as_ref().is_some_and(|r| r.volume.is_none());
        // Also when muted: the speakers are off then (`uses_silent_audio`), or `hn_audio` turns the sound down. An engine
        // that is told 0 mixes nothing, and no muted run could show that a game has sound.
        settings.volume = Some(o.volume);
        for (name, folder) in o.folders.all() {
            if !folder.is_absolute() {
                return Err(format!("{name} needs a full path"));
            }
        }
        for (name, place) in [
            ("--private", Some(&o.folders.private)),
            ("--log", o.log.as_ref()),
            ("--log-turns", o.log_turns.as_ref()),
            (
                "--frames",
                Some(&o.frames).filter(|f| !f.as_os_str().is_empty()),
            ),
        ] {
            if let Some(place) = place {
                may_write(name, place, &o.folders.game)?;
            }
        }
        hn_present::Setup::set_default_log_room(if o.log.is_some() { 1 << 18 } else { 0 });
        Ok(o)
    }
    /// Whether sound should go to the silent output instead of speakers.
    pub fn uses_silent_audio(&self) -> bool {
        self.silent || self.quiet_speakers || (!self.window && self.mute)
    }
}

/// A default match of each game, for words that change it.
fn first(engine: &str) -> Result<MatchOptions, String> {
    let of = |title, mode, map, variant: Option<&str>| MatchOptions {
        title,
        mode,
        map,
        variant: variant.map(Into::into),
        ..presets::guardian_2p().0
    };
    let slayer = Some("game_variants/01_slayer.bin");
    Ok(match engine {
        "halo1" => of(Title::Halo1, 3, 20, slayer),
        "halo2" => of(Title::Halo2, 3, 44, slayer),
        "groundhog" => hn_groundhog::lockdown_slayer_2p(),
        "halo3" => presets::guardian_2p().0,
        "halo3odst" => of(Title::Halo3Odst, 1, 166, None),
        "haloreach" => of(Title::HaloReach, 1, 178, None),
        "halo4" => hn_h4::presets::haven_slayer_2p(),
        _ => return Err(format!("no game is called {engine:?}")),
    })
}

/// Refuses a place to write in that belongs to somebody else: the collection, Halo Couch's folders with the player's saves, and
/// his other games. Links are followed, and parts that are not there yet are kept as they are.
fn may_write(name: &str, place: &Path, game: &Path) -> Result<(), String> {
    fn resolve(path: &Path) -> Result<PathBuf, String> {
        if path.components().any(|c| c == Component::ParentDir) {
            return Err(format!("{}: a path without .. is needed", path.display()));
        }
        match path.canonicalize() {
            Ok(real) => Ok(real),
            // A link to nowhere would be followed later.
            Err(_) if path.is_symlink() => Err(format!("{} leads nowhere", path.display())),
            Err(_) => match (path.parent(), path.file_name()) {
                (Some(above), Some(last)) => Ok(resolve(above)?.join(last)),
                _ => Ok(path.to_owned()),
            },
        }
    }
    // This disk takes capital and small letters for the same.
    let small = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let full = std::path::absolute(place).map_err(|e| format!("{name}: {e}"))?;
    let real = resolve(&full).map_err(|e| format!("{name}: {e}"))?;
    let desktop = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Desktop");
    let theirs = [
        desktop.join("Games"),
        desktop.join("Projects/Halo"),
        game.to_owned(),
    ];
    // A Halo Couch link counts even when it leads nowhere: the player's saves stay there after the app itself has moved.
    let couch = |f: &Path| f.join("Halo Couch.app").symlink_metadata().is_ok();
    let taken = theirs
        .iter()
        .filter(|f| f.is_absolute())
        .filter_map(|f| resolve(f).ok())
        .any(|f| small(&real).starts_with(small(&f)))
        || real.ancestors().any(couch);
    match taken {
        true => Err(format!(
            "{name}: {} belongs to Halo Couch or to the games, which are only read",
            place.display()
        )),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &str) -> Result<Options, String> {
        let words: Vec<String> = words.split(' ').map(String::from).collect();
        Options::read(&words)
    }

    #[test]
    fn each_game_has_a_first_match() {
        for engine in hn_menu::ENGINES {
            let o = read(&format!("--engine {engine} --game /g --mute --players 3")).unwrap();
            assert_eq!((o.engine.as_str(), o.start.players), (engine, 3));
        }
        assert!(read("--engine halo5 --game /g --mute").is_err());
        assert!(read("--engine halo4 --game /g --mute --film /p/a.film").is_err());
    }

    #[test]
    fn nothing_is_written_among_the_players_own_games() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let couch = home.join("Desktop/Projects/Halo");
        let words = |name: &str, place: PathBuf| {
            let all = ["--game", "/g", "--mute", name].map(String::from);
            Options::read(&[&all[..], &[place.to_string_lossy().into_owned()]].concat())
        };
        for name in ["--log", "--log-turns", "--frames", "--private"] {
            for place in [
                couch.join("a.csv"),
                couch.join("not there/a.csv"),
                home.join("Desktop/Games/a.csv"),
                home.join("desktop/GAMES/a.csv"),
                home.join("Desktop/Projects/prev Pan Fix/../Halo/a.csv"),
                PathBuf::from("/g/a.csv"),
            ] {
                let why = words(name, place.clone()).unwrap_err();
                assert!(why.starts_with(name), "{}: {why}", place.display());
            }
            assert!(words(name, std::env::temp_dir().join("hn/a.csv")).is_ok());
        }
        // A link does not hide it, and the folder of a copy of Halo Couch counts too.
        let own = std::env::temp_dir().join(format!("hn-options-{}", std::process::id()));
        std::fs::create_dir_all(own.join("copy/Halo Couch.app")).unwrap();
        std::os::unix::fs::symlink(own.join("copy"), own.join("link")).unwrap();
        for place in ["copy/a", "link/a"] {
            assert!(words("--log", own.join(place)).is_err(), "{place}");
        }
        std::fs::remove_dir_all(own).unwrap();
    }

    #[test]
    fn a_halo_couch_link_that_leads_nowhere_still_protects_the_saves() {
        let own = std::env::temp_dir().join(format!("hn-options-broken-{}", std::process::id()));
        std::fs::create_dir_all(own.join("halo/runtime")).unwrap();
        let couch = own.join("halo/Halo Couch.app");
        std::os::unix::fs::symlink(own.join("gone/Halo Couch.app"), &couch).unwrap();
        assert!(couch.is_symlink() && !couch.exists());
        let game = Path::new("/g");
        for place in ["halo/a", "halo/runtime", "halo/runtime/new"] {
            let refused = may_write("--private", &own.join(place), game).is_err();
            assert!(refused, "{place}");
        }
        assert!(may_write("--private", &own.join("ours"), game).is_ok());
        std::fs::remove_dir_all(own).unwrap();
    }

    #[test]
    fn a_match_from_words() {
        let o =
            read("--game /g --mute --players 4 --width 1920 --height 1080 --shots 5,9 --frames /f")
                .unwrap();
        assert_eq!((o.start.players, o.table.settings.width), (4, 1920));
        assert_eq!((&o.shots, o.table.settings.volume), (&vec![5, 9], Some(80)));
        assert!(o.mute && o.uses_silent_audio());
        let o = read("--game /g --window").unwrap();
        assert_eq!(
            (o.table.settings.width, o.table.settings.height),
            (3840, 2160)
        );
        assert!(o.table.settings.smooth && o.table.settings.volume.is_some());
        assert!(!o.exact_size);
        assert!(
            read("--game /g --window --width 1920 --height 1080")
                .unwrap()
                .exact_size
        );
        let o = read("--game /g --mute --players 4 --film /p/a.film").unwrap();
        assert_eq!(
            (o.start.mode, o.start.players, o.start.variant),
            (1, 1, None)
        );
        for (word, wanted) in [("auto", None), ("on", Some(true)), ("off", Some(false))] {
            let o = read(&format!("--game /g --mute --graphics-thread {word}")).unwrap();
            assert_eq!(o.graphics_thread, wanted, "{word}");
        }
        assert_eq!(read("--game /g --mute").unwrap().graphics_thread, None);
        for wrong in [
            "--mute",
            "--game g",
            "--game /g --map x",
            "--game /g --what 1",
            "--game /g --shots 5",
            "--game /g --mute --graphics-thread yes",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_match_is_strict_only_when_told_so() {
        assert!(!read("--game /g").unwrap().strict, "a double click");
        assert!(!read("--game /g --window").unwrap().strict);
        assert!(read("--game /g --mute --strict").unwrap().strict);
    }

    #[test]
    fn cli_mute_silences_windowed_request_in_either_order() {
        let dir = std::env::temp_dir().join(format!("hn-mute-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let req_path = dir.join("match.json");
        let base = LaunchRequest {
            kind: hn_menu::Kind::Match,
            game: "halo3".into(),
            mode: Some(3),
            map: Some(70),
            insertion: 0,
            mission: 0,
            difficulty: 1,
            skulls: 0,
            variant: Some("01_slayer.bin".into()),
            layout: None,
            players: vec![hn_menu::SeatRequest {
                called: None,
                controller: 0,
                name: "Pad".into(),
                twin: 0,
                kind: None,
                ids: vec![],
                team: None,
                view: hn_menu::View {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2,
                },
                style: hn_menu::PadStyle::default(),
            }],
            picture: hn_menu::Picture {
                width: 1920,
                height: 1080,
                hz: 120,
                quality: 2,
                field_of_view: 90,
            },
            volume: Some(80),
            collection: "/g".into(),
            private: "/p".into(),
            film: None,
            resume: None,
            output: Default::default(),
        };
        std::fs::write(&req_path, base.to_json().unwrap()).unwrap();
        let p = req_path.display();
        for args in [
            format!("--request {p} --window --mute"),
            format!("--mute --request {p} --window"),
        ] {
            let o = read(&args).unwrap();
            assert!(o.silent && o.mute && o.uses_silent_audio(), "{args}");
        }
        let o = read(&format!("--request {p} --window")).unwrap();
        assert!(!o.silent && !o.mute && !o.uses_silent_audio() && o.volume == 80);
        let none = dir.join("0.json");
        let zero = LaunchRequest {
            volume: None,
            ..base
        };
        std::fs::write(&none, zero.to_json().unwrap()).unwrap();
        let o = read(&format!("--request {} --window", none.display())).unwrap();
        assert!(!o.silent && o.mute && !o.uses_silent_audio() && o.volume == 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

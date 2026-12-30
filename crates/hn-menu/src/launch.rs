//! The finished choice, for the part of the app that starts a match. Plain data without a word about any one game:
//! everything a game needs to know is a number or a file from its own list.
use crate::{ENGINES, Film, MatchPlan, Options, PadStyle, Places, Progress, places::creation_key};
use hn_abi::services::{MatchOptions, Title};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Match,
    Forge,
    Film,
}

/// Where the menu is seen and heard. The match goes to the same place.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    /// macOS' number of the screen. It holds for as long as the screen is connected.
    pub screen: Option<u32>,
    /// `None`: wherever the Mac plays.
    pub sound: Option<Sound>,
}
/// hn-audio's `device::State`, for the match to go on with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sound {
    pub screen: Option<String>,
    #[serde(default)]
    pub speakers: bool,
    pub free: bool,
    pub mac: String,
}

/// The screen the match will be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    /// Pixels.
    pub width: usize,
    pub height: usize,
    pub hz: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// 60 or 120.
    pub hz: u32,
    /// 0 to 2.
    pub quality: u8,
    /// Degrees.
    pub field_of_view: u32,
}

/// A controller's kind in a file, by [`hn_input::Kind::name`].
mod pad_kind {
    use hn_input::Kind;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(kind: &Option<Kind>, to: S) -> Result<S::Ok, S::Error> {
        match kind {
            Some(kind) => to.serialize_str(kind.name()),
            None => to.serialize_none(),
        }
    }
    /// One that is not known here counts as not told.
    pub fn deserialize<'a, D: Deserializer<'a>>(from: D) -> Result<Option<Kind>, D::Error> {
        let name = Option::<String>::deserialize(from)?;
        Ok(name.and_then(|name| Kind::ALL.into_iter().find(|k| k.name() == name)))
    }
}

/// One player's part of the picture, in quarters: 2 is the whole width or height.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub height: u8,
}

/// Where each player looks. Every engine divides the picture itself, by the number of players, and today's app has no
/// setting for it either: two share it one above the other, three have the first on top, four have a quarter each.
pub fn split_screen(players: usize) -> Vec<View> {
    let view = |x, y, width, height| View {
        x,
        y,
        width,
        height,
    };
    match players {
        1 => vec![view(0, 0, 2, 2)],
        2 => vec![view(0, 0, 2, 1), view(0, 1, 2, 1)],
        3 => vec![view(0, 0, 2, 1), view(0, 1, 1, 1), view(1, 1, 1, 1)],
        4 => vec![
            view(0, 0, 1, 1),
            view(1, 0, 1, 1),
            view(0, 1, 1, 1),
            view(1, 1, 1, 1),
        ],
        _ => vec![],
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatRequest {
    /// The controller's place in hn-input, 0 to 3.
    pub controller: u8,
    /// What the player is called in the match. `None`: "Player 1" to "Player 4".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub called: Option<String>,
    /// The controller's name, and which one of those with that name: the match is another program, and finds it by these.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub twin: usize,
    /// What it is, as hn-input knows it: many names do not say so. `None`: the name has to tell.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "pad_kind")]
    pub kind: Option<hn_input::Kind>,
    /// Its serial number or address, where it tells one: [`hn_input::DeviceInfo::ids`]. Surer than its name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
    /// 0 to 7. `None` when everyone is alone, or on the same side.
    pub team: Option<u8>,
    pub view: View,
    pub style: PadStyle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRequest {
    pub kind: Kind,
    /// The engine's folder in the collection, such as `halo4`.
    pub game: String,
    /// The engine's own numbers: 1 campaign, 2 Spartan Ops, 3 multiplayer and Forge, 5 Firefight. The first two are
    /// `None` for a film, which has them inside.
    pub mode: Option<i32>,
    pub map: Option<i32>,
    pub insertion: i32,
    pub mission: i32,
    /// 0 easy to 3 legendary.
    pub difficulty: i32,
    /// Bits of [`SKULLS`](crate::SKULLS). 0 outside campaigns.
    pub skulls: u64,
    /// Rule file, relative to the game's folder.
    pub variant: Option<String>,
    /// Layout file, relative to the game's folder, or to `private` when it starts with `Creations/`.
    pub layout: Option<String>,
    /// In player order, one to four.
    pub players: Vec<SeatRequest>,
    pub picture: Picture,
    /// 1 to 100. `None` is silent.
    pub volume: Option<u8>,
    /// The collection's folder. Only read.
    pub collection: PathBuf,
    /// The private folder. All saves, films and Forge maps go in here.
    pub private: PathBuf,
    /// The film to show, inside `private`.
    pub film: Option<PathBuf>,
    /// The saved game to go on with, inside `private`. Only for campaigns.
    #[serde(default)]
    pub resume: Option<PathBuf>,
    #[serde(default)]
    pub output: Output,
}

/// A controller, as another program can find it again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Holder {
    pub name: String,
    pub twin: usize,
    pub ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none", with = "pad_kind")]
    pub kind: Option<hn_input::Kind>,
}

/// What a match leaves for the lobby: [`Places::leave`] and [`Places::take_left`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ended {
    /// Who held which controller at the end, in player order.
    pub seats: Vec<Holder>,
    /// The game ended it itself: a finished mission, not players who left.
    pub completed: bool,
}

fn title(game: &str) -> Option<Title> {
    Some(match game {
        "halo1" => Title::Halo1,
        "halo2" => Title::Halo2,
        "groundhog" => Title::Groundhog,
        "halo3" => Title::Halo3,
        "halo3odst" => Title::Halo3Odst,
        "haloreach" => Title::HaloReach,
        "halo4" => Title::Halo4,
        _ => return None,
    })
}

/// A plain file name below a folder, as today's match host allows it.
fn plain(path: &str) -> bool {
    !path.is_empty()
        && path.len() < 210
        && !path.starts_with('/')
        && !path.contains("..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_ -()./".contains(&b))
}

fn full(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|c| c == Component::ParentDir)
}

pub(crate) fn picture(o: &Options, screen: Screen) -> Picture {
    let (width, height) = o.render_size(screen.width, screen.height);
    let automatic = if screen.hz >= 110 { 120 } else { 60 };
    Picture {
        width: width as u32,
        height: height as u32,
        hz: o.fps.map_or(automatic, |n| n as u32),
        quality: o.quality as u8,
        field_of_view: o.fov as u32,
    }
}

impl LaunchRequest {
    /// `controllers`: which one each player holds, in player order.
    pub fn for_match(
        plan: &MatchPlan,
        controllers: &[usize],
        places: &Places,
        screen: Screen,
    ) -> Result<Self, String> {
        let plan = plan.fitted(controllers.len())?;
        let (mode, rule, level) = (plan.mode(), plan.rule(), plan.level());
        let file = |name: &str| (!name.is_empty()).then(|| name.to_owned());
        let teams = rule.team.then(|| plan.team_order(controllers.len()));
        let mut request = Self::new(&plan.game().id, &plan.options, controllers, places, screen);
        request.kind = if mode.id == "forge" {
            Kind::Forge
        } else {
            Kind::Match
        };
        request.mode = Some(mode.mode);
        request.map = Some(level.id);
        request.insertion = level.insertion.max(0);
        request.mission = rule.mission.max(-1);
        request.difficulty = if mode.is_coop() {
            plan.options.difficulty as i32
        } else {
            1
        };
        request.skulls = plan.skulls();
        request.variant = file(&rule.file);
        request.layout = file(&plan.layout().file);
        for (i, seat) in request.players.iter_mut().enumerate() {
            seat.team = teams.map(|order| order.as_bytes()[i] - b'0');
        }
        request.check()?;
        request.check_files(places)?;
        Ok(request)
    }

    /// The film's own header says which map, mode and rules it was. The first player steers.
    pub fn for_film(
        film: &Film,
        options: &Options,
        controllers: &[usize],
        places: &Places,
        screen: Screen,
    ) -> Result<Self, String> {
        let first = controllers.get(..1).ok_or("Join with a controller.")?;
        let mut request = Self::new(&film.game, options, first, places, screen);
        request.kind = Kind::Film;
        request.film = Some(film.file.clone());
        request.check()?;
        request.check_files(places)?;
        Ok(request)
    }

    fn new(
        game: &str,
        options: &Options,
        controllers: &[usize],
        places: &Places,
        screen: Screen,
    ) -> Self {
        let mut o = options.clone();
        o.normalize();
        let views = split_screen(controllers.len());
        let players = controllers.iter().zip(views).zip(&o.pads);
        Self {
            kind: Kind::Match,
            game: game.into(),
            mode: None,
            map: None,
            insertion: 0,
            mission: -1,
            difficulty: 1,
            skulls: 0,
            variant: None,
            layout: None,
            players: players
                .map(|((&controller, view), style)| SeatRequest {
                    controller: controller as u8,
                    called: None,
                    name: String::new(),
                    twin: 0,
                    kind: None,
                    ids: vec![],
                    team: None,
                    view,
                    style: style.clone(),
                })
                .collect(),
            picture: picture(&o, screen),
            volume: (o.volume > 0).then_some(o.volume as u8),
            collection: places.game().into(),
            private: places.private().into(),
            film: None,
            resume: None,
            output: Output::default(),
        }
    }

    /// This request, going on with a saved game. The saved game decides about difficulty and skulls, and the players
    /// have to be as many as it was saved with: the engine has a place for each of them in it.
    pub fn going_on(mut self, saved: &Progress, places: &Places) -> Result<Self, String> {
        if self.players.len() != saved.players {
            let s = if saved.players == 1 { "" } else { "s" };
            return Err(format!(
                "This was saved with {} player{s}. Join with as many, or start the mission again.",
                saved.players
            ));
        }
        self.insertion = saved.insertion;
        self.mission = saved.mission;
        self.difficulty = saved.difficulty;
        self.skulls = saved.skulls;
        self.resume = Some(places.saved_game(&saved.file()));
        self.check()?;
        self.check_files(places)?;
        Ok(self)
    }

    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }
    /// Reads and checks one. Whether its files are there is for [`Self::check_files`].
    pub fn from_json(text: &str) -> Result<Self, String> {
        let request: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        request.check()?;
        Ok(request)
    }

    /// The limits of today's match host, and that everything belongs together.
    pub fn check(&self) -> Result<(), String> {
        let p = &self.picture;
        let film = self.kind == Kind::Film;
        let count = self.players.len();
        let mode = self.mode.unwrap_or(0);
        let mut places: Vec<_> = self.players.iter().map(|s| s.controller).collect();
        places.sort_unstable();
        places.dedup();
        let views: Vec<_> = self.players.iter().map(|s| s.view).collect();
        let teams = self.players.iter().filter(|s| s.team.is_some()).count();
        let saved_layout = |name: &str| {
            name.strip_prefix("Creations/").is_none_or(|file| {
                creation_key(file).as_deref()
                    == Some(&format!("{}-{}", self.game, self.map.unwrap_or(-1)))
            })
        };
        for (fine, what) in [
            (ENGINES.contains(&self.game.as_str()), "game"),
            ((1..=4).contains(&count), "number of players"),
            (
                places.len() == count && places.iter().all(|&c| c < 4),
                "controllers",
            ),
            (views == split_screen(count), "split screen"),
            (teams == 0 || teams == count, "teams"),
            (
                self.players.iter().all(|s| s.team.is_none_or(|t| t < 8)),
                "teams",
            ),
            (film == self.film.is_some(), "film"),
            (film == self.mode.is_none(), "mode"),
            (film == self.map.is_none(), "map"),
            (film || matches!(mode, 1 | 2 | 3 | 5), "mode"),
            (self.kind != Kind::Forge || mode == 3, "Forge"),
            (mode != 3 || self.variant.is_some(), "rules"),
            (self.map.is_none_or(|m| (0..=230).contains(&m)), "map"),
            ((-1..=50).contains(&self.mission), "mission"),
            ((0..=30).contains(&self.insertion), "starting point"),
            ((0..=3).contains(&self.difficulty), "difficulty"),
            (self.skulls & !crate::skulls_of(&self.game) == 0, "skulls"),
            (self.skulls == 0 || mode == 1, "skulls"),
            (self.variant.iter().all(|n| plain(n)), "name of the rules"),
            (
                self.layout.iter().all(|n| plain(n) && saved_layout(n)),
                "name of the layout",
            ),
            ((640..=5120).contains(&p.width), "width"),
            ((360..=2880).contains(&p.height), "height"),
            (matches!(p.hz, 60 | 120), "frame rate"),
            (p.quality <= 2, "quality"),
            ((60..=110).contains(&p.field_of_view), "field of view"),
            (self.volume.is_none_or(|v| (1..=100).contains(&v)), "volume"),
            (full(&self.collection) && full(&self.private), "folders"),
            (
                self.film
                    .iter()
                    .all(|f| full(f) && f.starts_with(&self.private)),
                "place of the film",
            ),
            (
                self.resume
                    .iter()
                    .all(|f| full(f) && f.starts_with(&self.private)),
                "place of the saved game",
            ),
            (
                self.resume.is_none() || self.kind == Kind::Match && mode == 1,
                "saved game",
            ),
        ] {
            if !fine {
                return Err(format!("Unsupported match settings: {what}."));
            }
        }
        Ok(())
    }

    /// The rule file on this Mac.
    pub fn variant_file(&self) -> Option<PathBuf> {
        let name = self.variant.as_ref()?;
        Some(self.collection.join(&self.game).join(name))
    }
    /// The layout file on this Mac: the game's own, or one of our Forge maps.
    pub fn layout_file(&self) -> Option<PathBuf> {
        let name = self.layout.as_ref()?;
        Some(if name.starts_with("Creations/") {
            self.private.join(name)
        } else {
            self.collection.join(&self.game).join(name)
        })
    }
    /// Is everything there? Ours must also lie in the private folder once links are followed.
    pub fn check_files(&self, places: &Places) -> Result<(), String> {
        if self.private != places.private() || self.collection != places.game() {
            return Err("This request is for other folders.".into());
        }
        let engine = self.collection.join(&self.game);
        let engine = engine.join(format!("{}.dll", self.game));
        let files = [
            self.variant_file(),
            self.layout_file(),
            self.film.clone(),
            self.resume.clone(),
        ];
        for file in files.into_iter().flatten().chain([engine]) {
            let ours = file.starts_with(&self.private);
            // A saved game is written again and again, so it may not even be a link to one of ours.
            let linked = self.resume.as_ref() == Some(&file) && file.is_symlink();
            if !file.is_file() || linked || (ours && !places.holds(&file)) {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                return Err(format!("Couldn’t find {name}."));
            }
        }
        Ok(())
    }

    /// The part that `hn-abi`'s start options have room for. They have none for skulls, films, teams and the picture:
    /// whoever starts the match takes those from here. Refuses to drop skulls or a film in silence.
    pub fn match_options(&self) -> Result<MatchOptions, String> {
        let (Some(title), Some(mode), Some(map)) = (title(&self.game), self.mode, self.map) else {
            return Err("A film has no start options.".into());
        };
        if self.skulls != 0 {
            return Err("The start options have no place for skulls yet.".into());
        }
        Ok(MatchOptions {
            title,
            mode,
            map,
            players: self.players.len() as u32,
            difficulty: self.difficulty,
            insertion: self.insertion,
            mission: self.mission,
            variant: self.variant.clone(),
            layout: self.layout.clone(),
            seed: None,
        })
    }
}

//! The menu: which page is open, what is chosen, what a press does. Ported from Halo Couch's `lobby/src/room.rs`, and
//! arranged anew for a couch: one gold thing at a time, and it is always what the confirm button does.
use crate::{
    Connecting, Device, Film, Fits, HOLD, InputAction, LaunchRequest, MatchField, MatchPlan,
    Options, PadLabels, PadStyle, Party, Places, Progress, Screen,
};
use hn_input::{
    Control as Button,
    finding::Spot,
    pairing::{Bluetooth, Effect, Event, Method},
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ScreenPage {
    #[default]
    Lobby,
    /// The choices that are not on the lobby itself.
    More,
    Chooser(MatchField),
    Opponents,
    Settings,
    Controls,
    Keyboard,
    Match,
    Films,
    /// How to connect a controller.
    Connect,
    /// Who sits where is being chosen anew.
    ChangePlaces,
    /// The first start: what macOS is going to ask.
    Setup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    Game(usize),
    Field(MatchField),
    Next(MatchField, isize),
    Choice(usize),
    /// One of [`Room::shelves`].
    Shelf(Shelf),
    /// Keeps the map under the cursor among the favourites, or no longer.
    Favourite,
    Opponent(usize),
    Opponents,
    Row(usize),
    Play,
    /// Go on with the mission that was left.
    Continue,
    More,
    Settings,
    Controls,
    Close,
    Random,
    ToggleExtras,
    Films,
    Film(usize),
    Seat(usize),
    Remove(usize),
    ChangePlaces,
    Connect,
    /// One of [`Method::ALL`].
    Method(usize),
    RetryXbox,
    /// Connect this very one, which is calling. Its place in the row may be another one's in the next moment.
    Caller(Spot),
    Tab(usize),
    Name,
    Key(crate::Key),
    Inspect,
    InspectSettings,
    Page(isize),
    Resume,
    Restart,
    Finish,
    Volume,
    /// Louder or quieter, during a match.
    Louder(isize),
    Adjust(usize, isize),
    SaveMap,
    /// On to the lobby from the first page.
    SetUp,
    /// Have macOS ask about Bluetooth now.
    AskBluetooth,
    /// The button on the screen that says preparing failed. [`Desk`](crate::Desk) acts on it, the menu does not.
    TryAgain,
    Quit,
}

/// The pages of the map picker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shelf {
    Recent,
    Favourites,
    #[default]
    All,
    /// Built in Forge, or there to build on.
    Forge,
}
impl Shelf {
    pub fn name(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Favourites => "Favorites",
            Self::All => "All",
            Self::Forge => "Forge",
        }
    }
}

/// The lines of the settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Resolution,
    Graphics,
    FrameRate,
    FieldOfView,
    Volume,
    Sound,
    Restore,
    Quit,
}
impl Setting {
    pub const ALL: [Self; 8] = [
        Self::Resolution,
        Self::Graphics,
        Self::FrameRate,
        Self::FieldOfView,
        Self::Volume,
        Self::Sound,
        Self::Restore,
        Self::Quit,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Resolution => "Resolution",
            Self::Graphics => "Graphics",
            Self::FrameRate => "Frame rate",
            Self::FieldOfView => "Field of view",
            Self::Volume => "Volume",
            Self::Sound => "Sound",
            Self::Restore => "Reset settings",
            Self::Quit => "Quit Halo",
        }
    }
    /// It is done, not changed, and only by holding the button.
    pub fn is_held(self) -> bool {
        matches!(self, Self::Restore | Self::Quit)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Refresh,
    Launch,
    /// Start the saved mission: [`Room::continue_request`].
    Continue,
    Leave,
    Restart,
    Erase(usize),
    Resume,
    /// Play this one of [`Room::films`].
    Watch(usize),
    /// Keep the settings: [`Places::remember`].
    Save,
    /// The volume of the match that runs, 0 to 100.
    Volume(u8),
    /// Ask the game for a copy of the Forge map.
    SaveMap,
    /// For [`hn_input::Native::carry_out`].
    Controllers(Effect),
    /// `true`: everybody stands up, and the first to press is player 1. `false`: done. For [`hn_input::Hub`].
    Reorder(bool),
    /// The page about macOS's questions was read.
    SetUp,
    /// Keep [`Connecting::kept`]: [`Places::remember_controllers`].
    Remember,
    Quit,
}

/// Something that takes effect only when its button stays down.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Holding {
    zone: Zone,
    player: usize,
    since: f64,
    /// Which seats had no controller then.
    without: [bool; 4],
}

/// Places are being chosen anew.
#[derive(Clone, Debug)]
struct Reorder {
    since: f64,
    /// hn-input has taken the places away.
    stood_up: bool,
    /// Said that it is over, and waiting for those who pressed nothing.
    ended: bool,
    /// Who sat where, with their settings, which go with them.
    before: Vec<(Device, PadStyle, Option<String>)>,
}
/// Whoever has pressed nothing by then stays where they are.
const REORDER: f64 = 20.;

#[derive(Clone, Debug)]
pub struct Room {
    pub plan: MatchPlan,
    pub party: Party,
    pub(crate) cards: crate::ui::live::Cards,
    pub connecting: Connecting,
    pub page: ScreenPage,
    /// What is selected on the lobby.
    pub focus: Zone,
    /// Which of [`Self::actions`] is selected on any other page.
    pub cursor: usize,
    pub shelf: Shelf,
    pub seat: usize,
    pub names: crate::Names,
    pub typing: Option<crate::Typing>,
    pub(crate) inspection: Option<crate::inspect::Inspection>,
    pub(crate) vibration: [f64; 4],
    /// Every game's saved films, newest first: [`Places::films`].
    pub films: Vec<Film>,
    /// The missions to go on with, newest first: [`Places::progress`].
    pub progress: Vec<Progress>,
    pub notice: String,
    pub notice_until: f64,
    pub in_game: bool,
    pub stopping: bool,
    pub show_menu: bool,
    /// A saved film is shown, not the match that is chosen: which map and rules it has, only the film itself knows.
    pub film: bool,
    pub busy_text: String,
    pub saving_map: bool,
    /// Another app is in front of the match.
    pub away: bool,
    /// The device that is heard.
    pub sound: String,
    /// The keyboard was used last, so the page names keys.
    pub keys: bool,
    /// The chosen match has just been played.
    pub played: bool,
    pub last_input_pad: Option<Device>,
    pub hover: Option<Zone>,
    pub now: f64,
    pub commands: Vec<Command>,
    /// The page a chooser goes back to.
    opener: ScreenPage,
    holding: Option<Holding>,
    /// Since when somebody holds "back" to stop the match that loads.
    cancelling: Option<f64>,
    /// Start was pressed. It starts as soon as nobody is joining.
    starting: bool,
    reorder: Option<Reorder>,
    /// Whose empty battery was spoken of.
    warned: [bool; 4],
    /// Since when a match's menu is open, and which player opened it. `None`: a controller that went away did.
    opened: Option<(f64, Option<usize>)>,
}
/// So long a match's menu listens only to the player who opened it. The others are still pressing buttons for the game.
const STILL_PLAYING: f64 = 1.;

/// Lines of a long list on one screen.
pub(crate) const PAGE: isize = 9;
/// Pictures side by side in the map picker, and rows of them on one screen.
pub(crate) const COLUMNS: usize = 4;
pub(crate) const ROWS: usize = 3;
pub(crate) const SKULL_COLUMNS: usize = 3;
pub(crate) const SKULL_ROWS: usize = 5;

fn cycle(index: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    ((index % count) as isize + delta % (count as isize)).rem_euclid(count as isize) as usize
}
fn random(below: usize) -> usize {
    use std::hash::{BuildHasher, RandomState};
    // Every `RandomState` starts from other numbers.
    RandomState::new().hash_one(below) as usize % below.max(1)
}
fn on(enabled: bool) -> String {
    if enabled { "On" } else { "Off" }.into()
}

fn drift_step(dead_zone: i32) -> i32 {
    (dead_zone.clamp(0, 30) + 9) / 10
}

impl Room {
    pub fn new(plan: MatchPlan) -> Self {
        Self {
            plan,
            cards: Default::default(),
            party: Party::new(),
            connecting: Connecting::default(),
            page: ScreenPage::Lobby,
            focus: Zone::Play,
            cursor: 0,
            shelf: Shelf::All,
            seat: 0,
            names: Default::default(),
            typing: None,
            inspection: None,
            vibration: [0.; 4],
            films: vec![],
            progress: vec![],
            notice: String::new(),
            notice_until: 0.,
            in_game: false,
            stopping: false,
            show_menu: false,
            film: false,
            busy_text: String::new(),
            saving_map: false,
            away: false,
            sound: String::new(),
            keys: false,
            played: false,
            last_input_pad: None,
            hover: None,
            now: 0.,
            commands: Vec::new(),
            opener: ScreenPage::Lobby,
            holding: None,
            cancelling: None,
            starting: false,
            reorder: None,
            warned: [false; 4],
            opened: None,
        }
    }
    // The collection supplies live computer enemies in these modes. A blank
    // multiplayer seat is never a stand-in for an AI player.
    pub fn ai_modes(&self) -> Vec<(usize, usize)> {
        ["firefight", "spartan-ops", "campaign"]
            .into_iter()
            .flat_map(|kind| {
                self.plan
                    .data
                    .games
                    .iter()
                    .enumerate()
                    .rev()
                    .filter_map(move |(title, game)| {
                        game.modes
                            .iter()
                            .position(|m| m.id == kind && m.is_coop())
                            .map(|mode| (title, mode))
                    })
            })
            .collect()
    }
    pub fn solo(&self) -> bool {
        self.party.seats.len() == 1 && self.party.ready()
    }
    /// Alone in a mode without computer enemies: they are one press away. Forge needs none.
    pub fn offers_opponents(&self) -> bool {
        self.solo() && !self.plan.supports_ai() && self.plan.mode().id != "forge"
    }
    /// The checkpoint of the chosen mission.
    pub fn chosen_checkpoint(&self) -> Option<&Progress> {
        let (game, map) = (&self.plan.game().id, self.plan.level().id);
        let campaign = self.plan.mode().mode == 1;
        let mut saved = self.progress.iter();
        saved.find(|p| campaign && p.game == *game && p.map == map)
    }
    /// What "Continue" is about: the chosen mission, or else the one played last in the chosen game.
    pub fn resumable(&self) -> Option<&Progress> {
        let game = &self.plan.game().id;
        let last = || self.progress.iter().find(|p| p.game == *game);
        self.chosen_checkpoint().or_else(last)
    }
    /// Its name.
    pub fn resumable_name(&self) -> Option<&str> {
        let saved = self.resumable()?;
        let campaigns = self.plan.game().modes.iter().filter(|m| m.mode == 1);
        let mut missions = campaigns.flat_map(|m| &m.maps);
        let level = missions.find(|l| l.id == saved.map)?;
        Some(&level.name)
    }
    fn focus_players(&mut self) {
        self.focus = Zone::Seat(0);
        self.hover = None;
        self.commands.push(Command::Refresh);
    }
    /// The selectable groups. The match fields form a vertical stack beside the cards.
    pub fn rows(&self) -> [Vec<Zone>; 4] {
        let fields = self.plan.fields();
        let map = self.plan.map_field();
        let mut main = vec![Zone::Play];
        if self.offers_opponents() {
            main.push(Zone::Opponents)
        }
        if self.resumable_name().is_some() {
            main.push(Zone::Continue)
        }
        for field in [map, MatchField::Mode] {
            if fields.contains(&field) {
                main.push(Zone::Field(field))
            }
        }
        if self.party.seats.len() > 1 || fields.iter().any(|&f| f != map && f != MatchField::Mode) {
            main.push(Zone::More);
        }
        let mut foot = vec![];

        if self.game_films().next().is_some() {
            foot.push(Zone::Films)
        }
        if self.party.seats.len() < 4 || self.party.missing().is_some() {
            foot.push(Zone::Connect);
        }
        foot.extend([Zone::Inspect, Zone::Settings]);
        [
            vec![Zone::Game(self.plan.game_id)],
            main,
            (0..4).map(Zone::Seat).collect(),
            foot,
        ]
    }
    pub fn main_nav(&self) -> Vec<Zone> {
        self.rows().concat()
    }
    /// The choices behind "More".
    pub fn more_fields(&self) -> Vec<MatchField> {
        let map = self.plan.map_field();
        let mut fields = self.plan.fields();
        fields.retain(|f| *f != map && *f != MatchField::Mode);
        fields
    }
    /// Is this choice made with pictures?
    pub fn is_grid(&self, field: MatchField) -> bool {
        field == self.plan.map_field()
    }
    /// How many choices stand side by side on the open page.
    pub(crate) fn columns(&self) -> usize {
        match self.page {
            ScreenPage::Chooser(field) if self.is_grid(field) => COLUMNS,
            ScreenPage::Chooser(MatchField::Skulls) => SKULL_COLUMNS,
            ScreenPage::Chooser(MatchField::Mode) => COLUMNS,
            _ => 1,
        }
    }
    /// The pages of the map picker that this game and mode have.
    pub fn shelves(&self) -> Vec<Shelf> {
        let mut all = vec![Shelf::Recent, Shelf::Favourites, Shelf::All];
        if !self.plan.forge_maps().is_empty() {
            all.push(Shelf::Forge)
        }
        all
    }
    /// The maps on the open page of the picker.
    pub fn shown_maps(&self) -> Vec<usize> {
        match self.shelf {
            Shelf::Recent => self.plan.recent_maps(),
            Shelf::Favourites => self.plan.favourite_maps(),
            Shelf::All => (0..self.plan.map_count()).collect(),
            Shelf::Forge => self.plan.forge_maps(),
        }
    }
    fn map_actions(&self) -> Vec<Zone> {
        let maps = self.shown_maps();
        let surprise = self.shelf == Shelf::All && maps.len() > 1;
        surprise
            .then_some(Zone::Random)
            .into_iter()
            .chain(maps.into_iter().map(Zone::Choice))
            .collect()
    }
    /// The chosen game's films, with their place in [`Self::films`].
    pub fn game_films(&self) -> impl Iterator<Item = (usize, &Film)> {
        let game = &self.plan.game().id;
        self.films
            .iter()
            .enumerate()
            .filter(move |(_, f)| f.game == *game)
    }
    /// The finished request, for [`Command::Launch`] and [`Command::Restart`].
    pub fn request(&self, places: &Places, screen: Screen) -> Result<LaunchRequest, String> {
        let request = LaunchRequest::for_match(&self.plan, &self.places_held(), places, screen)?;
        Ok(self.with_names(request))
    }
    /// The same for [`Command::Continue`]. The menu goes to that mission too.
    pub fn continue_request(
        &mut self,
        places: &Places,
        screen: Screen,
    ) -> Result<LaunchRequest, String> {
        let saved = self.resumable().ok_or("Checkpoint not found.")?.clone();
        if !self.plan.choose_saved(&saved) {
            return Err("This collection does not have that mission.".into());
        }
        self.request(places, screen)?.going_on(&saved, places)
    }
    /// The same for [`Command::Watch`].
    pub fn film_request(
        &self,
        index: usize,
        places: &Places,
        screen: Screen,
    ) -> Result<LaunchRequest, String> {
        let film = self.films.get(index).ok_or("That film is gone.")?;
        let request = LaunchRequest::for_film(
            film,
            &self.plan.options,
            &self.places_held(),
            places,
            screen,
        )?;
        Ok(self.with_names(request))
    }
    fn with_names(&self, mut request: LaunchRequest) -> LaunchRequest {
        for (i, (player, seat)) in request
            .players
            .iter_mut()
            .zip(&self.party.seats)
            .enumerate()
        {
            player.called.clone_from(&self.names[i]);
            player.name.clone_from(&seat.device.name);
            (player.twin, player.kind) = (seat.device.twin, seat.device.kind);
            player.ids.clone_from(&seat.device.ids);
        }
        request
    }
    /// [`Party::settle_places`] for everything here that names a place.
    pub fn settle_places(&mut self) -> Vec<(usize, usize)> {
        let swaps = self.party.settle_places();
        if let Some(d) = &mut self.last_input_pad {
            for &(a, b) in &swaps {
                d.place = match d.place {
                    p if p == a => b,
                    p if p == b => a,
                    p => p,
                };
            }
        }
        swaps
    }
    /// Which controller each player holds.
    fn places_held(&self) -> Vec<usize> {
        self.party.seats.iter().map(|s| s.device.place).collect()
    }
    /// The controller whose buttons the page names: the one that the menu was used with last.
    pub fn live_pad(&self) -> Option<&Device> {
        let last = self.last_input_pad.as_ref();
        // As it is now: somebody may have gone on with another controller in the same place.
        last.and_then(|d| self.party.latest.iter().find(|p| p.place == d.place))
            .or_else(|| self.party.first())
    }
    /// The player who touched a controller last.
    fn last_player(&self) -> Option<usize> {
        let place = self.live_pad()?.place;
        let mut seats = self.party.seats.iter();
        seats.position(|s| s.device.place == place)
    }
    pub fn waiting_pads(&self) -> Vec<&Device> {
        self.party
            .latest
            .iter()
            .filter(|p| !self.party.seats.iter().any(|s| s.device.place == p.place))
            .collect()
    }
    /// The left trigger of the player whose controls are open, and what else gives a click of the right stick there.
    fn stand_in(&self) -> (Button, Option<String>) {
        let trigger = match self.plan.options.pads[self.seat.min(3)].swap_shoulders {
            false => Button::LeftTrigger,
            true => Button::LeftShoulder,
        };
        let pad = self.party.seats.get(self.seat).map(|s| &s.device);
        let click = pad.and_then(|d| d.stand_in(Button::RightStick, trigger));
        (trigger, click)
    }
    pub fn scope_tip(&self) -> String {
        let profile = &self.plan.options.pads[self.seat.min(3)];
        let pad = self.party.seats.get(self.seat).map(|s| &s.device);
        if pad.is_some_and(Device::is_half) {
            return "Halo needs both Joy-Cons".into();
        }
        let (trigger, other) = self.stand_in();
        let left = pad
            .and_then(|d| d.printed(trigger))
            .unwrap_or(if profile.swap_shoulders { "LB" } else { "LT" });
        let stick = other
            .as_deref()
            .or_else(|| pad.and_then(|d| d.printed(Button::RightStick)))
            .unwrap_or("Right stick");
        let (scope, grenade) = if profile.classic_scope {
            (stick, left)
        } else {
            (left, stick)
        };
        format!("Scope: {scope} · Grenade: {grenade}")
    }
    pub fn control_count(&self) -> usize {
        if !self.in_game && self.seat < self.party.seats.len() {
            8
        } else {
            7
        }
    }
    /// What can be selected on the open page. The first is what the page is there for.
    pub fn actions(&self) -> Vec<Zone> {
        if self.in_game && !self.show_menu {
            return vec![];
        }
        match self.page {
            ScreenPage::Lobby => self.main_nav(),
            ScreenPage::Connect if self.listening() => self.main_nav(),
            ScreenPage::More => {
                let fields = self.more_fields().into_iter().map(Zone::Field);
                (self.party.seats.len() > 1)
                    .then_some(Zone::ChangePlaces)
                    .into_iter()
                    .chain(fields)
                    .collect()
            }
            ScreenPage::Opponents => (0..self.ai_modes().len()).map(Zone::Opponent).collect(),
            ScreenPage::Settings => (0..Setting::ALL.len()).map(Zone::Row).collect(),
            ScreenPage::Controls if self.inspection.is_some() => vec![],
            ScreenPage::Controls => {
                let mut rows: Vec<_> = (0..self.control_count()).map(Zone::Row).collect();
                if rows.len() == 8 {
                    rows.insert(3, Zone::Name)
                }
                rows
            }
            ScreenPage::Keyboard => self
                .typing
                .iter()
                .flat_map(crate::Typing::keys)
                .map(|k| Zone::Key(k.key))
                .collect(),
            ScreenPage::Films => self.game_films().map(|(i, _)| Zone::Film(i)).collect(),
            ScreenPage::Chooser(field) if self.is_grid(field) => self.map_actions(),
            ScreenPage::Chooser(field) => (0..self.plan.choices(field).len())
                .map(Zone::Choice)
                .collect(),
            ScreenPage::Connect => self.connect_actions(),
            ScreenPage::ChangePlaces => vec![],
            ScreenPage::Setup => {
                let mut all = vec![Zone::SetUp];
                if self.connecting.bluetooth == Bluetooth::Unknown {
                    all.push(Zone::AskBluetooth)
                }
                all
            }
            ScreenPage::Match => self.menu_items().into_iter().map(|(_, z)| z).collect(),
        }
    }
    pub fn menu_items(&self) -> Vec<(String, Zone)> {
        let mut items = vec![
            (
                match self.party.missing() {
                    Some(i) => format!("Play without P{}", i + 1),
                    None => "Resume".into(),
                },
                Zone::Resume,
            ),
            ("Volume".into(), Zone::Volume),
            ("Controls".into(), Zone::Controls),
        ];
        if self.plan.mode().id == "forge" && !self.film {
            let name = match self.saving_map {
                true => "Saving map…",
                false => "Save map",
            };
            items.push((name.into(), Zone::SaveMap))
        }
        items.extend([
            ("Restart match".into(), Zone::Restart),
            ("Back to lobby".into(), Zone::Finish),
        ]);
        items
    }
    fn empty_seats(&self) -> [bool; 4] {
        std::array::from_fn(|i| self.party.seats.get(i).is_some_and(|s| !s.online))
    }
    /// Whether this needs the button held, because it cannot be taken back.
    pub fn needs_hold(&self, zone: Zone) -> bool {
        match zone {
            Zone::Restart | Zone::Finish | Zone::Quit => true,
            // Without somebody, whose soldier stands still then.
            Zone::Resume => self.party.missing().is_some(),
            Zone::Row(i) if self.page == ScreenPage::Settings => {
                Setting::ALL.get(i).is_some_and(|s| s.is_held())
            }
            // "Remove player": leaving is held everywhere.
            Zone::Row(7) => self.page == ScreenPage::Controls,
            _ => false,
        }
    }
    /// What is being held now, and how far, 0 to 1.
    pub fn hold_fraction(&self) -> Option<(Zone, f64)> {
        let h = self.holding?;
        Some((h.zone, ((self.now - h.since) / HOLD).clamp(0., 1.)))
    }
    /// How far somebody holds "back" to stop the match that loads.
    pub fn cancel_fraction(&self) -> f64 {
        let since = self.cancelling;
        since.map_or(0., |since| ((self.now - since) / HOLD).clamp(0., 1.))
    }
    /// Something on the page moves by itself, so it has to be painted again and again.
    pub fn is_moving(&self) -> bool {
        let leaving = (0..4).any(|i| self.party.leave_fraction(i, self.now) > 0.);
        self.inspection_moving()
            || self.holding.is_some()
            || leaving
            || self.reorder.is_some()
            || self.starting
            || self.party.hold_fraction(self.now) > 0.
            || self.in_game && !self.show_menu
    }
    /// What the confirm button does now. It is what the page shows in gold.
    pub fn current(&self) -> Option<Zone> {
        let actions = self.actions();
        if self.page == ScreenPage::Lobby || self.listening() {
            let focus = match self.focus {
                Zone::Game(_) => Zone::Game(self.plan.game_id),
                other => other,
            };
            let there = actions.contains(&focus);
            return (!actions.is_empty()).then_some(if there { focus } else { Zone::Play });
        }
        actions.get(self.cursor).or_else(|| actions.last()).copied()
    }
    pub fn setting_value(&self, setting: Setting) -> String {
        let o = &self.plan.options;
        match setting {
            Setting::Resolution => Options::RESOLUTIONS[o.resolution].into(),
            Setting::Graphics => Options::QUALITY_NAMES[o.quality].into(),
            Setting::FrameRate => o.fps.map_or_else(|| "Auto".into(), |n| format!("{n} fps")),
            Setting::FieldOfView => format!("{}°", o.fov),
            Setting::Volume => crate::volume_words(o.volume),
            Setting::Sound => if o.speakers { "Mac speakers" } else { "Auto" }.into(),
            Setting::Restore | Setting::Quit => String::new(),
        }
    }
    pub fn pad_labels(&self) -> [&'static str; 8] {
        [
            "Aim speed",
            "Invert look",
            "Scope",
            "Vibration",
            "Swap triggers / bumpers",
            "Swap sticks",
            "Stick drift fix",
            "Leave",
        ]
    }
    pub fn pad_values(&self) -> [String; 8] {
        let o = &self.plan.options.pads[self.seat.min(3)];
        let scope = match (o.classic_scope, o.swap_shoulders) {
            (true, _) => {
                let other_way = self.stand_in().1;
                other_way.unwrap_or_else(|| "Right stick".into())
            }
            (false, true) => "Left bumper".into(),
            (false, false) => "Left trigger".into(),
        };
        [
            format!("{}%", o.sensitivity),
            on(o.invert),
            scope,
            on(o.vibration),
            on(o.swap_shoulders),
            on(o.swap_sticks),
            ["Off", "Low", "Medium", "High"][drift_step(o.dead_zone) as usize].into(),
            String::new(),
        ]
    }
    pub fn flash(&mut self, text: impl Into<String>, duration: f64) {
        self.notice = text.into();
        self.notice_until = self.now + duration;
        self.commands.push(Command::Refresh)
    }
    pub fn open(&mut self, next: ScreenPage) {
        self.hover = None;
        if self.connecting.guide.is_open() && !matches!(next, ScreenPage::Connect) {
            self.guide_event(Event::Close);
        }
        if matches!(self.page, ScreenPage::Lobby | ScreenPage::More) {
            self.opener = self.page
        }
        (self.holding, self.starting) = (None, false);
        if !matches!(next, ScreenPage::Controls | ScreenPage::Keyboard) {
            self.inspection = None;
        }
        if !matches!(
            next,
            ScreenPage::Lobby | ScreenPage::Controls | ScreenPage::Connect
        ) && !self.finish_pairing_on(next)
            && let Some(stop) = self.connecting.stop()
        {
            self.commands.push(Command::Controllers(stop));
        }
        if next != ScreenPage::Keyboard {
            self.typing = None;
        }
        self.page = next;
        self.cursor = match next {
            ScreenPage::Chooser(field) if self.is_grid(field) => {
                let chosen = self.plan.selected(field);
                let recent = self.plan.recent_maps();
                self.shelf = if recent.len() >= COLUMNS && recent.contains(&chosen) {
                    Shelf::Recent
                } else {
                    Shelf::All
                };
                self.map_actions()
                    .iter()
                    .position(|z| *z == Zone::Choice(chosen))
                    .unwrap_or(0)
            }
            ScreenPage::Chooser(field) => self.plan.selected(field),
            _ => 0,
        };
        self.commands.push(Command::Refresh);
    }
    pub fn back(&mut self) {
        match self.page {
            ScreenPage::Match => self.commands.push(Command::Resume),
            ScreenPage::Controls if self.in_game => {
                self.open(ScreenPage::Match);
                // Back on the line that led here.
                let mut lines = self.menu_items().into_iter();
                self.cursor = lines.position(|(_, z)| z == Zone::Controls).unwrap_or(0);
                self.commands.push(Command::Save)
            }
            _ if self.in_game => self.open(ScreenPage::Match),
            ScreenPage::Lobby => {
                self.starting = false;
                self.focus = Zone::Play;
                self.commands.push(Command::Refresh)
            }
            ScreenPage::ChangePlaces => self.end_reorder(),
            ScreenPage::Keyboard => self.back_from_keys(),
            ScreenPage::Setup => self.act(Zone::SetUp),
            ScreenPage::Chooser(field) => self.leave_chooser(field),
            // From the steps to the choice of a kind first.
            ScreenPage::Connect if self.guide_method().is_some() => self.guide_event(Event::Back),
            _ => {
                self.open(ScreenPage::Lobby);
                self.commands.push(Command::Save)
            }
        }
    }
    pub fn menu(&mut self, owner: usize) {
        if self.stopping {
            return;
        }
        match self.page {
            ScreenPage::More if !self.in_game => {
                self.open(ScreenPage::Lobby);
                if self.party.ready() {
                    self.request_play()
                }
            }
            ScreenPage::Opponents | ScreenPage::Films => self.activate_current(),
            ScreenPage::ChangePlaces => {}
            ScreenPage::Keyboard => self.press_key(crate::Key::Done),
            _ if self.in_game && self.show_menu => self.commands.push(Command::Resume),
            _ if self.in_game => {
                self.seat = owner.min(3);
                self.show_menu = true;
                let seat = self.party.seats.get(owner).filter(|s| s.online);
                self.opened = Some((self.now, seat.map(|_| owner)));
                self.open(ScreenPage::Match);
                self.party.handoff(self.now);
            }
            ScreenPage::Lobby => self.request_play(),
            // Start is "done" here: any number of skulls can be on.
            ScreenPage::Chooser(MatchField::Skulls) => self.back(),
            ScreenPage::Chooser(_) => self.activate_current(),
            _ => self.back(),
        }
    }
    /// What stands on a line of the open page. The number of a choice changes with its list.
    fn line(&self, zone: Zone) -> (Zone, Option<(String, i32)>) {
        let (Zone::Choice(i), ScreenPage::Chooser(field)) = (zone, self.page) else {
            return (zone, None);
        };
        let plan = &self.plan;
        let name = match field {
            MatchField::Rule => plan.rules.get(i).map(|r| (r.file.clone(), r.mission)),
            MatchField::Map => plan.maps.get(i).map(|m| (m.key.clone(), 0)),
            MatchField::Layout => plan.layouts.get(i).map(|l| (l.file.clone(), 0)),
            _ => None,
        };
        let zone = if name.is_some() {
            Zone::Choice(0)
        } else {
            zone
        };
        (zone, name)
    }
    /// What the games refuse is known now, and goes from the lists. The mark stays on what it is on.
    pub(crate) fn know(&mut self, fits: Arc<Fits>) {
        let before = self.plan.saved();
        let marked = self.current().map(|zone| self.line(zone));
        self.plan.know(fits);
        if self.plan.saved() != before {
            self.played = false
        }
        self.hover = None;
        if self.page != ScreenPage::Lobby {
            if self.actions().is_empty() {
                self.shelf = Shelf::All
            }
            let chosen = match self.page {
                ScreenPage::Chooser(field) => Some(Zone::Choice(self.plan.selected(field))),
                _ => None,
            };
            let all = self.actions();
            let mut there = all.iter();
            let at = there.position(|&zone| Some(self.line(zone)) == marked);
            // It is gone itself: then the choice that is made.
            let at = at.or_else(|| all.iter().position(|&zone| Some(zone) == chosen));
            self.cursor = at.unwrap_or(0);
        }
        self.commands.push(Command::Refresh);
    }
    /// Include temporarily offline seats so a reconnect never changes the game.
    pub fn sync_party_size(&mut self) {
        let rules = self.plan.rules.len();
        if self.plan.set_party_size(self.party.seats.len()) {
            if self.page == ScreenPage::Chooser(MatchField::Rule) && rules != self.plan.rules.len()
            {
                self.cursor = self.plan.rule_id;
                self.hover = None;
            }
            self.commands.push(Command::Refresh);
        }
    }
    pub fn request_play(&mut self) {
        if self.in_game || self.stopping {
            return;
        }
        if let Some(i) = self.party.missing() {
            let words = format!("Turn P{} back on, or remove.", i + 1);
            self.flash(words, 4.);
        } else if !self.party.ready() {
            self.flash("Press a button to join.", 4.);
        } else if !self.party.settled(self.now) {
            // Somebody has joined this moment, and others may be about to.
            self.starting = true;
            self.commands.push(Command::Refresh);
        } else {
            self.starting = false;
            self.sync_party_size();
            self.commands.push(Command::Launch)
        }
    }
    /// Start was pressed, and the match is about to begin.
    pub fn is_starting(&self) -> bool {
        self.starting
    }

    /// What happens because time goes by. Call it every tick, after [`Self::accept`], with [`Self::now`] set.
    pub fn tick(&mut self) {
        self.tick_inspection();
        self.party.may_leave = self.page == ScreenPage::Lobby && !self.in_game;
        if let Some(h) = self.holding {
            if h.zone == Zone::Resume && h.without != self.empty_seats() {
                // It was a yes to going on without somebody else.
                self.holding = None;
            } else if self.current() != Some(h.zone) || !self.party.confirms(h.player) {
                self.holding = None;
                self.flash("Hold button to confirm.", 2.);
            } else if self.now - h.since >= HOLD {
                self.holding = None;
                self.act(h.zone);
            }
        }
        if self.starting {
            if self.page != ScreenPage::Lobby || !self.party.ready() {
                self.starting = false
            } else if self.party.settled(self.now) {
                self.request_play()
            }
        }
        if self.in_game && !self.show_menu && !self.busy_text.is_empty() && !self.stopping {
            let mut seats = self.party.seats.iter().filter(|s| s.online);
            let held = seats.any(|s| s.device.pad.buttons & s.device.cancel() != 0);
            let since = held.then(|| *self.cancelling.get_or_insert(self.now));
            self.cancelling = since;
            if since.is_some_and(|since| self.now - since >= HOLD) {
                self.cancelling = None;
                self.commands.push(Command::Leave);
            }
        } else {
            self.cancelling = None
        }
        self.watch_reorder();
        // During play nobody would see the words.
        if !self.in_game || self.show_menu {
            self.watch_batteries();
        }
    }
    fn watch_batteries(&mut self) {
        for i in 0..4 {
            let seat = self.party.seats.get(i).filter(|s| s.online);
            let Some(charge) = seat.and_then(|s| s.device.battery) else {
                // A new controller in this seat is spoken of again.
                self.warned[i] &= seat.is_some();
                continue;
            };
            if !charge.is_low() {
                self.warned[i] &= charge.percent <= 20 && !charge.charging;
            } else if !self.warned[i] {
                self.warned[i] = true;
                let words = format!("P{} low battery ({}%).", i + 1, charge.percent);
                self.flash(words, 6.);
            }
        }
    }

    /// Player `i` leaves. The others keep their own settings, which then have to be saved.
    pub fn remove(&mut self, i: usize) {
        if i < self.party.seats.len() {
            self.party.remove(i, self.now);
            self.settings_follow(i, self.party.seats.len());
            self.sync_party_size();
        }
    }
    /// The settings of player `i`, who has left, go behind the last of the `left` others: there is their next place if they
    /// come back. The places nobody had keep what they have.
    fn settings_follow(&mut self, i: usize, left: usize) {
        if let Some(pads) = self.plan.options.pads.get_mut(i..=left) {
            pads.rotate_left(1);
            self.names[i..=left].rotate_left(1);
        }
    }

    fn begin_reorder(&mut self) {
        if self.in_game || !self.party.ready() || self.party.seats.len() < 2 {
            return;
        }
        let styles = self.plan.options.pads.iter().cloned();
        let seats = self.party.seats.iter().map(|s| s.device.clone());
        let before = seats
            .zip(styles)
            .zip(self.names.iter().cloned())
            .map(|((d, s), n)| (d, s, n))
            .collect();
        self.open(ScreenPage::ChangePlaces);
        self.reorder = Some(Reorder {
            since: self.now,
            stood_up: false,
            ended: false,
            before,
        });
        self.commands.push(Command::Reorder(true));
    }
    fn end_reorder(&mut self) {
        if let Some(reorder) = self.reorder.as_mut().filter(|r| !r.ended) {
            reorder.ended = true;
            self.commands.push(Command::Reorder(false));
        }
    }
    /// How many have pressed so far while the places are chosen anew.
    pub fn seated_anew(&self) -> Option<usize> {
        let reorder = self.reorder.as_ref()?;
        Some(if reorder.stood_up {
            self.party.connected()
        } else {
            0
        })
    }
    fn watch_reorder(&mut self) {
        let everybody = self.party.ready();
        let Some(reorder) = &mut self.reorder else {
            return;
        };
        reorder.stood_up |= !everybody;
        let waited = self.now - reorder.since;
        // Two seconds without anybody standing up: hn-input has nobody to move.
        let nothing = !reorder.stood_up && waited > 2.;
        if !everybody && waited > REORDER {
            self.end_reorder();
        }
        let Some(reorder) = &self.reorder else { return };
        if !(everybody && (reorder.stood_up || nothing)) && waited < REORDER + 3. {
            return;
        }
        self.end_reorder();
        let before = self.reorder.take().map(|r| r.before).unwrap_or_default();
        // Each player's settings go with their controller.
        let same = |a: &Device, b: &Device| a.name == b.name && a.twin == b.twin;
        for (i, seat) in self.party.seats.iter().enumerate() {
            let own = before.iter().find(|(d, ..)| same(d, &seat.device));
            if let (Some((_, style, name)), Some(to)) = (own, self.plan.options.pads.get_mut(i)) {
                to.clone_from(style);
                self.names[i].clone_from(name);
            }
        }
        self.open(ScreenPage::Lobby);
        self.focus = Zone::Play;
        self.flash("Seats updated.", 2.5);
        self.commands.push(Command::Save);
    }

    /// Whether this press, of the player `who` if that is known, was meant for the game and not for its menu.
    fn is_for_the_game(&self, action: InputAction, who: Option<usize>) -> bool {
        use InputAction::*;
        if !self.in_game || !self.show_menu {
            return false;
        }
        let just_opened = self.opened.is_some_and(|(since, opener)| {
            self.now - since < STILL_PLAYING && (opener.is_none() || who.is_some() && who != opener)
        });
        // Nobody goes on without a missing player by "back" or Start: that is for the line that is held.
        let goes_on = match action {
            Back(_) => self.page == ScreenPage::Match,
            Menu(_) => true,
            _ => false,
        };
        just_opened || goes_on && self.party.missing().is_some()
    }

    /// Account for every seat change, while accepting at most one navigation
    /// gesture per poll so simultaneous presses cannot skip screens.
    pub fn accept(&mut self, events: impl AsRef<[InputAction]>) {
        use InputAction::*;
        if !self.in_game {
            self.cards
                .observe(&self.party, self.now, &self.connecting.pending);
            self.cards.names.clone_from(&self.names);
        }
        if !self.in_game
            && events
                .as_ref()
                .iter()
                .any(|e| matches!(e, Join(_) | Leave(_)))
        {
            self.sync_party_size();
        }
        // Those who stand up to change places are not missing.
        let reordering = self.reorder.is_some();
        let gone = events.as_ref().iter().filter(|e| matches!(e, Leave(_)));
        let mut there = self.party.seats.len() + gone.count();
        let mut pressed = false;
        for &event in events.as_ref() {
            self.keys &= matches!(event, Lost(_) | Recover(_));
            match event {
                Lost(_) | Recover(_) if reordering => self.commands.push(Command::Refresh),
                Lost(i) => {
                    if self.in_game && !self.show_menu && !self.stopping {
                        self.menu(i)
                    }
                    if matches!(self.page, ScreenPage::Lobby | ScreenPage::Match) {
                        // These pages explain the missing seat until it is filled.
                        self.notice_until = 0.;
                        self.commands.push(Command::Refresh);
                    } else {
                        self.flash(format!("P{} disconnected. Turn back on.", i + 1), 7.);
                    }
                }
                Recover(i) => self.flash(format!("P{} connected.", i + 1), 2.),
                Join(i) => {
                    self.notice_until = 0.;
                    self.vibrate(i);
                    if let Some(s) = self.party.seats.get(i) {
                        self.last_input_pad = Some(s.device.clone());
                        let half = s.device.is_half();
                        if self.page == ScreenPage::Setup {
                            self.act(Zone::SetUp)
                        }
                        if half {
                            self.flash("Halo needs both Joy-Cons", 8.)
                        }
                    }
                    self.commands.push(Command::Refresh);
                }
                Leave(i) => {
                    there -= 1;
                    self.settings_follow(i, there);
                    self.notice_until = 0.;
                    self.commands.extend([Command::Refresh, Command::Save])
                }
                End => {
                    if self.in_game && !self.stopping {
                        self.commands.push(Command::Leave)
                    }
                }
                _ if pressed => continue,
                action => {
                    let who = match action {
                        Menu(i) | Back(i) | Select(i) | West(i) | North(i) | Stick(i) => Some(i),
                        _ => self.party.mover(),
                    };
                    if self.is_for_the_game(action, who)
                        || self.is_not_typing(who)
                        || self.inspection_consumes(action, who)
                    {
                        continue;
                    }
                    if let Some(s) = who.and_then(|i| self.party.seats.get(i)) {
                        self.last_input_pad = Some(s.device.clone());
                    }
                    if self.page == ScreenPage::Connect
                        && self.connecting.welcoming()
                        && !matches!(action, Back(_) | Menu(_))
                    {
                        self.guide_event(Event::Back);
                    }
                    match action {
                        Menu(i) => self.menu(i),
                        Stick(_) if self.page == ScreenPage::Lobby => self.act(Zone::Connect),
                        Stick(_) if self.page == ScreenPage::Keyboard => {
                            self.press_key(crate::Key::Microphone)
                        }
                        Stick(_) => continue,
                        Players if self.page == ScreenPage::Lobby => self.focus_players(),
                        Players => continue,
                        Select(i) => self.confirm(i),
                        West(_) => match self.page {
                            ScreenPage::Lobby => continue,
                            ScreenPage::Chooser(
                                field @ (MatchField::Rule | MatchField::Layout),
                            ) if !self.is_grid(field) => self.act(Zone::ToggleExtras),
                            ScreenPage::Keyboard => self.press_key(crate::Key::Shift),
                            _ => {}
                        },
                        North(i) => match self.page {
                            ScreenPage::Lobby => continue,
                            ScreenPage::Match => {
                                self.seat = i.min(3);
                                self.open(ScreenPage::Controls)
                            }
                            ScreenPage::Chooser(_) => self.act(Zone::Favourite),
                            ScreenPage::Keyboard => self.press_key(crate::Key::Space),
                            _ => {}
                        },
                        Back(_) => {
                            self.notice_until = 0.;
                            self.back()
                        }
                        Move(x, y) => self.move_by(x, y),
                        Shoulder(delta) => match self.page {
                            ScreenPage::Lobby => {
                                self.plan.step_game(delta);
                                (self.played, self.starting) = (false, false);
                                self.commands.push(Command::Refresh)
                            }
                            ScreenPage::Keyboard => self.press_key(if delta < 0 {
                                crate::Key::Left
                            } else {
                                crate::Key::Right
                            }),
                            ScreenPage::Connect => {
                                self.guide_event(Event::Turn(delta));
                                self.cursor_on_method();
                            }
                            ScreenPage::Controls => {
                                self.seat = cycle(self.seat, delta, 4);
                                self.cursor = self.cursor.min(self.actions().len() - 1);
                                self.commands.push(Command::Refresh);
                            }
                            ScreenPage::Chooser(field) if self.is_grid(field) => {
                                self.step_shelf(delta)
                            }
                            ScreenPage::Films | ScreenPage::Chooser(_) => {
                                self.move_by(0, delta.saturating_mul(PAGE))
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                    self.hover = None;
                    pressed = true;
                }
            }
        }
    }
    /// A player's confirm button. What cannot be taken back starts to fill up; [`Self::tick`] does it when it is full.
    fn confirm(&mut self, player: usize) {
        match self.current() {
            Some(zone) if self.needs_hold(zone) => {
                self.notice_until = 0.;
                self.holding = Some(Holding {
                    zone,
                    player,
                    since: self.now,
                    without: self.empty_seats(),
                });
                self.commands.push(Command::Refresh);
            }
            _ => self.activate_current(),
        }
    }
    pub fn activate_current(&mut self) {
        if let Some(target) = self.current() {
            self.act(target)
        }
    }
    fn step_shelf(&mut self, delta: isize) {
        let all = self.shelves();
        let at = all.iter().position(|s| *s == self.shelf).unwrap_or(0);
        self.act(Zone::Shelf(all[cycle(at, delta, all.len())]));
    }
    /// Back to where the choice was opened, with the cursor on it.
    fn leave_chooser(&mut self, field: MatchField) {
        self.open(self.opener);
        if self.page == ScreenPage::More {
            self.cursor_on(Zone::Field(field));
        }
        self.commands.push(Command::Save);
    }
    fn cursor_on(&mut self, zone: Zone) {
        let mut all = self.actions().into_iter();
        self.cursor = all.position(|z| z == zone).unwrap_or(0);
    }
    fn cursor_on_method(&mut self) {
        let method = self.guide_method();
        if let Some(at) = Method::ALL.iter().position(|m| Some(*m) == method) {
            self.cursor = at
        }
    }
    /// Up and down between the rows of the lobby, staying below the same place.
    fn move_row(&mut self, y: isize) {
        let rows = self.rows();
        let current = self.current().unwrap_or(Zone::Play);
        // Follow the left column from the covers through the large mode and
        // map tiles to Play. Games without a mode or map skip just that tile.
        let mut stack = vec![rows[0][0]];
        for field in [MatchField::Mode, self.plan.map_field()] {
            let tile = Zone::Field(field);
            if rows[1].contains(&tile) {
                stack.push(tile);
            }
        }
        stack.push(Zone::Play);
        if let Some(i) = stack.iter().position(|z| *z == current)
            && let Some(next) = i.checked_add_signed(y.signum()).and_then(|j| stack.get(j))
        {
            self.focus = *next;
            return;
        }
        if y < 0 && rows[1].contains(&current) {
            self.focus = stack[stack.len() - 2];
            return;
        }
        let place = rows.iter().enumerate().find_map(|(row, zones)| {
            let column = zones.iter().position(|z| *z == current)?;
            Some((row, column))
        });
        let (row, column) = place.unwrap_or((1, 0));
        let next = cycle(row, y.signum(), rows.len());
        let (from, to) = (rows[row].len(), rows[next].len());
        let column = if next == 1 { 0 } else { column * to / from };
        self.focus = rows[next][column];
    }
    pub fn move_by(&mut self, x: isize, y: isize) {
        let count = self.actions().len();
        if count == 0 {
            return;
        }
        self.holding = None;
        let (current, columns) = (self.current(), self.columns());
        // The page clamps a cursor that is past the end; from here on it is a real one.
        self.cursor = self.cursor.min(count - 1);
        match self.page {
            ScreenPage::Lobby if y != 0 => self.move_row(y),
            ScreenPage::Lobby => match current {
                Some(Zone::Game(_)) => {
                    self.plan.step_game(x);
                    self.played = false
                }
                Some(Zone::Field(f)) => {
                    let lower = f != MatchField::Mode && self.party.latest.len() > 2;
                    self.focus = Zone::Seat(usize::from(lower) * 2 + usize::from(x < 0));
                }
                Some(zone) => {
                    let mut rows = self.rows();
                    rows[1].retain(|z| !matches!(z, Zone::Field(_)));
                    let row = rows.iter().find(|row| row.contains(&zone));
                    if let Some(row) = row {
                        let at = row.iter().position(|z| *z == zone).unwrap_or(0);
                        self.focus = row[cycle(at, x, row.len())]
                    }
                }
                None => {}
            },
            ScreenPage::Keyboard => self.move_on_keys(x, y),
            _ if columns > 1 => {
                let step = x + y.signum() * columns as isize;
                let next = self.cursor.saturating_add_signed(step);
                if y == 0 {
                    self.cursor = cycle(self.cursor, x, count)
                } else if next < count && (y > 0 || self.cursor >= columns) {
                    self.cursor = next
                } else if y > 0 && self.cursor / columns < (count - 1) / columns {
                    // The last row is shorter.
                    self.cursor = count - 1
                }
            }
            _ if y.unsigned_abs() > 1 => {
                self.cursor = self.cursor.saturating_add_signed(y).min(count - 1)
            }
            _ if y != 0 => self.cursor = cycle(self.cursor, y, count),
            ScreenPage::More => {
                if let Some(Zone::Field(field)) = current {
                    self.plan.step(field, x)
                }
            }
            ScreenPage::Settings | ScreenPage::Controls => {
                if let Some(Zone::Row(i)) = current {
                    self.adjust(i, x, false)
                }
            }
            ScreenPage::Films | ScreenPage::Chooser(_) => {
                self.cursor = self
                    .cursor
                    .saturating_add_signed(x.saturating_mul(PAGE))
                    .min(count - 1)
            }
            ScreenPage::Match if current == Some(Zone::Volume) => self.louder(x),
            ScreenPage::Match | ScreenPage::ChangePlaces => {}
            ScreenPage::Opponents | ScreenPage::Connect | ScreenPage::Setup => {
                self.cursor = cycle(self.cursor, x, count)
            }
        }
        self.hover = None;
        self.commands.push(Command::Refresh);
    }
    /// The volume during a match, one step at a time.
    fn louder(&mut self, steps: isize) {
        let o = &mut self.plan.options;
        let old = o.volume;
        o.volume = (o.volume + 5 * steps.clamp(-20, 20) as i32).clamp(0, 100);
        if o.volume != old {
            let volume = o.volume as u8;
            self.commands
                .extend([Command::Volume(volume), Command::Save]);
        }
    }
    pub fn act(&mut self, value: Zone) {
        use Zone::*;
        self.notice_until = 0.;
        self.hover = None;
        match value {
            Opponents => {
                if !self.in_game {
                    self.open(ScreenPage::Opponents);
                }
            }
            Opponent(i) => {
                if self.page != ScreenPage::Opponents || self.in_game {
                    return;
                }
                if let Some(&(game, mode)) = self.ai_modes().get(i) {
                    self.plan.change_title(game);
                    if self.plan.mode_id != mode {
                        self.plan.change_mode(mode);
                    }
                    // A saved Reach Versus rule needs two teams, even under Firefight.
                    if !self.plan.supports_ai() {
                        self.plan.change_rule(0);
                    }
                    self.open(ScreenPage::Lobby);
                    (self.focus, self.played) = (Zone::Play, false);
                    self.sync_party_size();
                }
            }
            Game(i) => {
                // On the row of games the confirm button goes on to the match; a click on another one takes that.
                if self.plan.game_id == i {
                    self.focus = Play
                } else {
                    self.plan.change_title(i);
                    (self.focus, self.played) = (Game(i), false)
                }
            }
            Field(f) => {
                if self.page == ScreenPage::Lobby {
                    self.focus = value
                }
                self.open(ScreenPage::Chooser(f))
            }
            Next(f, d) => {
                self.plan.step(f, d);
                self.cursor_on(Zone::Field(f));
            }
            Choice(i) => {
                if let ScreenPage::Chooser(f) = self.page {
                    let forge = self.is_grid(f) && self.shelf == self::Shelf::Forge;
                    let before = self.plan.saved();
                    self.plan.set(f, i);
                    if forge {
                        self.plan.choose_own_layout()
                    }
                    self.played &= before == self.plan.saved();
                    if f == MatchField::Skulls {
                        self.cursor = i;
                        self.commands.push(Command::Save)
                    } else {
                        self.leave_chooser(f);
                        if self.page == ScreenPage::Lobby {
                            self.focus = Play
                        }
                    }
                }
            }
            Shelf(shelf) => {
                if self.shelves().contains(&shelf) {
                    (self.shelf, self.cursor) = (shelf, 0);
                    let chosen = self.plan.selected(self.plan.map_field());
                    self.cursor = self
                        .map_actions()
                        .iter()
                        .position(|z| *z == Zone::Choice(chosen))
                        .unwrap_or(0);
                }
            }
            Favourite => {
                let grid = matches!(self.page, ScreenPage::Chooser(f) if self.is_grid(f));
                if let (true, Some(Choice(i))) = (grid, self.current()) {
                    self.plan.turn_favourite(i);
                    let last = self.actions().len().saturating_sub(1);
                    self.cursor = self.cursor.min(last);
                    self.commands.push(Command::Save)
                }
            }
            Play => self.request_play(),
            Continue => {
                if self.in_game || self.stopping {
                } else if self.party.ready() {
                    self.commands.push(Command::Continue)
                } else {
                    self.request_play()
                }
            }
            More => self.open(ScreenPage::More),
            ChangePlaces => self.begin_reorder(),
            Quit => self.commands.push(Command::Quit),
            SetUp => {
                if self.page == ScreenPage::Setup {
                    self.open(ScreenPage::Lobby);
                    self.commands
                        .extend([Command::Controllers(Effect::StopLooking), Command::SetUp])
                }
            }
            AskBluetooth => self.commands.push(Command::Controllers(Effect::Listen)),
            Caller(spot) => self.choose_caller(spot),
            Volume => self.louder(1),
            Louder(d) => {
                let at = self.actions().iter().position(|z| *z == Volume);
                self.cursor = at.unwrap_or(self.cursor);
                self.louder(d)
            }
            Close => self.back(),
            Films => {
                if !self.in_game {
                    self.open(ScreenPage::Films)
                }
            }
            Film(i) => {
                if self.in_game || self.stopping || i >= self.films.len() {
                } else if self.party.ready() {
                    self.commands.push(Command::Watch(i))
                } else {
                    self.flash("Join with a controller first.", 4.)
                }
            }
            Settings => self.open(ScreenPage::Settings),
            Name if self.page == ScreenPage::Controls => {
                self.open_keyboard(self.last_player().filter(|_| !self.keys))
            }
            Key(key) if self.page == ScreenPage::Keyboard => {
                self.cursor_on(value);
                self.press_key(key);
            }
            Key(_) | Name => {}
            Inspect => self.inspect(self.last_player().unwrap_or(0)),
            InspectSettings => self.show_inspection_settings(),
            Controls => {
                if self.page == ScreenPage::Lobby {
                    self.seat = self.last_player().unwrap_or(0)
                }
                self.open(ScreenPage::Controls)
            }
            Row(i) => {
                self.cursor_on(Row(i));
                self.adjust(i, 1, true);
            }
            Adjust(i, d) => {
                self.cursor_on(Row(i));
                self.adjust(i, d, false)
            }
            ToggleExtras => {
                self.plan.expanded(!self.plan.options.more);
                if let ScreenPage::Chooser(f) = self.page {
                    self.cursor = self.plan.selected(f)
                }
                self.commands.push(Command::Save);
            }
            Seat(i) => {
                if i < self.party.seats.len() {
                    self.inspect(i)
                } else if let Some(pending) = self.cards.pending(i)
                    && pending.step == crate::XboxStep::Failed
                {
                    if let Some(spot) = pending.spot {
                        self.connecting.finder.choose(spot);
                    } else {
                        self.act(Connect);
                        self.guide_event(Event::Choose(hn_input::pairing::Method::Xbox));
                        self.cursor_on_method();
                    }
                } else {
                    self.act(Connect)
                }
            }
            Connect => {
                if !self.in_game {
                    self.open(ScreenPage::Connect);
                    self.guide_event(Event::Open);
                }
            }
            Method(i) => {
                if let Some(&method) = hn_input::pairing::Method::ALL.get(i)
                    && self.page == ScreenPage::Connect
                {
                    self.cursor = i;
                    self.guide_event(Event::Choose(method));
                    self.cursor_on_method();
                }
            }
            RetryXbox => {
                if self.connecting.waits(self.now) == Some(true) {
                    self.guide_event(Event::Choose(hn_input::pairing::Method::Xbox));
                    self.cursor_on_method();
                }
            }
            Remove(i) => {
                if !self.in_game {
                    self.commands.push(Command::Erase(i))
                }
            }
            Tab(i) if self.inspection.is_some() => {
                if i < self.party.seats.len() {
                    self.inspect(i);
                    if let Some(test) = &mut self.inspection {
                        test.opened -= 1.;
                    }
                }
            }
            Tab(i) => {
                if i < 4 {
                    self.seat = i;
                    self.cursor = self.cursor.min(self.actions().len() - 1)
                }
            }
            Page(step) => self.move_by(0, step.saturating_mul(PAGE)),
            Random => {
                let grid = matches!(self.page, ScreenPage::Chooser(f) if self.is_grid(f));
                let shown = self.shown_maps();
                if !grid {
                    self.plan.shuffle();
                    (self.focus, self.played) = (Play, false)
                } else if shown.len() > 1 {
                    // Any other one on this page. The cursor shows it, and the players may still say no.
                    let offset = usize::from(self.shelf == self::Shelf::All);
                    let pos = self
                        .cursor
                        .checked_sub(offset)
                        .unwrap_or_else(|| self.plan.selected(self.plan.map_field()));
                    self.cursor = offset + (pos + 1 + random(shown.len() - 1)) % shown.len()
                }
            }
            Resume => self.commands.push(Command::Resume),
            SaveMap => self.commands.push(Command::SaveMap),
            Restart => self.commands.push(Command::Restart),
            Finish => self.commands.push(Command::Leave),
            TryAgain => {}
        }
        self.commands.push(Command::Refresh);
    }

    /// Changes a line of the settings or of a player's controls. What has changed is kept at once: Start and "Quit Halo"
    /// leave the page without passing [`Self::back`].
    pub fn adjust(&mut self, i: usize, d: isize, confirm: bool) {
        let before = self.plan.options.clone();
        self.change(i, d, confirm);
        if self.plan.options != before {
            self.commands.push(Command::Save)
        }
    }
    fn change(&mut self, i: usize, d: isize, confirm: bool) {
        let delta = d.clamp(-1000, 1000) as i32;
        let o = &mut self.plan.options;
        match self.page {
            ScreenPage::Settings => match Setting::ALL.get(i) {
                Some(Setting::Resolution) => {
                    o.resolution = cycle(o.resolution, d, Options::RESOLUTIONS.len())
                }
                Some(Setting::Graphics) => {
                    o.quality = cycle(o.quality, d, Options::QUALITY_NAMES.len())
                }
                Some(Setting::FrameRate) => {
                    let rates = [None, Some(60), Some(120)];
                    let index = rates.iter().position(|&f| f == o.fps).unwrap_or(0);
                    o.fps = rates[cycle(index, d, rates.len())];
                }
                Some(Setting::FieldOfView) => o.fov = (o.fov + 2 * delta).clamp(60, 110),
                Some(Setting::Volume) => o.volume = (o.volume + 5 * delta).clamp(0, 100),
                Some(Setting::Sound) => o.speakers = !o.speakers,
                Some(Setting::Restore) if confirm => {
                    let (pads, skulls) = (std::mem::take(&mut o.pads), o.skulls);
                    *o = Options {
                        pads,
                        skulls,
                        ..Options::default()
                    };
                    self.plan.expanded(false);
                    self.flash("Settings reset.", 3.);
                }
                Some(Setting::Quit) if confirm => self.commands.push(Command::Quit),
                _ => {}
            },
            ScreenPage::Controls => {
                let Some(pad) = o.pads.get_mut(self.seat) else {
                    return;
                };
                match i {
                    0 => pad.sensitivity = (pad.sensitivity + 10 * delta).clamp(50, 200),
                    1 => pad.invert = !pad.invert,
                    2 => pad.classic_scope = !pad.classic_scope,
                    3 => {
                        pad.vibration = !pad.vibration;
                        if pad.vibration {
                            self.vibrate(self.seat)
                        } else {
                            self.vibration[self.seat] = 0.;
                        }
                    }
                    4 => pad.swap_shoulders = !pad.swap_shoulders,
                    5 => pad.swap_sticks = !pad.swap_sticks,
                    6 => pad.dead_zone = (drift_step(pad.dead_zone) + delta).clamp(0, 3) * 10,
                    7 if confirm && !self.in_game && self.seat < self.party.seats.len() => {
                        self.commands.push(Command::Erase(self.seat));
                        self.open(ScreenPage::Lobby)
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

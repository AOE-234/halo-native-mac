//! The real controllers and the real screen, as the menu and a live match see them.
use hn_abi::{InputHost, services::PadState};
use hn_input::{DeviceId, DeviceStatus, Input, Native, PLAYERS};
use hn_menu::{Charge, Device, Holder, PadStyle, Screen, Seat, SeatRequest};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEventMask};
use objc2_core_graphics::{
    CGDisplayCopyDisplayMode, CGDisplayMode, CGEventSource, CGEventSourceStateID, CGEventType,
    CGMainDisplayID,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode};
use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Current wall-clock timestamp in milliseconds since the Unix epoch.
pub fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PadEvent {
    epoch: usize,
    ms: u64,
    seat: usize,
    buttons: u16,
}

/// Test-only scripted controller events (`epoch,ms,seat,buttons`) for automated lobby & pause-menu checks.
pub struct PadScript {
    events: Vec<PadEvent>,
    fallback_to_zero: bool,
    active: Vec<PadEvent>,
    published: [bool; PLAYERS],
    began: Option<Instant>,
    cursor: usize,
}

impl PadScript {
    pub fn load(path: &Path, fallback_to_zero: bool) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text, fallback_to_zero).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str, fallback_to_zero: bool) -> Result<Self, String> {
        let mut events = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let parts: Vec<_> = line.split(',').map(str::trim).collect();
            if parts.len() != 4 {
                return Err(format!(
                    "line {}: expected epoch,ms,seat,buttons",
                    index + 1
                ));
            }
            let epoch = parts[0]
                .parse::<usize>()
                .map_err(|_| format!("line {}: bad epoch {:?}", index + 1, parts[0]))?;
            let ms = parts[1]
                .parse::<u64>()
                .map_err(|_| format!("line {}: bad ms {:?}", index + 1, parts[1]))?;
            let seat = parts[2]
                .parse::<usize>()
                .map_err(|_| format!("line {}: bad seat {:?}", index + 1, parts[2]))?;
            if seat >= PLAYERS {
                return Err(format!("line {}: seat {seat} out of range", index + 1));
            }
            let buttons = match parts[3]
                .strip_prefix("0x")
                .or_else(|| parts[3].strip_prefix("0X"))
            {
                Some(hex) => u16::from_str_radix(hex, 16),
                None => parts[3].parse::<u16>(),
            }
            .map_err(|_| format!("line {}: bad buttons {:?}", index + 1, parts[3]))?;
            events.push(PadEvent {
                epoch,
                ms,
                seat,
                buttons,
            });
        }
        events.sort_by_key(|e| (e.epoch, e.ms));
        Ok(Self {
            events,
            fallback_to_zero,
            active: Vec::new(),
            published: [false; PLAYERS],
            began: None,
            cursor: 0,
        })
    }

    pub fn begin(&mut self, epoch: usize, input: &Input) {
        let chosen = if self.events.iter().any(|e| e.epoch == epoch) {
            Some(epoch)
        } else if self.fallback_to_zero && self.events.iter().any(|e| e.epoch == 0) {
            Some(0)
        } else {
            None
        };
        self.active = match chosen {
            Some(ep) => self
                .events
                .iter()
                .copied()
                .filter(|e| e.epoch == ep)
                .collect(),
            None => Vec::new(),
        };
        self.began = Some(Instant::now());
        self.cursor = 0;
        for (seat, seen) in self.published.iter_mut().enumerate() {
            if seat == 0 || *seen || input.pad(seat).is_some() {
                *seen = true;
                input.publish(seat, Some(PadState::default()));
            }
        }
        for ev in &self.active {
            self.published[ev.seat] = true;
            input.publish(ev.seat, Some(PadState::default()));
        }
    }

    pub fn tick(&mut self, input: &Input) {
        let Some(began) = self.began else { return };
        self.tick_at(began.elapsed().as_millis() as u64, input);
    }

    fn tick_at(&mut self, elapsed_ms: u64, input: &Input) {
        while let Some(&ev) = self.active.get(self.cursor) {
            if elapsed_ms < ev.ms {
                break;
            }
            input.publish(
                ev.seat,
                Some(PadState {
                    buttons: ev.buttons,
                    ..PadState::default()
                }),
            );
            self.cursor += 1;
        }
    }
}

/// The main screen as it is set now, in real dots.
pub fn display() -> Screen {
    let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
    let mode = mode.as_deref();
    Screen {
        width: CGDisplayMode::pixel_width(mode),
        height: CGDisplayMode::pixel_height(mode),
        hz: CGDisplayMode::refresh_rate(mode).round() as usize,
    }
}

/// Seconds since anybody touched the keyboard, the mouse or the trackpad.
pub fn untouched_for() -> f64 {
    // `kCGAnyInputEventType`
    let any = CGEventType(u32::MAX);
    CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::HIDSystemState, any)
}

/// Lets macOS' own events through for so long. Like hn-present's `pump`, but it comes back sooner: the menu inside a
/// match looks at the controllers in between. Main thread only.
pub fn events(seconds: f64) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    let end = NSDate::dateWithTimeIntervalSinceNow(seconds);
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: the mode is the system's own constant.
        while let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            Some(&end),
            unsafe { NSDefaultRunLoopMode },
            true,
        ) {
            app.sendEvent(&event);
        }
    });
}

/// Every controller that has a place, by that place. Without `native` a script plays.
pub fn devices(native: Option<&Native>, input: &Input) -> Vec<Device> {
    let Some(native) = native else {
        let scripted = |place| {
            Some(Device {
                place,
                pad: input.pad(place)?,
                ..Device::default()
            })
        };
        return (0..PLAYERS).filter_map(scripted).collect();
    };
    let all = native.hub().devices();
    let there = |(n, d): (usize, &DeviceStatus)| {
        let place = d.player?;
        Some(Device {
            place,
            name: d.name.clone(),
            twin: twin(&all, n),
            kind: Some(d.kind),
            pad: input.pad(place)?,
            ids: d.ids.clone(),
            battery: d.battery.map(|b| Charge {
                percent: (b.level * 100.).round().clamp(0., 100.) as u8,
                charging: b.charging,
            }),
        })
    };
    let mut found: Vec<_> = all.iter().enumerate().filter_map(there).collect();
    found.sort_by_key(|d| d.place);
    found
}
/// Which one the `n`th controller is of those with its name.
fn twin(all: &[DeviceStatus], n: usize) -> usize {
    all[..n].iter().filter(|d| d.name == all[n].name).count()
}

/// How long only a controller's own number counts. After that its name has to do: macOS may tell no number, or another one
/// than last time.
const GRACE: Duration = Duration::from_millis(1500);
/// After somebody pressed a button, the others have this long to turn up.
const PRESSED: Duration = Duration::from_millis(600);

/// Gives every player the controller they had in another run of this program. The lobby and the match each see the
/// controllers come anew, some seconds after they start and in any order. A controller is known by its own number
/// ([`hn_input::DeviceInfo::ids`]). One without is known by its name, and one of several with the same name by the order
/// they came in.
pub struct Reseat {
    /// Place, and who belongs there.
    waiting: Vec<(usize, Holder)>,
    /// Those that have their place already.
    given: Vec<DeviceId>,
    began: Instant,
    patience: Duration,
    pressed: Option<Instant>,
}

impl Reseat {
    /// `wanted` in player order. `patience`: a controller that has not come by then is off. Its player can still turn it
    /// on, or take another.
    pub fn new(wanted: impl IntoIterator<Item = (usize, Holder)>, patience: Duration) -> Self {
        Self {
            waiting: wanted.into_iter().collect(),
            given: vec![],
            began: Instant::now(),
            patience,
            pressed: None,
        }
    }
    /// Everybody has their controller, or nobody has to wait any longer for those that are missing.
    pub fn is_done(&self) -> bool {
        self.waiting.is_empty()
            || self.began.elapsed() > self.patience
            || self.pressed.is_some_and(|at| at.elapsed() > PRESSED)
    }
    /// Who has to get which place now, `age` after the start.
    fn next(&mut self, all: &[DeviceStatus], age: Duration) -> Vec<(DeviceId, usize)> {
        // A number that two of them have says nothing.
        let has = |d: &DeviceStatus, id: &String| d.ids.contains(id);
        let own = |holder: &Holder| {
            let known = |id: &&String| all.iter().filter(|d| has(d, id)).count() == 1;
            let id = holder.ids.iter().find(known)?;
            all.iter().position(|d| has(d, id))
        };
        // In the lobby they may have begun without somebody. Nobody is pushed out of a place then.
        let over = self.is_done();
        let taken = |place: usize| over && all.iter().any(|d| d.player == Some(place));
        let mut claims: Vec<(usize, usize)> = vec![];
        self.waiting.retain(|(place, holder)| {
            if taken(*place) {
                return false;
            }
            let found = own(holder);
            claims.extend(found.map(|n| (n, *place)));
            found.is_none()
        });
        self.waiting.retain(|(place, holder)| {
            if over || !holder.ids.is_empty() && age < GRACE {
                return true;
            }
            let free = |n: &usize| {
                !self.given.contains(&all[*n].id) && claims.iter().all(|(claimed, _)| claimed != n)
            };
            let named = |n: &usize| all[*n].name == holder.name;
            let same: Vec<_> = (0..all.len()).filter(named).filter(free).collect();
            let twins = same.iter().find(|&&n| twin(all, n) == holder.twin);
            // Without the right one, any that is nobody else's. Whoever has no number waits for the order instead.
            let any = same.first().filter(|_| !holder.ids.is_empty());
            let found = twins.or(any).copied();
            claims.extend(found.map(|n| (n, *place)));
            found.is_none()
        });
        self.given.extend(claims.iter().map(|&(n, _)| all[n].id));
        claims
            .into_iter()
            .map(|(n, place)| (all[n].id, place))
            .collect()
    }
    /// `eager`: a pressed button ends the wait soon.
    pub fn tick(&mut self, native: &Native, eager: bool) {
        if self.waiting.is_empty() || self.began.elapsed() > self.patience {
            return;
        }
        let hub = native.hub();
        let all = hub.devices();
        if eager && all.iter().any(|d| d.held) {
            self.pressed.get_or_insert_with(Instant::now);
        }
        for (id, place) in self.next(&all, self.began.elapsed()) {
            hub.claim(id, place);
        }
    }
}

/// Who holds which controller in this match, and how each likes it. A copy shares it.
#[derive(Clone)]
pub struct Seats {
    began: Instant,
    seats: Arc<[Mutex<(Seat, PadStyle)>]>,
}

impl Seats {
    pub fn new(request: &[SeatRequest]) -> Self {
        let seat = |s: &SeatRequest| {
            let device = Device {
                place: s.controller.into(),
                ..Device::default()
            };
            Mutex::new((Seat::new(device), s.style.clone()))
        };
        Self {
            began: Instant::now(),
            seats: request.iter().map(seat).collect(),
        }
    }
    fn seat(&self, player: usize) -> Option<MutexGuard<'_, (Seat, PadStyle)>> {
        let seat = self.seats.get(player)?;
        Some(seat.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn place(&self, player: usize) -> Option<usize> {
        Some(self.seat(player)?.0.device.place)
    }

    /// From now on this player's controller works like this.
    pub fn set_style(&self, player: usize, style: PadStyle) {
        if let Some(mut seat) = self.seat(player) {
            seat.1 = style;
        }
    }

    /// Does this player want the motors?
    pub fn shakes(&self, player: usize) -> bool {
        self.seat(player).is_none_or(|s| s.1.vibration)
    }

    /// What the game gets from this player.
    pub fn pad(&self, input: &Input, player: usize) -> Option<PadState> {
        let mut seat = self.seat(player)?;
        let (seat, style) = &mut *seat;
        seat.device.pad = input.pad(seat.device.place)?;
        Some(seat.route(style, self.began.elapsed().as_secs_f64()))
    }

    /// After a menu: what is still held down does not count until it is let go of.
    pub fn hand_over(&self, input: &Input) {
        for player in 0..self.seats.len() {
            let Some(mut seat) = self.seat(player) else {
                continue;
            };
            seat.0.device.pad = input.pad(seat.0.device.place).unwrap_or_default();
            seat.0.handoff();
        }
    }
}

/// No motor runs on while the match stands still.
pub fn silence(input: &Input) {
    for place in 0..PLAYERS {
        if input.running_motors(place) != Default::default() {
            input.rumble(place, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_input::{DeviceInfo, Hub};

    fn come(hub: &Hub, name: &str, ids: &[&str]) -> DeviceId {
        let id = hub.connect_device(DeviceInfo {
            name: name.into(),
            ids: ids.iter().map(|id| id.to_string()).collect(),
            ..DeviceInfo::default()
        });
        hub.admit(id);
        id
    }
    fn holder(name: &str, twin: usize, ids: &[&str]) -> Holder {
        Holder {
            name: name.into(),
            twin,
            ids: ids.iter().map(|id| id.to_string()).collect(),
        }
    }
    fn look(reseat: &mut Reseat, hub: &Hub, age: Duration) {
        for (id, place) in reseat.next(&hub.devices(), age) {
            hub.claim(id, place);
        }
    }
    const SOON: Duration = Duration::ZERO;
    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn players_keep_their_controllers_in_the_next_program() {
        let hub = Hub::new(Arc::new(Input::new()));
        // None of these tells a number, so the order they come in has to do.
        let wanted = [
            (0, holder("Joy-Con (L/R)", 0, &[])),
            (1, holder("Xbox", 1, &[])),
            (2, holder("Xbox", 0, &[])),
        ];
        let mut reseat = Reseat::new(wanted, MINUTE);
        look(&mut reseat, &hub, SOON);
        // The Xbox controllers are quicker here than they were in the lobby.
        let first = come(&hub, "Xbox", &[]);
        look(&mut reseat, &hub, SOON);
        assert_eq!(hub.player_of(first), Some(2));
        let second = come(&hub, "Xbox", &[]);
        look(&mut reseat, &hub, SOON);
        assert!(!reseat.is_done());
        let joy_cons = come(&hub, "Joy-Con (L/R)", &[]);
        look(&mut reseat, &hub, SOON);
        assert!(reseat.is_done());
        assert_eq!(
            hub.seats(),
            [Some(joy_cons), Some(second), Some(first), None]
        );
        // From here on it changes nothing.
        hub.swap_players(0, 1);
        look(&mut reseat, &hub, SOON);
        assert_eq!(hub.player_of(second), Some(0));
    }

    #[test]
    fn equal_controllers_are_told_apart_by_their_numbers_in_any_order() {
        // Every order four equal controllers can come in.
        let names = ["a", "b", "c", "d"];
        for n in 0..24 {
            let mut left = names.to_vec();
            let order: Vec<_> = [(n / 6) % 4, (n / 2) % 3, n % 2, 0]
                .into_iter()
                .map(|at| left.remove(at))
                .collect();
            let hub = Hub::new(Arc::new(Input::new()));
            let seats = names.iter().enumerate();
            let wanted = seats.map(|(i, id)| (i, holder("Xbox", 3 - i, &[id])));
            let mut reseat = Reseat::new(wanted, MINUTE);
            let mut came = vec![];
            for id in order {
                came.push((id, come(&hub, "Xbox", &[id])));
                look(&mut reseat, &hub, SOON);
            }
            assert!(reseat.is_done());
            for (id, device) in came {
                let place = names.iter().position(|n| *n == id);
                assert_eq!(hub.player_of(device), place, "order {n}");
            }
        }
    }

    #[test]
    fn a_changed_number_falls_back_to_the_name_after_a_while() {
        let hub = Hub::new(Arc::new(Input::new()));
        let wanted = [
            (0, holder("Xbox", 0, &["old-1"])),
            (1, holder("Xbox", 1, &["b"])),
        ];
        let mut reseat = Reseat::new(wanted, MINUTE);
        // Player 2's comes first, and takes its own place at once.
        let b = come(&hub, "Xbox", &["b"]);
        look(&mut reseat, &hub, SOON);
        assert_eq!(hub.player_of(b), Some(1));
        look(&mut reseat, &hub, GRACE);
        assert_eq!(hub.player_of(b), Some(1), "it is not taken for player 1's");
        let a = come(&hub, "Xbox", &["new-1"]);
        look(&mut reseat, &hub, SOON);
        assert!(!reseat.is_done());
        look(&mut reseat, &hub, GRACE);
        assert!(reseat.is_done());
        assert_eq!((hub.player_of(a), hub.player_of(b)), (Some(0), Some(1)));
    }

    #[test]
    fn a_number_that_two_controllers_share_is_no_number() {
        let hub = Hub::new(Arc::new(Input::new()));
        let wanted = [
            (0, holder("Pad", 0, &["000000", "x"])),
            (1, holder("Pad", 1, &["000000", "y"])),
        ];
        let mut reseat = Reseat::new(wanted, MINUTE);
        let y = come(&hub, "Pad", &["000000", "y"]);
        let x = come(&hub, "Pad", &["000000", "x"]);
        look(&mut reseat, &hub, SOON);
        assert!(reseat.is_done());
        assert_eq!((hub.player_of(x), hub.player_of(y)), (Some(0), Some(1)));
    }

    #[test]
    fn a_press_ends_the_wait_and_latecomers_push_nobody_out() {
        let hub = Hub::new(Arc::new(Input::new()));
        let wanted = [
            (0, holder("Xbox", 0, &["a"])),
            (1, holder("Xbox", 1, &["b"])),
        ];
        let mut reseat = Reseat::new(wanted, MINUTE);
        let b = come(&hub, "Xbox", &["b"]);
        look(&mut reseat, &hub, SOON);
        reseat.pressed = Some(Instant::now());
        assert!(!reseat.is_done());
        reseat.pressed = Instant::now().checked_sub(PRESSED * 2);
        assert!(reseat.is_done());
        // Its own place is free, so it still gets that one.
        let a = come(&hub, "Xbox", &["a"]);
        hub.claim(a, 3);
        look(&mut reseat, &hub, SOON);
        assert_eq!((hub.player_of(a), hub.player_of(b)), (Some(0), Some(1)));

        // Not so when somebody has sat down there.
        let wanted = [(0, holder("Xbox", 0, &["c"]))];
        let mut reseat = Reseat::new(wanted, MINUTE);
        reseat.pressed = Instant::now().checked_sub(PRESSED * 2);
        let c = come(&hub, "Xbox", &["c"]);
        look(&mut reseat, &hub, SOON);
        assert_eq!(hub.player_of(a), Some(0));
        assert_ne!(hub.player_of(c), Some(0));
    }

    #[test]
    fn a_style_changed_in_the_match_counts_at_once() {
        let seats = Seats::new(&seats_of(2));
        let game = seats.clone();
        let input = Input::new();
        let up = PadState {
            right_y: 12000,
            ..PadState::default()
        };
        for place in 0..2 {
            input.publish(place, Some(up));
        }
        assert_eq!(game.pad(&input, 0).unwrap().right_y, 12000);
        seats.set_style(
            0,
            PadStyle {
                invert: true,
                vibration: false,
                ..PadStyle::default()
            },
        );
        assert_eq!(game.pad(&input, 0).unwrap().right_y, -12000);
        assert_eq!(game.pad(&input, 1).unwrap().right_y, 12000);
        assert!(!game.shakes(0) && game.shakes(1));
        // A player who is not there is no reason to stop.
        seats.set_style(7, PadStyle::default());
    }
    fn seats_of(n: usize) -> Vec<SeatRequest> {
        hn_menu::split_screen(n)
            .into_iter()
            .enumerate()
            .map(|(i, view)| SeatRequest {
                controller: i as u8,
                name: String::new(),
                twin: 0,
                ids: vec![],
                team: None,
                view,
                style: PadStyle::default(),
            })
            .collect()
    }

    #[test]
    fn no_motor_runs_on_in_the_menu() {
        let input = Input::new();
        for place in 0..PLAYERS {
            input.set_can_rumble(place, true);
            input.publish(place, Some(PadState::default()));
            input.rumble(place, 40_000, 100);
        }
        silence(&input);
        for place in 0..PLAYERS {
            assert_eq!(input.running_motors(place), Default::default());
        }
    }

    #[test]
    fn pad_script_parses_switches_epochs_and_fires_in_order() {
        let text = "\
            # comment line\n\
            \n\
            0, 100, 0, 0x1000 # A press\n\
            0, 200, 1, 16     # Start decimal\n\
            0, 250, 0, 0\n\
            1, 50,  0, 0x2000\n";
        let mut lobby = PadScript::parse(text, false).unwrap();
        let input = Input::new();
        lobby.begin(0, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0);
        assert_eq!(input.pad(1).unwrap().buttons, 0);
        lobby.tick_at(99, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0);
        lobby.tick_at(100, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0x1000);
        lobby.tick_at(200, &input);
        assert_eq!(input.pad(1).unwrap().buttons, 16);
        lobby.tick_at(250, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0);
        lobby.begin(1, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0);
        // Seat 1 had no rows in epoch 1, so it stays connected and is reset to neutral.
        assert_eq!(input.pad(1).unwrap().buttons, 0);
        lobby.tick_at(50, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0x2000);
        // Pre-published seats with no script rows at all (e.g. seat 2) also stay neutral across begin().
        input.publish(
            2,
            Some(PadState {
                buttons: 0x4000,
                ..PadState::default()
            }),
        );
        // Without fallback, an unscripted epoch stays idle and clears every active seat.
        lobby.begin(2, &input);
        lobby.tick_at(500, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0);
        assert_eq!(input.pad(1).unwrap().buttons, 0);
        assert_eq!(input.pad(2).unwrap().buttons, 0);
        // With fallback_to_zero (pause script), an unscripted epoch reuses epoch 0.
        let mut pause = PadScript::parse(text, true).unwrap();
        pause.begin(2, &input);
        pause.tick_at(100, &input);
        assert_eq!(input.pad(0).unwrap().buttons, 0x1000);
        // Malformed lines fail loudly.
        for bad in ["0,10,0", "x,10,0,1", "0,10,4,1", "0,10,0,0xZZZZ"] {
            assert!(PadScript::parse(bad, false).is_err(), "{bad}");
        }
    }
}

//! Recorded input. The file is the one `referee/make_input.py` writes, with one addition:
//!
//! ```text
//! # any words
//! tick,seat,buttons,left_trigger,right_trigger,lx,ly,rx,ry
//! tick,seat,off
//! ```
//!
//! Numbers are XInput's. A row holds until that seat's next row. Before its first row a seat is there and at rest.
//! `off` unplugs the controller; the next ordinary row plugs it in again. Ticks are the engine's own game ticks, so what
//! the game gets does not depend on real time.
use crate::{Input, MotorSink, Motors, PLAYERS};
use hn_abi::{InputHost, services::PadState};
use std::{fmt, str::FromStr, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub tick: u32,
    pub seat: usize,
    /// `None` is a controller that is not there.
    pub pad: Option<PadState>,
}

/// Rows in the order of their ticks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Script {
    rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    /// Counted from 1; for rows that never were in a file, their place.
    pub line: usize,
    pub what: &'static str,
}
impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "input script, line {}: {}", self.line, self.what)
    }
}
impl std::error::Error for ScriptError {}

fn number<T: FromStr>(text: Option<&str>) -> Result<T, &'static str> {
    let text = text.ok_or("a number is missing")?;
    text.trim()
        .parse()
        .map_err(|_| "a number is wrong or too large")
}

fn row(line: &str) -> Result<Row, &'static str> {
    let mut parts = line.split(',');
    let tick = number(parts.next())?;
    let seat = number(parts.next())?;
    let pad = if parts.clone().next().map(str::trim) == Some("off") {
        parts.next();
        None
    } else {
        Some(PadState {
            buttons: number(parts.next())?,
            left_trigger: number(parts.next())?,
            right_trigger: number(parts.next())?,
            left_x: number(parts.next())?,
            left_y: number(parts.next())?,
            right_x: number(parts.next())?,
            right_y: number(parts.next())?,
        })
    };
    if parts.next().is_some() {
        return Err("too many numbers");
    }
    Ok(Row { tick, seat, pad })
}

fn check(line: usize, row: &Row, last: Option<u32>) -> Result<(), ScriptError> {
    let what = if row.seat >= PLAYERS {
        "seats are 0 to 3"
    } else if last.is_some_and(|last| row.tick < last) {
        "ticks must not go back"
    } else {
        return Ok(());
    };
    Err(ScriptError { line, what })
}

impl FromStr for Script {
    type Err = ScriptError;
    fn from_str(text: &str) -> Result<Self, ScriptError> {
        let mut rows: Vec<Row> = vec![];
        for (i, line) in text.lines().enumerate() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let row = row(line).map_err(|what| ScriptError { line: i + 1, what })?;
            check(i + 1, &row, rows.last().map(|r| r.tick))?;
            rows.push(row);
        }
        Ok(Self { rows })
    }
}

/// The same text for the same rows, always.
impl fmt::Display for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for Row { tick, seat, pad } in &self.rows {
            match pad {
                None => writeln!(f, "{tick},{seat},off")?,
                Some(p) => writeln!(
                    f,
                    "{tick},{seat},{},{},{},{},{},{},{}",
                    p.buttons,
                    p.left_trigger,
                    p.right_trigger,
                    p.left_x,
                    p.left_y,
                    p.right_x,
                    p.right_y
                )?,
            }
        }
        Ok(())
    }
}

impl Script {
    pub fn new(rows: Vec<Row>) -> Result<Self, ScriptError> {
        for (i, row) in rows.iter().enumerate() {
            check(i + 1, row, i.checked_sub(1).map(|i| rows[i].tick))?;
        }
        Ok(Self { rows })
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    /// The fewest players that use every row.
    pub fn players(&self) -> usize {
        self.rows.iter().map(|r| r.seat + 1).max().unwrap_or(0)
    }
    /// What a seat holds during a tick.
    pub fn pad(&self, seat: usize, tick: u32) -> Option<PadState> {
        let past = self.rows.partition_point(|r| r.tick <= tick);
        let row = self.rows[..past].iter().rev().find(|r| r.seat == seat);
        row.map_or(Some(PadState::default()), |r| r.pad)
    }
}

/// Plays a [`Script`] into an [`Input`]. Do not start [`Native`](crate::Native) on the same one.
///
/// Rumble works as with controllers that have motors: read it with [`Input::running_motors`] or a [`MotorSink`].
pub struct Playback {
    input: Arc<Input>,
    script: Script,
    /// Rows played so far.
    done: usize,
    tick: u32,
    now: [Option<PadState>; PLAYERS],
}
impl Playback {
    /// Puts the input at tick 0. With more `players` than the script uses, the others are there and at rest.
    pub fn new(input: Arc<Input>, script: Script, players: usize) -> Self {
        let players = players.clamp(script.players(), PLAYERS);
        let mut this = Self {
            input,
            script,
            done: 0,
            tick: 0,
            now: std::array::from_fn(|p| (p < players).then(PadState::default)),
        };
        this.set_tick(0);
        this
    }

    /// Call before the game runs `tick`, on the thread that runs it. Ticks may be left out but not go back: a new
    /// match gets a new `Playback`.
    pub fn set_tick(&mut self, tick: u32) {
        assert!(
            tick >= self.tick,
            "input script: tick {tick} after {}",
            self.tick
        );
        self.tick = tick;
        while let Some(row) = self.script.rows.get(self.done).filter(|r| r.tick <= tick) {
            self.now[row.seat] = row.pad;
            self.done += 1;
        }
        for (player, &pad) in self.now.iter().enumerate() {
            let arrived = pad.is_some() && self.input.pad(player).is_none();
            self.input.publish(player, pad);
            if arrived {
                self.input.set_can_rumble(player, true);
            }
        }
    }
    /// True once every row has been played.
    pub fn finished(&self) -> bool {
        self.done == self.script.rows.len()
    }
}

/// Writes down what is played, so that a [`Playback`] gives the game exactly the same again.
///
/// The game must read [`game`](Self::game), not the live input: it changes only in [`set_tick`](Self::set_tick), so the
/// game sees what is written and nothing else. That makes input up to one tick older while recording. Rumble goes back
/// to the live controllers.
pub struct Recorder {
    live: Arc<Input>,
    game: Arc<Input>,
    rows: Vec<Row>,
    seen: [bool; PLAYERS],
}

struct Forward(Arc<Input>);
impl MotorSink for Forward {
    fn set(&self, player: usize, motors: Motors) {
        self.0.rumble(player, motors.low, motors.high);
    }
}

impl Recorder {
    pub fn new(live: Arc<Input>) -> Self {
        let game = Arc::new(Input::new());
        game.set_motor_sink(Some(Box::new(Forward(live.clone()))));
        Self {
            live,
            game,
            rows: vec![],
            seen: [false; PLAYERS],
        }
    }
    pub fn game(&self) -> &Arc<Input> {
        &self.game
    }
    /// Call before the game runs `tick`, on the thread that runs it. Ticks must not go back.
    pub fn set_tick(&mut self, tick: u32) {
        assert!(
            self.rows.last().is_none_or(|r| r.tick <= tick),
            "input recording: tick {tick} is in the past"
        );
        for seat in 0..PLAYERS {
            let (old, pad) = (self.game.pad(seat), self.live.pad(seat));
            if old == pad && (self.seen[seat] || pad.is_none()) {
                continue;
            }
            if !self.seen[seat] && tick > 0 {
                self.absent_at_first(seat);
            }
            self.seen[seat] = true;
            self.rows.push(Row { tick, seat, pad });
            self.game.publish(seat, pad);
            if old.is_none() {
                self.game.set_can_rumble(seat, self.live.can_rumble(seat));
            }
        }
    }
    /// Without this row the seat would count as there and at rest.
    fn absent_at_first(&mut self, seat: usize) {
        self.rows.insert(
            0,
            Row {
                tick: 0,
                seat,
                pad: None,
            },
        );
    }
    pub fn finish(mut self) -> Script {
        let used = self.seen.iter().rposition(|&seen| seen).unwrap_or(0);
        for seat in (0..used)
            .filter(|&seat| !self.seen[seat])
            .collect::<Vec<_>>()
        {
            self.absent_at_first(seat);
        }
        Script { rows: self.rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::tests::four_players, xinput};

    fn pad(buttons: u16) -> Option<PadState> {
        Some(PadState {
            buttons,
            ..PadState::default()
        })
    }

    #[test]
    fn the_referees_format_reads_and_writes_the_same() {
        let text = "# seed 7, ticks 3600, players 2\n\n60,0,4096,0,255,-20000,32000,9000,-5000\n67,1,0,255,0,0,0,0,0\n80,0,off\n";
        let script: Script = text.parse().unwrap();
        assert_eq!(script.players(), 2);
        assert_eq!(script.rows()[0].pad.unwrap().left_x, -20000);
        assert_eq!(script.to_string(), text.split_once("\n\n").unwrap().1);
        assert_eq!(script.pad(0, 59), pad(0));
        assert_eq!(script.pad(0, 79), script.rows()[0].pad);
        assert_eq!(script.pad(0, 80), None);
        assert_eq!(Script::new(script.rows().to_vec()), Ok(script));
    }

    #[test]
    fn a_wrong_script_says_where() {
        for (text, line, what) in [
            ("1,0,0,0,0,0,0,0", 1, "a number is missing"),
            ("#\n1,0,0,0,0,0,0,0,0,0", 2, "too many numbers"),
            ("1,0,0,256,0,0,0,0,0", 1, "a number is wrong or too large"),
            ("1,4,off", 1, "seats are 0 to 3"),
            ("1,0,off,3", 1, "too many numbers"),
            ("5,0,off\n4,0,off", 2, "ticks must not go back"),
        ] {
            assert_eq!(
                text.parse::<Script>(),
                Err(ScriptError { line, what }),
                "{text}"
            );
        }
    }

    /// Four players with everything in it: buttons, sticks, triggers, two unplugged controllers.
    fn long_script() -> Script {
        let mut n = 7u32;
        let mut random = |below: u32| {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (n >> 8) % below
        };
        let mut rows = vec![];
        for tick in (0..3600).step_by(3) {
            let seat = random(4) as usize;
            let mut axis = || (random(65536) as i32 - 32768) as i16;
            let sticks = [axis(), axis(), axis(), axis()];
            let there = random(20) != 0;
            rows.push(Row {
                tick,
                seat,
                pad: there.then(|| PadState {
                    buttons: random(65536) as u16 & crate::button::ALL,
                    left_trigger: random(256) as u8,
                    right_trigger: random(256) as u8,
                    left_x: sticks[0],
                    left_y: sticks[1],
                    right_x: sticks[2],
                    right_y: sticks[3],
                }),
            });
        }
        Script::new(rows).unwrap()
    }

    #[test]
    fn four_players_play_the_same_every_time() {
        let script = long_script();
        let play = || {
            let input = Arc::new(Input::new());
            let mut playback = Playback::new(input.clone(), script.clone(), 4);
            let mut seen = vec![];
            for tick in 0..3600 {
                playback.set_tick(tick);
                for seat in 0..4 {
                    assert_eq!(
                        input.pad(seat),
                        script.pad(seat, tick),
                        "tick {tick}, seat {seat}"
                    );
                    seen.push(input.packet(seat));
                }
            }
            assert!(playback.finished());
            seen
        };
        let first = play();
        assert!(first.iter().any(Option::is_none));
        assert_eq!(first, play());
    }

    #[test]
    fn seats_without_rows_are_there_only_when_asked_for() {
        let script: Script = "5,1,1,0,0,0,0,0,0".parse().unwrap();
        for (asked, there) in [(0, 2), (3, 3), (9, 4)] {
            let input = Arc::new(Input::new());
            Playback::new(input.clone(), script.clone(), asked);
            assert_eq!((0..4).filter(|&p| input.pad(p).is_some()).count(), there);
        }
    }

    #[test]
    fn scripted_controllers_rumble() {
        let input = Arc::new(Input::new());
        let mut playback = Playback::new(
            input.clone(),
            "9,0,off\n10,0,0,0,0,0,0,0,0".parse().unwrap(),
            1,
        );
        input.rumble(0, 1, 2);
        assert_eq!(input.running_motors(0), Motors { low: 1, high: 2 });
        playback.set_tick(9);
        assert_eq!(input.running_motors(0), Motors::default());
        playback.set_tick(10);
        input.rumble(0, 3, 4);
        assert_eq!(input.running_motors(0), Motors { low: 3, high: 4 });
    }

    #[test]
    fn a_recording_plays_back_as_the_game_saw_it() {
        let live = Arc::new(Input::new());
        let mut recorder = Recorder::new(live.clone());
        let game = recorder.game().clone();
        let mut seen = vec![];
        for tick in 0..100 {
            match tick {
                0 => live.publish(0, pad(0)),
                10 => live.publish(0, pad(1)),
                20 => live.publish(3, pad(2)), // joins later; seats 1 and 2 never do
                50 => live.publish(0, None),
                60 => live.publish(0, pad(0)),
                _ => {}
            }
            recorder.set_tick(tick);
            live.publish(3, live.pad(3).and(pad(tick as u16))); // moves between ticks: not seen until the next
            seen.push([0, 1, 2, 3].map(|p| game.pad(p)));
        }
        let script: Script = recorder.finish().to_string().parse().unwrap();
        let input = Arc::new(Input::new());
        let mut playback = Playback::new(input.clone(), script, 0);
        for (tick, seen) in seen.iter().enumerate() {
            playback.set_tick(tick as u32);
            assert_eq!([0, 1, 2, 3].map(|p| input.pad(p)), *seen, "tick {tick}");
        }
    }

    #[test]
    fn rumble_reaches_the_live_controller_while_recording() {
        let (live, told) = four_players();
        let mut recorder = Recorder::new(Arc::new(live));
        recorder.set_tick(0);
        recorder.game().rumble(2, 8, 9);
        assert_eq!(told.take(), [(2, 8, 9)]);
    }

    #[test]
    fn a_script_reaches_the_game_through_xinput() {
        let input = Arc::new(Input::new());
        let mut playback = Playback::new(input.clone(), "3,2,4096,9,8,7,6,5,4".parse().unwrap(), 4);
        playback.set_tick(3);
        let mut state = xinput::State::default();
        assert_eq!(xinput::get_state(&input, 2, &mut state), xinput::SUCCESS);
        let g = state.gamepad;
        assert_eq!((g.buttons, g.left_trigger, g.right_trigger), (0x1000, 9, 8));
        assert_eq!([g.left_x, g.left_y, g.right_x, g.right_y], [7, 6, 5, 4]);
    }
}

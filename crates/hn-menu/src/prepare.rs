//! What the player sees before the menu while pictures are being made ready: the first start, after a macOS update, and the
//! short warm-up of every start. Rule 4 of `AGENTS.md`: nothing is built once the menu is open, so [`Front`] gives out
//! no menu before [`Stage::Ready`].
//!
//! `hn-metal` builds in a process of its own. That process prints each [`Report`] as one line; the app reads the lines
//! and passes them to [`Prepare::take`].
use crate::{MatchPlan, Room};
use hn_abi::{EXIT_MISSING_PIPELINE, EXIT_UNKNOWN};
use serde::{Deserialize, Serialize};

/// The helper says this when macOS does not let Halo read the folder with the games. macOS gives an app that right only
/// after it was closed, so another try would not help.
pub const NOT_ALLOWED: &str = "Your Mac isn’t letting Halo read your games. Allow it in System Settings > Privacy & Security > Files & Folders, then close Halo and open it again.";
/// Reading the games' own files takes about a second. After this long without a word macOS may be asking about their
/// folder: until somebody answers, the read stands still.
const MAY_ASK: f64 = 5.;

/// Why everything is built again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    FirstStart,
    MacOsUpdated,
    /// Another Mac, or another graphics chip.
    MacChanged,
    AppUpdated,
    /// The files are damaged or incomplete.
    Repair,
}
impl Why {
    /// From the sentence that `hn_metal::stamp::why_rebuild` gives.
    pub fn from_words(words: &str) -> Self {
        for (start, why) in [
            ("nothing is prepared", Self::FirstStart),
            ("macOS changed", Self::MacOsUpdated),
            ("the graphics chip changed", Self::MacChanged),
            ("the shaders changed", Self::AppUpdated),
            ("the app changed", Self::AppUpdated),
        ] {
            if words.starts_with(start) {
                return why;
            }
        }
        Self::Repair
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Report {
    /// The games' own files were read: macOS asks nothing about their folder any more.
    Read,
    /// Everything has to be built, this many pieces.
    Rebuild {
        why: Why,
        total: usize,
    },
    /// These games' files are missing or changed. The others get ready without them.
    Without(Vec<String>),
    /// This many are done.
    Built(usize),
    /// The built files were checked. The warm-up starts.
    WarmUp,
    Ready,
    Failed(String),
}
impl Report {
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    pub fn from_line(line: &str) -> Result<Self, String> {
        serde_json::from_str(line.trim()).map_err(|e| format!("not a report ({e}): {line}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Looking whether what was built before still fits this Mac.
    Checking,
    Building {
        why: Why,
        done: usize,
        total: usize,
    },
    WarmingUp,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Prepare {
    stage: Stage,
    /// Why it was built in this start, also after it is done.
    built: Option<Why>,
    since: f64,
    /// Whether the helper has said anything yet.
    heard: bool,
}
impl Prepare {
    /// `now` in seconds, from any clock that only goes forward.
    pub fn new(now: f64) -> Self {
        Self {
            stage: Stage::Checking,
            built: None,
            since: now,
            heard: false,
        }
    }
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Takes the next report. One that does not fit here changes nothing and is an error: a menu must never open
    /// because of a line out of order.
    pub fn take(&mut self, report: Report, now: f64) -> Result<(), String> {
        let next = match (&self.stage, report) {
            (Stage::Checking | Stage::Building { .. } | Stage::WarmingUp, Report::Failed(what)) => {
                Stage::Failed(what)
            }
            (Stage::Checking, Report::Rebuild { why, total }) if total > 0 => {
                self.built = Some(why);
                self.since = now;
                Stage::Building {
                    why,
                    done: 0,
                    total,
                }
            }
            (&Stage::Building { why, done, total }, Report::Built(n))
                if (done..=total).contains(&n) =>
            {
                Stage::Building {
                    why,
                    done: n,
                    total,
                }
            }
            (Stage::Building { done, total, .. }, Report::WarmUp) if done == total => {
                Stage::WarmingUp
            }
            (Stage::Checking, Report::Read | Report::Without(_)) => Stage::Checking,
            (Stage::Checking, Report::WarmUp) => Stage::WarmingUp,
            (Stage::WarmingUp, Report::Ready) => Stage::Ready,
            (stage, report) => return Err(format!("{report:?} does not follow {stage:?}")),
        };
        self.stage = next;
        self.heard = true;
        Ok(())
    }
    /// After a failure, when the player presses the button.
    pub fn try_again(&mut self, now: f64) -> bool {
        let failed = matches!(self.stage, Stage::Failed(_));
        if failed {
            *self = Self::new(now);
        }
        failed
    }

    pub fn is_refused(&self) -> bool {
        matches!(&self.stage, Stage::Failed(what) if what == NOT_ALLOWED)
    }

    /// 0 to 1, for the bar. `None` while nobody can tell.
    pub fn fraction(&self) -> Option<f64> {
        match self.stage {
            Stage::Building { done, total, .. } => Some(done as f64 / total as f64),
            Stage::Ready => Some(1.),
            _ => None,
        }
    }
    /// Seconds still to go, once enough is done to tell.
    pub fn remaining(&self, now: f64) -> Option<f64> {
        let spent = now - self.since;
        match self.stage {
            Stage::Building { done, total, .. } if done * 20 >= total && spent >= 3. => {
                Some(spent / done as f64 * (total - done) as f64)
            }
            _ => None,
        }
    }
    pub fn title(&self) -> &'static str {
        match self.stage {
            Stage::Checking => "Starting Halo",
            Stage::Building { .. } => "Getting Halo ready",
            Stage::WarmingUp => "Almost ready",
            Stage::Ready => "Ready",
            Stage::Failed(_) => "Halo couldn’t get ready",
        }
    }
    pub fn detail(&self, now: f64) -> String {
        match &self.stage {
            Stage::Checking if !self.heard && now - self.since >= MAY_ASK => {
                "Checking the graphics for this Mac. Your Mac may be asking a question. Answer it with the mouse or keyboard."
                    .into()
            }
            Stage::Checking => "Checking the graphics for this Mac.".into(),
            Stage::Building { why, .. } => match why {
                Why::FirstStart => "Preparing the graphics for this Mac. This happens only once.",
                Why::MacOsUpdated => {
                    "macOS was updated, so the graphics are being prepared again. This happens once after each update."
                }
                Why::MacChanged => "This is another Mac, so the graphics are being prepared again.",
                Why::AppUpdated => "Halo was updated, so the graphics are being prepared again.",
                Why::Repair => "Some prepared graphics were damaged, so they are being made again.",
            }
            .into(),
            Stage::WarmingUp => "Warming up the graphics.".into(),
            Stage::Ready => String::new(),
            Stage::Failed(what) if what == NOT_ALLOWED => what.clone(),
            Stage::Failed(what) => format!("Your saves are safe. Try again. ({what})"),
        }
    }
    /// Something to read while it takes long. Another one every few seconds.
    pub fn tip(&self, now: f64) -> &'static str {
        const TIPS: [&str; 6] = [
            "If your Mac asks about files or Bluetooth, click Allow with the mouse. It may ask again after a new version.",
            "Everybody needs a controller. A cable always works.",
            "Press Start during a match for volume, your controls and the way back.",
            "Hold the left trigger to look through the scope.",
            "Alone? Play a campaign, build in Forge, or explore any map.",
            "Two players share the screen one above the other. Four have a quarter each.",
        ];
        TIPS[((now - self.since).max(0.) / 9.) as usize % TIPS.len()]
    }
    /// Such as `41% · about 2 minutes left`.
    pub fn progress(&self, now: f64) -> Option<String> {
        let Stage::Building { done, total, .. } = self.stage else {
            return None;
        };
        let percent = format!("{}%", done * 100 / total);
        Some(match self.remaining(now) {
            Some(s) if s >= 90. => {
                format!("{percent} · about {:.0} minutes left", (s / 60.).round())
            }
            Some(s) if s >= 45. => format!("{percent} · about a minute left"),
            Some(_) => format!("{percent} · less than a minute left"),
            None => percent,
        })
    }
}

/// The app's first screen: getting ready, then the menu. There is no other way to a menu in the app.
#[derive(Clone, Debug)]
pub struct Front {
    pub prepare: Prepare,
    room: Room,
}
impl Front {
    pub fn new(plan: MatchPlan, now: f64) -> Self {
        Self {
            prepare: Prepare::new(now),
            room: Room::new(plan),
        }
    }
    /// The menu whether or not it may be shown: for [`Desk`](crate::Desk), which checks.
    pub(crate) fn room_mut(&mut self) -> &mut Room {
        &mut self.room
    }
    /// The menu to look at, whether or not it may be shown.
    pub fn room(&self) -> &Room {
        &self.room
    }
    /// The menu, once everything is prepared.
    pub fn menu(&mut self) -> Option<&mut Room> {
        (*self.prepare.stage() == Stage::Ready).then_some(&mut self.room)
    }
}

/// What to tell the player after a match that left out what was not prepared ahead.
pub const LEFT_OUT: &str = "Part of the picture was missing in that match. Noted for a fix.";

/// What to tell the player when a match ended with this exit code. `None`: it ended as it should.
pub fn stop_words(code: i32) -> Option<&'static str> {
    Some(match code {
        0 => return None,
        EXIT_UNKNOWN => "The match stopped at a part of the game that isn’t finished yet.",
        EXIT_MISSING_PIPELINE => "The match stopped because a picture wasn’t prepared ahead.",
        _ => "The match stopped unexpectedly. Your seats are still here.",
    })
}

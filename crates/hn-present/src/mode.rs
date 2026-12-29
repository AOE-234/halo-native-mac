//! How pictures reach the screen, and how long each one stays.
use hn_abi::HostError;
use std::{fmt, str::FromStr};

/// All of them take the next picture from `nextDrawable` with 3 drawables. Names as in Step 0's logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// A borderless window over the lobby's, on the same desktop: no slide, there or back. Each picture stays at least one
    /// refresh, and macOS shows it directly. 0 of 1,199 refreshes missed on the television, where the full-screen Space
    /// that it replaced missed 1 (report 108).
    #[default]
    Over,
    /// A borderless window over everything, which macOS may show directly. For measuring on a MacBook's own screen, where
    /// it covers the strip beside the camera, too.
    BorderlessDirect,
}

impl Mode {
    pub const ALL: [Self; 2] = [Self::Over, Self::BorderlessDirect];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Over => "over-direct-minimum-3",
            Self::BorderlessDirect => "borderless-direct-next-3",
        }
    }
    /// The window lies over the lobby's.
    pub const fn over(self) -> bool {
        matches!(self, Self::Over)
    }
    /// Handed over with `presentDrawable:afterMinimumDuration:`.
    pub const fn holds_each_picture(self) -> bool {
        matches!(self, Self::Over)
    }
    pub const fn drawables(self) -> usize {
        3
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Mode {
    type Err = HostError;
    fn from_str(name: &str) -> Result<Self, HostError> {
        Self::ALL
            .into_iter()
            .find(|m| m.name() == name)
            .ok_or_else(|| {
                let known = Self::ALL.map(Self::name).join(", ");
                HostError(format!(
                    "no screen mode is called {name:?}; there are {known}"
                ))
            })
    }
}

/// One refresh in seconds: the shortest time a picture stays on a screen of `hz`.
pub fn minimum_duration(hz: f64) -> Result<f64, HostError> {
    if (20.0..=1000.0).contains(&hz) {
        Ok(1.0 / hz)
    } else {
        Err(HostError(format!("{hz} Hz is not a screen rate")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_comes_over_the_lobby_and_holds_each_picture() {
        let m = Mode::default();
        assert_eq!(m.name(), "over-direct-minimum-3");
        assert!(m.over() && m.holds_each_picture() && m.drawables() == 3);
    }
    #[test]
    fn the_modes_differ_as_their_names_say() {
        for m in Mode::ALL {
            let parts: Vec<&str> = m.name().split('-').collect();
            assert_eq!(parts[0] == "over", m.over());
            assert_eq!(parts[1], "direct");
            assert_eq!(parts[2] == "minimum", m.holds_each_picture());
            assert_eq!(parts[3], m.drawables().to_string());
        }
    }
    #[test]
    fn a_mode_is_chosen_by_name_and_nothing_else() {
        for m in Mode::ALL {
            assert_eq!(m.to_string().parse::<Mode>(), Ok(m));
        }
        for wrong in [
            "",
            "over",
            "Over-direct-minimum-3",
            "space-direct-minimum-3",
        ] {
            assert!(
                wrong
                    .parse::<Mode>()
                    .unwrap_err()
                    .0
                    .contains("over-direct-minimum-3")
            );
        }
    }
    #[test]
    fn one_refresh_of_a_real_screen_and_no_other() {
        assert_eq!(minimum_duration(120.0), Ok(1.0 / 120.0));
        assert!((minimum_duration(59.94).unwrap() - 0.016_683_35).abs() < 1e-8);
        for hz in [
            0.0,
            -120.0,
            1e-300,
            1e9,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert!(minimum_duration(hz).is_err(), "{hz}");
        }
    }
}

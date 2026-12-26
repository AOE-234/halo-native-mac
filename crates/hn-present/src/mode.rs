//! How pictures reach the screen, and how long each one stays.
use hn_abi::HostError;
use std::{fmt, str::FromStr};

/// All three take the next picture from `nextDrawable` with 3 drawables. Names as in Step 0's logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Native full-screen Space, opaque layer, each picture at least one refresh long. 0 of 9,000 missed in Step 0.
    #[default]
    Space,
    /// The fallback: the same Space, but the layer is not opaque, so macOS always composites. 1 of 9,000 missed.
    SpaceComposited,
    /// A borderless window over everything, which macOS may show directly. About 10 ms sooner on screen in Step 0, which
    /// drove it with a display link. With `nextDrawable`, as here, it has not been measured.
    BorderlessDirect,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Space, Self::SpaceComposited, Self::BorderlessDirect];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Space => "space-direct-minimum-3",
            Self::SpaceComposited => "space-composited-next-3",
            Self::BorderlessDirect => "borderless-direct-next-3",
        }
    }
    /// A full-screen Space, not a borderless window.
    pub const fn space(self) -> bool {
        !matches!(self, Self::BorderlessDirect)
    }
    /// macOS may show the layer without compositing it.
    pub const fn opaque(self) -> bool {
        !matches!(self, Self::SpaceComposited)
    }
    /// Handed over with `presentDrawable:afterMinimumDuration:`.
    pub const fn holds_each_picture(self) -> bool {
        matches!(self, Self::Space)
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
    fn the_default_is_step_0s_winner() {
        let m = Mode::default();
        assert_eq!(m.name(), "space-direct-minimum-3");
        assert!(m.space() && m.opaque() && m.holds_each_picture() && m.drawables() == 3);
    }
    #[test]
    fn the_other_two_differ_as_their_names_say() {
        for m in Mode::ALL {
            let parts: Vec<&str> = m.name().split('-').collect();
            assert_eq!(parts[0] == "space", m.space());
            assert_eq!(parts[1] == "direct", m.opaque());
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
            "space",
            "Space-direct-minimum-3",
            "space-composited-transaction-3",
        ] {
            assert!(
                wrong
                    .parse::<Mode>()
                    .unwrap_err()
                    .0
                    .contains("space-direct-minimum-3")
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

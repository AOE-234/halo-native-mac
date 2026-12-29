//! The kinds of effects and what the engine may do with each: vertex shaders, write masks, factors and surfaces.
use super::*;

pub(super) type Surface = (u32, u32);
pub(super) const FRAME: Surface = (87, 20);
/// Without depth: what is drawn into small pictures, for the sun, shadows and water.
pub(super) const SMALL: Surface = (87, 0);
/// The engine's last copy to the screen.
pub(super) const SCREEN: Surface = (28, 0);

/// Color factors that single effects set by themselves, beside the engine's eight functions.
pub(super) const OWN: [(u32, u32, u32); 9] = [
    (7, 2, 1),   // reflections and highlights, by what is already in the picture's alpha
    (7, 1, 1),   // the same, as a mask
    (8, 2, 1),   // by what is missing from it
    (5, 2, 1),   // glass, plasma, sprites
    (1, 3, 1),   // tinted glass, water
    (1, 4, 1),   // shadows
    (2, 5, 1),   // meters
    (1, 5, 1),   // the motion sensor's fading
    (10, 15, 5), // flashes
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Factors {
    /// The engine's eight functions.
    Engine,
    /// And [`OWN`].
    Own,
    /// And any that these effects could make of theirs: flashes and filters over the whole view set the factors and the
    /// operation one by one, so what was there before stays.
    Any,
}
pub(super) struct Kind {
    /// Which effects, by the start of their names.
    pub(super) names: &'static [&'static str],
    /// Vertex shaders beside the one in the table. Those whose signature does not match are left out.
    pub(super) vertices: &'static [usize],
    /// Write masks of draws that blend.
    pub(super) masks: &'static [u32],
    pub(super) factors: Factors,
    pub(super) surfaces: &'static [Surface],
}
/// `psh.bin` and the last three of `fx.bin`, which have no names.
pub(super) const PLAIN: &str = "plain";
/// The shaders of transparent surfaces. The maps' tags give most of their pairs, but recorded draws have the same shaders
/// with other functions.
pub(super) const SURFACE: &str = "surface";
pub(super) const PARTICLE: &str = "particle";
/// The nameless ones again, with every vertex shader that fits.
pub(super) const WITH_ANY: &str = "nameless";
pub(super) const EVERY: [usize; 65] = {
    let mut all = [0; 65];
    let mut i = 0;
    while i < all.len() {
        all[i] = i;
        i += 1;
    }
    all
};
pub(super) const KINDS: [Kind; 14] = [
    Kind {
        names: &[WITH_ANY],
        vertices: &EVERY,
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &[PARTICLE],
        vertices: &[2, 3, 4],
        masks: &[7, 15],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &[SURFACE],
        vertices: &[37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47],
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["env_spec_light"],
        vertices: &[20, 21],
        masks: &[7, 8, 15],
        factors: Factors::Own,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["env_"],
        vertices: &[],
        masks: &[7, 8, 15],
        factors: Factors::Own,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["model_shadow"],
        vertices: &[33],
        masks: &[7],
        factors: Factors::Own,
        surfaces: &[FRAME, SMALL],
    },
    Kind {
        names: &["model_", "active_camouflage"],
        vertices: &[25, 26, 27, 28, 29, 30, 31],
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["eff_"],
        vertices: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 24, 35, 36],
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &[
            "transparent_water_bumpmap",
            "shadow_convolve",
            "sun_glow_convolve",
        ],
        vertices: &[0, 24, 35, 36],
        masks: &[7, 15],
        factors: Factors::Own,
        surfaces: &[FRAME, SMALL],
    },
    Kind {
        names: &["transparent_"],
        vertices: &[
            34, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
        ],
        masks: &[7],
        factors: Factors::Own,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["screen_flash"],
        vertices: &[35, 36],
        masks: &[7],
        factors: Factors::Any,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["screen_effect"],
        vertices: &[0],
        masks: &[7],
        factors: Factors::Any,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["screen_", "hud_", "sun_glow_draw", "widget_"],
        vertices: &[24, 35, 36, 64],
        masks: &[7, 15],
        factors: Factors::Own,
        // The motion sensor is drawn into a small picture (b51670).
        surfaces: &[FRAME, SMALL],
    },
    Kind {
        names: &[PLAIN],
        vertices: &[
            0, 2, 12, 24, 32, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 60, 64,
        ],
        masks: &[7, 8, 15],
        factors: Factors::Own,
        surfaces: &[FRAME, SMALL, SCREEN],
    },
];
pub(super) fn kind(name: &str) -> Result<&'static Kind> {
    KINDS
        .iter()
        .find(|k| k.names.iter().any(|n| name.starts_with(n)))
        .ok_or_else(|| format!("{name}: an effect of no known kind").into())
}

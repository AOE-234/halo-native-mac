//! The Anniversary pipelines by rule, as `hn-h2-pipelines/src/anniversary.rs` does it for Halo 2.
//!
//! Halo 2 ships the scripts that set up each shader family. Halo CE has them compiled into its DLL, and that is where
//! these rules were read (RVAs in the DLL of `rules::DLL`):
//!   - blending and write mask ([`passes`]): every family has a class whose second method sets the state and the
//!     switches from one and the same parameters. 268190 is that of `sfx`, 25a6c0 of `glt`, and so on. It is the method
//!     after 58100 in the table that the family's start-up code loads (267aa0 for `sfx`);
//!   - targets: 2d44b0 makes all of them. Only four color formats are there: 87, 28 (the last picture), 10 (the
//!     particle buffer and the blooms) and 41 (depth to read). Depth is 20, shadows 55. The picture of the scene is
//!     drawn as 91, the sRGB view of 87, which only play showed;
//!   - streams ([`Stream`]): 22fb30 lays them out from a mask with the names of the vertex switches. What a shader does
//!     not read keeps its room;
//!   - meshes ([`PACKED`], [`LOOSE`], [`ONE_TANGENT`]): the forms that `meshes.py` counts in the ten campaign packs and
//!     the menu's, with the families whose textures are on them, and those met in play. The count is not complete: it
//!     takes only pieces with positions of their own, and most level pieces point to a shared object instead.
//!
//! Not in the DLL's tables, and so taken from elsewhere: which of the targets a pass goes to (its name, its pixel
//! shader's source and Halo 2's recorded draws). Weights and bones have a stream each, unlike Halo 2's, whose weights
//! lie beside the position: seen in play on Halo (a30), on 26 December.
use super::*;
use hn_abi::pipeline::*;
use hn_shaders::state;
use left_out::LeftOut;
use rules::Rules;

type Keys<'a> = BTreeSet<&'a str>;
/// Color formats and the depth format.
type Surface = (&'static [u32], u32);

const DEPTH: u32 = 20;
const SHADOW: u32 = 55;
/// The scene, whose colors are stored as sRGB, with and without depth.
const SCENE: Surface = (&[91], DEPTH);
const SCENE_FLAT: Surface = (&[91], 0);
/// The same formats as plain numbers: normals, what bends light, and the steps after the scene.
const FRAME: Surface = (&[87], DEPTH);
const PICTURE: Surface = (&[87], 0);
/// The particle buffer.
const PARTICLES: Surface = (&[10], DEPTH);
const BLOOM: Surface = (&[10], 0);
const SCREEN: Surface = (&[28], 0);
/// Depth as a color, to be read later.
const DISTANCE: Surface = (&[41], DEPTH);
const DISTANCE_SMALL: Surface = (&[41], 0);
const DEPTH_ONLY: Surface = (&[], DEPTH);
const SHADOWS: Surface = (&[], SHADOW);

/// The engine's own numbers for blending: places in `Rules::anniversary_rgb` and `anniversary_alpha`.
mod rgb {
    pub const OPAQUE: usize = 2;
    pub const BLEND: usize = 3;
    pub const ADD: usize = 4;
    pub const ADD_NO_ALPHA: usize = 5;
    pub const ADD_BY_ALPHA_LEFT: usize = 6;
    pub const PREMULTIPLIED: usize = 7;
    pub const MULTIPLY: usize = 8;
    pub const BY_WHAT_IS_LEFT: usize = 9;
    /// What a picture of the interface can ask for (265119).
    pub const INTERFACE: [usize; 8] = [2, 7, 4, 10, 11, 12, 8, 13];
}
mod alpha {
    pub const KEEP: usize = 0;
    pub const BLACK: usize = 1;
    pub const OPAQUE: usize = 2;
    pub const ADD_BY_ALPHA: usize = 4;
    pub const ADD: usize = 5;
    pub const PREMULTIPLIED: usize = 6;
}

/// Where a draw goes, its two numbers for blending, its write mask.
type Pass = (Surface, (usize, usize), u32);

/// Families drawn with the meshes of the maps.
const MESHES: [&str; 12] = [
    "glt",
    "terrain",
    "tree",
    "water",
    "hologram",
    "sfx",
    "zfill",
    "distort",
    "item_burnout",
    "item_highlight",
    "rain",
    // For test shapes in Halo 2. Here maps set it on lights and force fields.
    "base",
];
/// Their vertex shaders name what a mesh has. Usually that is all of it, but some meshes have more.
const NAME_ALL: [&str; 4] = ["glt", "terrain", "water", "hologram"];
/// Full-screen steps, drawn with [`quad`].
const STEPS: [&str; 12] = [
    "fill",
    "hdr",
    "dof",
    "edge_aa",
    "radial_blur",
    "motion_blur",
    "scope_effects",
    "ssao",
    "sm_mask",
    "distort_postproc",
    "stencil_fill",
    "fog",
];
/// Streams made in code, with just what the vertex shader names.
const OWN_STREAMS: [&str; 6] = ["ui", "decal", "grass", "trail", "sparks", "particles"];

/// What a family's draw with these switches can look like.
fn passes(family: &str, on: &dyn Fn(&str) -> bool) -> Result<Vec<Pass>> {
    let all = |surfaces: &[Surface], states: &[(usize, usize)], masks: &[u32]| -> Vec<Pass> {
        let mut all = vec![];
        for &surface in surfaces {
            for &state in states {
                all.extend(masks.iter().map(|&mask| (surface, state, mask)));
            }
        }
        all
    };
    const OPAQUE: (usize, usize) = (rgb::OPAQUE, alpha::OPAQUE);
    const BLEND: (usize, usize) = (rgb::BLEND, alpha::KEEP);
    const ADD: (usize, usize) = (rgb::ADD_NO_ALPHA, alpha::ADD);
    const BUFFER: (usize, usize) = (rgb::PREMULTIPLIED, alpha::PREMULTIPLIED);
    const DISTORT: (usize, usize) = (rgb::BLEND, alpha::BLACK);
    if on("COMMON_RENDERBLOCK_SM") {
        return Ok(all(&[SHADOWS], &[OPAQUE], &[0]));
    }
    // Decals and particles go on blending there, below.
    let normals = on("COMMON_RENDERBLOCK_DEPTH");
    if normals && !matches!(family, "decal" | "particles") {
        return Ok(all(&[FRAME], &[OPAQUE], &[15]));
    }
    let screen = [FRAME, PICTURE, SCREEN, SCENE, SCENE_FLAT];
    let both = [SCENE, FRAME];
    Ok(match family {
        "glt" => {
            let state = match (on("GLT_BLEND_ADD"), on("GLT_ALPHA_BLEND")) {
                (true, _) => (rgb::ADD, alpha::KEEP),
                (_, true) => BLEND,
                _ => OPAQUE,
            };
            all(&[SCENE], &[state], &[15])
        }
        "terrain" | "tree" | "grass" => all(&[SCENE], &[OPAQUE], &[15]),
        "sfx" => {
            if on("COMMON_RENDERBLOCK_DUDV") {
                all(&[FRAME], &[DISTORT], &[15])
            } else if on("SFX_PARTICLE_BUF") {
                all(&[PARTICLES], &[BUFFER], &[15])
            } else if on("SFX_BLEND_ADD_NO_ALPHA") {
                all(
                    &[SCENE],
                    &[ADD, (rgb::ADD_BY_ALPHA_LEFT, alpha::ADD)],
                    &[15],
                )
            } else {
                all(&[SCENE], &[BLEND], &[15])
            }
        }
        "zfill" => {
            let mut found = all(&[FRAME, DEPTH_ONLY, SHADOWS], &[OPAQUE], &[0]);
            if on("ZFILL_WRITE_W") {
                found.extend(all(&[DISTANCE, DISTANCE_SMALL, FRAME], &[OPAQUE], &[15]));
            } else if on("ZFILL_WRITE_NORMAL") {
                found.extend(all(&[FRAME], &[OPAQUE], &[15]));
            }
            found
        }
        "water" => {
            let states = match on("COMMON_RENDERBLOCK_DUDV") || on("WATER_RENDERBLOCK_DUDV") {
                true => vec![DISTORT],
                false => vec![
                    (rgb::PREMULTIPLIED, alpha::KEEP),
                    (rgb::ADD_NO_ALPHA, alpha::ADD_BY_ALPHA),
                ],
            };
            all(&both, &states, &[15])
        }
        "distort" => {
            let state = match on("DISTORTION_MASK_OFF") {
                true => (rgb::BLEND, alpha::OPAQUE),
                false => DISTORT,
            };
            all(&both, &[state], &[15])
        }
        "rain" => all(&both, &[DISTORT], &[15]),
        // 27ce80. The maps ask for no blending, "blend" and "add", and never say anything about alpha. Glows over the
        // whole view add without alpha, with two different settings for it (met in play).
        "base" => {
            let states = [rgb::OPAQUE, rgb::BLEND, rgb::ADD, rgb::ADD_NO_ALPHA].map(|rgb| {
                [alpha::BLACK, alpha::OPAQUE, alpha::ADD_BY_ALPHA].map(|alpha| (rgb, alpha))
            });
            all(&both, &states.concat(), &[15])
        }
        // The step before it, for depth alone, keeps the blending.
        "hologram" => all(&both, &[BLEND, ADD, OPAQUE], &[0, 15]),
        "item_burnout" => {
            let state = match on("BURNOUT_TYPE_ADD") {
                true => (rgb::ADD_NO_ALPHA, alpha::ADD_BY_ALPHA),
                false => (rgb::PREMULTIPLIED, alpha::KEEP),
            };
            all(&both, &[state], &[15])
        }
        "item_highlight" => all(&both, &[(rgb::PREMULTIPLIED, alpha::KEEP)], &[15]),
        "decal" => {
            let state = if on("DECAL_BLEND_MUL") {
                (rgb::MULTIPLY, alpha::KEEP)
            } else if on("DECAL_BLEND_ADD") && on("PTE_DECAL_IS_GLOWING") {
                (rgb::ADD_NO_ALPHA, alpha::KEEP)
            } else if on("DECAL_BLEND_ADD") {
                (rgb::ADD, alpha::KEEP)
            } else if on("DECAL_ALPHA_BLEND") {
                BLEND
            } else {
                (rgb::OPAQUE, alpha::BLACK)
            };
            match normals {
                true => all(&[FRAME], &[state], &[0, 15]),
                false => all(&[SCENE, PARTICLES], &[state], &[15]),
            }
        }
        "trail" => {
            if on("TRAIL_DISTORT_SHADER") {
                all(&both, &[DISTORT], &[15])
            } else if on("TRAIL_SFX_SHADER") && on("TRAIL_PARTICLE_BUF") {
                all(&[PARTICLES, SCENE], &[BUFFER], &[15])
            } else if on("TRAIL_BLEND_ADD_NO_ALPHA") {
                all(&both, &[ADD], &[15])
            } else if on("TRAIL_ALPHA_BLEND") {
                all(&both, &[BLEND], &[15])
            } else {
                all(&both, &[(rgb::OPAQUE, alpha::KEEP)], &[15])
            }
        }
        "sparks" => {
            let surfaces: &[_] = match on("SPARKS_PARTICLE_BUF") {
                true => &[PARTICLES, SCENE],
                false => &[SCENE],
            };
            match on("SPARKS_BLEND_ADD_NO_ALPHA") {
                true => all(surfaces, &[ADD], &[15]),
                // Without alpha in its texture it does not blend.
                false => all(surfaces, &[BLEND, (rgb::OPAQUE, alpha::KEEP)], &[15]),
            }
        }
        "particles" => {
            if on("PASS_COMPRESS_FP16") || on("PASS_DETECT_EDGES") {
                all(&[PICTURE], &[OPAQUE], &[15])
            } else if on("PASS_MERGE") {
                all(&screen, &[OPAQUE], &[15])
            } else {
                let state = if on("PARTICLE_AKILL") {
                    OPAQUE
                } else if on("PARTICLE_DISTORTION") {
                    (rgb::PREMULTIPLIED, alpha::BLACK)
                } else {
                    BUFFER
                };
                let masks: &[_] = if normals { &[0, 15] } else { &[15] };
                let buffer = !normals && !on("PARTICLE_DISTORTION");
                let surfaces: &[_] = if buffer { &[PARTICLES, SCENE] } else { &both };
                all(surfaces, &[state], masks)
            }
        }
        "ui" => {
            let states = rgb::INTERFACE.map(|n| match n {
                rgb::PREMULTIPLIED => BUFFER,
                _ => (n, alpha::KEEP),
            });
            let surfaces = [SCREEN, PICTURE, FRAME];
            let mut found = all(&surfaces, &states, &[15]);
            // A mask is drawn without color, before the picture it is for.
            found.extend(all(&surfaces, &[BUFFER, (rgb::OPAQUE, alpha::KEEP)], &[0]));
            found
        }
        "fog" if on("FOG_PASS_VOLUME_MASK") || on("FOG_PASS_VOLUME_INSIDE_MASK") => {
            // Red or green, one for each side of the volumes.
            let state = (rgb::BY_WHAT_IS_LEFT, alpha::OPAQUE);
            all(&screen, &[state], &[1, 2])
        }
        "fog" => all(&screen, &[OPAQUE], &[15]),
        "fill" => {
            let normals = on("DEPTH_DOWNSAMPLE_NORMALS");
            let color: &[Surface] = if normals && on("WRITE_COLOR") {
                &[(&[41, 87], DEPTH), (&[41, 87], 0)]
            } else if on("DEPTH_DOWNSAMPLE") || on("FILL_MAX_Z") || on("FILL_CONV_Z") {
                &[DISTANCE, DISTANCE_SMALL, FRAME, PICTURE]
            } else {
                &[
                    FRAME,
                    PICTURE,
                    SCREEN,
                    SCENE,
                    SCENE_FLAT,
                    PARTICLES,
                    BLOOM,
                    DISTANCE,
                    DISTANCE_SMALL,
                ]
            };
            let mut found = match on("WRITE_COLOR") || normals || !on("WRITE_DEPTH") {
                true => all(color, &[OPAQUE], &[15]),
                false => all(&[DEPTH_ONLY, FRAME], &[OPAQUE], &[0]),
            };
            // Depth from a shader needs a depth target.
            found.retain(|(s, ..)| s.1 != 0 || !on("WRITE_DEPTH"));
            found
        }
        "hdr" => {
            let states: &[_] = match on("HDR_ADD_BLOOMS") {
                true => &[OPAQUE, (rgb::ADD, alpha::OPAQUE)],
                false => &[OPAQUE],
            };
            all(&[&screen[..], &[BLOOM]].concat(), states, &[15])
        }
        "dof" if on("DOF_PASS_MERGE") => all(&screen, &[BLEND, OPAQUE], &[15]),
        "dof" => all(&[PICTURE, BLOOM], &[OPAQUE], &[15]),
        "radial_blur" | "motion_blur" => all(&screen, &[BLEND], &[15]),
        "edge_aa" | "distort_postproc" => all(&screen, &[OPAQUE], &[15]),
        "scope_effects" => {
            let state = if on("SCOPE_STRIPES") {
                (rgb::MULTIPLY, alpha::KEEP)
            } else if on("SCOPE_FILM_GRAIN") || on("SCOPE_DISTORT_BLUR") {
                BLEND
            } else if on("SCOPE_DISTORT_MASK") {
                DISTORT
            } else if on("SCOPE_HALO_DAMAGE_PREPARE") {
                OPAQUE
            } else if on("SCOPE_HALO_DAMAGE_APPLY") {
                (rgb::PREMULTIPLIED, alpha::KEEP)
            } else if on("SCOPE_RGB_SEPARATION") {
                (rgb::ADD, alpha::KEEP)
            } else {
                (rgb::OPAQUE, alpha::KEEP)
            };
            all(&screen, &[state], &[15])
        }
        "ssao" => all(&[PICTURE, FRAME], &[OPAQUE], &[15]),
        // One channel for each lamp, as in Halo 2.
        "sm_mask" => all(&[FRAME, PICTURE], &[OPAQUE], &[1, 2, 4, 8, 15]),
        "stencil_fill" => all(&[FRAME, DEPTH_ONLY], &[OPAQUE], &[0]),
        _ => return Err(format!("no rule for the Anniversary family {family}").into()),
    })
}

/// Draws with a vertex shader alone.
fn depth_only(family: &str) -> Vec<Pass> {
    match family {
        "zfill" => [FRAME, DEPTH_ONLY, SHADOWS]
            .map(|s| (s, (rgb::OPAQUE, alpha::OPAQUE), 0))
            .into(),
        _ => vec![],
    }
}

/// Tangents, colors and texture places in a mesh's second stream, all packed but in [`PLAIN`].
type Load = (u32, u32, u32);
/// Meshes with packed positions, by how often they are in the packs.
const PACKED: [Load; 17] = [
    (1, 0, 1),
    (1, 1, 1),
    (2, 1, 2),
    (3, 1, 3),
    (1, 2, 1),
    (1, 3, 1),
    (1, 0, 2),
    (4, 0, 4),
    (2, 3, 2),
    (3, 3, 3),
    (4, 3, 4),
    (2, 1, 3),
    (2, 2, 2),
    (3, 0, 3),
    (1, 1, 2),
    (3, 1, 4),
    (2, 0, 2),
];
/// Older terrain, with three plain numbers for a position and normals of its own.
const LOOSE: [Load; 5] = [(1, 0, 1), (1, 1, 1), (1, 2, 1), (1, 3, 1), (1, 0, 2)];

/// All that effects and `base` are on. `meshes.py` counts only the first two; the third was met in play, and 47 pieces
/// in the packs have it. The only
/// billboards are effects without bones, with a color.
const SIMPLE: [Load; 3] = [(1, 0, 1), (1, 1, 1), (1, 2, 1)];
const BILLBOARD: [Load; 1] = [(1, 1, 1)];
/// Two meshes in all, without effects, have a second stream of plain numbers.
const PLAIN: [Load; 1] = [(1, 0, 1)];
fn plain(on: &Keys) -> bool {
    on.contains("_TANG0") && !on.contains("_COMPRESSED_TANG")
        || on.contains("_TEX0") && !on.contains("_COMPRESSED_TEX_0")
}

/// The meshes that a family's vertex shader with these switches can be for.
fn loads(family: &str, on: &Keys) -> &'static [Load] {
    let packed = on.contains("_COMPRESSED_VERT");
    if plain(on) {
        let billboard = on.iter().any(|s| s.starts_with("COMMON_BILLBOARD"));
        let no = billboard || on.contains("_INDEX") || matches!(family, "sfx" | "base");
        return match packed && !no {
            true => &PLAIN,
            false => &[],
        };
    }
    if on.contains("COMMON_BILLBOARD") || on.contains("COMMON_BILLBOARD_AXIS_Y") {
        return match packed && !on.contains("_INDEX") && family != "base" {
            true => &BILLBOARD,
            false => &[],
        };
    }
    match (family, packed) {
        ("base", false) => &[],
        ("base", true) if on.contains("_WEIGHT4") => &[],
        // Screens on the bridge of the Pillar of Autumn: two colors that their material leaves unread.
        ("sfx", false) if !on.contains("_COL0") && !on.contains("_INDEX") => &SIMPLE,
        ("sfx", false) => &SIMPLE[..2],
        ("sfx" | "base", true) => &SIMPLE,
        (_, true) => &PACKED,
        (_, false) => &LOOSE,
    }
}

/// One vertex buffer, laid out as 22fb30 does: position, weights, bones, normal, tangents, colors, texture places.
struct Stream {
    slot: u32,
    at: u32,
    /// One entry for each copy of the mesh instead of each corner.
    per_instance: bool,
}
impl Stream {
    fn new(slot: u32) -> Self {
        Self {
            slot,
            at: 0,
            per_instance: false,
        }
    }
    fn of_copies(slot: u32) -> Self {
        Self {
            per_instance: true,
            ..Self::new(slot)
        }
    }
    fn add(&mut self, all: &mut Vec<InputElement>, semantic: &str, index: u32, format: u32) {
        all.push(InputElement {
            semantic: semantic.into(),
            index,
            format,
            slot: self.slot,
            offset: self.at,
            per_instance: self.per_instance,
            step_rate: self.per_instance.into(),
        });
        self.at += match format {
            2 => 16,
            6 => 12,
            13 | 14 | 16 => 8,
            _ => 4,
        };
    }
}

/// Why no draw can ask for a pipeline of the first list, which guessed the formats of a vertex from the shader's inputs.
///
/// Every layout of an Anniversary vertex shader is made by 22fb30 (its one caller is 230083), each element by 22fab0,
/// with formats from the table that 17fbaa8 fills. It has the ones below, and a place of four numbers (2) only for the
/// switch `_VERT_4D`, bit 1 of its mask.
pub fn never(
    families: &BTreeMap<String, anniversary::Family>,
) -> impl Fn(&PipelineDesc) -> Option<&'static str> + use<> {
    let (mut vertex, mut wide) = (BTreeSet::new(), BTreeSet::new());
    for f in families.values() {
        let [shaders, _] = f.stages();
        for (on, id) in shaders {
            vertex.insert(id);
            wide.extend(on.contains("_VERT_4D").then_some(id));
        }
    }
    move |desc| {
        let PipelineDesc::Render(r) = desc else {
            return None;
        };
        if !vertex.contains(&r.vs) {
            return None;
        }
        let made = |e: &InputElement| match e.semantic.as_str() {
            "POSITION" => [2, 6, 14, 16, 38].contains(&e.format),
            "BLENDWEIGHT" => [2, 6, 16, 28, 41].contains(&e.format),
            "BLENDINDICES" => e.format == 30,
            "NORMAL" => [6, 28].contains(&e.format),
            "TANGENT" => [2, 28].contains(&e.format),
            "COLOR" => e.format == 28,
            "TEXCOORD" => [2, 13, 16, 28, 37].contains(&e.format),
            _ => false,
        };
        let four = |e: &InputElement| e.semantic == "POSITION" && e.format == 2;
        if !r.input_layout.iter().all(made) {
            Some("a format that the engine gives no vertex (22fb30)")
        } else if r.input_layout.iter().any(four) && !wide.contains(&r.vs) {
            Some("a place of four numbers without the switch for it (22fb30)")
        } else {
            None
        }
    }
}

fn count(on: &Keys, name: &str) -> u32 {
    (0..5)
        .filter(|i| on.contains(&*format!("_{name}{i}")))
        .count() as u32
}

/// The mesh with this load that a vertex shader with these switches is for.
fn mesh(on: &Keys, (tangents, colors, uvs): Load) -> Option<Vec<InputElement>> {
    let packed = on.contains("_COMPRESSED_VERT");
    let (weights, bones) = (on.contains("_WEIGHT4"), on.contains("_INDEX"));
    let skinned = on.contains("COMMON_VP_USE_SKIN");
    let whole = on.contains("COMMON_VP_USE_SKIN_COMPOUND");
    let fits = weights == skinned
        && bones == (skinned || whole)
        && (packed || !on.contains("_NORM_IN_VERT4"))
        && !(packed && on.contains("_NORM"));
    if !fits {
        return None;
    }
    let mut all = vec![];
    let mut stream = Stream::new(0);
    stream.add(&mut all, "POSITION", 0, if packed { 14 } else { 6 });
    if weights {
        stream = Stream::new(1);
        stream.add(&mut all, "BLENDWEIGHT", 0, 28);
    }
    if bones {
        stream = Stream::new(stream.slot + 1);
        stream.add(&mut all, "BLENDINDICES", 0, 30);
    }
    let mut stream = Stream::new(stream.slot + 1);
    if !packed {
        stream.add(&mut all, "NORMAL", 0, 28);
    }
    let (tangent, uv) = if plain(on) { (2, 16) } else { (28, 37) };
    for (name, n, format) in [
        ("TANGENT", tangents, tangent),
        ("COLOR", colors, 28),
        ("TEXCOORD", uvs, uv),
    ] {
        for i in 0..n {
            stream.add(&mut all, name, i, format);
        }
    }
    Some(all)
}

/// Blades of grass: the corners, then where each blade stands, then the rest of its mesh.
fn grass(on: &Keys) -> Vec<InputElement> {
    let mut all = vec![];
    let packed = on.contains("_COMPRESSED_VERT");
    Stream::new(0).add(&mut all, "POSITION", 0, if packed { 14 } else { 6 });
    let mut rest = Stream::new(2);
    if !packed {
        rest.add(&mut all, "NORMAL", 0, 28);
    }
    rest.add(&mut all, "TANGENT", 0, 28);
    rest.add(&mut all, "TEXCOORD", 0, 37);
    let mut blade = Stream::of_copies(1);
    blade.add(&mut all, "TEXCOORD", 1, 13);
    blade.add(&mut all, "TEXCOORD", 2, 28);
    // Only some blades have it (`_TEX3`), and then it is the last.
    blade.add(&mut all, "TEXCOORD", 3, 28);
    all
}

/// Trails and sparks: one small shape of its own, and everything else once for each copy.
fn copies(family: &str, on: &Keys) -> Option<Vec<InputElement>> {
    let (name, format) = match family {
        "sparks" => (3, 2),
        "trail" if on.contains("_TEX4_4D") => (4, 2),
        "trail" => (4, 16),
        _ => return None,
    };
    let mut all = vec![];
    let mut each = Stream::of_copies(1);
    for e in own(family, on) {
        if (&*e.semantic, e.index) != ("TEXCOORD", name) {
            each.add(&mut all, &e.semantic, e.index, e.format);
        }
    }
    Stream::new(0).add(&mut all, "TEXCOORD", name, format);
    Some(all)
}

/// One stream with just what the switches name.
fn own(family: &str, on: &Keys) -> Vec<InputElement> {
    let mut all = vec![];
    let mut stream = Stream::new(0);
    let has = |name: &str| on.contains(name);
    let position = match (has("_COMPRESSED_VERT"), has("_VERT_2D")) {
        (true, true) => 38,
        (true, false) => 14,
        (false, true) => 16,
        (false, false) if has("_VERT_4D") => 2,
        (false, false) => 6,
    };
    stream.add(&mut all, "POSITION", 0, position);
    if has("_WEIGHT4") {
        stream.add(&mut all, "BLENDWEIGHT", 0, 28);
    }
    if has("_INDEX") {
        stream.add(&mut all, "BLENDINDICES", 0, 30);
    }
    if has("_NORM") {
        let format = if has("_COMPRESSED_NORM") { 28 } else { 6 };
        stream.add(&mut all, "NORMAL", 0, format);
    }
    for i in 0..count(on, "TANG") {
        let format = if has("_COMPRESSED_TANG") { 28 } else { 2 };
        stream.add(&mut all, "TANGENT", i, format);
    }
    for i in 0..count(on, "COL") {
        stream.add(&mut all, "COLOR", i, 28);
    }
    for i in (0..5).filter(|i| has(&format!("_TEX{i}"))) {
        let format = match (
            has(&format!("_COMPRESSED_TEX_{i}")),
            has(&format!("_TEX{i}_4D")),
        ) {
            (true, false) => 37,
            (true, true) => 13,
            (false, false) => 16,
            // Four numbers, but these are small ones.
            (false, true) if matches!((family, i), ("decal", 3) | ("trail" | "sparks", 2)) => 28,
            (false, true) => 2,
        };
        stream.add(&mut all, "TEXCOORD", i, format);
    }
    all
}

/// What the engine draws its full-screen steps with. Recorded twice; both times the color went unread.
fn quad() -> Vec<InputElement> {
    own("", &["_VERT", "_COL0", "_TEX0"].into())
}

/// What the shader reads of a stream. None if something is missing or is a whole number on one side only.
fn read_by(vs: &Dxbc, streams: &[InputElement]) -> Option<Vec<InputElement>> {
    let wanted: Vec<_> = vs.inputs.iter().filter(|p| p.system_value == 0).collect();
    let mut found = vec![];
    for e in streams {
        let kind = match e.format {
            30 => 1,
            14 | 38 => 2,
            _ => 3,
        };
        if let Some(p) = wanted
            .iter()
            .find(|p| p.index == e.index && p.semantic.eq_ignore_ascii_case(&e.semantic))
        {
            if p.component != kind {
                return None;
            }
            found.push(e.clone());
        }
    }
    (found.len() == wanted.len()).then_some(found)
}

/// Everything a vertex shader can be fed with.
fn forms(family: &str, on: &Keys, vs: &Dxbc) -> BTreeSet<Vec<InputElement>> {
    let engine = on.contains("COMMON_VP_PROJ_SPACE") || on.contains("COMMON_VP_SCREEN_SPACE");
    let billboard = on.contains("COMMON_BILLBOARD") || on.contains("COMMON_BILLBOARD_AXIS_Y");
    let mut all = vec![];
    if MESHES.contains(&family) && !engine {
        if NAME_ALL.contains(&family) {
            let load = (count(on, "TANG"), count(on, "COL"), count(on, "TEX"));
            all.extend(mesh(on, load));
        }
        all.extend(loads(family, on).iter().filter_map(|l| mesh(on, *l)));
    }
    let loose = !on.contains("_COMPRESSED_VERT") && !on.contains("_INDEX");
    let step = STEPS.contains(&family) || family == "zfill" && loose || family == "base" && engine;
    if family == "grass" {
        return read(vs, &[grass(on)]).collect();
    }
    if family == "fog" {
        // The sky has no color between its two.
        all.push(own(family, on));
    }
    if step && !billboard {
        match read_by(vs, &quad()) {
            Some(form) => return [form].into_iter().chain(read(vs, &all)).collect(),
            None if !MESHES.contains(&family) => all.push(own(family, on)),
            None => {}
        }
    }
    // The interface is flat, and placed on the screen or by its own matrix.
    let flat = family != "ui" || on.contains("_VERT_2D") && engine;
    if OWN_STREAMS.contains(&family) && flat || family == "rain" && loose {
        all.push(copies(family, on).unwrap_or_else(|| own(family, on)));
    }
    read(vs, &all).collect()
}
fn read<'a>(
    vs: &'a Dxbc,
    all: &'a [Vec<InputElement>],
) -> impl Iterator<Item = Vec<InputElement>> + 'a {
    all.iter().filter_map(|streams| read_by(vs, streams))
}

/// Two shaders that agree on the shared switches can still never meet: an effect reads the mesh's normals only for its
/// Fresnel edge. Halo 2's recorded draws all have it so.
fn meet(family: &str, vs: &Keys, ps: &Keys) -> bool {
    family != "sfx"
        || ps.contains("COMMON_RENDERBLOCK_DUDV")
        || (vs.contains("_NORM_IN_VERT4") || vs.contains("_NORM"))
            == (ps.contains("SFX_SOFT_FRESNEL") || ps.contains("SFX_EDGE_FRESNEL"))
}

fn short(name: &str) -> &str {
    let name = name.strip_prefix("common_").unwrap_or(name);
    name.strip_prefix("pc_sm50_").unwrap_or(name)
}

fn describe(
    rules: &Rules,
    vs: &Dxbc,
    ps: Option<ShaderId>,
    layout: &[InputElement],
    &((colors, depth), (color, alpha), write_mask): &Pass,
) -> Result<PipelineDesc> {
    let (src, dst, op) = rules.anniversary_rgb[color];
    let (src_alpha, dst_alpha) = rules.anniversary_alpha[alpha];
    let desc = RenderDesc {
        vs: vs.id,
        hs: None,
        ds: None,
        ps,
        input_layout: layout.to_vec(),
        topology: 4,
        rtv_formats: colors.to_vec(),
        dsv_format: depth,
        sample_count: 1,
        sample_mask: u32::MAX,
        blend: Blend {
            alpha_to_coverage: false,
            // One setting for every target (203050).
            independent: false,
            targets: vec![BlendTarget {
                enable: (color, alpha) != (rgb::OPAQUE, alpha::OPAQUE),
                src,
                dst,
                op,
                src_alpha,
                dst_alpha,
                op_alpha: 1,
                write_mask,
            }],
        },
        depth_output: DepthOutput::Metal,
    };
    state::check(&desc)?;
    state::elements(&desc, vs)?;
    Ok(state::canonical(&PipelineDesc::Render(Box::new(desc))))
}

pub struct Scene {
    pub list: BTreeMap<PipelineDesc, String>,
    pub left_out: LeftOut,
    /// Shaders by family, to know which draws the rules must give.
    families: BTreeMap<ShaderId, BTreeSet<String>>,
}
impl Scene {
    /// Whether a recorded draw is of a family here. All have rules, so one that they do not give means a rule is wrong.
    pub fn answers_for(&self, desc: &PipelineDesc) -> bool {
        let PipelineDesc::Render(r) = desc else {
            return false;
        };
        let of = |id: &ShaderId| self.families.get(id).cloned().unwrap_or_default();
        let mut names = of(&r.vs);
        if let Some(ps) = &r.ps {
            names = &names & &of(ps);
        }
        !names.is_empty()
    }

    /// For a recorded draw that no rule gives: its family, the switches of its shaders, and how the nearest draw by rule
    /// differs.
    pub fn nearest(
        &self,
        desc: &PipelineDesc,
        families: &BTreeMap<String, anniversary::Family>,
    ) -> Option<String> {
        let PipelineDesc::Render(r) = desc else {
            return None;
        };
        let mut why = String::new();
        for (name, f) in families {
            let switches = |stage: usize, id: ShaderId| -> Vec<String> {
                let all = &f.stages()[stage];
                let of = all.iter().filter(|(_, i)| *i == id);
                of.map(|(on, _)| on.iter().copied().collect::<Vec<_>>().join(" "))
                    .collect()
            };
            let vs = switches(0, r.vs);
            let ps = r.ps.map(|p| switches(1, p));
            if vs.is_empty() || ps.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            why += &format!("{}: vs {vs:?}\n   ps {ps:?}\n", short(name));
        }
        if why.is_empty() {
            return None;
        }
        let layout = |r: &RenderDesc| {
            let one = |e: &InputElement| {
                let InputElement {
                    semantic,
                    index,
                    format,
                    slot,
                    offset,
                    step_rate,
                    ..
                } = e;
                format!("{semantic}{index}:{format}@{slot}+{offset}/{step_rate}")
            };
            r.input_layout.iter().map(one).collect::<Vec<_>>().join(" ")
        };
        let parts = |r: &RenderDesc| {
            [
                format!("targets {:?} {}", r.rtv_formats, r.dsv_format),
                format!("blend {:?}", r.blend),
                format!("streams {}", layout(r)),
                format!(
                    "topology {} samples {} {:x} {:?}",
                    r.topology, r.sample_count, r.sample_mask, r.depth_output
                ),
            ]
        };
        let ours = parts(r);
        let near = self
            .list
            .keys()
            .filter_map(|d| match d {
                PipelineDesc::Render(o) if o.vs == r.vs && o.ps == r.ps => Some(parts(o)),
                _ => None,
            })
            .min_by_key(|o| o.iter().zip(&ours).filter(|(a, b)| a != b).count());
        match near {
            None => why += &format!("   never paired; {}", ours.join("; ")),
            Some(o) => {
                for (a, b) in ours.iter().zip(&o).filter(|(a, b)| a != b) {
                    why += &format!("   drawn {a}\n   ruled {b}\n");
                }
            }
        }
        Some(why)
    }
}

pub fn build(
    rules: &Rules,
    families: &BTreeMap<String, anniversary::Family>,
    asked: &[asked::Asked],
    pack: &Pack,
) -> Result<Scene> {
    let mut scene = Scene {
        list: BTreeMap::new(),
        left_out: LeftOut::new(),
        families: BTreeMap::new(),
    };
    for (name, f) in families {
        let family = short(name);
        let [mut vertex, mut pixel] = f.stages();
        for a in asked.iter().filter(|a| a.entry == family) {
            let made = (
                a.macros.iter().map(String::as_str).collect(),
                Dxbc::parse(&a.code)?.id,
            );
            match a.profile.as_str() {
                "vs_5_0" => vertex.push(made),
                "ps_5_0" => pixel.push(made),
                other => return Err(format!("{family}: {other}").into()),
            }
        }
        for (_, id) in vertex.iter().chain(&pixel) {
            let names = scene.families.entry(*id).or_default();
            names.insert(family.to_owned());
        }
        let known = |all: &[(Keys<'_>, ShaderId)]| -> BTreeSet<String> {
            all.iter()
                .flat_map(|(on, _)| on.iter().map(|s| (*s).to_owned()))
                .collect()
        };
        let both = &known(&vertex) & &known(&pixel);
        let shared = |on: &Keys| -> Vec<String> {
            let on = on.iter().filter(|s| both.contains(**s));
            on.map(|s| (*s).to_owned()).collect()
        };
        let parse = |id: &ShaderId| Dxbc::parse(pack.get(id).ok_or("no code for a shader")?);
        let before = scene.list.len();
        let mut add = |desc| {
            let n = scene.list.len();
            let name = || format!("anniversary/{family}/{n}");
            scene.list.entry(desc).or_insert_with(name);
        };
        let mut partners = BTreeMap::<Vec<String>, Vec<_>>::new();
        let mut unused = 0;
        for (on, id) in &vertex {
            let vs = parse(id)?;
            let forms = forms(family, on, &vs);
            if forms.is_empty() {
                unused += 1;
                continue;
            }
            for layout in &forms {
                for pass in depth_only(family) {
                    add(describe(rules, &vs, None, layout, &pass)?);
                }
            }
            partners
                .entry(shared(on))
                .or_default()
                .push((vs, forms, on));
        }
        let mut alone = 0;
        for (on, id) in &pixel {
            let ps = parse(id)?;
            let passes = passes(family, &|s| on.contains(s))?;
            let mut met = false;
            for (vs, forms, names) in partners.get(&shared(on)).into_iter().flatten() {
                // Switches that the vertex shader lacks can leave the pixel shader without something it reads.
                if !meet(family, names, on) || !ps.reads_unwritten(vs).is_empty() {
                    continue;
                }
                met = true;
                for layout in forms {
                    for pass in &passes {
                        add(describe(rules, vs, Some(*id), layout, pass)?);
                    }
                }
            }
            alone += usize::from(!met);
        }
        for (kind, n) in [
            ("vertex keys that fit no stream", unused),
            ("pixel keys that no vertex shader fits", alone),
        ] {
            let kind = format!("{family}: {kind}");
            *scene.left_out.entry(kind).or_default() += n as u64;
        }
        println!(
            "  {family}: {} pipelines; {unused} of {} vertex keys fit no stream, {alone} of {} pixel keys no vertex shader",
            scene.list.len() - before,
            vertex.len(),
            pixel.len()
        );
    }
    Ok(scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(all: &[InputElement]) -> Vec<(String, u32, u32, u32)> {
        all.iter()
            .map(|e| {
                (
                    format!("{}{}", e.semantic, e.index),
                    e.format,
                    e.slot,
                    e.offset,
                )
            })
            .collect()
    }
    fn place(name: &str, format: u32, slot: u32, offset: u32) -> (String, u32, u32, u32) {
        (name.into(), format, slot, offset)
    }

    /// The strides in the packs, for the same masks.
    #[test]
    fn meshes_are_as_long_as_in_the_packs() {
        let end = |on: &[&'static str], load| {
            let all = mesh(&on.iter().copied().collect(), load).unwrap();
            let last = all.last().unwrap();
            (last.slot, last.offset + 4)
        };
        let packed = ["_VERT", "_COMPRESSED_VERT"];
        for (load, stride) in [
            ((1, 0, 1), 8),
            ((1, 1, 1), 12),
            ((2, 1, 2), 20),
            ((3, 1, 3), 28),
            ((4, 0, 4), 32),
            ((4, 3, 4), 44),
        ] {
            assert_eq!(end(&packed, load), (1, stride));
        }
        // Plain numbers: 16 and 8 bytes, so the last one starts at 16.
        assert_eq!(
            end(&[&packed[..], &["_TEX0"]].concat(), PLAIN[0]),
            (1, 16 + 4)
        );
        assert_eq!(end(&["_VERT"], (1, 0, 1)), (1, 12));
        assert_eq!(end(&["_VERT"], (1, 2, 1)), (1, 20));
    }
    #[test]
    fn weights_and_bones_have_a_stream_each() {
        let base = ["_VERT", "_COMPRESSED_VERT", "_INDEX"];
        let with =
            |more: &[&'static str]| mesh(&base.iter().chain(more).copied().collect(), (1, 0, 1));
        let whole = places(&with(&["COMMON_VP_USE_SKIN_COMPOUND"]).unwrap());
        assert_eq!(whole[1], place("BLENDINDICES0", 30, 1, 0));
        assert_eq!(whole[2], place("TANGENT0", 28, 2, 0));
        let skin = places(&with(&["COMMON_VP_USE_SKIN", "_WEIGHT4"]).unwrap());
        assert_eq!(skin[1], place("BLENDWEIGHT0", 28, 1, 0));
        assert_eq!(skin[2], place("BLENDINDICES0", 30, 2, 0));
        assert_eq!(skin[3], place("TANGENT0", 28, 3, 0));
        // Bones that nothing uses, weights without a skeleton, plain numbers with normals inside.
        assert!(with(&[]).is_none());
        assert!(with(&["COMMON_VP_USE_SKIN_COMPOUND", "_WEIGHT4"]).is_none());
        assert!(mesh(&["_VERT", "_NORM_IN_VERT4"].into(), (1, 0, 1)).is_none());
    }
    #[test]
    fn effects_are_on_the_meshes_that_have_them() {
        let packed = |more: &[&'static str]| -> Keys<'static> {
            ["_VERT", "_COMPRESSED_VERT"]
                .iter()
                .chain(more)
                .copied()
                .collect()
        };
        assert_eq!(loads("sfx", &packed(&[])), SIMPLE);
        assert_eq!(loads("sfx", &packed(&["COMMON_BILLBOARD"])), BILLBOARD);
        assert!(loads("sfx", &packed(&["COMMON_BILLBOARD", "_INDEX"])).is_empty());
        assert!(loads("sfx", &packed(&["COMMON_BILLBOARD", "_TEX0"])).is_empty());
        assert_eq!(loads("glt", &packed(&["_TANG0"])), PLAIN);
        assert!(loads("base", &packed(&["_INDEX", "_WEIGHT4"])).is_empty());
        assert_eq!(loads("zfill", &packed(&[])).len(), 17);
        assert_eq!(loads("zfill", &["_VERT"].into()), LOOSE);
        // `screen_10` on the bridge, loose: normal, tangent, two unread colors, then the texture place, at 16.
        let screen: Keys = ["_VERT", "_TEX0", "_COMPRESSED_TEX_0"].into();
        assert!(loads("sfx", &screen).contains(&(1, 2, 1)));
        assert_eq!(mesh(&screen, (1, 2, 1)).unwrap().last().unwrap().offset, 16);
        assert_eq!(loads("sfx", &["_VERT", "_INDEX"].into()), &SIMPLE[..2]);
        assert_eq!(loads("sfx", &["_VERT", "_COL0"].into()), &SIMPLE[..2]);
    }
    /// The layouts of all four recorded draws.
    #[test]
    fn streams_made_in_code_are_as_recorded() {
        let packed = ["_VERT", "_VERT_2D", "_COMPRESSED_VERT", "_COL0", "_COL1"];
        assert_eq!(
            places(&own("ui", &packed.into())),
            [
                place("POSITION0", 38, 0, 0),
                place("COLOR0", 28, 0, 4),
                place("COLOR1", 28, 0, 8)
            ]
        );
        let text = ["_VERT", "_VERT_2D", "_COL0", "_TEX0"];
        assert_eq!(
            places(&own("ui", &text.into())),
            [
                place("POSITION0", 16, 0, 0),
                place("COLOR0", 28, 0, 8),
                place("TEXCOORD0", 16, 0, 12)
            ]
        );
        assert_eq!(places(&quad())[2], place("TEXCOORD0", 16, 0, 16));
    }

    fn with(family: &str, on: &[&str]) -> Vec<Pass> {
        passes(family, &|s| on.contains(&s)).unwrap()
    }
    #[test]
    fn effects_blend_as_the_game_sets_them_up() {
        // 268190: the particle buffer comes after the kind of blending, distortion last.
        assert_eq!(with("sfx", &["SFX_ALPHA_BLEND"]), [(SCENE, (3, 0), 15)]);
        let buffer = with("sfx", &["SFX_ALPHA_BLEND", "SFX_PARTICLE_BUF"]);
        assert!(buffer.iter().all(|p| p.1 == (7, 6)));
        let bent = ["SFX_PARTICLE_BUF", "COMMON_RENDERBLOCK_DUDV"];
        assert_eq!(with("sfx", &bent), [(FRAME, (3, 1), 15)]);
        // 25a6c0 sets GLT_ALPHA_BLEND for adding too.
        let add = with("glt", &["GLT_ALPHA_BLEND", "GLT_BLEND_ADD"]);
        assert_eq!(add, [(SCENE, (4, 0), 15)]);
        assert_eq!(with("tree", &["COMMON_RENDERBLOCK_SM"])[0].0, SHADOWS);
        assert!(passes("something", &|_| false).is_err());
    }
    /// As recorded in play: the shape in the first stream, what differs from copy to copy in the second.
    #[test]
    fn copies_have_their_own_stream() {
        let each = |all: &[InputElement]| -> Vec<_> {
            all.iter()
                .map(|e| (e.slot, e.offset, e.per_instance))
                .collect()
        };
        let blades = each(&grass(&["_COMPRESSED_VERT"].into()));
        assert_eq!(blades[..3], [(0, 0, false), (2, 0, false), (2, 4, false)]);
        assert_eq!(blades[3..], [(1, 0, true), (1, 8, true), (1, 12, true)]);
        let on = [
            "_VERT", "_NORM", "_COL0", "_TEX0", "_TEX0_4D", "_TEX1", "_TEX2", "_TEX2_4D", "_TEX3",
            "_TEX3_4D", "_TEX4",
        ];
        let trail = each(&copies("trail", &on.into()).unwrap());
        assert_eq!(trail[6..], [(1, 56, true), (0, 0, false)]);
        assert!(copies("decal", &on.into()).is_none());
    }
    #[test]
    fn a_shader_that_writes_depth_has_a_depth_target() {
        for on in [
            &["WRITE_DEPTH"][..],
            &["WRITE_DEPTH", "WRITE_COLOR"],
            &[
                "WRITE_DEPTH",
                "DEPTH_DOWNSAMPLE",
                "DEPTH_DOWNSAMPLE_NORMALS",
            ],
        ] {
            let all = with("fill", on);
            assert!(!all.is_empty() && all.iter().all(|p| p.0.1 == DEPTH));
        }
    }
    #[test]
    fn every_family_has_one_place() {
        let mut all: Vec<_> = MESHES.iter().chain(&STEPS).chain(&OWN_STREAMS).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!((all.len(), n), (30, 30));
        for family in all {
            assert!(!with(family, &[]).is_empty());
        }
    }
}

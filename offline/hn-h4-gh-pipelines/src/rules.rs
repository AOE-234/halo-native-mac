//! The rules: for everything that draws, which passes the engine puts it through and with what state. Each was read from
//! halo4.dll (offsets given). groundhog.dll has the same renderer: at each call the same shaders, surfaces and blends,
//! apart from the few differences noted here.
//! **Never add a pipeline here because something asks for it. Find the rule that should have produced it.**
use crate::Result;
use crate::blend::{
    ADD, ADD_BY_ALPHA, ALPHA, HOLOGRAM_OVER, INVERSE_ALPHA, MULTIPLY, OPAQUE, OVERDRAW,
    PRE_MULTIPLIED, SHADOW_MASK, UNBLENDED, blend, plain,
};
use crate::engine::Engine;
use crate::left_out::LeftOut;
use crate::map::TagId;
use crate::tags::{Explicit, LIST, Look, Part, Reader};
use hn_abi::pipeline::{DepthOutput, RenderDesc, ShaderId};
use hn_shaders::dxbc::Dxbc;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Albedo,
    StaticLighting,
    DynamicLight,
    DepthOnly,
    SpecialView,
    Unlit,
    Transparent,
    Water,
    Decal,
    Particle,
    ScreenEffect,
    ShadowApply,
    Light,
    Decorator,
    ShieldImpact,
    PostProcess,
    SceneHelper,
    Forge,
    Menu,
    Hud,
    NoCallSite,
    ComputeShader,
    Text,
}

impl Rule {
    pub const ALL: [(Self, &str); 23] = [
        (
            Self::Albedo,
            "Opaque mesh parts, entry 1, into the colour and normal targets",
        ),
        (
            Self::StaticLighting,
            "Opaque mesh parts, entries 2 to 11, 17, 34 to 37, into the lit scene (388234, pass 2)",
        ),
        (
            Self::DynamicLight,
            "Mesh parts, entries 25 and 26, added on top (388234, passes 5 and 6)",
        ),
        (
            Self::DepthOnly,
            "Mesh parts, entry 13: shadow maps and the depth pass before the first (passes 3 and 12)",
        ),
        (
            Self::SpecialView,
            "Mesh parts, entries 14, 15, 18, 21 to 24, 27 to 29, 31 to 33: hologram, x-ray, impostor and the like, with the material's blend (386c20)",
        ),
        (
            Self::Unlit,
            "Mesh parts whose material has entry 0: drawn with the material's blend",
        ),
        (
            Self::Transparent,
            "Mesh parts with a blend mode: the lighting entries with that mode, alpha not written (387fe0)",
        ),
        (
            Self::Water,
            "Materials with vertex type 18, entries 2 to 5: first depth only, then the lit scene. A compute shader makes the triangles (355698, 355590)",
        ),
        (
            Self::Decal,
            "`decs`: entry 0 on the decal's own mesh, vertex type 0 or 4, alpha choice 5 (134d34)",
        ),
        (
            Self::Particle,
            "`prt3`, `trac`, `ltvl`, `licn`: entry 0, no vertex buffers but for `licn`, into the lit scene (369c9c, 36d6e8, 36b314)",
        ),
        (
            Self::ScreenEffect,
            "`sefc`, `vmdx` and other materials with a full-screen shader: entry 0 with their blend (32c0d4, 32ca50)",
        ),
        (
            Self::ShadowApply,
            "rasg 52 without a pixel shader, then the shadow filters with blend 13, or none for two of the kinds of shadow (3620c1, 3620e4)",
        ),
        (
            Self::Light,
            "rasg 186, 187, 204: light volumes, added (366668)",
        ),
        (
            Self::Decorator,
            "rasg 47, 70 to 73, 82, 203 on vertex type 15 (3a1cc8)",
        ),
        (
            Self::ShieldImpact,
            "rasg 61 and 119 with the blend that the effect chooses (3705bc, 370cac)",
        ),
        (
            Self::PostProcess,
            "Full-screen rasg shaders at the surfaces their call sites name",
        ),
        (
            Self::SceneHelper,
            "rasg shaders for depth, impostors, fog, water ripples and debugging, by call site",
        ),
        (
            Self::Forge,
            "rasg 188 to 194, 198, 232 to 234: the map editor's lighting (342928 to 3472f0)",
        ),
        (
            Self::Menu,
            "rasg 2, 207 and the `cui_` shaders: menus and the HUD, any blend a menu can name (402c9c to 404b14)",
        ),
        (Self::Hud, "rasg 230 and 231: damage arrows (3e80e0)"),
        (
            Self::NoCallSite,
            "rasg shaders that only a call with a computed number could draw: a small fixed set, so none is missing silently",
        ),
        (
            Self::ComputeShader,
            "every compute shader in a map is a pipeline",
        ),
        (
            Self::Text,
            "letters, pictures and films with the shaders that the engine compiles from texts of its own (38a934)",
        ),
    ];
}

/// D3D11_PRIMITIVE_TOPOLOGY_POINTLIST.
const POINTS: u32 = 1;

type Masks = [u8; 4];
const ALL: Masks = [15; 4];
/// Alpha of the first target stays as it is: the lit scene keeps something else there.
const NO_ALPHA: Masks = [7, 15, 15, 15];
const NO_COLOUR: Masks = [0, 15, 15, 15];
/// While decals that hang on the level's parts are drawn (38ebe4).
const DECALS: Masks = [7, 3, 15, 15];
/// What the last decal pass leaves (1385d2).
const AFTER_DECALS: Masks = [7, 7, 15, 15];

/// Masks and the choice for alpha are the engine's own state between draws. A pass sets them (376628, 3751d0, 38ebe4,
/// 38e8c0, 1382f4), a call with a `rasg` shader mostly does not and gets what the pass before left. For each surface that
/// more than one pass draws to, everything that these leave.
fn left_over(targets: Targets) -> &'static [Masks] {
    match targets {
        LIT | SCREEN | HOLOGRAM => &[ALL, NO_ALPHA],
        GEOMETRY => &[ALL, NO_ALPHA, DECALS, AFTER_DECALS],
        _ => &[],
    }
}

/// The menus' own surfaces also get what the scene left: before a menu is drawn, 3f6398 sets alpha choice 3, and then the
/// mask of the first target to 15 (its mode 1), to 7 (mode 2) or not at all (mode 0). Seen in Halo 4 when a match ends in a
/// film: the menu shapes come right after the scene, with its masks. Groundhog has the same code but no films, and none of
/// its maps was seen to draw a menu so; its list stays without them. Mask 7 is also set by the menu code itself (mode 2 of
/// `3f6398`; `3f858d` in `groundhog.dll`), for a menu part (`42cb54`) that only Halo 4 campaign and Spartan Ops menus
/// contain. No Groundhog map has it, which is why the list is right.
const MENU_AFTER_SCENE: &[Masks] = &[NO_ALPHA];

/// Names of surfaces. The empty name is no surface.
type Targets = &'static [&'static str];
const NOTHING: Targets = &[];
const GEOMETRY: Targets = &["albedo", "normal"];
const LIT: Targets = &["accum_LDR"];
const SCREEN: Targets = &["display"];
const DEPTH: &str = "depth_stencil";
const SHADOW: &str = "shadow_0";
const HOLOGRAM: Targets = &["hologram"];
/// The volume fog has a pass of its own (378210), then is made smaller and blurred.
const FOG: Targets = &["volume_fog"];
const SMALL_FOG: Targets = &["volume_fog_small"];
const DISTORTION: Targets = &["distortion"];

/// DXGI_FORMAT_D32_FLOAT, which Groundhog has for the map editor's shadows alone (`forge_lightmap_shadow`). They are listed
/// as DXGI_FORMAT_D32_FLOAT_S8X24_UINT: the pipeline is the same one, and `hn_metal::archive` finds it for both.
const WITHOUT_STENCIL: u32 = 40;
const WITH_STENCIL: u32 = 20;

/// Alpha choices while the scene is lit: the engine sets 1 for some passes and goes back to 0 (376f3c, 3771c4).
const IN_SCENE: &[u8] = &[0, 1];
const PLAIN: &[u8] = &[0];

/// What a pass fixes about a draw apart from the shaders and the mesh.
#[derive(Clone, Copy)]
struct Pass {
    rule: Rule,
    targets: Targets,
    depth: &'static str,
    alphas: &'static [u8],
    masks: &'static [Masks],
}

/// Everything of a pipeline but its shaders and its input layout, in numbers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct State {
    targets: [u32; 2],
    count: u8,
    depth: u32,
    blend: u8,
    alpha: u8,
    masks: Masks,
    /// A decal that multiplies twice was drawn before: see [`blend`].
    after_double: bool,
}

/// One draw pipeline. Small, because there are very many.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Draw {
    pub vs: ShaderId,
    pub ps: Option<ShaderId>,
    /// Vertex type and entry point.
    layout: (u8, u8),
    topology: u32,
    state: State,
}

impl Draw {
    /// As `left_out::bare_shapes` looks at it.
    pub fn bound(&self) -> (ShaderId, bool, &[u32], u32) {
        let s = &self.state;
        let colors = &s.targets[..usize::from(s.count)];
        (self.vs, self.ps.is_some(), colors, s.depth)
    }

    pub fn desc(&self, engine: &Engine) -> Result<RenderDesc> {
        let s = &self.state;
        Ok(RenderDesc {
            vs: self.vs,
            hs: None,
            ds: None,
            ps: self.ps,
            input_layout: engine
                .layout(self.layout.0, self.layout.1)
                .ok_or("a listed draw has no input layout")?,
            topology: self.topology,
            rtv_formats: s.targets[..usize::from(s.count)].to_vec(),
            dsv_format: s.depth,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: blend(s.blend, s.alpha, s.masks, s.after_double),
            depth_output: DepthOutput::Metal,
        })
    }
}

pub type Uses = BTreeSet<(Rule, [u8; 4])>;

#[derive(Default)]
pub struct List {
    pub draws: HashMap<Draw, Uses>,
    /// What a rule tried and the engine cannot draw, by reason.
    pub skipped: LeftOut,
}

struct Shaders<'r, 'a> {
    vs: &'r Dxbc<'a>,
    ps: Option<&'r Dxbc<'a>>,
    layout: (u8, u8),
    topology: u32,
}

/// Vertex shader, pixel shader, and vertex type and entry point of the layout.
type Joined = (ShaderId, Option<ShaderId>, (u8, u8));
/// If not, why.
type Fits = std::result::Result<(), &'static str>;

struct Builder<'r, 'a> {
    reader: &'r Reader<'a>,
    engine: &'r Engine,
    /// The game has films: menus are also drawn as in [`MENU_AFTER_SCENE`].
    films: bool,
    /// The map has the tag of Promethean Vision (`vmdx`). No map of Groundhog does.
    sees_through_walls: bool,
    list: List,
    /// `mat ` tags that something names.
    named: BTreeSet<TagId>,
    fits: HashMap<Joined, Fits>,
}

/// The two do not fit together in Direct3D either: it joins them by register, and there the names must agree. The games
/// have a few such pairs (rasg 8, a debug view, and entry 27 of some materials); Metal refuses to build them.
fn reads_position_as_data(vs: &Dxbc<'_>, ps: &Dxbc<'_>) -> bool {
    const POSITION: u32 = 1;
    let position = |register| {
        vs.outputs
            .iter()
            .any(|o| o.register == register && o.system_value == POSITION)
    };
    ps.inputs
        .iter()
        .any(|i| i.used != 0 && i.system_value == 0 && position(i.register))
}

/// Where a mesh part is used decides the vertex types it can have.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Level,
    Object,
}

mod vertex {
    pub const WORLD: u8 = 0;
    pub const FLAT_WORLD: u8 = 4;
    pub const PARTICLE_MODEL: u8 = 3;
    pub const SCREEN: u8 = 7;
    /// The same without a colour.
    pub const PLAIN_SCREEN: u8 = 13;
    pub const FILM: u8 = 54;
    pub const PARTICLE: u8 = 10;
    pub const LIGHT_VOLUME: u8 = 12;
    pub const WATER: u8 = 18;
    pub const TRACER: u8 = 44;
}

/// An object whose shape is being blended is drawn with other vertex types: first the parts without the second vertex
/// buffer, then with it (3836a0, 3832e4).
fn blended(vertex: u8) -> &'static [u8] {
    match vertex {
        1 => &[31, 32, 33],
        2 => &[34, 35, 36],
        21 => &[49, 50, 51],
        28 => &[41],
        29 => &[42, 43, 53],
        _ => &[],
    }
}

const LIGHTING: &[u8] = &[2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 17, 34, 35, 36, 37];
/// The others read a second vertex buffer with a place in the level's lightmap (`engine::stream`), which only the level
/// has.
const LIGHTING_WITHOUT_MAP: &[u8] = &[7, 8, 11, 17, 37];

/// The shaders of the engine's own texts, compiled.
pub struct Texts<'a> {
    pub letters: Dxbc<'a>,
    /// A picture as it is, and one that has only its brightness.
    pub pictures: [Dxbc<'a>; 2],
    pub film_vertex: Dxbc<'a>,
    pub film: Dxbc<'a>,
}

/// The draws with them. They are in no map, so this belongs to the game.
pub fn texts(texts: &Texts<'_>, engine: &Engine) -> Result<List> {
    // Letters go wherever the menus and the HUD do: the screen, their own surface in each of its formats, and the screens
    // that stand in the level.
    let mut surfaces = BTreeMap::<u32, BTreeSet<u8>>::new();
    for (name, alphas) in [
        (SCREEN[0], IN_SCENE),
        (LIT[0], IN_SCENE),
        ("dynamic_cui_0", &[0, 3]),
    ] {
        for &format in engine.formats(name).ok_or("a surface without a format")? {
            surfaces.entry(format).or_default().extend(alphas);
        }
    }
    let depth = engine
        .formats(DEPTH)
        .and_then(|f| f.first())
        .ok_or("no format for the depth")?;
    let mut list = List::default();
    let pictures = texts
        .pictures
        .iter()
        .map(|ps| (&texts.letters, ps, vertex::SCREEN));
    for (vs, ps, vertex) in pictures.chain([(&texts.film_vertex, &texts.film, vertex::FILM)]) {
        if !ps.reads_unwritten(vs).is_empty() {
            return Err("two shaders of the engine's texts do not fit together".into());
        }
        let states = [0, *depth]
            .into_iter()
            .flat_map(|d| [(d, OPAQUE), (d, ALPHA)]);
        for ((depth, blend), (&target, alphas)) in
            states.flat_map(|s| surfaces.iter().map(move |t| (s, t)))
        {
            for (&masks, &alpha) in left_over(SCREEN)
                .iter()
                .flat_map(|m| alphas.iter().map(move |a| (m, a)))
            {
                let state = State {
                    targets: [target, 0],
                    count: 1,
                    depth,
                    blend,
                    alpha,
                    masks,
                    after_double: false,
                };
                let draw = Draw {
                    vs: vs.id,
                    ps: Some(ps.id),
                    layout: (vertex, 0),
                    topology: LIST,
                    state,
                };
                list.draws
                    .entry(draw)
                    .or_default()
                    .insert((Rule::Text, *b"text"));
            }
        }
    }
    Ok(list)
}

/// Lists every draw of one map. `films`: of a game that has them.
pub fn draws(reader: &Reader<'_>, engine: &Engine, films: bool) -> Result<List> {
    let mut b = Builder {
        reader,
        engine,
        films,
        sees_through_walls: reader.map.of_kind(b"vmdx").next().is_some(),
        list: List::default(),
        named: BTreeSet::new(),
        fits: HashMap::new(),
    };
    b.meshes()?;
    b.effects()?;
    b.water()?;
    let explicit = reader.explicit()?;
    b.explicit(&explicit)?;
    b.the_rest()?;
    Ok(b.list)
}

impl<'r, 'a> Builder<'r, 'a> {
    fn skip(&mut self, why: String) {
        *self.list.skipped.entry(why).or_default() += 1;
    }

    /// Whether Direct3D could make the draw: the layout gives what the vertex shader reads, and the vertex shader what
    /// the pixel shader reads. Without a layout the engine gives up on the draw (397458 returns false): so it does for
    /// every rigid object whose shape is being blended (vertex type 33), whose layout lacks TEXCOORD5.
    fn fits(&mut self, s: &Shaders<'_, '_>) -> Fits {
        let engine = self.engine;
        *self.fits.entry((s.vs.id, s.ps.map(|p| p.id), s.layout)).or_insert_with(|| {
            let layout = engine.layout(s.layout.0, s.layout.1).ok_or("the engine has no input layout")?;
            for i in s.vs.inputs.iter().filter(|i| i.system_value == 0) {
                if !layout.iter().any(|e| e.index == i.index && e.semantic.eq_ignore_ascii_case(&i.semantic)) {
                    return Err("the vertex shader reads something the input layout does not give");
                }
            }
            match s.ps {
                Some(ps) if !ps.reads_unwritten(s.vs).is_empty() => {
                    Err("the pixel shader reads something the vertex shader does not write")
                }
                Some(ps) if reads_position_as_data(s.vs, ps) => {
                    Err("the pixel shader reads data from the register of the vertex shader's position")
                }
                _ => Ok(()),
            }
        })
    }

    fn add(&mut self, kind: [u8; 4], s: &Shaders<'_, '_>, pass: &Pass, mode: u8) -> Result<()> {
        if let Err(why) = self.fits(s) {
            self.skip(format!(
                "{:?}: {why} (vertex type {})",
                pass.rule, s.layout.0
            ));
            return Ok(());
        }
        let engine = self.engine;
        // Whether the scene is being lit is a state of its own, so every draw into it can meet both choices for alpha.
        let alphas: BTreeSet<u8> = pass
            .alphas
            .iter()
            .chain(if pass.targets == LIT { IN_SCENE } else { &[] })
            .copied()
            .collect();
        let after_double: &[bool] = if pass.rule == Rule::Decal && pass.targets.len() > 1 {
            &[false, true]
        } else {
            &[false]
        };
        let formats = |name: &str| engine.formats(name).map(<[u32]>::to_vec);
        // Only surfaces that a game has. `main` stops if one is missing that `Game::without` does not name.
        let Some(targets) = pass
            .targets
            .iter()
            .map(|t| formats(t))
            .collect::<Option<Vec<_>>>()
        else {
            self.skip(format!(
                "{:?}: this game has no {:?}",
                pass.rule, pass.targets
            ));
            return Ok(());
        };
        let depth = if pass.depth.is_empty() {
            0
        } else {
            formats(pass.depth)
                .and_then(|f| f.first().copied())
                .ok_or(pass.depth)?
        };
        let depth = if depth == WITHOUT_STENCIL {
            WITH_STENCIL
        } else {
            depth
        };
        let draw = |state| Draw {
            vs: s.vs.id,
            ps: s.ps.map(|p| p.id),
            layout: s.layout,
            topology: s.topology,
            state,
        };
        // One surface in several formats is several states; two targets have one format each.
        let choices = targets.first().map_or(1, Vec::len);
        for choice in 0..choices {
            let mut numbers = [0; 2];
            for (n, t) in numbers.iter_mut().zip(&targets) {
                *n = *t
                    .get(choice)
                    .or(t.first())
                    .ok_or_else(|| format!("no format is known for {:?}", pass.targets))?;
            }
            for &alpha in &alphas {
                for (&masks, &after_double) in pass
                    .masks
                    .iter()
                    .flat_map(|m| after_double.iter().map(move |a| (m, a)))
                {
                    // Without targets, what is blended and written makes no difference.
                    let (blend, alpha, masks) = if targets.is_empty() {
                        (OPAQUE, 0, ALL)
                    } else {
                        (plain(mode), alpha, masks)
                    };
                    let state = State {
                        targets: numbers,
                        count: targets.len() as u8,
                        depth,
                        blend,
                        alpha,
                        masks,
                        after_double,
                    };
                    self.list
                        .draws
                        .entry(draw(state))
                        .or_default()
                        .insert((pass.rule, kind));
                }
            }
        }
        Ok(())
    }

    /// One material in one pass, for each of the entry points that it has.
    fn material(
        &mut self,
        kind: [u8; 4],
        part: Part,
        entries: &[u8],
        mode: u8,
        pass: &Pass,
    ) -> Result<()> {
        let reader = self.reader;
        for &entry in entries {
            let Some((vs, _)) = reader.vertex(part.look.shaders, entry, part.vertex)? else {
                continue;
            };
            let ps = reader.pixel(part.look.shaders, entry)?;
            if ps.is_none() && !pass.targets.is_empty() && pass.rule != Rule::DepthOnly {
                self.skip(format!(
                    "{:?}: a vertex shader without a pixel shader (entry {entry})",
                    pass.rule
                ));
                continue;
            }
            self.add(
                kind,
                &Shaders {
                    vs,
                    ps,
                    layout: (part.vertex, entry),
                    topology: part.topology,
                },
                pass,
                mode,
            )?;
        }
        Ok(())
    }

    fn meshes(&mut self) -> Result<()> {
        let reader = self.reader;
        let map = &reader.map;
        let mut parts = BTreeSet::new();
        for (place, kind, materials, meshes) in [
            (Place::Object, b"mode", 0x48, 0x68),
            (Place::Level, b"sbsp", 0x160, 0x4a8),
        ] {
            for (_, tag) in map.of_kind(kind) {
                let (materials, meshes) =
                    (map.block(tag.at + materials)?, map.block(tag.at + meshes)?);
                let found = reader
                    .parts(materials, meshes, &mut self.named, &mut self.list.skipped)
                    .map_err(|e| format!("{}: {e}", tag.name))?;
                parts.extend(found.into_iter().map(|p| (place, *kind, p)));
            }
        }
        // Cloth: the engine makes the mesh itself, as a list of world vertices.
        for (_, tag) in map.of_kind(b"clwd") {
            if let Some(look) = reader.look_of(tag.at + 12, &mut self.named)? {
                parts.insert((
                    Place::Object,
                    *b"clwd",
                    Part {
                        look,
                        vertex: vertex::WORLD,
                        topology: LIST,
                    },
                ));
            }
        }
        for (place, kind, part) in parts {
            self.mesh_part(place, kind, part)?;
        }
        Ok(())
    }

    fn mesh_part(&mut self, place: Place, kind: [u8; 4], part: Part) -> Result<()> {
        self.passes(place, kind, part)?;
        if place == Place::Object {
            for &vertex in blended(part.vertex) {
                self.passes(place, kind, Part { vertex, ..part })?;
            }
        }
        Ok(())
    }

    fn passes(&mut self, place: Place, kind: [u8; 4], part: Part) -> Result<()> {
        let mode = part.look.blend;
        let pass = |rule, targets, depth, alphas, masks| Pass {
            rule,
            targets,
            depth,
            alphas,
            masks,
        };
        let see_through = |targets| pass(Rule::Transparent, targets, DEPTH, IN_SCENE, &[NO_ALPHA]);
        let lit = |targets| pass(Rule::StaticLighting, targets, DEPTH, PLAIN, &[ALL]);
        // 23 is "no blend" by another number.
        let opaque = matches!(mode, OPAQUE | UNBLENDED);
        if opaque {
            self.material(
                kind,
                part,
                &[1],
                OPAQUE,
                &pass(Rule::Albedo, GEOMETRY, DEPTH, PLAIN, &[ALL]),
            )?;
            self.material(kind, part, LIGHTING, OPAQUE, &lit(LIT))?;
        }
        if mode != OPAQUE {
            self.material(kind, part, LIGHTING, mode, &see_through(LIT))?;
        }
        if place == Place::Object {
            // It can also be drawn for a menu or into the picture on a weapon: both are plain colour targets.
            for targets in [SCREEN, &["dynamic_accum"]] {
                let pass = if opaque {
                    lit(targets)
                } else {
                    see_through(targets)
                };
                self.material(kind, part, LIGHTING_WITHOUT_MAP, mode, &pass)?;
            }
        }
        // 386c20: these passes choose the blend themselves.
        self.material(
            kind,
            part,
            &[25, 26],
            ADD,
            &pass(Rule::DynamicLight, LIT, DEPTH, IN_SCENE, &[NO_ALPHA]),
        )?;
        for depth in [SHADOW, DEPTH] {
            self.material(
                kind,
                part,
                &[13],
                OPAQUE,
                &pass(Rule::DepthOnly, NOTHING, depth, PLAIN, &[ALL]),
            )?;
        }
        self.material(
            kind,
            part,
            &[13],
            OPAQUE,
            &pass(Rule::DepthOnly, GEOMETRY, DEPTH, PLAIN, &[[0; 4]]),
        )?;
        // Promethean Vision marks what stands out in the depth alone, while the lit scene stays bound (32aea4, 32af3c).
        if self.sees_through_walls {
            self.material(
                kind,
                part,
                &[13],
                OPAQUE,
                &pass(Rule::DepthOnly, LIT, DEPTH, PLAIN, &[[0; 4]]),
            )?;
        }
        let special = |targets, masks| pass(Rule::SpecialView, targets, DEPTH, PLAIN, masks);
        // Each entry's pixel shaders write one target, but for 24, which writes two.
        // The blend is the material's; ALPHA only for "no blend" (386cfc). For the others it is more than is needed.
        for blend in BTreeSet::from([mode, ALPHA]) {
            self.material(
                kind,
                part,
                &[21, 22, 23, 31, 32, 33],
                blend,
                &special(LIT, &[NO_ALPHA]),
            )?;
            self.material(kind, part, &[21, 22, 23], blend, &special(GEOMETRY, &[ALL]))?;
            self.material(
                kind,
                part,
                &[31, 32, 33],
                blend,
                &special(GEOMETRY, &[ALL, NO_COLOUR]),
            )?;
        }
        self.material(kind, part, &[31, 32, 33], ALPHA, &special(NOTHING, &[ALL]))?;
        self.material(kind, part, &[24], mode, &special(GEOMETRY, &[ALL]))?;
        // Parts that lie on the level like decals (38ebe4).
        self.material(
            kind,
            part,
            &[24],
            mode,
            &pass(Rule::SpecialView, GEOMETRY, DEPTH, IN_SCENE, &[DECALS]),
        )?;
        self.material(
            kind,
            part,
            &[14, 15, 18, 27, 28, 29],
            mode,
            &special(LIT, &[NO_ALPHA]),
        )?;
        self.material(
            kind,
            part,
            &[14, 15, 18, 27, 28, 29],
            mode,
            &special(FOG, &[NO_ALPHA]),
        )?;
        // Entry 15 leaves the blend as the draw before had it (386cea).
        for blend in [OPAQUE, ADD, ALPHA, PRE_MULTIPLIED] {
            self.material(kind, part, &[15], blend, &special(LIT, &[NO_ALPHA]))?;
        }
        self.material(
            kind,
            part,
            &[14, 15, 18, 27, 28, 29],
            mode,
            &special(DISTORTION, &[NO_ALPHA]),
        )?;
        // A hologram is drawn in up to four rounds, each with its blend (393100).
        for blend in BTreeSet::from([mode, OPAQUE, ADD, HOLOGRAM_OVER]) {
            self.material(
                kind,
                part,
                &[14, 15, 18, 21, 22, 23, 24, 27, 28, 29],
                blend,
                &special(HOLOGRAM, &[ALL]),
            )?;
        }
        // Decals on objects: with the scene's choice for alpha, and into the colours alone when the normals are kept.
        for targets in [GEOMETRY, &["albedo"]] {
            self.material(
                kind,
                part,
                &[0],
                mode,
                &pass(Rule::Unlit, targets, DEPTH, IN_SCENE, &[ALL, NO_ALPHA]),
            )?;
        }
        self.material(
            kind,
            part,
            &[0],
            mode,
            &pass(Rule::Unlit, LIT, DEPTH, IN_SCENE, &[NO_ALPHA]),
        )
    }

    fn effects(&mut self) -> Result<()> {
        let reader = self.reader;
        let map = &reader.map;
        let mut parts = BTreeSet::new();
        for (_, tag) in map.of_kind(b"decs") {
            for at in map.block(tag.at + 0x1c)?.each(0x7c) {
                const FOLLOWS_THE_SURFACE: u32 = 2;
                let vertex = if map.u32(at + 4)? & FOLLOWS_THE_SURFACE != 0 {
                    vertex::WORLD
                } else {
                    vertex::FLAT_WORLD
                };
                parts.extend(reader.look(at + 8)?.map(|look| (*b"decs", look, vertex)));
            }
        }
        for (_, tag) in map.of_kind(b"prt3") {
            for vertex in [vertex::PARTICLE_MODEL, vertex::PARTICLE] {
                parts.extend(
                    reader
                        .look(tag.at + 0x40)?
                        .map(|look| (*b"prt3", look, vertex)),
                );
            }
        }
        for (kind, list, size, place, vertex) in [
            (b"ltvl", 0, 0x190, 4, vertex::LIGHT_VOLUME),
            (b"trac", 0x14, 0x298, 0x164, vertex::TRACER),
        ] {
            for (_, tag) in map.of_kind(kind) {
                for at in map.block(tag.at + list)?.each(size) {
                    parts.extend(reader.look(at + place)?.map(|look| (*kind, look, vertex)));
                }
            }
        }
        for (_, tag) in map.of_kind(b"licn") {
            parts.extend(
                reader
                    .look(tag.at + 4)?
                    .map(|look| (*b"licn", look, vertex::SCREEN)),
            );
        }
        for (_, tag) in map.of_kind(b"vmdx") {
            // The view, the level in it and, one block further, what stands out in it.
            for at in [8, 0x14].into_iter().map(|o| map.block(tag.at + o)) {
                let block = at?;
                if block.count > 1 {
                    return Err(format!(
                        "{}: {} materials where one was known",
                        tag.name, block.count
                    ));
                }
                if block.count == 1 {
                    parts.extend(
                        reader
                            .look(block.first)?
                            .map(|look| (*b"vmdx", look, vertex::SCREEN)),
                    );
                }
            }
            for at in map.block(tag.at + 0x20)?.each(0x20) {
                for thing in map.block(at + 0x14)?.each(0x4c) {
                    parts.extend(
                        reader
                            .look(thing + 8)?
                            .map(|look| (*b"vmdx", look, vertex::SCREEN)),
                    );
                }
            }
        }
        for (_, tag) in map.of_kind(b"sefc") {
            for at in map.block(tag.at + 4)?.each(0x118) {
                parts.extend(
                    reader
                        .look_of(at + 0x108, &mut self.named)?
                        .map(|look| (*b"sefc", look, vertex::SCREEN)),
                );
            }
        }
        for (kind, look, vertex) in parts {
            let part = Part {
                look,
                vertex,
                topology: LIST,
            };
            if kind == *b"decs" {
                const COLOUR_AND_NORMAL: &[Masks] = &[[7, 3, 15, 15]];
                for targets in [GEOMETRY, &["accum_LDR", "normal"]] {
                    let pass = Pass {
                        rule: Rule::Decal,
                        targets,
                        depth: DEPTH,
                        alphas: &[5],
                        masks: COLOUR_AND_NORMAL,
                    };
                    self.material(kind, part, &[0], look.blend, &pass)?;
                }
            } else if vertex == vertex::SCREEN && kind != *b"licn" {
                self.screen_effect(kind, look)?;
            } else {
                let pass = Pass {
                    rule: Rule::Particle,
                    targets: LIT,
                    depth: DEPTH,
                    alphas: IN_SCENE,
                    masks: &[NO_ALPHA],
                };
                self.material(kind, part, &[0], look.blend, &pass)?;
                // Those that bend what is behind them.
                let bends = Pass {
                    targets: DISTORTION,
                    ..pass
                };
                for mode in BTreeSet::from([look.blend, ADD, ADD_BY_ALPHA]) {
                    self.material(kind, part, &[0], mode, &bends)?;
                }
            }
        }
        Ok(())
    }

    /// The shaders fetch the triangles themselves, by number.
    fn water(&mut self) -> Result<()> {
        const ENTRIES: [u8; 4] = [2, 3, 4, 5];
        let reader = self.reader;
        for (_, tag) in reader.map.of_kind(b"mat ") {
            let Some(look) = reader.look(tag.at)? else {
                continue;
            };
            for entry in ENTRIES {
                let Some((vs, _)) = reader.vertex(look.shaders, entry, vertex::WATER)? else {
                    continue;
                };
                let ps = reader.pixel(look.shaders, entry)?;
                let shaders = |ps| Shaders {
                    vs,
                    ps,
                    layout: (vertex::WATER, entry),
                    topology: LIST,
                };
                let depth = Pass {
                    rule: Rule::Water,
                    targets: NOTHING,
                    depth: DEPTH,
                    alphas: PLAIN,
                    masks: &[ALL],
                };
                self.add(tag.kind, &shaders(None), &depth, OPAQUE)?;
                if ps.is_none() {
                    continue;
                }
                let lit = Pass {
                    targets: LIT,
                    depth: "depth_stencil_read_only",
                    alphas: IN_SCENE,
                    masks: &[NO_ALPHA],
                    ..depth
                };
                // The pass sets 5, then the material sets its own.
                for mode in BTreeSet::from([look.blend, PRE_MULTIPLIED]) {
                    self.add(tag.kind, &shaders(ps), &lit, mode)?;
                }
            }
        }
        Ok(())
    }

    fn screen_effect(&mut self, kind: [u8; 4], look: Look) -> Result<()> {
        let part = Part {
            look,
            vertex: vertex::SCREEN,
            topology: LIST,
        };
        for (targets, depth) in [
            (LIT, ""),
            (LIT, DEPTH),
            (SCREEN, ""),
            (&["fullscreen_warp"], ""),
        ] {
            let pass = Pass {
                rule: Rule::ScreenEffect,
                targets,
                depth,
                alphas: PLAIN,
                masks: &[ALL, NO_ALPHA],
            };
            self.material(kind, part, &[0, 1], look.blend, &pass)?;
        }
        Ok(())
    }

    /// `mat ` tags that no mesh and no effect above names: the engine puts them on by name or number. A full-screen
    /// shader is drawn like a screen effect, one for meshes can go on any object. So does `mdsv`, which is how an object
    /// appears and dissolves.
    fn the_rest(&mut self) -> Result<()> {
        let reader = self.reader;
        let materials = reader
            .map
            .of_kind(b"mat ")
            .map(|(id, tag)| (Some(id), *b"mat ", tag.at));
        let dissolve = reader
            .map
            .of_kind(b"mdsv")
            .map(|(_, tag)| (None, *b"mdsv", tag.at + 0xac));
        for (id, kind, at) in materials.chain(dissolve) {
            if id.is_some_and(|id| self.named.contains(&id)) {
                continue;
            }
            let Some(look) = reader.look(at)? else {
                continue;
            };
            let Some(m) = reader.material(look.shaders) else {
                continue;
            };
            let types: BTreeSet<u8> = m.pairs().map(|(_, vertex)| vertex).collect();
            for &vertex in &types {
                match vertex {
                    vertex::SCREEN => self.screen_effect(kind, look)?,
                    0 | 1 | 2 | 11 | 21 | 28 | 29 | 47 | 48 => {
                        self.mesh_part(
                            Place::Object,
                            kind,
                            Part {
                                look,
                                vertex,
                                topology: LIST,
                            },
                        )?;
                    }
                    // Comes with the shape that it blends: `mesh_part`.
                    _ if types.iter().any(|&t| blended(t).contains(&vertex)) => {}
                    _ => self.skip(format!(
                        "no rule draws vertex type {vertex} of a `{}` that no tag names: {}",
                        String::from_utf8_lossy(&kind),
                        reader.map.tag(look.shaders)?.name
                    )),
                }
            }
        }
        Ok(())
    }

    fn explicit(&mut self, shaders: &[Explicit]) -> Result<()> {
        let reader = self.reader;
        // Entry points that a call site was found for, by shader.
        let mut called = BTreeSet::new();
        for call in CALLS {
            for &number in call.shaders {
                let Some(Explicit {
                    vertex: Some(vertex),
                    pixel,
                }) = shaders.get(usize::from(number)).copied()
                else {
                    continue;
                };
                self.call(
                    number,
                    vertex,
                    call.pixel
                        .map_or(pixel, |n| shaders.get(usize::from(n)).and_then(|s| s.pixel)),
                    call,
                    &mut called,
                )?;
            }
        }
        for (number, shader) in (0u8..).zip(shaders) {
            let Some(id) = shader.vertex else { continue };
            let tag = reader.map.tag(id)?;
            let Some(m) = reader.material(id) else {
                if tag.kind != *b"mat " {
                    let kind = String::from_utf8_lossy(&tag.kind);
                    self.skip(format!(
                        "rasg {number} is a `{kind}` of the old kind, which nothing calls: {}",
                        tag.name
                    ));
                }
                continue;
            };
            for (entry, vertex) in m.pairs() {
                if called.contains(&(number, entry))
                    || !IN_COMPUTED_CALLS.contains(&vertex)
                    || reader.pixel(id, entry)?.is_none()
                {
                    continue;
                }
                for (targets, depth) in [
                    (LIT, ""),
                    (LIT, DEPTH),
                    (SCREEN, ""),
                    (SCREEN, DEPTH),
                    (&["aux_small"], ""),
                ] {
                    // Like every call with a `rasg` shader it gets what the pass before left.
                    let (alphas, masks) = match left_over(targets) {
                        [] => (PLAIN, &[ALL][..]),
                        left => (IN_SCENE, left),
                    };
                    let pass = Pass {
                        rule: Rule::NoCallSite,
                        targets,
                        depth,
                        alphas,
                        masks,
                    };
                    let own = Some((id, entry));
                    for mode in [OPAQUE, ADD, ALPHA] {
                        self.explicit_draw(id, own, entry, vertex, LIST, None, &pass, mode)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn call(
        &mut self,
        number: u8,
        tag: TagId,
        pixel: Option<TagId>,
        call: &Call,
        called: &mut BTreeSet<(u8, u8)>,
    ) -> Result<()> {
        let reader = self.reader;
        let look = match reader.map.tag(tag)? {
            t if t.kind == *b"mat " => {
                self.named.insert(tag);
                let Some(look) = reader.look(t.at)? else {
                    return Ok(());
                };
                Some(look)
            }
            _ => None,
        };
        let shaders = look.map_or(tag, |l| l.shaders);
        let pixel = if look.is_some() { Some(shaders) } else { pixel };
        let Some(m) = reader.material(shaders) else {
            return Ok(());
        };
        for (entry, vertex) in m.pairs() {
            if !(call.entries.is_empty() || call.entries.contains(&entry))
                || !(call.vertices.is_empty() || call.vertices.contains(&vertex))
            {
                continue;
            }
            called.insert((number, entry));
            let passes = call.passes(self.films);
            let own = look.map(|l| [l.blend]);
            let modes = match (&own, call.blends) {
                (Some(own), []) => &own[..],
                (_, modes) => modes,
            };
            let bare = call.no_buffers.then_some((vertex::PARTICLE, 0));
            for (pass, &mode) in passes
                .iter()
                .flat_map(|p| modes.iter().map(move |m| (p, m)))
            {
                for &topology in &[LIST, POINTS][..if call.points { 2 } else { 1 }] {
                    if !call.no_pixel && pixel.is_none() && !pass.targets.is_empty() {
                        self.skip(format!(
                            "{:?}: rasg {number} has no pixel shader for its colours",
                            pass.rule
                        ));
                        continue;
                    }
                    self.explicit_draw(
                        shaders,
                        pixel.filter(|_| !call.no_pixel).map(|id| {
                            // The pixel shader of another number has only entry 0.
                            let other = look.is_none() && call.pixel.is_some();
                            (id, if other { 0 } else { entry })
                        }),
                        entry,
                        vertex,
                        topology,
                        bare,
                        pass,
                        mode,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The engine binds the layout that the vertex shader was made for, if the call has none of its own.
    #[allow(clippy::too_many_arguments)]
    fn explicit_draw(
        &mut self,
        vs: TagId,
        // With its entry point.
        ps: Option<(TagId, u8)>,
        entry: u8,
        vertex: u8,
        topology: u32,
        own: Option<(u8, u8)>,
        pass: &Pass,
        mode: u8,
    ) -> Result<()> {
        let reader = self.reader;
        let Some((vs, made_for)) = reader.vertex(vs, entry, vertex)? else {
            return Ok(());
        };
        let ps = match ps {
            // Asked for by the call, so without it there is no such draw: never one without a pixel shader instead.
            Some((id, entry)) => match reader.pixel(id, entry)? {
                None => {
                    self.skip(format!(
                        "{:?}: a vertex shader without a pixel shader (entry {entry})",
                        pass.rule
                    ));
                    return Ok(());
                }
                found => found,
            },
            None => None,
        };
        let layout = own.or(made_for).unwrap_or((vertex, entry));
        self.add(
            *b"rasg",
            &Shaders {
                vs,
                ps,
                layout,
                topology,
            },
            pass,
            mode,
        )?;
        // Some full-screen calls bind the layout without a colour: a shader that reads none is drawn with either.
        if pass.rule == Rule::PostProcess && layout.0 == vertex::SCREEN {
            let layout = (vertex::PLAIN_SCREEN, layout.1);
            self.add(
                *b"rasg",
                &Shaders {
                    vs,
                    ps,
                    layout,
                    topology,
                },
                pass,
                mode,
            )?;
        }
        Ok(())
    }
}

/// One or more places in the engine that draw with shaders of the `rasg` tag, by number.
struct Call {
    rule: Rule,
    shaders: &'static [u8],
    /// Take the pixel shader of this number instead.
    pixel: Option<u8>,
    /// Only the vertex shader is bound.
    no_pixel: bool,
    /// Also as single points.
    points: bool,
    /// The shader fetches its data by number: no input layout.
    no_buffers: bool,
    /// Empty: every one that the shader has.
    entries: &'static [u8],
    vertices: &'static [u8],
    targets: Targets,
    depth: &'static str,
    /// Empty: the blend of the material.
    blends: &'static [u8],
    alphas: &'static [u8],
    masks: &'static [Masks],
}

impl Call {
    /// The passes that these places draw in. `films`: of a game that has them.
    fn passes(&self, films: bool) -> Vec<Pass> {
        let own_masks = Pass {
            rule: self.rule,
            targets: self.targets,
            depth: self.depth,
            alphas: self.alphas,
            masks: self.masks,
        };
        let left = left_over(self.targets);
        let mut passes = vec![own_masks];
        if !left.is_empty() {
            passes.push(Pass {
                alphas: IN_SCENE,
                masks: left,
                ..own_masks
            });
        }
        if films && self.rule == Rule::Menu && self.targets != LIT {
            passes.push(Pass {
                masks: MENU_AFTER_SCENE,
                ..own_masks
            });
        }
        // The scene's and the hologram's depth stay bound for most of what is drawn over them.
        if matches!(self.targets, LIT | HOLOGRAM) && self.depth.is_empty() {
            passes.extend_from_within(..);
            let half = passes.len() / 2;
            passes[half..].iter_mut().for_each(|p| p.depth = DEPTH);
        }
        passes
    }
}

const fn call(
    rule: Rule,
    shaders: &'static [u8],
    targets: Targets,
    depth: &'static str,
    blends: &'static [u8],
) -> Call {
    Call {
        rule,
        shaders,
        pixel: None,
        no_pixel: false,
        points: false,
        no_buffers: false,
        entries: &[],
        vertices: &[],
        targets,
        depth,
        blends,
        alphas: PLAIN,
        masks: &[ALL],
    }
}
/// Without a pixel shader.
const fn bare(
    shaders: &'static [u8],
    vertices: &'static [u8],
    targets: Targets,
    depth: &'static str,
) -> Call {
    Call {
        no_pixel: true,
        vertices,
        ..call(Rule::SceneHelper, shaders, targets, depth, &[OPAQUE])
    }
}

const OFF: &[u8] = &[OPAQUE];
/// The first 16 modes: a menu's own number is cut to these.
const MENU_BLENDS: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
/// Those that a material or an effect can name.
const NAMED_BLENDS: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const FORGE_ROUNDS: &[u8] = &[19, 20];
const FORGE_LIGHT: &[u8] = &[188, 189, 190, 191, 192];
const FORGE_PARTS: &[Masks] = &[
    ALL,
    NO_COLOUR,
    [1, 15, 15, 15],
    [2, 15, 15, 15],
    [3, 15, 15, 15],
    [4, 15, 15, 15],
    [8, 15, 15, 15],
    [12, 15, 15, 15],
];
const EVERY_BLEND: &[u8] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];
const MENU: &[u8] = &[
    2, 132, 133, 134, 135, 136, 141, 155, 199, 200, 208, 210, 213, 214, 215, 216, 217, 218, 219,
    221, 222, 223, 224, 225, 226, 227, 228, 229, 235,
];
/// Copy, blur, and the copy that a glow begins with.
const BEHIND_MENUS: &[u8] = &[2, 34, 220];
const SHADOW_FILTERS: &[u8] = &[53, 76, 77, 78, 79, 84, 86, 87, 161, 162, 181, 182];
const DECORATORS: &[u8] = &[47, 70, 71, 72, 73, 82, 203];

/// Vertex types of the calls whose shader number is worked out while playing, so that it cannot be read from the code
/// (36207f, 37f8af, 37fb71, 37fee3, 380ad0, 395515, 3a22c4, 3e80f5, 3f7963). All other calls name their number.
const IN_COMPUTED_CALLS: [u8; 4] = [7, 13, 15, 16];

const CALLS: &[Call] = &[
    // Full screen, by the surface that the call names.
    Call {
        masks: &[ALL, NO_ALPHA],
        ..call(
            Rule::PostProcess,
            &[51, 7, 54, 60, 212, 18, 33, 74, 2, 34, 238],
            SCREEN,
            "",
            OFF,
        )
    },
    call(
        Rule::PostProcess,
        &[18, 33, 74],
        &["display", "antialias_lastframe"],
        "",
        OFF,
    ),
    call(
        Rule::PostProcess,
        &[2, 10, 11, 29, 34, 35, 39, 49, 66, 159],
        &["aux_small"],
        "",
        OFF,
    ),
    call(
        Rule::PostProcess,
        &[2, 34, 220],
        &["hologram_temp"],
        "",
        OFF,
    ),
    call(Rule::PostProcess, &[2], &["normal"], "", OFF),
    call(Rule::PostProcess, &[2, 50], LIT, "", OFF),
    // A plain copy: its callers choose the blend.
    call(Rule::PostProcess, &[2], SCREEN, "", NAMED_BLENDS),
    call(Rule::PostProcess, &[2], LIT, "", NAMED_BLENDS),
    call(Rule::PostProcess, &[39, 11, 34], SMALL_FOG, "", OFF),
    call(Rule::PostProcess, &[34], &["volume_fog"], "", OFF),
    call(Rule::PostProcess, &[60], &["depth_camera"], "", OFF),
    call(
        Rule::PostProcess,
        &[159],
        &["aux_volumetric_light_shafts_temp"],
        "",
        OFF,
    ),
    Call {
        masks: &[ALL, NO_ALPHA],
        ..call(Rule::PostProcess, &[37], LIT, "", OFF)
    },
    Call {
        masks: &[ALL, NO_ALPHA],
        ..call(Rule::PostProcess, &[81], LIT, "", &[])
    },
    Call {
        entries: &[0],
        ..call(
            Rule::PostProcess,
            &[209],
            &["aux_volumetric_light_shafts_temp"],
            "",
            &[],
        )
    },
    Call {
        entries: &[1],
        ..call(
            Rule::PostProcess,
            &[209],
            &["aux_volumetric_light_shafts"],
            "",
            &[],
        )
    },
    call(Rule::PostProcess, &[22, 24], HOLOGRAM, "", &[]),
    call(Rule::PostProcess, &[24], LIT, "", &[]),
    call(
        Rule::PostProcess,
        &[22, 24, 238],
        HOLOGRAM,
        "",
        &[OPAQUE, ALPHA, PRE_MULTIPLIED],
    ),
    call(
        Rule::PostProcess,
        &[22, 24, 238],
        LIT,
        "",
        &[OPAQUE, ALPHA, PRE_MULTIPLIED],
    ),
    Call {
        alphas: &[0, 1],
        masks: &[ALL, NO_ALPHA],
        ..call(Rule::PostProcess, &[54, 59], LIT, DEPTH, &[PRE_MULTIPLIED])
    },
    call(Rule::PostProcess, &[144], LIT, DEPTH, OFF),
    Call {
        alphas: IN_SCENE,
        masks: &[ALL, NO_ALPHA],
        ..call(Rule::PostProcess, &[46], LIT, DEPTH, NAMED_BLENDS)
    },
    call(Rule::PostProcess, &[46], LIT, "", NAMED_BLENDS),
    // Shadows and lights.
    bare(&[52, 190], &[], NOTHING, SHADOW),
    bare(&[52], &[], NOTHING, DEPTH),
    bare(&[190], &[], NOTHING, "forge_lightmap_shadow"),
    Call {
        rule: Rule::ShadowApply,
        blends: &[OPAQUE, ADD],
        masks: &[ALL, NO_ALPHA, [6, 15, 15, 15], [1, 15, 15, 15]],
        ..bare(&[52], &[16], &["shadow_mask"], DEPTH)
    },
    // It marks the stencil alone (362984), whatever the blend and the mask are at the time.
    Call {
        rule: Rule::Light,
        blends: EVERY_BLEND,
        masks: &[
            NO_COLOUR,
            [1, 15, 15, 15],
            [3, 15, 15, 15],
            [6, 15, 15, 15],
            [8, 15, 15, 15],
        ],
        alphas: IN_SCENE,
        ..bare(&[52], &[16], LIT, DEPTH)
    },
    Call {
        masks: &[NO_ALPHA, [6, 15, 15, 15], [1, 15, 15, 15]],
        ..call(
            Rule::ShadowApply,
            SHADOW_FILTERS,
            &["shadow_mask"],
            DEPTH,
            &[SHADOW_MASK, OPAQUE],
        )
    },
    // The blur of a light's shadow sets no blending (361d41, 37f9b9). A hologram drawn before leaves its own (394d51) when
    // nothing that casts the shadow has a solid part.
    call(
        Rule::ShadowApply,
        &[85],
        &["shadow_variance"],
        "",
        &[OPAQUE, ADD, PRE_MULTIPLIED],
    ),
    // The pass for shadows sets the first surface alone (34e90c, 361d6b, 361e50). The scene's second one stays bound if
    // nothing between them took it away. Seen in Forge on Nebula.
    Call {
        rule: Rule::ShadowApply,
        ..bare(&[52], &[16], &["shadow_mask", "normal"], DEPTH)
    },
    Call {
        masks: &[NO_ALPHA, [6, 15, 15, 15], [1, 15, 15, 15]],
        ..call(
            Rule::ShadowApply,
            SHADOW_FILTERS,
            &["shadow_mask", "normal"],
            DEPTH,
            &[SHADOW_MASK, OPAQUE],
        )
    },
    call(
        Rule::ShadowApply,
        &[85],
        &["shadow_variance", "normal"],
        "",
        &[OPAQUE, ADD],
    ),
    Call {
        alphas: IN_SCENE,
        masks: &[NO_ALPHA],
        ..call(Rule::Light, &[186, 187, 204], LIT, DEPTH, &[ADD])
    },
    // Pieces of the scene.
    call(Rule::Decorator, DECORATORS, GEOMETRY, DEPTH, OFF),
    Call {
        alphas: IN_SCENE,
        masks: &[NO_ALPHA],
        ..call(Rule::ShieldImpact, &[61, 119], LIT, DEPTH, NAMED_BLENDS)
    },
    Call {
        masks: &[ALL, NO_COLOUR],
        ..bare(&[17], &[0], GEOMETRY, DEPTH)
    },
    Call {
        entries: &[0],
        masks: &[NO_ALPHA],
        ..call(Rule::SceneHelper, &[25], LIT, "", &[ALPHA])
    },
    Call {
        entries: &[0],
        masks: &[NO_ALPHA],
        ..call(Rule::SceneHelper, &[25], LIT, DEPTH, &[ALPHA])
    },
    Call {
        entries: &[13],
        ..call(Rule::SceneHelper, &[25], FOG, "", OFF)
    },
    Call {
        entries: &[13],
        masks: &[ALL, NO_ALPHA, [1, 15, 15, 15]],
        ..call(Rule::SceneHelper, &[25], FOG, DEPTH, &[OPAQUE, ADD])
    },
    Call {
        masks: &[NO_ALPHA],
        ..call(Rule::SceneHelper, &[139], LIT, DEPTH, &[ALPHA])
    },
    // Drawn from a buffer that the shader reads itself (109c20, 379ff0).
    Call {
        masks: &[NO_ALPHA],
        no_buffers: true,
        ..call(Rule::SceneHelper, &[139], LIT, DEPTH, &[PRE_MULTIPLIED])
    },
    call(Rule::SceneHelper, &[20], LIT, DEPTH, &[ADD, ALPHA]),
    call(Rule::SceneHelper, &[20], SCREEN, "", &[ALPHA]),
    Call {
        pixel: Some(157),
        ..call(Rule::SceneHelper, &[20], LIT, DEPTH, &[ADD])
    },
    // It sets no blend (38b3b0), and what comes before it takes one from the game's data.
    call(Rule::SceneHelper, &[1], SCREEN, "", NAMED_BLENDS),
    call(Rule::SceneHelper, &[55], LIT, DEPTH, OFF),
    call(Rule::SceneHelper, &[116, 117], GEOMETRY, DEPTH, OFF),
    Call {
        entries: &[13],
        ..bare(&[116], &[], NOTHING, SHADOW)
    },
    Call {
        entries: &[13],
        ..bare(&[116], &[], NOTHING, DEPTH)
    },
    Call {
        masks: &[[0; 4]],
        ..call(Rule::SceneHelper, &[45], &["albedo"], DEPTH, OFF)
    },
    Call {
        masks: &[ALL, [8, 15, 15, 15], NO_COLOUR],
        ..call(Rule::SceneHelper, &[118, 152], LIT, DEPTH, OFF)
    },
    call(Rule::SceneHelper, &[118, 152], LIT, "", OFF),
    call(Rule::SceneHelper, &[118, 152], GEOMETRY, DEPTH, OFF),
    Call {
        masks: &[ALL, NO_ALPHA],
        ..call(Rule::SceneHelper, &[118], SCREEN, "", &[OPAQUE, ALPHA])
    },
    call(Rule::SceneHelper, &[118], HOLOGRAM, "", OFF),
    call(Rule::SceneHelper, &[118], &["normal"], "", OFF),
    call(Rule::SceneHelper, &[118], &["aux_small"], "", OFF),
    call(
        Rule::SceneHelper,
        &[118],
        &["shadow_variance"],
        "",
        &[OPAQUE, ADD, PRE_MULTIPLIED],
    ),
    call(
        Rule::SceneHelper,
        &[128],
        &["atmosphere_fog_table_buffer"],
        "",
        OFF,
    ),
    Call {
        masks: &[NO_ALPHA],
        ..call(Rule::SceneHelper, &[128], LIT, DEPTH, &[OVERDRAW])
    },
    Call {
        entries: &[1],
        ..call(
            Rule::SceneHelper,
            &[56],
            &["patchy_fog_buffer0", "patchy_fog_buffer1"],
            "",
            OFF,
        )
    },
    Call {
        entries: &[0],
        masks: &[NO_ALPHA],
        ..call(Rule::SceneHelper, &[56], LIT, DEPTH, &[INVERSE_ALPHA])
    },
    Call {
        entries: &[0],
        ..call(
            Rule::SceneHelper,
            &[241],
            &["aux_water_interaction_height"],
            "",
            &[ADD],
        )
    },
    Call {
        entries: &[1],
        ..call(
            Rule::SceneHelper,
            &[241],
            &["aux_water_interaction_slope"],
            "",
            OFF,
        )
    },
    // Groundhog only (354ed8 there): in Halo 4 this number is a shader of the old kind that nothing calls.
    Call {
        masks: &[NO_ALPHA],
        ..call(Rule::SceneHelper, &[58], LIT, "", OFF)
    },
    // The map editor.
    call(
        Rule::Forge,
        &[193],
        &["dynamic_forge_compressed_lightmap"],
        "",
        OFF,
    ),
    call(Rule::Forge, &[194], SCREEN, "", OFF),
    Call {
        entries: &[0, 1, 2, 4, 5],
        ..call(Rule::Forge, &[198], &["dynamic_forge_postprocess"], "", OFF)
    },
    Call {
        entries: &[3],
        ..call(
            Rule::Forge,
            &[198],
            &["dynamic_forge_postprocess"],
            "",
            &[21],
        )
    },
    call(
        Rule::Forge,
        &[189, 191],
        &["dynamic_forge_per_vertex"],
        "",
        OFF,
    ),
    // Light that is gathered in several rounds into the parts of a colour: lists and single points, added up, multiplied
    // or thinned out. The surface and the part are worked out while playing (347ca0, 344ad8).
    Call {
        points: true,
        masks: FORGE_PARTS,
        ..call(
            Rule::Forge,
            FORGE_LIGHT,
            &["dynamic_forge_lighting"],
            "",
            &[OPAQUE, MULTIPLY],
        )
    },
    Call {
        points: true,
        ..call(
            Rule::Forge,
            FORGE_LIGHT,
            &["dynamic_forge_lighting"],
            "",
            FORGE_ROUNDS,
        )
    },
    Call {
        points: true,
        masks: FORGE_PARTS,
        ..call(
            Rule::Forge,
            FORGE_LIGHT,
            &["dynamic_forge_sun_half_width"],
            "",
            &[OPAQUE, MULTIPLY],
        )
    },
    Call {
        points: true,
        ..call(
            Rule::Forge,
            FORGE_LIGHT,
            &["dynamic_forge_sun_half_width"],
            "",
            FORGE_ROUNDS,
        )
    },
    Call {
        points: true,
        masks: FORGE_PARTS,
        ..call(
            Rule::Forge,
            FORGE_LIGHT,
            &["dynamic_forge_per_vertex"],
            "",
            &[OPAQUE, MULTIPLY],
        )
    },
    Call {
        points: true,
        ..call(
            Rule::Forge,
            FORGE_LIGHT,
            &["dynamic_forge_per_vertex"],
            "",
            FORGE_ROUNDS,
        )
    },
    call(
        Rule::Forge,
        &[118],
        &["dynamic_forge_postprocess"],
        "",
        FORGE_ROUNDS,
    ),
    Call {
        masks: &[ALL, [1, 15, 15, 15], [4, 15, 15, 15]],
        ..call(
            Rule::Forge,
            &[188],
            &["dynamic_forge_sun_half_width"],
            "",
            &[OPAQUE, MULTIPLY],
        )
    },
    Call {
        masks: &[ALL, [1, 15, 15, 15], [4, 15, 15, 15]],
        ..call(
            Rule::Forge,
            &[188],
            &["dynamic_forge_lighting"],
            "",
            &[OPAQUE, MULTIPLY],
        )
    },
    // Screens that stand in the level.
    call(Rule::Menu, MENU, LIT, DEPTH, MENU_BLENDS),
    call(Rule::Menu, &[207], LIT, DEPTH, MENU_BLENDS),
    // Menus and the HUD. Their colours are drawn with alpha choice 3 (3f6398).
    Call {
        alphas: &[0, 3],
        ..call(Rule::Menu, MENU, &["dynamic_cui_0"], "", MENU_BLENDS)
    },
    // The blur and the glow behind a menu go through surfaces of its own (3f3785, 3f6278, 3f73e0, 4c71e9). Their copies
    // (3f7928) set no state at all, so they get what the menu's last shape or the scene left. Seen in Forge with four
    // players: the first copy of the glow, with a blend of the shapes.
    Call {
        alphas: &[0, 1, 3],
        masks: &[ALL, NO_ALPHA],
        ..call(
            Rule::PostProcess,
            BEHIND_MENUS,
            &["dynamic_cui_0"],
            "",
            NAMED_BLENDS,
        )
    },
    call(Rule::Menu, &[2], &["cui_4k"], "", OFF),
    Call {
        alphas: &[0, 3],
        ..call(Rule::Menu, &[207], &["dynamic_cui_0"], "", MENU_BLENDS)
    },
    Call {
        alphas: &[0, 3],
        ..call(Rule::Menu, &[207], &["dynamic_cui_0"], DEPTH, MENU_BLENDS)
    },
    call(Rule::Hud, &[230], SCREEN, "", OFF),
    Call {
        alphas: IN_SCENE,
        masks: &[ALL, NO_ALPHA],
        ..call(Rule::Hud, &[231], SCREEN, "", &[ALPHA, PRE_MULTIPLIED])
    },
    Call {
        masks: &[ALL, NO_ALPHA],
        ..call(Rule::Hud, &[231], LIT, "", &[ALPHA, PRE_MULTIPLIED])
    },
];

/// Every surface that a rule names, to compare with the games' tables.
pub fn surfaces() -> BTreeSet<&'static str> {
    let own = [
        GEOMETRY,
        LIT,
        SCREEN,
        HOLOGRAM,
        DISTORTION,
        &[
            "depth_stencil_read_only",
            "dynamic_accum",
            "fullscreen_warp",
            "aux_small",
            DEPTH,
            SHADOW,
        ],
    ];
    let called = CALLS
        .iter()
        .flat_map(|c| c.targets.iter().chain([&c.depth]));
    own.into_iter()
        .flatten()
        .chain(called)
        .copied()
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::{ALPHA_CHOICES, COUNT};

    #[test]
    fn calls_name_real_modes_and_no_shader_twice() {
        for call in CALLS {
            assert!(
                call.blends.iter().all(|&b| b < COUNT)
                    && call.alphas.iter().all(|&a| a < ALPHA_CHOICES)
            );
            assert!(call.masks.iter().flatten().all(|&m| m < 16) && call.targets.len() <= 2);
            let numbers: BTreeSet<_> = call.shaders.iter().collect();
            assert_eq!(numbers.len(), call.shaders.len(), "{:?}", call.shaders);
            assert!(
                !call.targets.is_empty() || call.no_pixel && !call.depth.is_empty(),
                "{:?}",
                call.shaders
            );
        }
    }

    /// A match that ends in a film draws the menus with the mask of the scene: 7 on the first target. Only Halo 4 has films.
    #[test]
    fn menus_after_a_film_keep_the_masks_of_the_scene() {
        let after_scene = |call: &Call, films| {
            call.passes(films)
                .iter()
                .any(|p| p.masks.iter().any(|m| m[0] == 7))
        };
        let mut surfaces = BTreeSet::new();
        for call in CALLS.iter().filter(|c| c.rule == Rule::Menu) {
            if call.targets == LIT {
                // The lit scene has that mask in both games, and films add nothing to it.
                assert!(after_scene(call, true) && after_scene(call, false));
                assert_eq!(call.passes(true).len(), call.passes(false).len());
                continue;
            }
            surfaces.extend(call.targets);
            assert!(after_scene(call, true), "{:?}", call.shaders);
            assert!(!after_scene(call, false), "{:?}", call.shaders);
            // The same draw but for the mask: every blend, alpha choice and depth of the call.
            let added = &call.passes(true)[call.passes(false).len()..];
            assert_eq!(added.len(), 1);
            assert_eq!(added[0].masks, MENU_AFTER_SCENE);
            assert_eq!(
                (added[0].targets, added[0].depth, added[0].alphas),
                (call.targets, call.depth, call.alphas)
            );
        }
        assert_eq!(surfaces, BTreeSet::from([&"cui_4k", &"dynamic_cui_0"]));
        // Nothing but the menus changes with films.
        for call in CALLS.iter().filter(|c| c.rule != Rule::Menu) {
            assert_eq!(call.passes(true).len(), call.passes(false).len());
        }
        let films: Vec<_> = crate::GAMES.iter().map(|g| (g.folder, g.films)).collect();
        assert_eq!(films, [("halo4", true), ("groundhog", false)]);
    }

    /// The two kinds that random play found on 28 December 2026: state that stays from the draw before.
    #[test]
    fn draws_that_set_no_state_get_what_was_left() {
        let calls = |shader: u8, targets: &[&str]| {
            CALLS
                .iter()
                .filter(|c| c.shaders.contains(&shader) && c.targets == targets)
                .flat_map(|c| c.passes(false).into_iter().map(move |p| (c, p)))
                .collect::<Vec<_>>()
        };
        for &shader in BEHIND_MENUS {
            let passes = calls(shader, &["dynamic_cui_0"]);
            for &mode in NAMED_BLENDS {
                for alpha in [0, 1, 3] {
                    for mask in [ALL, NO_ALPHA] {
                        assert!(
                            passes.iter().any(|(c, p)| c.blends.contains(&mode)
                                && p.alphas.contains(&alpha)
                                && p.masks.contains(&mask)),
                            "{shader}: {mode}, {alpha}, {mask:?}"
                        );
                    }
                }
            }
        }
        // A light's shadow behind a hologram.
        for shader in [85, 118] {
            for mode in [OPAQUE, ADD, PRE_MULTIPLIED] {
                let blurs = calls(shader, &["shadow_variance"]);
                assert!(
                    blurs.iter().any(|(c, _)| c.blends.contains(&mode)),
                    "{shader}: {mode}"
                );
            }
        }
        // Whatever goes to a shadow surface alone also goes there with the scene's second surface.
        for call in CALLS.iter().filter(|c| c.rule == Rule::ShadowApply) {
            let &[first] = call.targets else { continue };
            for &shader in call.shaders {
                let both = calls(shader, &[first, "normal"]);
                assert!(
                    both.iter()
                        .any(|(c, p)| c.no_pixel == call.no_pixel && p.depth == call.depth),
                    "{shader} on {first}"
                );
            }
        }
    }

    #[test]
    fn every_rule_has_its_text() {
        let known: BTreeSet<Rule> = Rule::ALL.iter().map(|r| r.0).collect();
        assert_eq!(known.len(), Rule::ALL.len());
        assert!(CALLS.iter().all(|c| known.contains(&c.rule)));
        assert_eq!(Rule::ALL[21].0, Rule::ComputeShader);
        assert_eq!(Rule::ALL[22].0, Rule::Text);
    }

    #[test]
    fn a_position_is_not_data() {
        let shader = |inputs, outputs| Dxbc {
            id: ShaderId([0; 16]),
            stage: hn_shaders::dxbc::Stage::Vertex,
            version: 0,
            inputs,
            outputs,
            chunks: vec![],
        };
        let line = |semantic: &str, system_value, register, used| hn_shaders::dxbc::Param {
            semantic: semantic.into(),
            index: 0,
            system_value,
            component: 3,
            register,
            mask: 15,
            used,
        };
        let vs = shader(
            vec![],
            vec![line("SV_Position", 1, 0, 0), line("TEXCOORD", 0, 1, 0)],
        );
        let reads = |p| reads_position_as_data(&vs, &shader(vec![p], vec![]));
        assert!(reads(line("TEXCOORD", 0, 0, 3)));
        assert!(!reads(line("TEXCOORD", 0, 0, 0)) && !reads(line("TEXCOORD", 0, 1, 3)));
        assert!(!reads(line("SV_Position", 1, 0, 3)));
    }

    #[test]
    fn blended_shapes_end_in_types_of_their_own() {
        for vertex in 0..55 {
            assert!(
                blended(vertex)
                    .iter()
                    .all(|&v| v > 30 && blended(v).is_empty())
            );
        }
    }
}

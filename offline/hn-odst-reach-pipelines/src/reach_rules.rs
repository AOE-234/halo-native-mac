//! Which pipelines Reach can ask for: one rule for each kind of draw, read from `haloreach.dll` and applied to the tags
//! of a map. There is no recording of Reach to compare with, but every map was started (`checks/BOOT-ODST-REACH.zsh`), and
//! what a draw can take over from the one before it was learned there (`with_left_overs`).
use crate::reach_map::{Kind, Map, Result, TagId};
use crate::reach_tables::{
    LIST, STRIP, TWO_STEP_DECAL, blend, engine_layout, format::*, keys, layout, mode, vertex,
};
use crate::reach_tags::{Material, Mesh, Part, Reader};
use hn_abi::pipeline::{
    BlendTarget, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc, ShaderId,
};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// Every rule: its name in the list, and what it stands for.
pub const RULES: [(&str, &str); 29] = [
    (
        "albedo",
        "opaque meshes into the two surface buffers (253704, 2988ac)",
    ),
    (
        "depth_first",
        "opaque meshes, depth before colour (253bd8, 298b40)",
    ),
    (
        "static_lighting",
        "opaque meshes, stored light into the scene (253818, 2989e4)",
    ),
    (
        "one_pass",
        "materials that write surface and light in one step (25379c, 26df64, 26e2a0)",
    ),
    (
        "dynamic_light",
        "opaque meshes, once more for a light that moves (254fa0, 298a50)",
    ),
    ("shadow", "meshes into a shadow map (253888, 298a94)"),
    ("transparent", "see-through materials on meshes (284d40)"),
    (
        "active_camo",
        "meshes that bend the scene behind them (2a2588)",
    ),
    ("mesh_decal", "decals that are part of a mesh (29ab5c)"),
    (
        "model_picture",
        "a model drawn into a picture of its own, for menus and the HUD (25b73c)",
    ),
    ("water", "water surfaces (2593cc)"),
    (
        "boundary",
        "edges of game areas and shields around objects (295a30)",
    ),
    (
        "particle",
        "particles, contrails, light volumes and beams into the scene (284d40)",
    ),
    (
        "particle_half_size",
        "particles into the smaller target (27288c)",
    ),
    (
        "distortion",
        "effects that bend the finished picture (26dbfc)",
    ),
    ("decal", "decals that effects leave behind (22cf30)"),
    ("screen_effect", "full-screen materials (23efec)"),
    (
        "shadow_apply",
        "shadow maps into the light mask or the scene (28c8e0, 28d410)",
    ),
    ("light_apply", "lights on the finished surfaces (276398)"),
    ("decorator", "grass and other small copies (2a0b40)"),
    (
        "imposter",
        "flat stand-ins for far objects and level pieces (25a298, 25ac70, 25f1ac)",
    ),
    (
        "weather",
        "rain, splashes and sparks (289368 to 2898ac, 168110)",
    ),
    ("fog", "fog over the scene (25fac4, 29c510, 29eea8)"),
    (
        "scene_helper",
        "stencil, occlusion, shield and ripple steps between passes",
    ),
    ("post_process", "full-screen steps (269e04 to 26ade4)"),
    (
        "menu",
        "menu pictures; the widget chooses the blend (27401c, 2f549c, 2f63dc)",
    ),
    ("hud", "HUD widgets (2ddd8c, 2e105c, 26dd90)"),
    (
        "text",
        "text and films, with the shaders the engine compiles when it starts",
    ),
    ("compute", "compute shaders of the numbered list"),
];

/// Tag kinds that are read here, directly or through another tag.
const DRAWING: &str = "rmsh rmd  rmw  rmhg rmtr rmfl rmcs rmss rmgl rmmx rmfs rmfu rmt2 rmdf prt3 beam cntl ltvl decs \
    rasg pixl vtsh cmps glps glvs chdt chgd mode sbsp Lbsp sddt clwd";

/// Every other kind in the 42 maps: sound, physics, animation, text, and places where meshes and materials are put.
const NOT_DRAWING: &str = "achi adlg aigl airs ant! atgf bbcr bdpd bipd bitm bloc bsdt cddf cfxs chad char chmt cine \
    cisc citr cmoe coll colo coop cpem cpgd cptl crea csdt ctrl cusc cust dctr draw drdf effe effg efsc eqip flck \
    fogg foot form frms gegl gldf gmeg gpix gptd grfr hcfd hlmt igpd iimz impo ingd jmad jpt! lens lgtd ligh locs \
    lsnd mach matg mdlg mgls mlib motl msit mulg nclt pecp perf pfmc pfpt phmo play pmcg pmdf pmov pphy proj rain \
    rmbl rmop rwrd sLdT sadt scen scmb scnr sdzg sefc sfx+ sgp! shit sidt siin sirp skya smdt sncl snd! snde snmm \
    snmx spk! sqtm srad ssao ssce stli styl term trak udlg ugh! uise unic vehi wadt wave weap wetn wezr wgtz wigl \
    wind wpdp wpdt wrdt wsdt wxcg zone";

/// Kinds that start with the engine's common object data.
const OBJECTS: &str = "bipd bloc crea ctrl efsc eqip mach proj scen ssce term vehi weap";

const NO_ALPHA: [u8; 4] = [7, 15, 15, 15];
const ALL: [u8; 4] = [15; 4];
const SURFACE: &[u32] = &[RGBA8_SRGB, R10G10B10A2];
const SCENE: &[u32] = &[R11G11B10];
const SCREEN: &[u32] = &[RGBA8];
/// The light mask, with the second surface buffer still bound from the step before.
const MASK_AND_SURFACE: &[u32] = &[RGBA8, R10G10B10A2];
/// Targets of a model's own picture: the engine's (294d24) and a menu's (2f1a2c, 2f29a8).
const PICTURES: [&[u32]; 2] = [&[RGBA8_SRGB], &[RGBA8]];

#[derive(Clone, Default)]
pub struct Uses {
    pub rules: BTreeSet<&'static str>,
    pub kinds: BTreeSet<Kind>,
    /// One bit per map.
    pub maps: u64,
}

impl Uses {
    pub fn merge(&mut self, other: Self) {
        self.rules.extend(other.rules);
        self.kinds.extend(other.kinds);
        self.maps |= other.maps;
    }
}

#[derive(Default)]
pub struct List {
    pub pipelines: BTreeMap<PipelineDesc, Uses>,
    /// Combinations a rule tried and the material has no shaders for, by reason.
    pub skipped: BTreeMap<String, u64>,
}

/// Separate alpha as the engine unpacks it (source, destination, operation), for the settings 1, 3 and 5 of `keys`.
const SETTING_1: [u32; 3] = [2, 1, 1];
const SETTING_3: [u32; 3] = [7, 1, 1];
const SETTING_5: [u32; 3] = [14, 6, 1];

/// The engine writes "off" only as one value: everything taken as it is, and all four channels written.
fn switch(t: &mut BlendTarget) {
    let colour = [t.src, t.dst, t.op];
    let alpha = [t.src_alpha, t.dst_alpha, t.op_alpha];
    t.enable = (colour, alpha, t.write_mask) != (SETTING_1, SETTING_1, 15);
}

/// What is drawn flat over the finished picture, or over a copy of it.
const FLAT: [&str; 4] = ["menu", "text", "hud", "screen_effect"];

/// The write mask and the separate alpha setting are not part of a draw's own state: they stay from one draw to the
/// next, and the passes set them at different moments. So a draw can come with each that is used on the same targets,
/// whatever its rule says. All of these were seen while playing. Alpha: 1 on the scene, 1 and 5 on the surface buffers,
/// 3 on the screen and on meshes that write depth first. Masks: with and without alpha on the scene and under menus,
/// text and the HUD, and for decals on the second surface buffer. The engine's own full-size steps (`rasg`) set neither:
/// on a split screen they follow the other player's HUD, so they are listed with every setting.
fn with_left_overs(desc: &PipelineDesc, uses: &Uses) -> Vec<PipelineDesc> {
    let PipelineDesc::Render(first) = desc else {
        return vec![];
    };
    let mut all = vec![first.clone()];
    let targets = &first.rtv_formats[..];
    let decal = uses.rules.iter().any(|r| r.ends_with("decal"));
    let own_step = uses.kinds.contains(&Kind(*b"rasg"));
    let place = match targets {
        [_, ..] if own_step => Some(0),
        t if t == SCENE => Some(0),
        &[_] if uses.rules.iter().any(|r| FLAT.contains(r)) => Some(0),
        t if t == SURFACE && decal => Some(1),
        _ => None,
    };
    let mut flipped = first.clone();
    if let Some(place) = place {
        let blend = &mut flipped.blend;
        if targets.len() > 1 && !blend.independent {
            // One setting for all targets so far. The mask that stays is the first target's alone.
            blend.independent = true;
            blend.targets = vec![blend.targets[0].clone(); targets.len()];
        }
        if let Some(t) = blend
            .targets
            .get_mut(place)
            .filter(|t| matches!(t.write_mask, 7 | 15))
        {
            t.write_mask ^= 8;
            switch(t);
            all.push(flipped);
        }
    }
    let used = targets.len();
    let blends = |r: &RenderDesc| r.blend.targets.iter().take(used).any(|t| t.enable);
    let settings: &[[u32; 3]] = match targets {
        _ if own_step => &[SETTING_1, SETTING_3, SETTING_5],
        t if t == SCENE => &[SETTING_1],
        t if t == SURFACE && uses.rules.contains("depth_first") => {
            &[SETTING_1, SETTING_3, SETTING_5]
        }
        t if t == SURFACE => &[SETTING_1, SETTING_5],
        t if t == SCREEN || t == [RGBA8_SRGB] => &[SETTING_3],
        _ => &[],
    };
    let is_mode_4 = |r: &RenderDesc| {
        r.blend
            .targets
            .first()
            .is_some_and(|t| (t.src, t.dst, t.op) == (9, 3, 1))
    };
    for r in all.clone() {
        let extra: &[[u32; 3]] = if is_mode_4(&r) { &[[7, 5, 1]] } else { &[] };
        for alpha in settings.iter().chain(extra) {
            if !own_step && !blends(&r) && *alpha != SETTING_3 {
                continue;
            }
            let mut r = r.clone();
            for t in r.blend.targets.iter_mut().take(used) {
                [t.src_alpha, t.dst_alpha, t.op_alpha] = *alpha;
                switch(t);
            }
            all.push(r);
        }
    }
    all.into_iter().map(PipelineDesc::Render).collect()
}

impl List {
    /// Adds [`with_left_overs`] of everything.
    pub fn add_left_overs(&mut self) {
        let more: Vec<_> = self
            .pipelines
            .iter()
            .flat_map(|(desc, uses)| {
                with_left_overs(desc, uses)
                    .into_iter()
                    .map(|d| (d, uses.clone()))
            })
            .collect();
        for (desc, uses) in more {
            self.pipelines.entry(desc).or_default().merge(uses);
        }
    }
    fn add(&mut self, kind: Kind, draw: &Draw, pass: &Pass, mode: u8) {
        self.add_keys(kind, draw, pass, keys(mode, pass.alpha));
    }
    fn add_keys(&mut self, kind: Kind, draw: &Draw, pass: &Pass, keys: [u32; 4]) {
        let desc = PipelineDesc::Render(Box::new(RenderDesc {
            vs: draw.vs,
            hs: None,
            ds: None,
            ps: draw.ps,
            input_layout: draw.layout.clone(),
            topology: draw.topology,
            rtv_formats: pass.targets.to_vec(),
            dsv_format: pass.depth,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: blend(keys, pass.masks),
            depth_output: DepthOutput::Metal,
        }));
        self.uses(desc, pass.rule, kind);
    }
    fn uses(&mut self, desc: PipelineDesc, rule: &'static str, kind: Kind) {
        let uses = self.pipelines.entry(desc).or_default();
        uses.rules.insert(rule);
        uses.kinds.insert(kind);
    }
    /// Marks every pipeline as used by one map.
    pub fn stamp(&mut self, map: usize) {
        assert!(map < 64, "one bit for each map");
        for uses in self.pipelines.values_mut() {
            uses.maps |= 1 << map;
        }
    }
    pub fn merge(&mut self, other: Self) {
        for (desc, uses) in other.pipelines {
            self.pipelines.entry(desc).or_default().merge(uses);
        }
        for (why, n) in other.skipped {
            *self.skipped.entry(why).or_default() += n;
        }
    }
}

struct Draw {
    vs: ShaderId,
    ps: Option<ShaderId>,
    layout: Vec<InputElement>,
    topology: u32,
}

/// What a pass fixes about a draw apart from the shaders, the mesh and the blend mode.
#[derive(Clone, Copy)]
struct Pass {
    rule: &'static str,
    targets: &'static [u32],
    /// 0: no depth buffer.
    depth: u32,
    masks: [u8; 4],
    /// The engine's separate alpha setting, `reach_tables::keys`.
    alpha: u8,
}

const fn pass(rule: &'static str, targets: &'static [u32], depth: u32, masks: [u8; 4]) -> Pass {
    Pass {
        rule,
        targets,
        depth,
        masks,
        alpha: 0,
    }
}

impl Pass {
    const fn alpha(self, alpha: u8) -> Self {
        Self { alpha, ..self }
    }
}

struct Builder<'a, 'm> {
    reader: Reader<'m>,
    list: &'a mut List,
}

/// Lists what one map can draw. Returns the map's shaders.
pub fn map_pipelines<'m>(map: &'m Map, list: &mut List) -> Result<Reader<'m>> {
    check_kinds(map)?;
    let mut b = Builder {
        reader: Reader::new(map),
        list,
    };
    b.reader.read_all()?;
    b.meshes()?;
    b.boundaries()?;
    b.effects()?;
    b.decals()?;
    b.screen_effects()?;
    b.engine_shaders()?;
    b.hud()?;
    Ok(b.reader)
}

/// Kinds as four letters each, with their spaces.
fn drawing() -> impl Iterator<Item = &'static [u8]> {
    DRAWING.as_bytes().chunks(5).map(|k| &k[..4])
}

fn check_kinds(map: &Map) -> Result<()> {
    let known: BTreeSet<&[u8]> = drawing()
        .chain(NOT_DRAWING.split_whitespace().map(str::as_bytes))
        .collect();
    let unknown: BTreeSet<Kind> = map
        .tags
        .iter()
        .flatten()
        .map(|t| t.kind)
        .filter(|k| !known.contains(k.0.as_slice()))
        .collect();
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(format!("tag kinds with no rule: {unknown:?}"))
    }
}

/// Where a mesh is used decides its entry points.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Level,
    Object,
}

/// Entry points for a mesh's stored light (285648, for pass 2 and pass 6). The level is lit from its light maps, from a
/// colour in each vertex or by harmonics; an object as its mesh says, and a setting can drop the light transfer.
fn lighting(place: Place, mesh: Mesh) -> (Vec<u8>, Vec<u8>) {
    let (mut two_steps, mut one_step) = match mesh.lighting {
        0 => (vec![14], vec![14]),
        2 => (vec![5, 6], vec![21]),
        _ => (vec![5], vec![20]),
    };
    if place == Place::Level {
        two_steps.extend([3, 4, 5]);
        one_step.extend([18, 19, 20]);
        two_steps.sort_unstable();
        two_steps.dedup();
        one_step.sort_unstable();
        one_step.dedup();
    }
    (two_steps, one_step)
}

/// A decal's targets, write mask of the first one and separate alpha. Its own flag chooses (15, 5) or (7, 0), but a decal
/// can be drawn with what the one before it left, as in Halo 3: ODST, where both mixtures were seen.
fn decal_passes() -> impl Iterator<Item = (&'static [u32], (u8, u8))> {
    let settings = [(15, 5), (7, 0), (15, 0), (7, 5), (7, 1), (15, 1)];
    [SURFACE, SCENE]
        .into_iter()
        .flat_map(move |targets| settings.into_iter().map(move |s| (targets, s)))
}

/// What the engine does with a particle's blend mode in the smaller target (27288c): the mode, separate alpha and write
/// mask it draws with. None: such particles are always drawn full size.
fn half_size(mode: u8) -> Option<(u8, u8, u8)> {
    match mode {
        1 => Some((1, 0, 7)),
        2 => Some((2, 0, 7)),
        3 => Some((3, 4, 15)),
        5 | 7 => Some((5, 4, 15)),
        9 => Some((9, 0, 7)),
        10 => Some((10, 3, 15)),
        _ => None,
    }
}

impl Builder<'_, '_> {
    /// One material in one pass, for each entry point.
    fn material(
        &mut self,
        kind: Kind,
        m: &Material,
        mesh: Mesh,
        entries: &[u8],
        mode: u8,
        pass: &Pass,
    ) -> Result<()> {
        self.material_keys(kind, m, mesh, entries, keys(mode, pass.alpha), pass)
    }

    fn material_keys(
        &mut self,
        kind: Kind,
        m: &Material,
        mesh: Mesh,
        entries: &[u8],
        keys: [u32; 4],
        pass: &Pass,
    ) -> Result<()> {
        for &entry in entries {
            let Some((vs, ps)) = self.reader.pair(m, entry, mesh.vertex)? else {
                let why = format!(
                    "{}: {kind} has no shaders for entry {entry} on vertex type {}",
                    pass.rule, mesh.vertex
                );
                *self.list.skipped.entry(why).or_default() += 1;
                continue;
            };
            let draw = Draw {
                vs,
                ps: Some(ps),
                layout: layout(mesh.vertex, entry, mesh.transfer)
                    .ok_or_else(|| format!("no layout for vertex type {}", mesh.vertex))?,
                topology: mesh.topology,
            };
            self.list.add_keys(kind, &draw, pass, keys);
        }
        Ok(())
    }

    fn meshes(&mut self) -> Result<()> {
        let map = self.reader.map;
        let mut parts = BTreeSet::new();
        let mut collect = |place, reader: &Reader<'_>, materials, meshes, name: &str| {
            let found = reader
                .parts(materials, meshes)
                .map_err(|e| format!("{name}: {e}"))?;
            parts.extend(found.into_iter().map(|p| (place, p)));
            Result::Ok(())
        };
        for (_, tag) in map.of_kind(b"mode") {
            let (materials, meshes) = (map.block(tag.at + 0x48)?, map.block(tag.at + 0x68)?);
            collect(Place::Object, &self.reader, materials, meshes, &tag.name)?;
        }
        // Where the game keeps out, drawn when an engine setting shows it.
        for (_, tag) in map.of_kind(b"sddt") {
            let (materials, meshes) = (map.block(tag.at + 0x148)?, map.block(tag.at + 0x8c)?);
            collect(Place::Level, &self.reader, materials, meshes, &tag.name)?;
        }
        for (meshes, level) in level_meshes(map)? {
            let (meshes, level) = (map.tag(meshes)?, map.tag(level)?);
            let materials = map.block(level.at + 0x144)?;
            let meshes = map.block(meshes.at + 0x7c)?;
            collect(Place::Level, &self.reader, materials, meshes, &level.name)?;
        }
        // Cloth: the engine makes the mesh itself, as a list of world vertices (52ae3c).
        for (_, tag) in map.of_kind(b"clwd") {
            if let Some(material) = map.reference(tag.at + 12)? {
                let mesh = Mesh {
                    vertex: vertex::WORLD,
                    topology: LIST,
                    transfer: 0,
                    lighting: 1,
                };
                let decal = false;
                parts.insert((
                    Place::Object,
                    Part {
                        material,
                        mesh,
                        decal,
                    },
                ));
            }
        }
        for (place, part) in parts {
            self.part(place, part)
                .map_err(|e| format!("material {}: {e}", part.material))?;
        }
        Ok(())
    }

    fn part(
        &mut self,
        place: Place,
        Part {
            material,
            mesh,
            decal,
        }: Part,
    ) -> Result<()> {
        let tag = self.reader.map.tag(material)?;
        let kind = tag.kind;
        if &kind.0[..2] != b"rm" || !drawing().any(|k| k == kind.0) {
            return Err(format!("a mesh uses a {kind} as its material"));
        }
        let m = &self.reader.material(tag.at)?;
        if kind == Kind(*b"rmw ") {
            // The water mesh has a vertex type of its own, whatever the tag's mesh says.
            let mesh = Mesh {
                vertex: vertex::WATER,
                topology: LIST,
                transfer: 0,
                lighting: 1,
            };
            for masks in [NO_ALPHA, ALL] {
                let water = pass("water", SCENE, DEPTH32, masks);
                self.material(kind, m, mesh, &[1, 2], mode::PREMULTIPLIED, &water)?;
                self.material(kind, m, mesh, &[15, 18, 19], mode::OPAQUE, &water)?;
            }
            return Ok(());
        }
        if decal {
            for (targets, (first, alpha)) in decal_passes() {
                let decal = pass("mesh_decal", targets, DEPTH32, [first, 15, 15, 15]).alpha(alpha);
                self.material(kind, m, mesh, &[0], m.blend, &decal)?;
            }
            if kind == Kind(*b"rmd ") {
                return Ok(());
            }
        }
        let (two_steps, one_step) = lighting(place, mesh);
        let object = place == Place::Object;
        if object {
            for mode in [mode::OPAQUE, mode::ALPHA] {
                let camo = pass("active_camo", SCENE, DEPTH32, NO_ALPHA);
                self.material(kind, m, mesh, &[12], mode, &camo)?;
            }
        }
        if m.blend != mode::OPAQUE {
            // The second setting: only while decals and ambient occlusion are both left out (2993e8).
            for alpha in [0, 1] {
                let pass = pass("transparent", SCENE, DEPTH32, NO_ALPHA).alpha(alpha);
                self.material(kind, m, mesh, &two_steps, m.blend, &pass)?;
            }
            if object {
                for targets in PICTURES {
                    let pass = pass("model_picture", targets, DEPTH32, NO_ALPHA).alpha(1);
                    self.material(kind, m, mesh, &two_steps, m.blend, &pass)?;
                }
            }
            return Ok(());
        }
        const OFF: u8 = mode::OPAQUE;
        let albedo = pass("albedo", SURFACE, DEPTH32, ALL);
        self.material(kind, m, mesh, &[1], OFF, &albedo)?;
        let depth_first = pass("depth_first", SURFACE, DEPTH32, [0, 15, 15, 15]);
        self.material(kind, m, mesh, &[10], OFF, &depth_first)?;
        let lit = pass("static_lighting", SCENE, DEPTH32, ALL);
        self.material(kind, m, mesh, &two_steps, OFF, &lit)?;
        self.material(
            kind,
            m,
            mesh,
            &one_step,
            OFF,
            &pass("one_pass", SURFACE, DEPTH32, ALL),
        )?;
        let later = pass("one_pass", SCENE, DEPTH32, ALL).alpha(1);
        self.material(kind, m, mesh, &one_step, OFF, &later)?;
        let light = pass("dynamic_light", SCENE, DEPTH32, NO_ALPHA);
        self.material(kind, m, mesh, &[24, 25], mode::ADD, &light)?;
        let shadow = pass("shadow", &[], DEPTH24, [1, 15, 15, 15]);
        self.material(kind, m, mesh, &[10], OFF, &shadow)?;
        if object {
            for targets in PICTURES {
                let picture = pass("model_picture", targets, DEPTH32, ALL).alpha(1);
                self.material(kind, m, mesh, &two_steps, OFF, &picture)?;
                self.material(kind, m, mesh, &one_step, OFF, &picture)?;
            }
        }
        Ok(())
    }

    /// King of the Hill rings and Forge's borders: the engine's own shapes with two materials that an object's settings for
    /// multiplayer name.
    fn boundaries(&mut self) -> Result<()> {
        let map = self.reader.map;
        let mut materials = BTreeSet::new();
        for kind in OBJECTS.split_whitespace() {
            let kind: &[u8; 4] = kind.as_bytes().try_into().expect("four letters");
            for (_, tag) in map.of_kind(kind) {
                let settings = map.block(tag.at + 0x140)?;
                if settings.count != 0 {
                    materials.extend(map.reference(settings.first + 0x3c)?);
                    materials.extend(map.reference(settings.first + 0x4c)?);
                }
            }
        }
        let shape = effect_mesh(vertex::RIGID);
        for id in materials {
            let tag = map.tag(id)?;
            let m = &self.reader.material(tag.at)?;
            let pass = pass("boundary", SCENE, DEPTH32, NO_ALPHA);
            self.material(tag.kind, m, shape, &[5], m.blend, &pass)?;
        }
        Ok(())
    }

    /// Particles, contrails, light volumes and beams: materials inside their own tags.
    fn effects(&mut self) -> Result<()> {
        let map = self.reader.map;
        // Kind, whether the tag is a list, size of one, material inside it, vertex types.
        type Holder = (&'static [u8; 4], bool, usize, usize, &'static [u8]);
        const HOLDERS: [Holder; 4] = [
            (
                b"prt3",
                false,
                0,
                0x40,
                &[vertex::PARTICLE_MODEL, vertex::PARTICLE],
            ),
            (b"cntl", true, 0x280, 0x134, &[vertex::CONTRAIL]),
            (
                b"ltvl",
                true,
                0x1b4,
                4,
                &[vertex::LIGHT_VOLUME, vertex::LIGHT_VOLUME_INSTANCE],
            ),
            (b"beam", true, 0x224, 4, &[vertex::BEAM]),
        ];
        for (kind, is_list, size, inside, vertices) in HOLDERS {
            let particle = kind == b"prt3";
            for (_, tag) in map.of_kind(kind) {
                let at = if is_list {
                    map.block(tag.at)?.each(size).collect()
                } else {
                    vec![tag.at]
                };
                for at in at {
                    let m = &self
                        .reader
                        .material(at + inside)
                        .map_err(|e| format!("{}: {e}", tag.name))?;
                    let entries = &[if particle && map.u32(at)? & 0x20 != 0 {
                        2
                    } else {
                        0
                    }];
                    for &vertex in vertices {
                        let mesh = effect_mesh(vertex);
                        // The write mask can be left over from the draw before: both were seen on one map.
                        for masks in [NO_ALPHA, ALL] {
                            let scene = pass("particle", SCENE, DEPTH32, masks);
                            self.material(tag.kind, m, mesh, entries, m.blend, &scene)?;
                            for depth in [0, DEPTH32] {
                                let bent = pass("distortion", &[RG16], depth, masks);
                                self.material(tag.kind, m, mesh, entries, m.blend, &bent)?;
                            }
                        }
                        if !particle {
                            continue;
                        }
                        if let Some((mode, alpha, mask)) = half_size(m.blend) {
                            let masks = [mask, 15, 15, 15];
                            let half =
                                |targets| pass("particle_half_size", targets, DEPTH32_FLOAT, masks);
                            let own = half(&[FLOAT16_RGBA]).alpha(alpha);
                            self.material(tag.kind, m, mesh, entries, mode, &own)?;
                            // Lit particles have a target of their own, always with these.
                            let lit = half(&[RGBA8]).alpha(4);
                            self.material(tag.kind, m, mesh, entries, 5, &lit)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn decals(&mut self) -> Result<()> {
        let map = self.reader.map;
        for (_, tag) in map.of_kind(b"decs") {
            for at in map.block(tag.at + 0x2c)?.each(0x98) {
                let m = &self
                    .reader
                    .material(at + 8)
                    .map_err(|e| format!("{}: {e}", tag.name))?;
                let two_step = map.u32(at + 4)? & 2 != 0;
                let mesh = effect_mesh(if two_step {
                    vertex::WORLD
                } else {
                    vertex::FLAT_WORLD
                });
                for (targets, (first, alpha)) in decal_passes() {
                    let pass = pass("decal", targets, DEPTH32, [first, 15, 15, 15]).alpha(alpha);
                    let mut keys = keys(m.blend, alpha);
                    if two_step {
                        keys[1] = TWO_STEP_DECAL;
                    }
                    self.material_keys(tag.kind, m, mesh, &[0], keys, &pass)?;
                    if !two_step && m.blend == 4 && targets == SURFACE {
                        keys[1] = keys[0];
                        self.material_keys(tag.kind, m, mesh, &[0], keys, &pass)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn screen_effects(&mut self) -> Result<()> {
        let map = self.reader.map;
        for (_, tag) in map.of_kind(b"rmss") {
            let m = &self.reader.material(tag.at)?;
            for targets in [SCENE, SCREEN, &[FLOAT16_RGBA]] {
                // They change only the target: the write mask and the depth buffer can be left over.
                for masks in [NO_ALPHA, ALL] {
                    for depth in [0, DEPTH32] {
                        let pass = pass("screen_effect", targets, depth, masks);
                        let mesh = effect_mesh(vertex::SCREEN);
                        self.material(tag.kind, m, mesh, &[0, 1], m.blend, &pass)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn engine_shaders(&mut self) -> Result<()> {
        let numbered = self.reader.numbered()?;
        if numbered.len() != ENGINE_SHADERS {
            return Err(format!(
                "rasg has {} shaders, the rules know {ENGINE_SHADERS}",
                numbered.len()
            ));
        }
        let kind = Kind(*b"rasg");
        for (index, [vs_tag, ps_tag, cs_tag]) in numbered.into_iter().enumerate() {
            if let Some(tag) = cs_tag {
                for entry in 0..self.reader.entries(tag)? {
                    if let Some(cs) = self.reader.pixel(tag, entry)? {
                        let desc = PipelineDesc::Compute(ComputeDesc { cs });
                        self.list.uses(desc, "compute", Kind(*b"cmps"));
                    }
                }
            }
            let Some(vs_tag) = vs_tag else { continue };
            if let Some((_, why)) = NEVER_DRAWN.iter().find(|(i, _)| *i == index) {
                let why = format!("rasg {index:#x} is never drawn: {why}");
                *self.list.skipped.entry(why).or_default() += 1;
                continue;
            }
            for (entry, vertex) in self.reader.vertex_uses(vs_tag)? {
                // The rain sheet's other steps read more than this vertex type's layout has: Direct3D refuses that.
                if (index, vertex) == (0x7f, vertex::PLANE) && entry != 0 {
                    let why = format!(
                        "rasg {index:#x}: no layout for entry {entry} on vertex type {vertex}"
                    );
                    *self.list.skipped.entry(why).or_default() += 1;
                    continue;
                }
                let vs = self.reader.vertex(vs_tag, entry, vertex)?;
                let Some(vs) = vs else {
                    let why = format!("rasg {index:#x}: an empty vertex shader for entry {entry}");
                    *self.list.skipped.entry(why).or_default() += 1;
                    continue;
                };
                let own = match ps_tag {
                    Some(tag) => self.reader.pixel(tag, entry)?,
                    None => None,
                };
                let layout = engine_layout(index, entry, vertex)
                    .ok_or_else(|| format!("rasg {index:#x}: no layout for type {vertex}"))?;
                let topology = if vertex == vertex::SCREEN {
                    STRIP
                } else {
                    LIST
                };
                for (has_pixels, pass, modes) in engine_rules(index, entry) {
                    if has_pixels && own.is_none() {
                        return Err(format!("rasg {index:#x} has no pixel shader for {entry}"));
                    }
                    let draw = Draw {
                        vs,
                        ps: own.filter(|_| has_pixels),
                        layout: layout.clone(),
                        topology,
                    };
                    for &mode in modes {
                        self.list.add(kind, &draw, &pass, mode);
                    }
                }
            }
        }
        Ok(())
    }

    fn hud(&mut self) -> Result<()> {
        let map = self.reader.map;
        for (_, tag) in map.of_kind(b"chgd") {
            for at in map.block(tag.at + 12)?.each(0x20) {
                let (Some(vs_tag), Some(ps_tag)) = (map.reference(at)?, map.reference(at + 16)?)
                else {
                    continue;
                };
                for (entry, vertex) in self.reader.vertex_uses(vs_tag)? {
                    let shaders = (
                        self.reader.vertex(vs_tag, entry, vertex)?,
                        self.reader.pixel(ps_tag, entry)?,
                    );
                    let (Some(vs), Some(ps)) = shaders else {
                        return Err(format!("{}: a HUD shader without its other half", tag.name));
                    };
                    let draw = Draw {
                        vs,
                        ps: Some(ps),
                        layout: layout(vertex, 0, 0).ok_or("no HUD layout")?,
                        topology: STRIP,
                    };
                    // Entry 1 bends the picture (26dd90). The depth of the draw before can still be bound: seen in Lone Wolf.
                    if entry == 1 {
                        for depth in [0, DEPTH32] {
                            let bent = pass("hud", &[RG16], depth, ALL);
                            self.list.add(tag.kind, &draw, &bent, mode::ADD);
                        }
                        continue;
                    }
                    // On the finished picture, or into one of its own first (2c279c, 2c2ce4).
                    for (targets, depth) in [(SCREEN, 0), (SCREEN, DEPTH32), (&[FLOAT16_RGBA], 0)] {
                        for masks in [ALL, NO_ALPHA] {
                            for &mode in mode::ALL {
                                let widget = pass("hud", targets, depth, masks);
                                self.list.add(tag.kind, &draw, &widget, mode);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Each `Lbsp`, which has the meshes of a piece of the level, with the `sbsp` that has their materials: the lists in the
/// scenario and in its light maps have the same order. Where they differ (one map), the name says it.
fn level_meshes(map: &Map) -> Result<BTreeMap<TagId, TagId>> {
    let list = |kind, block: usize, size| -> Result<Vec<Option<TagId>>> {
        let (_, tag) = map.of_kind(kind).next().ok_or("no scenario")?;
        map.block(tag.at + block)?
            .each(size)
            .map(|at| map.reference(at))
            .collect()
    };
    let (levels, meshes) = (list(b"scnr", 0x50, 0xac)?, list(b"sLdT", 4, 0x20)?);
    let mut pairs = BTreeMap::new();
    if meshes.len() == levels.len() {
        pairs.extend(meshes.into_iter().zip(levels).filter_map(|(m, l)| m.zip(l)));
    }
    for (id, tag) in map.of_kind(b"Lbsp") {
        if let Entry::Vacant(place) = pairs.entry(id) {
            let same = map.of_kind(b"sbsp").find(|(_, t)| t.name == tag.name);
            let (level, _) =
                same.ok_or_else(|| format!("{}: meshes of a level that is not there", tag.name))?;
            place.insert(level);
        }
    }
    Ok(pairs)
}

/// Effects make their own vertices, as strips.
fn effect_mesh(vertex: u8) -> Mesh {
    Mesh {
        vertex,
        topology: STRIP,
        transfer: 0,
        lighting: 1,
    }
}

const ENGINE_SHADERS: usize = 171;
/// One of the shaders without a rule of its own.
const OTHER: usize = 0x03;

/// Numbered shaders no code of the engine names, neither by number nor by place in the list, and that could not be drawn.
const NEVER_DRAWN: [(usize, &str); 2] = [
    (
        0x93,
        "its pixel shader reads what its vertex shader does not write",
    ),
    (
        0xa5,
        "it writes whole numbers, and no surface of the engine holds those",
    ),
];

/// Whether the pixel shader is bound, the pass, and the blend modes.
type Step = (bool, Pass, &'static [u8]);

/// A step that fills a whole target. The helpers change only the target, so the scene's depth buffer can be left over.
fn full_size(targets: &[&'static [u32]], modes: &'static [u8]) -> Vec<Step> {
    let mut all = Vec::new();
    for &targets in targets {
        for depth in [0, DEPTH32] {
            all.push((true, pass("post_process", targets, depth, ALL), modes));
        }
    }
    all
}

/// What the engine does with each of `rasg`'s numbered shaders.
fn engine_rules(index: usize, entry: u8) -> Vec<Step> {
    const OFF: &[u8] = &[mode::OPAQUE];
    const ADD: &[u8] = &[mode::ADD];
    const TO_SCREEN: [&[u32]; 4] = [SCREEN, &[RGBA8_SRGB], &[R11G11B10], &[FLOAT16_RGBA]];
    let scene = |rule, masks| pass(rule, SCENE, DEPTH32, masks);
    let one = |pass, modes: &'static [u8]| vec![(true, pass, modes)];
    match index {
        // Depth only: is anything of a lens flare or an object seen (280ba0)?
        0x11 => [ALL, [7, 15, 15, 15], [15, 7, 15, 15], [7, 7, 15, 15]]
            .map(|masks| (false, pass("scene_helper", SURFACE, DEPTH32, masks), OFF))
            .into(),
        // The final picture, for the screen and for a screenshot; other entries write a second target (26ade4).
        0x12 | 0x21 | 0x4a => {
            let second = [
                SCREEN,
                &[RGBA8, RGBA8],
                &[FLOAT16_RGBA],
                &[FLOAT16_RGBA, RGBA8],
            ];
            full_size(&second, OFF)
        }
        // Bends the scene (287628).
        0x25 | 0x51 => {
            let mut all = full_size(&TO_SCREEN, OFF);
            all.push((true, scene("post_process", NO_ALPHA), OFF));
            all
        }
        // Marks every second pixel in the stencil (2986b8).
        0x2d => one(
            pass("scene_helper", &[RGBA8_SRGB], DEPTH32, [0, 15, 15, 15]),
            mode::ALL,
        ),
        // Lens flares (280da4, 281218). They set neither target nor depth. After an effect that bent the scene, the depth
        // is off (26cd70). The player's own weapon would turn it on again (26eaea), but through a scope it is not drawn.
        0x2e => [DEPTH32, 0]
            .into_iter()
            .flat_map(|depth| {
                [ALL, NO_ALPHA].map(|masks| pass("scene_helper", SCENE, depth, masks))
            })
            .map(|flare| (true, flare, mode::ALL))
            .collect(),
        // They set no blend (26e13b), like the distant stand-ins below (26e158).
        0x2f | 0x46..=0x49 | 0x52 | 0xa4 => {
            one(pass("decorator", SURFACE, DEPTH32, ALL), mode::ALL)
        }
        // The volume of a shadow, into the stencil only.
        0x34 | 0x73 => {
            // The decals before the shadows take the second surface away (15e761). That step is left out if a value from
            // the map's own table is 0 (ca0260).
            let mask = |targets| pass("shadow_apply", targets, DEPTH32, NO_ALPHA);
            vec![
                (false, mask(SCREEN), &[mode::OPAQUE, mode::ADD]),
                (false, mask(MASK_AND_SURFACE), &[mode::OPAQUE, mode::ADD]),
                (
                    false,
                    scene("shadow_apply", NO_ALPHA),
                    &[mode::OPAQUE, mode::ADD],
                ),
                (
                    false,
                    scene("shadow_apply", [0, 15, 15, 15]),
                    &[mode::OPAQUE, mode::ADD],
                ),
            ]
        }
        // Then the shadow: into the light mask, or straight into the scene.
        0x35 | 0x4c..=0x4f | 0xaa => {
            let mask = |targets| pass("shadow_apply", targets, DEPTH32, [9, 15, 15, 15]);
            vec![
                (true, mask(SCREEN), &[17]),
                (true, mask(MASK_AND_SURFACE), &[17]),
                (true, scene("shadow_apply", NO_ALPHA), &[10]),
            ]
        }
        0x90 => one(scene("shadow_apply", ALL), OFF),
        // A light's volume into the stencil, then the light.
        0x63..=0x72 => vec![
            (false, scene("light_apply", NO_ALPHA), ADD),
            (false, scene("light_apply", [0, 15, 15, 15]), ADD),
            (true, scene("light_apply", NO_ALPHA), ADD),
        ],
        0x82 | 0x83 => one(
            scene("light_apply", NO_ALPHA),
            &[mode::OPAQUE, mode::ADD, mode::ALPHA],
        ),
        0x37 => vec![
            (true, pass("scene_helper", SURFACE, DEPTH32, ALL), OFF),
            (true, scene("scene_helper", ALL), OFF),
        ],
        0x38 if entry == 1 => one(pass("fog", &[RGBA8, RGBA8], 0, ALL), OFF),
        0x38 => one(scene("fog", NO_ALPHA), &[10]),
        0x80 if entry == 1 => one(pass("fog", &[FLOAT16_RGBA], 0, ALL), OFF),
        0x80 | 0x8e => one(scene("fog", NO_ALPHA), &[15]),
        0x3a => match entry {
            1 => one(pass("scene_helper", &[RG16_FLOAT], 0, ALL), ADD),
            9 => one(pass("scene_helper", SCREEN, 0, ALL), OFF),
            _ => one(scene("scene_helper", NO_ALPHA), OFF),
        },
        0x3d | 0x77 => one(scene("scene_helper", NO_ALPHA), ADD),
        // The half-size particles, over the scene (272f74).
        0x5f | 0x60 => one(scene("particle_half_size", NO_ALPHA), &[2, 15]),
        // Ambient occlusion (2a13a0): its steps, a stencil step, and into the light mask.
        0x62 | 0x9a => {
            let mut all = full_size(
                &[
                    &[R32_FLOAT],
                    &[RG8],
                    SCREEN,
                    &[FLOAT16_RGBA],
                    &[FLOAT32_RGBA],
                ],
                OFF,
            );
            let mask = |first| pass("post_process", SCREEN, DEPTH32, [first, 15, 15, 15]);
            all.push((true, mask(0), OFF));
            all.push((true, mask(9), &[17]));
            all
        }
        0x74 => {
            // Two outputs: the surface buffers. One: the scene, or nothing for a shadow (28bf50, 298a94).
            const MODES: &[u8] = &[mode::OPAQUE, 13];
            let mut all = match entry {
                1 => vec![
                    (true, scene("imposter", ALL), MODES),
                    (true, scene("imposter", ALL).alpha(1), MODES),
                    // Far ones, while they fade.
                    (true, scene("imposter", NO_ALPHA), &[15]),
                ],
                _ => vec![(true, pass("imposter", SURFACE, DEPTH32, ALL), mode::ALL)],
            };
            if entry == 0 {
                all.push((true, pass("imposter", &[], DEPTH24, [1, 15, 15, 15]), OFF));
            }
            all
        }
        0x75 => one(pass("imposter", SURFACE, DEPTH32, ALL), mode::ALL),
        // One colour: clears, and the backdrop of a model's picture (269f34, 25b73c).
        0x76 | 0x98 => {
            let mut all = full_size(&TO_SCREEN, OFF);
            for targets in PICTURES {
                for masks in [[8, 15, 15, 15], ALL] {
                    all.push((
                        true,
                        pass("model_picture", targets, DEPTH32, masks).alpha(1),
                        OFF,
                    ));
                }
            }
            all
        }
        0x78 => one(scene("weather", NO_ALPHA), mode::ALL),
        0x7a | 0x7b => one(pass("weather", SCREEN, 0, ALL), OFF),
        0x7e | 0x7f | 0x8b => one(scene("weather", NO_ALPHA), mode::ALL),
        0x99 => one(
            pass("weather", SCREEN, DEPTH32, [6, 15, 15, 15]),
            &[mode::ALPHA],
        ),
        // Menu pictures, on the screen or into one of the menu's own targets.
        0x02 | 0x84..=0x88 | 0x8d | 0x9b | 0xa1 | 0xa2 => {
            let mut all = full_size(&TO_SCREEN, OFF);
            all.push((true, pass("post_process", SCREEN, 0, ALL), &[14]));
            for targets in [SCREEN, &[RGBA8_SRGB]] {
                for (alpha, depth) in [(0, 0), (3, 0), (0, DEPTH32), (3, DEPTH32)] {
                    let menu = pass("menu", targets, depth, ALL).alpha(alpha);
                    all.push((true, menu, mode::ALL));
                }
            }
            all
        }
        // Writes depth for the half-size particles beside its colour target (26ed8c).
        0xa7 => one(
            pass("post_process", &[FLOAT16_RGBA], DEPTH32_FLOAT, ALL),
            OFF,
        ),
        // Portals, boxes and lines of the engine's debug drawing, and depth steps with the same shaders (273aa4).
        0x00 | 0x01 | 0x14 | 0x17 | 0x81 | 0x9c..=0x9e => {
            const DEBUG: &[u8] = &[mode::OPAQUE, mode::ADD, mode::ALPHA];
            vec![
                (true, pass("scene_helper", SCREEN, 0, ALL), DEBUG),
                (true, scene("scene_helper", ALL), DEBUG),
                (
                    false,
                    pass("scene_helper", &[], DEPTH32, [0, 15, 15, 15]),
                    OFF,
                ),
            ]
        }
        // Two of those also blur what is behind a menu (2f2bc0).
        0x22 | 0x27 if entry == 0 => {
            let mut all = engine_rules(OTHER, entry);
            all.push((true, pass("menu", &[BGRX8_SRGB], 0, ALL), OFF));
            all
        }
        // Every other one fills a target: bloom, blur, exposure, copies, cube maps, screenshots, smoothing. Which
        // target is the caller's choice, so each colour format that such a step writes is listed.
        _ => full_size(
            &[
                SCREEN,
                &[RGBA8_SRGB],
                &[FLOAT16_RGBA],
                SCENE,
                &[R10G10B10A2],
                &[RG8],
            ],
            OFF,
        ),
    }
}

/// The engine compiles two vertex and three pixel shaders from texts of its own, so they are in no map. The text of
/// `d83d0` and pictures: a corner has a colour. Films: a corner has two places in the picture instead.
pub fn text(text: [ShaderId; 3], film: [ShaderId; 2], list: &mut List) {
    let [vs, copy, one_channel] = text;
    let draws = [
        (vs, copy, vertex::SCREEN),
        (vs, one_channel, vertex::SCREEN),
        (film[0], film[1], vertex::MOVIE),
    ];
    for (vs, ps, vertex) in draws {
        let draw = Draw {
            vs,
            ps: Some(ps),
            layout: layout(vertex, 0, 0).unwrap_or_default(),
            topology: LIST,
        };
        for depth in [0, DEPTH32] {
            for mode in [mode::OPAQUE, mode::ALPHA] {
                let pass = pass("text", SCREEN, depth, ALL);
                list.add(Kind(*b"text"), &draw, &pass, mode);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_four_letters_and_in_one_list() {
        let mut seen = BTreeSet::new();
        for kind in drawing().chain(NOT_DRAWING.split_whitespace().map(str::as_bytes)) {
            assert_eq!(kind.len(), 4);
            assert!(seen.insert(kind), "{kind:?} twice");
        }
    }

    #[test]
    fn every_engine_shader_has_a_named_rule() {
        let names: BTreeSet<&str> = RULES.iter().map(|(name, _)| *name).collect();
        assert_eq!(names.len(), RULES.len());
        for index in 0..ENGINE_SHADERS {
            for entry in 0..28 {
                let steps = engine_rules(index, entry);
                assert!(!steps.is_empty(), "rasg {index:#x}");
                assert!(steps.iter().all(|(_, p, _)| names.contains(p.rule)));
            }
        }
    }

    /// Through a scope, with something on the screen that bends the scene, a flare comes without a depth buffer.
    #[test]
    fn a_lens_flare_is_listed_with_and_without_depth() {
        let steps = engine_rules(0x2e, 0);
        for depth in [DEPTH32, 0] {
            for masks in [ALL, NO_ALPHA] {
                assert!(steps.iter().any(|(pixels, p, modes)| {
                    *pixels
                        && (p.targets, p.depth, p.masks) == (SCENE, depth, masks)
                        && modes.contains(&mode::ADD)
                }));
            }
        }
    }

    #[test]
    fn grass_and_stand_ins_get_the_blend_that_was_left() {
        for index in [0x2f, 0x46, 0x47, 0x48, 0x49, 0x52, 0xa4, 0x74, 0x75] {
            let steps = engine_rules(index, 0);
            assert!(steps.iter().any(|(pixels, p, modes)| {
                *pixels && p.targets == SURFACE && *modes == mode::ALL
            }));
        }
    }

    #[test]
    fn shadows_go_into_the_light_mask_with_and_without_the_second_surface() {
        for index in [0x34, 0x73, 0x35, 0x4c, 0x4d, 0x4e, 0x4f, 0xaa] {
            let steps = engine_rules(index, 0);
            let on = |targets| {
                let at = steps.iter().filter(|(_, p, _)| p.targets == targets);
                at.map(|(pixels, p, modes)| (*pixels, p.masks, *modes))
                    .collect::<Vec<_>>()
            };
            assert!(!on(SCREEN).is_empty(), "{index:#x}");
            assert_eq!(on(SCREEN), on(MASK_AND_SURFACE), "{index:#x}");
        }
    }

    #[test]
    fn a_mesh_is_lit_as_the_engine_chooses() {
        let mesh = |lighting| Mesh {
            vertex: 1,
            topology: LIST,
            transfer: 0,
            lighting,
        };
        assert_eq!(lighting(Place::Object, mesh(0)), (vec![14], vec![14]));
        assert_eq!(lighting(Place::Object, mesh(2)), (vec![5, 6], vec![21]));
        assert_eq!(
            lighting(Place::Level, mesh(1)),
            (vec![3, 4, 5], vec![18, 19, 20])
        );
    }

    /// Two targets with one setting, as an engine step writes them: only the first one's alpha is left over.
    #[test]
    fn what_is_left_over_changes_the_first_target_alone() {
        let with = |rule, kind: &[u8; 4], targets: &'static [u32]| {
            let desc = PipelineDesc::Render(Box::new(RenderDesc {
                vs: ShaderId([1; 16]),
                hs: None,
                ds: None,
                ps: Some(ShaderId([2; 16])),
                input_layout: vec![],
                topology: STRIP,
                rtv_formats: targets.to_vec(),
                dsv_format: 0,
                sample_count: 1,
                sample_mask: u32::MAX,
                blend: blend(keys(mode::OPAQUE, 0), ALL),
                depth_output: DepthOutput::Metal,
            }));
            let uses = Uses {
                rules: [rule].into(),
                kinds: [Kind(*kind)].into(),
                maps: 1,
            };
            let mut masks = BTreeSet::new();
            for one in with_left_overs(&desc, &uses) {
                let PipelineDesc::Render(r) = one else {
                    unreachable!()
                };
                hn_shaders::state::check(&r).unwrap();
                masks.insert(
                    (0..targets.len())
                        .map(|i| {
                            r.blend.targets[if r.blend.independent { i } else { 0 }].write_mask
                        })
                        .collect::<Vec<_>>(),
                );
            }
            masks
        };
        let two = with("post_process", b"rasg", &[RGBA8, RGBA8]);
        assert_eq!(two, [vec![7, 15], vec![15, 15]].into());
        let one = with("screen_effect", b"rmss", SCREEN);
        assert_eq!(one, [vec![7], vec![15]].into());
    }

    #[test]
    fn mode_4_emits_matched_surface_decal_and_leftover_alpha_blend_states() {
        let tuple = |t: &BlendTarget| {
            (
                t.src,
                t.dst,
                t.op,
                t.src_alpha,
                t.dst_alpha,
                t.op_alpha,
                t.write_mask,
            )
        };
        let canonical_targets = |desc: PipelineDesc, uses: &Uses| {
            let mut out = BTreeSet::new();
            for one in with_left_overs(&desc, uses) {
                let PipelineDesc::Render(ref r) = one else {
                    unreachable!()
                };
                hn_shaders::state::check(r).unwrap();
                let PipelineDesc::Render(c) = hn_shaders::state::canonical(&one) else {
                    unreachable!()
                };
                let got: Vec<_> = (0..c.rtv_formats.len())
                    .map(|i| tuple(&c.blend.targets[if c.blend.independent { i } else { 0 }]))
                    .collect();
                out.insert(got);
            }
            out
        };

        // 1. Non-two-step mode == 4 decal on SURFACE (rtv=[29, 24]) with keys[1] = keys[0].
        let mut decal_keys = keys(4, 5);
        decal_keys[1] = decal_keys[0];
        let surface_decal = PipelineDesc::Render(Box::new(RenderDesc {
            vs: ShaderId([1; 16]),
            hs: None,
            ds: None,
            ps: Some(ShaderId([2; 16])),
            input_layout: vec![],
            topology: STRIP,
            rtv_formats: SURFACE.to_vec(),
            dsv_format: DEPTH32,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: blend(decal_keys, [15, 15, 15, 15]),
            depth_output: DepthOutput::Metal,
        }));
        let decal_uses = Uses {
            rules: ["decal"].into(),
            kinds: [Kind(*b"decs")].into(),
            maps: 1,
        };
        let surface_got = canonical_targets(surface_decal, &decal_uses);
        assert!(surface_got.contains(&vec![(9, 3, 1, 14, 6, 1, 15), (9, 3, 1, 14, 6, 1, 15)]));
        assert!(surface_got.contains(&vec![(9, 3, 1, 14, 6, 1, 15), (9, 3, 1, 14, 6, 1, 7)]));

        // 2. Mode == 4 on SCENE (rtv=[26]) emits leftover alpha [7, 5, 1] with mask 7.
        let scene_mode_4 = PipelineDesc::Render(Box::new(RenderDesc {
            vs: ShaderId([3; 16]),
            hs: None,
            ds: None,
            ps: Some(ShaderId([4; 16])),
            input_layout: vec![],
            topology: STRIP,
            rtv_formats: SCENE.to_vec(),
            dsv_format: DEPTH32,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: blend(keys(4, 0), ALL),
            depth_output: DepthOutput::Metal,
        }));
        let scene_uses = Uses {
            rules: ["transparent"].into(),
            kinds: [Kind(*b"rmsh")].into(),
            maps: 1,
        };
        let scene_got = canonical_targets(scene_mode_4, &scene_uses);
        assert!(scene_got.contains(&vec![(9, 3, 1, 7, 5, 1, 7)]));
    }
}

//! The rules: for every tag kind that draws, which passes the engine puts it through and with what state. Each rule
//! was read from halo3.dll (offsets given), not from the captures, which only test the result.
//! **Never add a pipeline here because a capture has it. Find the rule that should have produced it.**
use crate::list::{Draw, List, Pass};
use crate::map::{Kind, Map, Result, TagId};
use crate::tables::{
    ADD, ALPHA, DepthMode, HALF_SIZE, LIST, MODES, MOTION_BLUR, MULTIPLY, OPAQUE, STRIP, Stencil,
    blend, entry, format::*, layout, stencil, stipple_stencil, vertex,
};
use crate::tags::{Material, Mesh, Part, Reader, object_lighting};
use hn_abi::pipeline::ShaderId;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    Albedo,
    StaticLighting,
    DynamicLight,
    ShadowGenerate,
    ActiveCamo,
    Transparent,
    DecalOnMesh,
    MotionBlur,
    Water,
    WaterRipple,
    Decal,
    Particle,
    ParticleHalfSize,
    Distortion,
    BoundaryShape,
    Decorator,
    ShieldImpact,
    ShadowApply,
    PatchyFog,
    LensFlare,
    SceneHelper,
    PostProcess,
    NoCallSite,
    Hud,
    UiBitmap,
    Text,
    TextureCamera,
    Compute,
}

impl Rule {
    pub const ALL: [(Self, &str); 28] = [
        (
            Self::Albedo,
            "Opaque mesh parts, entry 1, into colour and normal targets 29/24 (284d34)",
        ),
        (
            Self::StaticLighting,
            "Opaque mesh parts, entries 3, 4, 5 for level geometry and 5 to 8 or 14 for objects, 29/29",
        ),
        (
            Self::DynamicLight,
            "Opaque mesh parts, entries 9 and 17, added on top (blend 1)",
        ),
        (
            Self::ShadowGenerate,
            "Opaque mesh parts, entry 10, depth only, biased 24-bit (2a43fc, 2a5bb0)",
        ),
        (Self::ActiveCamo, "Object parts, entry 12, blend 3 (2b5234)"),
        (
            Self::Transparent,
            "Mesh parts with a blend mode: the static-lighting entries with that mode, alpha as the step before left it (2a92ec)",
        ),
        (
            Self::DecalOnMesh,
            "`rmd ` mesh parts: entry 0 with the material's blend, 29/24",
        ),
        (
            Self::MotionBlur,
            "The three opaque passes with blend 11 instead of off: the engine's motion-blur setting (2d3a252)",
        ),
        (
            Self::Water,
            "`rmw ` on the water mesh: entry 4, and entries 10 (depth only) and 15 where there are shaders (28218c, 28443c)",
        ),
        (
            Self::WaterRipple,
            "rasg 58: ripples into their own buffers and under water (281f78, 28443c)",
        ),
        (
            Self::Decal,
            "`decs`: entry 0 on the decal's own mesh, biased, 29/24, or 29/29 for a late one; blend and masks from its flags (1c23c4)",
        ),
        (
            Self::Particle,
            "`prt3`, `cntl`, `ltvl`, `beam`: entry 0, strip, no vertex buffers, 29/29, alpha as the step before left it",
        ),
        (
            Self::ParticleHalfSize,
            "`prt3` above 1080 lines: into one half-size target with blend 13, then copied back with blend 5 (2a92ec, 2a91f8)",
        ),
        (
            Self::Distortion,
            "The same effects into the distortion target 34, no depth (27ffc4)",
        ),
        (
            Self::BoundaryShape,
            "rasg 64 with entry 5 of the two boundary materials an object's multiplayer block names (2b0bec)",
        ),
        (
            Self::Decorator,
            "rasg 47, 70 to 73, 82, 90: 29/24, stencil 9 (27f818)",
        ),
        (
            Self::ShieldImpact,
            "rasg 61 on the three object vertex types, added (2b4d58)",
        ),
        (
            Self::ShadowApply,
            "rasg 52 without a pixel shader, then 53 and 76 to 79 with blend 10 (2a5bb0)",
        ),
        (Self::PatchyFog, "rasg 56 with blend 7, 29/29"),
        (
            Self::LensFlare,
            "rasg 46 with any blend a `lens` tag can name, 29/29, also without depth",
        ),
        (
            Self::SceneHelper,
            "rasg 17, 20, 45, 55, 99, 100, 101: depth, occlusion, stipple, letterbox, half-size depth",
        ),
        (
            Self::PostProcess,
            "Full-screen rasg shaders at the surfaces their call sites name (29966c, 299988), and at any other a screen effect can ask for",
        ),
        (
            Self::NoCallSite,
            "rasg shaders for which no call was found: a small fixed set, so none is missing silently",
        ),
        (
            Self::Hud,
            "The shader list of `chgd`, which `chdt` widgets index: blends 0, 1, 3, 5",
        ),
        (
            Self::UiBitmap,
            "rasg 2 and 63 with 2's pixel shader: menu bitmaps, any blend",
        ),
        (
            Self::Text,
            "The fixed texts the engine compiles itself (2a0968): screen quads, blend 3",
        ),
        (
            Self::TextureCamera,
            "Every pass on the scene again, into the one RGBA8 target of a script's texture camera (monitors, holograms), in the maps whose scripts have one",
        ),
        (
            Self::Compute,
            "Every entry of every `cmpu` tag, and the ones `rasg` names",
        ),
    ];
}

/// Tag kinds that draw, or hold what is drawn, and what covers them. A kind in no list stops the build.
pub const DRAWING: [(&[u8; 4], &str); 27] = [
    (b"rmsh", "mesh passes"),
    (b"rmd ", "decal-on-mesh"),
    (b"rmw ", "water"),
    (b"rmhg", "mesh passes"),
    (b"rmtr", "mesh passes"),
    (b"rmfl", "mesh passes"),
    (b"rmct", "mesh passes"),
    (b"rmbk", "mesh passes (in no map)"),
    (b"rmgl", "mesh passes (in no map)"),
    (b"rmcs", "mesh passes"),
    (b"rmt2", "own shaders of a material, through its material"),
    (b"rmss", "mesh passes (in no map)"),
    (b"rmzo", "mesh passes (in no map)"),
    (
        b"rmdf",
        "shared shaders of a material, through its material",
    ),
    (b"prt3", "particle, half-size, distortion"),
    (b"beam", "particle, distortion"),
    (b"cntl", "particle, distortion"),
    (b"ltvl", "particle, distortion"),
    (b"decs", "decal"),
    (b"rasg", "one rule for each of its shaders, by number"),
    (
        b"pixl",
        "through rmt2, rasg or chgd; one that nothing names is reported",
    ),
    (
        b"vtsh",
        "through rmt2, rasg or chgd; one that nothing names is reported",
    ),
    (b"cmpu", "compute"),
    (b"glps", "through rmdf"),
    (b"glvs", "through rmdf"),
    (b"chdt", "HUD, through the shader list in chgd"),
    (b"chgd", "HUD"),
];

/// Every other kind in the 38 maps: sound, physics, animation, text, and places where meshes and materials are put.
const NOT_DRAWING: &str = "<fx> Lbsp adlg ant! bipd bitm bkey bloc bmp3 bsdt cddf cfxs chad char chmt cine cisc clwd \
    coll colo crea crte ctrl dctr draw drdf dsrc effe effg efsc eqip flck foot gint grup hlmt jmad jmrq jpt! lens \
    ligh lsnd lst3 lswd mach matg mdlg mffn mode mulg nclt perf phmo play pmdf pmov pphy proj rmop rsod rwrd sLdT \
    sbsp scen scn3 scnr sddt sefc sfx+ sgp! shit skn3 skya sncl snd! snde snmx spk! ssce styl term trak txt3 udlg \
    ugh! uise unic vehi wacd wclr weap wezr wgan wgtz wigl wind wpos wrot wscl wspr zone";

/// The `rm??` kinds whose tags start with a material and sit on meshes.
const MATERIALS: [&[u8; 4]; 12] = [
    b"rmsh", b"rmd ", b"rmw ", b"rmhg", b"rmtr", b"rmfl", b"rmct", b"rmbk", b"rmgl", b"rmcs",
    b"rmss", b"rmzo",
];

/// Kinds that start with the engine's common object data.
const OBJECTS: &str = "bipd bloc crea ctrl eqip gint mach proj scen ssce term vehi weap efsc";

pub fn check_kinds(map: &Map) -> Result<()> {
    let known: BTreeSet<&[u8]> = DRAWING
        .iter()
        .map(|(k, _)| k.as_slice())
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

const ALL: [u8; 4] = [15; 4];
/// Alpha of the first target stays as it is: the lit scene keeps something else there.
const NO_ALPHA: [u8; 4] = [7, 15, 15, 15];
/// What a see-through draw can find: choosing a blend mode leaves the write masks as they are (277d38, 2792a8), these
/// draws set none of their own, and an effect or decal that writes alpha (1c24a2) may have been the one before.
const LEFT_OVER: [[u8; 4]; 2] = [NO_ALPHA, ALL];
const NO_COLOUR: [u8; 4] = [0, 15, 15, 15];
const GEOMETRY: &[u32] = &[RGBA8_SRGB, R10G10B10A2];
const LIT: &[u32] = &[RGBA8_SRGB, RGBA8_SRGB];
const SCREEN: &[u32] = &[RGBA8_SRGB];

/// Where a mesh part is used decides its entry points.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// The level itself: clusters, and pieces placed many times.
    Level,
    Object,
}

struct Builder<'a, 'm> {
    reader: Reader<'m>,
    list: &'a mut List,
}

/// What a pass draws on when a texture camera is the one that looks. Its picture has no second lit target.
pub fn camera_targets(pass: &Pass<'_>) -> Option<&'static [u32]> {
    match (pass.rule, pass.targets) {
        // Never seen by such a camera: these are the players' own, or steps after the scene.
        (
            Rule::Hud
            | Rule::UiBitmap
            | Rule::MotionBlur
            | Rule::PostProcess
            | Rule::NoCallSite
            | Rule::Text,
            _,
        ) => None,
        (_, GEOMETRY) => Some(&[RGBA8, R10G10B10A2]),
        (_, LIT | SCREEN) => Some(&[RGBA8]),
        _ => None,
    }
}

/// Lists what one map can draw. Returns the shaders of the map, by the captures' hash.
pub fn map_pipelines<'m>(map: &'m Map, list: &mut List) -> Result<Reader<'m>> {
    check_kinds(map)?;
    let mut b = Builder {
        reader: Reader::new(map),
        list,
    };
    b.list.texture_camera = map.mentions("texture_camera");
    b.reader.read_all()?;
    b.meshes()?;
    b.effects()?;
    b.boundary_shapes()?;
    b.engine_shaders()?;
    b.hud()?;
    b.compute()?;
    Ok(b.reader)
}

impl Builder<'_, '_> {
    /// One material in one pass, for each entry point.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one free choice of a draw"
    )]
    fn material(
        &mut self,
        kind: Kind,
        m: &Material,
        mesh: Mesh,
        entries: &[u8],
        mode: u8,
        separate_alpha: bool,
        pass: &Pass<'_>,
    ) -> Result<()> {
        for &entry in entries {
            let Some((vs, ps)) = self.reader.pair(m, entry, mesh.vertex)? else {
                self.list.skip(format!(
                    "{:?}: {kind} has no shaders for entry {entry} on vertex type {}",
                    pass.rule, mesh.vertex
                ));
                continue;
            };
            let Some(layout) = layout(mesh.vertex, entry, mesh.transfer) else {
                self.list.skip(format!(
                    "{:?}: the engine has no layout for entry {entry} on vertex type {}",
                    pass.rule, mesh.vertex
                ));
                continue;
            };
            let draw = Draw {
                vs,
                ps: Some(ps),
                layout,
                topology: mesh.topology,
            };
            self.list
                .add(kind, &draw, pass, blend(mode, pass.masks, separate_alpha));
        }
        Ok(())
    }

    fn meshes(&mut self) -> Result<()> {
        let map = self.reader.map;
        let mut parts = BTreeSet::new();
        let mut collect = |place, materials, meshes, reader: &Reader<'_>| -> Result<()> {
            let mut found = Vec::new();
            reader.parts(materials, meshes, &mut found)?;
            parts.extend(found.into_iter().map(|p| (place, p)));
            Ok(())
        };
        for (_, tag) in map.of_kind(b"mode") {
            let (materials, meshes) = (map.block(tag.at + 0x48)?, map.block(tag.at + 0x68)?);
            collect(Place::Object, materials, meshes, &self.reader)
                .map_err(|e| format!("{}: {e}", tag.name))?;
        }
        for (_, tag) in map.of_kind(b"sbsp") {
            let (materials, meshes) = (map.block(tag.at + 0xd0)?, map.block(tag.at + 0x2f4)?);
            collect(Place::Level, materials, meshes, &self.reader)
                .map_err(|e| format!("{}: {e}", tag.name))?;
        }
        // Cloth: the engine makes the mesh itself, as a list of world vertices.
        for (_, tag) in map.of_kind(b"clwd") {
            if let Some(material) = map.reference(tag.at + 12)? {
                let mesh = Mesh {
                    vertex: vertex::WORLD,
                    topology: LIST,
                    transfer: 0,
                    vertex_colors: false,
                };
                parts.insert((Place::Object, Part { material, mesh }));
            }
        }
        for (place, part) in parts {
            self.part(place, part)
                .map_err(|e| format!("material {}: {e}", part.material))?;
        }
        Ok(())
    }

    fn part(&mut self, place: Place, Part { material, mesh }: Part) -> Result<()> {
        use DepthMode::{Off, ShadowBias, Test, Write};
        let tag = self.reader.map.tag(material)?;
        let kind = tag.kind;
        if !MATERIALS.iter().any(|m| kind == Kind(**m)) {
            return Err(format!("a mesh uses a {kind} as its material"));
        }
        let m = &self.reader.material(tag.at)?;
        // Pieces placed many times mark some parts with 14 and 15 (2807ec). The level's main pieces set no stencil of
        // their own (28025c), so the see-through ones, drawn when it is off, have none.
        let stencils: &[_] = match place {
            Place::Object => const { &[stencil(16)] },
            Place::Level => const { &[stencil(16), stencil(14), stencil(15), None] },
        };
        let pass = |rule, targets, depth_modes| Pass {
            rule,
            targets,
            depth: DEPTH32,
            masks: ALL,
            depth_modes,
            stencils,
        };
        if kind == Kind(*b"rmw ") {
            // The water mesh has a vertex type of its own, whatever the tag's mesh says (28237c).
            let mesh = Mesh {
                vertex: vertex::WATER,
                topology: LIST,
                transfer: 0,
                vertex_colors: false,
            };
            let mut water = Pass {
                stencils: &[None],
                ..pass(Rule::Water, LIT, &[Write])
            };
            self.material(kind, m, mesh, &[entry::PER_VERTEX], OPAQUE, false, &water)?;
            // A separate step behind an engine setting (28443c).
            let tessellation = [entry::WATER_TESSELLATION];
            water.depth_modes = &[Off];
            self.material(kind, m, mesh, &tessellation, OPAQUE, false, &water)?;
            water.depth_modes = &[Write];
            water.masks = NO_COLOUR;
            let depth_only = [entry::SHADOW_GENERATE];
            return self.material(kind, m, mesh, &depth_only, OPAQUE, false, &water);
        }
        if kind == Kind(*b"rmd ") {
            let pass = pass(Rule::DecalOnMesh, GEOMETRY, &[Test]);
            return self.material(kind, m, mesh, &[entry::DEFAULT], m.blend, false, &pass);
        }

        let mut lighting = object_lighting(mesh);
        if place == Place::Level {
            lighting.extend([entry::PER_PIXEL, entry::PER_VERTEX, entry::SH]);
            lighting.sort_unstable();
            lighting.dedup();
        }
        if place == Place::Object {
            // First a depth step with the lighting entries, which are listed below; then this one.
            let pass = pass(Rule::ActiveCamo, LIT, &[Test]);
            self.material(kind, m, mesh, &[entry::ACTIVE_CAMO], ALPHA, false, &pass)?;
        }
        if m.blend != OPAQUE {
            let mut pass = pass(Rule::Transparent, LIT, &[Test]);
            for masks in LEFT_OVER {
                pass.masks = masks;
                self.material(kind, m, mesh, &lighting, m.blend, false, &pass)?;
            }
            return Ok(());
        }
        for (rule_a, rule_b, mode) in [
            (Rule::Albedo, Rule::StaticLighting, OPAQUE),
            (Rule::MotionBlur, Rule::MotionBlur, MOTION_BLUR),
        ] {
            let albedo = pass(rule_a, GEOMETRY, &[Write]);
            self.material(kind, m, mesh, &[entry::ALBEDO], mode, false, &albedo)?;
            // "Write": the depth step of active camouflage.
            let lit = pass(rule_b, LIT, &[Test, Write]);
            self.material(kind, m, mesh, &lighting, mode, false, &lit)?;
        }
        let lights = [entry::DYNAMIC_LIGHT, entry::DYNAMIC_LIGHT_CINEMATIC];
        let pass_lights = pass(Rule::DynamicLight, LIT, &[Test]);
        self.material(kind, m, mesh, &lights, ADD, false, &pass_lights)?;
        // Colour is masked off or not, depending on which of the two shadow passes ran last. No target is bound.
        for masks in [NO_COLOUR, ALL] {
            let shadow = Pass {
                depth: DEPTH24,
                masks,
                ..pass(Rule::ShadowGenerate, &[], &[ShadowBias])
            };
            self.material(
                kind,
                m,
                mesh,
                &[entry::SHADOW_GENERATE],
                OPAQUE,
                false,
                &shadow,
            )?;
        }
        Ok(())
    }

    /// Particles, contrails, light volumes, beams and decals: materials inside their own tags.
    fn effects(&mut self) -> Result<()> {
        use DepthMode::{DecalBias, Off, Test, Write};
        let map = self.reader.map;
        let mesh = |vertex| Mesh {
            vertex,
            topology: STRIP,
            transfer: 0,
            vertex_colors: false,
        };
        // Kind, list of elements (None: the tag itself), element size, material inside it, vertex types.
        type Holder = (&'static [u8; 4], Option<usize>, usize, usize, &'static [u8]);
        let holders: [Holder; 4] = [
            (
                b"prt3",
                None,
                0,
                0x3c,
                &[vertex::PARTICLE, vertex::PARTICLE_MODEL],
            ),
            (b"cntl", Some(0), 0x26c, 0x130, &[vertex::CONTRAIL]),
            (b"ltvl", Some(0), 0x17c, 4, &[vertex::LIGHT_VOLUME]),
            (b"beam", Some(0), 0x208, 4, &[vertex::BEAM]),
        ];
        for (kind, elements, size, inside, vertices) in holders {
            for (_, tag) in map.of_kind(kind) {
                let at = match elements {
                    None => vec![tag.at],
                    Some(list) => map.block(tag.at + list)?.each(size).collect(),
                };
                for at in at {
                    let m = &self
                        .reader
                        .material(at + inside)
                        .map_err(|e| format!("{}: {e}", tag.name))?;
                    for &vertex in vertices {
                        let mesh = mesh(vertex);
                        let full = Pass {
                            rule: Rule::Particle,
                            targets: LIT,
                            depth: DEPTH32,
                            masks: NO_ALPHA,
                            depth_modes: if m.blend == OPAQUE { &[Write] } else { &[Test] },
                            stencils: &[None],
                        };
                        let distortion = Pass {
                            rule: Rule::Distortion,
                            targets: &[RG16_FLOAT],
                            depth: 0,
                            depth_modes: &[Off],
                            ..full
                        };
                        let half = Pass {
                            rule: Rule::ParticleHalfSize,
                            targets: SCREEN,
                            masks: ALL,
                            depth_modes: &[Test],
                            ..full
                        };
                        let entries = &[entry::DEFAULT];
                        self.material(tag.kind, m, mesh, entries, m.blend, false, &full)?;
                        // `LEFT_OVER`.
                        let after = Pass { masks: ALL, ..full };
                        self.material(tag.kind, m, mesh, entries, m.blend, false, &after)?;
                        self.material(tag.kind, m, mesh, entries, m.blend, false, &distortion)?;
                        if kind == b"prt3" {
                            self.material(tag.kind, m, mesh, entries, HALF_SIZE, false, &half)?;
                        }
                    }
                }
            }
        }

        for (_, tag) in map.of_kind(b"decs") {
            for at in map.block(tag.at + 0x14)?.each(0x74) {
                let m = &self
                    .reader
                    .material(at + 8)
                    .map_err(|e| format!("{}: {e}", tag.name))?;
                let flags = map.u32(at + 4)?;
                let (writes_alpha, two_step) = (flags & 1 != 0, flags & 2 != 0);
                let mesh = mesh(if two_step {
                    vertex::WORLD
                } else {
                    vertex::FLAT_WORLD
                });
                let colour = if writes_alpha { 15 } else { 7 };
                let pass = Pass {
                    rule: Rule::Decal,
                    targets: GEOMETRY,
                    depth: DEPTH32,
                    masks: [colour, if two_step { 0 } else { 15 }, 0, 15],
                    depth_modes: &[DecalBias],
                    stencils: &[stencil(10)],
                };
                let entries = &[entry::DEFAULT];
                // A decal after the lighting (its field at 0x68) sets no masks and no alpha: they are the ones left over.
                let late = map.u32(at + 0x68)? != 0;
                // The separate alpha is set for a decal that writes alpha and stays for the next one if that has the
                // same blend mode (277d10 does nothing then).
                for separate in [false, true] {
                    if late {
                        let mut pass = pass;
                        pass.targets = LIT;
                        for colour in [7, 15] {
                            pass.masks = [colour, 15, 0, 15];
                            self.material(tag.kind, m, mesh, entries, m.blend, separate, &pass)?;
                        }
                    }
                    if writes_alpha && !separate {
                        continue;
                    }
                    self.material(tag.kind, m, mesh, entries, m.blend, separate, &pass)?;
                    if two_step {
                        let masks = [0, 15, 0, 15];
                        let second = Pass { masks, ..pass };
                        self.material(tag.kind, m, mesh, entries, ALPHA, separate, &second)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// King of the Hill rings and other boundaries: the engine's own shape with a material's pixel shader.
    fn boundary_shapes(&mut self) -> Result<()> {
        let map = self.reader.map;
        let mut materials = BTreeSet::new();
        for kind in OBJECTS.split_whitespace() {
            let kind: &[u8; 4] = kind.as_bytes().try_into().expect("four letters");
            for (_, tag) in map.of_kind(kind) {
                for at in map.block(tag.at + 0xe0)?.each(0x100).take(1) {
                    materials.extend(map.reference(at + 0x44)?);
                    materials.extend(map.reference(at + 0x54)?);
                }
            }
        }
        let Some((vs_tag, _)) = self.engine_shader(64)? else {
            return Err("rasg has no boundary shape shader".into());
        };
        let vs = self
            .reader
            .vertex(vs_tag, entry::DEFAULT, vertex::IMPLICIT)?;
        let vs = vs.ok_or("the boundary shape shader is empty")?;
        for id in materials {
            let tag = map.tag(id)?;
            let m = self.reader.material(tag.at)?;
            let Some(ps) = self.reader.material_pixel(&m, entry::SH)? else {
                self.list
                    .skip("a boundary material without a lit pixel shader".into());
                continue;
            };
            // 2: Direct3D's line list, for the outline.
            for topology in [STRIP, LIST, 2] {
                let draw = Draw {
                    vs,
                    ps: Some(ps),
                    layout: layout(vertex::IMPLICIT, entry::DEFAULT, 0).unwrap_or_default(),
                    topology,
                };
                for masks in LEFT_OVER {
                    let pass = Pass {
                        rule: Rule::BoundaryShape,
                        targets: LIT,
                        depth: DEPTH32,
                        masks,
                        depth_modes: &[DepthMode::Test],
                        stencils: &[None],
                    };
                    self.list
                        .add(tag.kind, &draw, &pass, blend(m.blend, masks, false));
                }
            }
        }
        Ok(())
    }

    /// Vertex and pixel shader tag of one of `rasg`'s numbered shaders.
    fn engine_shader(&self, index: usize) -> Result<Option<(TagId, TagId)>> {
        let map = self.reader.map;
        let (_, rasg) = map.of_kind(b"rasg").next().ok_or("no rasg tag")?;
        let shaders = map.block(rasg.at + 0x38)?;
        if index >= shaders.count {
            return Ok(None);
        }
        let at = shaders.first + index * 0x30;
        Ok(map.reference(at)?.zip(map.reference(at + 0x10)?))
    }

    fn engine_shaders(&mut self) -> Result<()> {
        let map = self.reader.map;
        let (_, rasg) = map.of_kind(b"rasg").next().ok_or("no rasg tag")?;
        let count = map.block(rasg.at + 0x38)?.count;
        if count != ENGINE_SHADERS {
            return Err(format!(
                "rasg has {count} shaders, the rules know {ENGINE_SHADERS}"
            ));
        }
        for index in 0..count {
            let Some((vs_tag, own_ps)) = self.engine_shader(index)? else {
                continue;
            };
            for (entry, vertex) in self.reader.vertex_uses(vs_tag)? {
                let vs = self.reader.vertex(vs_tag, entry, vertex)?;
                for screen in engine_rules(index, entry) {
                    let ps = match screen.ps {
                        Ps::None => None,
                        Ps::Own => self.reader.pixel(own_ps, entry)?,
                        Ps::Of(other) => match self.engine_shader(other)? {
                            Some((_, tag)) => self.reader.pixel(tag, entry)?,
                            None => None,
                        },
                    };
                    let (Some(vs), true) = (vs, ps.is_some() || screen.ps == Ps::None) else {
                        return Err(format!("rasg {index} has no shader for entry {entry}"));
                    };
                    let layout = layout(vertex, entry::DEFAULT, 0)
                        .ok_or_else(|| format!("rasg {index}: no layout for type {vertex}"))?;
                    for &topology in screen.topologies {
                        let draw = Draw {
                            vs,
                            ps,
                            layout: layout.clone(),
                            topology,
                        };
                        for &mode in screen.modes {
                            let blend = blend(mode, screen.pass.masks, false);
                            self.list.add(rasg.kind, &draw, &screen.pass, blend);
                        }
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
                        self.list.skip("a HUD shader without its other half".into());
                        continue;
                    };
                    let draw = Draw {
                        vs,
                        ps: Some(ps),
                        layout: layout(vertex, entry::DEFAULT, 0).ok_or("no HUD layout")?,
                        topology: STRIP,
                    };
                    for &(targets, depth, modes) in hud_passes(entry) {
                        let pass = Pass {
                            rule: Rule::Hud,
                            targets,
                            depth,
                            masks: ALL,
                            depth_modes: &[DepthMode::Off],
                            stencils: &[None],
                        };
                        for &mode in modes {
                            self.list
                                .add(tag.kind, &draw, &pass, blend(mode, ALL, false));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn compute(&mut self) -> Result<()> {
        let tags: Vec<TagId> = self.reader.map.of_kind(b"cmpu").map(|(i, _)| i).collect();
        for tag in tags {
            for cs in self.reader.compute(tag)? {
                self.list.compute(cs, Kind(*b"cmpu"));
            }
        }
        Ok(())
    }
}

type HudPass = (&'static [u32], u32, &'static [u8]);

/// Widgets draw on the finished picture, or first into a picture of their own, as the damage arcs and the pieces of
/// the Cortana effect do. Entry 1 of the turbulence shader bends the picture through the distortion target.
fn hud_passes(entry: u8) -> &'static [HudPass] {
    const WIDGET: &[u8] = &[ALPHA, OPAQUE, ADD, 5];
    if entry == entry::ALBEDO {
        return &[(&[RG16_FLOAT], 0, &[ADD])];
    }
    &[
        (SCREEN, DEPTH32, WIDGET),
        (SCREEN, 0, WIDGET),
        (&[RGBA8], 0, WIDGET),
        (&[FLOAT16_RGBA], 0, WIDGET),
    ]
}

const ENGINE_SHADERS: usize = 102;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ps {
    Own,
    None,
    /// Another numbered shader's.
    Of(usize),
}

struct Screen {
    ps: Ps,
    topologies: &'static [u32],
    modes: &'static [u8],
    pass: Pass<'static>,
}

fn screen(
    rule: Rule,
    targets: &'static [u32],
    depth: u32,
    masks: [u8; 4],
    modes: &'static [u8],
) -> Screen {
    Screen {
        ps: Ps::Own,
        topologies: &[STRIP],
        modes,
        pass: Pass {
            rule,
            targets,
            depth,
            masks,
            depth_modes: &[DepthMode::Off],
            stencils: &[None],
        },
    }
}

/// A full-screen step into a surface as large as the picture. The helper changes only the first target, so the depth
/// buffer and the write mask can be left over from the scene.
fn full_size(targets: &'static [u32], modes: &'static [u8]) -> Vec<Screen> {
    let mut all = Vec::new();
    for depth in [0, DEPTH32] {
        for masks in [ALL, NO_ALPHA] {
            let mut s = screen(Rule::PostProcess, targets, depth, masks, modes);
            s.pass.depth_modes = &[DepthMode::Off, DepthMode::Test];
            all.push(s);
        }
    }
    all
}

/// What the engine does with each of `rasg`'s numbered shaders.
fn engine_rules(index: usize, entry: u8) -> Vec<Screen> {
    let mut all = own_rules(index, entry);
    // The missions' screen effects run the same steps on other surfaces: 11 and 12 on the picture itself, for one.
    if all.iter().any(|s| s.pass.rule == Rule::PostProcess) {
        all.extend(any_surface(Rule::PostProcess));
    }
    all
}

/// Every surface a full-screen step can be sent to, with the blends such steps use. It sets no write mask of its own.
fn any_surface(rule: Rule) -> Vec<Screen> {
    let mut all = Vec::new();
    for targets in [SCREEN, &[RGBA8], &[FLOAT16_RGBA]] {
        for depth in [0, DEPTH32] {
            let modes = &[OPAQUE, ADD, ALPHA];
            all.extend(LEFT_OVER.map(|masks| screen(rule, targets, depth, masks, modes)));
        }
    }
    all
}

fn own_rules(index: usize, entry: u8) -> Vec<Screen> {
    use DepthMode::{Always, Off, Test, Write};
    const OFF: &[u8] = &[OPAQUE];
    let bloom = |modes| screen(Rule::PostProcess, &[FLOAT16_RGBA], 0, ALL, modes);
    let helper = |targets, masks, modes| screen(Rule::SceneHelper, targets, DEPTH32, masks, modes);
    let with = |mut s: Screen, depth_modes, stencils| {
        s.pass.depth_modes = depth_modes;
        s.pass.stencils = stencils;
        s
    };
    let strip_and_list = |mut s: Screen| {
        s.topologies = &[STRIP, LIST];
        s
    };
    let list_only = |mut s: Screen| {
        s.topologies = &[LIST];
        s
    };
    match index {
        // Menu pictures: 2's pixel shader with 2's or 63's vertex shader. The widget chooses the blend.
        2 | 63 => [DEPTH32, 0]
            .map(|depth| Screen {
                ps: Ps::Of(2),
                ..screen(Rule::UiBitmap, SCREEN, depth, ALL, const { &all_modes() })
            })
            .into(),
        4 | 5 | 10 | 11 | 12 | 34 | 35 | 48 | 49 | 66 | 67 | 98 => vec![bloom(OFF)],
        39 => [ALL, NO_ALPHA]
            .map(|masks| screen(Rule::PostProcess, &[FLOAT16_RGBA], 0, masks, OFF))
            .into(),
        30 => {
            let mut all = full_size(SCREEN, &[ADD]);
            all.push(bloom(&[ADD]));
            all
        }
        18 | 33 | 75 | 93 => full_size(SCREEN, OFF),
        42 | 95 | 97 => full_size(&[RGBA8], OFF),
        // Also with both targets of the scene, behind a value that starts at 0 and that no code was seen to change.
        54 | 59 => {
            let mut all = full_size(SCREEN, &[OPAQUE, ADD]);
            all.extend(full_size(LIT, &[OPAQUE, ADD, 5]));
            all
        }
        94 => full_size(SCREEN, &[OPAQUE, ADD, ALPHA]),
        60 => {
            let mut all = full_size(SCREEN, &[OPAQUE, ADD, ALPHA]);
            // The plain copy, also into the kept part of the distortion buffer.
            all.push(screen(Rule::PostProcess, &[RG16_UNORM], 0, ALL, OFF));
            all
        }
        96 => {
            let mut all = full_size(&[RGBA8], OFF);
            all.extend(full_size(SCREEN, &[MULTIPLY]));
            all
        }
        51 => {
            let mut all = full_size(SCREEN, &[OPAQUE, ADD]);
            all.push(bloom(OFF));
            // Back from the half-size particle target (2a91f8).
            for targets in [SCREEN, LIT] {
                let half = &[5];
                all.extend(
                    LEFT_OVER
                        .map(|masks| screen(Rule::ParticleHalfSize, targets, DEPTH32, masks, half)),
                );
            }
            all
        }
        37 | 81 => LEFT_OVER
            .map(|masks| screen(Rule::PostProcess, LIT, 0, masks, OFF))
            .into(),
        17 => vec![with(helper(&[], NO_ALPHA, OFF), &[Test], &[None])],
        20 => LEFT_OVER
            .map(|masks| with(helper(LIT, masks, &[ALPHA]), &[Test], &[None]))
            .into(),
        45 => {
            const PATTERN: &[Option<Stencil>] = &[
                Some(stipple_stencil(0)),
                Some(stipple_stencil(1)),
                Some(stipple_stencil(2)),
                Some(stipple_stencil(3)),
                Some(stipple_stencil(4)),
                Some(stipple_stencil(5)),
            ];
            vec![
                with(helper(SCREEN, ALL, &[ADD]), &[Off], PATTERN),
                with(helper(SCREEN, NO_COLOUR, OFF), &[Off], PATTERN),
                // The missions' black bars and fades.
                with(helper(SCREEN, ALL, &[OPAQUE, ALPHA]), &[Off], &[None]),
                with(helper(SCREEN, NO_ALPHA, &[OPAQUE, ALPHA]), &[Off], &[None]),
            ]
        }
        55 => [SCREEN, LIT, GEOMETRY]
            .map(|t| {
                list_only(with(
                    helper(t, ALL, &[OPAQUE, ADD, ALPHA]),
                    &[Test, Write],
                    &[None],
                ))
            })
            .into(),
        99 => LEFT_OVER
            .map(|masks| with(helper(LIT, masks, OFF), &[Write], &[None]))
            .into(),
        100 => vec![Screen {
            ps: Ps::None,
            ..list_only(with(helper(&[], NO_COLOUR, OFF), &[Test], &[None]))
        }],
        101 => [ALL, NO_ALPHA]
            .map(|masks| with(helper(&[], masks, OFF), &[Always], &[None]))
            .into(),
        // After an effect that bent the scene, the depth is off (2841b6). The player's own weapon would turn it on again
        // (283613), but through a scope it is not drawn.
        46 => [DEPTH32, 0]
            .into_iter()
            .flat_map(|depth| {
                LEFT_OVER
                    .map(|masks| screen(Rule::LensFlare, LIT, depth, masks, const { &all_modes() }))
            })
            .collect(),
        47 | 70..=73 | 82 | 90 => [(Rule::Decorator, OFF), (Rule::MotionBlur, &[MOTION_BLUR])]
            .map(|(rule, modes)| {
                let s = screen(rule, GEOMETRY, DEPTH32, ALL, modes);
                with(s, &[Write], const { &[stencil(9)] })
            })
            .into(),
        52 => vec![Screen {
            ps: Ps::None,
            ..list_only(with(
                screen(Rule::ShadowApply, LIT, DEPTH32, [0, 0, 15, 15], OFF),
                &[Test],
                const { &[stencil(2), stencil(3)] },
            ))
        }],
        53 | 76..=79 => vec![list_only(with(
            screen(Rule::ShadowApply, LIT, DEPTH32, [7, 7, 15, 15], &[10]),
            &[Off],
            const { &[stencil(6)] },
        ))],
        56 => LEFT_OVER
            .map(|masks| {
                let fog = screen(Rule::PatchyFog, LIT, DEPTH32, masks, &[7]);
                list_only(with(fog, &[Test], &[None]))
            })
            .into(),
        // Water from below. It sets neither blend nor mask, and the step before it only if asked (279094), so it gets
        // what the last thing one can see through left behind.
        58 if entry == 11 => LEFT_OVER
            .map(|masks| {
                let below = screen(
                    Rule::WaterRipple,
                    LIT,
                    DEPTH32,
                    masks,
                    const { &all_modes() },
                );
                strip_and_list(below)
            })
            .into(),
        // The format of the two ripple buffers (surfaces 57 and 58) was not found: every format the engine gives a
        // colour buffer of its own.
        58 => [
            &[RGBA8],
            &[RGBA8_SRGB],
            &[FLOAT16_RGBA],
            &[R11G11B10],
            &[RG16_FLOAT],
        ]
        .map(|t: &'static [u32; 1]| {
            let modes = if entry == entry::ALBEDO { &[ADD] } else { OFF };
            strip_and_list(screen(Rule::WaterRipple, t, 0, ALL, modes))
        })
        .into(),
        61 => LEFT_OVER
            .map(|masks| {
                let shield = screen(Rule::ShieldImpact, LIT, DEPTH32, masks, &[ADD]);
                strip_and_list(with(shield, &[Test], const { &[None, stencil(16)] }))
            })
            .into(),
        // Drawn only with materials: `boundary_shapes`.
        64 => vec![],
        // 0, 1, 3, 7, 13 to 16, 23, 28, 29, 38, 40, 41, 50, 68, 83, 88: debug drawing, cube maps, screenshots, or no
        // call found.
        _ => any_surface(Rule::NoCallSite),
    }
}

const fn all_modes() -> [u8; MODES.end as usize] {
    let mut modes = [0; MODES.end as usize];
    let mut i = 0;
    while i < modes.len() {
        modes[i] = i as u8;
        i += 1;
    }
    modes
}

/// The engine compiles one vertex shader and three pixel shaders from fixed texts of its own, so they are in no map.
/// It draws with them as with any screen quad, but as a list, with alpha blending.
pub fn text(vertex_shaders: &[ShaderId], pixel_shaders: &[ShaderId], list: &mut List) {
    for &vs in vertex_shaders {
        for &ps in pixel_shaders {
            for depth in [DEPTH32, 0] {
                let draw = Draw {
                    vs,
                    ps: Some(ps),
                    layout: layout(vertex::SCREEN, entry::DEFAULT, 0).unwrap_or_default(),
                    topology: LIST,
                };
                let pass = Pass {
                    rule: Rule::Text,
                    targets: SCREEN,
                    depth,
                    masks: ALL,
                    depth_modes: &[DepthMode::Off],
                    stencils: &[None],
                };
                list.add(Kind(*b"text"), &draw, &pass, blend(ALPHA, ALL, false));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_is_explained_once() {
        let named: BTreeSet<Rule> = Rule::ALL.iter().map(|(r, _)| *r).collect();
        assert_eq!(named.len(), Rule::ALL.len());
        assert!(named.contains(&Rule::Compute) && named.contains(&Rule::Albedo));
    }

    #[test]
    fn the_plans_drawing_kinds_all_have_a_rule() {
        let plan = "rmsh,rmd ,rmw ,rmhg,rmtr,rmfl,rmct,rmbk,rmgl,rmcs,rmt2,rmss,rmzo,rmdf,prt3,beam,cntl,ltvl,decs,\
                    rasg,pixl,vtsh,glps,glvs,chdt";
        for kind in plan.split(',') {
            let found = DRAWING.iter().any(|(k, _)| k.as_slice() == kind.as_bytes());
            assert!(found, "{kind}");
        }
    }

    #[test]
    fn every_engine_shader_has_a_rule() {
        for index in (0..ENGINE_SHADERS).filter(|&i| i != 64) {
            assert!(!engine_rules(index, 0).is_empty(), "rasg {index}");
        }
    }

    /// Through a scope, with something on the screen that bends the scene, a flare comes without a depth buffer.
    #[test]
    fn a_lens_flare_is_listed_with_and_without_depth() {
        let steps = engine_rules(46, 0);
        for depth in [DEPTH32, 0] {
            for masks in LEFT_OVER {
                assert!(steps.iter().any(|s| {
                    (s.pass.targets, s.pass.depth, s.pass.masks) == (LIT, depth, masks)
                        && s.modes.contains(&ADD)
                }));
            }
        }
    }

    #[test]
    fn water_from_below_gets_the_blend_that_was_left() {
        let steps = engine_rules(58, 11);
        for mode in MODES {
            for masks in LEFT_OVER {
                assert!(steps.iter().any(|s| {
                    (s.pass.targets, s.pass.masks) == (LIT, masks) && s.modes.contains(&mode)
                }));
            }
        }
    }

    #[test]
    fn fog_and_depth_of_field_also_go_to_both_targets() {
        for index in [54, 59] {
            for targets in [SCREEN, LIT] {
                let steps = engine_rules(index, 0);
                assert!(steps.iter().any(|s| s.pass.targets == targets), "{index}");
            }
        }
    }

    #[test]
    fn a_texture_camera_sees_the_scene_and_not_the_players_own() {
        let pass = |rule, targets| Pass {
            rule,
            targets,
            depth: DEPTH32,
            masks: ALL,
            depth_modes: &[],
            stencils: &[],
        };
        let see = |rule, targets| camera_targets(&pass(rule, targets));
        assert_eq!(see(Rule::Albedo, GEOMETRY), Some(&[RGBA8, R10G10B10A2][..]));
        assert_eq!(see(Rule::Particle, LIT), Some(&[RGBA8][..]));
        assert_eq!(see(Rule::Hud, SCREEN), None);
        assert_eq!(see(Rule::ShadowGenerate, &[]), None);
    }
}

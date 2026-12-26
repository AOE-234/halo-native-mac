//! The Anniversary pipelines, by rule instead of by recording.
//!
//! The game ships the scripts that set up each shader family (`*_sdr_setup.sd`
//! in cache.pck), and its shader caches name every shader by the switches it
//! was compiled with. Together they say nearly everything:
//!   - pairs: a vertex and a pixel shader of a family go together exactly when
//!     they agree on the switches both stages know;
//!   - blending and write mask follow from the pixel shader's switches;
//!   - streams: a mesh's position, bones and the rest have a slot each, in a
//!     fixed order. The `glt` shaders name every kind of mesh there is; other
//!     shaders leave out what they do not read, but not its room.
//!
//! What the scripts leave to the engine, the targets, was read off the
//! recorded draws. Nothing with `_DEBUG` is in: the engine sets it with an
//! option that nobody can reach.
use super::*;
use cache::Family;

type Keys<'a> = BTreeSet<&'a str>;
/// Color formats, depth format, blending.
type Pass = (&'static [u32], u32, BlendTarget);

const FLOAT: u32 = 26;
const DEPTH: u32 = 20;
const SHADOW: u32 = 55;
/// Color with the picture's second target, and without.
const BOTH: &[u32] = &[FLOAT, 49];
const ONE: &[u32] = &[FLOAT];
const NORMALS: &[u32] = &[87];
const LAST: &[u32] = &[91];
const PARTICLES: &[u32] = &[10];
const NONE: &[u32] = &[];

/// The engine's names for blend functions, as source and destination.
const OPAQUE: [u32; 2] = [2, 1];
const BLEND: [u32; 2] = [5, 6];
const ADD: [u32; 2] = [5, 2];
const ADD_NO_ALPHA: [u32; 2] = [2, 2];
const PREMULTIPLIED: [u32; 2] = [2, 6];
const MULTIPLY: [u32; 2] = [1, 3];
const SECOND_COLOR: [u32; 2] = [2, 16];
/// For alpha: leaves what is there, or makes it zero.
const KEEP: [u32; 2] = [1, 2];
const BLACK: [u32; 2] = [1, 1];

fn state([src, dst]: [u32; 2], [src_alpha, dst_alpha]: [u32; 2], write_mask: u32) -> BlendTarget {
    BlendTarget {
        enable: [src, dst] != OPAQUE || [src_alpha, dst_alpha] != OPAQUE,
        src,
        dst,
        op: 1,
        src_alpha,
        dst_alpha,
        op_alpha: 1,
        write_mask,
    }
}

/// Families whose every draw has to follow from the rules.
const MESHES: [&str; 9] = [
    "glt",
    "sfx",
    "zfill",
    "tree",
    "distort",
    "hologram",
    "item_burnout",
    "item_highlight",
    "rain",
];
/// The same, but their streams are made in code, so one has to have been seen.
const OWN_STREAMS: [&str; 19] = [
    "grass",
    "decal",
    "water",
    "trail",
    "sparks",
    "particles",
    "fog",
    "flares",
    "caustics",
    "sm_mask",
    "visibility",
    "radial_blur",
    "hdr",
    "dof",
    "edge_aa",
    "scope_effects",
    "lightshafts",
    "ssao",
    "motion_blur",
];

/// What a family's draw with these switches of its pixel shader can look like.
/// `still`: the mesh is part of the map.
fn passes(family: &str, on: &dyn Fn(&str) -> bool, still: bool) -> Vec<Pass> {
    let all = |surfaces: &[(&'static [u32], u32)], states: &[BlendTarget]| -> Vec<Pass> {
        surfaces
            .iter()
            .flat_map(|&(c, d)| states.iter().map(move |s| (c, d, s.clone())))
            .collect()
    };
    let scene = [(BOTH, DEPTH), (ONE, DEPTH)];
    // Whatever is drawn in a mirror has no second target.
    let mirror = on("GLT_MIRROR") || on("FOG_CAM_MIRROR");
    let surfaces: &[_] = if mirror { &scene[1..] } else { &scene };
    let opaque = |mask| state(OPAQUE, OPAQUE, mask);
    if on("COMMON_RENDERBLOCK_SM") {
        return all(&[(NONE, SHADOW)], &[opaque(0)]);
    }
    if on("COMMON_RENDERBLOCK_DEPTH") {
        return all(&[(NORMALS, DEPTH)], &[opaque(7)]);
    }
    let dudv = [(NORMALS, DEPTH), (ONE, DEPTH)];
    match family {
        "glt" => {
            if on("GLT_FINAL_COMBINER_GLASS") {
                all(&scene[1..], &[state(SECOND_COLOR, OPAQUE, 15)])
            } else if on("GLT_BLEND_ADD") {
                all(surfaces, &[state(ADD, OPAQUE, 15)])
            } else if on("GLT_ALPHA_BLEND") && on("COMMON_ALPHA_KILL") {
                all(surfaces, &[state(ADD_NO_ALPHA, OPAQUE, 15)])
            } else if on("GLT_ALPHA_BLEND") {
                let states = [BLEND, ADD_NO_ALPHA].map(|rgb| state(rgb, OPAQUE, 15));
                all(surfaces, &states)
            } else if still && !mirror {
                all(&scene[..1], &[opaque(15)])
            } else {
                all(surfaces, &[opaque(15)])
            }
        }
        "sfx" => {
            if on("COMMON_RENDERBLOCK_DUDV") {
                all(&dudv, &[state(BLEND, BLACK, 15)])
            } else if on("SFX_PARTICLE_BUF") {
                let surfaces = [&[(PARTICLES, DEPTH)], surfaces].concat();
                all(&surfaces, &[state(PREMULTIPLIED, PREMULTIPLIED, 15)])
            } else if on("SFX_BLEND_ADD_NO_ALPHA") {
                all(surfaces, &[state(ADD_NO_ALPHA, KEEP, 15)])
            } else {
                all(surfaces, &[state(BLEND, KEEP, 15)])
            }
        }
        "zfill" => all(&[(NORMALS, DEPTH), (NONE, DEPTH)], &[opaque(15)]),
        "tree" | "grass" | "water" => all(&scene, &[opaque(7)]),
        "distort" => {
            let states = [
                state(BLEND, BLACK, 15),
                state(BLEND, OPAQUE, 15),
                state(OPAQUE, BLACK, 15),
                opaque(15),
            ];
            all(&dudv, &states)
        }
        "hologram" => {
            // The step before it, for depth alone, keeps the blending.
            let states = [0, 15].map(|mask| {
                [
                    state(BLEND, KEEP, mask),
                    state(ADD_NO_ALPHA, ADD_NO_ALPHA, mask),
                ]
            });
            let states = states.concat();
            all(&scene, &states)
        }
        "item_burnout" if on("BURNOUT_TYPE_ADD") => all(&scene, &[state(ADD_NO_ALPHA, ADD, 15)]),
        "item_burnout" => all(&scene, &[state(PREMULTIPLIED, KEEP, 15)]),
        "item_highlight" if on("USE_SOLID_MODE") => all(&scene, &[state(ADD_NO_ALPHA, OPAQUE, 15)]),
        "item_highlight" => all(&scene, &[opaque(15)]),
        "rain" if on("COMMON_RENDERBLOCK_DUDV") => all(&dudv, &[state(BLEND, BLACK, 15)]),
        "rain" => all(&scene, &[state(BLEND, BLACK, 15)]),
        "decal" => {
            let (rgb, alpha) = if on("DECAL_ALPHA_BLEND") {
                (BLEND, KEEP)
            } else if on("DECAL_BLEND_ADD") {
                (ADD, KEEP)
            } else if on("DECAL_BLEND_MULTIPLY") {
                (MULTIPLY, KEEP)
            } else {
                (OPAQUE, BLACK)
            };
            all(&scene[1..], &[state(rgb, alpha, 7)])
        }
        "trail" => {
            let mut found = all(
                &scene,
                &[
                    state(BLEND, KEEP, 15),
                    state(ADD_NO_ALPHA, KEEP, 15),
                    state(PREMULTIPLIED, PREMULTIPLIED, 15),
                ],
            );
            let buffer = state(PREMULTIPLIED, PREMULTIPLIED, 15);
            found.extend(all(&[(PARTICLES, DEPTH)], &[buffer]));
            found.extend(all(&dudv, &[state(BLEND, BLACK, 15)]));
            found
        }
        "sparks" if on("SPARKS_BLEND_ADD_NO_ALPHA") => {
            all(&scene, &[state(ADD_NO_ALPHA, ADD_NO_ALPHA, 15)])
        }
        "sparks" => all(&scene, &[state(BLEND, KEEP, 15), state(OPAQUE, KEEP, 15)]),
        "particles" => {
            if on("PASS_COMPRESS_FP16") || on("PASS_DETECT_EDGES") {
                all(&[(NORMALS, 0)], &[opaque(15)])
            } else if on("PASS_PARTICLE_DISTORTION") {
                all(&dudv, &[state(PREMULTIPLIED, BLACK, 15)])
            } else if on("PASS_PARTICLE_AKILL")
                || on("PASS_PARTICLE_GEOM") && !on("PASS_PARTICLE_GEOM_TRANSP")
            {
                all(&scene, &[opaque(7), opaque(15)])
            } else {
                let states = [7, 15].map(|mask| state(PREMULTIPLIED, PREMULTIPLIED, mask));
                all(&[(PARTICLES, DEPTH), scene[0], scene[1]], &states)
            }
        }
        "fog" => {
            if on("FOG_PASS_H3_FOG") || on("FOG_PASS_PORTAL") {
                return all(&[(ONE, DEPTH), (ONE, 0)], &[state(SECOND_COLOR, OPAQUE, 7)]);
            }
            let blends = ["DISTANT_FOG", "VOLUME_MASK", "VOLUME_INSIDE_MASK"];
            let rgb = match blends.iter().any(|p| on(&format!("FOG_PASS_{p}"))) {
                true => BLEND,
                false => OPAQUE,
            };
            all(&[scene[0], scene[1], (ONE, 0)], &[state(rgb, OPAQUE, 7)])
        }
        "flares" => all(
            &[scene[0], scene[1], (LAST, 0)],
            &[state(ADD_NO_ALPHA, OPAQUE, 7)],
        ),
        "caustics" => all(&scene, &[state(MULTIPLY, KEEP, 15)]),
        // One channel for each lamp.
        "sm_mask" => all(&[(NORMALS, DEPTH)], &[1, 2, 4, 8].map(opaque)),
        "visibility" => all(&[(&[41], 0)], &[opaque(15)]),
        "radial_blur" => {
            let rgb = match on("RADIAL_BLUR_BLEND") {
                true => BLEND,
                false => OPAQUE,
            };
            all(&[(ONE, 0), (LAST, 0)], &[state(rgb, OPAQUE, 7)])
        }
        "hdr" => {
            let rgb = match on("HDR_ADD_BLOOMS_BLEND") {
                true => ADD,
                false => OPAQUE,
            };
            let surfaces = [(PARTICLES, 0), (ONE, 0), (LAST, 0)];
            all(&surfaces, &[state(rgb, OPAQUE, 15)])
        }
        "dof" if on("DOF_PASS_MERGE") => all(
            &[(LAST, 0), (ONE, 0)],
            &[state(PREMULTIPLIED, KEEP, 15), opaque(15)],
        ),
        "dof" => all(&[(NORMALS, 0)], &[opaque(15)]),
        "lightshafts" => all(&[(ONE, 0), (LAST, 0)], &[opaque(7)]),
        "ssao" => all(&[(&[49], 0)], &[opaque(3)]),
        "motion_blur" => all(&[(NORMALS, 0), (ONE, 0), (LAST, 0)], &[opaque(15)]),
        "edge_aa" => all(&[(NORMALS, 0)], &[opaque(15)]),
        "scope_effects" => {
            let (rgb, alpha) = if on("SCOPE_HALO_DAMAGE_APPLY") {
                (PREMULTIPLIED, KEEP)
            } else if on("SCOPE_FILM_GRAIN") || on("SCOPE_DISTORT_BLUR") {
                (BLEND, KEEP)
            } else if on("SCOPE_STRIPES") {
                (MULTIPLY, KEEP)
            } else {
                (OPAQUE, OPAQUE)
            };
            all(&[(NORMALS, 0), (LAST, 0)], &[state(rgb, alpha, 15)])
        }
        _ => vec![],
    }
}

/// Two shaders that agree on the shared switches can still never meet: an
/// effect reads the mesh's normals only for its Fresnel edge.
fn meet(family: &str, vs: &Keys, ps: &Keys) -> bool {
    family != "sfx"
        || ps.contains("COMMON_RENDERBLOCK_DUDV")
        || vs.contains("_NORM_IN_VERT4")
            == (ps.contains("SFX_SOFT_FRESNEL") || ps.contains("SFX_EDGE_FRESNEL"))
}

/// Draws with a vertex shader alone.
fn depth_only(family: &str) -> Vec<Pass> {
    let nothing = || state(OPAQUE, OPAQUE, 0);
    match family {
        "zfill" => vec![
            (NORMALS, DEPTH, nothing()),
            (NONE, DEPTH, nothing()),
            (NONE, SHADOW, nothing()),
        ],
        "water" => vec![(NORMALS, DEPTH, nothing())],
        _ => vec![],
    }
}

/// Tangents, colors, whether texture places are packed, and for each of those
/// whether it is four numbers instead of two.
type Load = (u32, u32, bool, Vec<bool>);

/// A kind of mesh: how many of each it has and how they are packed.
struct Mesh {
    packed_position: bool,
    weights: bool,
    bones: bool,
    packed_uv: bool,
    tangents: u32,
    colors: u32,
    /// Four numbers instead of two.
    uv: Vec<bool>,
}

impl Mesh {
    /// None if the switches name no whole mesh. Unpacked tangents and normals
    /// of their own are test shapes; no draw has ever had one.
    fn new(on: &Keys) -> Option<Self> {
        let count = |name: &str| {
            (0..6)
                .filter(|i| on.contains(&*format!("_{name}{i}")))
                .count()
        };
        // A light map in a texture has a tangent of its own, so there is one for
        // each texture place. The shaders count to four, the mesh does not.
        let fifth = on.contains("_TEX4") && on.contains("GLT_LM_SOURCE_TEX");
        let whole = on.contains("_COMPRESSED_TANG") && on.contains("_TANG0");
        (whole && !on.contains("_NORM")).then(|| Self {
            packed_position: on.contains("_COMPRESSED_VERT"),

            weights: on.contains("_WEIGHT4"),
            bones: on.contains("_INDEX"),
            packed_uv: on.contains("_COMPRESSED_TEX_0"),
            tangents: count("TANG") as u32 + u32::from(fifth),
            colors: count("COL") as u32,
            uv: (0..count("TEX"))
                .map(|i| on.contains(&*format!("_TEX{i}_4D")))
                .collect(),
        })
    }

    /// The mesh with this load that a shader with these switches is for.
    fn with(on: &Keys, (tangents, colors, packed_uv, uv): &Load) -> Option<Self> {
        let fits = !on.contains("_NORM")
            && (!on.contains("_TEX0") || *packed_uv == on.contains("_COMPRESSED_TEX_0"))
            && (!on.contains("_TANG0") || on.contains("_COMPRESSED_TANG"));
        fits.then(|| Self {
            packed_position: on.contains("_COMPRESSED_VERT"),
            weights: on.contains("_WEIGHT4"),
            bones: on.contains("_INDEX"),
            packed_uv: *packed_uv,
            tangents: *tangents,
            colors: *colors,
            uv: uv.clone(),
        })
    }

    fn streams(&self) -> Vec<InputElement> {
        let element = |semantic: &str, index, format, slot, offset| InputElement {
            semantic: semantic.into(),
            index,
            format,
            slot,
            offset,
            per_instance: false,
            step_rate: 0,
        };
        let position = if self.packed_position { 14 } else { 2 };
        let mut all = vec![element("POSITION", 0, position, 0, 0)];
        let mut slot = 1;
        if self.weights {
            all.push(element("BLENDWEIGHT", 0, 28, 0, 8));
            all.push(element("BLENDINDICES", 0, 30, 0, 12));
        } else if self.bones {
            all.push(element("BLENDINDICES", 0, 30, 1, 0));
            slot = 2;
        }
        let mut at = 0;
        for (name, count) in [("TANGENT", self.tangents), ("COLOR", self.colors)] {
            for i in 0..count {
                all.push(element(name, i, 28, slot, at));
                at += 4;
            }
        }
        for (i, &four) in (0..).zip(&self.uv) {
            let (format, bytes) = match (self.packed_uv, four) {
                (true, false) => (37, 4),
                (true, true) => (13, 8),
                (false, false) => (16, 8),
                (false, true) => (2, 16),
            };
            all.push(element("TEXCOORD", i, format, slot, at));
            at += bytes;
        }
        all
    }
}

/// What the shader reads of a stream, as the host makes it. None if something
/// is missing or is a whole number on one side only.
fn read_by(vs: &Dxbc, streams: &[InputElement]) -> Option<Vec<InputElement>> {
    let wanted: Vec<_> = vs.inputs.iter().filter(|p| p.system_value == 0).collect();
    let mut found = vec![];
    for e in streams {
        let kind = match e.format {
            3 | 7 | 12 | 17 | 30 | 36 | 42 => 1,
            4 | 8 | 14 | 18 | 32 | 38 | 43 => 2,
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

struct Shader<'a> {
    id: ShaderId,
    on: Keys<'a>,
}

/// The vertex and pixel shaders of a family, without the debug ones.
fn shaders(family: &Family) -> Res<[Vec<Shader<'_>>; 2]> {
    let mut all = [vec![], vec![]];
    for (key, &id) in &family.choices {
        let bytes = (0..key.len())
            .step_by(2)
            .map(|i| {
                key.get(i..i + 2)
                    .and_then(|b| usize::from_str_radix(b, 16).ok())
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("bad permutation key")?;
        let (&stage, names) = bytes.split_first().ok_or("empty permutation key")?;
        let on = names
            .iter()
            .map(|n| Some(family.defines.get(n.checked_sub(1)?)?.as_str()))
            .collect::<Option<Keys>>()
            .ok_or("unknown switch")?;
        // 5 and 6 are hull and domain shaders (`lit.rs`).
        if let (1 | 2, false) = (stage, on.contains("_DEBUG")) {
            all[stage - 1].push(Shader { id, on });
        }
    }
    Ok(all)
}

/// A variant that the shader cache lacks and the engine compiles from its
/// source. `compile_texts.zsh` has made them ahead of play.
#[derive(Deserialize)]
struct Ask {
    entry: String,
    profile: String,
    macros: Vec<String>,
}

fn asked(texts: &Path) -> Res<Vec<(Ask, Vec<u8>)>> {
    let mut all = vec![];
    for dir in live::folders(texts)? {
        let ask = serde_json::from_slice(&read(&dir.join("ask.json"))?);
        all.push((
            ask.map_err(|e| e.to_string())?,
            read(&dir.join("code.dxbc"))?,
        ));
    }
    Ok(all)
}

fn short(name: &str) -> &str {
    let name = name.strip_prefix("common_").unwrap_or(name);
    name.strip_prefix("pc_sm50_").unwrap_or(name)
}

fn describe(
    vs: ShaderId,
    ps: Option<ShaderId>,
    layout: &[InputElement],
    pass: &Pass,
) -> PipelineDesc {
    live::render(vs, ps, layout, &pass.2, (pass.0, pass.1))
}

pub struct Rules {
    pub list: BTreeMap<PipelineDesc, String>,
    pub shaders: Blobs,
    /// Shaders by family, to know which draws the rules must give.
    families: BTreeMap<ShaderId, BTreeSet<String>>,
}

impl Rules {
    /// A recorded draw of a family with rules that they do not give means that
    /// a rule is wrong. Play would stop on the next one like it.
    fn covers(&self, desc: &PipelineDesc) -> Res<bool> {
        if self.list.contains_key(desc) {
            return Ok(true);
        }
        let PipelineDesc::Render(r) = desc else {
            return Ok(false);
        };
        let none = BTreeSet::new();
        let of = |id: &ShaderId| self.families.get(id).unwrap_or(&none);
        let mut names: BTreeSet<_> = of(&r.vs).iter().collect();
        if let Some(ps) = &r.ps {
            names.retain(|n| of(ps).contains(*n));
        }
        let ruled = |n: &str| MESHES.contains(&n) || OWN_STREAMS.contains(&n);
        if !names.is_empty() && names.iter().all(|n| ruled(n)) {
            return Err(format!(
                "no Anniversary rule gives this recorded draw of {names:?}: {desc:?}"
            ));
        }
        Ok(false)
    }
}

pub fn build(
    out: &Path,
    texts: &Path,
    families: &BTreeMap<String, Family>,
    seen: &BTreeMap<PipelineDesc, String>,
) -> Res<Rules> {
    let mut rules = Rules {
        list: BTreeMap::new(),
        shaders: Blobs::new(),
        families: BTreeMap::new(),
    };
    for (name, f) in families {
        for id in f.choices.values() {
            let names = rules.families.entry(*id).or_default();
            names.insert(short(name).to_owned());
        }
    }
    let pack = read(&out.join("shaders.pack"))?;
    let mut code = BTreeMap::new();
    let mut r = hn_shaders::bytes::Reader::new(&pack);
    while r.end().is_err() {
        let d = r.bytes()?;
        let id = ShaderId(d.get(4..20).ok_or("short DXBC")?.try_into().unwrap());
        code.insert(id, d);
    }

    let asked = asked(texts)?;
    for (ask, blob) in &asked {
        let id = Dxbc::parse(blob)?.id;
        code.insert(id, blob);
        let names = rules.families.entry(id).or_default();
        names.insert(ask.entry.clone());
    }

    // What meshes carry, whatever moves them.
    let mut loads = BTreeSet::new();
    let mut odd = 0;
    for (name, f) in families.iter().filter(|(n, _)| short(n) == "glt") {
        for s in &shaders(f).map_err(|e| format!("{name}: {e}"))?[0] {
            match Mesh::new(&s.on) {
                Some(m) => _ = loads.insert((m.tangents, m.colors, m.packed_uv, m.uv)),
                None => odd += 1,
            }
        }
    }
    println!(
        "{} different loads of a mesh; {odd} glt shaders for test shapes left out",
        loads.len()
    );
    let nothing = BTreeSet::new();
    // Effects are on simple ones, met with one or two tangents and up to one color.
    let simple: BTreeSet<_> = [(1, 0), (1, 1), (2, 0), (2, 1)]
        .into_iter()
        .map(|(tangents, colors)| (tangents, colors, true, vec![false]))
        .collect();

    for (name, f) in families {
        let family = short(name);
        let meshed = MESHES.contains(&family);
        if !meshed && !OWN_STREAMS.contains(&family) {
            continue;
        }
        let [mut vertex, mut pixel] = shaders(f)?;
        for (ask, blob) in asked.iter().filter(|(a, _)| a.entry == family) {
            let made = Shader {
                id: Dxbc::parse(blob)?.id,
                on: ask.macros.iter().map(String::as_str).collect(),
            };
            match ask.profile.as_str() {
                "vs_5_0" => vertex.push(made),
                "ps_5_0" => pixel.push(made),
                other => return Err(format!("{family}: {other}")),
            }
        }
        let known = |all: &[Shader<'_>]| -> BTreeSet<String> {
            all.iter()
                .flat_map(|s| s.on.iter().map(|d| (*d).to_owned()))
                .collect()
        };
        let both: BTreeSet<String> = known(&vertex)
            .intersection(&known(&pixel))
            .cloned()
            .collect();
        let shared = |s: &Shader| -> Vec<String> {
            let on = s.on.iter().filter(|d| both.contains(**d));
            on.map(|d| (*d).to_owned()).collect()
        };
        let templates: BTreeSet<_> = seen
            .keys()
            .filter_map(|d| match d {
                PipelineDesc::Render(r)
                    if rules
                        .families
                        .get(&r.vs)
                        .is_some_and(|n| n.contains(family)) =>
                {
                    Some(r.input_layout.clone())
                }
                _ => None,
            })
            .collect();
        let parse = |id: &ShaderId| -> Res<Dxbc> {
            Dxbc::parse(code.get(id).ok_or_else(|| format!("no code for {id}"))?)
        };

        let mut partners = BTreeMap::<Vec<String>, Vec<_>>::new();
        let before = rules.list.len();
        let mut unused = 0;
        for s in &vertex {
            let vs = parse(&s.id)?;
            let mut forms = BTreeSet::new();
            let engine = ["PROJ_SPACE", "SCREEN_SPACE", "USE_SHAPES", "USE_SKIN_QUAT"];
            let engine = engine
                .iter()
                .any(|d| s.on.contains(&*format!("COMMON_VP_{d}")));
            if meshed && engine {
                unused += 1;
                continue;
            }
            if family == "glt" {
                // It reads the whole mesh, so there is only the one it names.
                let mesh = Mesh::new(&s.on).map(|m| m.streams());
                forms.extend(mesh.and_then(|m| read_by(&vs, &m)));
            } else if meshed || family == "water" {
                let loads = match family {
                    "sfx" => &simple,
                    // They name the normals that every mesh has.
                    "zfill" | "item_burnout" | "hologram" if !s.on.contains("_NORM_IN_VERT4") => {
                        &nothing
                    }
                    _ => &loads,
                };
                let fitting = loads.iter().filter_map(|l| Mesh::with(&s.on, l));
                forms.extend(fitting.filter_map(|m| read_by(&vs, &m.streams())));
            }
            if family == "zfill" {
                // Shapes of the engine's own.
                forms.extend(templates.iter().filter_map(|t| {
                    let plain = t.iter().any(|e| e.semantic == "POSITION" && e.format == 6);
                    plain.then(|| read_by(&vs, t)).flatten()
                }));
            }
            if !meshed {
                forms.extend(templates.iter().filter_map(|t| read_by(&vs, t)));
            }
            if forms.is_empty() {
                unused += 1;
                continue;
            }
            for layout in &forms {
                for pass in depth_only(family) {
                    let n = rules.list.len();
                    let desc = describe(s.id, None, layout, &pass);
                    rules
                        .list
                        .entry(desc)
                        .or_insert_with(|| format!("anniversary/{family}/{n}"));
                }
            }
            let still = s.on.contains("COMMON_VP_WORLD_SPACE");
            partners
                .entry(shared(s))
                .or_default()
                .push((vs, forms, still, &s.on));
        }
        for s in &pixel {
            let Some(vertex) = partners.get(&shared(s)) else {
                continue;
            };
            let ps = parse(&s.id)?;
            for still in [false, true] {
                let passes = passes(family, &|d| s.on.contains(d), still);
                for (vs, forms, ..) in vertex
                    .iter()
                    .filter(|v| v.2 == still && meet(family, v.3, &s.on))
                {
                    if !ps.reads_unwritten(vs).is_empty() {
                        return Err(format!("{family}: {} does not fit {}", ps.id, vs.id));
                    }
                    for (layout, pass) in forms
                        .iter()
                        .flat_map(|f| passes.iter().map(move |p| (f, p)))
                    {
                        let n = rules.list.len();
                        let desc = describe(vs.id, Some(ps.id), layout, pass);
                        rules
                            .list
                            .entry(desc)
                            .or_insert_with(|| format!("anniversary/{family}/{n}"));
                    }
                }
            }
        }
        println!(
            "  {family}: {} pipelines; {unused} vertex shaders fit no mesh",
            rules.list.len() - before
        );
    }
    for desc in rules.list.keys() {
        let PipelineDesc::Render(r) = desc else {
            return Err("render required".into());
        };
        hn_shaders::state::check(r)?;
        for id in [Some(r.vs), r.ps].into_iter().flatten() {
            if !rules.shaders.contains_key(&id) {
                add(&mut rules.shaders, code[&id])?;
            }
        }
    }
    let mut given = 0;
    let mut total = 0;
    let mut wrong = vec![];
    for desc in seen.keys() {
        let PipelineDesc::Render(r) = desc else {
            continue;
        };
        if rules.families.contains_key(&r.vs) {
            total += 1;
            match rules.covers(desc) {
                Ok(yes) => given += usize::from(yes),
                Err(e) => wrong.push(e),
            }
        }
    }
    println!("{given} of {total} recorded Anniversary draws follow from the rules");
    if !wrong.is_empty() {
        return Err(format!("{} wrong\n{}", wrong.len(), wrong.join("\n")));
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESH: [&str; 7] = [
        "_VERT",
        "_COMPRESSED_VERT",
        "_NORM_IN_VERT4",
        "_TANG0",
        "_COMPRESSED_TANG",
        "_TEX0",
        "_COMPRESSED_TEX_0",
    ];

    fn places(m: &Mesh) -> Vec<(String, u32, u32, u32)> {
        let streams = m.streams().into_iter();
        streams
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

    fn mesh(more: &[&'static str]) -> Mesh {
        Mesh::new(&MESH.iter().chain(more).copied().collect()).unwrap()
    }

    #[test]
    fn meshes_keep_the_engines_order() {
        let all = places(&mesh(&["_INDEX", "_TANG1", "_COL0", "_TEX1"]));
        let all: Vec<_> = all
            .iter()
            .map(|(n, f, s, o)| (n.as_str(), *f, *s, *o))
            .collect();
        assert_eq!(
            all,
            [
                ("POSITION0", 14, 0, 0),
                ("BLENDINDICES0", 30, 1, 0),
                ("TANGENT0", 28, 2, 0),
                ("TANGENT1", 28, 2, 4),
                ("COLOR0", 28, 2, 8),
                ("TEXCOORD0", 37, 2, 12),
                ("TEXCOORD1", 37, 2, 16),
            ]
        );
        // With weights the bones are beside the position.
        let skin = places(&mesh(&["_INDEX", "_WEIGHT4"]));
        assert_eq!(skin[2], ("BLENDINDICES0".into(), 30, 0, 12));
        assert_eq!(skin[3].2, 1);
    }

    #[test]
    fn a_fifth_tangent_comes_with_a_light_map_in_a_texture() {
        let more = [
            "_TANG1", "_TANG2", "_TANG3", "_COL0", "_TEX1", "_TEX2", "_TEX3", "_TEX4",
        ];
        let ends = |light| {
            let all = places(&mesh(&[&more[..], &[light]].concat()));
            let color = all.iter().find(|e| e.0 == "COLOR0").unwrap().3;
            (color, all.last().unwrap().3)
        };
        // As recorded on Outskirts and Regret.
        assert_eq!(ends("GLT_LM_SOURCE_TEX"), (20, 40));
        assert_eq!(ends("GLT_LM_SOURCE_VERTEX"), (16, 36));
    }

    #[test]
    fn test_shapes_are_no_meshes() {
        assert!(Mesh::new(&["_VERT", "_TANG0", "_TEX0"].into()).is_none());
        let normals = MESH.iter().chain(&["_NORM"]).copied().collect();
        assert!(Mesh::new(&normals).is_none());
    }

    #[test]
    fn unread_streams_leave_their_room() {
        let input = |semantic: &str, component| hn_shaders::dxbc::Param {
            semantic: semantic.into(),
            index: 0,
            system_value: 0,
            component,
            register: 0,
            mask: 15,
            used: 15,
        };
        let mut vs = Dxbc {
            id: ShaderId([0; 16]),
            stage: Stage::Vertex,
            version: 0,
            inputs: vec![input("POSITION", 2), input("TEXCOORD", 3)],
            outputs: vec![],
            chunks: vec![],
        };
        let streams = mesh(&["_TANG1", "_COL0"]).streams();
        let read = read_by(&vs, &streams).unwrap();
        assert_eq!((read.len(), read[1].slot, read[1].offset), (2, 1, 12));
        // A shader for unpacked places, and one that wants what is not there.
        vs.inputs[0].component = 3;
        assert!(read_by(&vs, &streams).is_none());
        vs.inputs[0] = input("COLOR1", 3);
        assert!(read_by(&vs, &streams).is_none());
    }

    fn with(family: &str, on: &[&str], still: bool) -> Vec<Pass> {
        passes(family, &|d| on.contains(&d), still)
    }

    #[test]
    fn materials_blend_as_their_script_says() {
        // Part of the map: always with the second target. Moving: both ways.
        assert_eq!(
            with("glt", &[], true),
            [(BOTH, DEPTH, state(OPAQUE, OPAQUE, 15))]
        );
        assert_eq!(with("glt", &[], false).len(), 2);
        let mirror = with("glt", &["GLT_MIRROR"], true);
        assert_eq!(mirror, [(ONE, DEPTH, state(OPAQUE, OPAQUE, 15))]);
        let glass = with(
            "glt",
            &["GLT_ALPHA_BLEND", "GLT_FINAL_COMBINER_GLASS"],
            true,
        );
        assert_eq!(glass, [(ONE, DEPTH, state(SECOND_COLOR, OPAQUE, 15))]);
        let add = with("glt", &["GLT_ALPHA_BLEND", "GLT_BLEND_ADD"], true);
        assert!(add.iter().all(|p| (p.2.src, p.2.dst) == (5, 2)));
        let smoke = with(
            "sfx",
            &["SFX_PARTICLE_BUF", "SFX_BLEND_ADD_NO_ALPHA"],
            false,
        );
        assert!(smoke.iter().any(|p| p.0 == PARTICLES));
        assert!(smoke.iter().all(|p| (p.2.dst, p.2.dst_alpha) == (6, 6)));
        assert!(with("base", &[], false).is_empty());
    }

    #[test]
    fn two_colors_never_blend_into_two_targets() {
        for family in MESHES.iter().chain(&OWN_STREAMS) {
            for on in ["GLT_FINAL_COMBINER_GLASS", "FOG_PASS_H3_FOG", "none"] {
                for (targets, _, s) in with(family, &[on], false) {
                    assert!(s.dst != 16 || targets.len() == 1);
                }
            }
        }
    }

    #[test]
    fn effects_read_normals_only_for_the_edge() {
        let (plain, normals) = (Keys::new(), Keys::from(["_NORM_IN_VERT4"]));
        let edge = Keys::from(["SFX_EDGE_FRESNEL"]);
        assert!(meet("sfx", &plain, &plain) && meet("sfx", &normals, &edge));
        assert!(!meet("sfx", &normals, &plain) && !meet("sfx", &plain, &edge));
        assert!(meet("glt", &normals, &plain));
    }

    #[test]
    fn debug_shaders_are_left_out() {
        let id = |n| ShaderId([n; 16]);
        let family = Family {
            defines: vec!["_VERT".into(), "_DEBUG".into()],
            choices: [("0101", 1), ("0201", 2), ("020102", 3), ("05", 5)]
                .map(|(k, n)| (k.to_owned(), id(n)))
                .into(),
        };
        let [vertex, pixel] = shaders(&family).unwrap();
        assert_eq!((vertex.len(), pixel.len(), pixel[0].id), (1, 1, id(2)));
    }

    #[test]
    fn a_draw_against_the_rules_stops_the_build() {
        let (vs, ps) = (ShaderId([1; 16]), ShaderId([2; 16]));
        let rules = |family: &str| Rules {
            list: BTreeMap::new(),
            shaders: Blobs::new(),
            families: [vs, ps].map(|s| (s, [family.to_owned()].into())).into(),
        };
        let pass = (ONE, DEPTH, state(ADD, OPAQUE, 15));
        let draw = describe(vs, Some(ps), &[], &pass);
        assert!(rules("glt").covers(&draw).is_err());
        assert_eq!(rules("fill").covers(&draw), Ok(false));
        let mut good = rules("glt");
        good.list.insert(draw.clone(), String::new());
        assert_eq!(good.covers(&draw), Ok(true));
    }
}

//! The classic pipelines that play asks for, by rule instead of by recording.
//!
//! The shader pairs, blend factors and write masks come from the pass tags of
//! all 43 maps, the stream formats from the DLL. What no file says was read
//! off 658 recorded classic draws and holds for each of them:
//!   - streams: position, texture, tangent frame and extras each have a slot
//!     of their own, and the DLL leaves the slot of an absent stream empty;
//!   - alpha: a blending draw has one of two alpha equations of the engine's
//!     own, never the color factors again;
//!   - surface: RGBA8 with depth, a second one for shaders that write two
//!     colors, and the few passes in `surfaces`.
//!
//! `draw.rs` keeps the older list, which is sealed: it guessed these three.
use super::{
    draw::{blend, block, streams},
    v13::{names, slice, tags, word},
    *,
};
use hn_shaders::{
    bytes::{Reader, Writer},
    state::{self, canonical, check, elements},
};

/// The MDB file behind one archive fills up beyond this (docs/tried.md).
const LIMIT: usize = 10_000;
/// Source, destination and operation for alpha.
const ALPHA: [[u32; 3]; 2] = [[2, 1, 1], [8, 2, 1]];
const RGBA8: u32 = 28;
const DEPTH: u32 = 20;
/// The quad of shared.map and its stream. It and the DLL's own for text draw
/// every `hud` pass too, whichever vertex shader its tag names.
const QUAD: (&str, usize) = ("0d5602c8e479b6d202824623611ca88e", 36);

/// A draw of the DLL's own that no recording holds: its pixel shader, the vertex shader and streams of its neighbours
/// in the same table of the DLL, its targets, and whether it can blend.
type Written = (
    &'static str,
    &'static str,
    &'static [(&'static str, u32, u32)],
    &'static [&'static [u32]],
    bool,
);
const GLOWS: (&str, &[(&str, u32, u32)]) = (
    "5b2419a4",
    &[("POSITION", 2, 0), ("TEXCOORD", 6, 16), ("COLOR", 87, 28)],
);
const WRITTEN: [Written; 4] = [
    // One scene of a film into the next, at the end of films in five missions (970620, from 9521a7).
    ("4d362614", GLOWS.0, GLOWS.1, &[&[28], &[87]], true),
    // The wider form of the glow (971459).
    ("2b660079", GLOWS.0, GLOWS.1, &[&[28]], false),
    // A shape with four corners on the engine's own screens (97d970, 97d830).
    (
        "1543fa03",
        "994c1550",
        &[("POSITION", 2, 0), ("TEXCOORD", 16, 16), ("COLOR", 87, 24)],
        &[&[28]],
        true,
    ),
    // One flat color (96a3a3).
    (
        "49e5a5ce",
        "6d84ffb1",
        &[("POSITION", 6, 0), ("TEXCOORD", 37, 12)],
        &[&[28]],
        true,
    ),
];
/// The DLL's pixel shaders that nothing can draw with, and why. Any other has to be in a pipeline.
const NEVER_BOUND: [(&str, &str); 9] = [
    (
        "28c060ec",
        "patchy fog: 7e2a6d and 7e2b42 always ask for one of the two others",
    ),
    (
        "3a73edec",
        "patchy fog: 7e2a6d and 7e2b42 always ask for one of the two others",
    ),
    (
        "3c56df6e",
        "patchy fog: 7e2a6d and 7e2b42 always ask for one of the two others",
    ),
    (
        "bd38c9f4",
        "letters: every caller asks for the second or third way",
    ),
    (
        "ffe4dd8d",
        "letters: every caller asks for the second or third way",
    ),
    (
        "90110dd2",
        "flat colors: only entries 1 to 3 of the table are asked for",
    ),
    (
        "6f831073",
        "flat colors: only entries 1 to 3 of the table are asked for",
    ),
    ("3cc08347", "glow: made at the start, bound nowhere"),
    ("9e817778", "tint: made at the start, bound nowhere"),
];
/// Pixel shaders in this DLL.
const PIXELS: usize = 49;
/// Pipelines of the first list (`draw.rs`).
const FIRST: usize = 13_030;

type Surface = (&'static [u32], u32);

fn surfaces(pass: &str, colors: usize) -> &'static [Surface] {
    const FRAME: Surface = (&[RGBA8], DEPTH);
    const SCREEN: Surface = (&[RGBA8], 0);
    if pass.starts_with("shadow\\shadow_generate") {
        // One implementation draws the mask, the other the depth as a number.
        return &[SCREEN, (&[41], DEPTH)];
    }
    if colors == 2 {
        return &[FRAME, (&[RGBA8, 87], DEPTH)];
    }
    // The sky is also drawn into a picture without depth.
    let flat = ["hud\\", "effects\\", "dynamic_light_gels\\"];
    if pass.contains("\\sky_") || flat.iter().any(|p| pass.starts_with(p)) {
        return &[FRAME, SCREEN];
    }
    &[FRAME]
}

/// The DLL's stream that is a whole vertex: place, normal, tangent, binormal, texture place.
const WHOLE: usize = 49;

/// Which DLL stream sits in each slot, for a vertex shader with these inputs.
/// Stream 0 is the empty one.
fn slots(has: &dyn Fn(&str) -> bool) -> Vec<Vec<usize>> {
    if has("BINORMAL1") {
        return vec![vec![41]];
    }
    if has("COLOR0") && !has("NORMAL0") || has("TEXCOORD2") || !has("POSITION0") {
        return [35, 36, 38, 40, 43, 48, 51, 53]
            .into_iter()
            .chain(61..=71)
            .map(|id| vec![id])
            .collect();
    }
    let mut world = vec![4, 23, 25];
    if has("TEXCOORD6") {
        if has("COLOR0") {
            world.extend([0, 46]);
        }
        world.push(56);
    } else {
        world.push(match () {
            () if has("TEXCOORD1") => 29,
            () if has("COLOR0") => 46,
            () => 0,
        });
        world.push(47);
    }
    let mut all = vec![world];
    // The colors of a surface are also met one place further on, with an empty stream before them.
    if has("COLOR0") && !has("TEXCOORD1") && !has("TEXCOORD6") {
        all.push(vec![4, 23, 25, 0, 46, 47]);
    }
    // Particle models, decorators and cloth keep a whole vertex in one stream. Cloth has any material: the flag that
    // players carry is an ordinary solid object otherwise. So every pass is listed with it.
    all.push(vec![WHOLE]);
    all
}

/// Why no draw can ask for a pipeline of the first list: that one guessed the stream beside the place.
///
/// For a surface the engine takes the numbers of the streams from the piece's own vertex buffers, one byte for each slot
/// (halo2.dll 9659a0, read at 965a21, handed to 97f990). In all 43 maps the buffer after a place (streams 1, 2 and 4) is
/// always the texture place, stream 23: 22,345 pieces with a second buffer, none with another one.
fn never(dll: &[u8]) -> Res<impl Fn(&PipelineDesc) -> Option<&'static str>> {
    let mut pairs = vec![];
    for place in [1, 2, 4] {
        pairs.push(streams(dll, &[place, 23])?);
    }
    Ok(move |desc: &PipelineDesc| {
        let PipelineDesc::Render(r) = desc else {
            // `LaunchSpec::lit_particle` of hn-h2, which only the test program boot_h1_h2 calls. The app's is `lit.rs`.
            return Some("the kernel for smoke that only a test program asks for");
        };
        let of = |slot| r.input_layout.iter().filter(move |e| e.slot == slot);
        let surface = of(0).count() > 0 && pairs.iter().any(|pair| of(0).all(|e| pair.contains(e)));
        let guessed = |e| !pairs.iter().any(|pair| pair.contains(e));
        (surface && of(1).any(guessed))
            .then_some("a stream beside the place that no piece has there")
    })
}

fn layouts(dll: &[u8], vs: &Dxbc) -> Res<Vec<Vec<InputElement>>> {
    let inputs: BTreeSet<String> = vs
        .inputs
        .iter()
        .map(|p| format!("{}{}", p.semantic, p.index))
        .collect();
    let has = |s: &str| inputs.contains(s);
    let mut found = vec![];
    for ids in slots(&has) {
        let mut layout = streams(dll, &ids)?;
        let all = layout.len();
        // The host leaves out what the shader does not read.
        layout.retain(|e| has(&format!("{}{}", e.semantic, e.index)));
        // A stream that is one whole vertex fits only as a whole, but for a
        // color that is not read. 41, 49 and 53 also carry more than is read.
        let color = usize::from(!has("COLOR0"));
        let whole =
            ids.len() > 1 || matches!(ids[0], 41 | WHOLE | 53) || all - layout.len() <= color;
        if layout.len() == inputs.len() && whole && !found.contains(&layout) {
            found.push(layout);
        }
    }
    Ok(found)
}

#[derive(Default)]
struct Live {
    shaders: Blobs,
    list: BTreeMap<PipelineDesc, String>,
    /// Color factors and operation of every blending pass.
    blends: BTreeSet<[u32; 3]>,
    passes: BTreeSet<String>,
    paired: BTreeSet<(ShaderId, Option<ShaderId>)>,
}

/// The first list named whole streams, also what the vertex shader does not read of them. The app asks without that.
fn as_asked(mut desc: PipelineDesc, shaders: &Blobs) -> Res<PipelineDesc> {
    if let PipelineDesc::Render(r) = &mut desc
        && !r.input_layout.is_empty()
    {
        let code = shaders.get(&r.vs);
        let code = code.ok_or_else(|| format!("no vertex shader {}", r.vs))?;
        state::as_asked(&mut r.input_layout, &Dxbc::parse(code)?)?;
    }
    Ok(desc)
}

fn equations(t: &BlendTarget) -> Vec<BlendTarget> {
    if !t.enable {
        return vec![t.clone()];
    }
    ALPHA
        .map(|[src_alpha, dst_alpha, op_alpha]| BlendTarget {
            src_alpha,
            dst_alpha,
            op_alpha,
            ..t.clone()
        })
        .to_vec()
}

pub fn render(
    vs: ShaderId,
    ps: Option<ShaderId>,
    layout: &[InputElement],
    first: &BlendTarget,
    (colors, depth): (&[u32], u32),
) -> PipelineDesc {
    canonical(&PipelineDesc::Render(Box::new(RenderDesc {
        vs,
        ps,
        hs: None,
        ds: None,
        input_layout: layout.to_vec(),
        topology: 4,
        rtv_formats: colors.to_vec(),
        dsv_format: depth,
        sample_count: 1,
        sample_mask: u32::MAX,
        depth_output: DepthOutput::Metal,
        blend: Blend {
            alpha_to_coverage: false,
            // So a second color has the write mask of the first.
            independent: false,
            targets: vec![first.clone()],
        },
    })))
}

impl Live {
    fn shader<'a>(&mut self, b: &'a [u8], at: usize, stage: Stage) -> Res<Dxbc<'a>> {
        let data = slice(b, draw::ptr(b, at + 4)?, word(b, at)?)?;
        let d = Dxbc::parse(data)?;
        if d.stage != stage {
            return Err("wrong pass stage".into());
        }
        add(&mut self.shaders, data)?;
        Ok(d)
    }

    /// Every pass of one map. `quads`: the engine's own vertex shaders.
    fn map(
        &mut self,
        dll: &[u8],
        b: &[u8],
        shared: &[u8],
        names: &[String],
        quads: &[(Dxbc, Vec<Vec<InputElement>>)],
    ) -> Res<()> {
        let index = word(b, 8)?;
        for i in 0..word(b, 24)? {
            let row = index + 16 * i;
            if slice(b, row, 4)? != b"saps" || word(b, row + 12)? == 0 {
                continue;
            }
            let pass = names
                .get(i)
                .filter(|n| !n.is_empty())
                .ok_or("a pass without a name")?;
            let pass = pass
                .strip_prefix("shaders\\shader_passes\\")
                .unwrap_or(pass);
            self.passes.insert(pass.to_owned());
            for pp in block(b, draw::ptr(b, row + 8)? + 28, 88)? {
                for imp in block(b, pp, 330)? {
                    let mut vertex: Vec<(Dxbc, Vec<Vec<InputElement>>)> = vec![];
                    let id = word(b, imp + 256)?;
                    if id != 0xffff_ffff {
                        let r = index + 16 * (id & 65535);
                        let data = if word(b, r + 12)? == 0 { shared } else { b };
                        if slice(data, r, 4)? != b"xtrv" || word(data, r + 4)? != id {
                            return Err(format!("bad vertex reference {id:#x}"));
                        }
                        for v in block(data, draw::ptr(data, r + 8)?, 24)? {
                            if word(data, v + 8)? == 0 {
                                continue;
                            }
                            let d = self.shader(data, v + 8, Stage::Vertex)?;
                            let forms = layouts(dll, &d)?;
                            if forms.is_empty() {
                                return Err(format!("{pass}: no streams for {}", d.id));
                            }
                            vertex.push((d, forms));
                        }
                    }
                    let factors = blend(b, pp + 16, imp)?;
                    if factors.enable {
                        self.blends.insert([factors.src, factors.dst, factors.op]);
                    }
                    let mut pixels = BTreeMap::new();
                    for ps in block(b, imp + 306, 56)? {
                        for k in [32, 40, 48] {
                            let d = self.shader(b, ps + k, Stage::Pixel)?;
                            pixels.insert(d.id, d);
                        }
                    }
                    for ps in pixels.values() {
                        let quads = quads.iter().filter(|_| pass.starts_with("hud\\"));
                        for (vs, forms) in vertex.iter().chain(quads) {
                            self.pair(pass, vs, ps, forms, &factors)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn pair(
        &mut self,
        pass: &str,
        vs: &Dxbc,
        ps: &Dxbc,
        forms: &[Vec<InputElement>],
        factors: &BlendTarget,
    ) -> Res<()> {
        if !ps.reads_unwritten(vs).is_empty() {
            return Err(format!("{pass}: mismatched shader registers"));
        }
        self.paired.insert((vs.id, Some(ps.id)));
        for layout in forms {
            for &surface in surfaces(pass, ps.outputs.len()) {
                for t in equations(factors) {
                    let desc = render(vs.id, Some(ps.id), layout, &t, surface);
                    let PipelineDesc::Render(r) = &desc else {
                        return Err("render required".into());
                    };
                    check(r)?;
                    elements(r, vs)?;
                    let n = self.list.len();
                    self.list
                        .entry(desc)
                        .or_insert_with(|| format!("{pass}/{n}"));
                }
            }
        }
        Ok(())
    }

    /// Particles, decals, text and screen effects pair shaders in code, not in
    /// a tag. So each pair must have been seen, but the state around it is the
    /// engine's own: any blend function, either alpha, with or without depth,
    /// and all of the color written or all but its alpha.
    fn effect(&mut self, seen: &RenderDesc) {
        let Some(first) = seen.blend.targets.first() else {
            return;
        };
        let mut factors = vec![first.clone()];
        if first.enable {
            factors.extend(self.blends.iter().map(|&[src, dst, op]| BlendTarget {
                src,
                dst,
                op,
                ..first.clone()
            }));
        }
        let mut masks = BTreeSet::from([first.write_mask]);
        if first.write_mask & 7 == 7 {
            masks.extend([7, 15]);
        }
        let states = factors.iter().flat_map(equations).flat_map(|t| {
            masks.iter().map(move |&write_mask| BlendTarget {
                write_mask,
                ..t.clone()
            })
        });
        for t in states {
            for depth in [0, DEPTH] {
                let desc = render(
                    seen.vs,
                    seen.ps,
                    &seen.input_layout,
                    &t,
                    (&seen.rtv_formats, depth),
                );
                let n = self.list.len();
                self.list
                    .entry(desc)
                    .or_insert_with(|| format!("effect/{n}"));
            }
        }
    }
}

/// The pixel shaders inside the DLL. Classic effects over the whole screen use them, and no file names them.
fn pixels(dll: &[u8]) -> Res<BTreeMap<ShaderId, &[u8]>> {
    let mut all = BTreeMap::new();
    let starts = dll.windows(4).enumerate().filter(|(_, w)| w == b"DXBC");
    for (at, _) in starts {
        // The letters also stand in the code that reads such shaders. The number below notices a shader lost here.
        let Ok(code) = word(dll, at + 24).and_then(|n| slice(dll, at, n)) else {
            continue;
        };
        if let Ok(d) = Dxbc::parse(code)
            && d.stage == Stage::Pixel
        {
            all.insert(d.id, code);
        }
    }
    if all.len() != PIXELS {
        return Err(format!(
            "{} pixel shaders in the DLL, not {PIXELS}",
            all.len()
        ));
    }
    Ok(all)
}

/// The one shader whose name begins like this.
fn by_name<'a, T>(all: impl Iterator<Item = (&'a ShaderId, T)>, start: &str) -> Res<T> {
    let mut one = all.filter(|(id, _)| id.to_string().starts_with(start));
    match (one.next(), one.next()) {
        (Some((_, found)), None) => Ok(found),
        _ => Err(format!("not one shader {start}")),
    }
}

/// The DLL's pixel shaders that are in no pipeline and that nobody has given a reason for.
fn unlisted(pixels: impl Iterator<Item = ShaderId>, listed: &BTreeSet<ShaderId>) -> Vec<String> {
    let names = pixels
        .filter(|id| !listed.contains(id))
        .map(|id| id.to_string());
    names
        .filter(|name| !NEVER_BOUND.iter().any(|(start, _)| name.starts_with(start)))
        .collect()
}

/// What lies in a folder, by name: the Mac lists it in any order, and the last of two names for one draw stays.
pub(crate) fn folders(dir: &Path) -> Res<Vec<std::path::PathBuf>> {
    let say = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut all = fs::read_dir(dir)
        .map_err(say)?
        .map(|entry| entry.map(|e| e.path()).map_err(say))
        .collect::<Res<Vec<_>>>()?;
    all.sort();
    Ok(all)
}

/// Everything recorded so far, by its canonical form.
fn recorded(dir: &Path, shaders: &mut Blobs) -> Res<BTreeMap<PipelineDesc, String>> {
    let mut all = BTreeMap::new();
    for dir in folders(dir)? {
        let list: List =
            serde_json::from_slice(&read(&dir.join("draw.json"))?).map_err(|e| e.to_string())?;
        for p in list.pipelines {
            all.insert(canonical(&p.desc), p.name);
        }
        let pack = read(&dir.join("shaders.pack"))?;
        let mut r = Reader::new(&pack);
        while r.end().is_err() {
            add(shaders, r.bytes()?)?;
        }
    }
    Ok(all)
}

fn write(dir: &Path, source: &str, part: &[Named], shaders: &Blobs) -> Res<()> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut used = BTreeSet::new();
    for p in part {
        match &p.desc {
            PipelineDesc::Render(r) => {
                used.insert(r.vs);
                used.extend(r.ps);
            }
            PipelineDesc::Compute(c) => {
                used.insert(c.cs);
            }
        }
    }
    let mut pack = Writer::default();
    for id in used {
        pack.bytes(
            shaders
                .get(&id)
                .ok_or_else(|| format!("no code for {id}"))?,
        );
    }
    save(&dir.join("shaders.pack"), &pack.0)?;
    let list = List {
        schema: 1,
        source: source.into(),
        pipelines: part.to_vec(),
    };
    json(&dir.join("draw.json"), &list)
}

/// GAME, H2 (the extracted shaders), BOOT (what starts of the game recorded:
/// draws/h2 and texts/h2), WORK (with `loading/draw.json`, the loading screen's own list):
/// writes WORK/rules-NNN of at most 10,000 each, and WORK/recorded with the
/// recorded draws that no rule gives (Anniversary steps over the whole screen),
/// and WORK/kept with what the first list alone has (`first.rs`).
pub fn build(game: &Path, out: &Path, boot: &Path, work: &Path) -> Res<()> {
    let dll = draw::library(game)?;
    let maps = game.join("h2_maps_win64_dx11");
    let shared = tags(&read(&maps.join("shared.map"))?)?;
    let mut live = Live::default();
    let mut seen_shaders = Blobs::new();
    let seen = recorded(&boot.join("draws/h2"), &mut seen_shaders)?;

    let quad = seen_shaders
        .iter()
        .find(|(id, _)| id.to_string() == QUAD.0)
        .map(|(_, b)| b.clone())
        .ok_or("the engine's quad was never recorded")?;
    let at = 0xb6bd80;
    let text = slice(&dll, at, word(&dll, at + 24)?)?;
    let mut quads = vec![];
    for (code, stream) in [(&quad[..], QUAD.1), (text, 35)] {
        let d = Dxbc::parse(code)?;
        add(&mut live.shaders, code)?;
        quads.push((d, vec![streams(&dll, &[stream])?]));
    }

    let all = files(&maps, "map")?;
    if all.len() != 43 {
        return Err("incomplete v13 map collection".into());
    }
    for file in all {
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        let bytes = read(&file)?;
        tags(&bytes)
            .and_then(|heap| live.map(&dll, &heap, &shared, &names(&bytes)?, &quads))
            .map_err(|e| format!("{name}: {e}"))?;
    }
    let by_pass = live.list.len();

    let families: BTreeMap<String, cache::Family> =
        serde_json::from_slice(&read(&out.join("permutations.json"))?)
            .map_err(|e| e.to_string())?;
    let mut rules = anniversary::build(out, &boot.join("texts/h2"), &families, &seen)?;
    let anniversary: BTreeSet<_> = families.values().flat_map(|f| f.choices.values()).collect();
    let classic: Vec<_> = seen
        .keys()
        .filter_map(|d| match d {
            PipelineDesc::Render(r) if !anniversary.contains(&r.vs) => Some((d, r)),
            _ => None,
        })
        .collect();
    let effects: Vec<_> = classic
        .iter()
        .filter(|(d, _)| !live.list.contains_key(d))
        .collect();
    for (d, r) in &effects {
        // Shaders that the tags pair must follow from the rules alone. If they
        // do not, a rule is wrong and the next map would stop on it again.
        if live.paired.contains(&(r.vs, r.ps)) {
            return Err(format!("no pass rule gives this recorded draw: {d:?}"));
        }
        live.effect(r);
    }
    for (id, code) in &seen_shaders {
        if add(&mut live.shaders, code)? != *id {
            return Err("a recorded shader changed".into());
        }
    }
    let own = pixels(&dll)?;
    for (ps, vs, streams, targets, blends) in WRITTEN {
        let code: &[u8] = by_name(own.iter(), ps)?;
        add(&mut live.shaders, code)?;
        let ps = Dxbc::parse(code)?;
        let vs = Dxbc::parse(by_name(seen_shaders.iter(), vs)?)?;
        if !ps.reads_unwritten(&vs).is_empty() {
            return Err(format!("{} does not fit {}", ps.id, vs.id));
        }
        let layout: Vec<_> = streams
            .iter()
            .map(|&(semantic, format, offset)| InputElement {
                semantic: semantic.into(),
                index: 0,
                format,
                slot: 0,
                offset,
                per_instance: false,
                step_rate: 0,
            })
            .collect();
        for &colors in targets {
            let states = [
                Some(draw::target(false, 2, 1, 1, 15)),
                blends.then(|| draw::target(true, 5, 6, 1, 15)),
            ];
            for t in states.into_iter().flatten() {
                let desc = render(vs.id, Some(ps.id), &layout, &t, (colors, 0));
                let PipelineDesc::Render(r) = &desc else {
                    return Err("render required".into());
                };
                check(r)?;
                elements(r, &vs)?;
                live.effect(r);
            }
        }
    }
    // The loading screen has a list of its own, from `examples/boot_text.rs`.
    let loading: List = serde_json::from_slice(&read(&work.join("loading/draw.json"))?)
        .map_err(|e| format!("loading: {e}"))?;
    let loading: Vec<_> = loading
        .pipelines
        .iter()
        .map(|p| canonical(&p.desc))
        .collect();
    let listed = live.list.keys().chain(rules.list.keys()).chain(&loading);
    let listed: BTreeSet<_> = listed
        .filter_map(|d| match d {
            PipelineDesc::Render(r) => r.ps,
            PipelineDesc::Compute(_) => None,
        })
        .collect();
    let missing = unlisted(own.keys().copied(), &listed);
    if !missing.is_empty() {
        return Err(format!(
            "{} pixel shaders of halo2.dll are in no pipeline: {missing:?}",
            missing.len()
        ));
    }
    let idle = own.keys().filter(|id| !listed.contains(id)).count();
    rules.left_out.insert(
        "halo2.dll: pixel shaders that nothing binds".into(),
        idle as u64,
    );
    let bound = live.list.keys().chain(rules.list.keys()).chain(seen.keys());
    left_out::bare_shapes(left_out::bound(bound), &mut rules.left_out);
    let first: List =
        serde_json::from_slice(&read(&out.join("pipelines.json"))?).map_err(|e| e.to_string())?;
    if first.pipelines.len() != FIRST {
        return Err(format!("{} in the first list", first.pipelines.len()));
    }
    let needed: BTreeSet<_> = first
        .pipelines
        .iter()
        .filter_map(|p| match &p.desc {
            PipelineDesc::Render(r) => Some([Some(r.vs), r.ps]),
            PipelineDesc::Compute(_) => None,
        })
        .flatten()
        .flatten()
        .collect();
    let own = live.shaders.iter().chain(&rules.shaders);
    let own = own.filter(|(id, _)| needed.contains(id));
    let mut first_shaders: Blobs = own.map(|(id, code)| (*id, code.clone())).collect();
    // The starter's has the quad's shaders too, which come from the DLL and from a text.
    for pack in ["shaders.pack", "starter.pack"] {
        let pack = read(&out.join(pack))?;
        let mut r = Reader::new(&pack);
        while r.end().is_err() {
            let code = r.bytes()?;
            if needed.contains(&Dxbc::parse(code)?.id) {
                add(&mut first_shaders, code)?;
            }
        }
    }
    let stays = live.list.keys().chain(rules.list.keys()).chain(seen.keys());
    let asked = first.pipelines.into_iter();
    let asked = asked.map(|p| Ok((p.name, as_asked(p.desc, &first_shaders)?)));
    let kept = first::left(
        asked.collect::<Res<Vec<_>>>()?.into_iter(),
        &stays.chain(&loading).collect(),
        |id| first::own_depth(&first_shaders, id),
        never(&dll)?,
        &mut rules.left_out,
    )?;
    fs::create_dir_all(work).map_err(|e| e.to_string())?;
    left_out::write(&work.join("left-out.tsv"), &rules.left_out)?;
    println!(
        "{} passes, {by_pass} pipelines; {} of {} recorded classic draws follow from the passes, \
         {} effect draws widen the list to {}",
        live.passes.len(),
        classic.len() - effects.len(),
        classic.len(),
        effects.len(),
        live.list.len()
    );
    let rest: Vec<_> = seen
        .iter()
        .filter(|(d, _)| !live.list.contains_key(d) && !rules.list.contains_key(d))
        .map(|(desc, name)| Named {
            name: name.clone(),
            desc: desc.clone(),
        })
        .collect();
    if rest.is_empty() || rest.len() > LIMIT {
        return Err(format!(
            "{} recorded draws do not fit one archive",
            rest.len()
        ));
    }
    println!("{} recorded draws kept as recorded", rest.len());
    write(
        &work.join("recorded"),
        "Recorded draws",
        &rest,
        &live.shaders,
    )?;
    let named = |list: BTreeMap<PipelineDesc, String>| -> Vec<Named> {
        list.into_iter()
            .map(|(desc, name)| Named { name, desc })
            .collect()
    };
    println!("{} of the first list kept", kept.len());
    write(
        &work.join("kept"),
        "What only the first list has",
        &named(kept),
        &first_shaders,
    )?;
    rules.list.retain(|d, _| !live.list.contains_key(d));
    let mut modern = named(rules.list);
    // Parts that share few pixel shaders are quicker to make and to load.
    modern.sort_by_key(|p| match &p.desc {
        PipelineDesc::Render(r) => r.ps,
        PipelineDesc::Compute(_) => None,
    });
    println!("{} Anniversary pipelines", modern.len());
    let classic = named(live.list);
    let parts = classic
        .chunks(LIMIT)
        .map(|p| {
            (
                p,
                "Classic pass tags, DLL streams and the engine's surfaces",
                &live.shaders,
            )
        })
        .chain(modern.chunks(LIMIT).map(|p| {
            (
                p,
                "Anniversary shader switches and setup scripts",
                &rules.shaders,
            )
        }));
    for (i, (part, source, shaders)) in parts.enumerate() {
        write(&work.join(format!("rules-{i:03}")), source, part, shaders)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{draw::target, *};
    fn ids(inputs: &[&str]) -> Vec<Vec<usize>> {
        slots(&|s| inputs.contains(&s))
    }
    #[test]
    fn streams_keep_their_slot() {
        let world = ["POSITION0", "TEXCOORD0", "NORMAL0"];
        // Every mesh may also come whole: the cloth of the flag that ended a match on Colossus wears a solid material.
        assert_eq!(ids(&world), [vec![4, 23, 25, 0, 47], vec![49]]);
        let lit = [&world[..], &["TEXCOORD1", "COLOR1"]].concat();
        assert_eq!(ids(&lit), [vec![4, 23, 25, 29, 47], vec![49]]);
        let prt = [&world[..], &["TEXCOORD6", "TEXCOORD7", "COLOR0"]].concat();
        assert_eq!(ids(&prt), [vec![4, 23, 25, 0, 46, 56], vec![49]]);
        let colors = [&world[..], &["COLOR0", "COLOR1"]].concat();
        assert_eq!(
            ids(&colors),
            [
                vec![4, 23, 25, 46, 47],
                vec![4, 23, 25, 0, 46, 47],
                vec![49]
            ]
        );
        assert_eq!(ids(&["BINORMAL1"]), [[41]]);
        assert!(ids(&["POSITION0", "COLOR0"]).contains(&vec![36]));
    }
    /// Small plants of the first list: their stream has a TEXCOORD5 that one of the two shader variants does not read.
    #[test]
    fn the_first_list_is_asked_as_the_app_asks() {
        let names = b"POSITION\0";
        let signature: Vec<u8> = [1u32, 8, 32, 0, 0, 3, 0, 0xf0f]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .chain(*names)
            .collect();
        let shex = [0x1_0050u32, 2].map(u32::to_le_bytes).concat();
        let code = hn_shaders::dxbc::container(&[(*b"ISGN", &signature), (*b"SHEX", &shex)]);
        let vs = Dxbc::parse(&code).unwrap().id;
        let element = |semantic: &str, offset| InputElement {
            semantic: semantic.into(),
            index: 0,
            format: 6,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        };
        let whole = [element("POSITION", 0), element("TEXCOORD", 12)];
        let listed = |layout: &[InputElement]| {
            let off = target(false, 2, 1, 1, 15);
            render(vs, None, layout, &off, (&[87], 45))
        };
        let shaders: Blobs = [(vs, code)].into();
        let asked = as_asked(listed(&whole), &shaders);
        assert_eq!(asked, Ok(listed(&whole[..1])));
        assert!(as_asked(listed(&whole), &Blobs::new()).is_err());
        assert_eq!(as_asked(listed(&[]), &Blobs::new()), Ok(listed(&[])));
    }
    #[test]
    fn surfaces_by_pass() {
        assert_eq!(surfaces("lightmap\\x", 2).len(), 2);
        assert_eq!(surfaces("light_response\\x", 1), [(&[28][..], 20)]);
        assert!(surfaces("transparent\\sky_x", 1).contains(&(&[28], 0)));
        assert!(surfaces("shadow\\shadow_generate", 1).contains(&(&[41], 20)));
        assert!(!surfaces("shadow\\shadow_apply", 1).contains(&(&[41], 20)));
    }
    #[test]
    fn a_pixel_shader_of_the_dll_is_listed_or_has_a_reason() {
        let id = |start: [u8; 4]| {
            let mut all = [0; 16];
            all[..4].copy_from_slice(&start);
            ShaderId(all)
        };
        // The crossfade between two scenes of a film, and a glow that nothing binds.
        let (fade, glow) = (id([0x4d, 0x36, 0x26, 0x14]), id([0x3c, 0xc0, 0x83, 0x47]));
        let nobody = BTreeSet::new();
        assert_eq!(
            unlisted([fade, glow].into_iter(), &nobody),
            [fade.to_string()]
        );
        assert!(unlisted([fade, glow].into_iter(), &[fade].into()).is_empty());
        for (start, ..) in WRITTEN {
            assert!(!NEVER_BOUND.iter().any(|(never, _)| *never == start));
        }
        let all: Blobs = [(fade, vec![1]), (glow, vec![2])].into();
        assert_eq!(by_name(all.iter(), "4d362614"), Ok(&vec![1]));
        assert!(by_name(all.iter(), "").is_err() && by_name(all.iter(), "ff").is_err());
    }
    #[test]
    fn alpha_is_never_the_color_factors() {
        let on = equations(&target(true, 7, 2, 1, 15));
        assert_eq!(on.len(), 2);
        assert!(on.iter().all(|t| t.src_alpha != 7 && t.src == 7));
        assert_eq!(equations(&target(false, 2, 1, 1, 7)).len(), 1);
    }
}

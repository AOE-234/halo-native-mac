//! The classic pipelines that play asks for, by rule instead of by recording.
//!
//! The shader pairs, blend factors and write masks come from the pass tags of
//! all 43 maps, the stream formats from the DLL. What no file says was read
//! off 658 recorded classic draws and holds for each of them:
//!   - streams: position, texture, tangent frame and extras each have a slot
//!     of their own, and the DLL leaves the slot of an absent stream empty;
//!   - alpha: a blending draw has one of two alpha equations of the engine's
//!     own, never the color factors again;
//!   - surface: BGRA8 with depth, a second one for shaders that write two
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
    state::{canonical, check, elements},
};

/// The MDB file behind one archive fills up beyond this (docs/tried.md).
const LIMIT: usize = 10_000;
/// Source, destination and operation for alpha.
const ALPHA: [[u32; 3]; 2] = [[2, 1, 1], [8, 2, 1]];
const BGRA8: u32 = 28;
const DEPTH: u32 = 20;
/// The quad of shared.map and its stream. It and the DLL's own for text draw
/// every `hud` pass too, whichever vertex shader its tag names.
const QUAD: (&str, usize) = ("0d5602c8e479b6d202824623611ca88e", 36);

type Surface = (&'static [u32], u32);

fn surfaces(pass: &str, colors: usize) -> &'static [Surface] {
    const FRAME: Surface = (&[BGRA8], DEPTH);
    const SCREEN: Surface = (&[BGRA8], 0);
    if pass.starts_with("shadow\\shadow_generate") {
        // One implementation draws the mask, the other the depth as a number.
        return &[SCREEN, (&[41], DEPTH)];
    }
    if colors == 2 {
        return &[FRAME, (&[BGRA8, 87], DEPTH)];
    }
    // The sky is also drawn into a picture without depth.
    let flat = ["hud\\", "effects\\", "dynamic_light_gels\\"];
    if pass.contains("\\sky_") || flat.iter().any(|p| pass.starts_with(p)) {
        return &[FRAME, SCREEN];
    }
    &[FRAME]
}

/// Particle models and decorators keep a whole vertex in one stream.
fn whole_vertex(pass: &str) -> bool {
    pass == "lightmap\\decorator"
        || [
            "transparent\\",
            "self_illumination\\",
            "plasma\\",
            "texture_mapping\\",
            "overlay\\",
            "hologram\\",
        ]
        .iter()
        .any(|p| pass.starts_with(p))
}

/// Which DLL stream sits in each slot, for a vertex shader with these inputs.
/// Stream 0 is the empty one.
fn slots(has: &dyn Fn(&str) -> bool, pass: &str) -> Vec<Vec<usize>> {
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
    if whole_vertex(pass) {
        all.push(vec![49]);
    }
    all
}

fn layouts(dll: &[u8], vs: &Dxbc, pass: &str) -> Res<Vec<Vec<InputElement>>> {
    let inputs: BTreeSet<String> = vs
        .inputs
        .iter()
        .map(|p| format!("{}{}", p.semantic, p.index))
        .collect();
    let has = |s: &str| inputs.contains(s);
    let mut found = vec![];
    for ids in slots(&has, pass) {
        let mut layout = streams(dll, &ids)?;
        let all = layout.len();
        // The host leaves out what the shader does not read.
        layout.retain(|e| has(&format!("{}{}", e.semantic, e.index)));
        // A stream that is one whole vertex fits only as a whole, but for a
        // color that is not read. 41, 49 and 53 also carry more than is read.
        let color = usize::from(!has("COLOR0"));
        let whole = ids.len() > 1 || matches!(ids[0], 41 | 49 | 53) || all - layout.len() <= color;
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
                            let forms = layouts(dll, &d, pass)?;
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
/// draws/h2 and texts/h2), WORK (a new folder):
/// writes WORK/rules-NNN of at most 10,000 each, and WORK/recorded with the
/// recorded draws that no rule gives (Anniversary steps over the whole screen).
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
    fn ids(inputs: &[&str], pass: &str) -> Vec<Vec<usize>> {
        slots(&|s| inputs.contains(&s), pass)
    }
    #[test]
    fn streams_keep_their_slot() {
        let world = ["POSITION0", "TEXCOORD0", "NORMAL0"];
        assert_eq!(ids(&world, "lightmap\\x"), [[4, 23, 25, 0, 47]]);
        let lit = [&world[..], &["TEXCOORD1", "COLOR1"]].concat();
        assert_eq!(ids(&lit, "lightmap\\x"), [[4, 23, 25, 29, 47]]);
        let prt = [&world[..], &["TEXCOORD6", "TEXCOORD7", "COLOR0"]].concat();
        assert_eq!(ids(&prt, "prt\\x"), [[4, 23, 25, 0, 46, 56]]);
        let colors = [&world[..], &["COLOR0", "COLOR1"]].concat();
        assert_eq!(
            ids(&colors, "lightmap\\x"),
            [vec![4, 23, 25, 46, 47], vec![4, 23, 25, 0, 46, 47]]
        );
        assert_eq!(ids(&world, "transparent\\x")[1], [49]);
        assert_eq!(ids(&["BINORMAL1"], "light_response\\x"), [[41]]);
        assert!(ids(&["POSITION0", "COLOR0"], "hud\\x").contains(&vec![36]));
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
    fn alpha_is_never_the_color_factors() {
        let on = equations(&target(true, 7, 2, 1, 15));
        assert_eq!(on.len(), 2);
        assert!(on.iter().all(|t| t.src_alpha != 7 && t.src == 7));
        assert_eq!(equations(&target(false, 2, 1, 1, 7)).len(), 1);
    }
}

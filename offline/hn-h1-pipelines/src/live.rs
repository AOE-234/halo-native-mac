//! The classic pipelines that play asks for, by rule instead of by recording, as `hn-h2-pipelines/src/live.rs` does it
//! for Halo 2.
//!
//! Shaders are paired in code: a pixel shader with the vertex shader its table names, or with one of the same kind
//! ([`Kind`]). The state around a pair is the engine's own: its eight framebuffer functions, the factors that single effects set, four
//! write masks, and depth format 20. All of it was read off recorded draws, and every recorded classic draw has to
//! follow from these rules, or [`build`] fails. The Anniversary draws have rules of their own (`scene.rs`).
//!
//! `rules.rs` keeps the older list, which is sealed: it had the depth formats of Direct3D 9.
use super::*;
use hn_abi::pipeline::*;
use hn_shaders::{dxbc::Stage, state, texts::TextShaders};
use kinds::*;
use list::{List, Named};
use rules::Rules;

mod kinds;

/// The MDB file behind one archive fills up beyond this (docs/tried.md).
const LIMIT: usize = 6_000;
/// Pipelines of the first list (`rules.rs`).
const FIRST: usize = 9_152;

/// Direct3D 9 had one set of factors. For alpha the engine takes the alpha form of each.
fn target(factors: Option<(u32, u32, u32)>, write_mask: u32) -> BlendTarget {
    let (src, dst, op) = factors.unwrap_or((2, 1, 1));
    let alpha = |n| match n {
        3 => 5,
        4 => 6,
        9 => 7,
        10 => 8,
        _ => n,
    };
    BlendTarget {
        enable: factors.is_some(),
        src,
        dst,
        op,
        src_alpha: alpha(src),
        dst_alpha: alpha(dst),
        op_alpha: op,
        write_mask,
    }
}

/// Glass with a picture in it. The engine always takes vertex shader 48, which also hands on the place in the light map.
/// For a piece without a light map it gives it layout 0, which has none (c19e2b).
const GLASS: (&str, usize, u32) = ("transparent_glass_diffuse", 48, 0);

/// The kinds of pieces the rules were made for: class of the shader, kind of the vertices, and whether there is a light
/// map. Another kind may ask for a pair of shader and layout that is not listed, and that would end the match.
const LEVEL: [(&[u8; 4], bool); 8] = [
    (b"scex", false),
    (b"schi", false),
    (b"senv", false),
    (b"senv", true),
    (b"sgla", false), // [`GLASS`]
    (b"sgla", true),
    (b"sotr", false),
    (b"swat", false),
];
const MODELS: [&[u8; 4]; 9] = [
    b"scex", b"schi", b"senv", b"sgla", b"smet", b"soso", b"sotr", b"spla", b"swat",
];
fn has_a_rule((class, vertices, light_map): generic::Piece) -> bool {
    match vertices {
        0 => LEVEL.contains(&(&class, light_map)),
        4 => !light_map && MODELS.contains(&&class),
        _ => false,
    }
}
/// Looks at every piece of every map, and stops at a kind that has no rule.
fn pieces(maps: &Path) -> Result<BTreeMap<generic::Piece, usize>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(maps)? {
        let path = entry?.path();
        if path.extension().is_none_or(|s| s != "map") {
            continue;
        }
        let map = fs::read(&path)?;
        if !map.starts_with(b"daeh") {
            continue;
        }
        let found = generic::pieces(&map).map_err(|e| format!("{}: {e}", path.display()))?;
        // Only the menu's map has a level with nothing in it.
        if !path.ends_with("ui.map") && found.keys().all(|(_, vertices, _)| *vertices != 0) {
            return Err(format!("{}: no pieces of the level", path.display()).into());
        }
        for (piece, n) in found {
            if !has_a_rule(piece) {
                let (class, vertices, light_map) = piece;
                let class = String::from_utf8_lossy(&class);
                return Err(format!(
                    "{}: {n} pieces of a kind with no rule: {class}, vertices {vertices}, light map: {light_map}",
                    path.display()
                )
                .into());
            }
            *all.entry(piece).or_default() += n;
        }
    }
    Ok(all)
}

struct Live<'a> {
    rules: &'a Rules,
    code: BTreeMap<ShaderId, Dxbc<'a>>,
    list: BTreeMap<PipelineDesc, String>,
    /// [`GLASS`] without a light map. Kept apart and written last, so that the archives before it stay as they are.
    glass: BTreeMap<PipelineDesc, String>,
}
impl Live<'_> {
    fn add(
        &mut self,
        name: &str,
        vertex: usize,
        pixel: ShaderId,
        t: BlendTarget,
        on: Surface,
    ) -> Result<()> {
        let vs = self.rules.vertices[vertex];
        let desc = RenderDesc {
            vs,
            hs: None,
            ds: None,
            ps: Some(pixel),
            // Vertex shader 2 gets its coordinates packed, which its signature does not say.
            input_layout: match vertex {
                2 => self.rules.layouts[&10].clone(),
                _ => self.rules.layout(&self.code[&vs])?,
            },
            topology: 4,
            rtv_formats: vec![on.0],
            dsv_format: on.1,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![t],
            },
            depth_output: DepthOutput::Metal,
        };
        state::check(&desc)?;
        state::elements(&desc, &self.code[&vs])?;
        if (name, vertex) == (GLASS.0, GLASS.1) {
            let mut desc = desc.clone();
            desc.input_layout = self.rules.layouts[&GLASS.2].clone();
            // The pixel shader for a piece with a light map cannot do without.
            if state::elements_drawn(&desc, &self.code[&vs], Some(&self.code[&pixel])).is_ok() {
                let n = self.glass.len();
                self.glass
                    .entry(state::canonical(&PipelineDesc::Render(Box::new(desc))))
                    .or_insert_with(|| format!("{name}_no_light_map/{n}"));
            }
        }
        let n = self.list.len();
        self.list
            .entry(state::canonical(&PipelineDesc::Render(Box::new(desc))))
            .or_insert_with(|| format!("{name}/{n}"));
        Ok(())
    }

    /// One pixel shader of an effect, in every state its kind has.
    fn effect(&mut self, name: &str, own: Option<usize>, pixel: ShaderId) -> Result<()> {
        let kind = kind(name)?;
        let any = [1, 3, 4, 5].into_iter().flat_map(|op| {
            [1, 2, 5, 6, 7, 8, 9, 10].into_iter().flat_map(move |src| {
                [1, 2, 3, 4, 5, 6, 7, 8, 14, 15].map(move |dst| (src, dst, op))
            })
        });
        let functions: Vec<_> = (0..8)
            .map(|i| {
                (
                    self.rules.blend_src[i],
                    self.rules.blend_dst[i],
                    self.rules.blend_op[i],
                )
            })
            .chain(OWN.into_iter().filter(|_| kind.factors != Factors::Engine))
            .chain(any.filter(|_| kind.factors == Factors::Any))
            .collect();
        let vertices: BTreeSet<_> = own
            .into_iter()
            .chain(kind.vertices.iter().copied())
            .collect();
        let mut fits = 0;
        for v in vertices {
            if !list::feeds(&self.code[&self.rules.vertices[v]], &self.code[&pixel]) {
                continue;
            }
            fits += 1;
            for &on in kind.surfaces {
                // The small pictures and the screen are only filled with rectangles.
                if on != FRAME && !matches!(v, 0 | 24 | 33 | 35 | 36) {
                    continue;
                }
                for mask in [0, 7, 8, 15] {
                    self.add(name, v, pixel, target(None, mask), on)?;
                }
                for &mask in kind.masks {
                    for &f in &functions {
                        self.add(name, v, pixel, target(Some(f), mask), on)?;
                    }
                }
            }
        }
        // Not every surface shader can be a particle's too.
        if fits == 0 && name != PARTICLE {
            return Err(format!("{name}: no vertex shader for {pixel}").into());
        }
        Ok(())
    }
}

/// Everything recorded so far, by its canonical form, and its shaders.
fn recorded(dir: &Path, pack: &mut Pack) -> Result<BTreeMap<PipelineDesc, String>> {
    let mut all = BTreeMap::new();
    // In a fixed order: the last name for a pipeline stays.
    let mut dirs = fs::read_dir(dir)?
        .map(|e| Ok(e?.path()))
        .collect::<Result<Vec<_>>>()?;
    dirs.sort();
    for dir in dirs {
        let list: List = serde_json::from_slice(&fs::read(dir.join("draw.json"))?)?;
        for p in list.pipelines {
            all.insert(state::canonical(&p.desc), p.name);
        }
        let bytes = fs::read(dir.join("shaders.pack"))?;
        let mut r = Reader::new(&bytes);
        while r.end().is_err() {
            add(pack, r.bytes()?)?;
        }
    }
    Ok(all)
}

fn write(dir: &Path, source: &str, part: &[Named], pack: &Pack) -> Result<()> {
    fs::create_dir_all(dir)?;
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
    let mut bytes = Writer::default();
    for id in used {
        bytes.bytes(pack.get(&id).ok_or_else(|| format!("no code for {id}"))?);
    }
    fs::write(dir.join("shaders.pack"), bytes.0)?;
    write_json(
        &dir.join("draw.json"),
        &List {
            schema: 1,
            source: source.into(),
            pipelines: part.to_vec(),
        },
    )
}

/// The archives to make: folder, what is in it, its pipelines. The recorded draws that no rule gives come first. Whoever
/// packs them expects a folder `recorded` and any number of `rules-NNN`, none of them empty. No archive has pipelines of
/// two lists.
fn parts<'a>(
    rest: &'a [Named],
    rules: &[&'a [Named]],
    limit: usize,
) -> impl Iterator<Item = (String, &'static str, &'a [Named])> {
    let rest = rest.chunks(limit).map(|part| ("Recorded draws", part));
    let rules = rules.iter().flat_map(move |list| list.chunks(limit));
    let rules = rules.map(|part| {
        let source = "Map tags, effect table, shader switches and the engine's states";
        (source, part)
    });
    rest.chain(rules).enumerate().map(|(i, (source, part))| {
        let folder = match i {
            0 => "recorded".into(),
            _ => format!("rules-{:03}", i - 1),
        };
        (folder, source, part)
    })
}

/// HALO1, BOOT (with the recorded draws/h1 and texts/h1), PROBES (the archive's `texts.bin`), WORK: writes WORK/recorded
/// and WORK/rules-NNN, of at most 6,000 pipelines each, WORK/startup.texts, every text the engine compiles, and
/// WORK/left-out.tsv, what the rules leave out. WORK/kept has what the first list alone has: `list.json` beside PROBES.
pub fn build(root: &Path, boot: &Path, probes: &Path, work: &Path) -> Result<()> {
    let mut texts = TextShaders::read(&fs::read(probes)?)?;
    // bf6b94 of halo1.dll compiles these nine, makes an input layout with each (CreateInputLayout) and lets it go. None
    // becomes a vertex shader, so none is ever drawn with.
    let layouts = texts.shaders().map(|code| Ok(Dxbc::parse(code)?.id));
    let layouts = layouts.collect::<Result<BTreeSet<_>>>()?;
    if layouts.len() != 9 {
        return Err(format!("{} texts for input layouts", layouts.len()).into());
    }
    let asked = asked::read(&boot.join("texts/h1"), &mut texts)?;
    println!(
        "{} compiled shader variants in the startup table",
        asked.len()
    );
    let rules = Rules::read(root)?;
    let mut classic = Pack::new();
    let mut ids = BTreeSet::new();
    let fx = fs::read(root.join("shaders/fx.bin"))?;
    let variants = generic::fx(&fx, &mut classic, &mut ids)?;
    for (name, n) in [("vsh.bin", 65), ("psh.bin", 8)] {
        let bytes = fs::read(root.join("shaders").join(name))?;
        let mut r = Reader::new(&bytes);
        for _ in 0..n {
            add(&mut classic, r.bytes()?)?;
        }
        r.end()?;
    }
    let mut maps = generic::Surfaces::new();
    generic::maps(&root.join("maps"), &variants, &mut maps)?;
    let pieces = pieces(&root.join("maps"))?;
    println!(
        "{} pieces of {} kinds, all with a rule",
        pieces.values().sum::<usize>(),
        pieces.len()
    );
    let mut live = Live {
        rules: &rules,
        code: classic
            .iter()
            .map(|(id, b)| Ok((*id, Dxbc::parse(b)?)))
            .collect::<Result<_>>()?,
        list: BTreeMap::new(),
        glass: BTreeMap::new(),
    };
    for s in maps.values().flatten().copied().collect::<BTreeSet<_>>() {
        // Each tag asks for a stream that the kind has.
        for slot in [0, 4] {
            let v = usize::from(rules.generic_vs[slot][s.selector]);
            if v != usize::from(u16::MAX) && !kind(SURFACE)?.vertices.contains(&v) {
                return Err(format!("a surface with vertex shader {v}").into());
            }
        }
    }
    for id in variants.values().collect::<BTreeSet<_>>() {
        live.effect(SURFACE, None, *id)?;
        live.effect(PARTICLE, None, *id)?;
    }
    // The three without a name are those of `fx.bin` that the table does not have.
    let named: BTreeSet<_> = rules
        .effects
        .iter()
        .flat_map(|e| e.techniques.iter().flatten())
        .collect();
    let plain: BTreeSet<_> = ids
        .iter()
        .filter(|id| !named.contains(id))
        .chain(&rules.pixels)
        .copied()
        .collect();
    for id in &plain {
        if live.code[id].stage == Stage::Pixel {
            live.effect(PLAIN, None, *id)?;
            live.effect(WITH_ANY, None, *id)?;
        }
    }
    for e in &rules.effects {
        for &p in e.techniques.iter().flatten() {
            live.effect(&e.name, e.vertex, p)?;
        }
    }

    let mut pack = Pack::new();
    let families = families(root, &mut pack)?;
    println!("Anniversary, {} families:", families.len());
    for a in &asked {
        add(&mut pack, &a.code)?;
    }
    let mut scene = scene::build(&rules, &families, &asked, &pack)?;

    let seen = recorded(&boot.join("draws/h1"), &mut pack)?;
    let (mut follow, mut wrong, mut rest) = (0, vec![], vec![]);
    for (desc, name) in &seen {
        let ours = match desc {
            PipelineDesc::Render(r) => {
                classic.contains_key(&r.vs) && r.ps.is_none_or(|p| classic.contains_key(&p))
            }
            PipelineDesc::Compute(_) => false,
        };
        if [&live.list, &live.glass, &scene.list]
            .iter()
            .any(|l| l.contains_key(desc))
        {
            follow += 1;
        } else if ours || scene.answers_for(desc) {
            wrong.push(desc);
        } else {
            rest.push(Named {
                name: name.clone(),
                desc: desc.clone(),
            });
        }
    }
    println!(
        "{} shaders without a name, {} classic and {} Anniversary pipelines by rule; {follow} recorded draws follow, {} do not; {} others",
        plain.len(),
        live.list.len() + live.glass.len(),
        scene.list.len(),
        wrong.len(),
        rest.len()
    );
    if !wrong.is_empty() {
        for d in wrong {
            let PipelineDesc::Render(r) = d else { continue };
            if let Some(why) = scene.nearest(d, &families) {
                println!("{why}");
                continue;
            }
            println!(
                "vs {:?} ps {:?} on {:?} {}: {:?}",
                rules.vertices.iter().position(|v| *v == r.vs),
                r.ps.map(|p| rules
                    .effects
                    .iter()
                    .filter(|e| e.techniques.iter().flatten().any(|q| *q == p))
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>()),
                r.rtv_formats,
                r.dsv_format,
                r.blend.targets.first()
            );
        }
        return Err("no rule gives these recorded draws".into());
    }
    for (id, code) in &classic {
        pack.insert(*id, code.clone());
    }
    let mut all = live.list;
    all.extend(scene.list);
    let bound = left_out::bound(all.keys().chain(live.glass.keys()).chain(seen.keys()));
    left_out::bare_shapes(bound, &mut scene.left_out);
    let first: List = serde_json::from_slice(&fs::read(probes.with_file_name("list.json"))?)?;
    if first.pipelines.len() != FIRST {
        return Err(format!("{} in the first list", first.pipelines.len()).into());
    }
    for code in texts.shaders() {
        add(&mut pack, code)?;
    }
    let no_draw = scene::never(&families);
    let never = |desc: &PipelineDesc| match desc {
        PipelineDesc::Render(r) if layouts.contains(&r.vs) => {
            Some("a text that only makes an input layout (bf6b94)")
        }
        _ => no_draw(desc),
    };
    let kept = first::left(
        first.pipelines.into_iter().map(|p| (p.name, p.desc)),
        &all.keys()
            .chain(live.glass.keys())
            .chain(seen.keys())
            .collect(),
        |id| first::own_depth(&pack, id),
        never,
        &mut scene.left_out,
    )?;
    println!("{} of the first list kept", kept.len());
    left_out::write(&work.join("left-out.tsv"), &scene.left_out)?;
    let named = |list: BTreeMap<_, _>| -> Vec<_> {
        let one = |(desc, name)| Named { name, desc };
        list.into_iter().map(one).collect()
    };
    let (all, last) = (named(all), named(live.glass));
    for (folder, source, part) in parts(&rest, &[&all, &last], LIMIT) {
        write(&work.join(folder), source, part, &pack)?;
    }
    let source = "What only the first list has";
    write(&work.join("kept"), source, &named(kept), &pack)?;
    fs::write(work.join("startup.texts"), texts.write())?;
    Ok(())
}

#[cfg(test)]
mod tests;

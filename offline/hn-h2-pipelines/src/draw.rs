//! Read the v13 MCC tag cache. All addresses inside tags are relative to
//! the tag heap. Multiplayer places its private part after a 50 MiB window.
use super::*;
use hn_shaders::{
    bytes::{Reader, Writer},
    package::{Entry, Function, Package, Recipe},
};
const FIRST: &str = "00a_introduction";
use super::v13::{slice, tags, word};
pub(super) fn ptr(b: &[u8], at: usize) -> Res<usize> {
    let p = word(b, at)?;
    Ok(if b.len() < 0x3200000 && p >= 0x3200000 {
        p - 0x3200000
    } else {
        p
    })
}
pub(super) fn block(
    b: &[u8],
    at: usize,
    stride: usize,
) -> Res<std::iter::StepBy<std::ops::Range<usize>>> {
    let n = word(b, at)?;
    let p = ptr(b, at + 4)?;
    if n == 0 {
        return Ok((0..0).step_by(stride));
    }
    slice(b, p, n * stride)?;
    Ok((p..p + n * stride).step_by(stride))
}
// halo2.dll 0x964470 reads one 21-byte declaration per stream from 0xb6c0c0.
// 0xe19f10 names each input, 0x956594 selects its DXGI format.
pub(super) fn streams(dll: &[u8], ids: &[usize]) -> Res<Vec<InputElement>> {
    let mut layout = vec![];
    for (slot, &id) in ids.iter().enumerate() {
        let stream = slice(dll, 0xb6aec0 + 21 * id, 21)?;
        if stream[0] as usize != id {
            return Err("changed stream id".into());
        }
        let mut offset = 0;
        for pair in stream[1..].as_chunks::<2>().0 {
            let [sem, kind] = [pair[0] as usize, pair[1] as usize];
            if sem == 255 {
                break;
            }
            if sem == 254 {
                offset += kind as u32;
                continue;
            }
            let name = 0xe17f10 + sem * 16;
            let string = word(dll, name)?
                .checked_sub(0x80001200)
                .ok_or("semantic RVA")?;
            let semantic =
                std::str::from_utf8(slice(dll, string, 24)?.split(|&c| c == 0).next().unwrap())
                    .map_err(|e| e.to_string())?
                    .to_owned();
            let case = word(dll, 0x955994 + 4 * kind)?
                .checked_sub(0xc00)
                .ok_or("format RVA")?;
            if slice(dll, case, 1)? != [0xba] {
                return Err(format!("unsupported declaration format {kind}"));
            }
            let format = word(dll, case + 1)? as u32;
            layout.push(InputElement {
                semantic,
                index: word(dll, name + 8)? as u32,
                format,
                slot: slot as u32,
                offset,
                per_instance: false,
                step_rate: 0,
            });
            offset += hn_shaders::formats::attribute_format(format)?.1;
        }
    }
    Ok(layout)
}
fn layouts(dll: &[u8], vs: &Dxbc) -> Res<Vec<Vec<InputElement>>> {
    let has = |s: &str, i| vs.inputs.iter().any(|p| p.semantic == s && p.index == i);
    let mut forms = vec![];
    if has("POSITION", 0) && !has("COLOR", 0) && !has("TEXCOORD", 2) || has("NORMAL", 0) {
        let mut ids = vec![if has("BLENDWEIGHT", 0) {
            4
        } else if has("BLENDINDICES", 0) {
            2
        } else {
            1
        }];
        match (has("TEXCOORD", 0), has("NORMAL", 0), has("TANGENT", 0)) {
            (true, true, true) => ids.push(33),
            (true, true, false) => ids.push(31),
            (true, false, _) => ids.push(23),
            (false, true, _) => ids.push(25),
            _ => {}
        }
        if has("TEXCOORD", 6) && has("TEXCOORD", 7) {
            ids.push(55)
        }
        if has("BINORMAL", 1) {
            ids.push(27)
        }
        if has("COLOR", 1) {
            ids.push(47)
        }
        if has("TEXCOORD", 1) {
            ids.push(29)
        }
        if has("COLOR", 0) {
            ids.push(46)
        }
        forms.push(streams(dll, &ids)?);
    }
    for id in [
        35, 36, 38, 40, 43, 48, 51, 53, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71,
    ] {
        let layout = streams(dll, &[id])?;
        if layout.len() == vs.inputs.len()
            && layout.iter().all(|e| has(&e.semantic, e.index))
            && !forms.contains(&layout)
        {
            forms.push(layout)
        }
    }
    // Both TEXCOORD4 variants use stream 53. One optimizes away TEXCOORD5.
    if forms.is_empty() && has("COLOR", 0) && has("TEXCOORD", 4) && !has("TEXCOORD", 1) {
        forms.push(streams(dll, &[53])?);
    }
    if vs.inputs.is_empty() {
        forms.push(vec![])
    }
    Ok(forms)
}
pub(super) fn target(enable: bool, src: u32, dst: u32, op: u32, write_mask: u32) -> BlendTarget {
    let alpha = |v| match v {
        3 => 5,
        4 => 6,
        9 => 7,
        10 => 8,
        _ => v,
    };
    BlendTarget {
        enable,
        src,
        dst,
        op,
        src_alpha: alpha(src),
        dst_alpha: alpha(dst),
        op_alpha: op,
        write_mask,
    }
}
// Packed start:9, count:7 into a table of (D3DRS byte, DWORD).
pub(super) fn blend(b: &[u8], table: usize, implementation: usize) -> Res<BlendTarget> {
    let packed = word(b, implementation + 2)? & 65535;
    let begin = packed & 511;
    let end = begin + (packed >> 9);
    if end > word(b, table)? {
        return Err("render state span".into());
    }
    let p = ptr(b, table + 4)?;
    let mut state = BTreeMap::new();
    for i in begin..end {
        let a = p + 5 * i;
        state.insert(slice(b, a, 1)?[0], word(b, a + 1)? as u32);
    }
    let get = |k| {
        state
            .get(&k)
            .copied()
            .ok_or_else(|| format!("missing render state {k}"))
    };
    let mask = get(168)?;
    if get(27)? == 0 {
        return Ok(target(false, 2, 1, 1, mask));
    }
    if state.get(&206).is_some_and(|&v| v != 0) {
        return Err("separate alpha".into());
    }
    Ok(target(true, get(19)?, get(20)?, get(171)?, mask))
}
fn draw(
    vs: ShaderId,
    ps: ShaderId,
    input_layout: Vec<InputElement>,
    t: BlendTarget,
    color: u32,
    depth: u32,
) -> PipelineDesc {
    PipelineDesc::Render(Box::new(RenderDesc {
        vs,
        ps: Some(ps),
        hs: None,
        ds: None,
        input_layout,
        topology: 4,
        rtv_formats: vec![color],
        dsv_format: depth,
        sample_count: 1,
        sample_mask: u32::MAX,
        depth_output: DepthOutput::Metal,
        blend: Blend {
            alpha_to_coverage: false,
            independent: false,
            targets: vec![t],
        },
    }))
}
#[derive(Default)]
struct Rules {
    shaders: Blobs,
    list: BTreeMap<PipelineDesc, String>,
    starter: BTreeSet<PipelineDesc>,
}
impl Rules {
    fn record(&mut self, desc: PipelineDesc, name: String, starter: bool) {
        if starter {
            self.starter.insert(desc.clone());
        }
        self.list.entry(desc).or_insert(name);
    }
    fn shader<'a>(&mut self, b: &'a [u8], pair: usize, kind: Stage) -> Res<Dxbc<'a>> {
        let data = slice(b, ptr(b, pair + 4)?, word(b, pair)?)?;
        let d = Dxbc::parse(data)?;
        if d.stage != kind {
            return Err("wrong pass stage".into());
        }
        add(&mut self.shaders, data)?;
        Ok(d)
    }
    fn classic(&mut self, dll: &[u8], name: &str, b: &[u8], shared: &[u8]) -> Res<()> {
        let index = word(b, 8)?;
        let mut vertex = BTreeMap::new();
        let mut skipped = BTreeSet::new();
        let mut pairs = 0;
        let mut null = 0;
        for i in 0..word(b, 24)? {
            let row = index + 16 * i;
            if slice(b, row, 4)? != b"saps" || word(b, row + 12)? == 0 {
                continue;
            }
            let pass = ptr(b, row + 8)?;
            for pp in block(b, pass + 28, 88)? {
                for (j, imp) in block(b, pp, 330)?.enumerate() {
                    if word(b, imp + 256)? == 0xffff_ffff {
                        null += 1;
                        continue;
                    }
                    if slice(b, imp + 252, 4)? != b"xtrv" {
                        return Err(format!("pass {i}/{j} missing vertex reference"));
                    }
                    let id = word(b, imp + 256)?;
                    let r = index + 16 * (id & 65535);
                    let data = if word(b, r + 12)? == 0 { shared } else { b };
                    if slice(data, r, 4)? != b"xtrv" || word(data, r + 4)? != id {
                        return Err(format!("bad vertex reference {id:#x}"));
                    }
                    let blend = blend(b, pp + 16, imp)?;
                    let mut pixels = BTreeMap::new();
                    for ps in block(b, imp + 306, 56)? {
                        for k in [32, 40, 48] {
                            let d = self.shader(b, ps + k, Stage::Pixel)?;
                            pixels.insert(d.id, d);
                        }
                    }
                    for v in block(data, ptr(data, r + 8)?, 24)? {
                        if word(data, v + 8)? == 0 {
                            continue;
                        }
                        if let std::collections::btree_map::Entry::Vacant(e) = vertex.entry((id, v))
                        {
                            let d = self.shader(data, v + 8, Stage::Vertex)?;
                            let forms = layouts(dll, &d)?;
                            e.insert((d, forms));
                        }
                        let (vs, forms) = &vertex[&(id, v)];
                        if forms.is_empty() {
                            skipped.insert(vs.id);
                            continue;
                        }
                        for ps in pixels.values() {
                            if !ps.reads_unwritten(vs).is_empty() {
                                return Err(format!("pass {i}/{j} mismatched shader registers"));
                            }
                            for (l, layout) in forms.iter().enumerate() {
                                let desc =
                                    draw(vs.id, ps.id, layout.clone(), blend.clone(), 87, 45);
                                let label = format!("{name}/spas-{i}-{j}/{}-{}-{l}", vs.id, ps.id);
                                self.record(desc, label, name == FIRST);
                                pairs += 1;
                            }
                        }
                    }
                }
            }
        }
        println!(
            "{name}: {pairs} pass variants, {null} null VS references, {} VS without stream rules",
            skipped.len()
        );
        if !skipped.is_empty() {
            return Err(format!("unhandled vertex formats {skipped:?}"));
        }
        Ok(())
    }
}

fn particles(out: &Path) -> Res<ShaderId> {
    let families: BTreeMap<String, cache::Family> =
        serde_json::from_slice(&read(&out.join("permutations.json"))?)
            .map_err(|e| e.to_string())?;
    let p = &families
        .get("common_pc_sm50_particles")
        .ok_or("no particles")?
        .choices;
    let mut key = Vec::from(b"hn-h2/particles/v1");
    for name in ["06010f", "0501020f", "0501020f11"] {
        key.extend_from_slice(&p.get(name).ok_or("missing lit particle permutation")?.0)
    }
    Ok(ShaderId(sha256(&key).0[..16].try_into().unwrap()))
}
pub(super) fn library(game: &Path) -> Res<Vec<u8>> {
    let dll = read(&game.join("halo2.dll"))?;
    if sha256(&dll).to_string()
        != "de65b4f4fdbf3f0a5eab7431fe530da17dd815599182dfd6ae9b7e21cf171946"
    {
        return Err("unknown Halo 2 DLL".into());
    }
    Ok(dll)
}
pub fn build(game: &Path, out: &Path, text: &Path, split: Option<&Path>) -> Res<()> {
    let dll = library(game)?;
    let mut rules = Rules::default();
    let maps = game.join("h2_maps_win64_dx11");
    let shared = tags(&read(&maps.join("shared.map"))?)?;
    let all = files(&maps, "map")?;
    if all.len() != 43 || !all.contains(&maps.join(format!("{FIRST}.map"))) {
        return Err("incomplete v13 map collection".into());
    }
    for file in all {
        let name = file.file_stem().unwrap().to_string_lossy();
        let heap = tags(&read(&file)?).map_err(|e| format!("{name}: {e}"))?;
        rules
            .classic(&dll, &name, &heap, &shared)
            .map_err(|e| format!("{name}: {e}"))?;
    }
    let (fixed, _) = fixed::build(&read(text)?)?;
    let yellow = add(&mut rules.shaders, &fixed)?;
    // Embedded screen quad shaders created in 0x97fdd0 from the two
    // pointer/length pairs at 0xe1a2b0. Yellow is the fixed fallback PS.
    for (idx, stream) in [(0, 63), (1, 35)] {
        let at = 0xe182b0 + 24 * idx;
        let pos = word(&dll, at)?.checked_sub(0x80001200).ok_or("quad RVA")?;
        let vs = add(&mut rules.shaders, slice(&dll, pos, word(&dll, at + 8)?)?)?;
        rules.record(
            draw(
                vs,
                yellow,
                streams(&dll, &[stream])?,
                target(false, 2, 1, 1, 15),
                87,
                0,
            ),
            format!("fixed-yellow-{idx}"),
            true,
        );
    }
    // ui_sdr_setup.sd requires matching vs+ps defines. Bitmap has float2
    // position and UV; the simple/solid path uses compressed short2 xy.
    let families: BTreeMap<String, cache::Family> =
        serde_json::from_slice(&read(&out.join("permutations.json"))?)
            .map_err(|e| e.to_string())?;
    let ui = families.get("common_pc_sm50_ui").ok_or("no UI")?;
    let mut want = BTreeSet::new();
    for (v, p, bitmap) in [
        ("0101020405060708", "020102070818", true),
        ("01010205060c13", "02010213", false),
        ("010102040506080c", "0201020818", false),
    ] {
        let vs = *ui.choices.get(v).ok_or("UI VS")?;
        let ps = *ui.choices.get(p).ok_or("UI PS")?;
        want.extend([vs, ps]);
        let attr = |semantic: &str, format, offset| InputElement {
            semantic: semantic.to_owned(),
            format,
            index: 0,
            offset,
            slot: 0,
            per_instance: false,
            step_rate: 0,
        };
        let mut layout = vec![attr("POSITION", if bitmap { 16 } else { 38 }, 0)];
        if v.contains("0405") {
            layout.push(attr("TEXCOORD", 16, if bitmap { 8 } else { 4 }))
        }
        for (mode, t) in [
            ("opaque", target(false, 2, 1, 1, 15)),
            ("premul", target(true, 2, 6, 1, 15)),
            ("add", target(true, 2, 2, 1, 15)),
        ] {
            rules.record(
                draw(vs, ps, layout.clone(), t, 28, 0),
                format!("anniversary-ui-{mode}-{v}-{p}"),
                true,
            )
        }
    }
    let raw = read(&out.join("shaders.pack"))?;
    let mut r = Reader::new(&raw);
    while r.end().is_err() {
        let blob = r.bytes()?;
        if want.contains(&Dxbc::parse(blob)?.id) {
            add(&mut rules.shaders, blob)?;
        }
    }
    let cs = particles(out)?;
    let mut full=List{schema:1,source:"Halo 2 v13 pass references, DLL streams and anniversary UI. Inferred surface profile, no captured draws.".into(),pipelines:vec![]};
    let mut starter = List {
        schema: 1,
        source: format!("{FIRST}, fixed fallback, anniversary UI and lit particles. Static rules."),
        pipelines: vec![],
    };
    let mut pack = Writer::default();
    let mut used = BTreeSet::new();
    for (desc, name) in rules.list {
        let PipelineDesc::Render(r) = &desc else {
            return Err("render required".into());
        };
        hn_shaders::state::check(r)?;
        let vertex = Dxbc::parse(rules.shaders.get(&r.vs).ok_or("missing VS")?)?;
        let pixel = Dxbc::parse(
            rules
                .shaders
                .get(&r.ps.ok_or("missing pixel key")?)
                .ok_or("missing PS")?,
        )?;
        if vertex.stage != Stage::Vertex
            || pixel.stage != Stage::Pixel
            || !pixel.reads_unwritten(&vertex).is_empty()
        {
            return Err(format!("{name}: shader signatures disagree"));
        }
        hn_shaders::state::elements(r, &vertex)?;
        if rules.starter.contains(&desc) {
            used.insert(r.vs);
            used.extend(r.ps);
            starter.pipelines.push(Named {
                name: name.clone(),
                desc: desc.clone(),
            });
        }
        full.pipelines.push(Named { name, desc });
    }
    if let Some(dir) = split {
        full.pipelines.push(Named {
            name: "h2_particles".into(),
            desc: PipelineDesc::Compute(ComputeDesc { cs }),
        });
        return shards::split(dir, out, full, &rules.shaders);
    }
    for id in used {
        pack.bytes(&rules.shaders[&id])
    }
    save(&out.join("starter.pack"), &pack.0)?;
    json(&out.join("starter-render.json"), &starter)?;
    for list in [&mut full, &mut starter] {
        list.pipelines.push(Named {
            name: "h2_particles".into(),
            desc: PipelineDesc::Compute(ComputeDesc { cs }),
        });
    }
    println!(
        "{} distinct rules, {} starter including lit particles",
        full.pipelines.len(),
        starter.pipelines.len()
    );
    json(&out.join("pipelines.json"), &full)?;
    json(&out.join("starter.json"), &starter)
}
pub fn package(out: &Path, dir: &Path) -> Res<()> {
    let mut render = Package::read(&read(&dir.join("render.package"))?)?;
    let id = particles(out)?;
    let library = read(&dir.join("particles.metallib"))?;
    if !library.starts_with(b"MTLB") {
        return Err("missing Metal library".into());
    }
    let function = render.functions.len() as u32;
    // The native kernel uses direct buffers 0..6, textures 0..1 and sampler 0.
    // It has no translated argument tables. Use the bindings in hn-h2/gpu.rs.
    render.functions.push(Function {
        name: "h2_particles".into(),
        shader: id,
        constant_table_index: 0,
        argument_table_index: 0,
        argument_table_words: 0,
        threadgroup: [32, 1, 1],
        targets_written: 0,
        vertex_slots: 0,
        arguments: vec![],
        library,
    });
    render.entries.push(Entry {
        names: vec!["h2_particles".into()],
        desc: PipelineDesc::Compute(ComputeDesc { cs: id }),
        recipe: Recipe::Compute { function },
    });
    let package = Package::new(render.functions, render.entries)?;
    save(&dir.join("halo2.package"), &package.write())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_blend_span() {
        let mut b = [0u8; 52];
        b[0] = 6;
        b[4] = 16;
        b[10..12].copy_from_slice(&(1u16 | (5 << 9)).to_le_bytes());
        for (i, (key, value)) in [(168, 15), (168, 7), (27, 1), (19, 5), (20, 6), (171, 1)]
            .into_iter()
            .enumerate()
        {
            b[16 + 5 * i] = key;
            b[17 + 5 * i] = value;
        }
        assert_eq!(blend(&b, 0, 8).unwrap(), target(true, 5, 6, 1, 7));
        b[0] = 5;
        assert!(blend(&b, 0, 8).is_err());
    }
    #[test]
    fn tag_heap_offsets() {
        assert_eq!(ptr(&0x3264100u32.to_le_bytes(), 0).unwrap(), 0x64100);
        assert!(tags(&[0; 128]).is_err());
        assert!(block(&[255; 12], 0, 330).is_err());
    }
}

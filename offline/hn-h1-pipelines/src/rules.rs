//! File offsets for the pinned MCC release. No mapping or execution of the PE.
use super::*;
use hn_abi::pipeline::*;
use hn_shaders::{dxbc::Stage, sha256::sha256, state};
use list::{List, Named};
use serde::Serialize;

const DLL: &str = "0a12dc561780f449d3f4d0df10bb8d3bc7be7840a5beb2b236f672eb6cd42e6c";
struct Image(Vec<u8>);
impl Image {
    fn at(&self, rva: usize) -> Result<Reader<'_>> {
        let delta = match rva {
            0x1000..=0x174f170 => 0xc00,
            0x1751000..=0x1b74519 => 0x1a00,
            0x1b75000..=0x1bd51ff => 0x2400,
            _ => return Err(format!("bad CE RVA {rva:x}").into()),
        };
        Ok(Reader::new(self.0.get(rva - delta..).ok_or("short DLL")?))
    }
    // 229340 clears six words then dispatches through two indexed tables.
    // Each case consists solely of immediate stores to that record and RET.
    fn view_formats(&self) -> Result<Vec<[u32; 6]>> {
        let mut indices = self.at(0x2296e8)?;
        let jumps = self.words(0x229680, 26)?;
        let mut result = Vec::new();
        for _ in 0..55 {
            let entry = *jumps
                .get(usize::from(indices.u8()?))
                .ok_or("unknown view format case")?;
            let mut code = self.at(entry as usize)?;
            let mut record = [0; 6];
            loop {
                let byte = code.u8()?;
                if byte == 0xc3 {
                    break;
                }
                if byte != 0xc7 {
                    return Err("unexpected format instruction".into());
                }
                let offset = match code.u8()? {
                    2 => 0,
                    0x42 => code.u8()?,
                    _ => return Err("unexpected format destination".into()),
                };
                if offset % 4 != 0 || offset > 20 {
                    return Err("bad view format offset".into());
                }
                record[usize::from(offset / 4)] = code.u32()?;
            }
            result.push(record);
        }
        Ok(result)
    }
    fn string(&self, va: u64) -> Result<String> {
        let mut r = self.at(va.checked_sub(0x180000000).ok_or("bad string address")? as usize)?;
        let mut bytes = vec![];
        for _ in 0..128 {
            let b = r.u8()?;
            if b == 0 {
                return Ok(String::from_utf8(bytes)?);
            }
            bytes.push(b);
        }
        Err("unterminated CE name".into())
    }
    fn words(&self, rva: usize, count: usize) -> Result<Vec<u32>> {
        let mut r = self.at(rva)?;
        Ok((0..count)
            .map(|_| r.u32())
            .collect::<std::result::Result<_, _>>()?)
    }
    fn layout(&self, rva: usize, count: usize) -> Result<Vec<InputElement>> {
        let mut r = self.at(rva)?;
        (0..count)
            .map(|_| {
                Ok(InputElement {
                    semantic: self.string(r.u64()?)?,
                    index: r.u32()?,
                    format: r.u32()?,
                    slot: r.u32()?,
                    offset: r.u32()?,
                    per_instance: match r.u32()? {
                        0 => false,
                        1 => true,
                        _ => return Err("invalid input class".into()),
                    },
                    step_rate: r.u32()?,
                })
            })
            .collect()
    }
}

#[derive(Serialize)]
pub struct Effect {
    pub name: String,
    pub vertex: Option<usize>,
    pub techniques: Vec<Vec<ShaderId>>,
}
// b11c23..b11c5f loads 138 records by index, followed by three bare PS.
// b104b7 selects 32-byte records. b1051f and b11e64 use 80-byte techniques,
// each with up to three 24-byte passes. c4d38e reads the VS from record +8.
fn effects(image: &Image, bytes: &[u8]) -> Result<Vec<Effect>> {
    let mut src = Reader::new(bytes);
    if src.raw(4)? != b"SH02" {
        return Err("wrong effect version".into());
    }
    let mut effects = vec![];
    for i in 0..138 {
        let mut row = image.at(0x1b7c290 + 32 * i + 8)?;
        let vertex = match row.u64()? {
            0xffffffff => None,
            v if v < 65 => Some(v as usize),
            _ => return Err("bad vertex selector".into()),
        };
        let name = image.string(row.u64()?)?;
        let mut data = Reader::new(src.bytes()?);
        let techniques = data.list(|r| {
            r.list(|r| {
                let s = Dxbc::parse(r.bytes()?)?;
                if s.stage != Stage::Pixel {
                    return Err("non-pixel effect".into());
                }
                Ok(s.id)
            })
        })?;
        data.end()?;
        if techniques.is_empty() || techniques.iter().any(|p| !(1..=3).contains(&p.len())) {
            return Err("bad effect passes".into());
        }
        effects.push(Effect {
            name,
            vertex,
            techniques,
        });
    }
    Ok(effects)
}

fn matches_layout(v: &Dxbc, layout: &[InputElement]) -> bool {
    v.inputs.len() == layout.len()
        && v.inputs
            .iter()
            .zip(layout)
            .all(|(p, e)| p.semantic.eq_ignore_ascii_case(&e.semantic) && p.index == e.index)
}

#[derive(Serialize)]
pub struct Rules {
    dll: &'static str,
    pub layouts: BTreeMap<u32, Vec<InputElement>>,
    pub effects: Vec<Effect>,
    pub generic_vs: Vec<Vec<u16>>,
    pub blend_src: Vec<u32>,
    pub blend_dst: Vec<u32>,
    pub blend_op: Vec<u32>,
    pub vertices: Vec<ShaderId>,
    pub pixels: Vec<ShaderId>,
    targets: Vec<(String, u32)>,
    // (D3DRS selector, destination RVA, writer RVA, dirty byte RVA)
    state_writes: Vec<(u32, usize, usize, usize)>,
    anniversary_tables: BTreeMap<&'static str, Vec<u32>>,
    anniversary_semantics: Vec<String>,
    anniversary_formats: Vec<[u32; 6]>,
    pub anniversary_rgb: Vec<(u32, u32, u32)>,
    pub anniversary_alpha: Vec<(u32, u32)>,
}

// 202e69 and 202f9e switch independently on bytes 40 and 41 of the
// incoming state. These are D3D11 blend factors and operations.
fn rgb(rva: u32) -> Result<(u32, u32, u32)> {
    Ok(match rva {
        0x202e84 => (1, 2, 1),
        0x202ef5 => (1, 1, 1),
        0x202e76 => (2, 1, 1),
        0x202e9a => (5, 6, 1),
        0x202eb4 => (5, 2, 1),
        0x202ece => (2, 2, 1),
        0x202edb => (10, 2, 1),
        0x202f07 => (2, 6, 1),
        0x202f11 => (1, 3, 1),
        0x202f24 => (6, 5, 1),
        0x202f3b => (5, 2, 5),
        0x202f4e => (5, 2, 4),
        0x202f56 => (5, 2, 3),
        0x202f60 => (10, 1, 1),
        0x202f73 => (2, 16, 1),
        _ => return Err("unknown Anniversary RGB case".into()),
    })
}
fn alpha_factors(rva: u32) -> Result<(u32, u32)> {
    Ok(match rva {
        0x202fb5 => (1, 2),
        0x202ffd => (1, 1),
        0x202fab => (2, 1),
        0x202fc7 => (5, 6),
        0x202fd9 => (5, 2),
        0x202feb => (2, 2),
        0x203007 => (2, 6),
        0x203019 => (1, 5),
        0x20302b => (8, 1),
        _ => return Err("unknown Anniversary alpha case".into()),
    })
}
fn shaders(path: &Path, stage: Stage, n: usize) -> Result<Vec<ShaderId>> {
    let data = fs::read(path)?;
    let mut r = Reader::new(&data);
    let mut ids = vec![];
    for _ in 0..n {
        let shader = Dxbc::parse(r.bytes()?)?;
        if shader.stage != stage {
            return Err("wrong CE shader stage".into());
        }
        ids.push(shader.id);
    }
    r.end()?;
    Ok(ids)
}
impl Rules {
    pub fn read(root: &Path) -> Result<Self> {
        let image = Image(fs::read(root.join("halo1.dll"))?);
        if sha256(&image.0).to_string() != DLL {
            return Err("unrecognized halo1.dll".into());
        }
        // bf6cd4..bf6eac. Eleven CreateInputLayout calls, nine distinct signatures.
        let mut layouts = BTreeMap::new();
        for (slot, rva, n) in [
            (0, 0x18a2cf0, 5),
            (2, 0x18a2f00, 7),
            (4, 0x18a2c00, 7),
            (6, 0x18a2b50, 3),
            (7, 0x18a2b50, 3),
            (8, 0x18a2b50, 3),
            (9, 0x18a2bc0, 2),
            (10, 0x18a2e00, 3),
            (11, 0x18a2da0, 3),
            (16, 0x18a2a60, 4),
            (17, 0x18a2e70, 4),
        ] {
            layouts.insert(slot, image.layout(rva, n)?);
        }
        let mut targets = vec![];
        for i in 0..10 {
            let mut row = image.at(0x1b85e60 + i * 48)?;
            let name = image.string(row.u64()?)?;
            row.raw(8)?;
            targets.push((name, row.u32()?));
        }
        let mut state_writes = vec![];
        for i in 0..30 {
            let mut row = image.at(0x1b85830 + i * 40)?;
            let rva = |va: u64| {
                va.checked_sub(0x180000000)
                    .map(|v| v as usize)
                    .ok_or("bad state address")
            };
            let key = row.u64()? as u32;
            let dest = rva(row.u64()?)?;
            let writer = rva(row.u64()?)?;
            row.u64()?;
            state_writes.push((key, dest, writer, rva(row.u64()?)?));
        }
        // 22de40..22de76 maps each four-byte vertex field. 2031f5..203482
        // interprets packed depth, cull and front/back stencil selectors.
        let mut anniversary_tables = BTreeMap::new();
        for (name, rva, n) in [
            ("attribute", 0x17fb8a8, 11),
            ("depth", 0x17f9f18, 5),
            ("cull", 0x17f9f58, 3),
            ("stencil_op", 0x17f9f40, 6),
            ("stencil_compare", 0x17f9cf8, 5),
        ] {
            anniversary_tables.insert(name, image.words(rva, n)?);
        }
        let mut semantics = image.at(0x17fb8e8)?;
        let mut anniversary_semantics = vec![];
        for _ in 0..7 {
            anniversary_semantics.push(image.string(semantics.u64()?)?)
        }
        let mut table = image.at(0x18c9860)?;
        let mut generic_vs = vec![];
        for _ in 0..18 {
            let mut row = vec![];
            for _ in 0..6 {
                row.push(u16::from_le_bytes(table.raw(2)?.try_into()?));
            }
            generic_vs.push(row);
        }
        Ok(Self {
            dll: DLL,
            generic_vs,
            blend_src: image.words(0x1887d88, 8)?,
            blend_dst: image.words(0x1887d58, 8)?,
            blend_op: image.words(0x1887d30, 8)?,
            layouts,
            targets,
            state_writes,
            anniversary_tables,
            anniversary_semantics,
            anniversary_formats: image.view_formats()?,
            anniversary_rgb: image
                .words(0x203520, 15)?
                .into_iter()
                .map(rgb)
                .collect::<Result<_>>()?,
            anniversary_alpha: image
                .words(0x20355c, 9)?
                .into_iter()
                .map(alpha_factors)
                .collect::<Result<_>>()?,
            effects: effects(&image, &fs::read(root.join("shaders/fx.bin"))?)?,
            vertices: shaders(&root.join("shaders/vsh.bin"), Stage::Vertex, 65)?,
            pixels: shaders(&root.join("shaders/psh.bin"), Stage::Pixel, 8)?,
        })
    }
    pub fn layout(&self, v: &Dxbc) -> Result<Vec<InputElement>> {
        // Slot 10 and 8 have identical semantic names. The packed texture
        // coordinate in slot 10 is a float4, unlike the float2 in slot 8.
        let packed = v
            .inputs
            .iter()
            .any(|p| p.semantic.eq_ignore_ascii_case("TEXCOORD") && p.mask == 15);
        self.layouts
            .iter()
            .find(|(slot, l)| matches_layout(v, l) && (**slot == 10) == packed)
            .map(|(_, l)| l.clone())
            .ok_or_else(|| format!("no DLL input layout for {} {:?}", v.id, v.inputs).into())
    }
}

#[derive(Serialize)]
struct Draw {
    name: &'static str,
    target: usize,
    vertex: usize,
    pixel: ShaderId,
    // State set explicitly at each site. Unmentioned dynamic state is inherited.
    blend: Option<(u32, u32)>,
    write_mask: u32,
    depth_test: bool,
    cull: u32,
}

impl Rules {
    fn draws(&self) -> Result<Vec<Draw>> {
        let pass = |i: usize, name: &str| -> Result<ShaderId> {
            let e = &self.effects[i];
            if e.name != name || e.techniques.len() != 1 {
                return Err(format!("unexpected CE effect {i}").into());
            }
            Ok(e.techniques[0][0])
        };
        let sensor = pass(122, "screen_clr_const")?;
        // b3d8c4 writes the cached states. b3db28 mirrors RGB factors to alpha
        // (b3daf4), mirrors front stencil to back and binds all dirty states.
        // b51670 -> aeb00 -> 1dbe50: target > 2 binds no depth surface.
        // bf5f08 binds strip topology and issues Draw(4,0).
        Ok(vec![
            Draw {
                name: "shadow-convolve-c4ddd5",
                target: 4,
                vertex: 0,
                pixel: pass(45, "shadow_convolve")?,
                blend: None,
                write_mask: 7,
                depth_test: false,
                cull: 3,
            },
            Draw {
                name: "water-convolve-c0fa23",
                target: 8,
                vertex: 0,
                pixel: pass(104, "transparent_water_bumpmap_convolution")?,
                blend: None,
                write_mask: 7,
                depth_test: false,
                cull: 3,
            },
            // c4ecb0 sets RT 5, slot 8 and VS 35. c4ef88 and c4f10c consume
            // that setup; unlike the table's nominal VS 36 the call binds 35.
            Draw {
                name: "sensor-add-c4f0e9",
                target: 5,
                vertex: 35,
                pixel: sensor,
                blend: Some((2, 2)),
                write_mask: 7,
                depth_test: false,
                cull: 3,
            },
            Draw {
                name: "sensor-modulate-c4f3f2",
                target: 5,
                vertex: 35,
                pixel: self.pixels[3],
                blend: Some((2, 5)),
                write_mask: 7,
                depth_test: false,
                cull: 3,
            },
            Draw {
                name: "sensor-fade-c4f53e",
                target: 5,
                vertex: 35,
                pixel: sensor,
                blend: Some((1, 5)),
                write_mask: 7,
                depth_test: false,
                cull: 3,
            },
        ])
    }
    fn draw(&self, d: &Draw) -> Result<Named> {
        let (src, dst) = d.blend.unwrap_or((2, 1));
        let r = RenderDesc {
            vs: self.vertices[d.vertex],
            hs: None,
            ds: None,
            ps: Some(d.pixel),
            input_layout: self.layouts[&8].clone(),
            topology: 5,
            rtv_formats: vec![self.targets[d.target].1],
            dsv_format: 0,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![BlendTarget {
                    enable: d.blend.is_some(),
                    src,
                    dst,
                    op: 1,
                    src_alpha: src,
                    dst_alpha: dst,
                    op_alpha: 1,
                    write_mask: d.write_mask,
                }],
            },
            depth_output: DepthOutput::Metal,
        };
        state::check(&r)?;
        Ok(Named {
            name: d.name.into(),
            desc: PipelineDesc::Render(Box::new(r)),
        })
    }
}

pub fn generate(
    root: &Path,
    pack: &Pack,
    families: &BTreeMap<String, anniversary::Family>,
    text: &hn_shaders::texts::TextShaders,
    surfaces: &generic::Surfaces,
) -> Result<(List, List, Vec<u8>)> {
    let rules = Rules::read(root)?;
    let draws = rules.draws()?;
    let mut pipelines = vec![];
    for draw in &draws {
        pipelines.push(rules.draw(draw)?)
    }
    generic_draws(&rules, surfaces, &mut pipelines)?;
    let conditional = pipelines.len() - draws.len();
    let mut probes = BTreeSet::new();
    for shader in text.shaders() {
        let v = Dxbc::parse(shader)?;
        let layout = rules.layout(&v)?;
        let mut desc = list::render(&v, None)?;
        if let PipelineDesc::Render(r) = &mut desc {
            r.input_layout = layout;
            r.dsv_format = 0;
        }
        probes.insert((v.id, desc));
    }
    for (id, desc) in probes {
        pipelines.push(Named {
            name: format!("layout-only-{id}"),
            desc,
        });
    }
    println!(
        "{} draw sites, {conditional} conditional descriptions, {} layout probes, {} effects, {} SDC requests",
        draws.len(),
        text.len(),
        rules.effects.len(),
        families.values().map(|f| f.requests()).sum::<usize>()
    );
    for p in &pipelines {
        if let PipelineDesc::Render(r) = &p.desc {
            state::check(r)?;
            let v = Dxbc::parse(pack.get(&r.vs).ok_or("missing rule vertex")?)?;
            state::elements(r, &v)?;
            if let Some(id) = r.ps
                && !Dxbc::parse(pack.get(&id).ok_or("missing rule pixel")?)?
                    .reads_unwritten(&v)
                    .is_empty()
            {
                return Err(format!("{}: unmatched stages", p.name).into());
            }
        }
    }
    let fixed = List {
        schema: 1,
        source: "CE static draw paths and nine layout probes. Partial, inherited state not traced."
            .into(),
        pipelines,
    };
    let all = validation(pack, families, &rules, &fixed)?;
    let evidence = serde_json::to_vec(&(rules, draws, families, surfaces))?;
    Ok((fixed, all, evidence))
}

// Build one *test* for every remaining shader. Never treat these as observed
// draws. In particular, the two independent Anniversary stage dictionaries
// have no field for the selected material, buffer packing, or render target.
fn validation(
    pack: &Pack,
    families: &BTreeMap<String, anniversary::Family>,
    rules: &Rules,
    draws: &List,
) -> Result<List> {
    let code = pack
        .iter()
        .map(|(&id, b)| Ok((id, Dxbc::parse(b)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut emitted = BTreeSet::new();
    let mut entries = BTreeMap::new();
    let mut add = |name: String, desc: PipelineDesc| {
        if let PipelineDesc::Render(r) = &desc {
            emitted.insert(r.vs);
            emitted.extend(r.ps);
        }
        entries
            .entry(state::canonical(&desc))
            .or_insert(Named { name, desc });
    };
    for draw in &draws.pipelines {
        add(draw.name.clone(), draw.desc.clone())
    }
    let mut sdc = BTreeSet::<ShaderId>::new();
    let mut pairs = BTreeMap::new();
    for (name, family) in families {
        for [vs, ps] in family.groups().into_values() {
            sdc.extend(&vs);
            sdc.extend(&ps);
            for &p in &ps {
                if let Some(&v) = vs.iter().find(|v| list::feeds(&code[v], &code[&p])) {
                    pairs.entry(p).or_insert((name, v, p));
                } else if name == "common_pc_sm50_decal"
                    && let Some(&v) = vs
                        .iter()
                        .find(|v| code[&p].reads_unwritten(&code[v]).is_empty())
                {
                    if !pairs.contains_key(&p) {
                        println!("SDC decal register-only probe for {p}");
                    }
                    pairs.entry(p).or_insert((name, v, p));
                }
            }
            for &v in &vs {
                if let Some(&p) = ps.iter().find(|p| list::feeds(&code[&v], &code[p])) {
                    pairs.entry(v).or_insert((name, v, p));
                }
            }
        }
    }
    println!(
        "{} Anniversary shader IDs have a same-family macro-compatible partner out of {}",
        pairs.len(),
        sdc.len()
    );
    for (_, (name, v, p)) in pairs {
        add(
            format!("probe-{name}-{v}-{p}"),
            list::render(&code[&v], Some(&code[&p]))?,
        );
    }
    let mut selected = BTreeSet::new();
    for e in &rules.effects {
        for &p in e.techniques.iter().flatten() {
            let indices: Vec<_> = match e.vertex {
                Some(i) => vec![i],
                None => match e.name.as_str() {
                    "screen_fog" | "screen_flash" => vec![35, 36],
                    "transparent_glass_tint" => vec![55, 56],
                    _ => vec![25, 26, 28, 29],
                },
            };
            for i in indices {
                let v = rules.vertices[i];
                if !code[&p].reads_unwritten(&code[&v]).is_empty() {
                    continue;
                }
                selected.insert(p);
                let mut desc = list::render(&code[&v], Some(&code[&p]))?;
                if let PipelineDesc::Render(r) = &mut desc {
                    r.input_layout = rules.layout(&code[&v])?;
                    r.rtv_formats = vec![rules.targets[1].1];
                }
                add(format!("probe-classic-{}-{i}-{p}", e.name), desc);
            }
        }
    }
    println!(
        "{} distinct effect pixels with table or model/screen candidate",
        selected.len()
    );
    let mut unpaired = 0;
    for (&id, p) in &code {
        if emitted.contains(&id) || p.stage != Stage::Pixel {
            continue;
        }
        if sdc.contains(&id) {
            return Err(format!("no Anniversary partner for {id}").into());
        }
        let Some(v) = rules
            .vertices
            .iter()
            .filter_map(|v| code.get(v))
            .find(|v| list::feeds(v, p))
        else {
            unpaired += 1;
            if unpaired <= 10 {
                println!("no partner {id}");
            }
            continue;
        };
        let mut desc = list::render(v, Some(p))?;
        if let PipelineDesc::Render(r) = &mut desc {
            r.input_layout = rules.layout(v)?;
            r.rtv_formats = vec![87];
        }
        emitted.insert(v.id);
        emitted.insert(id);
        entries.entry(state::canonical(&desc)).or_insert(Named {
            name: format!("probe-classic-{id}"),
            desc,
        });
    }
    if unpaired > 0 {
        return Err(format!("{unpaired} pixels need partners").into());
    }
    for (&id, v) in &code {
        if emitted.contains(&id) {
            continue;
        }
        if v.stage != Stage::Vertex {
            return Err("unexpected unpaired stage".into());
        }
        let mut desc = list::render(v, None)?;
        if !sdc.contains(&id)
            && let PipelineDesc::Render(r) = &mut desc
        {
            r.input_layout = rules.layout(v)?;
        }
        entries.entry(state::canonical(&desc)).or_insert(Named {
            name: format!("probe-vertex-{id}"),
            desc,
        });
    }
    Ok(List {
        schema: 1,
        source: "CE static rules plus offline probes. Probe descriptors are not established game states.".into(),
        pipelines: entries.into_values().collect(),
    })
}

// d46078..d4616b and d46642..d4664c: combine the actual map key with
// the initialized world and skinned mesh streams. The pixel lookup at
// d4c48b uses the same 232-byte key (c4b388). Target and depth view are
// inherited, so these are conditional on the bound surfaces.
fn generic_draws(
    rules: &Rules,
    maps: &generic::Surfaces,
    pipelines: &mut Vec<Named>,
) -> Result<()> {
    let surfaces = maps.values().flatten().copied().collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    for s in surfaces {
        let i = s.blend;
        let (src, dst, op) = (rules.blend_src[i], rules.blend_dst[i], rules.blend_op[i]);
        let alpha = |n| match n {
            3 => 5,
            4 => 6,
            9 => 7,
            10 => 8,
            _ => n,
        };
        let mut used = false;
        for slot in [0, 4] {
            let vertex = rules.generic_vs[slot][s.selector];
            if vertex == u16::MAX {
                continue;
            }
            used = true;
            for depth in [40, 45] {
                let desc = PipelineDesc::Render(Box::new(RenderDesc {
                    vs: rules.vertices[vertex as usize],
                    hs: None,
                    ds: None,
                    ps: Some(s.pixel),
                    input_layout: rules.layouts[&(slot as u32)].clone(),
                    topology: 4,
                    rtv_formats: vec![rules.targets[1].1],
                    dsv_format: depth,
                    sample_count: 1,
                    sample_mask: u32::MAX,
                    blend: Blend {
                        alpha_to_coverage: false,
                        independent: false,
                        targets: vec![BlendTarget {
                            enable: true,
                            src,
                            dst,
                            op,
                            src_alpha: alpha(src),
                            dst_alpha: alpha(dst),
                            op_alpha: op,
                            write_mask: 7,
                        }],
                    },
                    depth_output: DepthOutput::Metal,
                }));
                if seen.insert(state::canonical(&desc)) {
                    pipelines.push(Named {
                        name: format!("conditional-sotr-{}-vs{vertex}-b{i}-d{depth}", s.pixel),
                        desc,
                    });
                }
            }
        }
        if !used {
            return Err("no generic stream".into());
        }
    }
    Ok(())
}

pub fn audit(archive: &Path, all: &List, pack: &Pack) -> Result<()> {
    let package = hn_h1_pipelines::master(archive)?;
    hn_h1_pipelines::verify(archive, &package)?;
    let actual = package
        .entries
        .iter()
        .flat_map(|e| e.names.iter().map(|name| (name, &e.desc)))
        .collect::<BTreeMap<_, _>>();
    let ids = package
        .functions
        .iter()
        .map(|f| f.shader)
        .collect::<BTreeSet<_>>();
    if (
        actual.len(),
        package.entries.len(),
        package.functions.len(),
        ids.len(),
    ) != (9152, 9152, 8787, 8784)
        || !ids.iter().eq(pack.keys())
        || actual.len() != all.pipelines.len()
    {
        return Err("archive inventory differs".into());
    }
    for p in &all.pipelines {
        if actual.get(&p.name).copied() != Some(&state::canonical(&p.desc)) {
            return Err(format!("CE description differs: {}", p.name).into());
        }
    }
    println!(
        "Archive matches all {} names and descriptions, {} unique shader IDs",
        actual.len(),
        ids.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "needs HN_CE_FULL_ARCHIVE and HN_CE_OUTPUT, made by H1.zsh"]
    fn pinned_draws_and_map_coverage() -> Result<()> {
        let dir = std::env::var_os("HN_CE_FULL_ARCHIVE").ok_or("HN_CE_FULL_ARCHIVE is not set")?;
        let dir = Path::new(&dir);
        let data = fs::read(dir.join("pipelines.json"))?;
        let list: List = serde_json::from_slice(&data)?;
        let maps: BTreeMap<String, BTreeSet<ShaderId>> = serde_json::from_slice(&fs::read(
            Path::new(&std::env::var_os("HN_CE_OUTPUT").ok_or("missing CE output")?)
                .join("maps.json"),
        )?)?;
        let mut layouts = BTreeSet::new();
        let mut pixels = BTreeSet::new();
        let mut sites = BTreeSet::new();
        let mut generics = 0;
        for p in &list.pipelines {
            let PipelineDesc::Render(r) = &p.desc else {
                return Err("non-render".into());
            };
            state::check(r)?;
            if p.name.starts_with("layout-only-") {
                assert!(r.ps.is_none() && r.rtv_formats.is_empty());
                layouts.insert(&r.input_layout);
                continue;
            }
            assert_eq!(r.rtv_formats, [87]);
            let blend = &r.blend.targets[0];
            assert_eq!(blend.write_mask, 7);
            if p.name.starts_with("conditional-sotr-") {
                generics += 1;
                assert!(blend.enable && matches!(r.dsv_format, 40 | 45));
                assert!(matches!(r.input_layout.len(), 5 | 7));
                pixels.insert(r.ps.ok_or("generic pixel")?);
            } else {
                assert!(r.ps.is_some() && r.dsv_format == 0 && r.topology == 5);
                assert_eq!(
                    r.input_layout
                        .iter()
                        .map(|e| (e.format, e.offset))
                        .collect::<Vec<_>>(),
                    [(6, 0), (87, 12), (16, 16)]
                );
                if p.name.starts_with("sensor-") {
                    assert!(blend.enable)
                } else {
                    assert!(!blend.enable)
                }
                sites.insert(&p.name);
            }
        }
        assert_eq!(
            (sites.len(), generics, layouts.len(), maps.len()),
            (5, 258, 9, 30)
        );
        assert_eq!(pixels, maps.into_values().flatten().collect());
        Ok(())
    }
}

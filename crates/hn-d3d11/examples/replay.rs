//! Repeats Job 3's captured draws through our own `ID3D11Device` and `ID3D11DeviceContext`, called through their method
//! tables as the game calls them. Opens no window. Pipelines come from the ready-built archive only.
//!
//! replay draws ARCHIVE_DIR CAPTURES_DIR OUT_DIR [CAPTURE]
//!   Every draw alone: targets as they were, the draw, targets copied back. OUT_DIR gets what
//!   `tools/step0-shaders/compare.py` reads.
//! replay chains ARCHIVE_DIR CAPTURES_DIR [CAPTURE]
//!   Draws with the same kind of targets one after the other on one picture, three ways. In one pass, as the game does.
//!   In one pass with every setting taken away and given back before each draw: equal in every byte, or our layer skipped
//!   something it should have passed on. Each in a pass and a submission of its own: the same pixels counted, the same
//!   depth and stencil, and colors that differ in fewer than 1 of 1000 pixels. They do differ in a few, because Apple's
//!   GPUs shade only what ends up visible in a pass.
//!
//! Exit code 0 only if every draw was repeated (and, for chains, everything was equal).
#[path = "../tests/game/mod.rs"]
mod game;

use game::{Game, at, buffer, ctx, dev, open_archive, room, texture};
use hn_d3d11::{abi::*, archive::sha256};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::CString,
    path::Path,
    process::ExitCode,
};

type Res<T> = Result<T, String>;

// Job 3's files, as `referee/draw-states.schema.md` describes them.
#[derive(Deserialize)]
struct States {
    states: Vec<State>,
    input_layouts: Vec<Layout>,
}
#[derive(Deserialize)]
struct Layout {
    signature_shader: String,
    elements: Vec<Element>,
}
#[derive(Deserialize)]
struct Element {
    semantic: String,
    index: u32,
    format: u32,
    slot: u32,
    offset: u32,
    per_instance: bool,
    step_rate: u32,
}
#[derive(Deserialize)]
struct State {
    id: u32,
    topology: Option<u32>,
    input_layout: Option<usize>,
    vertex: Option<String>,
    pixel: Option<String>,
    rasterizer: Option<Rasterizer>,
    blend: Option<Blend>,
    depth_stencil: Option<DepthStencil>,
    #[serde(default)]
    targets: Vec<Option<Target>>,
    depth_target: Option<Target>,
}
#[derive(Deserialize)]
struct Target {
    view_format: u32,
}
#[derive(Deserialize)]
struct Rasterizer {
    fill: u32,
    cull: u32,
    front_ccw: bool,
    depth_bias: i32,
    depth_bias_clamp: f32,
    slope_bias: f32,
    depth_clip: bool,
    scissor: bool,
    multisample: bool,
    line_aa: bool,
}
#[derive(Deserialize)]
struct Blend {
    alpha_to_coverage: bool,
    independent: bool,
    targets: Vec<BlendTarget>,
}
#[derive(Deserialize)]
struct BlendTarget {
    enable: bool,
    src: u32,
    dst: u32,
    op: u32,
    src_alpha: u32,
    dst_alpha: u32,
    op_alpha: u32,
    write_mask: u8,
}
#[derive(Deserialize)]
struct DepthStencil {
    depth_enable: bool,
    depth_write: bool,
    depth_func: u32,
    stencil_enable: bool,
    read_mask: u8,
    write_mask: u8,
    front: Face,
    back: Face,
}
#[derive(Deserialize)]
struct Face {
    fail: u32,
    depth_fail: u32,
    pass: u32,
    func: u32,
}
#[derive(Deserialize)]
struct Sample {
    state: u32,
    tick: u32,
    call: u32,
    arguments: Vec<u64>,
    vertex_buffers: Vec<VertexBuffer>,
    index_buffer: Option<IndexBuffer>,
    viewports: Vec<[f32; 6]>,
    scissors: Vec<[i32; 4]>,
    blend_factor: [f32; 4],
    sample_mask: u32,
    stencil_ref: u32,
    vertex_stage: Stage,
    pixel_stage: Stage,
    before: Targets,
    changed: bool,
}
#[derive(Deserialize)]
struct VertexBuffer {
    slot: u32,
    stride: u32,
    offset: u32,
    data: Resource,
}
#[derive(Deserialize)]
struct IndexBuffer {
    format: u32,
    offset: u32,
    data: Resource,
}
#[derive(Deserialize)]
struct Stage {
    constants: Vec<Constants>,
    textures: Vec<View>,
    samplers: Vec<Sampler>,
}
#[derive(Deserialize)]
struct Constants {
    slot: u32,
    first_constant: u64,
    data: Resource,
}
#[derive(Deserialize)]
struct View {
    slot: u32,
    view_format: u32,
    dimension: u32,
    range: [u32; 4],
    data: Resource,
}
#[derive(Deserialize)]
struct Sampler {
    slot: u32,
    filter: u32,
    address: [u32; 3],
    lod_bias: f32,
    anisotropy: u32,
    compare: u32,
    border: [f32; 4],
    min_lod: f32,
    max_lod: f32,
}
#[derive(Deserialize)]
struct Targets {
    color: Vec<Option<Resource>>,
    depth: Option<Resource>,
}
#[derive(Deserialize, Default)]
struct Resource {
    #[serde(default)]
    kind: String,
    error: Option<String>,
    #[serde(default)]
    structure_stride: u32,
    #[serde(default)]
    misc: u32,
    #[serde(default)]
    blob: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    depth: u32,
    #[serde(default)]
    mips: u32,
    #[serde(default)]
    array: u32,
    #[serde(default)]
    format: u32,
    #[serde(default)]
    bind: u32,
    #[serde(default)]
    parts: Vec<Part>,
}
#[derive(Deserialize)]
struct Part {
    row_pitch: u32,
    depth_pitch: u32,
    blob: String,
}

#[derive(serde::Serialize)]
struct Output {
    name: String,
    format: u32,
    width: u32,
    height: u32,
    ours: String,
}
#[derive(serde::Serialize)]
struct Record {
    draw: String,
    pipeline: String,
    state: u32,
    tick: u32,
    changed: bool,
    failed: Option<String>,
    targets: Vec<Output>,
}

fn json<T: serde::de::DeserializeOwned>(path: &Path) -> Res<T> {
    let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&raw).map_err(|e| format!("{}: {e}", path.display()))
}

/// A target of ours: the texture, its view, and what it is.
struct Bound {
    slot: usize,
    texture: u64,
    view: u64,
    desc: Texture2DDesc,
    format: u32,
}

struct Player<'a> {
    game: &'a mut Game,
    dir: std::path::PathBuf,
    blobs: HashMap<String, Vec<u8>>,
    /// Objects made once for equal contents, as the game does with its own.
    made: HashMap<String, u64>,
    /// Chains use one buffer again and again, as the game does.
    reuse: bool,
    turn: usize,
}

impl Player<'_> {
    fn blob(&mut self, id: &str) -> Res<Vec<u8>> {
        if let Some(b) = self.blobs.get(id) {
            return Ok(b.clone());
        }
        let path = self.dir.join(format!("blobs/{id}.bin"));
        let raw = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if sha256(&raw) != id {
            return Err(format!("{}: damaged", path.display()));
        }
        if raw.len() < 1 << 20 {
            self.blobs.insert(id.into(), raw.clone());
        }
        Ok(raw)
    }

    fn once(&mut self, key: String, make: impl FnOnce(&mut Self) -> Res<u64>) -> Res<u64> {
        if let Some(o) = self.made.get(&key) {
            return Ok(*o);
        }
        let o = make(self)?;
        self.made.insert(key, o);
        Ok(o)
    }

    /// A buffer with captured contents. Constants are written by `Map`, as the game does; the others take turns between
    /// a dynamic buffer, a fixed one, and one that is filled by `UpdateSubresource`.
    fn data(&mut self, r: &Resource, what: &str, bind: u32) -> Res<u64> {
        if let Some(e) = &r.error {
            return Err(format!("not captured: {e}"));
        }
        let bytes = self.blob(&r.blob)?;
        let len = bytes.len() as u32;
        let shape = |usage, cpu| BufferDesc {
            usage,
            cpu,
            misc: r.misc,
            stride: r.structure_stride,
            ..buffer(len, bind)
        };
        let way = if bind == BIND_CONSTANT || self.reuse {
            0
        } else {
            self.turn % 3
        };
        self.turn += 1;
        if way == 1 {
            return self.once(format!("fixed {} {bind}", r.blob), |p| {
                Ok(p.game.buffer(shape(IMMUTABLE, 0), Some(&bytes)))
            });
        }
        if way == 2 {
            return self.once(format!("updated {} {bind}", r.blob), |p| {
                let b = p.game.buffer(shape(DEFAULT, 0), None);
                p.game
                    .context(ctx::UPDATE, &[b, 0, 0, at(&bytes[..]), 0, 0]);
                Ok(b)
            });
        }
        let key = format!(
            "dynamic {what} {len} {bind} {} {}",
            r.misc, r.structure_stride
        );
        let b = self.once(key, |p| Ok(p.game.buffer(shape(DYNAMIC, 0x10000), None)))?;
        self.game.write(b, MAP_WRITE_DISCARD, 0, &bytes);
        Ok(b)
    }

    fn texture_from(&mut self, r: &Resource, bind: u32) -> Res<(u64, Texture2DDesc)> {
        if let Some(e) = &r.error {
            return Err(format!("not captured: {e}"));
        }
        let parts = r
            .parts
            .iter()
            .map(|p| self.blob(&p.blob))
            .collect::<Res<Vec<_>>>()?;
        let entry = |(p, b): (&Part, &Vec<u8>)| SubresourceData {
            data: b.as_ptr() as u64,
            row: p.row_pitch,
            slice: p.depth_pitch,
        };
        let data: Vec<_> = r.parts.iter().zip(&parts).map(entry).collect();
        if data.len() != (r.mips * r.array.max(1)) as usize {
            return Err(format!("{} parts", data.len()));
        }
        let desc = Texture2DDesc {
            mips: r.mips,
            array: r.array.max(1),
            misc: r.misc,
            ..texture(r.width, r.height, r.format, bind)
        };
        if r.kind == "texture3d" {
            let desc = Texture3DDesc {
                width: r.width,
                height: r.height,
                depth: r.depth,
                mips: r.mips,
                format: r.format,
                usage: DEFAULT,
                bind: BIND_SHADER,
                cpu: 0,
                misc: 0,
            };
            let t = self
                .game
                .create(dev::TEXTURE_3D, &[at(&desc), at(&data[..])]);
            return Ok((t, texture(r.width, r.height, r.format, bind)));
        }
        Ok((
            self.game
                .create(dev::TEXTURE_2D, &[at(&desc), at(&data[..])]),
            desc,
        ))
    }

    fn shader(&mut self, sha: &str, method: usize) -> Res<u64> {
        let code = self.code(sha)?;
        self.once(format!("shader {sha}"), |p| {
            Ok(p.game
                .create(method, &[at(&code[..]), code.len() as u64, 0]))
        })
    }
    fn code(&mut self, sha: &str) -> Res<Vec<u8>> {
        let path = self.dir.join(format!("shaders/{sha}.dxbc"));
        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn stage(&mut self, s: &Stage, methods: [usize; 3], name: &str) -> Res<()> {
        for c in &s.constants {
            if c.first_constant != 0 {
                return Err("an offset into a constant buffer".into());
            }
            let b = self.data(&c.data, &format!("{name}{}", c.slot), BIND_CONSTANT)?;
            self.game.context(methods[0], &[c.slot.into(), 1, at(&b)]);
        }
        for v in &s.textures {
            let r = &v.data;
            let view = if r.kind == "buffer" {
                let b = self.data(r, &format!("{name}t{}", v.slot), BIND_SHADER)?;
                let key = format!("view {b} {} {:?}", v.view_format, v.range);
                self.once(key, |p| Ok(p.view(b, v)))?
            } else {
                let all: String = r.parts.iter().map(|p| p.blob.as_str()).collect();
                let key = format!(
                    "{} {} {} {:?} {all}",
                    r.format, v.view_format, v.dimension, v.range
                );
                self.once(sha256(key.as_bytes()), |p| {
                    let bind = if r.kind == "texture3d" {
                        BIND_SHADER
                    } else {
                        r.bind & !BIND_DEPTH
                    };
                    // A depth texture that is only read here was a depth target before.
                    let bind = if matches!(r.format, 19 | 44) {
                        r.bind
                    } else {
                        bind | BIND_SHADER
                    };
                    let (t, _) = p.texture_from(r, bind)?;
                    let view = p.view(t, v);
                    // The view keeps the texture alive.
                    p.game.release(t);
                    Ok(view)
                })?
            };
            self.game
                .context(methods[1], &[v.slot.into(), 1, at(&view)]);
        }
        for s in &s.samplers {
            let d = SamplerDesc {
                filter: s.filter,
                address: s.address,
                lod_bias: s.lod_bias,
                anisotropy: s.anisotropy,
                compare: s.compare,
                border: s.border,
                min_lod: s.min_lod,
                max_lod: s.max_lod,
            };
            let o = self.once(format!("{d:?}"), |p| {
                Ok(p.game.create(dev::SAMPLER, &[at(&d)]))
            })?;
            self.game.context(methods[2], &[s.slot.into(), 1, at(&o)]);
        }
        Ok(())
    }
    fn view(&mut self, of: u64, v: &View) -> u64 {
        let desc = SrvDesc {
            format: v.view_format,
            dimension: v.dimension,
            union: v.range,
        };
        self.game.create(dev::SHADER_VIEW, &[of, at(&desc)])
    }

    /// The targets as they were before the draw.
    fn targets(&mut self, s: &Sample, state: &State) -> Res<Vec<Bound>> {
        let mut out = vec![];
        let colors = state.targets.iter().zip(&s.before.color).enumerate();
        let depth = (8, (&state.depth_target, &s.before.depth));
        for (slot, (target, resource)) in colors.chain([depth]) {
            let (Some(t), Some(r)) = (target, resource) else {
                if target.is_some() || resource.is_some() {
                    return Err(format!(
                        "target {slot}: in the state or the draw, not in both"
                    ));
                }
                continue;
            };
            let (texture, desc) = self.texture_from(r, r.bind)?;
            let view = if slot < 8 {
                let d = RtvDesc {
                    format: t.view_format,
                    dimension: 4,
                    union: [0; 3],
                };
                self.game.create(dev::TARGET_VIEW, &[texture, at(&d)])
            } else {
                let d = DsvDesc {
                    format: t.view_format,
                    dimension: 3,
                    flags: 0,
                    union: [0; 3],
                };
                self.game.create(dev::DEPTH_VIEW, &[texture, at(&d)])
            };
            out.push(Bound {
                slot,
                texture,
                view,
                desc,
                format: t.view_format,
            });
        }
        Ok(out)
    }

    fn bind_targets(&mut self, all: &[Bound]) {
        let mut colors = [0u64; 8];
        let mut depth = 0;
        for b in all {
            match b.slot {
                8 => depth = b.view,
                n => colors[n] = b.view,
            }
        }
        self.game.context(ctx::TARGETS, &[8, at(&colors), depth]);
    }

    /// Everything but the targets, then the draw itself.
    fn draw(&mut self, s: &Sample, state: &State, layouts: &[Layout]) -> Res<()> {
        let layout = match state.input_layout {
            None => 0,
            Some(n) => {
                let l = &layouts[n];
                let names = l.elements.iter().map(|e| CString::new(e.semantic.as_str()));
                let names = names
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                let element = |(e, name): (&Element, &CString)| ElementDesc {
                    semantic: name.as_ptr() as u64,
                    index: e.index,
                    format: e.format,
                    slot: e.slot,
                    offset: e.offset,
                    per_instance: e.per_instance.into(),
                    step_rate: e.step_rate,
                };
                let all: Vec<_> = l.elements.iter().zip(&names).map(element).collect();
                // Shaders no draw used were not saved. The vertex shader of this draw takes the same inputs, or Direct3D
                // would not have drawn with this layout.
                let signature = self
                    .code(&l.signature_shader)
                    .map(|c| (c, &l.signature_shader));
                let own = state.vertex.as_ref().ok_or("no vertex shader")?;
                let (code, whose) =
                    signature.or_else(|_| Ok::<_, String>((self.code(own)?, own)))?;
                self.once(format!("layout {n} {whose}"), |p| {
                    let args = [
                        at(&all[..]),
                        all.len() as u64,
                        at(&code[..]),
                        code.len() as u64,
                    ];
                    Ok(p.game.create(dev::INPUT_LAYOUT, &args))
                })?
            }
        };
        self.game.context(ctx::INPUT_LAYOUT, &[layout]);
        let vs = self.shader(
            state.vertex.as_ref().ok_or("no vertex shader")?,
            dev::VERTEX_SHADER,
        )?;
        self.game.context(ctx::VS_SHADER, &[vs, 0, 0]);
        let ps = state
            .pixel
            .as_ref()
            .map(|p| self.shader(p, dev::PIXEL_SHADER))
            .transpose()?;
        self.game.context(ctx::PS_SHADER, &[ps.unwrap_or(0), 0, 0]);
        self.game.context(
            ctx::TOPOLOGY,
            &[state.topology.ok_or("no topology")?.into()],
        );

        let blend = state.blend.as_ref().map(|b| {
            let target = |t: &BlendTarget| TargetBlendDesc {
                enable: t.enable.into(),
                src: t.src,
                dst: t.dst,
                op: t.op,
                src_alpha: t.src_alpha,
                dst_alpha: t.dst_alpha,
                op_alpha: t.op_alpha,
                write_mask: t.write_mask,
                unused: [0xcc; 3], // the game leaves anything there
            };
            let mut targets = BlendDesc::default().targets;
            targets
                .iter_mut()
                .zip(&b.targets)
                .for_each(|(to, t)| *to = target(t));
            BlendDesc {
                alpha_to_coverage: b.alpha_to_coverage.into(),
                independent: b.independent.into(),
                targets,
            }
        });
        let blend = self.state(blend, dev::BLEND)?;
        self.game.context(
            ctx::BLEND,
            &[blend, at(&s.blend_factor), s.sample_mask.into()],
        );
        let depth = state.depth_stencil.as_ref().map(|d| {
            let face = |f: &Face| FaceDesc {
                fail: f.fail,
                depth_fail: f.depth_fail,
                pass: f.pass,
                func: f.func,
            };
            DepthStencilDesc {
                depth_enable: d.depth_enable.into(),
                depth_write: d.depth_write.into(),
                depth_func: d.depth_func,
                stencil_enable: d.stencil_enable.into(),
                read_mask: d.read_mask,
                write_mask: d.write_mask,
                unused: [0; 2],
                front: face(&d.front),
                back: face(&d.back),
            }
        });
        let depth = self.state(depth, dev::DEPTH_STENCIL)?;
        self.game
            .context(ctx::DEPTH_STENCIL, &[depth, s.stencil_ref.into()]);
        let raster = state.rasterizer.as_ref().map(|r| RasterizerDesc {
            fill: r.fill,
            cull: r.cull,
            front_ccw: r.front_ccw.into(),
            depth_bias: r.depth_bias,
            depth_bias_clamp: r.depth_bias_clamp,
            slope_bias: r.slope_bias,
            depth_clip: r.depth_clip.into(),
            scissor: r.scissor.into(),
            multisample: r.multisample.into(),
            line_aa: r.line_aa.into(),
        });
        let raster = self.state(raster, dev::RASTERIZER)?;
        self.game.context(ctx::RASTERIZER, &[raster]);
        self.game.context(
            ctx::VIEWPORTS,
            &[s.viewports.len() as u64, at(&s.viewports[..])],
        );
        self.game.context(
            ctx::SCISSORS,
            &[s.scissors.len() as u64, at(&s.scissors[..])],
        );

        for v in &s.vertex_buffers {
            let b = self.data(&v.data, &format!("vb{}", v.slot), 1)?;
            self.game.context(
                ctx::VERTEX_BUFFERS,
                &[v.slot.into(), 1, at(&b), at(&v.stride), at(&v.offset)],
            );
        }
        if let Some(i) = &s.index_buffer {
            let b = self.data(&i.data, "ib", 2)?;
            self.game
                .context(ctx::INDEX_BUFFER, &[b, i.format.into(), i.offset.into()]);
        }
        self.stage(
            &s.vertex_stage,
            [ctx::VS_CONSTANTS, ctx::VS_VIEWS, ctx::VS_SAMPLERS],
            "vs",
        )?;
        self.stage(
            &s.pixel_stage,
            [ctx::PS_CONSTANTS, ctx::PS_VIEWS, ctx::PS_SAMPLERS],
            "ps",
        )?;
        let method = match s.call {
            1 => ctx::DRAW_INDEXED,
            2 => ctx::DRAW,
            3 => ctx::DRAW_INDEXED_INSTANCED,
            4 => ctx::DRAW_INSTANCED,
            n => return Err(format!("call kind {n}")),
        };
        self.game.context(method, &s.arguments);
        Ok(())
    }
    fn state<T: std::fmt::Debug>(&mut self, desc: Option<T>, method: usize) -> Res<u64> {
        let Some(d) = desc else { return Ok(0) };
        self.once(format!("{d:?}"), |p| Ok(p.game.create(method, &[at(&d)])))
    }

    /// Copies a target back through a staging texture, and splits depth from stencil as `compare.py` wants them.
    fn read(&mut self, b: &Bound) -> Res<Vec<(String, Vec<u8>)>> {
        let each = match b.format {
            10 | 20 => 8,
            24 | 28 | 29 | 34 | 45 => 4,
            n => return Err(format!("no reader for DXGI_FORMAT {n}")),
        };
        let (w, h) = (b.desc.width as usize, b.desc.height as usize);
        let raw = self.game.read_texture(b.texture, b.desc, 0, w * each, h);
        Ok(match b.format {
            20 => {
                let p = raw.as_chunks::<8>().0;
                vec![
                    (
                        "depth".into(),
                        p.iter().flat_map(|p| [p[0], p[1], p[2], p[3]]).collect(),
                    ),
                    ("stencil".into(), p.iter().map(|p| p[4]).collect()),
                ]
            }
            45 => {
                let p = raw.as_chunks::<4>().0;
                let depth =
                    |p: &[u8; 4]| float_for(u32::from_le_bytes(*p) & 0xff_ffff).to_le_bytes();
                vec![
                    ("depth".into(), p.iter().flat_map(depth).collect()),
                    ("stencil".into(), p.iter().map(|p| p[3]).collect()),
                ]
            }
            _ => vec![(format!("color{}", b.slot), raw)],
        })
    }

    /// Unbinds everything but the targets, which would start a new pass.
    fn take_away(&mut self) {
        let none = [0u64; 32];
        for n in [
            ctx::VS_SHADER,
            ctx::PS_SHADER,
            ctx::BLEND,
            ctx::DEPTH_STENCIL,
        ] {
            self.game.context(n, &[0, 0, 0]);
        }
        for n in [ctx::RASTERIZER, ctx::INPUT_LAYOUT] {
            self.game.context(n, &[0]);
        }
        self.game.context(ctx::INDEX_BUFFER, &[0, 0, 0]);
        self.game.context(
            ctx::VERTEX_BUFFERS,
            &[0, 16, at(&none), at(&none), at(&none)],
        );
        for (n, count) in [
            (ctx::VS_CONSTANTS, 14),
            (ctx::PS_CONSTANTS, 14),
            (ctx::VS_VIEWS, 32),
            (ctx::PS_VIEWS, 32),
            (ctx::VS_SAMPLERS, 16),
            (ctx::PS_SAMPLERS, 16),
        ] {
            self.game.context(n, &[0, count, at(&none)]);
        }
        let one = [0f32, 0.0, 1.0, 1.0, 0.0, 1.0];
        self.game.context(ctx::VIEWPORTS, &[1, at(&one)]);
        self.game.context(ctx::SCISSORS, &[1, at(&[0i32; 4])]);
    }

    fn finish(&mut self, all: Vec<Bound>) {
        self.game.context(ctx::CLEAR_STATE, &[]);
        for b in all {
            self.game.release(b.view);
            assert_eq!(
                self.game.release(b.texture),
                0,
                "somebody else holds a target"
            );
        }
    }
    fn forget(&mut self) {
        self.game.context(ctx::CLEAR_STATE, &[]);
        for (_, o) in std::mem::take(&mut self.made) {
            assert_eq!(self.game.release(o), 0);
        }
    }
}

/// `compare.py` wants floats and turns them into 24-bit numbers, cutting off the fraction. This gives the float that
/// becomes exactly the number that `Map` gave us.
fn float_for(v: u32) -> f32 {
    let back = |f: f32| (f64::from(f) * 16_777_215.0) as u32;
    let mut f = v as f32 / 16_777_215.0;
    while back(f) < v {
        f = f.next_up();
    }
    while back(f) > v {
        f = f.next_down();
    }
    assert_eq!(back(f), v);
    f
}

struct Capture {
    name: String,
    states: States,
    samples: Vec<Sample>,
}

fn captures(dir: &Path, only: Option<&str>) -> Res<Vec<Capture>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| only.is_none_or(|o| o == n) && dir.join(n).join("samples.json").exists())
        .collect();
    names.sort();
    let open = |name: String| {
        Ok(Capture {
            states: json(&dir.join(&name).join("draw-states.json"))?,
            samples: json(&dir.join(&name).join("samples.json"))?,
            name,
        })
    };
    names.into_iter().map(open).collect()
}

fn player<'a>(game: &'a mut Game, dir: &Path, c: &Capture, reuse: bool) -> Player<'a> {
    Player {
        game,
        dir: dir.join(&c.name),
        blobs: HashMap::new(),
        made: HashMap::new(),
        reuse,
        turn: 0,
    }
}

fn draws(game: &mut Game, dir: &Path, out: &Path, only: Option<&str>) -> Res<bool> {
    std::fs::create_dir_all(out.join("blobs")).map_err(|e| format!("{}: {e}", out.display()))?;
    #[derive(Deserialize)]
    struct Listed {
        states: Vec<(String, u32)>,
    }
    #[derive(Deserialize)]
    struct List {
        pipelines: Vec<Listed>,
    }
    let list: List = json(&dir.join("pipelines.json"))?;
    let names: HashMap<(String, u32), String> = list
        .pipelines
        .into_iter()
        .enumerate()
        .flat_map(|(i, p)| p.states.into_iter().map(move |s| (s, format!("p{i:03}"))))
        .collect();
    let mut records = vec![];
    for c in captures(dir, only)? {
        let mut p = player(game, dir, &c, false);
        for (n, s) in c.samples.iter().enumerate() {
            let draw = format!("{}/{n}", c.name);
            let state = c
                .states
                .states
                .iter()
                .find(|t| t.id == s.state)
                .ok_or("no such state")?;
            let mut targets = vec![];
            let mut repeat = || -> Res<()> {
                let bound = p.targets(s, state)?;
                p.bind_targets(&bound);
                p.draw(s, state, &c.states.input_layouts)?;
                for b in &bound {
                    for (name, bytes) in p.read(b)? {
                        let ours = sha256(&bytes);
                        let path = out.join(format!("blobs/{ours}.bin"));
                        std::fs::write(&path, &bytes)
                            .map_err(|e| format!("{}: {e}", path.display()))?;
                        targets.push(Output {
                            name,
                            format: b.format,
                            width: b.desc.width,
                            height: b.desc.height,
                            ours,
                        });
                    }
                }
                p.finish(bound);
                Ok(())
            };
            let failed = repeat().err();
            records.push(Record {
                pipeline: names
                    .get(&(c.name.clone(), s.state))
                    .cloned()
                    .unwrap_or_default(),
                draw,
                state: s.state,
                tick: s.tick,
                changed: s.changed,
                failed,
                targets,
            });
        }
        p.forget();
    }
    let good = records.iter().filter(|r| r.failed.is_none()).count();
    println!("repeated {good} of {} draws", records.len());
    let mut why: BTreeMap<&str, usize> = BTreeMap::new();
    for e in records.iter().filter_map(|r| r.failed.as_deref()) {
        *why.entry(e).or_default() += 1;
    }
    why.iter()
        .for_each(|(e, n)| println!("  NOT REPEATED {n}: {e}"));
    let whole = good == records.len() && good > 0;
    let text = serde_json::to_vec_pretty(&serde_json::json!({ "draws": records }))
        .map_err(|e| e.to_string())?;
    std::fs::write(out.join("draws.json"), text).map_err(|e| e.to_string())?;
    Ok(whole)
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Played,
    Again,
    Apart,
}

/// Runs a chain and gives the targets' bytes and the number of pixels that passed.
fn chain(p: &mut Player, c: &Capture, chain: &[usize], way: Way) -> Res<(Vec<Vec<u8>>, u64)> {
    let state = |n: usize| {
        c.states
            .states
            .iter()
            .find(|t| t.id == c.samples[n].state)
            .expect("compared before")
    };
    let bound = p.targets(&c.samples[chain[0]], state(chain[0]))?;
    let desc = QueryDesc {
        kind: QUERY_OCCLUSION,
        misc: 0,
    };
    let apart = way == Way::Apart;
    let mut queries = vec![];
    let mut begin = |p: &mut Player| {
        let q = p.game.create(dev::QUERY, &[at(&desc)]);
        p.game.context(ctx::BEGIN, &[q]);
        queries.push(q);
        q
    };
    let whole = (!apart).then(|| begin(p));
    p.bind_targets(&bound);
    for n in chain {
        if apart {
            p.game.context(ctx::FLUSH, &[]);
            p.game.context(ctx::CLEAR_STATE, &[]);
            p.bind_targets(&bound);
        }
        if way == Way::Again {
            p.take_away();
        }
        let one = apart.then(|| begin(p));
        p.draw(&c.samples[*n], state(*n), &c.states.input_layouts)?;
        if let Some(q) = one {
            p.game.context(ctx::END, &[q]);
        }
    }
    if let Some(q) = whole {
        p.game.context(ctx::END, &[q]);
    }
    let mut pictures = vec![];
    for b in &bound {
        pictures.extend(p.read(b)?.into_iter().map(|r| r.1));
    }
    let mut pixels = 0;
    for q in queries {
        let mut n = 0u64;
        while p.game.context(ctx::GET_DATA, &[q, room(&mut n), 8, 0]) as u32 == S_FALSE {
            std::thread::yield_now();
        }
        pixels += n;
        p.game.release(q);
    }
    p.finish(bound);
    Ok((pictures, pixels))
}

/// The most pixels of a color target that differ, in parts of all its pixels; or 1 if anything else differs.
fn gap(one: &[Vec<u8>], two: &[Vec<u8>], colors: usize) -> f64 {
    let far = one.iter().zip(two).enumerate().map(|(n, (a, b))| {
        // Every color target here has 4 bytes a pixel, or 8, which only makes this stricter.
        let differ = a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count();
        if n < colors {
            4.0 * differ as f64 / a.len() as f64
        } else {
            f64::from(u8::from(differ > 0))
        }
    });
    far.fold(0.0, f64::max)
}

fn chains(game: &mut Game, dir: &Path, only: Option<&str>) -> Res<bool> {
    let (mut all, mut wrong, mut drawn, mut counted, mut most) = (0, 0, 0, 0, 0f64);
    for c in captures(dir, only)? {
        // Same formats and sizes: the draws fit on one picture. The input assembler and constants differ in each.
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (n, s) in c.samples.iter().enumerate() {
            let state = c
                .states
                .states
                .iter()
                .find(|t| t.id == s.state)
                .ok_or("no such state")?;
            let one = |t: &Option<Target>, r: &Option<Resource>| match (t, r) {
                (Some(t), Some(r)) => format!("{} {}x{} ", t.view_format, r.width, r.height),
                _ => "- ".into(),
            };
            let mut key: String = state
                .targets
                .iter()
                .zip(&s.before.color)
                .map(|(t, r)| one(t, r))
                .collect();
            key += &one(&state.depth_target, &s.before.depth);
            groups.entry(key).or_default().push(n);
        }
        let mut p = player(game, dir, &c, true);
        for (key, group) in groups {
            for part in group.chunks(48) {
                // Once to make every texture: filling a new one in the middle of a pass splits the pass.
                chain(&mut p, &c, part, Way::Played)?;
                let [played, again, apart] =
                    [Way::Played, Way::Again, Way::Apart].map(|w| chain(&mut p, &c, part, w));
                let (played, again, apart) = (played?, again?, apart?);
                let colors = c.samples[part[0]].before.color.iter().flatten().count();
                all += 1;
                drawn += part.len();
                counted += apart.1;
                let far = gap(&played.0, &apart.0, colors);
                most = most.max(far);
                if played != again || played.1 != apart.1 || far >= 0.001 {
                    wrong += 1;
                    println!(
                        "  WRONG {} {key}: draws {part:?}, settings given again: {}, pixels {} and {}, {far} apart",
                        c.name,
                        if played == again {
                            "equal"
                        } else {
                            "DIFFERENT"
                        },
                        played.1,
                        apart.1
                    );
                }
            }
        }
        p.forget();
    }
    println!("{all} chains of {drawn} draws, {counted} pixels counted, {wrong} wrong");
    println!(
        "one pass against separate ones: at most {:.4} % of a target's pixels differ in color",
        100.0 * most
    );
    Ok(wrong == 0 && all > 0)
}

fn run() -> Res<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: replay draws|chains ARCHIVE_DIR CAPTURES_DIR [OUT_DIR] [CAPTURE]";
    let [what, archive, dir, rest @ ..] = &args[..] else {
        return Err(usage.into());
    };
    let archive = open_archive(Path::new(archive))?;
    let (ready, missing) = (
        hn_abi::ShaderArchive::count(&archive),
        archive.missing.len(),
    );
    println!("loaded {ready} pipelines, {missing} missing");
    let mut game = Game::start(archive, (64, 32), |_| [0; 4])?;
    let before = hn_d3d11::com::LIVE.load(std::sync::atomic::Ordering::Relaxed);
    let dir = Path::new(dir);
    let good = match (what.as_str(), rest) {
        ("draws", [out, only @ ..]) => draws(
            &mut game,
            dir,
            Path::new(out),
            only.first().map(String::as_str),
        )?,
        ("chains", only) => chains(&mut game, dir, only.first().map(String::as_str))?,
        _ => return Err(usage.into()),
    };
    hn_abi::D3D11Backend::finish(&game.layer);
    let left = hn_d3d11::com::LIVE.load(std::sync::atomic::Ordering::Relaxed) - before;
    println!("objects left over: {left}");
    Ok(good && missing == 0 && left == 0)
}

fn main() -> ExitCode {
    match objc2::rc::autoreleasepool(|_| run()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("STOPPED: {e}");
            ExitCode::from(2)
        }
    }
}

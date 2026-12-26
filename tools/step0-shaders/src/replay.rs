//! Repeats one captured Direct3D 11 draw on Metal 4: the targets as they were
//! before it, its own inputs, the ready-built pipeline, then the targets read
//! back. Bindings follow DXMT v0.80 (`dxmt_context.cpp`), whose converter made
//! the shaders: a table of vertex buffers at index 16, constant buffer
//! addresses at 29, everything else at 30.
use crate::{
    Res,
    capture::{self, DepthStencil, Face, Resource, Sample, State},
    d3d11,
    gpu::{Buffer, Copies, Gpu, Region, Texture, buffer, read, size},
    metal::say,
    resolved::{Argument, Function},
    sha256,
};
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_foundation::NSRange;
use objc2_metal::*;
use std::collections::HashMap;

pub type Pipeline = Retained<Obj<dyn MTLRenderPipelineState>>;
type Sampler = Retained<Obj<dyn MTLSamplerState>>;

// airconv_public.h, MTL_SM50_SHADER_ARGUMENT_FLAG
const IS_BUFFER: u32 = 1;
const IS_TEXTURE: u32 = 1 << 1;
const HAS_COUNTER: u32 = 1 << 3;
const IS_TYPED_BUFFER: u32 = 1 << 5;
const WANTS_ARRAY: u32 = 1 << 6;

/// D3D11 lets a shader read past the end of a constant buffer and gives zeros.
/// Metal gives whatever is there, so each one gets the largest size D3D11 has.
const CONSTANTS: usize = 65536;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Plain,
    /// R32G8X24 in the capture: 8 bytes a pixel, a float, a stencil byte, 3 unused.
    Depth32,
    /// R24G8: a 24-bit whole number and a stencil byte.
    Depth24,
}

struct Format {
    metal: MTLPixelFormat,
    /// Bytes in one block, and its side in pixels.
    bytes: usize,
    side: usize,
    kind: Kind,
}

fn format(dxgi: u32) -> Res<Format> {
    use MTLPixelFormat as P;
    let block = |metal, bytes| (metal, bytes, 4, Kind::Plain);
    let (metal, bytes, side, kind) = match dxgi {
        10 | 16 => (d3d11::color_format(dxgi)?, 8, 1, Kind::Plain),
        24 | 28 | 29 | 34 | 41 | 87 | 91 => (d3d11::color_format(dxgi)?, 4, 1, Kind::Plain),
        49 | 51 => (d3d11::color_format(dxgi)?, 2, 1, Kind::Plain),
        61 | 65 => (d3d11::color_format(dxgi)?, 1, 1, Kind::Plain),
        20 | 21 => (P::Depth32Float_Stencil8, 8, 1, Kind::Depth32),
        45 | 46 => (P::Depth32Float_Stencil8, 4, 1, Kind::Depth24),
        71 => block(P::BC1_RGBA, 8),
        72 => block(P::BC1_RGBA_sRGB, 8),
        74 => block(P::BC2_RGBA, 16),
        75 => block(P::BC2_RGBA_sRGB, 16),
        77 => block(P::BC3_RGBA, 16),
        78 => block(P::BC3_RGBA_sRGB, 16),
        80 => block(P::BC4_RUnorm, 8),
        81 => block(P::BC4_RSnorm, 8),
        83 => block(P::BC5_RGUnorm, 16),
        84 => block(P::BC5_RGSnorm, 16),
        n => return Err(format!("no texture mapping for DXGI_FORMAT {n}")),
    };
    Ok(Format {
        metal,
        bytes,
        side,
        kind,
    })
}

/// Split captured depth into Metal's two planes.
fn planes(raw: &[u8], kind: Kind) -> (Vec<u8>, Vec<u8>) {
    let (mut depth, mut stencil) = (vec![], vec![]);
    match kind {
        Kind::Depth32 => {
            for p in raw.as_chunks::<8>().0 {
                depth.extend(&p[..4]);
                stencil.push(p[4]);
            }
        }
        Kind::Depth24 | Kind::Plain => {
            for p in raw.as_chunks::<4>().0 {
                let v = u32::from_le_bytes(*p);
                // as DXMT turns 24 bits into a float (dxmt_command.metal, fs_copy_from_buffer_d24s8)
                let d = (v & 0xff_ffff) as f32 / 16_777_215.0;
                depth.extend(d.to_le_bytes());
                stencil.push(p[3]);
            }
        }
    }
    (depth, stencil)
}

fn compare(d3d: u32) -> Res<MTLCompareFunction> {
    use MTLCompareFunction as C;
    Ok(match d3d {
        1 => C::Never,
        2 => C::Less,
        3 => C::Equal,
        4 => C::LessEqual,
        5 => C::Greater,
        6 => C::NotEqual,
        7 => C::GreaterEqual,
        8 => C::Always,
        n => return Err(format!("D3D11_COMPARISON {n} does not exist")),
    })
}

fn stencil_op(d3d: u32) -> Res<MTLStencilOperation> {
    use MTLStencilOperation as S;
    Ok(match d3d {
        1 => S::Keep,
        2 => S::Zero,
        3 => S::Replace,
        4 => S::IncrementClamp,
        5 => S::DecrementClamp,
        6 => S::Invert,
        7 => S::IncrementWrap,
        8 => S::DecrementWrap,
        n => return Err(format!("D3D11_STENCIL_OP {n} does not exist")),
    })
}

fn address(d3d: u32) -> Res<MTLSamplerAddressMode> {
    use MTLSamplerAddressMode as A;
    Ok(match d3d {
        1 => A::Repeat,
        2 => A::MirrorRepeat,
        3 => A::ClampToEdge,
        4 => A::ClampToBorderColor,
        5 => A::MirrorClampToEdge,
        n => return Err(format!("D3D11_TEXTURE_ADDRESS {n} does not exist")),
    })
}

fn primitive(d3d: u32) -> Res<MTLPrimitiveType> {
    use MTLPrimitiveType as T;
    Ok(match d3d {
        1 => T::Point,
        2 => T::Line,
        3 => T::LineStrip,
        4 => T::Triangle,
        5 => T::TriangleStrip,
        n => return Err(format!("D3D11_PRIMITIVE_TOPOLOGY {n} is not supported")),
    })
}

/// A scissor rectangle inside the target. Metal refuses one that sticks out.
fn scissor(r: [i64; 4], width: usize, height: usize) -> Option<MTLScissorRect> {
    let clip = |v: i64, max: usize| v.clamp(0, max as i64) as usize;
    let (x, y) = (clip(r[0], width), clip(r[1], height));
    let (right, bottom) = (clip(r[2], width), clip(r[3], height));
    (right > x && bottom > y).then(|| MTLScissorRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

/// What one target looked like after our draw, as tightly packed bytes.
pub struct Output {
    /// "color0" to "color7", "depth" (32-bit float) or "stencil"
    pub name: String,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

pub struct Drawn {
    pub outputs: Vec<Output>,
    /// What the shaders read although the game had bound nothing there.
    pub unbound: Vec<String>,
}

struct Bound {
    slot: usize,
    name: String,
    texture: Texture,
    format: Format,
    dxgi: u32,
    width: u32,
    height: u32,
}

/// Gives out address-aligned pieces of one buffer for the argument tables.
struct Tables {
    buffer: Buffer,
    words: Vec<u64>,
}

const TABLE_WORDS: usize = 8192;

impl Tables {
    /// Copy `table` in and return its GPU address.
    fn put(&mut self, table: &[u64]) -> Res<u64> {
        let at = self.words.len().next_multiple_of(32);
        self.words.resize(at, 0);
        self.words.extend(table);
        if self.words.len() > TABLE_WORDS {
            return Err("argument tables are larger than expected".into());
        }
        Ok(self.buffer.gpuAddress() + 8 * at as u64)
    }

    fn write(&self) {
        // SAFETY: `put` kept the length within the buffer, and the GPU does not run yet.
        unsafe {
            let to = self.buffer.contents().as_ptr().cast::<u64>();
            std::ptr::copy_nonoverlapping(self.words.as_ptr(), to, self.words.len());
        }
    }
}

pub struct Replayer<'a> {
    pub gpu: &'a Gpu,
    /// Folder of the capture's blobs.
    blobs: String,
    buffers: HashMap<(String, usize), Buffer>,
    textures: HashMap<(String, u32, usize), Texture>,
    samplers: HashMap<String, (u64, u64)>,
    /// Their numbers above are only good while the samplers live.
    live_samplers: Vec<Sampler>,
    nothing: Buffer,
    no_sampler: Sampler,
}

impl<'a> Replayer<'a> {
    pub fn new(gpu: &'a Gpu, capture: &str) -> Res<Self> {
        gpu.forget_all();
        let nothing = buffer(&gpu.dev, &[], CONSTANTS)?;
        gpu.keep_buffer(&nothing);
        let d = MTLSamplerDescriptor::new();
        d.setSupportArgumentBuffers(true);
        let no_sampler = gpu
            .dev
            .newSamplerStateWithDescriptor(&d)
            .ok_or("no sampler")?;
        Ok(Self {
            gpu,
            blobs: format!("{capture}/blobs"),
            buffers: HashMap::new(),
            textures: HashMap::new(),
            samplers: HashMap::new(),
            live_samplers: vec![],
            nothing,
            no_sampler,
        })
    }

    fn blob(&self, id: &str) -> Res<Vec<u8>> {
        let path = format!("{}/{id}.bin", self.blobs);
        let raw = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
        if sha256::hex(&raw) != id {
            return Err(format!("{path}: damaged"));
        }
        Ok(raw)
    }

    fn data(&mut self, r: &Resource, at_least: usize) -> Res<(Buffer, u64)> {
        let (id, bytes) = match r {
            Resource::Buffer { blob, bytes, .. } => (blob, *bytes),
            Resource::Missing { error } => return Err(format!("not captured: {error}")),
            _ => return Err("a texture where a buffer belongs".into()),
        };
        let key = (id.clone(), at_least);
        if let Some(b) = self.buffers.get(&key) {
            return Ok((b.clone(), bytes));
        }
        let b = buffer(&self.gpu.dev, &self.blob(id)?, at_least)?;
        self.gpu.keep_buffer(&b);
        self.buffers.insert(key, b.clone());
        Ok((b, bytes))
    }

    /// Make a texture and fill it from the capture.
    fn upload(&self, r: &Resource, dxgi: u32, kind: MTLTextureType) -> Res<Texture> {
        let Resource::Texture {
            width,
            height,
            depth,
            mips,
            array,
            parts,
            ..
        } = r
        else {
            return Err(match r {
                Resource::Missing { error } => format!("not captured: {error}"),
                _ => "a buffer where a texture belongs".into(),
            });
        };
        let f = format(dxgi)?;
        let cube = kind == MTLTextureType::TypeCube;
        if cube && *array != 6 {
            return Err(format!("a cube with {array} faces"));
        }
        if parts.len() != (*mips * *array) as usize {
            return Err(format!("{} parts of {}", parts.len(), mips * array));
        }
        let d = MTLTextureDescriptor::new();
        d.setTextureType(kind);
        d.setPixelFormat(f.metal);
        d.setStorageMode(MTLStorageMode::Private);
        d.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
        if f.side > 1 {
            d.setUsage(MTLTextureUsage::ShaderRead);
        }
        // SAFETY: a size Metal cannot make comes back as no texture.
        unsafe {
            d.setWidth(*width as usize);
            d.setHeight(*height as usize);
            d.setDepth(*depth as usize);
            d.setMipmapLevelCount(*mips as usize);
            d.setArrayLength(if cube { 1 } else { *array as usize });
        }
        let t = self
            .gpu
            .dev
            .newTextureWithDescriptor(&d)
            .ok_or_else(|| format!("no texture {width} x {height}, format {dxgi}"))?;
        let mut copies: Vec<(Buffer, Region)> = vec![];
        for (n, part) in parts.iter().enumerate() {
            let (level, slice) = (n % *mips as usize, n / *mips as usize);
            let at = |v: u32| (v as usize >> level).max(1);
            let extent = size(at(*width), at(*height), at(*depth));
            let raw = self.blob(&part.blob)?;
            let lines = extent.height.div_ceil(f.side);
            let image = if extent.depth > 1 {
                part.depth_pitch as usize
            } else {
                part.row_pitch as usize * lines
            };
            let whole = Region {
                slice,
                level,
                row: part.row_pitch as usize,
                image,
                size: extent,
                plane: MTLBlitOption::None,
            };
            if raw.len() < image * extent.depth {
                return Err(format!("part {n} holds {} bytes of {image}", raw.len()));
            }
            if f.kind == Kind::Plain {
                copies.push((buffer(&self.gpu.dev, &raw, 0)?, whole));
                continue;
            }
            let (depths, stencils) = planes(&raw, f.kind);
            let row = part.row_pitch as usize / f.bytes;
            for (bytes, wide, plane) in [
                (depths, 4, MTLBlitOption::DepthFromDepthStencil),
                (stencils, 1, MTLBlitOption::StencilFromDepthStencil),
            ] {
                let to = Region {
                    row: row * wide,
                    image: row * wide * lines,
                    plane,
                    ..whole
                };
                copies.push((buffer(&self.gpu.dev, &bytes, 0)?, to));
            }
        }
        self.gpu.keep_texture(&t);
        copies.iter().for_each(|c| self.gpu.keep_buffer(&c.0));
        self.gpu.run(|cmd| {
            Gpu::copy(cmd, |e| {
                copies
                    .iter()
                    .for_each(|(b, at)| e.buffer_to_texture(b, &t, *at));
            })
        })?;
        copies.iter().for_each(|c| self.gpu.drop_buffer(&c.0));
        Ok(t)
    }

    /// The captured view as the shader declares it, and its array length.
    fn view(&mut self, v: &capture::View, array_wanted: bool) -> Res<(Texture, u64)> {
        use MTLTextureType as T;
        let Resource::Texture {
            mips, array, parts, ..
        } = &v.data
        else {
            return Err("a buffer where the shader reads a texture".into());
        };
        let (natural, slices) = match v.dimension {
            4 => (T::Type2D, 1),
            5 => (T::Type2DArray, *array),
            8 => (T::Type3D, 1),
            9 => (T::TypeCube, 6),
            n => return Err(format!("D3D11_SRV_DIMENSION {n} is not supported")),
        };
        let all = |count: u32, of: u32| count == of || count == u32::MAX;
        let [first, count, first_slice, slice_count] = v.range;
        let whole_array = v.dimension != 5 || (first_slice == 0 && all(slice_count, *array));
        if first != 0 || !all(count, *mips) || !whole_array {
            return Err(format!("a view of part of a texture {:?}", v.range));
        }
        let first_part = parts.first().ok_or("a texture without parts")?;
        // Every part counts: two textures may share their first one.
        let all_parts: String = parts.iter().map(|p| p.blob.as_str()).collect();
        let id = sha256::hex(all_parts.as_bytes()) + &first_part.row_pitch.to_string();
        let wanted = match (natural, array_wanted) {
            (T::Type2D, true) => T::Type2DArray,
            (T::Type2DArray, false) => T::Type2D,
            (T::TypeCube, true) => T::TypeCubeArray,
            (t, _) => t,
        };
        let length = if wanted == T::Type2D { 1 } else { slices };
        let key = (id.clone(), v.view_format, wanted.0);
        if let Some(t) = self.textures.get(&key) {
            return Ok((t.clone(), length.into()));
        }
        let base_key = (id, v.view_format, natural.0);
        let base = match self.textures.get(&base_key) {
            Some(t) => t.clone(),
            None => {
                let t = self.upload(&v.data, v.view_format, natural)?;
                self.textures.insert(base_key, t.clone());
                t
            }
        };
        if wanted == natural {
            return Ok((base, length.into()));
        }
        // SAFETY: levels and slices are the texture's own.
        let t = unsafe {
            base.newTextureViewWithPixelFormat_textureType_levels_slices(
                base.pixelFormat(),
                wanted,
                NSRange::new(0, *mips as usize),
                NSRange::new(0, length as usize),
            )
        }
        .ok_or("no view of the texture")?;
        self.gpu.keep_texture(&t);
        self.textures.insert(key, t.clone());
        Ok((t, length.into()))
    }

    /// Two samplers as DXMT v0.80 makes them: the second is for cubes, whose
    /// edges D3D11 filters across whatever the address mode says.
    fn sampler(&mut self, s: &capture::Sampler) -> Res<(u64, u64)> {
        let key = format!(
            "{} {:?} {} {} {:?} {} {}",
            s.filter, s.address, s.anisotropy, s.compare, s.border, s.min_lod, s.max_lod
        );
        if let Some(ids) = self.samplers.get(&key) {
            return Ok(*ids);
        }
        let linear = |bit: u32| s.filter & bit != 0;
        let near = |l: bool| match l {
            true => MTLSamplerMinMagFilter::Linear,
            false => MTLSamplerMinMagFilter::Nearest,
        };
        let d = MTLSamplerDescriptor::new();
        d.setSupportArgumentBuffers(true);
        d.setMipFilter(match linear(1) {
            true => MTLSamplerMipFilter::Linear,
            false => MTLSamplerMipFilter::Nearest,
        });
        d.setMagFilter(near(linear(4)));
        d.setMinFilter(near(linear(16)));
        d.setMaxAnisotropy(if s.filter & 0x40 != 0 {
            s.anisotropy.clamp(1, 16) as usize
        } else {
            1
        });
        d.setLodMinClamp(s.min_lod as f32);
        d.setLodMaxClamp(s.max_lod as f32);
        if s.filter & 0x80 != 0 {
            d.setCompareFunction(compare(s.compare)?);
        }
        d.setBorderColor(match s.border {
            _ if !s.address.contains(&4) => MTLSamplerBorderColor::OpaqueWhite,
            [0.0, 0.0, 0.0, 0.0] => MTLSamplerBorderColor::TransparentBlack,
            [0.0, 0.0, 0.0, 1.0] => MTLSamplerBorderColor::OpaqueBlack,
            [1.0, 1.0, 1.0, 1.0] => MTLSamplerBorderColor::OpaqueWhite,
            other => return Err(format!("Metal has no border colour {other:?}")),
        });
        let modes = [
            address(s.address[0])?,
            address(s.address[1])?,
            address(s.address[2])?,
        ];
        let make = |m: [MTLSamplerAddressMode; 3]| {
            d.setSAddressMode(m[0]);
            d.setTAddressMode(m[1]);
            d.setRAddressMode(m[2]);
            let made = self.gpu.dev.newSamplerStateWithDescriptor(&d);
            made.ok_or("no sampler")
        };
        let plain = make(modes)?;
        let cube = make(if linear(4) && linear(16) {
            [MTLSamplerAddressMode::ClampToBorderColor; 3]
        } else {
            [MTLSamplerAddressMode::ClampToEdge; 3]
        })?;
        let ids = (
            plain.gpuResourceID().to_raw(),
            cube.gpuResourceID().to_raw(),
        );
        self.samplers.insert(key, ids);
        self.live_samplers.extend([plain, cube]);
        Ok(ids)
    }

    /// Fill one stage's two tables. Returns the addresses for indices 29 and 30.
    fn arguments(
        &mut self,
        f: &Function,
        stage: &capture::Stage,
        tables: &mut Tables,
        unbound: &mut Vec<String>,
    ) -> Res<(Option<u64>, Option<u64>)> {
        let constants = f.arguments.iter().filter(|a| a.kind == 0);
        let length = constants.clone().map(|a| a.offset as usize + 1).max();
        let mut first = vec![0u64; length.unwrap_or(0)];
        for a in constants {
            first[a.offset as usize] = match stage.constants.iter().find(|c| c.slot == a.slot) {
                Some(c) => {
                    let (b, _) = self.data(&c.data, CONSTANTS)?;
                    b.gpuAddress() + 16 * c.first_constant
                }
                None => {
                    unbound.push(format!("cb{}", a.slot));
                    self.nothing.gpuAddress()
                }
            };
        }
        let mut second = vec![0u64; f.argument_table_qwords as usize];
        for a in f.arguments.iter().filter(|a| a.kind != 0) {
            let words = self.argument(a, stage, unbound)?;
            let at = a.offset as usize;
            let room = second.get_mut(at..at + words.len());
            room.ok_or("the argument table is too short")?
                .copy_from_slice(&words);
        }
        let mut put = |t: Vec<u64>| (!t.is_empty()).then(|| tables.put(&t)).transpose();
        Ok((put(first)?, put(second)?))
    }

    fn argument(
        &mut self,
        a: &Argument,
        stage: &capture::Stage,
        unbound: &mut Vec<String>,
    ) -> Res<Vec<u64>> {
        if a.kind == 1 {
            let Some(s) = stage.samplers.iter().find(|s| s.slot == a.slot) else {
                unbound.push(format!("s{}", a.slot));
                let id = self.no_sampler.gpuResourceID().to_raw();
                return Ok(vec![id, id, 0]);
            };
            let (plain, cube) = self.sampler(s)?;
            return Ok(vec![plain, cube, s.lod_bias.to_bits().into()]);
        }
        if a.kind != 2 || a.flags & (HAS_COUNTER | IS_TYPED_BUFFER) != 0 {
            return Err(format!("argument kind {}, flags {:#x}", a.kind, a.flags));
        }
        let Some(v) = stage.textures.iter().find(|t| t.slot == a.slot) else {
            unbound.push(format!("t{}", a.slot));
            return Ok(vec![0, 0]);
        };
        let named = |e: String| format!("t{}: {e}", a.slot);
        if a.flags & IS_BUFFER != 0 {
            let Resource::Buffer {
                structure_stride,
                misc,
                ..
            } = &v.data
            else {
                return Err(named("a texture where the shader reads a buffer".into()));
            };
            // D3D11_RESOURCE_MISC_BUFFER_STRUCTURED is 0x40; the others are raw, counted in 4 bytes.
            let unit = match (misc & 0x40 != 0, structure_stride) {
                (true, 1..) => u64::from(*structure_stride),
                (false, _) if v.view_format == 39 => 4,
                _ => return Err(named(format!("a buffer view of format {}", v.view_format))),
            };
            let (b, bytes) = self.data(&v.data, 0).map_err(named)?;
            let at = unit * u64::from(v.range[0]);
            let length = (unit * u64::from(v.range[1])).min(bytes.saturating_sub(at));
            return Ok(vec![b.gpuAddress() + at, length]);
        }
        if a.flags & IS_TEXTURE == 0 {
            return Err(named(format!("flags {:#x}", a.flags)));
        }
        let (t, length) = self.view(v, a.flags & WANTS_ARRAY != 0).map_err(named)?;
        Ok(vec![t.gpuResourceID().to_raw(), length << 32])
    }

    fn targets(&self, s: &Sample, state: &State) -> Res<Vec<Bound>> {
        let colors = state.targets.iter().zip(&s.before.color).enumerate();
        let colors = colors.map(|(i, (t, r))| (i, format!("color{i}"), t.as_ref(), r.as_ref()));
        let depth = (
            8,
            "depth".into(),
            state.depth_target.as_ref(),
            s.before.depth.as_ref(),
        );
        let mut out = vec![];
        for (slot, name, target, resource) in colors.chain([depth]) {
            let (t, r) = match (target, resource) {
                (None, None) => continue,
                (Some(t), Some(r)) => (t, r),
                _ => {
                    return Err(format!(
                        "{name}: bound in the state or the draw, not in both"
                    ));
                }
            };
            let Resource::Texture {
                width,
                height,
                mips: 1,
                array: 1,
                ..
            } = r
            else {
                return Err(format!("{name}: not a plain single-level texture"));
            };
            let texture = self
                .upload(r, t.view_format, MTLTextureType::Type2D)
                .map_err(|e| format!("{name}: {e}"))?;
            out.push(Bound {
                slot,
                name,
                texture,
                format: format(t.view_format)?,
                dxgi: t.view_format,
                width: *width,
                height: *height,
            });
        }
        if out.is_empty() {
            return Err("no targets".into());
        }
        Ok(out)
    }

    fn depth_state(&self, d: &DepthStencil) -> Res<Retained<Obj<dyn MTLDepthStencilState>>> {
        let made = MTLDepthStencilDescriptor::new();
        if d.depth_enable {
            made.setDepthCompareFunction(compare(d.depth_func)?);
            made.setDepthWriteEnabled(d.depth_write);
        }
        if d.stencil_enable {
            let face = |f: &Face| -> Res<Retained<MTLStencilDescriptor>> {
                let s = MTLStencilDescriptor::new();
                s.setStencilCompareFunction(compare(f.func)?);
                s.setStencilFailureOperation(stencil_op(f.fail)?);
                s.setDepthFailureOperation(stencil_op(f.depth_fail)?);
                s.setDepthStencilPassOperation(stencil_op(f.pass)?);
                s.setReadMask(d.read_mask);
                s.setWriteMask(d.write_mask);
                Ok(s)
            };
            made.setFrontFaceStencil(Some(&*face(&d.front)?));
            made.setBackFaceStencil(Some(&*face(&d.back)?));
        }
        let state = self.gpu.dev.newDepthStencilStateWithDescriptor(&made);
        state.ok_or_else(|| "no depth state".into())
    }

    /// Repeat the draw. Anything that cannot be repeated exactly is an error that says what.
    pub fn draw(
        &mut self,
        s: &Sample,
        state: &State,
        pipeline: &Pipeline,
        vertex: &Function,
        fragment: Option<&Function>,
    ) -> Res<Drawn> {
        let mut unbound = vec![];
        let tables = buffer(&self.gpu.dev, &[], 8 * TABLE_WORDS)?;
        let mut tables = Tables {
            buffer: tables,
            words: vec![],
        };
        // Vertex buffers: address, then stride and length in one word.
        let mut list = vec![];
        for slot in (0..32).filter(|n| vertex.vertex_slots >> n & 1 == 1) {
            match s.vertex_buffers.iter().find(|v| v.slot == slot) {
                Some(v) => {
                    let (b, bytes) = self.data(&v.data, 0)?;
                    let left = bytes.saturating_sub(v.offset);
                    list.extend([b.gpuAddress() + v.offset, left << 32 | u64::from(v.stride)]);
                }
                None => {
                    unbound.push(format!("vertex buffer {slot}"));
                    list.extend([self.nothing.gpuAddress(), 0]);
                }
            }
        }
        let list = (!list.is_empty()).then(|| tables.put(&list)).transpose()?;
        let vs = self.arguments(vertex, &s.vertex_stage, &mut tables, &mut unbound);
        let vs = vs.map_err(|e| format!("vertex stage {e}"))?;
        let ps = fragment
            .map(|f| self.arguments(f, &s.pixel_stage, &mut tables, &mut unbound))
            .transpose()
            .map_err(|e| format!("pixel stage {e}"))?;
        let table = |all: [(usize, Option<u64>); 3]| {
            let d = MTL4ArgumentTableDescriptor::new();
            d.setMaxBufferBindCount(31);
            d.setInitializeBindings(true);
            let t = self.gpu.dev.newArgumentTableWithDescriptor_error(&d);
            let t = t.map_err(|e| say(&e))?;
            for (index, address) in all {
                if let Some(a) = address {
                    // SAFETY: the index is below 31 and the address is in a resident buffer.
                    unsafe { t.setAddress_atIndex(a, index) };
                }
            }
            Ok::<_, String>(t)
        };
        let vs = table([(16, list), (29, vs.0), (30, vs.1)])?;
        let ps = ps
            .map(|p| table([(16, None), (29, p.0), (30, p.1)]))
            .transpose()?;
        let index = match &s.index_buffer {
            Some(i) => {
                let (kind, bytes) = match i.format {
                    57 => (MTLIndexType::UInt16, 2),
                    42 => (MTLIndexType::UInt32, 4),
                    n => return Err(format!("index format {n}")),
                };
                Some((self.data(&i.data, 0)?, i.offset, kind, bytes))
            }
            None => None,
        };
        let topology = primitive(state.topology.ok_or("no topology")?)?;
        let depth = state.depth_stencil.as_ref();
        let depth = depth.ok_or("the default depth state was not expected")?;
        let raster = state.rasterizer.as_ref();
        let raster = raster.ok_or("the default rasterizer was not expected")?;
        let has_depth = state.depth_target.is_some();
        let depth = has_depth.then(|| self.depth_state(depth)).transpose()?;
        let dsv = state.depth_target.as_ref().map_or(0, |t| t.view_format);
        let (constant, shift) = d3d11::depth_bias(dsv, raster.depth_bias, raster.depth_bias_clamp)?;
        let [port] = s.viewports.as_slice() else {
            return Err(format!("{} viewports", s.viewports.len()));
        };

        let bound = self.targets(s, state)?;
        let width = bound.iter().map(|b| b.width).min().unwrap_or(0) as usize;
        let height = bound.iter().map(|b| b.height).min().unwrap_or(0) as usize;
        let full = [0, 0, width as i64, height as i64];
        let cut = match raster.scissor {
            true => *s.scissors.first().ok_or("no scissor rectangle")?,
            false => full,
        };
        let cut = scissor(cut, width, height);

        let pass = MTL4RenderPassDescriptor::new();
        for b in &bound {
            let keep = |a: &MTLRenderPassAttachmentDescriptor| {
                a.setTexture(Some(&b.texture));
                a.setLoadAction(MTLLoadAction::Load);
                a.setStoreAction(MTLStoreAction::Store);
            };
            if b.slot < 8 {
                // SAFETY: slot is below 8.
                let all = pass.colorAttachments();
                keep(&*unsafe { all.objectAtIndexedSubscript(b.slot) });
            } else {
                keep(&pass.depthAttachment());
                keep(&pass.stencilAttachment());
            }
        }

        // Where each target, or each plane of it, is read back to.
        let mut back = vec![];
        for b in &bound {
            let pixels = (b.width * b.height) as usize;
            let mut plane = |name: &str, bytes: usize, plane: MTLBlitOption| -> Res<()> {
                let to = buffer(&self.gpu.dev, &[], bytes * pixels)?;
                let at = Region {
                    slice: 0,
                    level: 0,
                    row: bytes * b.width as usize,
                    image: bytes * pixels,
                    size: size(b.width as usize, b.height as usize, 1),
                    plane,
                };
                back.push((b, name.to_string(), to, at));
                Ok(())
            };
            if b.format.kind == Kind::Plain {
                plane(&b.name, b.format.bytes, MTLBlitOption::None)?;
            } else {
                plane("depth", 4, MTLBlitOption::DepthFromDepthStencil)?;
                plane("stencil", 1, MTLBlitOption::StencilFromDepthStencil)?;
            }
        }
        tables.write();
        self.gpu.keep_buffer(&tables.buffer);
        back.iter().for_each(|b| self.gpu.keep_buffer(&b.2));

        let arg = |n: usize| s.arguments.get(n).copied().ok_or("too few arguments");
        // The capture holds signed numbers as 64-bit patterns.
        let signed = |n: usize| arg(n).map(|v| v as u32 as i32 as isize);
        // vertices or indices, instances, start, base vertex, first instance
        let (count, copies, start, base, first) = match s.call {
            1 => (arg(0)?, 1, arg(1)?, signed(2)?, 0),
            2 => (arg(0)?, 1, arg(1)?, 0, 0),
            3 => (arg(0)?, arg(1)?, arg(2)?, signed(3)?, arg(4)?),
            4 => (arg(0)?, arg(1)?, arg(2)?, 0, arg(3)?),
            n => return Err(format!("call kind {n}")),
        };
        if index.is_some() != matches!(s.call, 1 | 3) {
            return Err("indexed call without an index buffer, or the reverse".into());
        }
        self.gpu.run(|cmd| {
            Gpu::pass(cmd, &pass, |e| {
                let Some(cut) = cut else {
                    return; // an empty scissor: D3D11 draws nothing
                };
                e.setRenderPipelineState(pipeline);
                e.setViewport(MTLViewport {
                    originX: port[0],
                    originY: port[1],
                    width: port[2],
                    height: port[3],
                    znear: port[4] + shift,
                    zfar: port[5] + shift,
                });
                e.setScissorRect(cut);
                e.setCullMode(match raster.cull {
                    2 => MTLCullMode::Front,
                    3 => MTLCullMode::Back,
                    _ => MTLCullMode::None,
                });
                e.setFrontFacingWinding(match raster.front_ccw {
                    true => MTLWinding::CounterClockwise,
                    false => MTLWinding::Clockwise,
                });
                e.setTriangleFillMode(match raster.fill {
                    2 => MTLTriangleFillMode::Lines,
                    _ => MTLTriangleFillMode::Fill,
                });
                e.setDepthClipMode(match raster.depth_clip {
                    true => MTLDepthClipMode::Clip,
                    false => MTLDepthClipMode::Clamp,
                });
                e.setDepthBias_slopeScale_clamp(
                    constant,
                    raster.slope_bias,
                    raster.depth_bias_clamp,
                );
                if let Some(d) = &depth {
                    e.setDepthStencilState(Some(d));
                    e.setStencilReferenceValue(s.stencil_ref);
                }
                let [r, g, b, a] = s.blend_factor;
                e.setBlendColorRed_green_blue_alpha(r, g, b, a);
                e.setArgumentTable_atStages(&vs, MTLRenderStages::Vertex);
                if let Some(ps) = &ps {
                    e.setArgumentTable_atStages(ps, MTLRenderStages::Fragment);
                }
                // SAFETY: counts and ranges are the game's own, over its own buffers.
                unsafe {
                    match &index {
                        Some(((b, bytes), offset, kind, each)) => {
                            let at = offset + start * each;
                            e.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferLength_instanceCount_baseVertex_baseInstance(
                                topology, count as usize, *kind, b.gpuAddress() + at,
                                bytes.saturating_sub(at) as usize, copies as usize, base, first as usize,
                            );
                        }
                        None => e
                            .drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                                topology, start as usize, count as usize, copies as usize, first as usize,
                            ),
                    }
                }
            })?;
            Gpu::copy(cmd, |e| {
                back.iter()
                    .for_each(|(b, _, to, at)| e.texture_to_buffer(&b.texture, to, *at));
            })
        })?;
        let outputs = back
            .iter()
            .map(|(b, name, to, at)| {
                let mut bytes = read(to);
                bytes.truncate(at.image);
                Output {
                    name: name.clone(),
                    format: b.dxgi,
                    width: b.width,
                    height: b.height,
                    bytes,
                }
            })
            .collect();
        back.iter().for_each(|b| self.gpu.drop_buffer(&b.2));
        self.gpu.drop_buffer(&tables.buffer);
        bound.iter().for_each(|b| self.gpu.drop_texture(&b.texture));
        unbound.sort();
        unbound.dedup();
        Ok(Drawn { outputs, unbound })
    }
}

/// The captured target in the same shape as an [`Output`]: rows packed, unused bits gone.
pub fn expected(r: &Resource, name: &str, dxgi: u32, blobs: &str) -> Res<Vec<u8>> {
    let Resource::Texture {
        width,
        height,
        parts,
        ..
    } = r
    else {
        return Err("not a texture".into());
    };
    let part = parts.first().ok_or("no parts")?;
    let path = format!("{blobs}/{}.bin", part.blob);
    let raw = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
    let f = format(dxgi)?;
    let row = *width as usize * f.bytes;
    let lines = raw.chunks(part.row_pitch as usize).take(*height as usize);
    let tight: Vec<u8> = lines.flat_map(|l| &l[..row]).copied().collect();
    Ok(match (f.kind, name) {
        (Kind::Plain, _) => tight,
        (_, "stencil") => planes(&tight, f.kind).1,
        _ => planes(&tight, f.kind).0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_planes() {
        let mut raw = 0.25f32.to_le_bytes().to_vec();
        raw.extend([0x5a, 9, 9, 9]);
        let (d, s) = planes(&raw, Kind::Depth32);
        assert_eq!((d, s), (0.25f32.to_le_bytes().to_vec(), vec![0x5a]));
        let raw = 0x7fff_ffffu32.to_le_bytes();
        let (d, s) = planes(&raw, Kind::Depth24);
        assert_eq!((d, s), (1.0f32.to_le_bytes().to_vec(), vec![0x7f]));
    }

    #[test]
    fn scissors_stay_inside() {
        let r = scissor([-5, 10, 2000, 400], 960, 360).expect("not empty");
        assert_eq!((r.x, r.y, r.width, r.height), (0, 10, 960, 350));
        assert!(scissor([5, 5, 5, 90], 960, 360).is_none());
        assert!(scissor([970, 0, 990, 9], 960, 360).is_none());
    }

    #[test]
    fn unknown_numbers_are_refused() {
        assert!(format(19).is_err() && format(98).is_err());
        assert!(compare(0).is_err() && compare(9).is_err());
        assert!(stencil_op(0).is_err() && address(6).is_err() && primitive(33).is_err());
    }
}

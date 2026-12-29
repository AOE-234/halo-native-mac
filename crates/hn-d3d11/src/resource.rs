//! Buffers, textures, views, shaders, states and queries: what they are made of, and the methods they have themselves.
use crate::{
    Res,
    abi::*,
    com::{
        Block, Object, What, add_ref, get_device, get_private_data, methods, query_interface,
        release_object, set_private_data, set_private_interface, sure,
    },
    formats::{self, Format, Layout},
    gpu::{Bytes, Gpu, Hazard, MetalBuffer, MetalTexture, Retire, Trash},
    shader::Shader,
};
use hn_abi::pipeline::InputElement;
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_foundation::NSRange;
use objc2_metal::*;
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};

// --- buffers ---

pub(crate) enum Store {
    /// Metal memory. The GPU may write to it.
    Metal(MetalBuffer),
    /// Only game memory: dynamic buffers, and all constant buffers, because they change between draws. The GPU gets a
    /// copy of what it reads, made when it is drawn. Except after a Map with DISCARD of up to 256 KB, if a page is free:
    /// then the game writes into that shared page (`gpu::MappedSlice`), which the GPU reads directly, without a copy.
    Game,
}

/// The newest copy of a [`Store::Game`] buffer for the GPU.
#[derive(Clone, Copy)]
pub(crate) struct Copied {
    pub version: u64,
    pub serial: u64,
    /// The bytes that were copied, and where byte 0 would be.
    pub from: usize,
    pub to: usize,
    pub base: u64,
}

#[derive(Default)]
pub(crate) struct BufferLive {
    /// Two more blocks private to this dynamic buffer, only when the producer runs ahead.
    pub spare: [Option<Block>; 2],
    pub direct: Option<crate::gpu::MappedSlice>,
    pub game: Option<Block>,
    pub version: u64,
    pub copied: Option<Copied>,
    pub mapped: u32,
    /// Constant buffers: shaders read this far, so there have to be zeros.
    pub declared: usize,
    /// Last GPU copy involving this buffer, including updates. Staging maps
    /// and CPU copies of geometry must wait for these operations.
    pub used: u64,
}

impl BufferLive {
    /// The buffer's own memory, which never moves, with everything that was written so far. Previous GPU
    /// readers keep their immutable slice while the game writes here.
    pub fn keep_own(&mut self) -> Res<&Block> {
        let game = self.game.as_ref().ok_or("a buffer without memory")?;
        if let Some(old) = self.direct.take() {
            // SAFETY: this buffer is unmapped and its bytes are still held by old.
            game.fill(0, unsafe { old.bytes() });
        }
        Ok(game)
    }
    /// SAFETY: the caller holds the turn and the game is not writing.
    pub unsafe fn bytes(&self) -> Res<&[u8]> {
        // SAFETY: both kinds of memory are pinned for this borrow.
        unsafe {
            match &self.direct {
                Some(s) => Ok(s.bytes()),
                None => Ok(self.game.as_ref().ok_or("a buffer without memory")?.bytes()),
            }
        }
    }
}

pub(crate) struct Buffer {
    retire: Retire,
    pub hazard: Hazard,
    pub desc: BufferDesc,
    pub store: Store,
    /// The GPU address of [`Store::Metal`], which never changes.
    at: u64,
    pub live: RefCell<BufferLive>,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        if let Store::Metal(b) = &self.store {
            self.retire.push(Trash::Buffer(b.clone()));
        }
    }
}

/// Small vertex-only and index-only buffers are often copied straight back
/// to the CPU at spawn. No shader can write either kind. Bound the size of
/// the copy that can run synchronously under the context lock.
pub(crate) fn shared_geometry(desc: &BufferDesc) -> bool {
    const VERTEX: u32 = 1;
    const INDEX: u32 = 2;
    desc.usage == DEFAULT && matches!(desc.bind, VERTEX | INDEX) && desc.bytes <= 256 * 1024
}

impl Buffer {
    pub fn new(gpu: &mut Gpu, desc: BufferDesc, data: Option<&[u8]>) -> Res<Self> {
        let len = desc.bytes as usize;
        if len == 0 {
            return Err("a buffer of 0 bytes".into());
        }
        if desc.misc & !(MISC_RAW | MISC_STRUCTURED | MISC_INDIRECT) != 0 {
            return Err(format!("buffer misc flags {:#x}", desc.misc));
        }
        let in_game = desc.usage == DYNAMIC || desc.bind & BIND_CONSTANT != 0;
        let mut live = BufferLive::default();
        let hazard = Hazard::default();
        let store = if in_game {
            Store::Game
        } else {
            // Immutable index buffers are also read by vertex_range on the CPU.
            let private = desc.cpu == 0
                && matches!(desc.usage, IMMUTABLE | DEFAULT)
                && !shared_geometry(&desc)
                && !(desc.usage == IMMUTABLE && desc.bind & 2 != 0);
            let b = if desc.usage == STAGING {
                gpu.staging(len)?
            } else if private {
                let b = gpu
                    .device
                    .newBufferWithLength_options(
                        len.max(16),
                        MTLResourceOptions::StorageModePrivate,
                    )
                    .ok_or("no private buffer")?;
                gpu.keep(Obj::from_ref(&*b));
                if let Some(d) = data {
                    let s = gpu.slice(len)?;
                    s.fill(0, d);
                    let e = gpu.compute()?;
                    gpu.access(&hazard, MTLStages::Blit, true);
                    // SAFETY: both buffers have len bytes and remain resident through submission.
                    unsafe {
                        e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                            &s.buffer, s.offset, &b, 0, len,
                        );
                    }
                }
                b
            } else {
                gpu.buffer(len)?
            };
            if !private && let Some(d) = data {
                // SAFETY: the buffer has `len` bytes and the GPU does not know it yet.
                unsafe {
                    b.contents()
                        .cast::<u8>()
                        .as_ptr()
                        .copy_from_nonoverlapping(d.as_ptr(), len)
                };
            }
            Store::Metal(b)
        };
        if in_game {
            let block = Block::new(len)?;
            match data {
                Some(d) => block.fill(0, d),
                None => block.fill(0, &vec![0; len]),
            }
            live.game = Some(block);
        }
        let at = match &store {
            Store::Metal(b) => b.gpuAddress(),
            Store::Game => 0,
        };
        Ok(Self {
            retire: gpu.retire.clone(),
            desc,
            hazard,
            store,
            at,
            live: RefCell::new(live),
        })
    }

    /// The whole buffer as a texture of single numbers or groups of them, which is how Metal reads and writes a typed one.
    pub fn typed(&self, gpu: &mut Gpu, format: u32) -> Res<(MetalTexture, usize)> {
        let Store::Metal(b) = &self.store else {
            return Err("a typed view of a buffer that the game changes itself".into());
        };
        let f = formats::view_format(format)?;
        let count = self.desc.bytes as usize / f.bytes;
        // Counting up from several threads needs a right of its own, and only these two formats have it.
        let mut usage = MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite;
        if matches!(f.metal, MTLPixelFormat::R32Uint | MTLPixelFormat::R32Sint) {
            usage |= MTLTextureUsage::ShaderAtomic;
        }
        // SAFETY: the count fits the buffer, checked by Metal too.
        let texture = unsafe {
            let d = MTLTextureDescriptor::textureBufferDescriptorWithPixelFormat_width_resourceOptions_usage(
                f.metal,
                count,
                b.resourceOptions(),
                usage,
            );
            b.newTextureWithDescriptor_offset_bytesPerRow(&d, 0, count * f.bytes)
        }
        .ok_or_else(|| format!("no typed view of DXGI_FORMAT {format} on a buffer"))?;
        gpu.keep_view(Obj::from_ref(&*texture));
        Ok((texture, f.bytes))
    }

    /// A snapshot that covers every possible index, without scanning the indices.
    pub fn whole_address(&self, serial: u64) -> Option<u64> {
        if let Store::Metal(_) = self.store {
            return Some(self.at);
        }
        let live = self.live.borrow();
        if let Some(s) = &live.direct
            && live.declared <= self.desc.bytes as usize
        {
            return Some(s.address(serial));
        }
        let c = live.copied?;
        (c.version == live.version
            && c.serial == serial
            && c.from == 0
            && c.to == self.desc.bytes as usize)
            .then_some(c.base)
    }

    pub fn read(&self, gpu: &mut Gpu, stage: MTLStages) {
        if matches!(self.store, Store::Metal(_)) {
            gpu.access(&self.hazard, stage, false);
        }
    }

    /// The GPU address of byte 0, good for bytes `from..to` in this submission.
    #[inline]
    pub fn address(&self, gpu: &mut Gpu, from: usize, to: usize) -> Res<u64> {
        match &self.store {
            Store::Metal(_) => Ok(self.at),
            Store::Game => {
                let to = to.min(self.desc.bytes as usize);
                let from = from.min(to) & !15;
                let mut live = self.live.borrow_mut();
                if let Some(s) = &live.direct
                    && live.declared <= self.desc.bytes as usize
                {
                    return Ok(s.address(gpu.serial));
                }
                if let Some(c) = live.copied
                    && c.version == live.version
                    && c.serial == gpu.serial
                    && c.from <= from
                    && to <= c.to
                {
                    return Ok(c.base);
                }
                let s = self.copy(gpu, &live, from, to)?;
                let base = s.gpu.wrapping_sub(from as u64);
                live.copied = Some(Copied {
                    version: live.version,
                    serial: gpu.serial,
                    from,
                    to,
                    base,
                });
                Ok(base)
            }
        }
    }

    fn copy(&self, gpu: &mut Gpu, live: &BufferLive, from: usize, to: usize) -> Res<Bytes> {
        let s = gpu.bytes((to - from).max(live.declared).max(16))?;
        // SAFETY: the game is in this call or waits for the turn, so it does not write now.
        s.fill(0, &unsafe { live.bytes()? }[from..to]);
        s.zero(to - from);
        Ok(s)
    }

    /// Metal memory to copy `from..to` out of, and where `from` lies in it.
    pub fn source(&self, gpu: &mut Gpu, from: usize, to: usize) -> Res<(MetalBuffer, usize)> {
        match &self.store {
            Store::Metal(b) => Ok((b.clone(), from)),
            Store::Game => {
                let live = self.live.borrow();
                if let Some(s) = &live.direct {
                    return Ok(s.source(gpu.serial, from));
                }
                let game = live.game.as_ref().ok_or("a buffer without memory")?;
                let s = gpu.slice(to - from)?;
                // SAFETY: as in `copy`.
                s.fill(0, &unsafe { game.bytes() }[from..to]);
                Ok((s.buffer, s.offset))
            }
        }
    }
}

// --- textures ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub width: usize,
    pub height: usize,
    pub depth: usize,
    pub mips: usize,
    pub array: usize,
}

impl Shape {
    pub fn level(&self, mip: usize) -> MTLSize {
        let at = |v: usize| (v >> mip).max(1);
        MTLSize {
            width: at(self.width),
            height: at(self.height),
            depth: at(self.depth),
        }
    }
    pub fn parts(&self) -> usize {
        self.mips * self.array
    }
}

/// How one level of one slice lies in memory. For depth formats, how the *game* sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rows {
    pub row: usize,
    pub image: usize,
    pub bytes: usize,
}

impl Rows {
    /// With rows on a 256-byte line, for mapped memory.
    pub fn mapped(f: &Format, size: MTLSize) -> Self {
        let (row, lines) = f.rows(size.width, size.height);
        let row = row.next_multiple_of(256);
        Self {
            row,
            image: row * lines,
            bytes: row * lines * size.depth,
        }
    }
}

/// Where a staging texture keeps one part: colour or depth first, then the stencil plane.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub at: usize,
    pub rows: Rows,
    pub stencil: Option<(usize, Rows)>,
}

pub(crate) enum Pixels {
    Metal(RefCell<MetalTexture>),
    /// Staging: a buffer with every part one after the other.
    Linear(MetalBuffer, Vec<Place>),
}

#[derive(Default)]
pub(crate) struct TextureLive {
    /// Game memory of each part, once it was mapped.
    pub game: Vec<Option<Block>>,
    pub mapped: Vec<u32>,
    /// Joined depth/stencil copies only. Plain staging maps use Metal memory directly.
    pub read_valid: Vec<bool>,
    pub min_lod: f32,
    pub used: Vec<u64>,
}

struct CachedView {
    format: MTLPixelFormat,
    kind: MTLTextureType,
    range: Range,
    swizzle: Option<[MTLTextureSwizzle; 4]>,
    texture: MetalTexture,
}

pub(crate) struct Texture {
    retire: Retire,
    pub hazard: Hazard,
    pub ring: Vec<Texture>,
    pub active: Cell<usize>,
    /// The number of the last picture for which something was drawn or copied into it, and of the last for which a drawing
    /// into it was left out (`left_out`).
    pub filled: Cell<u64>,
    pub missed: Cell<u64>,
    promoted: Cell<bool>,
    views: RefCell<Vec<CachedView>>,
    pub shape: Shape,
    pub line: bool,
    pub format: Format,
    pub dxgi: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu: u32,
    pub misc: u32,
    pub pixels: Pixels,
    pub live: RefCell<TextureLive>,
}

impl Drop for Texture {
    fn drop(&mut self) {
        for v in self.views.get_mut().drain(..) {
            self.retire.push(Trash::Texture(v.texture));
        }
        self.retire.push(match &self.pixels {
            Pixels::Metal(t) => Trash::Texture(t.borrow().clone()),
            Pixels::Linear(b, _) => Trash::Buffer(b.clone()),
        });
    }
}

/// The planes a format is copied in: bytes of a pixel (or block) and Metal's name for it.
pub(crate) fn planes(f: &Format) -> Vec<(usize, MTLBlitOption)> {
    match f.layout {
        Layout::Plain => vec![(f.bytes, MTLBlitOption::None)],
        Layout::Depth32 => vec![(4, MTLBlitOption::None)],
        Layout::Depth16 => vec![(2, MTLBlitOption::None)],
        Layout::Depth32Stencil | Layout::Depth24Stencil => vec![
            (4, MTLBlitOption::DepthFromDepthStencil),
            (1, MTLBlitOption::StencilFromDepthStencil),
        ],
    }
}

/// Splits one row as the game sees it into our depth and stencil rows.
pub(crate) fn split_row(layout: Layout, game: &[u8], depth: &mut Vec<u8>, stencil: &mut Vec<u8>) {
    match layout {
        Layout::Depth32Stencil => {
            for p in game.as_chunks::<8>().0 {
                depth.extend_from_slice(&p[..4]);
                stencil.push(p[4]);
            }
        }
        Layout::Depth24Stencil => {
            for p in game.as_chunks::<4>().0 {
                depth.extend_from_slice(
                    &formats::depth_from_24(u32::from_le_bytes(*p)).to_le_bytes(),
                );
                stencil.push(p[3]);
            }
        }
        Layout::Plain | Layout::Depth32 | Layout::Depth16 => depth.extend_from_slice(game),
    }
}

/// The reverse of [`split_row`].
pub(crate) fn join_row(layout: Layout, depth: &[u8], stencil: &[u8]) -> Vec<u8> {
    let pixels = depth.as_chunks::<4>().0.iter().zip(stencil);
    match layout {
        Layout::Depth32Stencil => pixels
            .flat_map(|(d, s)| [d[0], d[1], d[2], d[3], *s, 0, 0, 0])
            .collect(),
        Layout::Depth24Stencil => pixels
            .flat_map(|(d, s)| {
                (formats::depth_to_24(f32::from_le_bytes(*d)) | u32::from(*s) << 24).to_le_bytes()
            })
            .collect(),
        Layout::Plain | Layout::Depth32 | Layout::Depth16 => depth.to_vec(),
    }
}

pub(crate) struct TextureDesc {
    pub shape: Shape,
    /// A 1D texture for the game. The converted shaders read those as 2D textures with one row, so that is what it is.
    pub line: bool,
    pub flat: bool,
    pub format: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu: u32,
    pub misc: u32,
}

fn texture_usage(bind: u32) -> MTLTextureUsage {
    let mut usage = MTLTextureUsage::empty();
    // A D3D unordered view permits reads too, even without an SRV.
    if bind & (BIND_SHADER | BIND_UNORDERED) != 0 {
        usage |= MTLTextureUsage::ShaderRead;
    }
    if bind & (BIND_TARGET | BIND_DEPTH) != 0 {
        usage |= MTLTextureUsage::RenderTarget;
    }
    if bind & BIND_UNORDERED != 0 {
        usage |= MTLTextureUsage::ShaderWrite;
    }
    usage
}

#[test]
fn render_targets_request_only_their_binding_usage() {
    assert_eq!(texture_usage(BIND_TARGET), MTLTextureUsage::RenderTarget);
    let flags = texture_usage(BIND_SHADER | BIND_TARGET);
    assert!(flags.contains(MTLTextureUsage::ShaderRead));
    assert!(!flags.contains(MTLTextureUsage::PixelFormatView));
}

impl Texture {
    pub fn new(gpu: &mut Gpu, d: TextureDesc) -> Res<Self> {
        let s = d.shape;
        let format = formats::texture_format(d.format, d.bind & BIND_DEPTH != 0)?;
        if d.misc & !(MISC_CUBE | MISC_CLAMP | MISC_MIPS) != 0
            || (d.misc & MISC_MIPS != 0 && d.bind & BIND_TARGET == 0)
        {
            return Err(format!("texture misc flags {:#x}", d.misc));
        }
        let cube = d.misc & MISC_CUBE != 0;
        if s.width == 0
            || s.height == 0
            || s.depth == 0
            || s.array == 0
            || (cube && !s.array.is_multiple_of(6))
        {
            return Err(format!("a texture of {s:?}, cube: {cube}"));
        }
        let pixels = if d.usage == STAGING {
            let mut places = vec![];
            let mut at = 0;
            for part in 0..s.parts() {
                let size = s.level(part % s.mips);
                let mut plane = |bytes: usize| {
                    let row = (size.width.div_ceil(format.side) * bytes).next_multiple_of(256);
                    let image = row * size.height.div_ceil(format.side);
                    let rows = Rows {
                        row,
                        image,
                        bytes: image * size.depth,
                    };
                    let start = at;
                    at += rows.bytes;
                    (start, rows)
                };
                let all: Vec<_> = planes(&format).iter().map(|p| plane(p.0)).collect();
                places.push(Place {
                    at: all[0].0,
                    rows: all[0].1,
                    stencil: all.get(1).copied(),
                });
            }
            Pixels::Linear(gpu.staging(at)?, places)
        } else {
            let t = MTLTextureDescriptor::new();
            t.setTextureType(match (d.flat, cube, s.array) {
                (false, ..) => MTLTextureType::Type3D,
                (true, true, 6) => MTLTextureType::TypeCube,
                (true, true, _) => MTLTextureType::TypeCubeArray,
                (true, false, 1) => MTLTextureType::Type2D,
                (true, false, _) => MTLTextureType::Type2DArray,
            });
            t.setPixelFormat(format.metal);
            t.setStorageMode(MTLStorageMode::Private);
            let usage = texture_usage(d.bind);
            t.setUsage(usage);
            // SAFETY: a size Metal cannot make comes back as no texture.
            unsafe {
                t.setWidth(s.width);
                t.setHeight(s.height);
                t.setDepth(s.depth);
                t.setMipmapLevelCount(s.mips);
                t.setArrayLength(if cube { s.array / 6 } else { s.array });
            }
            let made = gpu.device.newTextureWithDescriptor(&t);
            let made =
                made.ok_or_else(|| format!("no texture of {s:?}, DXGI_FORMAT {}", d.format))?;
            gpu.keep(Obj::from_ref(&*made));
            Pixels::Metal(RefCell::new(made))
        };
        Ok(Self {
            retire: gpu.retire.clone(),
            hazard: Hazard::default(),
            ring: Vec::new(),
            active: Cell::new(0),
            filled: Cell::default(),
            missed: Cell::default(),
            promoted: Cell::new(false),
            views: RefCell::default(),
            shape: s,
            line: d.line,
            format,
            dxgi: d.format,
            usage: d.usage,
            bind: d.bind,
            cpu: d.cpu,
            misc: d.misc,
            pixels,
            live: RefCell::new(TextureLive {
                game: (0..s.parts()).map(|_| None).collect(),
                mapped: vec![0; s.parts()],
                used: vec![0; s.parts()],
                read_valid: if d.usage == STAGING && format.has_stencil() {
                    vec![false; s.parts()]
                } else {
                    vec![]
                },
                ..TextureLive::default()
            }),
        })
    }

    pub fn current(&self) -> &Self {
        match self.active.get() {
            0 => self,
            i => &self.ring[i - 1],
        }
    }
    pub fn metal(&self) -> Res<MetalTexture> {
        match &self.pixels {
            Pixels::Metal(t) => Ok(t.borrow().clone()),
            Pixels::Linear(..) => Err("a staging texture where the GPU needs a real one".into()),
        }
    }

    /// Move all levels exactly once, before constructing a view with a different
    /// interpretation of the bits. Existing views resolve against the new allocation.
    /// For a swap-chain back buffer, promote every slot in the ring together so later
    /// frames never need to promote inside an active render pass.
    pub fn allow_format(&self, gpu: &mut Gpu, wanted: MTLPixelFormat) -> Res<()> {
        if self.promoted.get()
            || wanted == MTLPixelFormat::X32_Stencil8
            || formats::without_srgb(wanted) == formats::without_srgb(self.format.metal)
        {
            return Ok(());
        }
        if self.format.is_depth() {
            return Err("incompatible depth view".into());
        }
        self.promote_one(gpu)?;
        for slot in &self.ring {
            if !slot.promoted.get() {
                slot.promote_one(gpu)?;
            }
        }
        Ok(())
    }

    fn promote_one(&self, gpu: &mut Gpu) -> Res<()> {
        let Pixels::Metal(storage) = &self.pixels else {
            return Err("a staging view".into());
        };
        let old = storage.borrow().clone();
        let d = MTLTextureDescriptor::new();
        d.setTextureType(old.textureType());
        d.setPixelFormat(old.pixelFormat());
        d.setStorageMode(MTLStorageMode::Private);
        d.setUsage(old.usage() | MTLTextureUsage::PixelFormatView);
        // SAFETY: exactly the dimensions of a live Metal texture.
        unsafe {
            d.setWidth(old.width());
            d.setHeight(old.height());
            d.setDepth(old.depth());
            d.setArrayLength(old.arrayLength());
            d.setMipmapLevelCount(old.mipmapLevelCount());
        }
        let new = gpu
            .device
            .newTextureWithDescriptor(&d)
            .ok_or("no texture for format views")?;
        let e = gpu.compute()?;
        gpu.keep(Obj::from_ref(&*new));
        gpu.access(&self.hazard, MTLStages::Blit, true);
        // SAFETY: the two private textures have identical types, dimensions and formats.
        unsafe { e.copyFromTexture_toTexture(&old, &new) };
        for v in self.views.borrow_mut().drain(..) {
            self.retire.push(Trash::Texture(v.texture));
        }
        self.retire.push(Trash::Texture(storage.replace(new)));
        self.promoted.set(true);
        gpu.rebound = true;
        Ok(())
    }

    pub fn copy_view(&self, gpu: &mut Gpu, format: MTLPixelFormat) -> Res<MetalTexture> {
        let whole = self.metal()?;
        if format == self.format.metal {
            return Ok(whole);
        }
        let range = Range {
            mip: 0,
            mips: self.shape.mips,
            slice: 0,
            slices: self.shape.array,
        };
        self.cached(gpu, format, whole.textureType(), range, None, || {
            whole.newTextureViewWithPixelFormat(format)
        })
    }

    fn cached(
        &self,
        gpu: &mut Gpu,
        format: MTLPixelFormat,
        kind: MTLTextureType,
        range: Range,
        swizzle: Option<[MTLTextureSwizzle; 4]>,
        make: impl FnOnce() -> Option<MetalTexture>,
    ) -> Res<MetalTexture> {
        let mut views = self.views.borrow_mut();
        if let Some(v) = views
            .iter()
            .find(|v| (v.format, v.kind, v.range, v.swizzle) == (format, kind, range, swizzle))
        {
            return Ok(v.texture.clone());
        }
        let texture =
            make().ok_or_else(|| format!("no {format:?} view of DXGI_FORMAT {}", self.dxgi))?;
        gpu.keep_view(Obj::from_ref(&*texture));
        views.push(CachedView {
            format,
            kind,
            range,
            swizzle,
            texture: texture.clone(),
        });
        Ok(texture)
    }

    pub fn is_cube(&self) -> bool {
        self.misc & MISC_CUBE != 0
    }
}

// --- views ---

/// The levels and slices of a texture that a view covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    pub mip: usize,
    pub mips: usize,
    pub slice: usize,
    pub slices: usize,
}

pub(crate) enum Seen {
    /// First byte and number of bytes.
    Buffer(usize, usize),
    /// A buffer of plain numbers: the whole of it as Metal's kind of texture, then the view's first element and number.
    Typed(MetalTexture, u32, u32),
    Texture {
        range: Range,
        /// An attachment uses a whole-texture view with a separate level and slice.
        source: Range,
    },
}

/// What a shader's table says about a texture: Metal's number for it, and its slices.
pub(crate) type ForShader = (u64, u64);

pub(crate) struct View {
    pub of: Arc<Object>,
    pub format: u32,
    pub dimension: u32,
    /// Depth views: which planes are only read.
    pub flags: u32,
    /// The description as `GetDesc` gives it.
    pub desc: [u32; 6],
    pub seen: Seen,
    /// The answers of [`for_shader`](Self::for_shader), for one image and for an array: Metal is asked only once.
    told: Cell<[Option<ForShader>; 2]>,
    generation: Cell<usize>,
}

impl Drop for View {
    fn drop(&mut self) {
        if let Seen::Typed(t, ..) = &self.seen
            && let What::Buffer(b) = &self.of.what
        {
            b.retire.push(Trash::Texture(t.clone()));
        }
    }
}

/// Metal's name for `D3D11_SRV_DIMENSION`.
fn kind(dimension: u32) -> Res<MTLTextureType> {
    Ok(match dimension {
        4 => MTLTextureType::Type2D,
        5 => MTLTextureType::Type2DArray,
        8 => MTLTextureType::Type3D,
        9 => MTLTextureType::TypeCube,
        10 => MTLTextureType::TypeCubeArray,
        n => return Err(format!("D3D11_SRV_DIMENSION {n} is not supported")),
    })
}

impl View {
    pub fn new(
        of: Arc<Object>,
        (format, dimension, flags): (u32, u32, u32),
        desc: [u32; 6],
        seen: Seen,
    ) -> Self {
        Self {
            of,
            format,
            dimension,
            flags,
            desc,
            seen,
            told: Cell::default(),
            generation: Cell::default(),
        }
    }

    /// `dimension` in `D3D11_SRV_DIMENSION`'s numbers.
    pub fn of_texture(
        gpu: &mut Gpu,
        of: Arc<Object>,
        format: u32,
        dimension: u32,
        flags: u32,
        range: Range,
        desc: [u32; 6],
    ) -> Res<Self> {
        let root = of.what.texture_root()?;
        let s = root.shape;
        if range.mips == 0
            || range.slices == 0
            || range.mip + range.mips > s.mips
            || range.slice + range.slices > s.array.max(if dimension == 8 { s.depth } else { 1 })
        {
            return Err(format!("a view of {range:?} on a texture of {s:?}"));
        }
        make_view(gpu, root, format, kind(dimension)?, range)?;
        let seen = Seen::Texture {
            range,
            source: range,
        };
        Ok(Self::new(of, (format, dimension, flags), desc, seen))
    }

    pub fn range(&self) -> Option<Range> {
        match &self.seen {
            Seen::Texture { range, .. } => Some(*range),
            Seen::Buffer(..) | Seen::Typed(..) => None,
        }
    }

    pub fn plain(&self, gpu: &mut Gpu) -> Res<MetalTexture> {
        let Seen::Texture { source, .. } = self.seen else {
            return Err("no texture".into());
        };
        make_view(
            gpu,
            self.of.what.texture_root()?,
            self.format,
            kind(self.dimension)?,
            source,
        )
    }
    pub fn hazard(&self) -> Res<&Hazard> {
        Ok(match &self.of.what {
            What::Buffer(b) => &b.hazard,
            what => &what.texture()?.hazard,
        })
    }

    /// The number of the texture as a shader declares it, and how many slices it has.
    #[inline]
    pub fn for_shader(&self, gpu: &mut Gpu, array_wanted: bool) -> Res<ForShader> {
        if let What::Texture2D(t) | What::Texture3D(t) = &self.of.what {
            let generation = 2 * t.active.get() + usize::from(t.current().promoted.get());
            if self.generation.replace(generation) != generation {
                self.told.set([None; 2]);
            }
        }
        let mut told = self.told.get();
        if let Some(known) = told[usize::from(array_wanted)] {
            return Ok(known);
        }
        let new = match &self.seen {
            // The view's first element and how many it has, in place of slices.
            Seen::Typed(t, first, count) => (
                t.gpuResourceID().to_raw(),
                u64::from(*count) << 32 | u64::from(*first),
            ),
            _ => self.made_for_shader(gpu, array_wanted)?,
        };
        told[usize::from(array_wanted)] = Some(new);
        self.told.set(told);
        Ok(new)
    }
    #[cold]
    fn made_for_shader(&self, gpu: &mut Gpu, array_wanted: bool) -> Res<ForShader> {
        let number = |t: &MetalTexture| t.gpuResourceID().to_raw();
        use MTLTextureType as T;
        let Seen::Texture { range, .. } = &self.seen else {
            return Err("a buffer where the shader reads a texture".into());
        };
        let natural = kind(self.dimension)?;
        let wanted = match (natural, array_wanted) {
            (T::Type2D, true) => T::Type2DArray,
            (T::Type2DArray, false) => T::Type2D,
            (T::TypeCube, true) => T::TypeCubeArray,
            (T::TypeCubeArray, false) => T::TypeCube,
            (t, _) => t,
        };
        let slices = if wanted == T::Type2D {
            1
        } else {
            range.slices as u64
        };
        if wanted == natural {
            return Ok((number(&self.plain(gpu)?), slices));
        }
        let only = Range {
            slices: match wanted {
                T::Type2D => 1,
                T::TypeCube => 6,
                _ => range.slices,
            },
            ..*range
        };
        let t = make_view(gpu, self.of.what.texture_root()?, self.format, wanted, only)?;
        let new = (number(&t), slices);
        Ok(new)
    }
}

fn make_view(
    gpu: &mut Gpu,
    root: &Texture,
    format: u32,
    kind: MTLTextureType,
    r: Range,
) -> Res<MetalTexture> {
    let t = root.current();
    let mut f = formats::view_format(format)?;
    // R32_FLOAT or R16_UNORM of a depth texture without a stencil: Metal reads the depth format itself, the same number.
    let depth_as_red = formats::depth_read_as_red(format, t.format.layout);
    if depth_as_red {
        f = t.format;
    }
    let same_family =
        f.bytes == t.format.bytes && f.side == t.format.side && f.is_depth() == t.format.is_depth();
    if !same_family && !(f.metal == MTLPixelFormat::Depth32Float_Stencil8 && t.format.has_stencil())
    {
        return Err(format!(
            "a view of DXGI_FORMAT {format} on a texture of {}",
            t.dxgi
        ));
    }
    let changes = f.metal != t.format.metal;
    let stencil = f.metal == MTLPixelFormat::X32_Stencil8;
    root.allow_format(gpu, f.metal)?;
    let whole = t.metal()?;
    let slices = if kind == MTLTextureType::Type3D {
        1
    } else {
        r.slices
    };
    let first = if kind == MTLTextureType::Type3D {
        0
    } else {
        r.slice
    };
    let all = r.mip == 0
        && r.mips == t.shape.mips
        && first == 0
        && (slices == t.shape.array || kind == MTLTextureType::Type3D)
        && kind == whole.textureType();
    if all && !changes && !f.opaque && !depth_as_red && f.metal != MTLPixelFormat::ABGR4Unorm {
        return Ok(whole.clone());
    }
    let (levels, slices) = (NSRange::new(r.mip, r.mips), NSRange::new(first, slices));
    use MTLTextureSwizzle as S;
    let swizzle = if f.opaque {
        Some([S::Red, S::Green, S::Blue, S::One])
    } else if stencil {
        // Direct3D has the stencil in green, Metal in red.
        Some([S::Zero, S::Red, S::Zero, S::One])
    } else if f.metal == MTLPixelFormat::ABGR4Unorm {
        Some(formats::BGRA4)
    } else if depth_as_red {
        // What a format with one channel gives for the other three.
        Some([S::Red, S::Zero, S::Zero, S::One])
    } else {
        None
    };
    // SAFETY: levels and slices were compared with the texture's own.
    t.cached(gpu, f.metal, kind, r, swizzle, || unsafe {
        if let Some([red, green, blue, alpha]) = swizzle {
            whole.newTextureViewWithPixelFormat_textureType_levels_slices_swizzle(
                f.metal,
                kind,
                levels,
                slices,
                MTLTextureSwizzleChannels {
                    red,
                    green,
                    blue,
                    alpha,
                },
            )
        } else {
            whole.newTextureViewWithPixelFormat_textureType_levels_slices(
                f.metal, kind, levels, slices,
            )
        }
    })
}

// --- shaders and states ---

pub(crate) struct ShaderBody {
    pub shader: Shader,
}

pub(crate) struct InputLayout {
    pub elements: Vec<InputElement>,
}

/// What a vertex buffer slot needs: bytes read per step, and how it steps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slot {
    pub extent: u32,
    pub per_instance: bool,
    pub step_rate: u32,
}

impl InputLayout {
    pub fn slot(&self, slot: u32) -> Slot {
        let mut next = [0u32; 32];
        let mut s = Slot {
            extent: 0,
            per_instance: false,
            step_rate: 0,
        };
        for e in &self.elements {
            let at = crate::archive::place(e.slot, e.offset, e.format, &mut next);
            if e.slot == slot {
                s.extent = s
                    .extent
                    .max(at + formats::attribute_format(e.format).unwrap_or(16));
                s.per_instance = e.per_instance;
                s.step_rate = e.step_rate;
            }
        }
        s
    }
}

pub(crate) struct BlendState {
    pub desc: BlendDesc,
}

type MetalDepthState = Retained<Obj<dyn MTLDepthStencilState>>;
pub(crate) struct DepthStencilState {
    retire: Retire,
    pub desc: DepthStencilDesc,
    pub with_stencil: MetalDepthState,
    pub without: MetalDepthState,
}

impl Drop for DepthStencilState {
    fn drop(&mut self) {
        self.retire.push(Trash::Depth(self.with_stencil.clone()));
        self.retire.push(Trash::Depth(self.without.clone()));
    }
}

impl DepthStencilState {
    pub fn new(gpu: &Gpu, desc: DepthStencilDesc) -> Res<Self> {
        let make = |stencil: bool| -> Res<MetalDepthState> {
            let made = MTLDepthStencilDescriptor::new();
            if desc.depth_enable != 0 {
                made.setDepthCompareFunction(formats::compare(desc.depth_func)?);
                made.setDepthWriteEnabled(desc.depth_write != 0);
            }
            if stencil && desc.stencil_enable != 0 {
                let face = |f: &FaceDesc| -> Res<Retained<MTLStencilDescriptor>> {
                    let s = MTLStencilDescriptor::new();
                    s.setStencilCompareFunction(formats::compare(f.func)?);
                    s.setStencilFailureOperation(formats::stencil_op(f.fail)?);
                    s.setDepthFailureOperation(formats::stencil_op(f.depth_fail)?);
                    s.setDepthStencilPassOperation(formats::stencil_op(f.pass)?);
                    s.setReadMask(desc.read_mask.into());
                    s.setWriteMask(desc.write_mask.into());
                    Ok(s)
                };
                made.setFrontFaceStencil(Some(&*face(&desc.front)?));
                made.setBackFaceStencil(Some(&*face(&desc.back)?));
            }
            let state = gpu.device.newDepthStencilStateWithDescriptor(&made);
            state.ok_or_else(|| "no depth state".into())
        };
        Ok(Self {
            retire: gpu.retire.clone(),
            desc,
            with_stencil: make(true)?,
            without: make(false)?,
        })
    }
}

/// Two Metal samplers, as the converted shaders want them: the second is for cubes, whose edges Direct3D filters across
/// whatever the address mode says. Metal has a limited number, so equal descriptions share one pair, kept for good.
#[derive(Clone, Copy)]
pub(crate) struct Sampler {
    pub desc: SamplerDesc,
    pub ids: [u64; 2],
    pub close_border: bool,
}

pub(crate) type SamplerPair = [Retained<Obj<dyn MTLSamplerState>>; 2];

pub(crate) fn make_samplers(gpu: &Gpu, s: &SamplerDesc) -> Res<SamplerPair> {
    let linear = |bit: u32| s.filter & bit != 0;
    if s.filter & !0xd5 != 0 {
        return Err(format!("D3D11_FILTER {:#x}", s.filter));
    }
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
    d.setMaxAnisotropy(match s.filter & 0x40 {
        0 => 1,
        _ => s.anisotropy.clamp(1, 16) as usize,
    });
    d.setLodMinClamp(s.min_lod);
    d.setLodMaxClamp(s.max_lod);
    if s.filter & 0x80 != 0 {
        d.setCompareFunction(formats::compare(s.compare)?);
    }
    d.setBorderColor(match s.border {
        _ if !s.address.contains(&4) => MTLSamplerBorderColor::OpaqueWhite,
        [0.0, 0.0, 0.0, 0.0] => MTLSamplerBorderColor::TransparentBlack,
        [0.0, 0.0, 0.0, 1.0] => MTLSamplerBorderColor::OpaqueBlack,
        [1.0, 1.0, 1.0, 1.0] => MTLSamplerBorderColor::OpaqueWhite,
        // Metal has no such border. A shader that is drawn with one is named, see [`has_close_border`].
        [0.0, ..] if has_close_border(s) => MTLSamplerBorderColor::TransparentBlack,
        _ if has_close_border(s) => MTLSamplerBorderColor::OpaqueWhite,
        other => return Err(format!("Metal has no border colour {other:?}")),
    });
    let modes = [
        formats::address(s.address[0])?,
        formats::address(s.address[1])?,
        formats::address(s.address[2])?,
    ];
    let make = |m: [MTLSamplerAddressMode; 3]| {
        d.setSAddressMode(m[0]);
        d.setTAddressMode(m[1]);
        d.setRAddressMode(m[2]);
        gpu.device
            .newSamplerStateWithDescriptor(&d)
            .ok_or("no sampler")
    };
    let cube = match linear(4) && linear(16) {
        true => MTLSamplerAddressMode::ClampToBorderColor,
        false => MTLSamplerAddressMode::ClampToEdge,
    };
    Ok([make(modes)?, make([cube; 3])?])
}

/// White with alpha 0 (Halo 2 classic) becomes opaque white, and black with alpha 70/255 (Halo CE) becomes clear black:
/// only alpha differs, and only outside the texture.
pub(crate) fn has_close_border(s: &SamplerDesc) -> bool {
    s.address.contains(&4)
        && [[1.0, 1.0, 1.0, 0.0], [0.0, 0.0, 0.0, 70.0 / 255.0]].contains(&s.border)
}

/// Bytes of a sampler description, so that equal ones can be found.
pub(crate) fn sampler_key(s: &SamplerDesc) -> [u32; 13] {
    // SAFETY: both are 52 bytes of plain numbers.
    unsafe { std::mem::transmute_copy(s) }
}

#[derive(Default)]
pub(crate) struct Counting {
    pub active: bool,
    /// Pixels counted so far, and pieces of the count that the GPU has not delivered.
    pub sum: u64,
    pub open: u32,
    /// Raised by every `Begin`: late pieces of an earlier count are dropped.
    pub round: u32,
    /// The submission to wait for, once `End` was called.
    pub ended: Option<u64>,
}

pub(crate) struct Query {
    pub desc: QueryDesc,
    pub live: RefCell<Counting>,
}

// --- looking into objects ---

impl crate::com::What {
    pub fn texture(&self) -> Res<&Texture> {
        match self {
            Self::Texture2D(t) | Self::Texture3D(t) => Ok(t.current()),
            _ => Err("not a texture".into()),
        }
    }
    pub fn texture_root(&self) -> Res<&Texture> {
        match self {
            Self::Texture2D(t) | Self::Texture3D(t) => Ok(t),
            _ => Err("not a texture".into()),
        }
    }
    pub fn view(&self) -> Res<&View> {
        match self {
            Self::ShaderView(v)
            | Self::TargetView(v)
            | Self::DepthView(v)
            | Self::UnorderedView(v) => Ok(v),
            _ => Err("not a view".into()),
        }
    }
    pub fn shader(&self) -> Res<&Shader> {
        match self {
            Self::VertexShader(s)
            | Self::PixelShader(s)
            | Self::ComputeShader(s)
            | Self::HullShader(s)
            | Self::DomainShader(s) => Ok(&s.shader),
            _ => Err("not a shader".into()),
        }
    }
    pub fn query(&self) -> Res<&Query> {
        match self {
            Self::Query(q) | Self::Predicate(q) => Ok(q),
            _ => Err("not a query".into()),
        }
    }
}
macro_rules! looks {
    ($($name:ident: $variant:ident -> $type:ty),*) => {
        impl crate::com::What {$(
            pub fn $name(&self) -> Res<&$type> {
                match self {
                    Self::$variant(b) => Ok(b),
                    _ => Err(concat!("not a ", stringify!($name)).into()),
                }
            }
        )*}
    };
}
looks!(buffer: Buffer -> Buffer, input_layout: InputLayout -> InputLayout, blend: Blend -> BlendState,
    depth_stencil: DepthStencil -> DepthStencilState, rasterizer: Rasterizer -> RasterizerDesc,
    sampler: Sampler -> Sampler);

// --- their methods ---

hn_abi::host_fn! {
    pub fn resource_type(this: u64, out: u64) {
        // SAFETY: the game gives an object and a place for a number.
        unsafe {
            store(out, match &sure("GetType", Object::at(this)).what {
                crate::com::What::Buffer(_) => 1u32,
                crate::com::What::Texture2D(t) if t.line => 2,
                crate::com::What::Texture2D(_) => 3,
                crate::com::What::Texture3D(_) => 4,
                _ => sure("GetType", Err("not a resource".into())),
            });
        }
    }
}
hn_abi::host_fn! {
    /// Metal has no such hint, and it changes nothing the game can see but the number itself.
    pub fn set_eviction_priority(_this: u64, _priority: u32) {}
}
hn_abi::host_fn! {
    pub fn get_desc(this: u64, out: u64) {
        // SAFETY: the game gives an object and room for its description.
        unsafe {
            let o = sure("GetDesc", Object::at(this));
            sure("GetDesc", describe(&o.what, out));
        }
    }
}
unsafe fn describe(what: &crate::com::What, out: u64) -> Res<()> {
    use crate::com::What as W;
    // SAFETY: the caller's promise.
    unsafe {
        match what {
            W::Buffer(b) => store(out, b.desc),
            W::Texture2D(t) if t.line => store(
                out,
                Texture1DDesc {
                    width: t.shape.width as u32,
                    mips: t.shape.mips as u32,
                    array: t.shape.array as u32,
                    format: t.dxgi,
                    usage: t.usage,
                    bind: t.bind,
                    cpu: t.cpu,
                    misc: t.misc,
                },
            ),
            W::Texture2D(t) => store(
                out,
                Texture2DDesc {
                    width: t.shape.width as u32,
                    height: t.shape.height as u32,
                    mips: t.shape.mips as u32,
                    array: t.shape.array as u32,
                    format: t.dxgi,
                    samples: 1,
                    quality: 0,
                    usage: t.usage,
                    bind: t.bind,
                    cpu: t.cpu,
                    misc: t.misc,
                },
            ),
            W::Texture3D(t) => store(
                out,
                Texture3DDesc {
                    width: t.shape.width as u32,
                    height: t.shape.height as u32,
                    depth: t.shape.depth as u32,
                    mips: t.shape.mips as u32,
                    format: t.dxgi,
                    usage: t.usage,
                    bind: t.bind,
                    cpu: t.cpu,
                    misc: t.misc,
                },
            ),
            // These two are 20 bytes, the others 24.
            W::TargetView(v) | W::UnorderedView(v) => {
                store(out, <[u32; 5]>::try_from(&v.desc[..5]).expect("5 of 6"));
            }
            W::ShaderView(v) | W::DepthView(v) => store(out, v.desc),
            W::Blend(b) => store(out, b.desc),
            W::DepthStencil(d) => store(out, d.desc),
            W::Rasterizer(r) => store(out, *r),
            W::Sampler(s) => store(out, s.desc),
            W::Query(q) | W::Predicate(q) => store(out, q.desc),
            _ => return Err("this object has no description".into()),
        }
    }
    Ok(())
}
hn_abi::host_fn! {
    pub fn view_resource(this: u64, out: u64) {
        // SAFETY: the game gives a view and a place for a pointer.
        unsafe {
            let o = sure("GetResource", Object::at(this));
            let of = &sure("GetResource", o.what.view()).of;
            of.add_ref();
            store(out, of.address());
        }
    }
}
hn_abi::host_fn! {
    pub fn query_size(this: u64) -> u32 {
        // SAFETY: the game gives a query.
        let o = sure("GetDataSize", unsafe { Object::at(this) });
        if sure("GetDataSize", o.what.query()).desc.kind == QUERY_OCCLUSION { 8 } else { 4 }
    }
}

/// A table that starts with the methods of `IUnknown` and `ID3D11DeviceChild`.
macro_rules! child {
    ($(#[$m:meta])* $vis:vis $table:ident = $i:literal { $($n:ident: $f:tt),* $(,)? }) => {
        methods! {
            $(#[$m])*
            $vis $table = $i {
                QueryInterface: query_interface, AddRef: add_ref, Release: release_object, GetDevice: get_device,
                GetPrivateData: get_private_data, SetPrivateData: set_private_data, SetPrivateDataInterface: set_private_interface,
                $($n: $f),*
            }
        }
    };
}
child! { pub(crate) BUFFER = "ID3D11Buffer" {
    GetType: resource_type, SetEvictionPriority: set_eviction_priority, GetEvictionPriority: -, GetDesc: get_desc,
} }
child! { pub(crate) TEXTURE_2D = "ID3D11Texture2D" {
    GetType: resource_type, SetEvictionPriority: set_eviction_priority, GetEvictionPriority: -, GetDesc: get_desc,
} }
child! { pub(crate) TEXTURE_3D = "ID3D11Texture3D" {
    GetType: resource_type, SetEvictionPriority: set_eviction_priority, GetEvictionPriority: -, GetDesc: get_desc,
} }
child! { pub(crate) VIEW = "ID3D11View" { GetResource: view_resource, GetDesc: get_desc } }
child! { pub(crate) SHADER = "ID3D11DeviceChild" {} }
child! { pub(crate) INPUT_LAYOUT = "ID3D11InputLayout" {} }
child! { pub(crate) BLEND = "ID3D11BlendState" { GetDesc: get_desc } }
child! { pub(crate) DEPTH_STENCIL = "ID3D11DepthStencilState" { GetDesc: get_desc } }
child! { pub(crate) RASTERIZER = "ID3D11RasterizerState" { GetDesc: get_desc } }
child! { pub(crate) SAMPLER = "ID3D11SamplerState" { GetDesc: get_desc } }
child! { pub(crate) QUERY = "ID3D11Query" { GetDataSize: query_size, GetDesc: get_desc } }

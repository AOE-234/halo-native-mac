//! Job 5's open question: do render pass clears, copies and multisample resolves
//! need Apple's shader compiler in a program that has never run before?
//! Each one is done with Metal 4's calls and with the older ones, and its result
//! is read back and compared, so "it ran" means the bytes are right.
use crate::{
    Res,
    gpu::{Buffer, Copies, Gpu, Region, Texture, buffer, read, size},
    metal::{Device, say},
};
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_metal::*;
use serde::Serialize;
use std::time::Instant;

#[derive(Serialize)]
pub struct Check {
    pub number: usize,
    pub api: String,
    pub group: String,
    pub what: String,
    /// None when the bytes were right.
    pub wrong: Option<String>,
    pub ms: f64,
}

type Attach<'a> = &'a dyn Fn(
    &MTLRenderPassColorAttachmentDescriptorArray,
    &MTLRenderPassDepthAttachmentDescriptor,
    &MTLRenderPassStencilAttachmentDescriptor,
);

/// The two generations of Metal calls.
trait Api {
    fn dev(&self) -> &Device;
    fn own_buffer(&self, b: &Buffer);
    fn own_texture(&self, t: &Texture);
    /// One render pass with these attachments and no draw.
    fn pass(&self, attach: Attach) -> Res<()>;
    fn copy(&self, f: &dyn Fn(&dyn Copies)) -> Res<()>;
}

impl Api for Gpu {
    fn dev(&self) -> &Device {
        &self.dev
    }
    fn own_buffer(&self, b: &Buffer) {
        self.keep_buffer(b);
    }
    fn own_texture(&self, t: &Texture) {
        self.keep_texture(t);
    }
    fn pass(&self, attach: Attach) -> Res<()> {
        let d = MTL4RenderPassDescriptor::new();
        attach(
            &d.colorAttachments(),
            &d.depthAttachment(),
            &d.stencilAttachment(),
        );
        self.run(|cmd| Gpu::pass(cmd, &d, |_| ()))
    }
    fn copy(&self, f: &dyn Fn(&dyn Copies)) -> Res<()> {
        self.run(|cmd| Gpu::copy(cmd, |e| f(e)))
    }
}

struct Older {
    dev: Device,
    queue: Retained<Obj<dyn MTLCommandQueue>>,
}

impl Older {
    fn finish(cmd: &Obj<dyn MTLCommandBuffer>) -> Res<()> {
        cmd.commit();
        cmd.waitUntilCompleted();
        match cmd.error() {
            Some(e) => Err(format!("GPU: {}", say(&e))),
            None => Ok(()),
        }
    }
}

impl Api for Older {
    fn dev(&self) -> &Device {
        &self.dev
    }
    fn own_buffer(&self, _: &Buffer) {}
    fn own_texture(&self, _: &Texture) {}
    fn pass(&self, attach: Attach) -> Res<()> {
        let d = MTLRenderPassDescriptor::new();
        attach(
            &d.colorAttachments(),
            &d.depthAttachment(),
            &d.stencilAttachment(),
        );
        let cmd = self.queue.commandBuffer().ok_or("no command buffer")?;
        let e = cmd.renderCommandEncoderWithDescriptor(&d);
        e.ok_or("no render encoder")?.endEncoding();
        Self::finish(&cmd)
    }
    fn copy(&self, f: &dyn Fn(&dyn Copies)) -> Res<()> {
        let cmd = self.queue.commandBuffer().ok_or("no command buffer")?;
        let e = cmd.blitCommandEncoder().ok_or("no copy encoder")?;
        f(&*e);
        e.endEncoding();
        Self::finish(&cmd)
    }
}

struct Shape {
    format: MTLPixelFormat,
    kind: MTLTextureType,
    width: usize,
    height: usize,
    levels: usize,
    slices: usize,
    samples: usize,
}

fn flat(format: MTLPixelFormat, width: usize, height: usize) -> Shape {
    Shape {
        format,
        kind: MTLTextureType::Type2D,
        width,
        height,
        levels: 1,
        slices: 1,
        samples: 1,
    }
}

fn many(format: MTLPixelFormat, samples: usize) -> Shape {
    Shape {
        kind: MTLTextureType::Type2DMultisample,
        samples,
        ..flat(format, 960, 360)
    }
}

fn texture(api: &dyn Api, s: &Shape, target: bool) -> Res<Texture> {
    let d = MTLTextureDescriptor::new();
    d.setTextureType(s.kind);
    d.setPixelFormat(s.format);
    d.setStorageMode(MTLStorageMode::Private);
    d.setUsage(match target {
        true => MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead,
        false => MTLTextureUsage::ShaderRead,
    });
    // SAFETY: plain sizes every Apple GPU supports; the sample count was asked about first.
    unsafe {
        d.setWidth(s.width);
        d.setHeight(s.height);
        d.setMipmapLevelCount(s.levels);
        d.setArrayLength(s.slices);
        d.setSampleCount(s.samples);
    }
    let t = api.dev().newTextureWithDescriptor(&d).ok_or("no texture")?;
    api.own_texture(&t);
    Ok(t)
}

fn whole(s: &Shape, block: usize, side: usize, level: usize, slice: usize) -> Region {
    let (w, h) = ((s.width >> level).max(1), (s.height >> level).max(1));
    let row = w.div_ceil(side) * block;
    Region {
        slice,
        level,
        row,
        image: row * h.div_ceil(side),
        size: size(w, h, 1),
        plane: MTLBlitOption::None,
    }
}

fn fetch(api: &dyn Api, t: &Texture, at: Region) -> Res<Vec<u8>> {
    let b = buffer(api.dev(), &[], at.image)?;
    api.own_buffer(&b);
    api.copy(&|e| e.texture_to_buffer(t, &b, at))?;
    let mut bytes = read(&b);
    bytes.truncate(at.image);
    Ok(bytes)
}

fn same(got: &[u8], want: &[u8]) -> Res<()> {
    match got.iter().zip(want).position(|(a, b)| a != b) {
        _ if got.len() != want.len() => Err(format!("{} bytes, not {}", got.len(), want.len())),
        Some(i) => Err(format!("byte {i} is {:#x}, not {:#x}", got[i], want[i])),
        None => Ok(()),
    }
}

fn all(got: &[u8], pixel: &[u8]) -> Res<()> {
    let want: Vec<u8> = pixel.iter().copied().cycle().take(got.len()).collect();
    same(got, &want)
}

/// Bytes that repeat nowhere near each other, so a shifted copy shows.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9e37_79b9u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 11) as u8
    };
    (0..len).map(|_| next()).collect()
}

type Color = ([f64; 4], &'static [u8]);

/// A colour each format can hold exactly, and its bytes.
fn colors() -> Vec<(&'static str, MTLPixelFormat, Color)> {
    use MTLPixelFormat as P;
    vec![
        (
            "RGBA8",
            P::RGBA8Unorm,
            ([1.0, 0.0, 0.2, 1.0], &[255, 0, 51, 255]),
        ),
        (
            "RGBA8 sRGB",
            P::RGBA8Unorm_sRGB,
            ([1.0, 0.0, 1.0, 0.2], &[255, 0, 255, 51]),
        ),
        (
            "BGRA8",
            P::BGRA8Unorm,
            ([1.0, 0.0, 0.2, 1.0], &[51, 0, 255, 255]),
        ),
        (
            "RGB10A2",
            P::RGB10A2Unorm,
            ([1.0, 0.0, 1.0, 1.0], &[0xff, 0x03, 0xf0, 0xff]),
        ),
        (
            "RGBA16 float",
            P::RGBA16Float,
            (
                [0.25, 2.0, -1.0, 1.0],
                &[0, 0x34, 0, 0x40, 0, 0xbc, 0, 0x3c],
            ),
        ),
        (
            "RG16 float",
            P::RG16Float,
            ([0.25, 2.0, 0.0, 0.0], &[0, 0x34, 0, 0x40]),
        ),
    ]
}

fn slot(
    a: &MTLRenderPassColorAttachmentDescriptorArray,
    n: usize,
) -> Retained<MTLRenderPassColorAttachmentDescriptor> {
    // SAFETY: only 0 and 1 are asked for, and 0 to 7 always exist.
    unsafe { a.objectAtIndexedSubscript(n) }
}

fn paint(a: &MTLRenderPassColorAttachmentDescriptor, t: &Texture, c: [f64; 4]) {
    let [red, green, blue, alpha] = c;
    a.setTexture(Some(t));
    a.setLoadAction(MTLLoadAction::Clear);
    a.setStoreAction(MTLStoreAction::Store);
    a.setClearColor(MTLClearColor {
        red,
        green,
        blue,
        alpha,
    });
}

const DEPTH: MTLPixelFormat = MTLPixelFormat::Depth32Float_Stencil8;

fn clear_color(api: &dyn Api, format: MTLPixelFormat, c: Color, w: usize, h: usize) -> Res<()> {
    let s = flat(format, w, h);
    let t = texture(api, &s, true)?;
    api.pass(&|a, _, _| paint(&slot(a, 0), &t, c.0))?;
    all(&fetch(api, &t, whole(&s, c.1.len(), 1, 0, 0))?, c.1)
}

fn clear_one_part(api: &dyn Api) -> Res<()> {
    let s = Shape {
        kind: MTLTextureType::Type2DArray,
        levels: 3,
        slices: 4,
        ..flat(MTLPixelFormat::RGBA8Unorm, 512, 256)
    };
    let t = texture(api, &s, true)?;
    for (level, slice, c) in [(0, 2, 0.0), (1, 2, 1.0), (1, 3, 0.2)] {
        api.pass(&|a, _, _| {
            let a = slot(a, 0);
            paint(&a, &t, [c; 4]);
            a.setLevel(level);
            a.setSlice(slice);
        })?;
    }
    for (level, slice, byte) in [(0, 2, 0), (1, 2, 255), (1, 3, 51)] {
        all(&fetch(api, &t, whole(&s, 4, 1, level, slice))?, &[byte])?;
    }
    Ok(())
}

fn paint_depth(
    d: &MTLRenderPassDepthAttachmentDescriptor,
    s: &MTLRenderPassStencilAttachmentDescriptor,
    t: &Texture,
) {
    d.setTexture(Some(t));
    d.setLoadAction(MTLLoadAction::Clear);
    d.setStoreAction(MTLStoreAction::Store);
    d.setClearDepth(0.25);
    s.setTexture(Some(t));
    s.setLoadAction(MTLLoadAction::Clear);
    s.setStoreAction(MTLStoreAction::Store);
    s.setClearStencil(0x5a);
}

fn plane(s: &Shape, bytes: usize, plane: MTLBlitOption) -> Region {
    Region {
        plane,
        ..whole(s, bytes, 1, 0, 0)
    }
}

fn check_depth(api: &dyn Api, t: &Texture, s: &Shape) -> Res<()> {
    let depth = plane(s, 4, MTLBlitOption::DepthFromDepthStencil);
    all(&fetch(api, t, depth)?, &0.25f32.to_le_bytes())?;
    let stencil = plane(s, 1, MTLBlitOption::StencilFromDepthStencil);
    all(&fetch(api, t, stencil)?, &[0x5a])
}

fn clear_depth(api: &dyn Api) -> Res<()> {
    let s = flat(DEPTH, 960, 360);
    let t = texture(api, &s, true)?;
    api.pass(&|_, d, st| paint_depth(d, st, &t))?;
    check_depth(api, &t, &s)
}

fn clear_together(api: &dyn Api) -> Res<()> {
    let shape = |f| flat(f, 960, 360);
    let (a, b) = (
        shape(MTLPixelFormat::RGBA8Unorm_sRGB),
        shape(MTLPixelFormat::RGB10A2Unorm),
    );
    let (ta, tb) = (texture(api, &a, true)?, texture(api, &b, true)?);
    let (sd, td) = (shape(DEPTH), texture(api, &shape(DEPTH), true)?);
    api.pass(&|c, d, st| {
        paint(&slot(c, 0), &ta, [1.0; 4]);
        paint(&slot(c, 1), &tb, [0.0; 4]);
        paint_depth(d, st, &td);
    })?;
    all(&fetch(api, &ta, whole(&a, 4, 1, 0, 0))?, &[255])?;
    all(&fetch(api, &tb, whole(&b, 4, 1, 0, 0))?, &[0])?;
    check_depth(api, &td, &sd)
}

fn copy_buffers(api: &dyn Api) -> Res<()> {
    let bytes = noise(1 << 20);
    let from = buffer(api.dev(), &bytes, 0)?;
    let to = buffer(api.dev(), &[], bytes.len())?;
    api.own_buffer(&from);
    api.own_buffer(&to);
    api.copy(&|e| e.fill(&to, 0xa5))?;
    all(&read(&to), &[0xa5]).map_err(|e| format!("fill: {e}"))?;
    api.copy(&|e| e.buffer_to_buffer(&from, &to, bytes.len()))?;
    same(&read(&to), &bytes)
}

/// Buffer to texture, texture to texture, texture to buffer, for every level and slice.
fn round_trip(api: &dyn Api, s: &Shape, block: usize, side: usize) -> Res<()> {
    let (a, b) = (texture(api, s, false)?, texture(api, s, false)?);
    let mut sent = vec![];
    for slice in 0..s.slices {
        for level in 0..s.levels {
            let at = whole(s, block, side, level, slice);
            let bytes = noise(at.image);
            let from = buffer(api.dev(), &bytes, 0)?;
            api.own_buffer(&from);
            api.copy(&|e| e.buffer_to_texture(&from, &a, at))?;
            sent.push((at, bytes));
        }
    }
    api.copy(&|e| {
        sent.iter()
            .for_each(|(at, _)| e.texture_to_texture(&a, &b, *at))
    })?;
    for (at, bytes) in &sent {
        let got = fetch(api, &b, *at)?;
        same(&got, bytes).map_err(|e| format!("level {} slice {}: {e}", at.level, at.slice))?;
    }
    Ok(())
}

fn copy_depth(api: &dyn Api) -> Res<()> {
    let s = flat(DEPTH, 960, 360);
    let (a, b) = (texture(api, &s, true)?, texture(api, &s, true)?);
    let count = s.width * s.height;
    let depths: Vec<u8> = (0..count)
        .flat_map(|i| (i as f32 / count as f32).to_le_bytes())
        .collect();
    let stencils = noise(count);
    let parts = [
        (plane(&s, 4, MTLBlitOption::DepthFromDepthStencil), &depths),
        (
            plane(&s, 1, MTLBlitOption::StencilFromDepthStencil),
            &stencils,
        ),
    ];
    for (at, bytes) in &parts {
        let from = buffer(api.dev(), bytes, 0)?;
        api.own_buffer(&from);
        api.copy(&|e| e.buffer_to_texture(&from, &a, *at))?;
    }
    api.copy(&|e| e.texture_to_texture(&a, &b, whole(&s, 8, 1, 0, 0)))?;
    for (at, bytes) in parts {
        same(&fetch(api, &b, at)?, bytes)?;
    }
    Ok(())
}

fn mipmaps(api: &dyn Api) -> Res<()> {
    let s = Shape {
        levels: 9,
        ..flat(MTLPixelFormat::RGBA8Unorm, 256, 256)
    };
    let t = texture(api, &s, true)?;
    // Squares of 2 x 2 equal pixels: level 1 is exact, the rest is their average.
    let bytes: Vec<u8> = (0..256 * 256)
        .flat_map(|i| {
            let on = (i / 2 + i / 512) % 2 == 0;
            [if on { 200 } else { 100 }; 4]
        })
        .collect();
    let from = buffer(api.dev(), &bytes, 0)?;
    api.own_buffer(&from);
    api.copy(&|e| e.buffer_to_texture(&from, &t, whole(&s, 4, 1, 0, 0)))?;
    api.copy(&|e| e.mipmaps(&t))?;
    let first = fetch(api, &t, whole(&s, 4, 1, 1, 0))?;
    let want: Vec<u8> = (0..128 * 128)
        .flat_map(|i| [if (i + i / 128) % 2 == 0 { 200 } else { 100 }; 4])
        .collect();
    same(&first, &want).map_err(|e| format!("level 1: {e}"))?;
    let last = fetch(api, &t, whole(&s, 4, 1, 8, 0))?;
    match last.iter().all(|b| b.abs_diff(150) <= 1) {
        true => Ok(()),
        false => Err(format!("last level {last:?}, not 150")),
    }
}

fn resolve_color(api: &dyn Api, format: MTLPixelFormat, c: Color, n: usize) -> Res<()> {
    let s = many(format, n);
    let out = flat(format, s.width, s.height);
    let (from, to) = (texture(api, &s, true)?, texture(api, &out, true)?);
    api.pass(&|a, _, _| paint(&slot(a, 0), &from, c.0))?;
    // A pass of its own that only loads and resolves, as D3D11's ResolveSubresource asks for.
    api.pass(&|a, _, _| {
        let a = slot(a, 0);
        a.setTexture(Some(&from));
        a.setResolveTexture(Some(&to));
        a.setLoadAction(MTLLoadAction::Load);
        a.setStoreAction(MTLStoreAction::StoreAndMultisampleResolve);
    })?;
    all(&fetch(api, &to, whole(&out, c.1.len(), 1, 0, 0))?, c.1)
}

fn resolve_depth(api: &dyn Api, filter: MTLMultisampleDepthResolveFilter) -> Res<()> {
    let s = many(DEPTH, 4);
    let out = flat(DEPTH, s.width, s.height);
    let (from, to) = (texture(api, &s, true)?, texture(api, &out, true)?);
    api.pass(&|_, d, st| {
        paint_depth(d, st, &from);
        d.setResolveTexture(Some(&to));
        d.setStoreAction(MTLStoreAction::StoreAndMultisampleResolve);
        d.setDepthResolveFilter(filter);
        st.setResolveTexture(Some(&to));
        st.setStoreAction(MTLStoreAction::StoreAndMultisampleResolve);
        st.setStencilResolveFilter(MTLMultisampleStencilResolveFilter::Sample0);
    })?;
    check_depth(api, &to, &out)
}

/// `only` picks checks by their number over both rounds; `next` counts them.
struct Picked<'a> {
    only: Option<&'a [usize]>,
    next: usize,
}

fn round(api: &dyn Api, label: &str, picked: &mut Picked, out: &mut Vec<Check>) {
    let mut check = |group: &str, what: String, f: &dyn Fn() -> Res<()>| {
        let number = picked.next;
        picked.next += 1;
        if picked.only.is_some_and(|o| !o.contains(&number)) {
            return;
        }
        let start = Instant::now();
        let wrong = objc2::rc::autoreleasepool(|_| f()).err();
        out.push(Check {
            number,
            api: label.into(),
            group: group.into(),
            what,
            wrong,
            ms: start.elapsed().as_secs_f64() * 1000.0,
        });
    };
    for (name, format, c) in colors() {
        check("clear", format!("{name}, 960 x 360"), &|| {
            clear_color(api, format, c, 960, 360)
        });
    }
    let (_, format, c) = colors()[1];
    for (w, h) in [(3840, 2160), (20, 11), (1, 1)] {
        check("clear", format!("RGBA8 sRGB, {w} x {h}"), &|| {
            clear_color(api, format, c, w, h)
        });
    }
    check("clear", "one level of one slice".into(), &|| {
        clear_one_part(api)
    });
    check("clear", "depth and stencil".into(), &|| clear_depth(api));
    check(
        "clear",
        "two colours, depth and stencil in one pass".into(),
        &|| clear_together(api),
    );
    check("copy", "fill a buffer, buffer to buffer".into(), &|| {
        copy_buffers(api)
    });
    use MTLPixelFormat as P;
    for (name, format, block, side) in [
        ("RGBA8 sRGB", P::RGBA8Unorm_sRGB, 4, 1),
        ("RGBA16 float", P::RGBA16Float, 8, 1),
        ("BC1", P::BC1_RGBA, 8, 4),
        ("BC5 signed", P::BC5_RGSnorm, 16, 4),
    ] {
        let s = Shape {
            kind: MTLTextureType::Type2DArray,
            levels: 4,
            slices: 3,
            ..flat(format, 256, 128)
        };
        check(
            "copy",
            format!("{name}: buffer, texture, texture, buffer"),
            &|| round_trip(api, &s, block, side),
        );
    }
    check("copy", "depth and stencil, both ways".into(), &|| {
        copy_depth(api)
    });
    check("copy", "make mipmaps".into(), &|| mipmaps(api));
    for samples in [2, 4, 8] {
        if !api.dev().supportsTextureSampleCount(samples) {
            continue;
        }
        for (name, format, c) in colors() {
            check("resolve", format!("{name}, {samples} samples"), &|| {
                resolve_color(api, format, c, samples)
            });
        }
    }
    use MTLMultisampleDepthResolveFilter as D;
    for (name, filter) in [
        ("first sample", D::Sample0),
        ("least", D::Min),
        ("most", D::Max),
    ] {
        check("resolve", format!("depth and stencil, {name}"), &|| {
            resolve_depth(api, filter)
        });
    }
}

/// The checks, in both generations of calls: all of them, or those with these numbers.
pub fn checks(gpu: &Gpu, only: Option<&[usize]>) -> Res<Vec<Check>> {
    let mut out = vec![];
    let mut picked = Picked { only, next: 0 };
    round(gpu, "Metal 4", &mut picked, &mut out);
    gpu.forget_all();
    let older = Older {
        dev: gpu.dev.clone(),
        queue: gpu.dev.newCommandQueue().ok_or("no queue")?,
    };
    round(&older, "older", &mut picked, &mut out);
    Ok(out)
}

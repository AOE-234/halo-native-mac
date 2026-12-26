//! `ID3D11Device`: making things.
use crate::{
    Res,
    abi::*,
    com::{
        Object, What, add_ref, get_private_data, methods, query_interface, release_object,
        set_private_data, set_private_interface, sure,
    },
    context::Core,
    formats, layer,
    resource::*,
    shader::{self, Kind, Shader},
};
use hn_abi::{host_fn, pipeline::InputElement};
use std::{cell::RefCell, ffi::CStr, sync::Arc};

/// Makes one object with the device locked and gives its address to the game. Anything Direct3D itself would refuse, or
/// that we cannot do exactly, ends the program with the method's name.
fn create(method: &str, out: u64, make: impl FnOnce(&mut Core) -> Res<What>) -> u32 {
    let made = objc2::rc::autoreleasepool(|_| {
        let what = make(&mut layer().core.lock())?;
        // Without a place for the result, Direct3D only checks the description, as we just did.
        if out == 0 {
            return Ok(S_FALSE);
        }
        let address = Object::create(what)?;
        // SAFETY: the game gives a place for a pointer.
        unsafe { store(out, address) };
        Ok(S_OK)
    });
    sure(method, made)
}

host_fn! {
    pub fn create_buffer(_this: u64, desc: u64, data: u64, out: u64) -> u32 {
        create("CreateBuffer", out, |c| {
            // SAFETY: the game gives a description, and data of the size it says, or null.
            unsafe {
                let d: BufferDesc = load(desc).ok_or("no description")?;
                let data: Option<SubresourceData> = load(data);
                let data = data.map(|s| std::slice::from_raw_parts(s.data as *const u8, d.bytes as usize));
                Ok(What::Buffer(Buffer::new(&mut c.gpu, d, data)?))
            }
        })
    }
}

/// 0 means all levels down to 1 x 1.
fn mips(asked: u32, largest: u32) -> usize {
    let all = 32 - largest.max(1).leading_zeros();
    if asked == 0 {
        all as usize
    } else {
        asked.min(all) as usize
    }
}

unsafe fn fill(c: &mut Core, t: &Texture, data: u64) -> Res<()> {
    if data == 0 {
        return Ok(());
    }
    for part in 0..t.shape.parts() {
        // SAFETY: the game gives one entry for each part, with rows and slices of the sizes it says.
        unsafe {
            let d: SubresourceData = entry(data, part as u32).expect("not null");
            c.upload(
                t,
                part,
                None,
                d.data as *const u8,
                d.row as usize,
                d.slice as usize,
            )?;
        }
    }
    Ok(())
}

host_fn! {
    pub fn create_texture_1d(_this: u64, desc: u64, data: u64, out: u64) -> u32 {
        create("CreateTexture1D", out, |c| {
            // SAFETY: the game gives a description, and data for every part, or null.
            unsafe {
                let d: Texture1DDesc = load(desc).ok_or("no description")?;
                if d.misc != 0 {
                    return Err(format!("misc flags {:#x}", d.misc));
                }
                let t = Texture::new(&mut c.gpu, TextureDesc {
                    shape: Shape {
                        width: d.width as usize,
                        height: 1,
                        depth: 1,
                        mips: mips(d.mips, d.width),
                        array: d.array as usize,
                    },
                    line: true,
                    flat: true,
                    format: d.format,
                    usage: d.usage,
                    bind: d.bind,
                    cpu: d.cpu,
                    misc: d.misc,
                })?;
                fill(c, &t, data)?;
                Ok(What::Texture2D(t))
            }
        })
    }
}
host_fn! {
    pub fn create_texture_2d(_this: u64, desc: u64, data: u64, out: u64) -> u32 {
        create("CreateTexture2D", out, |c| {
            // SAFETY: the game gives a description, and data for every part, or null.
            unsafe {
                let d: Texture2DDesc = load(desc).ok_or("no description")?;
                if d.samples != 1 || d.quality != 0 {
                    return Err(format!("{} samples, quality {}", d.samples, d.quality));
                }
                let t = Texture::new(&mut c.gpu, TextureDesc {
                    shape: Shape {
                        width: d.width as usize,
                        height: d.height as usize,
                        depth: 1,
                        mips: mips(d.mips, d.width.max(d.height)),
                        array: d.array as usize,
                    },
                    line: false,
                    flat: true,
                    format: d.format,
                    usage: d.usage,
                    bind: d.bind,
                    cpu: d.cpu,
                    misc: d.misc,
                })?;
                fill(c, &t, data)?;
                Ok(What::Texture2D(t))
            }
        })
    }
}
host_fn! {
    pub fn create_texture_3d(_this: u64, desc: u64, data: u64, out: u64) -> u32 {
        create("CreateTexture3D", out, |c| {
            // SAFETY: the game gives a description, and data for every level, or null.
            unsafe {
                let d: Texture3DDesc = load(desc).ok_or("no description")?;
                if d.bind & !BIND_SHADER != 0 {
                    return Err(format!("bind flags {:#x} on a 3D texture", d.bind));
                }
                let t = Texture::new(&mut c.gpu, TextureDesc {
                    shape: Shape {
                        width: d.width as usize,
                        height: d.height as usize,
                        depth: d.depth as usize,
                        mips: mips(d.mips, d.width.max(d.height).max(d.depth)),
                        array: 1,
                    },
                    line: false,
                    flat: false,
                    format: d.format,
                    usage: d.usage,
                    bind: d.bind,
                    cpu: d.cpu,
                    misc: d.misc,
                })?;
                fill(c, &t, data)?;
                Ok(What::Texture3D(t))
            }
        })
    }
}

/// The resource behind an address, held for a view.
unsafe fn resource(address: u64) -> Res<Arc<Object>> {
    // SAFETY: the game gives a resource.
    let o = unsafe { Object::keep(address) }?.ok_or("no resource")?;
    match o.what {
        What::Buffer(_) | What::Texture2D(_) | What::Texture3D(_) => Ok(o),
        _ => Err("not a resource".into()),
    }
}

/// Counts of all ones mean "the rest".
fn rest(first: u32, count: u32, all: usize) -> usize {
    if count == u32::MAX {
        all.saturating_sub(first as usize)
    } else {
        count as usize
    }
}

/// A view of a buffer. Halo 3 has only structured and raw ones, Halo 4 also typed ones.
fn buffer_view(
    gpu: &mut crate::gpu::Gpu,
    of: Arc<Object>,
    bind: u32,
    format: u32,
    desc: [u32; 6],
    elements: [u32; 3],
    raw: u32,
) -> Res<View> {
    let b = of.what.buffer()?;
    if b.desc.bind & bind == 0 {
        return Err(format!("a buffer with bind flags {:#x}", b.desc.bind));
    }
    let [first, count, flags] = elements;
    if b.desc.misc & (MISC_RAW | MISC_STRUCTURED) == 0 && format != 0 && flags == 0 {
        let (texture, bytes) = b.typed(gpu, format)?;
        let all = (b.desc.bytes as usize / bytes) as u32;
        let count = count.min(all.saturating_sub(first));
        let seen = Seen::Typed(texture, first, count);
        return Ok(View::new(of.clone(), (format, desc[1], 0), desc, seen));
    }
    let unit = match (b.desc.misc, format) {
        (m, 0) if m & MISC_STRUCTURED != 0 && b.desc.stride != 0 && flags == 0 => {
            b.desc.stride as usize
        }
        (m, 39) if m & MISC_RAW != 0 && flags == raw => 4,
        (m, f) => {
            return Err(format!(
                "a buffer view of DXGI_FORMAT {f}, flags {flags:#x}, on misc flags {m:#x}"
            ));
        }
    };
    let from = unit * first as usize;
    let len = (unit * count as usize).min((b.desc.bytes as usize).saturating_sub(from));
    let seen = Seen::Buffer(from, len);
    Ok(View::new(of.clone(), (format, desc[1], 0), desc, seen))
}

host_fn! {
    pub fn create_shader_view(_this: u64, of: u64, desc: u64, out: u64) -> u32 {
        create("CreateShaderResourceView", out, |c| {
            // SAFETY: the game gives a resource and a description, or null for the whole resource.
            let (of, desc) = unsafe { (resource(of)?, load::<SrvDesc>(desc)) };
            if let What::Buffer(b) = &of.what {
                let d = desc.unwrap_or(SrvDesc {
                    format: 0,
                    dimension: 1,
                    union: [0, b.desc.bytes / b.desc.stride.max(1), 0, 0],
                });
                let u = d.union;
                let all = [d.format, d.dimension, u[0], u[1], u[2], u[3]];
                return match d.dimension {
                    1 => buffer_view(&mut c.gpu, of.clone(), BIND_SHADER, d.format, all, [u[0], u[1], 0], 0),
                    11 => buffer_view(&mut c.gpu, of.clone(), BIND_SHADER, d.format, all, [u[0], u[1], u[2]], 1),
                    n => Err(format!("D3D11_SRV_DIMENSION {n} on a buffer")),
                }
                .map(What::ShaderView);
            }
            let t = of.what.texture()?;
            let s = t.shape;
            let whole = |dimension| SrvDesc { format: t.dxgi, dimension, union: [0, u32::MAX, 0, u32::MAX] };
            let mut d = desc.unwrap_or_else(|| match (t.is_cube(), s.array) {
                _ if matches!(of.what, What::Texture3D(_)) => whole(8),
                (true, 6) => whole(9),
                (true, _) => whole(10),
                (false, 1) => whole(if t.line { 2 } else { 4 }),
                (false, _) => whole(if t.line { 3 } else { 5 }),
            });
            if d.format == 0 {
                d.format = t.dxgi;
            }
            let u = &mut d.union;
            u[1] = rest(u[0], u[1], s.mips) as u32;
            let dimension = flat_dimension(t, d.dimension)?;
            let (slice, slices) = match dimension {
                5 => {
                    u[3] = rest(u[2], u[3], s.array) as u32;
                    (u[2], u[3])
                }
                9 => (0, 6),
                10 => {
                    if u[3] == u32::MAX {
                        u[3] = (s.array as u32).saturating_sub(u[2]) / 6;
                    }
                    (u[2], 6 * u[3])
                }
                _ => (0, 1),
            };
            let range = Range {
                mip: u[0] as usize,
                mips: u[1] as usize,
                slice: slice as usize,
                slices: slices as usize,
            };
            let all = [d.format, d.dimension, u[0], u[1], u[2], u[3]];
            c.before_view()?;
            View::of_texture(&mut c.gpu, of.clone(), d.format, dimension, 0, range, all).map(What::ShaderView)
        })
    }
}
host_fn! {
    pub fn create_unordered_view(_this: u64, of: u64, desc: u64, out: u64) -> u32 {
        create("CreateUnorderedAccessView", out, |c| {
            // SAFETY: the game gives a resource and a description, or null for the whole resource.
            let (of, desc) = unsafe { (resource(of)?, load::<RtvDesc>(desc)) };
            if let What::Buffer(b) = &of.what {
                let d = desc.unwrap_or(RtvDesc {
                    format: 0,
                    dimension: 1,
                    union: [0, b.desc.bytes / b.desc.stride.max(1), 0],
                });
                if d.dimension != 1 {
                    return Err(format!("D3D11_UAV_DIMENSION {} on a buffer", d.dimension));
                }
                let u = d.union;
                let all = [d.format, 1, u[0], u[1], u[2], 0];
                return buffer_view(&mut c.gpu, of.clone(), BIND_UNORDERED, d.format, all, u, 1).map(What::UnorderedView);
            }
            let (d, range, dimension) = target(&of, desc, BIND_UNORDERED)?;
            let u = d.union;
            let all = [d.format, d.dimension, u[0], u[1], u[2], 0];
            c.before_view()?;
            View::of_texture(&mut c.gpu, of.clone(), d.format, dimension, 0, range, all).map(What::UnorderedView)
        })
    }
}

/// Reads a render target or writable view of a 2D texture. Also gives its shape in `D3D11_SRV_DIMENSION`'s numbers.
/// The view dimension on the 2D texture that a 1D one really is: 2 and 3 are a 1D texture and an array of them.
fn flat_dimension(t: &Texture, asked: u32) -> Res<u32> {
    match (t.line, asked) {
        (true, 2 | 3) => Ok(asked + 2),
        (false, n) if !matches!(n, 2 | 3) => Ok(n),
        (line, n) => Err(format!("view dimension {n} on a texture, 1D: {line}")),
    }
}

fn target(of: &Object, desc: Option<RtvDesc>, bind: u32) -> Res<(RtvDesc, Range, u32)> {
    let What::Texture2D(t) = &of.what else {
        return Err("only 2D textures are supported here".into());
    };
    if t.bind & bind == 0 {
        return Err(format!("a texture with bind flags {:#x}", t.bind));
    }
    let mut d = desc.unwrap_or(RtvDesc {
        format: t.dxgi,
        dimension: if t.shape.array == 1 { 4 } else { 5 } - if t.line { 2 } else { 0 },
        union: [0, 0, u32::MAX],
    });
    if d.format == 0 {
        d.format = t.dxgi;
    }
    // Both kinds count: 4 is a 2D texture, 5 an array of them.
    let dimension = flat_dimension(t, d.dimension)?;
    let (slice, slices) = match dimension {
        4 => (0, 1),
        5 => {
            d.union[2] = rest(d.union[1], d.union[2], t.shape.array) as u32;
            (d.union[1], d.union[2])
        }
        n => return Err(format!("view dimension {n} is not supported")),
    };
    let range = Range {
        mip: d.union[0] as usize,
        mips: 1,
        slice: slice as usize,
        slices: slices as usize,
    };
    Ok((d, range, dimension))
}

/// Metal attaches a level and slice of a texture, so a target view only has to get the pixel format right.
fn attachment(
    c: &mut Core,
    of: Arc<Object>,
    format: u32,
    flags: u32,
    range: Range,
    desc: [u32; 6],
) -> Res<View> {
    let s = of.what.texture()?.shape;
    if range.mip >= s.mips || range.slices == 0 || range.slice + range.slices > s.array {
        return Err(format!("a target of {range:?} on a texture of {s:?}"));
    }
    let whole = Range {
        mip: 0,
        mips: s.mips,
        slice: 0,
        slices: s.array,
    };
    let dimension = match (of.what.texture()?.is_cube(), s.array) {
        (true, 6) => 9,
        (true, _) => 10,
        (false, 1) => 4,
        (false, _) => 5,
    };
    c.before_view()?;
    let mut v = View::of_texture(&mut c.gpu, of, format, dimension, flags, whole, desc)?;
    if let Seen::Texture { range: r, .. } = &mut v.seen {
        *r = range;
    }
    Ok(v)
}

host_fn! {
    pub fn create_target_view(_this: u64, of: u64, desc: u64, out: u64) -> u32 {
        create("CreateRenderTargetView", out, |c| {
            // SAFETY: the game gives a resource and a description, or null for the whole resource.
            let (of, desc) = unsafe { (resource(of)?, load::<RtvDesc>(desc)) };
            let (d, range, _) = target(&of, desc, BIND_TARGET)?;
            if formats::view_format(d.format)?.is_depth() || formats::view_format(d.format)?.side != 1 {
                return Err(format!("DXGI_FORMAT {} as a render target", d.format));
            }
            let u = d.union;
            let all = [d.format, d.dimension, u[0], u[1], u[2], 0];
            attachment(c, of, d.format, 0, range, all).map(What::TargetView)
        })
    }
}
host_fn! {
    pub fn create_depth_view(_this: u64, of: u64, desc: u64, out: u64) -> u32 {
        create("CreateDepthStencilView", out, |c| {
            // SAFETY: the game gives a resource and a description, or null for the whole resource.
            let (of, desc) = unsafe { (resource(of)?, load::<DsvDesc>(desc)) };
            // D3D11_DSV_DIMENSION counts from 3 where the others count from 4.
            let as_target = desc.map(|d| RtvDesc { format: d.format, dimension: d.dimension + 1, union: d.union });
            let (d, range, _) = target(&of, as_target, BIND_DEPTH)?;
            if !matches!(d.format, 20 | 40 | 45 | 55) {
                return Err(format!("DXGI_FORMAT {} as a depth target", d.format));
            }
            let flags = desc.map_or(0, |d| d.flags);
            let u = d.union;
            let all = [d.format, d.dimension - 1, flags, u[0], u[1], u[2]];
            attachment(c, of, d.format, flags, range, all).map(What::DepthView)
        })
    }
}

/// The elements and the shader's inputs, as the game gives them to `CreateInputLayout`.
///
/// # Safety
/// `elements` points to `count` descriptions whose names are C strings, and `code` to `len` bytes of a shader.
unsafe fn layout_request(
    elements: u64,
    count: u32,
    code: u64,
    len: u64,
) -> Res<(Vec<InputElement>, Shader)> {
    let read = |i| {
        // SAFETY: the caller's promise.
        let e: ElementDesc = unsafe { entry(elements, i) }.ok_or("no elements")?;
        // SAFETY: as above.
        let name = unsafe { CStr::from_ptr(e.semantic as *const _) };
        Ok(InputElement {
            semantic: name.to_string_lossy().into_owned(),
            index: e.index,
            format: e.format,
            slot: e.slot,
            offset: e.offset,
            per_instance: e.per_instance != 0,
            step_rate: e.step_rate,
        })
    };
    let elements = (0..count).map(read).collect::<Res<Vec<_>>>()?;
    // SAFETY: the caller's promise.
    let signature =
        Shader::parse(unsafe { std::slice::from_raw_parts(code as *const u8, len as usize) })?;
    Ok((elements, signature))
}

host_fn! {
    pub fn create_input_layout(_this: u64, elements: u64, count: u32, code: u64, len: u64, out: u64) -> u32 {
        // SAFETY: the game gives `count` elements whose names are C strings, and `len` bytes of a shader.
        let request = unsafe { layout_request(elements, count, code, len) };
        let (elements, signature) = sure("CreateInputLayout", request);
        sure("CreateInputLayout", check_layout(&elements));
        // The one refusal the game lives with: Halo 3 asks for a HUD layout whose names do not fit, does not look at the
        // answer and goes on with the layout bound before. So this is Direct3D's answer, and nothing bound changes.
        if lacks_input(&elements, &signature) {
            if out != 0 {
                // SAFETY: the game gives a place for a pointer.
                unsafe { store(out, 0u64) };
            }
            return E_INVALIDARG;
        }
        create("CreateInputLayout", out, |_| Ok(What::InputLayout(InputLayout { elements })))
    }
}

/// Whether the shader has an input that no element gives.
fn lacks_input(all: &[InputElement], signature: &Shader) -> bool {
    let given = |i: &shader::Input| {
        all.iter()
            .any(|e| e.index == i.index && e.semantic.eq_ignore_ascii_case(&i.semantic))
    };
    signature.inputs.iter().any(|i| !i.system && !given(i))
}

/// Refuses what Direct3D itself refuses.
fn check_layout(all: &[InputElement]) -> Res<()> {
    for (i, e) in all.iter().enumerate() {
        let name = format!("input element {i} ({}{})", e.semantic, e.index);
        let align = formats::attribute_format(e.format)?.min(4);
        if e.slot >= 32 || (e.offset != APPEND_ALIGNED && !e.offset.is_multiple_of(align)) {
            return Err(format!("{name}: slot {}, offset {}", e.slot, e.offset));
        }
        if !e.per_instance && e.step_rate != 0 {
            return Err(format!(
                "{name}: step rate {} on per-vertex data",
                e.step_rate
            ));
        }
        for o in &all[..i] {
            if o.index == e.index && o.semantic.eq_ignore_ascii_case(&e.semantic) {
                return Err(format!("{name} is there twice"));
            }
            if o.slot == e.slot && (o.per_instance, o.step_rate) != (e.per_instance, e.step_rate) {
                return Err(format!("{name}: slot {} steps in two ways", e.slot));
            }
        }
    }
    Ok(())
}

unsafe fn shader(code: u64, len: u64, linkage: u64, kind: Kind) -> Res<ShaderBody> {
    if linkage != 0 {
        return Err("class linkage".into());
    }
    if code == 0 || len < 32 {
        return Err("no shader".into());
    }
    // SAFETY: the game gives `len` bytes of a compiled shader.
    let bytes = unsafe {
        let own = shader::length(code as *const u8)?;
        std::slice::from_raw_parts(code as *const u8, own.min(len as usize))
    };
    let shader = Shader::parse(bytes)?;
    if shader.kind != Some(kind) {
        return Err(format!(
            "shader {} is {:?}, not {kind:?}",
            shader.id, shader.kind
        ));
    }
    Ok(ShaderBody { shader })
}
host_fn! {
    pub fn create_vertex_shader(_this: u64, code: u64, len: u64, linkage: u64, out: u64) -> u32 {
        // SAFETY: the game gives a compiled shader.
        create("CreateVertexShader", out, |_| unsafe { shader(code, len, linkage, Kind::Vertex) }.map(What::VertexShader))
    }
}
host_fn! {
    pub fn create_pixel_shader(_this: u64, code: u64, len: u64, linkage: u64, out: u64) -> u32 {
        // SAFETY: the game gives a compiled shader.
        create("CreatePixelShader", out, |_| unsafe { shader(code, len, linkage, Kind::Pixel) }.map(What::PixelShader))
    }
}
host_fn! {
    pub fn create_compute_shader(_this: u64, code: u64, len: u64, linkage: u64, out: u64) -> u32 {
        // SAFETY: the game gives a compiled shader.
        create("CreateComputeShader", out, |_| unsafe { shader(code, len, linkage, Kind::Compute) }.map(What::ComputeShader))
    }
}
host_fn! {
    pub fn create_hull_shader(_this: u64, code: u64, len: u64, linkage: u64, out: u64) -> u32 {
        // SAFETY: the game gives a compiled shader.
        create("CreateHullShader", out, |_| unsafe { shader(code, len, linkage, Kind::Hull) }.map(What::HullShader))
    }
}
host_fn! {
    pub fn create_domain_shader(_this: u64, code: u64, len: u64, linkage: u64, out: u64) -> u32 {
        // SAFETY: the game gives a compiled shader.
        create("CreateDomainShader", out, |_| unsafe { shader(code, len, linkage, Kind::Domain) }.map(What::DomainShader))
    }
}
/// Only a game whose tessellated draws were built ahead takes these. The table goes on to stop by name.
pub const PATCH_SHADERS: [(&str, hn_abi::GuestFn); 2] = [
    ("ID3D11Device::CreateHullShader", create_hull_shader),
    ("ID3D11Device::CreateDomainShader", create_domain_shader),
];

/// Everything about a blend state that Direct3D refuses.
pub(crate) fn check_blend(d: &BlendDesc) -> Res<()> {
    let read = if d.independent != 0 { 8 } else { 1 };
    for (i, t) in d.targets.iter().take(read).enumerate() {
        let named = |e: String| format!("target {i}: {e}");
        if t.write_mask > 15 {
            return Err(named(format!("write mask {:#x}", t.write_mask)));
        }
        if t.enable != 0 {
            for (factor, alpha) in [
                (t.src, false),
                (t.dst, false),
                (t.src_alpha, true),
                (t.dst_alpha, true),
            ] {
                formats::blend_factor(factor, alpha).map_err(named)?;
            }
            if !(1..=5).contains(&t.op) || !(1..=5).contains(&t.op_alpha) {
                return Err(named(format!("D3D11_BLEND_OP {} or {}", t.op, t.op_alpha)));
            }
        }
    }
    Ok(())
}
host_fn! {
    pub fn create_blend(_this: u64, desc: u64, out: u64) -> u32 {
        create("CreateBlendState", out, |_| {
            // SAFETY: the game gives a description.
            let desc: BlendDesc = unsafe { load(desc) }.ok_or("no description")?;
            check_blend(&desc)?;
            Ok(What::Blend(BlendState { desc }))
        })
    }
}
host_fn! {
    pub fn create_depth_stencil(_this: u64, desc: u64, out: u64) -> u32 {
        create("CreateDepthStencilState", out, |c| {
            // SAFETY: the game gives a description.
            let desc: DepthStencilDesc = unsafe { load(desc) }.ok_or("no description")?;
            Ok(What::DepthStencil(DepthStencilState::new(&c.gpu, desc)?))
        })
    }
}
host_fn! {
    pub fn create_rasterizer(_this: u64, desc: u64, out: u64) -> u32 {
        create("CreateRasterizerState", out, |_| {
            // SAFETY: the game gives a description.
            let d: RasterizerDesc = unsafe { load(desc) }.ok_or("no description")?;
            if !(2..=3).contains(&d.fill) || !(1..=3).contains(&d.cull) || !d.slope_bias.is_finite() {
                return Err(format!("{d:?}"));
            }
            Ok(What::Rasterizer(d))
        })
    }
}
host_fn! {
    pub fn create_sampler(_this: u64, desc: u64, out: u64) -> u32 {
        create("CreateSamplerState", out, |c| {
            // SAFETY: the game gives a description.
            let desc: SamplerDesc = unsafe { load(desc) }.ok_or("no description")?;
            Ok(What::Sampler(Sampler { desc, ids: c.sampler_ids(&desc)?, close_border: crate::resource::has_close_border(&desc) }))
        })
    }
}

fn needs_visibility(kind: u32) -> bool {
    matches!(kind, QUERY_OCCLUSION | QUERY_OCCLUSION_PREDICATE)
}

unsafe fn query(desc: u64, predicate: bool) -> Res<Query> {
    // SAFETY: the game gives a description.
    let desc: QueryDesc = unsafe { load(desc) }.ok_or("no description")?;
    match (desc.kind, predicate) {
        (QUERY_EVENT | QUERY_OCCLUSION, false) | (QUERY_OCCLUSION_PREDICATE, _) => Ok(Query {
            desc,
            live: RefCell::default(),
        }),
        (n, _) => Err(format!("D3D11_QUERY {n}")),
    }
}
host_fn! {
    pub fn create_query(_this: u64, desc: u64, out: u64) -> u32 {
        create("CreateQuery", out, |c| {
            // SAFETY: the game gives a description.
            let q=unsafe { query(desc,false) }?;
            c.counts |= needs_visibility(q.desc.kind);
            Ok(What::Query(q))
        })
    }
}
host_fn! {
    pub fn create_predicate(_this: u64, desc: u64, out: u64) -> u32 {
        create("CreatePredicate", out, |c| {
            c.counts = true;
            // SAFETY: the game gives a description.
            unsafe { query(desc, true) }.map(What::Predicate)
        })
    }
}

host_fn! {
    pub fn check_format(_this: u64, format: u32, out: u64) -> u32 {
        let bits = formats::support(format);
        // SAFETY: the game gives a place for a number.
        unsafe { store(out, bits) };
        if bits == 0 { E_FAIL } else { S_OK }
    }
}
host_fn! {
    pub fn check_samples(_this: u64, _format: u32, samples: u32, out: u64) -> u32 {
        // One sample a pixel is all there is.
        // SAFETY: the game gives a place for a number.
        unsafe { store(out, u32::from(samples == 1)) };
        S_OK
    }
}
host_fn! {
    pub fn feature_level(_this: u64) -> u32 {
        FEATURE_LEVEL_11_0
    }
}
host_fn! {
    pub fn creation_flags(_this: u64) -> u32 {
        0
    }
}
host_fn! {
    pub fn removed_reason(_this: u64) -> u32 {
        // A device that is lost ends the program, so whoever can still ask gets this.
        S_OK
    }
}
host_fn! {
    pub fn immediate_context(_this: u64, out: u64) {
        let c = layer().context();
        c.add_ref();
        // SAFETY: the game gives a place for a pointer.
        unsafe { store(out, c.address()) }
    }
}

methods! { pub(crate) DEVICE = "ID3D11Device" {
    QueryInterface: query_interface, AddRef: add_ref, Release: release_object, CreateBuffer: create_buffer,
    CreateTexture1D: create_texture_1d, CreateTexture2D: create_texture_2d, CreateTexture3D: create_texture_3d,
    CreateShaderResourceView: create_shader_view, CreateUnorderedAccessView: create_unordered_view,
    CreateRenderTargetView: create_target_view, CreateDepthStencilView: create_depth_view,
    CreateInputLayout: create_input_layout, CreateVertexShader: create_vertex_shader, CreateGeometryShader: -,
    CreateGeometryShaderWithStreamOutput: -, CreatePixelShader: create_pixel_shader, CreateHullShader: -,
    CreateDomainShader: -, CreateComputeShader: create_compute_shader, CreateClassLinkage: -,
    CreateBlendState: create_blend, CreateDepthStencilState: create_depth_stencil,
    CreateRasterizerState: create_rasterizer, CreateSamplerState: create_sampler, CreateQuery: create_query,
    CreatePredicate: create_predicate, CreateCounter: -, CreateDeferredContext: -, OpenSharedResource: -,
    CheckFormatSupport: check_format, CheckMultisampleQualityLevels: check_samples, CheckCounterInfo: -,
    CheckCounter: -, CheckFeatureSupport: -, GetPrivateData: get_private_data, SetPrivateData: set_private_data,
    SetPrivateDataInterface: set_private_interface, GetFeatureLevel: feature_level, GetCreationFlags: creation_flags,
    GetDeviceRemovedReason: removed_reason, GetImmediateContext: immediate_context, SetExceptionMode: -,
    GetExceptionMode: -,
} }
const _: () = assert!(DEVICE.len() == 43);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_have_no_visibility_buffer() {
        assert!(!needs_visibility(QUERY_EVENT));
        assert!(needs_visibility(QUERY_OCCLUSION));
        assert!(needs_visibility(QUERY_OCCLUSION_PREDICATE));
    }

    #[test]
    fn mip_counts() {
        assert_eq!((mips(0, 1), mips(0, 256), mips(0, 257)), (1, 9, 9));
        assert_eq!((mips(3, 256), mips(20, 256)), (3, 9));
    }

    #[test]
    fn what_direct3d_refuses_is_refused() {
        let mut d = BlendDesc::default();
        assert!(check_blend(&d).is_ok());
        d.targets[0].enable = 1;
        d.targets[0].src_alpha = 3;
        assert!(check_blend(&d).unwrap_err().contains("forbids"));
        d.targets[0].src_alpha = 2;
        d.targets[0].op = 6;
        assert!(check_blend(&d).is_err());
        d.targets[0].op = 1;
        d.targets[3].write_mask = 16;
        assert!(check_blend(&d).is_ok(), "only the first entry counts");
        d.independent = 1;
        assert!(check_blend(&d).is_err());
    }
}

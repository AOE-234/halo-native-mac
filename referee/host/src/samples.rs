//! Referee only. Saves complete draws from one chosen frame: every input the
//! shaders can read, and the render targets just before and just after.
//! Another renderer can then repeat a draw and compare its pixels.
use crate::reference::{DIR, TICK};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    fmt::Write as _,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering::*},
    },
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::Interface,
};
type Ptr = *mut c_void;
const LIMIT: usize = 320;
/// A pipeline's draw may be hidden or off-screen. Try this many before keeping one.
const TRIES: u32 = 6;
pub static ARMED: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Bundle {
    /// Per pipeline: draws tried, and whether one changed a target.
    seen: HashMap<usize, (u32, bool)>,
    lines: HashMap<usize, String>,
    blobs: HashSet<String>,
    still: HashMap<usize, String>,
    bytes: u64,
}
static DATA: LazyLock<Mutex<Bundle>> = LazyLock::new(Default::default);

fn save(d: &mut Bundle, bytes: &[u8]) -> String {
    let id = format!("{:x}", Sha256::digest(bytes));
    if d.blobs.insert(id.clone()) {
        let _ = std::fs::write(format!(r"{DIR}\blobs\{id}.bin"), bytes);
        d.bytes += bytes.len() as u64;
    }
    id
}
fn rows(format: DXGI_FORMAT, height: u32) -> u32 {
    if matches!(format.0, 70..=84 | 94..=99) {
        height.div_ceil(4)
    } else {
        height
    }
}

fn dump(d: &mut Bundle, c: &ID3D11DeviceContext, res: &ID3D11Resource) -> String {
    let at = res.as_raw() as usize;
    if let Some(j) = d.still.get(&at) {
        return j.clone();
    }
    let (text, fixed) = unsafe { copy(d, c, res) }
        .unwrap_or_else(|e| (format!("{{\"error\":\"{}\"}}", e.code()), false));
    if fixed {
        d.still.insert(at, text.clone());
    }
    text
}
unsafe fn copy(
    d: &mut Bundle,
    c: &ID3D11DeviceContext,
    res: &ID3D11Resource,
) -> windows::core::Result<(String, bool)> {
    unsafe {
        let dev = c.GetDevice()?;
        let read = D3D11_CPU_ACCESS_READ.0 as u32;
        let changing = (D3D11_BIND_RENDER_TARGET.0
            | D3D11_BIND_DEPTH_STENCIL.0
            | D3D11_BIND_UNORDERED_ACCESS.0) as u32;
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        if let Ok(b) = res.cast::<ID3D11Buffer>() {
            let mut desc = D3D11_BUFFER_DESC::default();
            b.GetDesc(&mut desc);
            let mut cpu = None;
            dev.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: desc.ByteWidth,
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: read,
                    ..Default::default()
                },
                None,
                Some(&mut cpu),
            )?;
            let cpu = cpu.unwrap();
            c.CopyResource(&cpu, &b);
            c.Map(&cpu, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let id = save(
                d,
                std::slice::from_raw_parts(m.pData.cast(), desc.ByteWidth as usize),
            );
            c.Unmap(&cpu, 0);
            return Ok((
                format!(
                    "{{\"kind\":\"buffer\",\"bytes\":{},\"structure_stride\":{},\"misc\":{},\"blob\":\"{id}\"}}",
                    desc.ByteWidth, desc.StructureByteStride, desc.MiscFlags
                ),
                desc.Usage == D3D11_USAGE_IMMUTABLE,
            ));
        }
        let mut parts = String::new();
        let mut part = |d: &mut Bundle,
                        cpu: &ID3D11Resource,
                        n: u32,
                        lines: u32,
                        slices: u32|
         -> windows::core::Result<()> {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(cpu, n, D3D11_MAP_READ, 0, Some(&mut m))?;
            let len = if slices > 1 {
                m.DepthPitch as usize * slices as usize
            } else {
                m.RowPitch as usize * lines as usize
            };
            let id = save(d, std::slice::from_raw_parts(m.pData.cast(), len));
            c.Unmap(cpu, n);
            let _ = write!(
                parts,
                "{}{{\"row_pitch\":{},\"depth_pitch\":{},\"blob\":\"{id}\"}}",
                if n == 0 { "" } else { "," },
                m.RowPitch,
                m.DepthPitch
            );
            Ok(())
        };
        if let Ok(t) = res.cast::<ID3D11Texture2D>() {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            t.GetDesc(&mut desc);
            let source: ID3D11Resource = if desc.SampleDesc.Count > 1 {
                return Ok((
                    format!(
                        "{{\"kind\":\"texture2d\",\"samples\":{},\"format\":{},\"error\":\"multisampled, not copied\"}}",
                        desc.SampleDesc.Count, desc.Format.0
                    ),
                    false,
                ));
            } else {
                t.cast()?
            };
            let mut cpu = None;
            dev.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: read,
                    MiscFlags: desc.MiscFlags & D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
                    ..desc
                },
                None,
                Some(&mut cpu),
            )?;
            let cpu: ID3D11Resource = cpu.unwrap().cast()?;
            c.CopyResource(&cpu, &source);
            for n in 0..desc.MipLevels * desc.ArraySize {
                let h = (desc.Height >> (n % desc.MipLevels)).max(1);
                part(d, &cpu, n, rows(desc.Format, h), 1)?;
            }
            return Ok((
                format!(
                    "{{\"kind\":\"texture2d\",\"width\":{},\"height\":{},\"mips\":{},\"array\":{},\"format\":{},\"misc\":{},\"bind\":{},\"parts\":[{parts}]}}",
                    desc.Width,
                    desc.Height,
                    desc.MipLevels,
                    desc.ArraySize,
                    desc.Format.0,
                    desc.MiscFlags,
                    desc.BindFlags
                ),
                desc.Usage != D3D11_USAGE_DYNAMIC && desc.BindFlags & changing == 0,
            ));
        }
        if let Ok(t) = res.cast::<ID3D11Texture3D>() {
            let mut desc = D3D11_TEXTURE3D_DESC::default();
            t.GetDesc(&mut desc);
            let mut cpu = None;
            dev.CreateTexture3D(
                &D3D11_TEXTURE3D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: read,
                    MiscFlags: 0,
                    ..desc
                },
                None,
                Some(&mut cpu),
            )?;
            let cpu: ID3D11Resource = cpu.unwrap().cast()?;
            c.CopyResource(&cpu, &t);
            for n in 0..desc.MipLevels {
                let (h, z) = ((desc.Height >> n).max(1), (desc.Depth >> n).max(1));
                part(d, &cpu, n, rows(desc.Format, h), z)?;
            }
            return Ok((
                format!(
                    "{{\"kind\":\"texture3d\",\"width\":{},\"height\":{},\"depth\":{},\"mips\":{},\"format\":{},\"parts\":[{parts}]}}",
                    desc.Width, desc.Height, desc.Depth, desc.MipLevels, desc.Format.0
                ),
                desc.Usage != D3D11_USAGE_DYNAMIC && desc.BindFlags & changing == 0,
            ));
        }
        Ok(("{\"error\":\"unsupported resource kind\"}".into(), false))
    }
}

fn targets(d: &mut Bundle, c: &ID3D11DeviceContext) -> String {
    let mut rt: [Option<ID3D11RenderTargetView>; 8] = Default::default();
    let mut dsv = None;
    unsafe { c.OMGetRenderTargets(Some(&mut rt), Some(&mut dsv)) };
    let mut j = String::from("{\"color\":[");
    for (i, v) in rt.iter().enumerate() {
        let text = v
            .as_ref()
            .and_then(|v| unsafe { v.GetResource() }.ok())
            .map_or("null".into(), |r| dump(d, c, &r));
        let _ = write!(j, "{}{text}", if i == 0 { "" } else { "," });
    }
    let text = dsv
        .and_then(|v| unsafe { v.GetResource() }.ok())
        .map_or("null".into(), |r| dump(d, c, &r));
    let _ = write!(j, "],\"depth\":{text}}}");
    j
}

#[allow(clippy::type_complexity)]
fn stage(d: &mut Bundle, c: &ID3D11DeviceContext, pixel: bool) -> String {
    let mut cb: [Option<ID3D11Buffer>; 14] = Default::default();
    let (mut first, mut amount) = ([0u32; 14], [0u32; 14]);
    let mut views: [Option<ID3D11ShaderResourceView>; 128] = [const { None }; 128];
    let mut samplers: [Option<ID3D11SamplerState>; 16] = Default::default();
    unsafe {
        let one = c.cast::<ID3D11DeviceContext1>();
        if pixel {
            c.PSGetConstantBuffers(0, Some(&mut cb));
            if let Ok(o) = &one {
                let mut again: [Option<ID3D11Buffer>; 14] = Default::default();
                o.PSGetConstantBuffers1(
                    0,
                    14,
                    Some(again.as_mut_ptr()),
                    Some(first.as_mut_ptr()),
                    Some(amount.as_mut_ptr()),
                );
            }
            c.PSGetShaderResources(0, Some(&mut views));
            c.PSGetSamplers(0, Some(&mut samplers));
        } else {
            c.VSGetConstantBuffers(0, Some(&mut cb));
            if let Ok(o) = &one {
                let mut again: [Option<ID3D11Buffer>; 14] = Default::default();
                o.VSGetConstantBuffers1(
                    0,
                    14,
                    Some(again.as_mut_ptr()),
                    Some(first.as_mut_ptr()),
                    Some(amount.as_mut_ptr()),
                );
            }
            c.VSGetShaderResources(0, Some(&mut views));
            c.VSGetSamplers(0, Some(&mut samplers));
        }
    }
    let mut j = String::from("{\"constants\":[");
    let mut comma = "";
    for (i, b) in cb.iter().enumerate() {
        if let Some(b) = b {
            let text = dump(d, c, &b.cast().unwrap());
            let _ = write!(
                j,
                "{comma}{{\"slot\":{i},\"first_constant\":{},\"constant_count\":{},\"data\":{text}}}",
                first[i], amount[i]
            );
            comma = ",";
        }
    }
    j += "],\"textures\":[";
    comma = "";
    for (i, v) in views.iter().enumerate() {
        if let Some(v) = v {
            let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            unsafe { v.GetDesc(&mut desc) };
            let u: [u32; 4] = unsafe { std::mem::transmute_copy(&desc.Anonymous) };
            let text = unsafe { v.GetResource() }.map_or("null".into(), |r| dump(d, c, &r));
            let _ = write!(
                j,
                "{comma}{{\"slot\":{i},\"view_format\":{},\"dimension\":{},\"range\":{u:?},\"data\":{text}}}",
                desc.Format.0, desc.ViewDimension.0
            );
            comma = ",";
        }
    }
    j += "],\"samplers\":[";
    comma = "";
    for (i, s) in samplers.iter().enumerate() {
        if let Some(s) = s {
            let mut q = D3D11_SAMPLER_DESC::default();
            unsafe { s.GetDesc(&mut q) };
            let _ = write!(
                j,
                "{comma}{{\"slot\":{i},\"filter\":{},\"address\":[{},{},{}],\"lod_bias\":{:?},\"anisotropy\":{},\"compare\":{},\"border\":{:?},\"min_lod\":{:?},\"max_lod\":{:?}}}",
                q.Filter.0,
                q.AddressU.0,
                q.AddressV.0,
                q.AddressW.0,
                q.MipLODBias,
                q.MaxAnisotropy,
                q.ComparisonFunc.0,
                q.BorderColor,
                q.MinLOD,
                q.MaxLOD
            );
            comma = ",";
        }
    }
    j + "]}"
}

/// Returns the unfinished record when this draw was chosen.
pub fn before(ctx: Ptr, state: usize, kind: u32, args: &[u64]) -> Option<(usize, String, String)> {
    if !ARMED.load(Relaxed) || kind > 4 {
        return None;
    }
    let mut d = DATA.lock().unwrap();
    let (tries, done) = d.seen.get(&state).copied().unwrap_or_default();
    if done || tries >= TRIES || (tries == 0 && d.seen.len() >= LIMIT) {
        return None;
    }
    d.seen.insert(state, (tries + 1, false));
    if d.lines.is_empty() {
        let _ = std::fs::create_dir_all(format!(r"{DIR}\blobs"));
    }
    let c = unsafe { ID3D11DeviceContext::from_raw_borrowed(&ctx) }?;
    let mut j = format!(
        "{{\"state\":{state},\"tick\":{},\"call\":{kind},\"arguments\":{args:?}",
        TICK.load(Relaxed)
    );
    unsafe {
        let mut vb: [Option<ID3D11Buffer>; 8] = Default::default();
        let (mut strides, mut offsets) = ([0u32; 8], [0u32; 8]);
        c.IAGetVertexBuffers(
            0,
            8,
            Some(vb.as_mut_ptr()),
            Some(strides.as_mut_ptr()),
            Some(offsets.as_mut_ptr()),
        );
        j += ",\"vertex_buffers\":[";
        let mut comma = "";
        for (i, b) in vb.iter().enumerate() {
            if let Some(b) = b {
                let text = dump(&mut d, c, &b.cast().unwrap());
                let _ = write!(
                    j,
                    "{comma}{{\"slot\":{i},\"stride\":{},\"offset\":{},\"data\":{text}}}",
                    strides[i], offsets[i]
                );
                comma = ",";
            }
        }
        let (mut ib, mut format, mut offset) = (None, Default::default(), 0);
        c.IAGetIndexBuffer(Some(&mut ib), Some(&mut format), Some(&mut offset));
        if let (Some(b), true) = (&ib, kind & 1 != 0) {
            let text = dump(&mut d, c, &b.cast().unwrap());
            let _ = write!(
                j,
                "],\"index_buffer\":{{\"format\":{},\"offset\":{offset},\"data\":{text}}}",
                format.0
            );
        } else {
            j += "],\"index_buffer\":null";
        }
        let mut n = 16;
        let mut ports = [D3D11_VIEWPORT::default(); 16];
        c.RSGetViewports(&mut n, Some(ports.as_mut_ptr()));
        j += ",\"viewports\":[";
        for (i, v) in ports.iter().take(n as usize).enumerate() {
            let _ = write!(
                j,
                "{}[{:?},{:?},{:?},{:?},{:?},{:?}]",
                if i == 0 { "" } else { "," },
                v.TopLeftX,
                v.TopLeftY,
                v.Width,
                v.Height,
                v.MinDepth,
                v.MaxDepth
            );
        }
        let mut n = 16;
        let mut cuts = [Default::default(); 16];
        c.RSGetScissorRects(&mut n, Some(cuts.as_mut_ptr()));
        j += "],\"scissors\":[";
        for (i, r) in cuts.iter().take(n as usize).enumerate() {
            let r: &windows::Win32::Foundation::RECT = r;
            let _ = write!(
                j,
                "{}[{},{},{},{}]",
                if i == 0 { "" } else { "," },
                r.left,
                r.top,
                r.right,
                r.bottom
            );
        }
        let (mut factor, mut mask, mut stencil) = ([0f32; 4], 0, 0);
        c.OMGetBlendState(None, Some(&mut factor), Some(&mut mask));
        c.OMGetDepthStencilState(None, Some(&mut stencil));
        let _ = write!(
            j,
            "],\"blend_factor\":{factor:?},\"sample_mask\":{mask},\"stencil_ref\":{stencil}"
        );
    }
    let text = stage(&mut d, c, false);
    let _ = write!(j, ",\"vertex_stage\":{text}");
    let text = stage(&mut d, c, true);
    let _ = write!(j, ",\"pixel_stage\":{text}");
    let text = targets(&mut d, c);
    let _ = write!(j, ",\"before\":{text}");
    Some((state, j, text))
}
pub fn after(ctx: Ptr, record: Option<(usize, String, String)>) {
    let Some((state, mut j, old)) = record else {
        return;
    };
    let mut d = DATA.lock().unwrap();
    let Some(c) = (unsafe { ID3D11DeviceContext::from_raw_borrowed(&ctx) }) else {
        return;
    };
    let text = targets(&mut d, c);
    let changed = text != old;
    let _ = write!(j, ",\"after\":{text},\"changed\":{changed}}}");
    if changed || !d.lines.contains_key(&state) {
        d.lines.insert(state, j);
    }
    if let Some(v) = d.seen.get_mut(&state) {
        v.1 = changed
    }
}
pub fn finish() {
    let d = DATA.lock().unwrap();
    if d.lines.is_empty() {
        return;
    }
    let mut keys: Vec<_> = d.lines.keys().collect();
    keys.sort();
    let text: Vec<&str> = keys.iter().map(|k| d.lines[k].as_str()).collect();
    let _ = std::fs::write(format!(r"{DIR}\samples.jsonl"), text.join("\n") + "\n");
    note!(
        "Saved {} complete draws ({} changed a target), {} blobs, {} bytes",
        d.lines.len(),
        d.seen.values().filter(|v| v.1).count(),
        d.blobs.len(),
        d.bytes
    );
}

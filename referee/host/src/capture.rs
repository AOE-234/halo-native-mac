//! Referee only. Records every Direct3D 11 pipeline the engine draws with.
//! The engine's device and context get a copied method table with some entries
//! replaced. Each replacement calls the original with unchanged arguments.
use crate::{game, reference::DIR};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::c_void,
    fmt::Write as _,
    fs::File,
    io::{BufWriter, Write as _},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU32, AtomicUsize, Ordering::*},
    },
};
use windows::{Win32::Graphics::Direct3D11::*, core::Interface};
type Ptr = *mut c_void;
const ENTRIES: usize = 176;

macro_rules! slot {
    ($table:ty, $name:ident) => {
        std::mem::offset_of!($table, $name) / 8
    };
}
type Dev = ID3D11Device_Vtbl;
type Ctx = ID3D11DeviceContext_Vtbl;
static DEV: AtomicUsize = AtomicUsize::new(0);
static CTX: AtomicUsize = AtomicUsize::new(0);
static DEFERRED: AtomicU32 = AtomicU32::new(0);

fn original(table: &AtomicUsize, at: usize) -> usize {
    unsafe { *(table.load(Acquire) as *const usize).add(at) }
}
unsafe fn retable(obj: Ptr, keep: &AtomicUsize, changes: &[(usize, usize)]) {
    unsafe {
        let old = *obj.cast::<*const usize>();
        let mut table = std::slice::from_raw_parts(old, ENTRIES).to_vec();
        for &(at, f) in changes {
            table[at] = f;
        }
        if keep.load(Acquire) == 0 {
            keep.store(old as usize, Release);
        } else if keep.load(Acquire) != old as usize {
            fail!(64, "A second kind of Direct3D object appeared")
        }
        *obj.cast::<*const usize>() = Box::leak(table.into_boxed_slice()).as_ptr();
    }
}

struct Shader {
    id: String,
}
#[derive(Default)]
struct Store {
    shaders: HashMap<usize, Shader>,
    layouts: HashMap<usize, u32>,
    layout_json: Vec<String>,
    states: HashMap<[u64; KEY], (usize, u64)>,
    lines: Vec<String>,
    list: Option<Vec<(u32, u32)>>,
    known: HashMap<String, ()>,
    pack: Option<BufWriter<File>>,
    draws: u64,
    dispatches: u64,
}
static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);
const KEY: usize = 40;

/// Holding one reference keeps the address from being reused for another object.
fn pin(p: usize) {
    if p != 0 {
        unsafe {
            let obj = p as Ptr;
            let table = *obj.cast::<*const usize>();
            let add: unsafe extern "system" fn(Ptr) -> u32 = std::mem::transmute(*table.add(1));
            add(obj);
        }
    }
}

fn shader(stage: &'static str, code: *const c_void, len: usize, out: *mut Ptr) {
    if out.is_null() || code.is_null() || unsafe { (*out).is_null() } {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(code.cast::<u8>(), len) };
    let id = format!("{:x}", Sha256::digest(bytes));
    let at = unsafe { *out } as usize;
    pin(at);
    let mut s = STORE.lock().unwrap();
    if s.known.insert(id.clone(), ()).is_none() {
        let pack = s.pack.get_or_insert_with(|| {
            BufWriter::new(File::create(format!(r"{DIR}\shaders.pack")).unwrap())
        });
        let _ = writeln!(pack, "{id} {stage} {len}");
        let _ = pack.write_all(bytes);
        let _ = pack.write_all(b"\n");
    }
    s.shaders.insert(at, Shader { id });
}
macro_rules! shader_hook {
    ($hook:ident, $name:ident, $stage:literal) => {
        extern "system" fn $hook(d: Ptr, code: Ptr, len: usize, link: Ptr, out: *mut Ptr) -> i32 {
            let f: unsafe extern "system" fn(Ptr, Ptr, usize, Ptr, *mut Ptr) -> i32 =
                unsafe { std::mem::transmute(original(&DEV, slot!(Dev, $name))) };
            let r = unsafe { f(d, code, len, link, out) };
            if r >= 0 {
                shader($stage, code, len, out)
            }
            r
        }
    };
}
shader_hook!(vertex, CreateVertexShader, "vertex");
shader_hook!(pixel, CreatePixelShader, "pixel");
shader_hook!(geometry, CreateGeometryShader, "geometry");
shader_hook!(hull, CreateHullShader, "hull");
shader_hook!(domain, CreateDomainShader, "domain");
shader_hook!(compute, CreateComputeShader, "compute");

extern "system" fn input_layout(
    d: Ptr,
    list: *const D3D11_INPUT_ELEMENT_DESC,
    count: u32,
    code: Ptr,
    len: usize,
    out: *mut Ptr,
) -> i32 {
    type F = unsafe extern "system" fn(
        Ptr,
        *const D3D11_INPUT_ELEMENT_DESC,
        u32,
        Ptr,
        usize,
        *mut Ptr,
    ) -> i32;
    let f: F = unsafe { std::mem::transmute(original(&DEV, slot!(Dev, CreateInputLayout))) };
    let r = unsafe { f(d, list, count, code, len, out) };
    if r >= 0 && !out.is_null() && !unsafe { *out }.is_null() {
        let at = unsafe { *out } as usize;
        pin(at);
        let sig = format!(
            "{:x}",
            Sha256::digest(unsafe { std::slice::from_raw_parts(code.cast::<u8>(), len) })
        );
        let mut j = format!("{{\"signature_shader\":\"{sig}\",\"elements\":[");
        for (i, e) in unsafe { std::slice::from_raw_parts(list, count as usize) }
            .iter()
            .enumerate()
        {
            let name = unsafe { e.SemanticName.to_string() }.unwrap_or_default();
            let _ = write!(
                j,
                "{}{{\"semantic\":\"{name}\",\"index\":{},\"format\":{},\"slot\":{},\"offset\":{},\"per_instance\":{},\"step_rate\":{}}}",
                if i == 0 { "" } else { "," },
                e.SemanticIndex,
                e.Format.0,
                e.InputSlot,
                e.AlignedByteOffset,
                e.InputSlotClass == D3D11_INPUT_PER_INSTANCE_DATA,
                e.InstanceDataStepRate
            );
        }
        j += "]}";
        let mut s = STORE.lock().unwrap();
        let n = s
            .layout_json
            .iter()
            .position(|x| *x == j)
            .unwrap_or_else(|| {
                s.layout_json.push(j);
                s.layout_json.len() - 1
            });
        s.layouts.insert(at, n as u32);
    }
    r
}
extern "system" fn deferred(d: Ptr, flags: u32, out: *mut Ptr) -> i32 {
    let f: unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> i32 =
        unsafe { std::mem::transmute(original(&DEV, slot!(Dev, CreateDeferredContext))) };
    let r = unsafe { f(d, flags, out) };
    DEFERRED.fetch_add(1, Relaxed);
    note!("Deferred context created, its draws are NOT recorded");
    r
}

fn raw<T: Interface>(v: &Option<T>) -> u64 {
    v.as_ref().map_or(0, |x| x.as_raw() as u64)
}
fn blend(b: &Option<ID3D11BlendState>) -> String {
    let Some(b) = b else { return "null".into() };
    let mut d = D3D11_BLEND_DESC::default();
    unsafe { b.GetDesc(&mut d) };
    let mut j = format!(
        "{{\"alpha_to_coverage\":{},\"independent\":{},\"targets\":[",
        d.AlphaToCoverageEnable.as_bool(),
        d.IndependentBlendEnable.as_bool()
    );
    for (i, t) in d.RenderTarget.iter().enumerate() {
        let _ = write!(
            j,
            "{}{{\"enable\":{},\"src\":{},\"dst\":{},\"op\":{},\"src_alpha\":{},\"dst_alpha\":{},\"op_alpha\":{},\"write_mask\":{}}}",
            if i == 0 { "" } else { "," },
            t.BlendEnable.as_bool(),
            t.SrcBlend.0,
            t.DestBlend.0,
            t.BlendOp.0,
            t.SrcBlendAlpha.0,
            t.DestBlendAlpha.0,
            t.BlendOpAlpha.0,
            t.RenderTargetWriteMask
        );
    }
    j + "]}"
}
fn depth(s: &Option<ID3D11DepthStencilState>) -> String {
    let Some(s) = s else { return "null".into() };
    let mut d = D3D11_DEPTH_STENCIL_DESC::default();
    unsafe { s.GetDesc(&mut d) };
    let face = |f: &D3D11_DEPTH_STENCILOP_DESC| {
        format!(
            "{{\"fail\":{},\"depth_fail\":{},\"pass\":{},\"func\":{}}}",
            f.StencilFailOp.0, f.StencilDepthFailOp.0, f.StencilPassOp.0, f.StencilFunc.0
        )
    };
    format!(
        "{{\"depth_enable\":{},\"depth_write\":{},\"depth_func\":{},\"stencil_enable\":{},\"read_mask\":{},\"write_mask\":{},\"front\":{},\"back\":{}}}",
        d.DepthEnable.as_bool(),
        d.DepthWriteMask == D3D11_DEPTH_WRITE_MASK_ALL,
        d.DepthFunc.0,
        d.StencilEnable.as_bool(),
        d.StencilReadMask,
        d.StencilWriteMask,
        face(&d.FrontFace),
        face(&d.BackFace)
    )
}
fn raster(s: &Option<ID3D11RasterizerState>) -> String {
    let Some(s) = s else { return "null".into() };
    let mut d = D3D11_RASTERIZER_DESC::default();
    unsafe { s.GetDesc(&mut d) };
    format!(
        "{{\"fill\":{},\"cull\":{},\"front_ccw\":{},\"depth_bias\":{},\"depth_bias_clamp\":{:?},\"slope_bias\":{:?},\"depth_clip\":{},\"scissor\":{},\"multisample\":{},\"line_aa\":{}}}",
        d.FillMode.0,
        d.CullMode.0,
        d.FrontCounterClockwise.as_bool(),
        d.DepthBias,
        d.DepthBiasClamp,
        d.SlopeScaledDepthBias,
        d.DepthClipEnable.as_bool(),
        d.ScissorEnable.as_bool(),
        d.MultisampleEnable.as_bool(),
        d.AntialiasedLineEnable.as_bool()
    )
}
/// (JSON, size) of the texture behind a view.
fn surface(view: &ID3D11View, format: i32, dimension: i32) -> String {
    let Ok(res) = (unsafe { view.GetResource() }) else {
        return "null".into();
    };
    let (mut w, mut h, mut f, mut samples, mut array) = (0, 0, 0, 1, 1);
    if let Ok(t) = res.cast::<ID3D11Texture2D>() {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { t.GetDesc(&mut d) };
        (w, h, f, samples, array) = (
            d.Width,
            d.Height,
            d.Format.0,
            d.SampleDesc.Count,
            d.ArraySize,
        );
    }
    format!(
        "{{\"view_format\":{format},\"resource_format\":{f},\"samples\":{samples},\"width\":{w},\"height\":{h},\"array\":{array},\"dimension\":{dimension}}}"
    )
}

fn observe(ctx: Ptr, kind: u32, count: u32) -> usize {
    let Some(c) = (unsafe { ID3D11DeviceContext::from_raw_borrowed(&ctx) }) else {
        fail!(65, "Draw without a context")
    };
    let mut key = [0u64; KEY];
    unsafe {
        let layout = c.IAGetInputLayout().ok();
        let topology = c.IAGetPrimitiveTopology();
        let (mut vs, mut ps, mut gs, mut hs, mut ds) = (None, None, None, None, None);
        c.VSGetShader(&mut vs, None, None);
        c.PSGetShader(&mut ps, None, None);
        c.GSGetShader(&mut gs, None, None);
        c.HSGetShader(&mut hs, None, None);
        c.DSGetShader(&mut ds, None, None);
        let rs = c.RSGetState().ok();
        let (mut bs, mut factor, mut mask) = (None, [0f32; 4], 0);
        c.OMGetBlendState(Some(&mut bs), Some(&mut factor), Some(&mut mask));
        let (mut dss, mut stencil) = (None, 0);
        c.OMGetDepthStencilState(Some(&mut dss), Some(&mut stencil));
        let mut rt: [Option<ID3D11RenderTargetView>; 8] = Default::default();
        let mut dsv = None;
        c.OMGetRenderTargets(Some(&mut rt), Some(&mut dsv));
        let mut vb: [Option<ID3D11Buffer>; 8] = Default::default();
        let (mut strides, mut offsets) = ([0u32; 8], [0u32; 8]);
        c.IAGetVertexBuffers(
            0,
            8,
            Some(vb.as_mut_ptr()),
            Some(strides.as_mut_ptr()),
            Some(offsets.as_mut_ptr()),
        );
        let (mut ib, mut index_format, mut index_offset) = (None, Default::default(), 0);
        if kind & 1 != 0 {
            c.IAGetIndexBuffer(
                Some(&mut ib),
                Some(&mut index_format),
                Some(&mut index_offset),
            );
        }
        key[..12].copy_from_slice(&[
            raw(&layout),
            topology.0 as u64,
            raw(&vs),
            raw(&ps),
            raw(&gs),
            raw(&hs),
            raw(&ds),
            raw(&rs),
            raw(&bs),
            raw(&dss),
            u64::from(mask),
            raw(&dsv),
        ]);
        for i in 0..8 {
            key[12 + i] = raw(&rt[i]);
            key[20 + i] = if vb[i].is_some() {
                u64::from(strides[i]) + 1
            } else {
                0
            };
        }
        key[28] = index_format.0 as u64;
        key[29] = u64::from(kind);
        let mut s = STORE.lock().unwrap();
        s.draws += 1;
        let next = s.states.len();
        let known = s.states.get_mut(&key).map(|v| {
            v.1 += 1;
            v.0
        });
        let index = known.unwrap_or_else(|| {
            for n in [0usize, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18, 19] {
                pin(key[n] as usize);
            }
            let name = |p: u64| match s.shaders.get(&(p as usize)) {
                _ if p == 0 => "null".to_string(),
                Some(x) => format!("\"{}\"", x.id),
                None => "\"UNKNOWN\"".into(),
            };
            let mut j = format!(
                "{{\"id\":{next},\"first_frame\":{},\"first_tick\":{},\"call\":{kind},\"topology\":{},\"input_layout\":{},\"vertex\":{},\"pixel\":{},\"geometry\":{},\"hull\":{},\"domain\":{},\"index_format\":{},\"sample_mask\":{mask},\"stencil_ref_first\":{stencil},\"blend_factor_first\":[{:?},{:?},{:?},{:?}],\"strides\":[",
                game().frames.load(Relaxed),
                crate::reference::TICK.load(Relaxed),
                topology.0,
                match s.layouts.get(&(key[0] as usize)) {
                    Some(n) => n.to_string(),
                    None if key[0] == 0 => "null".into(),
                    None => "\"UNKNOWN\"".into(),
                },
                name(key[2]),
                name(key[3]),
                name(key[4]),
                name(key[5]),
                name(key[6]),
                index_format.0,
                factor[0], factor[1], factor[2], factor[3],
            );
            for i in 0..8 {
                let _ = write!(
                    j,
                    "{}{}",
                    if i == 0 { "" } else { "," },
                    if vb[i].is_some() { strides[i].to_string() } else { "null".into() }
                );
            }
            let _ = write!(
                j,
                "],\"rasterizer\":{},\"blend\":{},\"depth_stencil\":{},\"targets\":[",
                raster(&rs),
                blend(&bs),
                depth(&dss)
            );
            for (i, t) in rt.iter().enumerate() {
                let text = t.as_ref().map_or("null".into(), |v| {
                    let mut d = D3D11_RENDER_TARGET_VIEW_DESC::default();
                    v.GetDesc(&mut d);
                    surface(&v.cast().unwrap(), d.Format.0, d.ViewDimension.0)
                });
                let _ = write!(j, "{}{text}", if i == 0 { "" } else { "," });
            }
            let text = dsv.as_ref().map_or("null".into(), |v: &ID3D11DepthStencilView| {
                let mut d = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
                v.GetDesc(&mut d);
                surface(&v.cast().unwrap(), d.Format.0, d.ViewDimension.0)
            });
            let _ = write!(j, "],\"depth_target\":{text}}}");
            s.lines.push(j);
            s.states.insert(key, (next, 1));
            next
        });
        if let Some(list) = s.list.as_mut() {
            list.push((index as u32, count));
        }
        index
    }
}

macro_rules! draw_hook {
    ($hook:ident, $name:ident, $kind:literal, $count:ident, ($($a:ident : $t:ty),*)) => {
        extern "system" fn $hook(c: Ptr, $($a: $t),*) {
            let state = observe(c, $kind, $count as u32);
            let record = crate::samples::before(c, state, $kind, &[$($a as u64),*]);
            let f: unsafe extern "system" fn(Ptr, $($t),*) =
                unsafe { std::mem::transmute(original(&CTX, slot!(Ctx, $name))) };
            unsafe { f(c, $($a),*) };
            crate::samples::after(c, record);
        }
    };
}
// Odd kinds use an index buffer.
draw_hook!(draw_indexed, DrawIndexed, 1, n, (n: u32, start: u32, base: i32));
draw_hook!(draw, Draw, 2, n, (n: u32, start: u32));
draw_hook!(indexed_instanced, DrawIndexedInstanced, 3, n, (n: u32, copies: u32, start: u32, base: i32, first: u32));
draw_hook!(instanced, DrawInstanced, 4, n, (n: u32, copies: u32, start: u32, first: u32));
draw_hook!(indexed_indirect, DrawIndexedInstancedIndirect, 5, at, (args: Ptr, at: u32));
draw_hook!(indirect, DrawInstancedIndirect, 6, at, (args: Ptr, at: u32));

extern "system" fn auto(c: Ptr) {
    note!("DrawAuto used, not recorded");
    let f: unsafe extern "system" fn(Ptr) =
        unsafe { std::mem::transmute(original(&CTX, slot!(Ctx, DrawAuto))) };
    unsafe { f(c) }
}
fn dispatched(ctx: Ptr) {
    let Some(c) = (unsafe { ID3D11DeviceContext::from_raw_borrowed(&ctx) }) else {
        return;
    };
    let mut cs = None;
    unsafe { c.CSGetShader(&mut cs, None, None) };
    let mut key = [0u64; KEY];
    key[0] = raw(&cs);
    key[29] = 100;
    let mut s = STORE.lock().unwrap();
    s.dispatches += 1;
    if let Some(v) = s.states.get_mut(&key) {
        v.1 += 1;
        return;
    }
    let next = s.states.len();
    let id = s
        .shaders
        .get(&(key[0] as usize))
        .map_or("UNKNOWN".into(), |x| x.id.clone());
    s.lines.push(format!(
        "{{\"id\":{next},\"first_frame\":{},\"first_tick\":{},\"call\":100,\"compute\":\"{id}\"}}",
        game().frames.load(Relaxed),
        crate::reference::TICK.load(Relaxed)
    ));
    s.states.insert(key, (next, 1));
}
extern "system" fn dispatch(c: Ptr, x: u32, y: u32, z: u32) {
    dispatched(c);
    let f: unsafe extern "system" fn(Ptr, u32, u32, u32) =
        unsafe { std::mem::transmute(original(&CTX, slot!(Ctx, Dispatch))) };
    unsafe { f(c, x, y, z) }
}
extern "system" fn dispatch_indirect(c: Ptr, b: Ptr, at: u32) {
    dispatched(c);
    let f: unsafe extern "system" fn(Ptr, Ptr, u32) =
        unsafe { std::mem::transmute(original(&CTX, slot!(Ctx, DispatchIndirect))) };
    unsafe { f(c, b, at) }
}

pub fn install(dev: &ID3D11Device, ctx: &ID3D11DeviceContext) {
    let _ = std::fs::create_dir_all(DIR);
    unsafe {
        retable(
            dev.as_raw(),
            &DEV,
            &[
                (slot!(Dev, CreateVertexShader), vertex as *const () as usize),
                (slot!(Dev, CreatePixelShader), pixel as *const () as usize),
                (
                    slot!(Dev, CreateGeometryShader),
                    geometry as *const () as usize,
                ),
                (slot!(Dev, CreateHullShader), hull as *const () as usize),
                (slot!(Dev, CreateDomainShader), domain as *const () as usize),
                (
                    slot!(Dev, CreateComputeShader),
                    compute as *const () as usize,
                ),
                (
                    slot!(Dev, CreateInputLayout),
                    input_layout as *const () as usize,
                ),
                (
                    slot!(Dev, CreateDeferredContext),
                    deferred as *const () as usize,
                ),
            ],
        );
        retable(
            ctx.as_raw(),
            &CTX,
            &[
                (slot!(Ctx, DrawIndexed), draw_indexed as *const () as usize),
                (slot!(Ctx, Draw), draw as *const () as usize),
                (
                    slot!(Ctx, DrawIndexedInstanced),
                    indexed_instanced as *const () as usize,
                ),
                (slot!(Ctx, DrawInstanced), instanced as *const () as usize),
                (
                    slot!(Ctx, DrawIndexedInstancedIndirect),
                    indexed_indirect as *const () as usize,
                ),
                (
                    slot!(Ctx, DrawInstancedIndirect),
                    indirect as *const () as usize,
                ),
                (slot!(Ctx, DrawAuto), auto as *const () as usize),
                (slot!(Ctx, Dispatch), dispatch as *const () as usize),
                (
                    slot!(Ctx, DispatchIndirect),
                    dispatch_indirect as *const () as usize,
                ),
            ],
        );
    }
    note!("Draw recorder ready");
}

/// Called at each frame boundary. Saves the finished frame's ordered draws if
/// they were being kept, and starts a list for the next one when asked.
pub fn frame(number: u32, keep_next: bool) {
    let mut s = STORE.lock().unwrap();
    if let Some(list) = s.list.take() {
        let mut out = String::from("state,count\n");
        for (i, n) in &list {
            let _ = writeln!(out, "{i},{n}");
        }
        let _ = std::fs::write(format!(r"{DIR}\drawlist-{number:06}.csv"), out);
    }
    if keep_next {
        s.list = Some(vec![])
    }
}
pub fn finish() {
    if DEV.load(Acquire) == 0 {
        return;
    }
    let mut s = STORE.lock().unwrap();
    if let Some(p) = s.pack.as_mut() {
        let _ = p.flush();
    }
    let mut counts = vec![0u64; s.lines.len()];
    for (i, n) in s.states.values() {
        counts[*i] = *n;
    }
    let mut out = BufWriter::new(File::create(format!(r"{DIR}\states.jsonl")).unwrap());
    for (line, n) in s.lines.iter().zip(&counts) {
        let _ = writeln!(out, "{},\"draws\":{n}}}", &line[..line.len() - 1]);
    }
    let _ = out.flush();
    let _ = std::fs::write(
        format!(r"{DIR}\layouts.json"),
        format!("[{}]", s.layout_json.join(",\n")),
    );
    note!(
        "Draw recorder: {} draws, {} dispatches, {} raw states, {} shaders created, {} layouts, {} deferred contexts",
        s.draws,
        s.dispatches,
        s.lines.len(),
        s.known.len(),
        s.layout_json.len(),
        DEFERRED.load(Relaxed)
    );
}

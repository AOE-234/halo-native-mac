//! Keep every unmatched draw for the next *offline* build. A real run stops at
//! the first one: it never retries, compiles, ignores a miss, or draws with
//! another pipeline. The separate `discover` action exists only to write down
//! the whole list in one go. There a missing draw shows nothing, and the run
//! ends with exit code 71 whenever it met one, so it can never count as a pass.
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, ShaderArchive, loud_stop,
    pipeline::{PipelineDesc, ShaderId},
    services::Pipeline,
};
use hn_d3d11::archive::{Bindings, PipelineBinding, ShaderBinding};
use hn_metal::{Device, archive::Archive};
use hn_shaders::{bytes::Writer, dxbc::Dxbc, formats, sha256::sha256, state::canonical};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::NSString;
use objc2_metal::*;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{Arc, Mutex, OnceLock},
};

static SHADERS: Mutex<BTreeMap<ShaderId, Vec<u8>>> = Mutex::new(BTreeMap::new());
static CREATE: [OnceLock<GuestFn>; 5] = [const { OnceLock::new() }; 5];
unsafe extern "C-unwind" fn save<const I: usize>(ctx: *mut GuestCtx) {
    // SAFETY: same byte range as hn-d3d11's shader constructor, before
    // forwarding the caller's unchanged guest frame.
    let (ptr, n) = unsafe { ((*ctx).rdx as *const u8, (*ctx).r8 as usize) };
    if !ptr.is_null()
        && n >= 32
        && let Ok(len) = unsafe { hn_d3d11::shader::length(ptr) }
        && (32..=n.min(16 << 20)).contains(&len)
    {
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        if let Ok(id) = <[u8; 16]>::try_from(&bytes[4..20]) {
            SHADERS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry(ShaderId(id))
                .or_insert_with(|| bytes.to_vec());
        }
    }
    unsafe {
        CREATE[I]
            .get()
            .unwrap_or_else(|| loud_stop("missing shader constructor"))(ctx)
    }
}
pub fn bind(f: &HostFunction) -> HostFunction {
    let (i, call): (usize, GuestFn) = match f.name {
        "ID3D11Device::CreateVertexShader" => (0, save::<0>),
        "ID3D11Device::CreatePixelShader" => (1, save::<1>),
        "ID3D11Device::CreateComputeShader" => (2, save::<2>),
        "ID3D11Device::CreateHullShader" => (3, save::<3>),
        "ID3D11Device::CreateDomainShader" => (4, save::<4>),
        _ => return *f,
    };
    CREATE[i].get_or_init(|| f.call);
    HostFunction { call, ..*f }
}

pub struct Record {
    pub archive: &'static Archive,
    pub dir: PathBuf,
    /// Only for the `discover` action.
    pub blanks: Option<Blanks>,
}

const NOTHING: &str = "#include <metal_stdlib>
using namespace metal;
struct Out { float4 at [[position]]; float size [[point_size]]; };
struct Plain { float4 at [[position]]; };
vertex Out point_nowhere() { return {float4(NAN), 1}; }
vertex Plain nowhere() { return {float4(NAN)}; }
kernel void nothing() {}";

enum Blank {
    Compute(Retained<ProtocolObject<dyn MTLComputePipelineState>>),
    Render(Retained<ProtocolObject<dyn MTLRenderPipelineState>>),
}
/// Pipelines that draw nothing, with the attachments of the missing ones.
pub struct Blanks {
    device: Device,
    compiler: Retained<ProtocolObject<dyn MTL4Compiler>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    made: Mutex<BTreeMap<String, Blank>>,
}
// SAFETY: Metal's devices, compilers, libraries and pipeline states may be
// used from any thread, and the map has its own lock.
unsafe impl Send for Blanks {}
// SAFETY: as above.
unsafe impl Sync for Blanks {}
impl Blanks {
    pub fn new(device: &Device) -> Result<Self, String> {
        let compiler = device
            .newCompilerWithDescriptor_error(&MTL4CompilerDescriptor::new())
            .map_err(|e| e.to_string())?;
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(NOTHING), None)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            device: device.clone(),
            compiler,
            library,
            made: Mutex::default(),
        })
    }
    pub fn count(&self) -> usize {
        self.made.lock().unwrap_or_else(|p| p.into_inner()).len()
    }
    fn function(&self, name: &str) -> Retained<MTL4LibraryFunctionDescriptor> {
        let f = MTL4LibraryFunctionDescriptor::new();
        f.setName(Some(&NSString::from_str(name)));
        f.setLibrary(Some(&self.library));
        f
    }
    fn make(&self, desc: &PipelineDesc) -> Result<Blank, String> {
        let PipelineDesc::Render(r) = desc else {
            let f = self
                .library
                .newFunctionWithName(&NSString::from_str("nothing"))
                .ok_or("no kernel")?;
            return self
                .device
                .newComputePipelineStateWithFunction_error(&f)
                .map(Blank::Compute)
                .map_err(|e| e.to_string());
        };
        let d = MTL4RenderPipelineDescriptor::new();
        let vertex = if r.topology == 1 {
            "point_nowhere"
        } else {
            "nowhere"
        };
        d.setVertexFunctionDescriptor(Some(&self.function(vertex)));
        // Patches of control points end up as triangles.
        d.setInputPrimitiveTopology(formats::topology(r.topology.min(4))?);
        // SAFETY: Metal reports a bad count as an error.
        unsafe { d.setRasterSampleCount(r.sample_count as usize) };
        for (i, format) in r.rtv_formats.iter().take(8).enumerate() {
            if *format == 0 {
                continue;
            }
            // SAFETY: there are eight places.
            let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(i) };
            a.setPixelFormat(formats::color_format(*format)?);
            a.setWriteMask(MTLColorWriteMask::empty());
            a.setBlendingState(MTL4BlendState::Disabled);
        }
        self.compiler
            .newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(&d, None)
            .map(Blank::Render)
            .map_err(|e| e.to_string())
    }
    /// The stand-in, and whether it is new.
    fn get(&self, key: &str, desc: &PipelineDesc) -> (Pipeline, bool) {
        let mut made = self.made.lock().unwrap_or_else(|p| p.into_inner());
        let new = !made.contains_key(key);
        let blank = made.entry(key.to_owned()).or_insert_with(|| {
            self.make(desc)
                .unwrap_or_else(|e| loud_stop(&format!("cannot leave out a draw: {e}: {desc:?}")))
        });
        let at = match blank {
            Blank::Compute(s) => NonNull::from(&**s).cast(),
            Blank::Render(s) => NonNull::from(&**s).cast(),
        };
        (Pipeline(at), new)
    }
}
/// No archive has draws with control points, and asking one for them ends the program.
fn patches(desc: &PipelineDesc) -> bool {
    matches!(desc, PipelineDesc::Render(r) if r.hs.is_some() || r.ds.is_some())
}
impl Bindings for Record {
    fn bindings(&self, desc: &PipelineDesc) -> Option<PipelineBinding> {
        let left_out = self.blanks.is_some() && patches(desc);
        let known = (!left_out).then(|| self.archive.bindings(desc)).flatten();
        known.or_else(|| {
            self.blanks.as_ref()?;
            Some(PipelineBinding {
                first: Arc::new(ShaderBinding {
                    argument_table_qwords: 0,
                    threadgroup: [1; 3],
                    vertex_slots: 0,
                    arguments: vec![],
                }),
                pixel: None,
            })
        })
    }
}
/// Leaves an entry of an earlier run as it is: its name says what it holds,
/// whichever harmless spelling of the draw was met first.
fn add(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if file.try_exists()? {
        return Ok(());
    }
    fs::File::create_new(file)?.write_all(bytes)
}
impl Record {
    fn write(&self, key: &str, desc: &PipelineDesc) -> Result<(), Box<dyn std::error::Error>> {
        // The converter does not take these. They are kept apart from its list.
        let dir = match patches(desc) {
            true => self.dir.with_extension("patches").join(key),
            false => self.dir.join(key),
        };
        fs::create_dir_all(&dir)?;
        let ids = match desc {
            PipelineDesc::Render(r) => vec![Some(r.vs), r.ps, r.hs, r.ds],
            PipelineDesc::Compute(c) => vec![Some(c.cs)],
        };
        let mut pack = Writer::default();
        let shaders = SHADERS.lock().unwrap_or_else(|p| p.into_inner());
        for id in ids.into_iter().flatten() {
            let bytes = shaders
                .get(&id)
                .ok_or_else(|| format!("missing bytecode for {id}"))?;
            if Dxbc::parse(bytes)?.id != id {
                return Err(format!("shader identity changed: {id}").into());
            }
            pack.bytes(bytes);
        }
        let doc = serde_json::json!({"schema":1,"source":"Missing classic draw","pipelines":[{"name":key,"desc":desc}]});
        add(&dir.join("shaders.pack"), &pack.0)?;
        add(&dir.join("draw.json"), &serde_json::to_vec(&doc)?)?;
        eprintln!("offline input {}", dir.display());
        Ok(())
    }
}
impl ShaderArchive for Record {
    fn find(&self, desc: &PipelineDesc) -> Option<Pipeline> {
        let left_out = self.blanks.is_some() && patches(desc);
        if !left_out && let Some(found) = self.archive.find(desc) {
            return Some(found);
        }
        // The caller remembers the answer per state, so this is not a draw's
        // path. Harmless spellings of one draw share a stand-in.
        let plain = if left_out {
            desc.clone()
        } else {
            canonical(desc)
        };
        let key = serde_json::to_vec(&plain)
            .map(|v| sha256(&v).to_string())
            .unwrap_or_else(|e| loud_stop(&format!("cannot name a draw: {e}")));
        let blank = self.blanks.as_ref().map(|b| b.get(&key, desc));
        if blank.is_none_or(|(_, new)| new)
            && let Err(e) = self.write(&key, desc)
        {
            eprintln!("cannot record miss: {e}: {desc:?}");
        }
        blank.map(|(p, _)| p)
    }
    fn count(&self) -> usize {
        self.archive.count()
    }
}

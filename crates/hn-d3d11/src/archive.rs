//! Ready-built pipelines, and where their converted shaders look for what the game binds.
//!
//! The layer asks two questions, always with the same [`PipelineDesc`]: [`ShaderArchive`] for the pipeline and
//! [`Bindings`] for its shaders. hn-metal's archive (P1.6) answers both (`metal.rs`); [`Prebuilt`] answers them from
//! Step 0's archive, for the replay and the tests. Neither has a compiler: there is no `MTL4Compiler` in this crate at all.
use crate::{Res, say};
use hn_abi::{
    ShaderArchive,
    pipeline::{Blend, BlendTarget, DepthOutput, InputElement, PipelineDesc, RenderDesc},
    services::Pipeline,
};
use objc2::{AnyThread, rc::Retained, runtime::ProtocolObject as Obj};
use objc2_foundation::{NSString, NSURL};
use objc2_metal::*;
use serde::{Deserialize, de::DeserializeOwned};
use std::{collections::HashMap, ffi::c_void, path::Path, ptr::NonNull, sync::Arc};

/// One thing a converted shader reads. DXMT v0.80 (MIT), `MTL_SM50_SHADER_ARGUMENT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct Argument {
    /// 0 constant buffer, 1 sampler, 2 texture or buffer, 3 writable one
    pub kind: u32,
    pub slot: u32,
    pub flags: u32,
    /// In 8-byte words from the start of its table.
    pub offset: u32,
}

/// How to bind for one converted shader. The tables' places in the argument table are fixed: vertex buffers at 16,
/// constant buffers at 29, everything else at 30.
#[derive(Clone, Debug, Deserialize)]
pub struct ShaderBinding {
    pub argument_table_qwords: u32,
    pub threadgroup: [u32; 3],
    /// The vertex buffer slots its layout reads. The table at 16 has one entry per bit set here, in slot order.
    pub vertex_slots: u32,
    pub arguments: Vec<Argument>,
}

#[derive(Clone, Debug)]
pub struct PipelineBinding {
    /// The vertex or compute shader.
    pub first: Arc<ShaderBinding>,
    pub pixel: Option<Arc<ShaderBinding>>,
}

pub trait Bindings: Send + Sync {
    /// Older archives take one group per patch and do not write draw arguments.
    fn lit_indirect(&self) -> bool {
        false
    }

    fn bindings(&self, desc: &PipelineDesc) -> Option<PipelineBinding>;
}

pub use hn_metal::archive::counts_corners;

/// The one spelling that equal draws share. Gone is what Direct3D ignores or what changes neither shader nor pipeline:
/// list or strip, blend values that are switched off or have no target, one blend entry for all or the same one eight
/// times, sample bits that do not exist, where "append" offsets end up, capital letters.
pub fn canonical(desc: &PipelineDesc) -> PipelineDesc {
    let PipelineDesc::Render(r) = desc else {
        return desc.clone();
    };
    let used = r
        .rtv_formats
        .iter()
        .rposition(|f| *f != 0)
        .map_or(0, |i| i + 1);
    let off = BlendTarget {
        enable: false,
        src: 0,
        dst: 0,
        op: 0,
        src_alpha: 0,
        dst_alpha: 0,
        op_alpha: 0,
        write_mask: 0,
    };
    let targets = r.rtv_formats[..used].iter().enumerate().map(|(i, format)| {
        let entry = r.blend.targets.get(if r.blend.independent { i } else { 0 });
        match entry {
            Some(t) if *format != 0 && t.enable => t.clone(),
            Some(t) if *format != 0 => BlendTarget {
                write_mask: t.write_mask,
                ..off.clone()
            },
            _ => off.clone(),
        }
    });
    let all_samples = 1u32
        .checked_shl(r.sample_count)
        .unwrap_or(0)
        .wrapping_sub(1);
    let mut next = [0u32; 32];
    let input_layout = r.input_layout.iter().map(|e| {
        let offset = place(e.slot, e.offset, e.format, &mut next);
        InputElement {
            semantic: e.semantic.to_ascii_uppercase(),
            offset,
            ..e.clone()
        }
    });
    PipelineDesc::Render(Box::new(RenderDesc {
        input_layout: input_layout.collect(),
        topology: match r.topology {
            2 | 3 => 2,
            4 | 5 => 4,
            n => n,
        },
        blend: Blend {
            alpha_to_coverage: r.blend.alpha_to_coverage,
            independent: true,
            targets: targets.collect(),
        },
        rtv_formats: r.rtv_formats[..used].to_vec(),
        sample_mask: match r.sample_mask & all_samples {
            m if m == all_samples => u32::MAX,
            m => m,
        },
        depth_output: DepthOutput::Metal,
        ..(**r).clone()
    }))
}

/// Where a vertex element lies: "append" means directly after the one before it in the same slot, aligned to its size.
pub(crate) fn place(slot: u32, offset: u32, format: u32, next: &mut [u32; 32]) -> u32 {
    let (Ok(bytes), Some(end)) = (
        crate::formats::attribute_format(format),
        next.get_mut(slot as usize),
    ) else {
        return offset; // unknown ones are refused when the layout is made
    };
    let offset = match offset {
        u32::MAX => end.next_multiple_of(bytes.min(4)),
        n => n,
    };
    *end = offset.saturating_add(bytes);
    offset
}

/// What Step 0's converter wrote (`tools/step0-shaders/src/resolved.rs`).
#[derive(Deserialize)]
struct Resolved {
    functions: Vec<Function>,
    pipelines: Vec<Recipe>,
}
#[derive(Deserialize)]
struct Function {
    name: String,
    path: String,
    #[serde(flatten)]
    binding: ShaderBinding,
}
#[derive(Deserialize)]
struct Color {
    format: usize,
    blend: bool,
    src: usize,
    dst: usize,
    op: usize,
    src_alpha: usize,
    dst_alpha: usize,
    op_alpha: usize,
    write_mask: usize,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Recipe {
    Compute {
        id: String,
        function: String,
    },
    Render {
        id: String,
        vertex: String,
        fragment: Option<String>,
        colors: Vec<Color>,
        topology: usize,
        samples: usize,
        alpha_to_coverage: bool,
    },
}
#[derive(Deserialize)]
struct Listed {
    id: String,
    #[serde(flatten)]
    desc: PipelineDesc,
}
#[derive(Deserialize)]
struct List {
    pipelines: Vec<Listed>,
}

enum State {
    Compute(Retained<Obj<dyn MTLComputePipelineState>>),
    Render(Retained<Obj<dyn MTLRenderPipelineState>>),
}

/// Step 0's archive: `pipelines.json` (what the pipelines are), `resolved.json` with the converted shaders beside it, and
/// a Metal 4 archive with its checksum.
pub struct Prebuilt {
    ready: HashMap<PipelineDesc, (State, PipelineBinding)>,
    /// Name and reason of each listed pipeline that the archive does not have.
    pub missing: Vec<String>,
}

fn json<T: DeserializeOwned>(path: &Path) -> Res<T> {
    let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&raw).map_err(|e| format!("{}: {e}", path.display()))
}

fn url(path: &Path) -> Res<Retained<NSURL>> {
    let full = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = NSString::from_str(&full.display().to_string());
    Ok(NSURL::initFileURLWithPath(NSURL::alloc(), &text))
}

/// SHA-256 as hex digits, from macOS's own CommonCrypto (part of libSystem).
pub fn sha256(bytes: &[u8]) -> String {
    unsafe extern "C" {
        fn CC_SHA256(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
    }
    let mut md = [0u8; 32];
    let len = u32::try_from(bytes.len()).expect("under 4 GB");
    // SAFETY: it reads `len` bytes and writes exactly 32.
    unsafe { CC_SHA256(bytes.as_ptr().cast(), len, md.as_mut_ptr()) };
    md.iter().map(|b| format!("{b:02x}")).collect()
}

/// Stops an archive whose checksum is not the one written when it was built. A damaged one opens fine and crashes later.
pub fn confirm(archive: &Path) -> Res<()> {
    let name = archive.display();
    let side = format!("{name}.sha256");
    let want = std::fs::read_to_string(&side).map_err(|e| format!("{side}: {e}"))?;
    let raw = std::fs::read(archive).map_err(|e| format!("{name}: {e}"))?;
    if sha256(&raw) != want.trim() {
        return Err(format!("{name}: does not match its checksum, not opened"));
    }
    Ok(())
}

impl Prebuilt {
    /// Compiles nothing: a pipeline the archive does not have is in [`missing`](Self::missing).
    pub fn open(list: &Path, resolved: &Path, archive: &Path) -> Res<Self> {
        confirm(archive)?;
        let device = MTLCreateSystemDefaultDevice().ok_or("this Mac has no Metal device")?;
        let list: List = json(list)?;
        let r: Resolved = json(resolved)?;
        let dir = resolved.parent().unwrap_or(Path::new("."));
        let mut functions = HashMap::new();
        for f in r.functions {
            let library = device
                .newLibraryWithURL_error(&*url(&dir.join(&f.path))?)
                .map_err(|e| format!("{}: {}", f.path, say(&e)))?;
            let d = MTL4LibraryFunctionDescriptor::new();
            d.setName(Some(&NSString::from_str(&f.name)));
            d.setLibrary(Some(&library));
            let d: Retained<MTL4FunctionDescriptor> = Retained::into_super(d);
            functions.insert(f.name, (d, Arc::new(f.binding)));
        }
        let function = |name: &String| {
            functions
                .get(name)
                .ok_or_else(|| format!("no converted shader {name}"))
        };
        let archive = device
            .newArchiveWithURL_error(&*url(archive)?)
            .map_err(|e| format!("{}: {}", archive.display(), say(&e)))?;
        let mut descs: HashMap<String, PipelineDesc> =
            list.pipelines.into_iter().map(|l| (l.id, l.desc)).collect();
        let mut made = Self {
            ready: HashMap::new(),
            missing: vec![],
        };
        for p in &r.pipelines {
            let (id, state, binding) = match p {
                Recipe::Compute { id, function: name } => {
                    let (f, binding) = function(name)?;
                    let d = MTL4ComputePipelineDescriptor::new();
                    d.setComputeFunctionDescriptor(Some(f));
                    let state = archive.newComputePipelineStateWithDescriptor_error(&d);
                    let binding = PipelineBinding {
                        first: binding.clone(),
                        pixel: None,
                    };
                    (id, state.map(State::Compute), binding)
                }
                Recipe::Render {
                    id,
                    vertex,
                    fragment,
                    colors,
                    topology,
                    samples,
                    alpha_to_coverage,
                } => {
                    let (v, first) = function(vertex)?;
                    let pixel = fragment.as_ref().map(function).transpose()?;
                    let d = render_descriptor(
                        v,
                        pixel.map(|p| &*p.0),
                        colors,
                        *topology,
                        *samples,
                        *alpha_to_coverage,
                    );
                    let state = archive.newRenderPipelineStateWithDescriptor_error(&d);
                    let binding = PipelineBinding {
                        first: first.clone(),
                        pixel: pixel.map(|p| p.1.clone()),
                    };
                    (id, state.map(State::Render), binding)
                }
            };
            let desc = descs
                .remove(id)
                .ok_or_else(|| format!("{id} is not described"))?;
            match state {
                Ok(state) => drop(made.ready.insert(canonical(&desc), (state, binding))),
                Err(e) => made.missing.push(format!("{id}: {}", say(&e))),
            }
        }
        Ok(made)
    }

    pub fn descriptions(&self) -> impl Iterator<Item = &PipelineDesc> {
        self.ready.keys()
    }

    /// Acts as if one pipeline had never been built. For the check that a missing one stops the program.
    pub fn forget(&mut self, desc: &PipelineDesc) -> bool {
        self.ready.remove(&canonical(desc)).is_some()
    }
}

fn render_descriptor(
    vertex: &MTL4FunctionDescriptor,
    pixel: Option<&MTL4FunctionDescriptor>,
    colors: &[Color],
    topology: usize,
    samples: usize,
    alpha_to_coverage: bool,
) -> Retained<MTL4RenderPipelineDescriptor> {
    let d = MTL4RenderPipelineDescriptor::new();
    d.setVertexFunctionDescriptor(Some(vertex));
    d.setFragmentFunctionDescriptor(pixel);
    d.setInputPrimitiveTopology(MTLPrimitiveTopologyClass(topology));
    // SAFETY: Metal checks the count and reports a bad one as an error.
    unsafe { d.setRasterSampleCount(samples) };
    d.setAlphaToCoverageState(if alpha_to_coverage {
        MTL4AlphaToCoverageState::Enabled
    } else {
        MTL4AlphaToCoverageState::Disabled
    });
    for (i, c) in colors.iter().enumerate().take(8) {
        // SAFETY: there are 8 places.
        let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(i) };
        a.setPixelFormat(MTLPixelFormat(c.format));
        a.setWriteMask(MTLColorWriteMask(c.write_mask));
        if c.blend {
            a.setBlendingState(MTL4BlendState::Enabled);
            a.setSourceRGBBlendFactor(MTLBlendFactor(c.src));
            a.setDestinationRGBBlendFactor(MTLBlendFactor(c.dst));
            a.setRgbBlendOperation(MTLBlendOperation(c.op));
            a.setSourceAlphaBlendFactor(MTLBlendFactor(c.src_alpha));
            a.setDestinationAlphaBlendFactor(MTLBlendFactor(c.dst_alpha));
            a.setAlphaBlendOperation(MTLBlendOperation(c.op_alpha));
        }
    }
    d
}

impl ShaderArchive for Prebuilt {
    fn find(&self, desc: &PipelineDesc) -> Option<Pipeline> {
        let (state, _) = self.ready.get(&canonical(desc))?;
        Some(Pipeline(match state {
            State::Compute(s) => NonNull::from(&**s).cast(),
            State::Render(s) => NonNull::from(&**s).cast(),
        }))
    }
    fn count(&self) -> usize {
        self.ready.len()
    }
}
impl Bindings for Prebuilt {
    fn bindings(&self, desc: &PipelineDesc) -> Option<PipelineBinding> {
        self.ready.get(&canonical(desc)).map(|r| r.1.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::pipeline::ShaderId;

    fn desc() -> RenderDesc {
        let target = BlendTarget {
            enable: false,
            src: 2,
            dst: 1,
            op: 1,
            src_alpha: 2,
            dst_alpha: 1,
            op_alpha: 1,
            write_mask: 15,
        };
        let element = |semantic: &str, format, offset| InputElement {
            semantic: semantic.into(),
            index: 0,
            format,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        };
        RenderDesc {
            vs: ShaderId([1; 16]),
            hs: None,
            ds: None,
            ps: None,
            input_layout: vec![element("POSITION", 6, 0), element("TEXCOORD", 34, u32::MAX)],
            topology: 5,
            rtv_formats: vec![28, 0, 10, 0],
            dsv_format: 45,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![target; 8],
            },
            depth_output: DepthOutput::Metal,
        }
    }

    #[test]
    fn equal_draws_have_one_spelling() {
        let wrap = |d: RenderDesc| canonical(&PipelineDesc::Render(Box::new(d)));
        let mut other = desc();
        other.topology = 4;
        other.rtv_formats.truncate(3);
        other.sample_mask = 1;
        other.input_layout[1].offset = 12;
        other.input_layout[0].semantic = "position".into();
        other.blend.independent = true;
        other.blend.targets.truncate(3);
        other.blend.targets[0].src = 5; // switched off
        assert_eq!(wrap(desc()), wrap(other.clone()));
        other.blend.targets[2].write_mask = 7;
        assert_ne!(wrap(desc()), wrap(other));
    }

    #[test]
    fn a_changed_archive_is_not_opened() {
        let path = std::env::temp_dir().join(format!("hn-d3d11-{}", std::process::id()));
        let side = format!("{}.sha256", path.display());
        std::fs::write(&path, b"archive").unwrap();
        assert!(confirm(&path).is_err(), "no checksum yet");
        std::fs::write(&side, sha256(b"archive")).unwrap();
        confirm(&path).unwrap();
        std::fs::write(&path, b"archivf").unwrap();
        assert!(confirm(&path).unwrap_err().contains("not opened"));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(side).unwrap();
        assert_eq!(
            sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}

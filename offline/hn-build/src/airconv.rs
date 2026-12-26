//! DXMT v0.80's converter (`589adb7`, `airconv_public.h`): one Direct3D shader to one Apple library.
use hn_shaders::{
    Res,
    dxbc::{Dxbc, Stage},
    lit_particles::{FIRST_REGISTER, REGISTERS, VERTEX},
    package::{Argument, Function},
    state::Variant,
};
use std::{
    ffi::{CString, c_char, c_void},
    ptr::{null, null_mut},
};

/// The converter is built in (`no_airconv.rs` is the other case).
pub const MISSING: Option<&str> = None;

/// Metal 4.1 (AIR 2.9), the newest that macOS 27 takes, for pixel shaders. This and the two flags are in
/// `airconv/ahead-of-time.patch`. DXMT's own converter ignores the flags and makes Metal 3.1 of it: still correct
/// shaders, only longer ones.
const METAL_PIXEL: u32 = 410;
/// Metal 3.2 for the rest: at 4.1 Apple's compiler makes 62 of 925 of Halo 4's vertex shaders longer and none shorter.
const METAL: u32 = 320;
/// LLVM's scalar -O3 passes for pixel shaders.
const AHEAD_OF_TIME: u32 = 1 << 8;
/// No test for a null vertex buffer: `hn-d3d11` puts an empty one in every slot the game left open.
const BOUND_VERTICES: u32 = 1 << 9;

#[repr(C)]
struct Common {
    next: *const c_void,
    kind: u32,
    metal_version: u32,
    flags: u32,
}
#[repr(C)]
struct PixelArgs {
    next: *const c_void,
    kind: u32,
    sample_mask: u32,
    dual_source: bool,
    no_depth: bool,
    unorm8: u32,
}
#[repr(C)]
struct CaptureArgs {
    next: *const c_void,
    kind: u32,
    slots: u32,
    count: u32,
    /// In bytes, like the places.
    strides: [u32; 4],
    parts: *const CapturedPart,
}
#[repr(C)]
struct CapturedPart {
    register: u32,
    component: u32,
    slot: u32,
    offset: u32,
}
#[repr(C)]
struct RawElement {
    register: u32,
    slot: u32,
    offset: u32,
    format: u32,
    /// bit 0: per instance, the rest: step rate
    step: u32,
}
#[repr(C)]
struct LayoutArgs {
    next: *const c_void,
    kind: u32,
    index_format: u32,
    slot_mask: u32,
    count: u32,
    elements: *const RawElement,
}
#[repr(C)]
#[derive(Default)]
struct Reflection {
    constant_table_index: u32,
    argument_table_index: u32,
    constant_buffers: u32,
    arguments: u32,
    /// Threadgroup size, or the targets a pixel shader writes.
    per_stage: [u32; 3],
    constant_mask: u16,
    sampler_mask: u16,
    uav_mask: u64,
    srv_hi: u64,
    srv_lo: u64,
    output_elements: u32,
    threads_per_patch: u32,
    argument_words: u32,
}
#[repr(C)]
#[derive(Default, Clone)]
struct RawArgument {
    kind: u32,
    slot: u32,
    flags: u32,
    offset: u32,
}
#[repr(C)]
struct Code {
    data: *const u8,
    size: u64,
}

unsafe extern "C" {
    fn SM50Initialize(
        code: *const c_void,
        size: usize,
        shader: *mut *mut c_void,
        refl: *mut Reflection,
        error: *mut *mut c_void,
    ) -> i32;
    fn SM50Compile(
        shader: *mut c_void,
        args: *const c_void,
        name: *const c_char,
        out: *mut *mut c_void,
        error: *mut *mut c_void,
    ) -> i32;
    fn SM50GetCompiledBitcode(code: *mut c_void, out: *mut Code);
    fn SM50GetErrorMessage(error: *mut c_void, text: *mut u8, size: usize) -> usize;
    fn SM50GetArgumentsInfo(shader: *mut c_void, cbs: *mut RawArgument, args: *mut RawArgument);
    fn SM50DestroyBitcode(code: *mut c_void);
    fn SM50Destroy(shader: *mut c_void);
    fn SM50FreeError(error: *mut c_void);
}

/// Something airconv made, given back when this goes out of scope. Null until airconv fills it in.
struct Made {
    it: *mut c_void,
    give_back: unsafe extern "C" fn(*mut c_void),
}

impl Made {
    fn new(give_back: unsafe extern "C" fn(*mut c_void)) -> Self {
        Self {
            it: null_mut(),
            give_back,
        }
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        if !self.it.is_null() {
            // SAFETY: airconv made it, for this function, and nobody else has it.
            unsafe { (self.give_back)(self.it) }
        }
    }
}

fn message(error: &Made) -> String {
    if error.it.is_null() {
        return "airconv gave no reason".into();
    }
    let mut text = vec![0u8; 1024];
    // SAFETY: the error came from airconv; it writes at most `text.len()` bytes.
    let n = unsafe { SM50GetErrorMessage(error.it, text.as_mut_ptr(), text.len()) };
    String::from_utf8_lossy(&text[..n.min(text.len())]).into_owned()
}

/// Converts one shader in this process. A damaged shader is refused before airconv sees it. airconv may still end the process: call this in a worker (`workers.rs`).
pub fn convert(name: &str, code: &[u8], variant: &Variant) -> Res<Function> {
    let original = Dxbc::parse(code)?;
    let wanted = match variant {
        Variant::Compute => Stage::Compute,
        Variant::Vertex(_) | Variant::Capture(_) => Stage::Vertex,
        Variant::Pixel(_) => Stage::Pixel,
    };
    if original.stage != wanted {
        return Err(format!(
            "{} is a {:?} shader, not {wanted:?}",
            original.id, original.stage
        ));
    }
    let symbol = CString::new(name).map_err(|e| e.to_string())?;
    // The result goes first and the shader it was made of last.
    let mut shader = Made::new(SM50Destroy);
    let mut error = Made::new(SM50FreeError);
    let mut made = Made::new(SM50DestroyBitcode);
    let mut refl = Reflection::default();
    // SAFETY: the pointers outlive the call and the layouts match the header.
    if unsafe {
        SM50Initialize(
            code.as_ptr().cast(),
            code.len(),
            &mut shader.it,
            &mut refl,
            &mut error.it,
        )
    } != 0
    {
        return Err(format!("reading the shader: {}", message(&error)));
    }
    if shader.it.is_null() {
        return Err("reading the shader: airconv made nothing".into());
    }
    let common = Common {
        next: null(),
        kind: 2,
        metal_version: match variant {
            Variant::Pixel(_) => METAL_PIXEL,
            _ => METAL,
        },
        flags: AHEAD_OF_TIME | BOUND_VERTICES,
    };
    let common_ptr: *const c_void = (&raw const common).cast();
    let raw: Vec<RawElement>;
    let (pixel, layout, capture, parts): (_, _, _, Vec<CapturedPart>);
    let mut vertex_slots = 0;
    let args: *const c_void = match variant {
        Variant::Compute => common_ptr,
        Variant::Pixel(p) => {
            pixel = PixelArgs {
                next: common_ptr,
                kind: 3,
                sample_mask: p.sample_mask,
                dual_source: p.dual_source,
                no_depth: p.no_depth,
                unorm8: p.unorm8,
            };
            (&raw const pixel).cast()
        }
        Variant::Vertex(elements) | Variant::Capture(elements) => {
            if let Some(e) = elements.iter().find(|e| e.slot >= 32) {
                return Err(format!("Direct3D has 32 vertex slots, no slot {}", e.slot));
            }
            vertex_slots = elements.iter().fold(0, |m, e| m | 1 << e.slot);
            let one = |e: &hn_shaders::state::Element| RawElement {
                register: e.register,
                slot: e.slot,
                offset: e.offset,
                format: e.format,
                step: u32::from(e.per_instance) | e.step_rate << 1,
            };
            raw = elements.iter().map(one).collect();
            layout = LayoutArgs {
                next: common_ptr,
                kind: 4,
                index_format: 0,
                slot_mask: vertex_slots,
                count: raw.len() as u32,
                elements: raw.as_ptr(),
            };
            if let Variant::Capture(_) = variant {
                let part = |i: u32| CapturedPart {
                    register: FIRST_REGISTER + i / 4,
                    component: i % 4,
                    slot: 0,
                    offset: 4 * i,
                };
                parts = (0..4 * REGISTERS).map(part).collect();
                capture = CaptureArgs {
                    next: (&raw const layout).cast(),
                    kind: 1,
                    slots: 1,
                    count: parts.len() as u32,
                    strides: [VERTEX as u32, 0, 0, 0],
                    parts: parts.as_ptr(),
                };
                (&raw const capture).cast()
            } else {
                (&raw const layout).cast()
            }
        }
    };
    // SAFETY: as above; `args` points at values that live to the end of this function.
    let done = unsafe {
        SM50Compile(
            shader.it,
            args,
            symbol.as_ptr(),
            &mut made.it,
            &mut error.it,
        )
    };
    if done != 0 || made.it.is_null() {
        return Err(format!("converting: {}", message(&error)));
    }
    let mut library = Code {
        data: null(),
        size: 0,
    };
    let mut cbs = vec![RawArgument::default(); refl.constant_buffers as usize];
    let mut arguments = vec![RawArgument::default(); refl.arguments as usize];
    // SAFETY: the two arrays have the lengths airconv reported, and the bytes are copied before they are given back.
    let library = unsafe {
        SM50GetCompiledBitcode(made.it, &mut library);
        SM50GetArgumentsInfo(shader.it, cbs.as_mut_ptr(), arguments.as_mut_ptr());
        if library.data.is_null() || library.size == 0 {
            return Err("converting: airconv made an empty library".into());
        }
        std::slice::from_raw_parts(library.data, library.size as usize).to_vec()
    };
    let argument = |a: RawArgument| Argument {
        kind: a.kind,
        slot: a.slot,
        flags: a.flags,
        offset: a.offset,
    };
    Ok(Function {
        name: name.into(),
        shader: original.id,
        constant_table_index: refl.constant_table_index,
        argument_table_index: refl.argument_table_index,
        argument_table_words: refl.argument_words,
        threadgroup: if wanted == Stage::Compute {
            refl.per_stage
        } else {
            [0; 3]
        },
        targets_written: if wanted == Stage::Pixel {
            refl.per_stage[0]
        } else {
            0
        },
        vertex_slots,
        arguments: cbs.into_iter().chain(arguments).map(argument).collect(),
        library,
    })
}

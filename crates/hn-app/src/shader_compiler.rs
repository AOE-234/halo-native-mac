//! `D3DCOMPILER_47.dll` without a compiler: the fixed texts an engine compiles while it starts come ready-made
//! ([`TextShaders`]), and what a shader says about itself is read from the shader (hn-shaders).
//!
//! The objects lie in the game's own heap: a method table, a count, then the data. An engine uses four methods of
//! `ID3D11ShaderReflection` and one of its buffers; the others stop by name.
use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, ImageLoader, Win32Host, call_guest, host_fn,
    host_table, loud_stop, memory::Protection,
};
use hn_image::Loader;
use hn_shaders::{
    dxbc::input_signature_blob,
    reflect::{Reflection, reflect},
    texts::{Record, Request, TextShaders, listed, with_macros},
};
use hn_win32::Windows;
use std::{
    ffi::{CStr, c_char},
    path::Path,
    sync::OnceLock,
};

const S_OK: u32 = 0;
const INVALID_ARGUMENT: u32 = 0x8007_0057;
/// `E_FAIL`: the text did not compile. Halo 2 then goes on without that shader (0x10f7cd).
const FAILED: u32 = 0x8000_4005;

const DLL: &str = "D3DCOMPILER_47.dll";
const fn method(name: &'static str, call: hn_abi::GuestFn) -> HostFunction {
    HostFunction {
        dll: DLL,
        name,
        call,
        finished: true,
    }
}
macro_rules! unfinished {
    ($name:literal) => {
        HostFunction {
            dll: DLL,
            name: $name,
            call: {
                unsafe extern "C-unwind" fn stop(_: *mut GuestCtx) {
                    loud_stop(concat!("unfinished method ", $name))
                }
                stop
            },
            finished: false,
        }
    };
}

struct Ready {
    texts: TextShaders,
    /// Game addresses of the method tables.
    blob: u64,
    reflection: u64,
    buffer: u64,
}
static READY: OnceLock<Ready> = OnceLock::new();

/// Set by a run that records what is missing and cannot pass, and by a match that goes on without it (`left_out`).
/// Otherwise an unknown text stops the program.
#[allow(dead_code)]
pub static OTHERWISE: OnceLock<Record> = OnceLock::new();

/// Leaves a text in a folder of its own below `dir`, as `offline/hn-h2-pipelines/compile_texts.zsh` takes it.
#[allow(dead_code)]
pub fn write_down(
    dir: &Path,
    request: &Request,
    source: &[u8],
    macros: &[String],
) -> std::io::Result<()> {
    let dir = dir.join(request.key().to_string());
    if dir.join("ask.json").try_exists()? {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("source.hlsl"), source)?;
    let ask = serde_json::json!({"entry":request.entry,"profile":request.profile,
        "flags1":request.flags1,"flags2":request.flags2,"include":request.has_include,"macros":macros});
    std::fs::write(dir.join("ask.json"), serde_json::to_vec(&ask)?)
}

fn ready() -> &'static Ready {
    READY
        .get()
        .unwrap_or_else(|| loud_stop("a shader function before shader_compiler::install"))
}

/// Once, with the turn, before the engine starts.
pub fn install(texts: TextShaders) -> HostResult<()> {
    let table = |methods: &[HostFunction]| -> HostResult<u64> {
        let at = Windows
            .allocate(None, 8 * methods.len() as u64, Protection::ReadWrite)?
            .address;
        for (n, method) in methods.iter().enumerate() {
            // SAFETY: new memory with room for every method.
            unsafe { (at as *mut u64).add(n).write(Loader.address_of(method)) };
        }
        Ok(at)
    };
    let ready = Ready {
        texts,
        blob: table(BLOB)?,
        reflection: table(REFLECTION)?,
        buffer: table(BUFFER)?,
    };
    READY
        .set(ready)
        .map_err(|_| HostError("the shader functions are installed already".into()))
}

fn heap(ctx: *mut GuestCtx, name: &str, argument: u64) -> u64 {
    let function = Windows
        .function("api-ms-win-crt-heap-l1-1-0.dll", name)
        .unwrap_or_else(|| loud_stop(&format!("no {name} in the C runtime")));
    // SAFETY: the running thread's registers, with the turn; both functions take one number.
    unsafe { call_guest(ctx, function.call, &[argument]) }
}

/// A new object with one reference, in the game's heap.
fn object(ctx: *mut GuestCtx, table: u64, body: &[u8]) -> u64 {
    let at = heap(ctx, "malloc", 16 + body.len() as u64);
    if at == 0 {
        loud_stop("no memory for a shader object");
    }
    // SAFETY: just allocated with this size.
    unsafe {
        (at as *mut [u64; 2]).write([table, 1]);
        std::ptr::copy_nonoverlapping(body.as_ptr(), (at + 16) as *mut u8, body.len());
    }
    at
}

host_fn! {
    fn AddRef(this: u64) -> u32 {
        // SAFETY: one of our objects.
        unsafe {
            let count = (this + 8) as *mut u64;
            *count += 1;
            *count as u32
        }
    }
}
host_fn! {
    fn Release[ctx](this: u64) -> u32 {
        // SAFETY: one of our objects.
        let left = unsafe {
            let count = (this + 8) as *mut u64;
            *count -= 1;
            *count
        };
        if left == 0 {
            heap(ctx, "free", this);
        }
        left as u32
    }
}

// --- ID3DBlob: its size, then its bytes ---

fn blob(ctx: *mut GuestCtx, bytes: &[u8]) -> u64 {
    let body = [&(bytes.len() as u64).to_le_bytes(), bytes].concat();
    object(ctx, ready().blob, &body)
}
host_fn! { fn GetBufferPointer(this: u64) -> u64 { this + 24 } }
host_fn! {
    fn GetBufferSize(this: u64) -> u64 {
        // SAFETY: one of our blobs.
        unsafe { ((this + 16) as *const u64).read() }
    }
}
static BLOB: &[HostFunction] = &[
    unfinished!("ID3DBlob::QueryInterface"),
    method("ID3DBlob::AddRef", AddRef),
    method("ID3DBlob::Release", Release),
    method("ID3DBlob::GetBufferPointer", GetBufferPointer),
    method("ID3DBlob::GetBufferSize", GetBufferSize),
];

// --- ID3D11ShaderReflection ---
// After the count: offsets of the parts, then D3D11_SHADER_DESC, the buffers, the bindings, and the names.

const SHADER_DESC: usize = 160;
const BUFFER_OBJECT: usize = 8 + BUFFER_DESC;
const BUFFER_DESC: usize = 24;
const BINDING: usize = 40;
/// From the start of the object.
const PARTS: usize = 16;
const FIXED: usize = PARTS + 16;

/// Lays the reflection out for a place `at` in game memory. `buffer` is the method table of its buffers.
fn lay_out(r: &Reflection, at: u64, buffer: u64) -> Vec<u8> {
    let buffers_at = (FIXED + SHADER_DESC).next_multiple_of(16);
    let bindings_at = buffers_at + r.buffers.len() * BUFFER_OBJECT;
    let mut out = vec![0; bindings_at + r.bindings.len() * BINDING];
    let name = |out: &mut Vec<u8>, text: &str| {
        let place = at + out.len() as u64;
        out.extend(text.bytes().chain([0]));
        place
    };
    fn put(out: &mut [u8], place: usize, bytes: &[u8]) {
        out[place..place + bytes.len()].copy_from_slice(bytes);
    }
    fn words(out: &mut [u8], place: usize, all: &[u32]) {
        for (n, word) in all.iter().enumerate() {
            put(out, place + 4 * n, &word.to_le_bytes());
        }
    }
    let count = |n: usize| n as u32;
    words(
        &mut out,
        PARTS,
        &[
            count(buffers_at),
            count(r.buffers.len()),
            count(bindings_at),
            count(r.bindings.len()),
        ],
    );
    let creator = name(&mut out, &r.creator);
    put(&mut out, FIXED, &r.version.to_le_bytes());
    put(&mut out, FIXED + 8, &creator.to_le_bytes());
    let c = &r.counts;
    words(
        &mut out,
        FIXED + 16,
        &[
            r.flags,
            count(r.buffers.len()),
            count(r.bindings.len()),
            count(r.inputs.len()),
            count(r.outputs.len()),
            c.instructions,
            c.temps,
            c.temp_arrays,
            c.defines,
            c.declarations,
            c.texture_normal,
            c.texture_load,
            c.texture_compare,
            c.texture_bias,
            c.texture_gradient,
            c.float,
            c.int,
            c.uint,
            c.static_flow,
            c.dynamic_flow,
            c.macros,
            c.arrays,
            c.cuts,
            c.emits,
        ],
    );
    // The last number of the description; those between belong to kinds of shader that no engine has.
    words(&mut out, FIXED + SHADER_DESC - 4, &[c.texture_store]);
    for (n, b) in r.buffers.iter().enumerate() {
        let place = buffers_at + n * BUFFER_OBJECT;
        let text = name(&mut out, &b.name);
        put(&mut out, place, &buffer.to_le_bytes());
        put(&mut out, place + 8, &text.to_le_bytes());
        words(
            &mut out,
            place + 16,
            &[b.kind, count(b.variables.len()), b.size, b.flags],
        );
    }
    for (n, b) in r.bindings.iter().enumerate() {
        let place = bindings_at + n * BINDING;
        let text = name(&mut out, &b.name);
        put(&mut out, place, &text.to_le_bytes());
        words(
            &mut out,
            place + 8,
            &[
                b.kind,
                b.point,
                b.count,
                b.flags,
                b.returns,
                b.dimension,
                b.samples,
            ],
        );
    }
    out
}

/// Offset and number of the buffers (0) or the bindings (1) of a reflection.
///
/// # Safety
/// `this` is a reflection of ours.
unsafe fn part(this: u64, which: usize) -> (u64, u32) {
    // SAFETY: the caller's promise.
    let all = unsafe { ((this + PARTS as u64) as *const [u32; 4]).read_unaligned() };
    (this + u64::from(all[2 * which]), all[2 * which + 1])
}
/// # Safety
/// Both places have that many bytes.
unsafe fn copy(from: u64, to: u64, len: usize) -> u32 {
    if to == 0 {
        return INVALID_ARGUMENT;
    }
    // SAFETY: the caller's promise.
    unsafe { std::ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, len) };
    S_OK
}

host_fn! {
    fn GetShaderDesc(this: u64, out: u64) -> u32 {
        // SAFETY: a reflection of ours and the game's structure.
        unsafe { copy(this + FIXED as u64, out, SHADER_DESC) }
    }
}
host_fn! {
    fn GetConstantBufferByIndex(this: u64, n: u32) -> u64 {
        // SAFETY: a reflection of ours.
        let (first, count) = unsafe { part(this, 0) };
        if n >= count {
            loud_stop(&format!("constant buffer {n} of a shader that has {count}"));
        }
        first + u64::from(n) * BUFFER_OBJECT as u64
    }
}
host_fn! {
    fn GetResourceBindingDesc(this: u64, n: u32, out: u64) -> u32 {
        // SAFETY: a reflection of ours and the game's structure.
        unsafe {
            let (first, count) = part(this, 1);
            if n >= count {
                return INVALID_ARGUMENT;
            }
            copy(first + u64::from(n) * BINDING as u64, out, BINDING)
        }
    }
}
host_fn! {
    fn GetBufferDesc(this: u64, out: u64) -> u32 {
        // SAFETY: a buffer of ours and the game's structure.
        unsafe { copy(this + 8, out, BUFFER_DESC) }
    }
}
static REFLECTION: &[HostFunction] = &[
    unfinished!("ID3D11ShaderReflection::QueryInterface"),
    method("ID3D11ShaderReflection::AddRef", AddRef),
    method("ID3D11ShaderReflection::Release", Release),
    method("ID3D11ShaderReflection::GetDesc", GetShaderDesc),
    method(
        "ID3D11ShaderReflection::GetConstantBufferByIndex",
        GetConstantBufferByIndex,
    ),
    unfinished!("ID3D11ShaderReflection::GetConstantBufferByName"),
    method(
        "ID3D11ShaderReflection::GetResourceBindingDesc",
        GetResourceBindingDesc,
    ),
    unfinished!("ID3D11ShaderReflection::GetInputParameterDesc"),
    unfinished!("ID3D11ShaderReflection::GetOutputParameterDesc"),
    unfinished!("ID3D11ShaderReflection::GetPatchConstantParameterDesc"),
    unfinished!("ID3D11ShaderReflection::GetVariableByName"),
    unfinished!("ID3D11ShaderReflection::GetResourceBindingDescByName"),
    unfinished!("ID3D11ShaderReflection::GetMovInstructionCount"),
    unfinished!("ID3D11ShaderReflection::GetMovcInstructionCount"),
    unfinished!("ID3D11ShaderReflection::GetConversionInstructionCount"),
    unfinished!("ID3D11ShaderReflection::GetBitwiseInstructionCount"),
    unfinished!("ID3D11ShaderReflection::GetGSInputPrimitive"),
    unfinished!("ID3D11ShaderReflection::IsSampleFrequencyShader"),
    unfinished!("ID3D11ShaderReflection::GetNumInterfaceSlots"),
    unfinished!("ID3D11ShaderReflection::GetMinFeatureLevel"),
    unfinished!("ID3D11ShaderReflection::GetThreadGroupSize"),
    unfinished!("ID3D11ShaderReflection::GetRequiresFlags"),
];
static BUFFER: &[HostFunction] = &[
    method(
        "ID3D11ShaderReflectionConstantBuffer::GetDesc",
        GetBufferDesc,
    ),
    unfinished!("ID3D11ShaderReflectionConstantBuffer::GetVariableByIndex"),
    unfinished!("ID3D11ShaderReflectionConstantBuffer::GetVariableByName"),
];

// --- the three functions of the DLL ---

/// # Safety
/// `size` bytes at `at`.
unsafe fn bytes<'a>(at: u64, size: u64) -> &'a [u8] {
    if at == 0 {
        return &[];
    }
    // SAFETY: the caller's promise.
    unsafe { std::slice::from_raw_parts(at as *const u8, size as usize) }
}
/// # Safety
/// Null or a C string.
unsafe fn text(at: *const c_char) -> String {
    if at.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise.
    unsafe { CStr::from_ptr(at) }.to_string_lossy().into_owned()
}
/// # Safety
/// Null or a place for an address.
unsafe fn store(at: u64, value: u64) {
    if at != 0 {
        // SAFETY: the caller's promise.
        unsafe { (at as *mut u64).write_unaligned(value) }
    }
}

/// The names of a `D3D_SHADER_MACRO` list, with their values unless empty or 1.
///
/// # Safety
/// The game's own list: pairs of C strings, ended by a null name.
unsafe fn macros(at: u64) -> Vec<String> {
    let mut found = vec![];
    if at == 0 {
        return found;
    }
    // SAFETY: the caller's promise.
    unsafe {
        for pair in (0..256).map(|i| (at as *const [*const c_char; 2]).add(i)) {
            let [name, value] = pair.read_unaligned();
            if name.is_null() {
                break;
            }
            let (name, value) = (text(name), text(value));
            found.push(listed(name, &value));
        }
    }
    found
}
host_fn! {
    fn D3DCompile[ctx](source: u64, size: u64, _name: u64, defines: u64, include: u64, entry: *const c_char,
        profile: *const c_char, flags1: u32, flags2: u32, out: u64, errors: u64) -> u32 {
        // SAFETY: the game's own text, words and places.
        unsafe {
            let (entry, profile) = (text(entry), text(profile));
            let macros = macros(defines);
            let source = bytes(source, size);
            // A text with macros is another text for each list of them.
            let whole = match defines {
                0 => source.to_vec(),
                _ => with_macros(source, &macros),
            };
            let request = Request {
                text: &whole,
                has_defines: defines != 0,
                has_include: include != 0,
                entry: &entry,
                profile: &profile,
                flags1,
                flags2,
            };
            let recorded;
            let code = match (ready().texts.find(&request), OTHERWISE.get()) {
                (Some(code), _) => code,
                (None, Some(record)) => match record(&request, source, &macros) {
                    Some(code) => {
                        recorded = code;
                        &recorded[..]
                    }
                    None => {
                        store(errors, 0);
                        store(out, 0);
                        return FAILED;
                    }
                },
                (None, None) => {
                    eprintln!("macros of the text below: {}", macros.join(" "));
                    ready().texts.require(&request)
                }
            };
            store(errors, 0);
            store(out, blob(ctx, code));
        }
        S_OK
    }
}
host_fn! {
    fn D3DGetInputSignatureBlob[ctx](code: u64, size: u64, out: u64) -> u32 {
        // SAFETY: the game's own shader and place.
        unsafe {
            match input_signature_blob(bytes(code, size)) {
                Ok(found) => store(out, blob(ctx, &found)),
                Err(e) => loud_stop(&format!("D3DGetInputSignatureBlob: {e}")),
            }
        }
        S_OK
    }
}
host_fn! {
    fn D3DReflect[ctx](code: u64, size: u64, iid: *const [u8; 16], out: u64) -> u32 {
        // IID_ID3D11ShaderReflection, 8d536ca1-0cca-4956-a837-786963755584.
        const WANTED: [u8; 16] = [
            0xa1, 0x6c, 0x53, 0x8d, 0xca, 0x0c, 0x56, 0x49, 0xa8, 0x37, 0x78, 0x69, 0x63, 0x75, 0x55, 0x84,
        ];
        // SAFETY: the game's own shader, number and place.
        unsafe {
            if iid.read_unaligned() != WANTED {
                loud_stop("D3DReflect was asked for another interface");
            }
            let found = reflect(bytes(code, size)).unwrap_or_else(|e| loud_stop(&format!("D3DReflect: {e}")));
            // Laid out twice: names are addresses, and the size decides the address.
            let size = lay_out(&found, 0, 0).len();
            let at = object(ctx, ready().reflection, &vec![0; size - 16]);
            let whole = lay_out(&found, at, ready().buffer);
            std::ptr::copy_nonoverlapping(whole[16..].as_ptr(), (at + 16) as *mut u8, size - 16);
            store(out, at);
        }
        S_OK
    }
}

pub static FUNCTIONS: &[HostFunction] =
    host_table! { "D3DCOMPILER_47.dll": D3DCompile, D3DGetInputSignatureBlob, D3DReflect };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halo_2_hears_that_a_missing_text_did_not_compile() {
        let nothing = Ready {
            texts: TextShaders::default(),
            blob: 0,
            reflection: 0,
            buffer: 0,
        };
        assert!(READY.set(nothing).is_ok());
        assert!(OTHERWISE.set(|_, _, _| None).is_ok());
        let mut stack = vec![0u128; 1024];
        let mut ctx = GuestCtx {
            rsp: stack.as_mut_ptr_range().end as u64,
            ..Default::default()
        };
        let source = b"float4 fill;";
        let one = [c"GLT_FOG".as_ptr() as u64, c"1".as_ptr() as u64, 0, 0];
        let (mut out, mut errors) = (u64::MAX, u64::MAX);
        let args = [
            source.as_ptr() as u64,
            source.len() as u64,
            0,
            one.as_ptr() as u64,
            1,
            c"main".as_ptr() as u64,
            c"vs_5_0".as_ptr() as u64,
            0,
            0,
            &raw mut out as u64,
            &raw mut errors as u64,
        ];
        let compile = &FUNCTIONS[0];
        assert_eq!(compile.name, "D3DCompile");
        // SAFETY: a stack with room, and texts and places that outlive the call.
        let answer = unsafe { call_guest(&raw mut ctx, compile.call, &args) };
        assert_eq!((answer as u32, out, errors), (FAILED, 0, 0));
    }
}

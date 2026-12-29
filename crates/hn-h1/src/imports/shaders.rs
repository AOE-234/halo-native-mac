//! CE's nine fixed input-layout probes (0xbf6c18), and the four reflection
//! methods called at 0x22bf48–0x22bfbb. No compiler or driver calls.
use super::*;
use hn_abi::ImageLoader;
use hn_image::Loader;
use hn_shaders::{
    reflect::{Reflection, reflect},
    texts::{Record, Request, TextShaders, listed, with_macros},
};
use std::{ffi::CStr, sync::OnceLock};
static TEXTS: OnceLock<TextShaders> = OnceLock::new();
/// Set by a run that records what is missing and cannot pass, and by a match that goes on without it: CE accepts that a
/// variant does not compile (0x22cb5f). Otherwise an unknown text stops the program.
pub static OTHERWISE: OnceLock<Record> = OnceLock::new();
/// The nine probes, and the compiled variants that the game's own cache lacks.
pub fn configure(bytes: &[u8]) -> Result<(), String> {
    let t = TextShaders::read(bytes)?;
    if t.len() < 9 {
        return Err("CE expects its nine shader probes".into());
    }
    TEXTS
        .set(t)
        .map_err(|_| "CE text table already installed".into())
}
const INVALID: u32 = 0x80070057;
const FAILED: u32 = 0x80004005;
const NO_INTERFACE: u32 = 0x80004002;
const IUNKNOWN: [u32; 4] = [0, 0, 0xc0, 0x46000000];
const BLOB: [u32; 4] = [0x8ba5fb08, 0x40e25195, 0x980d58ac, 0x02013a9c];
const REFLECT: [u32; 4] = [0x8d536ca1, 0x49560cca, 0x697837a8, 0x84557563];
// A single guest allocation owns its method table, descriptors and strings.
#[repr(C)]
struct Object {
    table: u64,
    refs: u32,
    kind: u32,
    size: usize,
    methods: [u64; 22],
}
const PAYLOAD: usize = std::mem::size_of::<Object>();
fn allocate(ctx: *mut GuestCtx, len: usize, methods: &[HostFunction], kind: u32) -> *mut Object {
    let at = shared!(ctx, "ucrtbase", "calloc", &[1, (PAYLOAD + len) as u64]) as *mut Object;
    if !at.is_null() {
        unsafe {
            let obj = &mut *at;
            obj.table = obj.methods.as_ptr() as u64;
            obj.refs = 1;
            obj.kind = kind;
            obj.size = len;
            for (i, p) in obj.methods.iter_mut().enumerate() {
                *p = Loader.address_of(methods.get(i).unwrap_or(&UNSUPPORTED[0]));
            }
        }
    }
    at
}
host_fn! {fn QueryInterface(p:*mut Object,id:*const [u32;4],out:*mut u64)->u32{
 if id.is_null()||out.is_null(){return INVALID}
 unsafe{
 out.write_unaligned(0);
 let id=id.read_unaligned();
 if id!=IUNKNOWN&&id!=if (*p).kind==0{BLOB}else{REFLECT}{return NO_INTERFACE}
 (*p).refs+=1;out.write_unaligned(p as u64);
 }0
}}
host_fn! {fn AddRef(p:*mut Object)->u32{unsafe{(*p).refs+=1;(*p).refs}}}
host_fn! {fn Release[ctx](p:*mut Object)->u32{
 let n=unsafe{(*p).refs-=1;(*p).refs};
 if n==0{shared!(ctx,"ucrtbase","free",&[p as u64]);}n
}}
host_fn! {fn GetBufferPointer(p:*mut Object)->u64{p as u64+PAYLOAD as u64}}
host_fn! {fn GetBufferSize(p:*mut Object)->usize{unsafe{(*p).size}}}
host_fn! {fn Unsupported(){loud_stop("CE shader interface: unsupported method")}}
static UNSUPPORTED: &[HostFunction] = host_table! {"CE.Shader":Unsupported};
static BLOBS: &[HostFunction] =
    host_table! {"CE.Blob":QueryInterface,AddRef,Release,GetBufferPointer,GetBufferSize};
/// The macros of a request, as the engine lists them.
///
/// # Safety
/// The game's own list: pairs of C strings, ended by a null name.
unsafe fn macros(at: u64) -> Vec<String> {
    let word = |p: *const i8| match p.is_null() {
        true => String::new(),
        // SAFETY: the caller's promise.
        false => unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned(),
    };
    let mut found = vec![];
    for i in 0..if at == 0 { 0 } else { 256 } {
        // SAFETY: the caller's promise; the list has not ended yet.
        let [name, value] = unsafe { (at as *const [*const i8; 2]).add(i).read_unaligned() };
        if name.is_null() {
            break;
        }
        found.push(listed(word(name), &word(value)));
    }
    found
}
// Two kinds of text: the nine probes, and variants of the Anniversary shaders that the game's cache lacks. The table has
// both (offline/hn-h1-pipelines). A probe that is not in it always stops the program with its name; a variant does unless
// `OTHERWISE` is set.
host_fn! {fn D3DCompile[ctx](text:*const u8,len:usize,_source:u64,defines:u64,include:u64,entry:*const i8,profile:*const i8,flags:u32,flags2:u32,out:*mut u64,errors:*mut u64)->u32{
 if !errors.is_null(){unsafe{errors.write_unaligned(0)}}
 if out.is_null()||text.is_null()||entry.is_null()||profile.is_null()||len>1<<20{return INVALID}
 unsafe{out.write_unaligned(0)}
 let source=unsafe{std::slice::from_raw_parts(text,len)};
 let (entry,profile)=unsafe{(CStr::from_ptr(entry).to_string_lossy(),CStr::from_ptr(profile).to_string_lossy())};
 let macros=unsafe{macros(defines)};
 let t=TEXTS.get().unwrap_or_else(||loud_stop("CE D3DCompile before its texts"));
 let recorded;
 let code=if defines==0&&include==0{
 if flags!=0x1000||flags2!=0||entry!="main"||profile!="vs_5_0"{loud_stop("CE D3DCompile outside the fixed input-layout route")}
 // The offline grammar encodes this one optimized, constant-returning
 // shader. Its table key is plain, after checking the actual flags above.
 t.require(&Request::plain(source,"vs_5_0"))
 }else{
 let whole=with_macros(source,&macros);
 let request=Request{text:&whole,has_defines:defines!=0,has_include:include!=0,entry:&entry,profile:&profile,flags1:flags,flags2};
 match(t.find(&request),OTHERWISE.get()){
 (Some(code),_)=>code,
 (None,Some(record))=>{let Some(code)=record(&request,source,&macros)else{return FAILED};recorded=code;&recorded[..]}
 (None,None)=>{eprintln!("macros of the text below: {}",macros.join(" "));t.require(&request)}
 }};
 let p=allocate(ctx,code.len(),BLOBS,0);
 if p.is_null(){return 0x8007000e}
 unsafe{p.add(1).cast::<u8>().copy_from_nonoverlapping(code.as_ptr(),code.len());out.write_unaligned(p as u64)};0
}}
const DESC: usize = 160;
const RECORD: usize = 40;
fn describe(ctx: *mut GuestCtx, r: &Reflection) -> *mut Object {
    let n = r.bindings.len() + r.inputs.len() + r.outputs.len();
    let strings = std::iter::once(r.creator.as_str())
        .chain(r.bindings.iter().map(|b| b.name.as_str()))
        .chain(
            r.inputs
                .iter()
                .chain(&r.outputs)
                .map(|p| p.semantic.as_str()),
        );
    let len = DESC + RECORD * n + strings.clone().map(|s| s.len() + 1).sum::<usize>();
    let p = allocate(ctx, len, REFLECTION, 1);
    if p.is_null() {
        return p;
    }
    // SAFETY: description, then n records with a fixed stride, then their
    // nul-terminated strings. calloc supplies padding and terminators.
    unsafe {
        let base = p.add(1).cast::<u8>();
        let mut at = base.add(DESC + RECORD * n);
        for (i, s) in strings.enumerate() {
            let dst = if i == 0 {
                base.add(8)
            } else {
                base.add(DESC + RECORD * (i - 1))
            };
            dst.cast::<u64>().write_unaligned(at as u64);
            at.copy_from_nonoverlapping(s.as_ptr(), s.len());
            at = at.add(s.len() + 1);
        }
        base.cast::<u32>().write(r.version);
        let c = &r.counts;
        let words = [
            r.flags,
            r.buffers.len() as u32,
            r.bindings.len() as u32,
            r.inputs.len() as u32,
            r.outputs.len() as u32,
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
        ];
        base.add(16)
            .cast::<u32>()
            .copy_from_nonoverlapping(words.as_ptr(), words.len());
        base.add(156).cast::<u32>().write(c.texture_store);
        for (i, b) in r.bindings.iter().enumerate() {
            let words = [
                b.kind,
                b.point,
                b.count,
                b.flags,
                b.returns,
                b.dimension,
                b.samples,
            ];
            base.add(DESC + i * RECORD + 8)
                .cast::<u32>()
                .copy_from_nonoverlapping(words.as_ptr(), words.len());
        }
        for (i, s) in r.inputs.iter().chain(&r.outputs).enumerate() {
            let words = [
                s.index,
                s.system_value,
                s.component,
                s.register,
                u32::from(s.mask) | (u32::from(s.used) << 8),
            ];
            base.add(DESC + (i + r.bindings.len()) * RECORD + 8)
                .cast::<u32>()
                .copy_from_nonoverlapping(words.as_ptr(), words.len());
        }
    }
    p
}
fn record(p: *const Object, index: u32, out: *mut u8, kind: usize) -> u32 {
    if out.is_null() {
        return INVALID;
    }
    unsafe {
        let base = p.add(1).cast::<u8>();
        let counts = base.add(24).cast::<[u32; 3]>().read();
        if index >= counts[kind] {
            return INVALID;
        }
        let n = index as usize + counts[..kind].iter().map(|&x| x as usize).sum::<usize>();
        if DESC + (n + 1) * RECORD > (*p).size {
            return INVALID;
        }
        out.copy_from_nonoverlapping(base.add(DESC + n * RECORD), RECORD);
    }
    0
}
host_fn! {fn GetDesc(p:*const Object,out:*mut u8)->u32{
 if out.is_null(){return INVALID}
 unsafe{out.copy_from_nonoverlapping(p.add(1).cast(),DESC)};0
}}
host_fn! {fn GetResourceBindingDesc(p:*const Object,i:u32,out:*mut u8)->u32{record(p,i,out,0)}}
host_fn! {fn GetInputParameterDesc(p:*const Object,i:u32,out:*mut u8)->u32{record(p,i,out,1)}}
host_fn! {fn GetOutputParameterDesc(p:*const Object,i:u32,out:*mut u8)->u32{record(p,i,out,2)}}
static REFLECTION: &[HostFunction] = host_table! {"CE.Reflection":QueryInterface,AddRef,Release,GetDesc,Unsupported,Unsupported,GetResourceBindingDesc,GetInputParameterDesc,GetOutputParameterDesc};
host_fn! {fn D3DReflect[ctx](data:*const u8,n:usize,iid:*const [u32;4],out:*mut u64)->u32{
 if data.is_null()||out.is_null()||iid.is_null()||n>64<<20{return INVALID}
 unsafe{out.write_unaligned(0)}
 if unsafe{iid.read_unaligned()}!=REFLECT{return NO_INTERFACE}
 let r=reflect(unsafe{std::slice::from_raw_parts(data,n)}).unwrap_or_else(|e|loud_stop(&format!("CE D3DReflect: {e}")));
 let p=describe(ctx,&r);if p.is_null(){return 0x8007000e}
 unsafe{out.write_unaligned(p as u64)};0
}}
pub(super) static FUNCTIONS: &[HostFunction] =
    host_table! {"d3dcompiler_47.dll":D3DCompile,D3DReflect};

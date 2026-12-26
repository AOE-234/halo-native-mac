//! The classic engines allocate a pool of deferred contexts even on a
//! device without driver command lists. Keep their identities, references
//! and device lifetimes distinct. Never forward deferred calls to the
//! immediate context. Stop by name at any unsupported recording operation.
use hn_abi::{
    GuestCtx, ImageLoader, Win32Host, hooks::call_guest_at, host_fn, host_table, loud_stop,
    memory::Protection,
};
use hn_image::Loader;
use hn_win32::Windows;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};
static TABLE: OnceLock<u64> = OnceLock::new();
struct Context {
    refs: u32,
    device: u64,
    commands: Vec<Arc<Command>>,
    /// Dynamic buffers written on this context: their memory and size.
    mapped: BTreeMap<u64, (u64, usize)>,
}
enum Command {
    /// The whole of a dynamic buffer, after one Map and Unmap.
    Write {
        to: u64,
        bytes: Vec<u8>,
    },
    Call(Recorded),
    ClearState,
    Upload {
        to: u64,
        part: u32,
        bounds: Option<[u32; 6]>,
        bytes: Vec<u8>,
        row: u32,
        slice: u32,
    },
}
host_fn! {fn ClearState(this:u64){context(this,|c|c.commands.push(Arc::new(Command::ClearState)));}}
static POOL: Mutex<BTreeMap<u64, Context>> = Mutex::new(BTreeMap::new());
fn context<T>(at: u64, op: impl FnOnce(&mut Context) -> T) -> T {
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    let c = pool
        .get_mut(&at)
        .unwrap_or_else(|| loud_stop("released deferred context"));
    let result = op(c);
    if c.refs == 0 {
        pool.remove(&at);
    }
    result
}
fn device_ref(ctx: *mut GuestCtx, device: u64, index: usize) {
    // SAFETY: the live device owns a standard IUnknown table. The caller
    // keeps a reference over creation, the context until its last Release.
    unsafe {
        let table = (device as *const *const u64).read_unaligned();
        call_guest_at(ctx, table.add(index).read_unaligned(), &[device]);
    }
}
host_fn! {fn AddRef(this:u64)->u32{context(this,|c|{c.refs+=1;c.refs})}}
host_fn! {fn Release[ctx](this:u64)->u32{
    let (n,device,commands,mapped)=context(this,|c|{c.refs-=1;let last=c.refs==0;(c.refs,c.device,if last{std::mem::take(&mut c.commands)}else{vec![]},if last{std::mem::take(&mut c.mapped)}else{BTreeMap::new()})});
    if n==0{
        free_mapped(mapped);
        for cmd in commands{ match &*cmd {Command::Upload{to,..}|Command::Write{to,..}=>device_ref(ctx,*to,2),Command::Call(c)=>c.refs(ctx,2),Command::ClearState=>{}} }
        Windows.free(this).unwrap_or_else(|e|loud_stop(&e.0));
        device_ref(ctx,device,2);
    }
    n
}}
host_fn! {fn GetDevice[ctx](this:u64,out:*mut u64){
    if !out.is_null(){
        let device=context(this,|c|c.device);
        device_ref(ctx,device,1);
        unsafe{out.write_unaligned(device)};
    }
}}
host_fn! {fn GetType(_this:u64)->u32{1}}
host_fn! {fn GetContextFlags(_this:u64)->u32{0}}
fn allocate(len: u64) -> u64 {
    Windows
        .allocate(None, len, Protection::ReadWrite)
        .unwrap_or_else(|e| loud_stop(&e.0))
        .address
}
fn table() -> u64 {
    let mut methods=host_table!{"DeferredContext":;unfinished:
    QueryInterface, AddRef, Release, GetDevice,
    GetPrivateData, SetPrivateData, SetPrivateDataInterface,
    VSSetConstantBuffers, PSSetShaderResources, PSSetShader,
    PSSetSamplers, VSSetShader, DrawIndexed, Draw, Map, Unmap,
    PSSetConstantBuffers, IASetInputLayout, IASetVertexBuffers,
    IASetIndexBuffer, DrawIndexedInstanced, DrawInstanced,
    GSSetConstantBuffers, GSSetShader, IASetPrimitiveTopology,
    VSSetShaderResources, VSSetSamplers, Begin, End, GetData,
    SetPredication, GSSetShaderResources, GSSetSamplers,
    OMSetRenderTargets, OMSetRenderTargetsAndUnorderedAccessViews, OMSetBlendState,
    OMSetDepthStencilState, SOSetTargets, DrawAuto, DrawIndexedInstancedIndirect,
    DrawInstancedIndirect, Dispatch, DispatchIndirect, RSSetState,
    RSSetViewports, RSSetScissorRects, CopySubresourceRegion,
    CopyResource, UpdateSubresource, CopyStructureCount,
    ClearRenderTargetView, ClearUnorderedAccessViewUint, ClearUnorderedAccessViewFloat,
    ClearDepthStencilView, GenerateMips, SetResourceMinLOD,
    GetResourceMinLOD, ResolveSubresource, ExecuteCommandList, HSSetShaderResources,
    HSSetShader, HSSetSamplers, HSSetConstantBuffers, DSSetShaderResources,
    DSSetShader, DSSetSamplers, DSSetConstantBuffers, CSSetShaderResources,
    CSSetUnorderedAccessViews, CSSetShader, CSSetSamplers,
    CSSetConstantBuffers, VSGetConstantBuffers, PSGetShaderResources, PSGetShader,
    PSGetSamplers, VSGetShader, PSGetConstantBuffers, IAGetInputLayout, IAGetVertexBuffers,
    IAGetIndexBuffer, GSGetConstantBuffers, GSGetShader, IAGetPrimitiveTopology, VSGetShaderResources,
    VSGetSamplers, GetPredication, GSGetShaderResources, GSGetSamplers, OMGetRenderTargets,
    OMGetRenderTargetsAndUnorderedAccessViews, OMGetBlendState, OMGetDepthStencilState, SOGetTargets,
    RSGetState, RSGetViewports, RSGetScissorRects, HSGetShaderResources, HSGetShader, HSGetSamplers,
    HSGetConstantBuffers, DSGetShaderResources, DSGetShader, DSGetSamplers, DSGetConstantBuffers,
    CSGetShaderResources, CSGetUnorderedAccessViews, CSGetShader, CSGetSamplers, CSGetConstantBuffers,
    ClearState, Flush, GetType, GetContextFlags, FinishCommandList,
    }.to_vec();
    let public = hn_d3d11::com::tables();
    let names = &public[1];
    if names.len() != methods.len()
        || names.iter().zip(&methods).any(|((name, _), method)| {
            name.strip_prefix("ID3D11DeviceContext::") != Some(method.name)
        })
    {
        loud_stop("deferred context method order changed");
    }
    for f in host_table! {"DeferredContext":QueryInterface,AddRef,Release,GetDevice,GetType,GetContextFlags,ClearState,Map,Unmap,UpdateSubresource,FinishCommandList}
    {
        let entry = methods
            .iter_mut()
            .find(|m| m.name == f.name)
            .unwrap_or_else(|| loud_stop("unknown deferred method"));
        *entry = *f;
    }
    bind_calls(&mut methods);
    let address = allocate(methods.len() as u64 * 8);
    // SAFETY: one newly allocated pointer per verified slot.
    for (i, method) in methods.iter().enumerate() {
        unsafe {
            (address as *mut u64)
                .add(i)
                .write(Loader.address_of(method));
        }
    }
    address
}
host_fn! {pub fn create[ctx](device:u64,flags:u32,out:*mut u64)->u32{
    if flags!=0||out.is_null(){return 0x80070057;}
    let methods=*TABLE.get_or_init(table);
    let at=allocate(8);
    device_ref(ctx,device,1);
    POOL.lock().unwrap_or_else(|e|e.into_inner()).insert(at,Context{refs:1,device,commands:Vec::new(),mapped:BTreeMap::new()});
    // SAFETY: a fresh guest object and the caller's output pointer.
    unsafe{(at as *mut u64).write(methods);out.write_unaligned(at);}
    0
}}

// ID3D11Resource::GetType and {Buffer,Texture2D,Texture3D}::GetDesc
// occupy slots 7 and 10 respectively on each supported resource.
fn upload_len(
    ctx: *mut GuestCtx,
    to: u64,
    part: u32,
    bounds: Option<[u32; 6]>,
    row: u32,
    slice: u32,
) -> Result<usize, String> {
    if to == 0 {
        return Err("null destination".into());
    }
    let mut dimension = 0u32;
    let mut desc = [0u32; 11];
    // SAFETY: both results fit in the local stack objects. Both calls
    // are synchronous and take a borrowed reference.
    unsafe {
        let table = (to as *const *const u64).read_unaligned();
        call_guest_at(
            ctx,
            table.add(7).read_unaligned(),
            &[to, (&raw mut dimension) as u64],
        );
        call_guest_at(
            ctx,
            table.add(10).read_unaligned(),
            &[to, desc.as_mut_ptr() as u64],
        );
    }
    if dimension == 1 {
        let [start, _, _, end, _, _] = bounds.unwrap_or([0, 0, 0, desc[0], 1, 1]);
        if part != 0 || end > desc[0] {
            return Err("bad buffer range".into());
        }
        return Ok(end.saturating_sub(start) as usize);
    }
    let (mips, layers, depth) = match dimension {
        3 => (desc[2], desc[3], 1),
        4 => (desc[3], 1, desc[2]),
        _ => return Err("unknown texture dimension".into()),
    };
    if mips == 0 || mips > 32 || part >= mips.saturating_mul(layers) {
        return Err("bad mip level".into());
    }
    let size = |n: u32| (n >> (part % mips)).max(1);
    let (w, h, d) = (size(desc[0]), size(desc[1]), size(depth));
    let [x, y, z, r, b, k] = bounds.unwrap_or([0, 0, 0, w, h, d]);
    if x >= r || y >= b || z >= k {
        return Ok(0);
    }
    if r > w || b > h || k > d {
        return Err("box exceeds texture".into());
    }
    let format = hn_d3d11::formats::texture_format(desc[4], false)?;
    let (width, rows) = format.rows((r - x) as usize, (b - y) as usize);
    let plane = (rows - 1) * (row as usize) + width;
    if (row as usize) < width || (k - z > 1 && (slice as usize) < plane) {
        return Err("short texture pitch".into());
    }
    Ok((k - z - 1) as usize * slice as usize + plane)
}
host_fn! {fn UpdateSubresource[ctx](this:u64,to:u64,part:u32,region:*const [u32;6],data:*const u8,row:u32,slice:u32){
    let bounds=(!region.is_null()).then(||unsafe{region.read_unaligned()});
    let n=upload_len(ctx,to,part,bounds,row,slice).unwrap_or_else(|e|loud_stop(&format!("deferred UpdateSubresource: {e}")));
    if n==0{return;}
    if data.is_null()||n>512*1024*1024{loud_stop("invalid deferred upload");}
    // SAFETY: the source and box need only be live for this call.
    let bytes=unsafe{std::slice::from_raw_parts(data,n)}.to_vec();
    device_ref(ctx,to,1);
    context(this,|c|c.commands.push(Arc::new(Command::Upload{to,part,bounds,bytes,row,slice})));
}}
fn free_mapped(mapped: BTreeMap<u64, (u64, usize)>) {
    for (at, _) in mapped.into_values() {
        Windows.free(at).unwrap_or_else(|e| loud_stop(&e.0));
    }
}
// A command list needs WRITE_DISCARD at a buffer's first Map and may then
// use WRITE_NO_OVERWRITE. The game gets memory of ours, and every Unmap
// records all of it, so that draws between two writes each see their own.
host_fn! {fn Map[ctx](this:u64,to:u64,part:u32,kind:u32,flags:u32,out:*mut u64)->u32{
    if flags!=0||part!=0||out.is_null(){loud_stop("deferred Map with flags, parts or nothing to fill in");}
    let old=context(this,|c|c.mapped.get(&to).copied());
    let (at,len)=match (kind,old){
        (4|5,Some(old))=>old,
        (4,None)=>{
            let mut dimension=0u32;
            // SAFETY: ID3D11Resource::GetType fills in one number.
            unsafe{
                let table=(to as *const *const u64).read_unaligned();
                call_guest_at(ctx,table.add(7).read_unaligned(),&[to,(&raw mut dimension) as u64]);
            }
            if dimension!=1{loud_stop("deferred Map of a texture");}
            let len=upload_len(ctx,to,0,None,0,0).unwrap_or_else(|e|loud_stop(&format!("deferred Map: {e}")));
            let new=(allocate(len as u64),len);
            context(this,|c|c.mapped.insert(to,new));
            new
        }
        _=>loud_stop(&format!("deferred Map of kind {kind}")),
    };
    // SAFETY: D3D11_MAPPED_SUBRESOURCE: a pointer and two pitches.
    unsafe{
        out.write_unaligned(at);
        out.add(1).write_unaligned(len as u64|(len as u64)<<32);
    }
    0
}}
host_fn! {fn Unmap[ctx](this:u64,to:u64,_part:u32){
    let (at,len)=context(this,|c|c.mapped.get(&to).copied()).unwrap_or_else(||loud_stop("deferred Unmap without Map"));
    // SAFETY: memory of this size from Map, and the game is done writing.
    let bytes=unsafe{std::slice::from_raw_parts(at as *const u8,len)}.to_vec();
    device_ref(ctx,to,1);
    context(this,|c|c.commands.push(Arc::new(Command::Write{to,bytes})));
}}
fn list_table() -> u64 {
    let mut methods=host_table!{"CommandList":;unfinished:QueryInterface,AddRef,Release,GetDevice,GetPrivateData,SetPrivateData,SetPrivateDataInterface,GetContextFlags}.to_vec();
    for f in host_table! {"CommandList":AddRef,Release,GetDevice,GetContextFlags} {
        let entry = methods
            .iter_mut()
            .find(|m| m.name == f.name)
            .unwrap_or_else(|| loud_stop("unknown command list method"));
        *entry = *f;
    }
    let at = allocate(8 * methods.len() as u64);
    for (i, f) in methods.iter().enumerate() {
        unsafe {
            (at as *mut u64).add(i).write(Loader.address_of(f));
        }
    }
    at
}
static LIST: OnceLock<u64> = OnceLock::new();
host_fn! {fn FinishCommandList[ctx](this:u64,restore:u32,out:*mut u64)->u32{
    if out.is_null(){return 0x80070057;}
    if restore!=0 {loud_stop("FinishCommandList with deferred state restoration");}
    let (device,commands,mapped)=context(this,|c|(c.device,std::mem::take(&mut c.commands),std::mem::take(&mut c.mapped)));
    free_mapped(mapped);
    let methods=*LIST.get_or_init(list_table);
    let at=allocate(8);
    device_ref(ctx,device,1);
    POOL.lock().unwrap_or_else(|e|e.into_inner()).insert(at,Context{refs:1,device,commands,mapped:BTreeMap::new()});
    unsafe{(at as *mut u64).write(methods);out.write_unaligned(at);}
    0
}}
host_fn! {pub fn execute[ctx](this:u64,list:u64,restore:u32){
    if list==0||LIST.get().copied()!=Some(unsafe{(list as *const u64).read_unaligned()}){loud_stop("unexpected command list");}
    let commands=context(list,|c|c.commands.clone());
    let table=unsafe{(this as *const *const u64).read_unaligned()};
    if restore!=0 && commands.iter().any(|c|matches!(&**c,Command::Call(_))){loud_stop("ExecuteCommandList with immediate state restoration");}
    if restore==0{unsafe{call_guest_at(ctx,table.add(110).read_unaligned(),&[this]);}}
    for cmd in commands {
        match &*cmd {
           Command::Call(c)=>c.play(ctx,this,table),
           Command::ClearState if restore==0=>unsafe{call_guest_at(ctx,table.add(110).read_unaligned(),&[this]);},
           _=>{}
        }
        if let Command::Write{to,bytes}=&*cmd{
            let mut place=[0u64;2];
            // SAFETY: ID3D11DeviceContext::Map with WRITE_DISCARD, and Unmap, of a buffer that is at least this long.
            unsafe{
                let failed=call_guest_at(ctx,table.add(14).read_unaligned(),&[this,*to,0,4,0,place.as_mut_ptr() as u64]) as u32;
                if failed!=0||place[0]==0{loud_stop("Map of a buffer from a command list");}
                (place[0] as *mut u8).copy_from_nonoverlapping(bytes.as_ptr(),bytes.len());
                call_guest_at(ctx,table.add(15).read_unaligned(),&[this,*to,0]);
            }
        }
        if let Command::Upload{to,part,bounds,bytes,row,slice}=&*cmd{
            let region=bounds.as_ref().map_or(0,|v|v.as_ptr() as u64);
            // ID3D11DeviceContext::UpdateSubresource. The list still
            // holds both the resource and its private copy of the bytes.
            unsafe{call_guest_at(ctx,table.add(48).read_unaligned(),&[this,*to,*part as u64,region,bytes.as_ptr() as u64,*row as u64,*slice as u64]);}
        }
    }
    if restore==0{unsafe{call_guest_at(ctx,table.add(110).read_unaligned(),&[this]);}}
}}

// Every pointer argument in a supported command is either a retained COM
// reference or a copy of its entire input array. No caller stack addresses
// survive the call. In particular all references precede a possible Release
// by the game, and remain valid across repeated list execution.
struct Recorded {
    slot: usize,
    args: Vec<u64>,
    objects: Vec<u64>,
    storage: Vec<Vec<u64>>,
}
impl Recorded {
    fn refs(&self, ctx: *mut GuestCtx, op: usize) {
        for &obj in &self.objects {
            if obj != 0 {
                device_ref(ctx, obj, op);
            }
        }
    }
    fn data(&mut self, index: usize, bytes: usize, objects: bool) {
        let at = self.args[index];
        if bytes == 0 {
            self.args[index] = 0;
            return;
        }
        if at == 0 || bytes > 4096 {
            loud_stop("invalid deferred array");
        }
        let mut copy = vec![0u64; bytes.div_ceil(8)];
        // SAFETY: the array length is taken from its D3D11 method's count.
        unsafe {
            (at as *const u8).copy_to_nonoverlapping(copy.as_mut_ptr().cast(), bytes);
        }
        if objects {
            self.objects.extend_from_slice(&copy);
        }
        self.args[index] = copy.as_ptr() as u64;
        self.storage.push(copy);
    }
    fn play(&self, ctx: *mut GuestCtx, this: u64, table: *const u64) {
        let mut args = self.args.clone();
        args[0] = this;
        // SAFETY: table order checked at creation. ClearDepthStencilView
        // passes its depth float in XMM3 rather than an integer register.
        unsafe {
            if self.slot == 53 {
                (*ctx).xmm[3].0[0] = args[3];
            }
            call_guest_at(ctx, table.add(self.slot).read_unaligned(), &args);
        }
    }
}
unsafe extern "C-unwind" fn record<const SLOT: usize, const N: usize>(ctx: *mut GuestCtx) {
    // SAFETY: each signature below counts 'this' in N. Take every argument
    // before calling AddRef, which can change the argument registers.
    let mut reader = unsafe { hn_abi::ArgReader::new(ctx, 0) };
    let args: Vec<u64> = (0..N)
        .map(|i| unsafe {
            if SLOT == 53 && i == 3 {
                reader.next::<f32>().to_bits() as u64
            } else {
                reader.next::<u64>()
            }
        })
        .collect();
    let this = args[0];
    let mut c = Recorded {
        slot: SLOT,
        args,
        objects: vec![],
        storage: vec![],
    };
    let n = |v: u64| v as u32 as usize;
    match SLOT {
        7 | 8 | 10 | 16 | 22 | 25 | 26 | 31 | 32 | 59 | 61 | 62 | 63 | 65 | 66 | 67 | 70 | 71 => {
            c.data(3, n(c.args[2]) * 8, true)
        }
        9 | 11 | 23 | 60 | 64 | 69 => {
            if n(c.args[3]) != 0 {
                loud_stop("deferred shader class instances");
            }
            c.args[2] = 0;
            c.objects.push(c.args[1]);
        }
        17 | 19 | 27 | 28 | 30 | 36 | 43 | 53 | 54 => c.objects.push(c.args[1]),
        18 => {
            let count = n(c.args[2]);
            c.data(3, count * 8, true);
            c.data(4, count * 4, false);
            c.data(5, count * 4, false);
        }
        33 => {
            c.data(2, n(c.args[1]) * 8, true);
            c.objects.push(c.args[3]);
        }
        35 | 50 => {
            c.objects.push(c.args[1]);
            if c.args[2] != 0 || SLOT == 50 {
                c.data(2, 16, false);
            }
        }
        44 | 45 => c.data(2, n(c.args[1]) * if SLOT == 44 { 24 } else { 16 }, false),
        46 => {
            c.objects.extend([c.args[1], c.args[6]]);
            if c.args[8] != 0 {
                c.data(8, 24, false);
            }
        }
        47 => c.objects.extend([c.args[1], c.args[2]]),
        68 => {
            c.data(3, n(c.args[2]) * 8, true);
            if c.args[4] != 0 {
                c.data(4, n(c.args[2]) * 4, false);
            }
        }
        12 | 13 | 20 | 21 | 24 | 41 => {}
        _ => loud_stop("unknown deferred command"),
    }
    c.refs(ctx, 1);
    context(this, |pool| pool.commands.push(Arc::new(Command::Call(c))));
    unsafe {
        hn_abi::finish(ctx, ());
    }
}
fn bind_calls(methods: &mut [hn_abi::HostFunction]) {
    macro_rules! set {($($slot:literal:$name:ident/$argc:literal),+ $(,)?)=>{$({
        let method=&mut methods[$slot];
        if method.name!=stringify!($name){loud_stop("deferred command slot changed");}
        method.call=record::<$slot,$argc>;
        method.finished=true;
    })+};}
    set! {
        7:VSSetConstantBuffers/4,8:PSSetShaderResources/4,9:PSSetShader/4,10:PSSetSamplers/4,11:VSSetShader/4,
        12:DrawIndexed/4,13:Draw/3,16:PSSetConstantBuffers/4,17:IASetInputLayout/2,18:IASetVertexBuffers/6,
        19:IASetIndexBuffer/4,20:DrawIndexedInstanced/6,21:DrawInstanced/5,22:GSSetConstantBuffers/4,
        23:GSSetShader/4,24:IASetPrimitiveTopology/2,25:VSSetShaderResources/4,26:VSSetSamplers/4,
        27:Begin/2,28:End/2,30:SetPredication/3,31:GSSetShaderResources/4,32:GSSetSamplers/4,
        33:OMSetRenderTargets/4,35:OMSetBlendState/4,36:OMSetDepthStencilState/3,41:Dispatch/4,
        43:RSSetState/2,44:RSSetViewports/3,45:RSSetScissorRects/3,46:CopySubresourceRegion/9,
        47:CopyResource/3,50:ClearRenderTargetView/3,53:ClearDepthStencilView/5,54:GenerateMips/2,
        59:HSSetShaderResources/4,60:HSSetShader/4,61:HSSetSamplers/4,62:HSSetConstantBuffers/4,
        63:DSSetShaderResources/4,64:DSSetShader/4,65:DSSetSamplers/4,66:DSSetConstantBuffers/4,
        67:CSSetShaderResources/4,68:CSSetUnorderedAccessViews/5,69:CSSetShader/4,70:CSSetSamplers/4,71:CSSetConstantBuffers/4,
    }
}

// Same 11.0 interfaces as hn-d3d11::com::What::Context, including the
// shared IUnknown identity. This driver exposes no annotation interface.
host_fn! {fn QueryInterface(this:u64,iid:*const [u8;16],out:*mut u64)->u32{
    if out.is_null()||iid.is_null(){return 0x80004003;}
    let wanted=unsafe{iid.read_unaligned()};
    const UNKNOWN:[u8;16]=[0,0,0,0,0,0,0,0,0xc0,0,0,0,0,0,0,0x46];
    const CHILD:[u8;16]=[0xc8,0xe5,0x41,0x18,0xb0,0x16,0x9b,0x48,0xbc,0xc8,0x44,0xcf,0xb0,0xd5,0xde,0xae];
    const CONTEXT:[u8;16]=[0x6c,0xa9,0xbf,0xc0,0x89,0xe0,0xfb,0x44,0x8e,0xaf,0x26,0xf8,0x79,0x61,0x90,0xda];
    if !matches!(wanted,UNKNOWN|CHILD|CONTEXT){
        unsafe{out.write_unaligned(0)};
        return 0x80004002;
    }
    context(this,|c|c.refs+=1);
    unsafe{out.write_unaligned(this);}
    0
}}

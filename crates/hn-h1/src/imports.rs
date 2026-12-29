//! Only the delta from the 403 Halo 3 imports. The seven Bink functions
//! resolve in slot 1, never through fabricated host functions.
use crate::{audio, threads};
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, Win32Host, call_guest, host_fn, host_table, loud_stop,
};
use hn_win32::Windows;
use std::io::Write as _;
use std::sync::OnceLock;

macro_rules! names {
 ($($dll:literal: $($name:literal),*;)+) => { &[$($(HostFunction{
 dll:$dll,name:$name,finished:false,call:{
 unsafe extern "C-unwind" fn missing(_: *mut GuestCtx){ loud_stop(concat!("unfinished CE import ",$dll,"!",$name)) }
 missing
 }
 },)*)+] };
}
include!("names.rs");

fn finished(dll: &str, name: &str) -> GuestFn {
    Windows
        .function(dll, name)
        .filter(|f| f.finished)
        .unwrap_or_else(|| loud_stop(&format!("{dll}!{name} is unavailable")))
        .call
}
/// For a name that is only known while running. It is looked up in the whole table each time.
fn named(ctx: *mut GuestCtx, name: &str, args: &[u64]) -> u64 {
    // SAFETY: only called inside a host function, on the guest stack, holding the turn.
    unsafe { call_guest(ctx, finished("kernel32.dll", name), args) }
}
/// One written call of a Windows function. The table cannot change once an image is loaded, so the place
/// keeps the function it found the first time.
fn at(place: &OnceLock<GuestFn>, ctx: *mut GuestCtx, dll: &str, name: &str, args: &[u64]) -> u64 {
    let f = *place.get_or_init(|| finished(dll, name));
    // SAFETY: only called inside a host function, on the guest stack, holding the turn.
    unsafe { call_guest(ctx, f, args) }
}
// Only fixed names: a place with a changing name would keep the first one.
macro_rules! shared {
    ($ctx:expr, $dll:literal, $name:literal, $args:expr $(,)?) => {{
        static PLACE: std::sync::OnceLock<hn_abi::GuestFn> = std::sync::OnceLock::new();
        $crate::imports::at(&PLACE, $ctx, $dll, $name, $args)
    }};
}
macro_rules! kernel {
    ($ctx:expr, $name:literal, $args:expr $(,)?) => {
        shared!($ctx, "kernel32.dll", $name, $args)
    };
}
use kernel;
host_fn! {fn CreateFiber[ctx](stack:u64,entry:u64,arg:u64)->u64{kernel!(ctx,"CreateFiberEx",&[stack,0,0,entry,arg])}}
host_fn! {fn CreateEventExA[ctx](security:u64,name:u64,flags:u32,_access:u32)->u64{
 kernel!(ctx,"CreateEventA",&[security,(flags&1) as u64,((flags>>1)&1) as u64,name])
}}
host_fn! {fn CreateMutexExA[ctx](security:u64,name:u64,flags:u32,_access:u32)->u64{
 kernel!(ctx,"CreateMutexA",&[security,(flags&1) as u64,name])
}}
host_fn! {fn InitializeCriticalSectionEx[ctx](ptr:u64,spin:u32,_flags:u32)->u32{
 kernel!(ctx,"InitializeCriticalSectionAndSpinCount",&[ptr,spin as u64]) as u32
}}
host_fn! {fn GetFileSize[ctx](file:u64,high:*mut u32)->u32{
 let mut n=0u64;
 if kernel!(ctx,"GetFileSizeEx",&[file,&raw mut n as u64])==0{return u32::MAX}
 if !high.is_null(){unsafe{high.write_unaligned((n>>32) as u32)}}
 n as u32
}}
host_fn! {fn LocalAlloc[ctx](flags:u32,n:u64)->u64{kernel!(ctx,"GlobalAlloc",&[flags as u64,n])}}
host_fn! {fn GlobalSize[ctx](ptr:u64)->u64{
 let heap=kernel!(ctx,"GetProcessHeap",&[]);
 match kernel!(ctx,"HeapSize",&[heap,0,ptr]){u64::MAX=>0,n=>n}
}}
host_fn! {fn GlobalFree[ctx](ptr:u64)->u64{kernel!(ctx,"LocalFree",&[ptr])}}
host_fn! {fn GlobalReAlloc[ctx](ptr:u64,n:u64,flags:u32)->u64{
 if flags&0x80!=0{loud_stop("GlobalReAlloc GMEM_MODIFY")}
 let heap=kernel!(ctx,"GetProcessHeap",&[]);
 let f=if flags&64!=0{8}else{0}|if flags&2==0{16}else{0};
 kernel!(ctx,"HeapReAlloc",&[heap,f,ptr,n])
}}
host_fn! {fn _recalloc[ctx](ptr:u64,count:u64,size:u64)->u64{
 let Some(n)=count.checked_mul(size) else{return 0};
 if ptr==0{return shared!(ctx,"ucrtbase","calloc",&[count,size])}
 if n==0{return shared!(ctx,"ucrtbase","realloc",&[ptr,0])}
 let heap=kernel!(ctx,"GetProcessHeap",&[]);
 kernel!(ctx,"HeapReAlloc",&[heap,8,ptr,n])
}}
host_fn! {fn CoInitialize[ctx](reserved:u64)->u32{shared!(ctx,"ole32.dll","CoInitializeEx",&[reserved,2]) as u32}}
host_fn! {fn GetTickCount64()->u64{hn_win32::tick_count_ms()}}
host_fn! {fn GetProcessAffinityMask[ctx](h:u64,p:*mut u64,s:*mut u64)->u32{
 if h!=u64::MAX||p.is_null()||s.is_null(){kernel!(ctx,"SetLastError",&[6]);return 0}
 let n=std::thread::available_parallelism().map_or(1,usize::from).min(64);
 let mask=u64::MAX>>(64-n);
 unsafe{p.write_unaligned(mask);s.write_unaligned(mask)};1
}}
host_fn! {fn GetDriveTypeA(root:*const u8)->u32{
 if root.is_null(){return 3}
 let path=unsafe{std::ffi::CStr::from_ptr(root.cast())}.to_bytes();
 if path.first().is_some_and(|c|c.eq_ignore_ascii_case(&b'c'))&&path.get(1)==Some(&b':'){3}else{1}
}}
host_fn! {fn OutputDebugStringW(msg:*const u16){
 if !msg.is_null(){let units=unsafe{crate::crt::wide(msg)};let _ = writeln!(std::io::stderr(), "[CE] {}",String::from_utf16_lossy(units));}
}}
host_fn! {fn D3DPERF_SetMarker(_color:u32,_name:u64){/* no performance capture */}}
host_fn! {fn D3DPERF_EndEvent()->i32{-1}}
static KERNEL: &[HostFunction] = host_table! {"kernel32.dll":InitOnceExecuteOnce,CreateFiber,CreateEventExA,CreateMutexExA,InitializeCriticalSectionEx,GetFileSize,LocalAlloc,GlobalSize,GlobalFree,GlobalReAlloc,GetTickCount64,GetProcessAffinityMask,GetDriveTypeA,OutputDebugStringW};
static OLE: &[HostFunction] = host_table! {"ole32.dll":CoInitialize};
static HEAP: &[HostFunction] = host_table! {"api-ms-win-crt-heap-l1-1-0.dll":_recalloc};
static MARKERS: &[HostFunction] = host_table! {"d3d9.dll":D3DPERF_SetMarker,D3DPERF_EndEvent};

fn resolve(wanted: HostFunction, extra: &[HostFunction]) -> HostFunction {
    let dll = wanted.dll;
    // Never install a system network entry point, even from a supplied table.
    if matches!(dll, "ws2_32.dll" | "wsock32.dll" | "wininet.dll") {
        return wanted;
    }
    for part in [
        audio::FUNCTIONS,
        threads::FUNCTIONS,
        KERNEL,
        OLE,
        HEAP,
        MARKERS,
        USER,
        UTILITY,
        paths::KERNEL,
        objects::KERNEL,
        messages::USER,
        startup::PROFILE,
        objects::AFFINITY,
        gdi::BRUSH,
        objects::CRT,
        gdi::GDI,
        gdi::IMAGES,
        security::ADV,
        graphics::DXGI,
        graphics::D3D,
        startup::KERNEL,
        startup::LOCALE,
        startup::WINMM,
        streams::STDIO,
        streams::MORE,
        streams::FILES,
        streams::RUNTIME,
        clock::KERNEL,
        clock::TIME,
        window::USER,
        window::RESOURCES,
        io::KERNEL,
        io::FILES,
        profile::ADV,
        profile::KERNEL,
        profile::TIME,
        paths::FILES,
        paths::STDIO,
        crate::crt::MATH,
        crate::crt::STR,
        crate::crt::CONVERT,
        crate::crt::VCRT,
        crate::crt::TIME,
        extra,
    ] {
        if let Some(f) = part
            .iter()
            .find(|f| f.finished && f.dll.eq_ignore_ascii_case(dll) && f.name == wanted.name)
        {
            return *f;
        }
    }
    Windows
        .function(dll, wanted.name)
        .filter(|f| f.finished)
        .unwrap_or(wanted)
}
/// Call after providing hn-eh, hn-math and the graphics functions. An unresolved
/// import stays marked unfinished and exits by its exact DLL and name.
pub fn functions(extra: &[HostFunction]) -> Vec<HostFunction> {
    if let Some(f) = Windows
        .function("kernel32.dll", "ResumeThread")
        .filter(|f| f.finished)
    {
        threads::resume_with(f.call);
    }
    let mut result: Vec<_> = DELTA
        .iter()
        .chain(FMOD_EXTRA)
        .map(|&f| resolve(f, extra))
        .collect();
    for &(dll, ordinal, name) in ORDINALS {
        let f = result
            .iter()
            .find(|f| f.dll == dll && f.name == name && !f.finished)
            .unwrap_or_else(|| {
                loud_stop(&format!("CE: missing named refusal for {dll}!{ordinal}"))
            });
        result.push(HostFunction {
            name: ordinal,
            ..*f
        });
    }
    result.extend_from_slice(objects::CLOSE);
    result.extend_from_slice(shaders::FUNCTIONS);
    result.extend_from_slice(window::TITLE_READ);
    result.extend_from_slice(acm::ACM);
    result.extend_from_slice(startup::STD);
    result.extend_from_slice(gdi::DELETE);
    result.extend_from_slice(gdi::RELEASE);
    result.extend_from_slice(streams::CLOSE);
    // Bink loads it by name when it makes its own sound (bink2w64 2af49). The function is the same as in the 2.9 that
    // the other engines bring along.
    let create = hn_audio::XAUDIO2_9REDIST
        .iter()
        .find(|f| f.name == "XAudio2Create");
    result.extend(create.map(|&f| HostFunction {
        dll: "XAudio2_8.dll",
        ..f
    }));
    for &f in audio::FUNCTIONS {
        if !result
            .iter()
            .any(|v| v.dll.eq_ignore_ascii_case(f.dll) && v.name == f.name)
        {
            result.push(f);
        }
    }
    result
}

/// Bind after hn-eh is available. Missing exception hooks are a boot error,
/// never a pretend successful setjmp. The caller can supply hn_eh::functions().
pub fn install(extra: &[HostFunction]) -> hn_abi::HostResult<()> {
    let functions = functions(extra);
    for name in ["__intrinsic_setjmp", "longjmp"] {
        if !functions
            .iter()
            .any(|f| f.name == name && f.dll.eq_ignore_ascii_case("vcruntime140.dll") && f.finished)
        {
            return Err(hn_abi::HostError(format!(
                "CE needs hn-eh {name} before loading"
            )));
        }
    }
    // Shared EH and graphics tables also supply imports outside the CE delta.
    // Never forward network or shell overrides.
    let service: Vec<_> = extra
        .iter()
        .copied()
        .filter(|f| {
            f.finished
                && matches!(
                    f.dll.to_ascii_lowercase().as_str(),
                    "kernel32.dll"
                        | "msvcp140.dll"
                        | "vcruntime140.dll"
                        | "d3d11.dll"
                        | "dxgi.dll"
                        | "d3dcompiler_47.dll"
                )
        })
        .collect();
    hn_win32::provide(&service);
    hn_win32::provide(&functions);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    #[test]
    fn inventory() {
        let list = functions(&[]);
        let pairs: BTreeSet<_> = DELTA.iter().map(|f| (f.dll, f.name)).collect();
        assert_eq!(pairs.len(), 294);
        assert_eq!(BINK.len(), 7);
        assert!(
            list.iter()
                .filter(|f| matches!(f.dll, "wsock32.dll" | "ws2_32.dll" | "wininet.dll"))
                .all(|f| !f.finished)
        );
        let done: Vec<_> = list[..DELTA.len()].iter().filter(|f| f.finished).collect();
        println!(
            "CE delta: {} implemented of 294, 7 Bink imports from slot 1",
            done.len()
        );
        for f in list.iter().take(DELTA.len()).filter(|f| !f.finished) {
            println!("open {}!{}", f.dll, f.name);
        }
        assert!(done.iter().any(|f| f.name == "CreateFiber"));
        if let Some(p) = std::env::var_os("HN_CE_INVENTORY") {
            let inv: serde_json::Value =
                serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
            let ce = &inv["inventory"]["modules"]["halo1/halo1.dll"];
            assert_eq!(ce["imports"].as_array().unwrap().len(), 653);
            let delta = &ce["new_beyond_halo3"];
            for (dll, names) in delta["from_windows"].as_object().unwrap() {
                for name in names.as_array().unwrap() {
                    assert!(pairs.contains(&(dll.as_str(), name.as_str().unwrap())));
                }
            }
            assert_eq!(
                delta["from_the_games_own_dlls"]["bink2w64.dll"],
                serde_json::json!(BINK)
            );
            for image in crate::IMAGES {
                let metadata = &inv["inventory"]["modules"][image.path];
                assert_eq!(metadata["sha256"], image.sha256);
                assert_eq!(metadata["size_of_image"], image.size);
            }
        }
    }
}

// Exported by hn-win32 for its own C callers. Calls use its guest dispatcher.
unsafe extern "C-unwind" {
    fn y0_guest_call(ctx: *mut GuestCtx, addr: u64, n: i32, args: *const u64) -> u64;
}
host_fn! {fn bsearch[ctx](key:u64,base:u64,n:u64,width:u64,cmp:u64)->u64{
 if width==0||n.checked_mul(width).and_then(|s|base.checked_add(s)).is_none(){return 0}
 let(mut lo,mut hi)=(0,n);
 while lo<hi{
 let i=lo+(hi-lo)/2;let at=base+width*i;
 let ord=unsafe{y0_guest_call(ctx,cmp,2,[key,at].as_ptr())} as i32;
 match ord.cmp(&0){std::cmp::Ordering::Equal=>return at,std::cmp::Ordering::Less=>hi=i,std::cmp::Ordering::Greater=>lo=i+1}
 }0
}}
host_fn! {fn InitOnceExecuteOnce[ctx](state:*mut u64,init:u64,param:u64,out:*mut u64)->u32{
 if state.is_null()||init==0{return 0}
 // Calls are serialized by hn-turn. A waiter must release the turn while the callback runs.
 loop{
 let word=unsafe{state.read_unaligned()};
 match word&3{
 2=>{if !out.is_null(){unsafe{out.write_unaligned(word&!3)}}return 1}
 0=>break,
 1=>{kernel!(ctx,"Sleep",&[1]);},
 _=>return 0,
 }
 }
 unsafe{
 state.write_unaligned(1);
 let ok=y0_guest_call(ctx,init,3,[state as u64,param,out as u64].as_ptr()) as u32;
 if ok==0{state.write_unaligned(0);return 0}
 let value=if out.is_null(){0}else{out.read_unaligned()};
 if value&3!=0{state.write_unaligned(0);return 0}
 state.write_unaligned(value|2);
 }1
}}
host_fn! {fn GetAsyncKeyState[ctx](i:i32)->u16{shared!(ctx,"user32.dll","GetKeyState",&[i as u64]) as u16}}
host_fn! {fn CharLowerBuffA(p:*mut u8,n:u32)->u32{
 if p.is_null(){return 0}
 unsafe{std::slice::from_raw_parts_mut(p,n as usize)}.make_ascii_lowercase();n
}}
static USER: &[HostFunction] = host_table! {"user32.dll":GetAsyncKeyState,CharLowerBuffA};
static UTILITY: &[HostFunction] = host_table! {"api-ms-win-crt-utility-l1-1-0.dll":bsearch};
mod acm;
mod clock;
mod gdi;
mod graphics;
pub mod host;
mod io;
mod messages;
mod objects;
mod security;
pub mod shaders;
mod startup;
mod streams;
mod window;
fn fail(ctx: *mut GuestCtx, error: u64) -> u32 {
    kernel!(ctx, "SetLastError", &[error]);
    0
}
mod paths;
mod profile;

#[cfg(test)]
mod offline_tests {
    use super::*;
    #[test]
    fn network_stops_by_name() {
        const CHILD: &str = "HN_CE_TEST_REFUSAL";
        if std::env::var_os(CHILD).is_some() {
            let f = functions(&[])
                .into_iter()
                .find(|f| f.dll == "wsock32.dll" && f.name == "#23")
                .unwrap();
            assert!(!f.finished);
            let mut c = GuestCtx::default();
            // The named, unfinished function exits with 70 before reading any arguments.
            unsafe { (f.call)(&mut c) }
            return;
        }
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "imports::offline_tests::network_stops_by_name",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(70));
        assert!(String::from_utf8_lossy(&result.stderr).contains("wsock32.dll!socket"));
    }
}

#[cfg(test)]
mod audit;

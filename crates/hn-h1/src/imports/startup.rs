//! The local process profile. No console, shell, removable drives or external
//! DLL search. Keep guest locale changes away from Darwin's global locale.
use super::*;
use std::{ffi::CStr, sync::OnceLock};
host_fn! {fn GetCommandLineW[ctx]()->u64{
 static LINE:OnceLock<Vec<u16>>=OnceLock::new();
 LINE.get_or_init(||{
 let p=kernel!(ctx,"GetCommandLineA",&[])as *const i8;
 unsafe{CStr::from_ptr(p)}.to_string_lossy().encode_utf16().chain([0]).collect()
 }).as_ptr()as u64
}}
host_fn! {fn RtlPcToFileHeader[ctx](pc:u64,out:*mut u64)->u64{
 let mut module=0u64;
 if kernel!(ctx,"GetModuleHandleExW",&[6,pc,&raw mut module as u64])==0{module=0}
 if !out.is_null(){unsafe{out.write_unaligned(module)}}module
}}
host_fn! {fn GetUserDefaultLCID[ctx]()->u32{
 let mut out=0u32;
 if kernel!(ctx,"GetLocaleInfoEx",&[0,0x20000001,&raw mut out as u64,2])==0{return 0}
 out
}}
fn locale_name(ctx: *mut GuestCtx, id: u32) -> Option<Vec<u16>> {
    let mut name = [0i8; 86];
    let n = kernel!(
        ctx,
        "GetLocaleInfoA",
        &[id.into(), 0x5c, name.as_mut_ptr() as u64, 86],
    ) as usize;
    if !(1..=86).contains(&n) {
        return None;
    }
    Some(name[..n].iter().map(|b| *b as u16).collect())
}
host_fn! {fn IsValidLocale[ctx](id:u32,flags:u32)->u32{
 u32::from(matches!(flags,1|2)&&locale_name(ctx,id).is_some())
}}
host_fn! {fn GetLocaleInfoW[ctx](id:u32,kind:u32,out:u64,n:i32)->i32{
 let Some(name)=locale_name(ctx,id)else{return 0};
 kernel!(ctx,"GetLocaleInfoEx",&[name.as_ptr()as u64,kind.into(),out,n as u64])as i32
}}
host_fn! {fn EnumSystemLocalesW[ctx](callback:u64,flags:u32)->u32{
 if callback==0||flags&!7!=0{return fail(ctx,87)}
 // The locales implemented by the Windows service (c/k32_nls.c).
 for id in [0x409,0x809,0xc09,0x1009,0x407,0x40c,0xc0a,0x80a,0x410,0x416,0x816,0x413,0x419,0x415,0x405,0x41f,0x408,0x41d,0x406,0x414,0x40b,0x411,0x412,0x804,0x404]{
 if locale_name(ctx,id).is_none(){continue}
 let mut s:Vec<u16>=format!("{id:08x}").encode_utf16().chain([0]).collect();
 if unsafe{y0_guest_call(ctx,callback,1,[s.as_mut_ptr()as u64].as_ptr())}as u32==0{break}
 }1
}}
host_fn! {fn CompareStringW[ctx](id:u32,flags:u32,a:*const u16,n:i32,b:*const u16,m:i32)->i32{
 if a.is_null()||b.is_null()||locale_name(ctx,id).is_none(){return 0}
 if flags&!0x08001001!=0{loud_stop("CompareStringW: unsupported collation flags")}
 let units=|p:*const u16,count:i32|unsafe{if count<0{crate::crt::wide(p)}else{std::slice::from_raw_parts(p,count as usize)}};
 let (a,b)=(units(a,n),units(b,m));
 let order=if flags&1!=0{String::from_utf16_lossy(a).to_lowercase().cmp(&String::from_utf16_lossy(b).to_lowercase())}else{a.cmp(b)};
 order as i32+2
}}
host_fn! {fn FormatMessageW[ctx](flags:u32,src:u64,id:u32,lang:u32,out:*mut u16,n:u32,args:u64)->u32{
 if out.is_null(){return fail(ctx,87)}
 if flags&0x2000!=0&&args!=0{loud_stop("FormatMessageW: wide insert arguments")}
 let text=if flags&0x400!=0{paths::narrow(src as *const u16)}else{None};
 let mut buf=[0u8;8192];
 let src=text.as_ref().map_or(src,|s|s.as_ptr()as u64);
 let len=kernel!(ctx,"FormatMessageA",&[(flags&!0x100)as u64,src,id.into(),lang.into(),buf.as_mut_ptr()as u64,8192,args])as usize;
 if len==0||len>=buf.len(){return 0}
 let need=kernel!(ctx,"MultiByteToWideChar",&[0,0,buf.as_ptr()as u64,len as u64+1,0,0]);
 if need==0{return 0}
 let p=if flags&0x100!=0{
 let addr=kernel!(ctx,"GlobalAlloc",&[0,2*need.max(n.into())]);
 if addr==0{return 0}
 unsafe{out.cast::<u64>().write_unaligned(addr)};addr
 }else if u64::from(n)<need{return fail(ctx,122)}else{out as u64};
 kernel!(ctx,"MultiByteToWideChar",&[0,0,buf.as_ptr()as u64,len as u64+1,p,need]).saturating_sub(1)as u32
}}
// The headless GUI process has no Windows console. Redirected standard
// handles still use hn-win32's ordinary ReadFile/WriteFile.
host_fn! {fn AttachConsole[ctx](id:u32)->u32{fail(ctx,if id==u32::MAX{6}else{87})}}
host_fn! {fn FreeConsole[ctx]()->u32{fail(ctx,87)}}
host_fn! {fn GetConsoleCP[ctx]()->u32{fail(ctx,6)}}
host_fn! {fn GetConsoleMode[ctx](_h:u64,_mode:u64)->u32{fail(ctx,6)}}
host_fn! {fn WriteConsoleA[ctx](_h:u64,_p:u64,_n:u32,_done:u64,_reserved:u64)->u32{fail(ctx,6)}}
host_fn! {fn WriteConsoleW[ctx](_h:u64,_p:u64,_n:u32,_done:u64,_reserved:u64)->u32{fail(ctx,6)}}
host_fn! {fn ReadConsoleW[ctx](_h:u64,_p:u64,_n:u32,_done:u64,_reserved:u64)->u32{fail(ctx,6)}}
host_fn! {fn SetConsoleCtrlHandler[ctx](_fn:u64,_add:u32)->u32{fail(ctx,6)}}
// No CD audio device (MCIERR_DEVICE_NOT_INSTALLED / INVALID_DEVICE_ID).
host_fn! {fn mciSendCommandA(_id:u32,cmd:u32,_flags:u64,_params:u64)->u32{
 if cmd==0x803{306}else{257}
}}
host_fn! {fn setlocale(category:i32,name:*const i8)->u64{
 if !(0..=5).contains(&category){return 0}
 if !name.is_null()&&!matches!(unsafe{CStr::from_ptr(name)}.to_bytes(),b"C"|b""|b"POSIX"){return 0}
 c"C".as_ptr()as u64
}}
host_fn! {fn localeconv()->u64{
 // x64 UCRT lconv: ten narrow pointers, eight CHAR_MAX fields, eight wide pointers.
 static CONV:OnceLock<[usize;19]>=OnceLock::new();
 static DOT:[u16;2]=[46,0];
 CONV.get_or_init(||{
 let mut c=[c"".as_ptr()as usize;19];
 c[0]=c".".as_ptr()as usize;c[10]=0x7f7f7f7f7f7f7f7f;
 c[11]=DOT.as_ptr()as usize;c[12..].fill(DOT[1..].as_ptr()as usize);
 c
 }).as_ptr()as u64
}}
pub(super) static KERNEL: &[HostFunction] = host_table! {"kernel32.dll":FormatMessageW,GetCommandLineW,RtlPcToFileHeader,GetUserDefaultLCID,IsValidLocale,GetLocaleInfoW,EnumSystemLocalesW,CompareStringW,AttachConsole,FreeConsole,GetConsoleCP,GetConsoleMode,WriteConsoleA,WriteConsoleW,ReadConsoleW,SetConsoleCtrlHandler};
pub(super) static LOCALE: &[HostFunction] =
    host_table! {"api-ms-win-crt-locale-l1-1-0.dll":setlocale,localeconv};
pub(super) static WINMM: &[HostFunction] = host_table! {"winmm.dll":mciSendCommandA};

unsafe extern "C" {
    fn k32_setenv(name: *const i8, value: *const i8);
}
fn set_env(ctx: *mut GuestCtx, name: *const i8, value: *const i8) -> u32 {
    if name.is_null() {
        return fail(ctx, 87);
    }
    let key = unsafe { CStr::from_ptr(name) }.to_bytes();
    if key.is_empty() || key.contains(&b'=') || key.len() > 32766 {
        return fail(ctx, 87);
    }
    if !value.is_null() && unsafe { CStr::from_ptr(value) }.to_bytes().len() > 32766 {
        return fail(ctx, 87);
    }
    unsafe { k32_setenv(name, value) };
    1
}
host_fn! {fn SetEnvironmentVariableA[ctx](name:*const i8,value:*const i8)->u32{set_env(ctx,name,value)}}
host_fn! {fn SetEnvironmentVariableW[ctx](name:*const u16,value:*const u16)->u32{
 let Some(k)=paths::narrow(name)else{return fail(ctx,87)};
 let v=paths::narrow(value);
 if !value.is_null()&&v.is_none(){return fail(ctx,1113)}
 set_env(ctx,k.as_ptr(),v.as_ref().map_or(std::ptr::null(),|s|s.as_ptr()))
}}
static STANDARD: std::sync::Mutex<[u64; 3]> =
    std::sync::Mutex::new([(-10i64) as u64, (-11i64) as u64, (-12i64) as u64]);
host_fn! {fn SetStdHandle[ctx](index:i32,h:u64)->u32{
 if !(-12..= -10).contains(&index){return fail(ctx,87)}
 STANDARD.lock().unwrap_or_else(|e|e.into_inner())[(-10-index)as usize]=h;1
}}
host_fn! {fn GetStdHandle[ctx](index:i32)->u64{
 if !(-12..= -10).contains(&index){fail(ctx,87);return u64::MAX}
 STANDARD.lock().unwrap_or_else(|e|e.into_inner())[(-10-index)as usize]
}}
// There is no physical loader search: all modules are pre-registered by
// basename. Retain only a normalized virtual search directory.
static DLL_DIR: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);
host_fn! {fn SetDllDirectoryA[ctx](p:*const i8)->u32{
 let dir=if p.is_null(){None}else if unsafe{*p}==0{Some(vec![])}else{
 let Some(s)=paths::full(ctx,p)else{return fail(ctx,123)};
 Some(s)
 };
 *DLL_DIR.lock().unwrap_or_else(|e|e.into_inner())=dir;1
}}
pub(super) static PROFILE: &[HostFunction] = host_table! {"kernel32.dll":SetEnvironmentVariableA,SetEnvironmentVariableW,SetStdHandle,SetDllDirectoryA};
pub(super) static STD: &[HostFunction] = host_table! {"kernel32.dll":GetStdHandle};

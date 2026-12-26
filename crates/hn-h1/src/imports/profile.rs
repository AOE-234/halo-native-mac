//! Share hn-win32's private Windows profile, registry, locale and clock.
use super::*;
use std::{cell::Cell, ffi::CStr};
fn copy_name<T: From<u8>>(
    ctx: *mut GuestCtx,
    bytes: &[u8],
    dest: *mut T,
    size: *mut u32,
    user: bool,
) -> u32 {
    if size.is_null() {
        return 0;
    }
    let n = bytes.len() as u32;
    // SAFETY: Win32 specifies an in/out character count and a buffer of that length.
    unsafe {
        if dest.is_null() || size.read_unaligned() <= n {
            size.write_unaligned(n + 1);
            kernel!(ctx, "SetLastError", &[if user { 122 } else { 111 }]);
            return 0;
        }
        for (i, c) in bytes.iter().copied().chain([0]).enumerate() {
            dest.add(i).write_unaligned(T::from(c));
        }
        size.write_unaligned(n + u32::from(user));
    }
    1
}
host_fn! {fn GetUserNameA[ctx](out:*mut u8,n:*mut u32)->u32{copy_name(ctx,b"Player",out,n,true)}}
host_fn! {fn GetUserNameW[ctx](out:*mut u16,n:*mut u32)->u32{copy_name(ctx,b"Player",out,n,true)}}
host_fn! {fn GetComputerNameA[ctx](out:*mut u8,n:*mut u32)->u32{copy_name(ctx,b"HALO-NATIVE",out,n,false)}}
host_fn! {fn RegOpenKeyA[ctx](h:u64,key:u64,out:u64)->u32{
 shared!(ctx,"advapi32.dll","RegOpenKeyExA",&[h,key,0,0x20019,out]) as u32
}}
host_fn! {fn RegEnumKeyA[ctx](h:u64,i:u32,out:u64,cap:u32)->u32{
 let mut n=cap;
 shared!(ctx,"advapi32.dll","RegEnumKeyExA",&[h,i as u64,out,&raw mut n as u64,0,0,0,0]) as u32
}}
host_fn! {fn GetLengthSid(ptr:*const u8)->u32{
 if ptr.is_null(){return 0}8+4*u32::from(unsafe{ptr.add(1).read()})
}}
host_fn! {fn GetVersionExA[ctx](p:*mut u8)->u32{
 if p.is_null(){return 0}
 let n=unsafe{p.cast::<u32>().read_unaligned()};
 if !matches!(n,148|156){kernel!(ctx,"SetLastError",&[87]);return 0}
 // Same Windows 10 Pro profile as hn-win32/c/advapi.c.
 unsafe{
 p.add(4).write_bytes(0,n as usize-4);
 for (i,x) in [10u32,0,19045,2].into_iter().enumerate(){p.add(4+i*4).cast::<u32>().write_unaligned(x);}
 if n==156{p.add(154).write(1);}
 }1
}}
host_fn! {fn GetConsoleWindow()->u64{0}}
thread_local! {
 static LOCALE:Cell<u32>=const{Cell::new(0)};
 static LOCAL:Cell<[i32;9]>=const{Cell::new([0;9])};
 static CTIME:Cell<[u16;32]>=const{Cell::new([0;32])};
}
fn lcid(ctx: *mut GuestCtx, name: u64) -> u32 {
    let mut s = [0u16; 12];
    let n = kernel!(
        ctx,
        "GetLocaleInfoEx",
        &[name, 1, s.as_mut_ptr() as u64, 12],
    ) as usize;
    if !(2..=s.len()).contains(&n) {
        return 0;
    }
    u32::from_str_radix(&String::from_utf16_lossy(&s[..n - 1]), 16).unwrap_or(0)
}
host_fn! {fn LocaleNameToLCID[ctx](name:u64,_flags:u32)->u32{lcid(ctx,name)}}
host_fn! {fn GetThreadLocale[ctx]()->u32{match LOCALE.get(){0=>lcid(ctx,0),id=>id}}}
host_fn! {fn SetThreadLocale[ctx](id:u32)->u32{
 let mut b=[0u8;16];
 if kernel!(ctx,"GetLocaleInfoA",&[id as u64,1,b.as_mut_ptr() as u64,16])==0{return 0}
 LOCALE.set(id);1
}}
host_fn! {fn _localtime64[ctx](t:u64)->u64{
 let out=LOCAL.with(|x|x.as_ptr() as u64);
 if shared!(ctx,"ucrtbase","_localtime64_s",&[out,t])==0{out}else{0}
}}
fn ctime(text: &[u8]) -> u64 {
    if text.len() >= 32 {
        return 0;
    }
    let mut chars = [0u16; 32];
    for (i, c) in text.iter().enumerate() {
        chars[i] = u16::from(*c)
    }
    CTIME.set(chars);
    CTIME.with(|c| c.as_ptr() as u64)
}
host_fn! {fn _wctime64[ctx](t:u64)->u64{
 let p=shared!(ctx,"ucrtbase","_ctime64",&[t]) as *const i8;
 if p.is_null(){return 0}ctime(unsafe{CStr::from_ptr(p)}.to_bytes())
}}
host_fn! {fn _wasctime(t:*const [i32;9])->u64{
 if t.is_null(){return 0}
 let [sec,min,hour,day,mon,year,weekday,_,_]=unsafe{t.read_unaligned()};
 let Some(d)=["Sun","Mon","Tue","Wed","Thu","Fri","Sat"].get(weekday as usize) else{return 0};
 let Some(m)=["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"].get(mon as usize) else{return 0};
 ctime(format!("{d} {m} {day:02} {hour:02}:{min:02}:{sec:02} {}\n",i64::from(year)+1900).as_bytes())
}}
host_fn! {fn _ftime64(out:*mut u8){
 if out.is_null(){return}
 let Ok(now)=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else{loud_stop("_ftime64: date before 1970")};
 let t=now.as_secs() as i64;
 let mut tm=std::mem::MaybeUninit::<libc::tm>::uninit();
 unsafe{
 if libc::localtime_r(&t,tm.as_mut_ptr()).is_null(){loud_stop("_ftime64: localtime failed")}
 let info=tm.assume_init();
 let dst=info.tm_isdst.max(0) as i16;
 let bias=-(info.tm_gmtoff/60) as i16+60*dst;
 out.cast::<i64>().write_unaligned(t);
 out.add(8).cast::<u16>().write_unaligned(now.subsec_millis() as u16);
 out.add(10).cast::<i16>().write_unaligned(bias);
 out.add(12).cast::<i16>().write_unaligned(dst);
 }
}}
pub(super) static ADV: &[HostFunction] =
    host_table! {"advapi32.dll":GetUserNameA,GetUserNameW,RegOpenKeyA,RegEnumKeyA,GetLengthSid};
pub(super) static KERNEL: &[HostFunction] = host_table! {"kernel32.dll":GetComputerNameA,GetVersionExA,GetConsoleWindow,GetThreadLocale,SetThreadLocale,LocaleNameToLCID};
pub(super) static TIME: &[HostFunction] =
    host_table! {"api-ms-win-crt-time-l1-1-0.dll":_localtime64,_wctime64,_wasctime,_ftime64};

//! CE and FMOD use hn-win32's synchronous file objects, even for OVERLAPPED
//! reads. Only the shared mapper decides what is writable.
use super::*;
use std::ffi::CStr;
unsafe extern "C" {
    fn k32_set_cwd_from_exe(p: *const i8);
    fn k32_to_host(p: *const i8, hp: *mut i8) -> i32;
    fn k32_may_write(hp: *const i8) -> i32;
    fn k32_errno(e: i32) -> u32;
}
fn mapped(p: *const i8) -> Option<[i8; 1024]> {
    let mut buf = [0; 1024];
    (!p.is_null() && unsafe { k32_to_host(p, buf.as_mut_ptr()) } != 0).then_some(buf)
}
fn os_error(ctx: *mut GuestCtx) -> u32 {
    let e = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO);
    fail(ctx, unsafe { k32_errno(e) } as u64)
}
fn cwd(ctx: *mut GuestCtx, p: *const i8) -> u32 {
    let Some(mut name) = paths::full(ctx, p) else {
        return fail(ctx, 123);
    };
    if name.len() > 1018 {
        return fail(ctx, 206);
    }
    let attr = kernel!(ctx, "GetFileAttributesA", &[name.as_ptr() as u64]) as u32;
    if attr == u32::MAX {
        return 0;
    }
    if attr & 16 == 0 {
        return fail(ctx, 267);
    }
    name.pop();
    if name.len() > 3 && name.last() == Some(&b'\\') {
        name.pop();
    }
    name.extend_from_slice(b"\\_\0");
    unsafe { k32_set_cwd_from_exe(name.as_ptr().cast()) };
    1
}
host_fn! {fn SetCurrentDirectoryA[ctx](path:*const i8)->u32{cwd(ctx,path)}}
host_fn! {fn SetCurrentDirectoryW[ctx](p:*const u16)->u32{
 paths::narrow(p).map_or_else(||fail(ctx,123),|s|cwd(ctx,s.as_ptr()))
}}
host_fn! {fn GetDriveTypeW[ctx](p:*const u16)->u32{
 if p.is_null(){return 3}
 paths::narrow(p).map_or(1,|s|unsafe{call_guest(ctx,GetDriveTypeA,&[s.as_ptr() as u64]) as u32})
}}
host_fn! {fn GetFullPathNameW[ctx](path:*const u16,cap:u32,out:*mut u16,part:*mut *mut u16)->u32{
 let Some(bytes)=paths::narrow(path).and_then(|p|paths::full(ctx,p.as_ptr()))else{return fail(ctx,123)};
 let Ok(s)=std::str::from_utf8(&bytes)else{return fail(ctx,1113)};
 let units:Vec<_>=s.encode_utf16().collect();
 if out.is_null()||(cap as usize)<units.len(){return units.len() as u32}
 unsafe{out.copy_from_nonoverlapping(units.as_ptr(),units.len());
 if !part.is_null(){
 let start=units.iter().rposition(|v|*v==92).map_or(0,|n|n+1);
 part.write_unaligned(if start+1==units.len(){std::ptr::null_mut()}else{out.add(start)});
 }}
 units.len() as u32-1
}}
fn find(
    ctx: *mut GuestCtx,
    func: &str,
    path: u64,
    info: u32,
    out: u64,
    search: u32,
    flags: u32,
) -> u64 {
    if info > 1 || search != 0 || flags & !2 != 0 {
        fail(ctx, 87);
        return u64::MAX;
    }
    named(ctx, func, &[path, out])
}
host_fn! {fn FindFirstFileExA[ctx](p:u64,i:u32,out:u64,s:u32,_filter:u64,f:u32)->u64{find(ctx,"FindFirstFileA",p,i,out,s,f)}}
host_fn! {fn FindFirstFileExW[ctx](p:u64,i:u32,out:u64,s:u32,_filter:u64,f:u32)->u64{find(ctx,"FindFirstFileW",p,i,out,s,f)}}
host_fn! {fn OpenFile[ctx](p:*const i8,out:*mut u8,mode:u32)->i32{
 if mode!=0x4000{loud_stop("OpenFile: only OF_EXIST has been observed in CE")}
 if out.is_null(){fail(ctx,87);return -1}
 let Some(name)=paths::full(ctx,p)else{fail(ctx,123);return -1};
 if name.len()>128{fail(ctx,206);return -1}
 let attr=kernel!(ctx,"GetFileAttributesA",&[name.as_ptr() as u64]) as u32;
 let error=if attr==u32::MAX{kernel!(ctx,"GetLastError",&[])as u16}else if attr&16!=0{5}else{0};
 unsafe{out.write_bytes(0,136);out.write(136);out.add(1).write(1);out.add(2).cast::<u16>().write_unaligned(error);
 out.add(8).copy_from_nonoverlapping(name.as_ptr(),name.len())}
 if error!=0{fail(ctx,error as u64);-1}else{1}
}}
host_fn! {fn GetDiskFreeSpaceExA[ctx](path:*const i8,available:*mut u64,total:*mut u64,free:*mut u64)->u32{
 let Some(hp)=mapped(if path.is_null(){c".".as_ptr()}else{path})else{return 0};
 let mut stat=std::mem::MaybeUninit::<libc::statfs>::uninit();
 unsafe{
 if libc::statfs(hp.as_ptr(),stat.as_mut_ptr())!=0{return os_error(ctx)}
 let stat=stat.assume_init();
 for (p,n) in [(available,stat.f_bavail),(total,stat.f_blocks),(free,stat.f_bfree)]{
 if !p.is_null(){p.write_unaligned(n.saturating_mul(u64::from(stat.f_bsize)))}
 }
 }1
}}
host_fn! {fn CopyFileA[ctx](src:*const i8,dst:*const i8,exclusive:u32)->u32{
 let (Some(a),Some(b))=(mapped(src),mapped(dst))else{return fail(ctx,123)};
 if unsafe{k32_may_write(b.as_ptr())}==0{return 0}
 use std::os::unix::{ffi::OsStrExt,fs::{OpenOptionsExt,MetadataExt}};
 let path=|v:&[i8]|std::path::PathBuf::from(std::ffi::OsStr::from_bytes(unsafe{CStr::from_ptr(v.as_ptr())}.to_bytes()));
 let copy=||->std::io::Result<()>{
 let mut input=std::fs::File::open(path(&a))?;
 let mut output=std::fs::OpenOptions::new().write(true).create(true).create_new(exclusive!=0).truncate(false).custom_flags(libc::O_NOFOLLOW).open(path(&b))?;
 let (from,to)=(input.metadata()?,output.metadata()?);
 if !from.is_file()||!to.is_file()||to.nlink()!=1||(from.dev(),from.ino())==(to.dev(),to.ino()){return Err(std::io::Error::from_raw_os_error(libc::EACCES))}
 output.set_len(0)?;
 std::io::copy(&mut input,&mut output)?;
 output.set_modified(from.modified()?)
 };
 match copy(){Ok(())=>1,Err(e)=>fail(ctx,unsafe{k32_errno(e.raw_os_error().unwrap_or(libc::EIO))} as u64)}
}}
host_fn! {fn _chmod[ctx](p:u64,mode:i32)->i32{
 let attr=kernel!(ctx,"GetFileAttributesA",&[p])as u32;
 if attr==u32::MAX{return -1}
 let new=if mode&128==0{attr|1}else{attr&!1};
 if kernel!(ctx,"SetFileAttributesA",&[p,new as u64])==0{-1}else{0}
}}
host_fn! {fn CancelIo[ctx](h:u64)->u32{
 // hn-win32 finishes the issuing thread's read/write before returning to it.
 if objects::file_descriptor(h).is_some(){1}else{fail(ctx,6)}
}}
host_fn! {fn GetOverlappedResult[ctx](h:u64,ov:*const u64,out:*mut u32,wait:u32)->u32{
 if ov.is_null()||out.is_null(){return fail(ctx,87)}
 if objects::file_descriptor(h).is_none(){return fail(ctx,6)}
 let status=||unsafe{ov.read_unaligned() as u32};
 if status()==0x103{
 if wait==0{return fail(ctx,996)}
 let ev=unsafe{ov.add(3).read_unaligned()}&!1;
 if ev==0{return fail(ctx,996)}
 if kernel!(ctx,"WaitForSingleObject",&[ev,u32::MAX as u64])!=0{return 0}
 }
 unsafe{out.write_unaligned(ov.add(1).read_unaligned() as u32)}
 match status(){0=>1,0x103=>fail(ctx,996),0xc0000011=>fail(ctx,38),0xc0000120=>fail(ctx,995),_=>fail(ctx,31)}
}}
host_fn! {fn DeviceIoControl[ctx](h:u64,_code:u32,_input:u64,_input_size:u32,_out:u64,_size:u32,done:*mut u32,_ov:u64)->u32{
 // No raw CD or SCSI devices on the virtual drive. Never pass a guest request to ioctl.
 if !done.is_null(){unsafe{done.write_unaligned(0)}}
 fail(ctx,if objects::file_descriptor(h).is_some(){1}else{6})
}}
host_fn! {fn SetFileTime[ctx](h:u64,birth:*const u64,access:*const u64,write:*const u64)->u32{
 let Some(fd)=objects::file_descriptor(h)else{return fail(ctx,6)};
 let mut path=[0i8;1024];
 if unsafe{libc::fcntl(fd,libc::F_GETPATH,path.as_mut_ptr())}!=0{return os_error(ctx)}
 if unsafe{k32_may_write(path.as_ptr())}==0{return 0}
 let read=|p:*const u64|if p.is_null(){0}else{unsafe{p.read_unaligned()}};
 if !matches!(read(birth),0|u64::MAX){return fail(ctx,50)}
 let mut st=std::mem::MaybeUninit::<libc::stat>::uninit();
 unsafe{
 if libc::fstat(fd,st.as_mut_ptr())!=0{return os_error(ctx)}
 let st=st.assume_init();
 if st.st_nlink!=1{return fail(ctx,5)}
 let time=|p,sec,nsec:i64|match read(p){
 0|u64::MAX=>libc::timeval{tv_sec:sec,tv_usec:(nsec/1000)as i32},
 n=>libc::timeval{tv_sec:(n/10_000_000)as i64-11_644_473_600,tv_usec:((n%10_000_000)/10)as i32}};
 let times=[time(access,st.st_atime,st.st_atime_nsec),time(write,st.st_mtime,st.st_mtime_nsec)];
 if libc::futimes(fd,times.as_ptr())!=0{return os_error(ctx)}
 }1
}}
pub(super) static KERNEL: &[HostFunction] = host_table! {"kernel32.dll":CancelIo,CopyFileA,DeviceIoControl,GetDiskFreeSpaceExA,GetOverlappedResult,OpenFile,SetCurrentDirectoryA,SetCurrentDirectoryW,SetFileTime,FindFirstFileExA,FindFirstFileExW,GetFullPathNameW,GetDriveTypeW};
pub(super) static FILES: &[HostFunction] =
    host_table! {"api-ms-win-crt-filesystem-l1-1-0.dll":_chmod};

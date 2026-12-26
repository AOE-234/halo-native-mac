//! Keep file access in hn-win32's virtual drive. No macOS file descriptors or host paths.
use super::*;
use std::ffi::CString;
pub(super) fn narrow(s: *const u16) -> Option<CString> {
    if s.is_null() {
        return None;
    }
    CString::new(String::from_utf16(unsafe { crate::crt::wide(s) }).ok()?).ok()
}
host_fn! {fn CreateDirectoryW[ctx](path:*const u16,attrs:u64)->u32{
 narrow(path).map_or(0,|s|kernel!(ctx,"CreateDirectoryA",&[s.as_ptr() as u64,attrs]) as u32)
}}
host_fn! {fn DeleteFileW[ctx](path:*const u16)->u32{
 narrow(path).map_or(0,|s|kernel!(ctx,"DeleteFileA",&[s.as_ptr() as u64]) as u32)
}}
host_fn! {fn GetFileAttributesW[ctx](path:*const u16)->u32{
 narrow(path).map_or(u32::MAX,|s|kernel!(ctx,"GetFileAttributesA",&[s.as_ptr() as u64]) as u32)
}}
host_fn! {fn SetFileAttributesW[ctx](path:*const u16,attrs:u32)->u32{
 narrow(path).map_or(0,|s|kernel!(ctx,"SetFileAttributesA",&[s.as_ptr() as u64,attrs as u64]) as u32)
}}
host_fn! {fn GetCurrentDirectoryW[ctx](cap:u32,out:*mut u16)->u32{
 let mut b=[0u8;1024];
 let n=kernel!(ctx,"GetCurrentDirectoryA",&[1024,b.as_mut_ptr() as u64]) as usize;
 if n==0||n>=1024{return 0}
 let Ok(s)=std::str::from_utf8(&b[..n])else{return 0};
 let units:Vec<_>=s.encode_utf16().chain([0]).collect();
 if (cap as usize)<units.len()||out.is_null(){return units.len() as u32}
 unsafe{out.copy_from_nonoverlapping(units.as_ptr(),units.len())};units.len() as u32-1
}}
host_fn! {fn GetTempPathA(cap:u32,out:*mut u8)->u32{
 let path=b"C:\\Users\\Player\\AppData\\Local\\Temp\\\0";
 if out.is_null()||(cap as usize)<path.len(){return path.len() as u32}
 unsafe{out.copy_from_nonoverlapping(path.as_ptr(),path.len())};path.len() as u32-1
}}
host_fn! {fn _mkdir[ctx](path:u64)->i32{if kernel!(ctx,"CreateDirectoryA",&[path,0])==0{-1}else{0}}}
host_fn! {fn _access[ctx](path:u64,mode:i32)->i32{
 let a=kernel!(ctx,"GetFileAttributesA",&[path]) as u32;
 if a==u32::MAX||mode&!6!=0||(mode&2!=0&&a&1!=0){-1}else{0}
}}
host_fn! {fn _wremove[ctx](path:*const u16)->i32{
 if narrow(path).is_some_and(|s|kernel!(ctx,"DeleteFileA",&[s.as_ptr() as u64])!=0){0}else{-1}
}}
host_fn! {fn _findclose[ctx](h:u64)->i32{if kernel!(ctx,"FindClose",&[h])==0{-1}else{0}}}
fn emit(info: &[u8; 320], out: *mut u8) {
    // WIN32_FIND_DATAA -> _finddata64i32_t, with three signed time_t values.
    unsafe {
        out.copy_from_nonoverlapping(info.as_ptr(), 4);
        for i in 0..3 {
            let t = info.as_ptr().add(4 + i * 8).cast::<u64>().read_unaligned();
            let unix = if t == 0 {
                -1
            } else {
                (t / 10_000_000) as i64 - 11_644_473_600
            };
            out.add(8 + i * 8).cast::<i64>().write_unaligned(unix);
        }
        out.add(32)
            .copy_from_nonoverlapping(info.as_ptr().add(32), 4);
        out.add(36)
            .copy_from_nonoverlapping(info.as_ptr().add(44), 260);
    }
}
host_fn! {fn _findfirst64i32[ctx](path:u64,out:*mut u8)->u64{
 if out.is_null(){return u64::MAX}
 let mut info=[0u8;320];let h=kernel!(ctx,"FindFirstFileA",&[path,info.as_mut_ptr() as u64]);
 if h!=u64::MAX{emit(&info,out);}h
}}
host_fn! {fn _findnext64i32[ctx](handle:u64,out:*mut u8)->i32{
 if out.is_null(){return -1}
 let mut info=[0u8;320];if kernel!(ctx,"FindNextFileA",&[handle,info.as_mut_ptr() as u64])==0{return -1}
 emit(&info,out);0
}}
host_fn! {fn _wfopen[ctx](path:*const u16,mode:*const u16)->u64{
 let (Some(p),Some(m))=(narrow(path),narrow(mode)) else{return 0};
 shared!(ctx,"ucrtbase","fopen",&[p.as_ptr() as u64,m.as_ptr() as u64])
}}
host_fn! {fn _wfopen_s[ctx](out:u64,path:*const u16,mode:*const u16)->i32{
 let (Some(p),Some(m))=(narrow(path),narrow(mode)) else{return 22};
 shared!(ctx,"ucrtbase","fopen_s",&[out,p.as_ptr() as u64,m.as_ptr() as u64]) as i32
}}
host_fn! {fn rewind[ctx](file:u64){shared!(ctx,"ucrtbase","fseek",&[file,0,0]);}}
pub(super) static KERNEL: &[HostFunction] = host_table! {"kernel32.dll":GetFileTime,GetFullPathNameA,CreateDirectoryW,DeleteFileW,GetFileAttributesW,SetFileAttributesW,GetCurrentDirectoryW,GetTempPathA};
pub(super) static FILES: &[HostFunction] = host_table! {"api-ms-win-crt-filesystem-l1-1-0.dll":_fullpath,_splitpath,_wstat64,_mkdir,_access,_wremove,_findfirst64i32,_findnext64i32,_findclose};
pub(super) static STDIO: &[HostFunction] =
    host_table! {"api-ms-win-crt-stdio-l1-1-0.dll":_wfopen,_wfopen_s,rewind};

fn absolute(cwd: &[u8], src: &[u8]) -> Option<Vec<u8>> {
    let mut path = src.to_vec();
    path.iter_mut().for_each(|x| {
        if *x == b'/' {
            *x = b'\\'
        }
    });
    let path = path.strip_prefix(b"\\\\?\\").unwrap_or(&path);
    if path.starts_with(b"\\\\") || cwd.len() < 3 {
        return None;
    } // no share names
    let path = if path.get(1) == Some(&b':') {
        if !path[0].eq_ignore_ascii_case(&b'c') {
            return None;
        }
        &path[2..]
    } else {
        path
    };
    let mut parts = vec![];
    if !path.starts_with(b"\\") {
        parts.extend(cwd[3..].split(|&x| x == b'\\').filter(|s| !s.is_empty()));
    }
    for mut s in path.split(|&x| x == b'\\') {
        if s == b".." {
            parts.pop();
            continue;
        }
        while matches!(s.last(), Some(b' ' | b'.')) {
            s = &s[..s.len() - 1]
        }
        if !s.is_empty() {
            parts.push(s)
        }
    }
    let mut result = b"C:\\".to_vec();
    result.extend(parts.join(&b'\\'));
    if !parts.is_empty() && path.ends_with(b"\\") {
        result.push(b'\\')
    }
    result.push(0);
    Some(result)
}
pub(super) fn full(ctx: *mut GuestCtx, path: *const i8) -> Option<Vec<u8>> {
    if path.is_null() {
        return None;
    }
    let mut cwd = [0u8; 1024];
    let n = kernel!(
        ctx,
        "GetCurrentDirectoryA",
        &[1024, cwd.as_mut_ptr() as u64],
    ) as usize;
    absolute(
        cwd.get(..n)?,
        unsafe { std::ffi::CStr::from_ptr(path) }.to_bytes(),
    )
}
host_fn! {fn GetFullPathNameA[ctx](path:*const i8,cap:u32,out:*mut u8,part:*mut *mut u8)->u32{
 let Some(bytes)=full(ctx,path)else{kernel!(ctx,"SetLastError",&[123]);return 0};
 if out.is_null()||(cap as usize)<bytes.len(){return bytes.len() as u32}
 unsafe{
 out.copy_from_nonoverlapping(bytes.as_ptr(),bytes.len());
 if !part.is_null(){
 let last=bytes.iter().rposition(|&b|b==b'\\').map_or(0,|x|x+1);
 part.write_unaligned(if last+1==bytes.len(){std::ptr::null_mut()}else{out.add(last)});
 }
 }bytes.len() as u32-1
}}
host_fn! {fn _fullpath[ctx](dest:*mut u8,path:*const i8,cap:usize)->u64{
 let Some(bytes)=full(ctx,path)else{return 0};
 let out=if dest.is_null(){shared!(ctx,"ucrtbase","malloc",&[bytes.len() as u64])as *mut u8}else if cap>=bytes.len(){dest}else{return 0};
 if !out.is_null(){unsafe{out.copy_from_nonoverlapping(bytes.as_ptr(),bytes.len())}}out as u64
}}
host_fn! {fn _splitpath(path:*const i8,drive:*mut u8,dir:*mut u8,name:*mut u8,ext:*mut u8){
 if path.is_null(){return}
 let s=unsafe{std::ffi::CStr::from_ptr(path)}.to_bytes();
 let d=if s.get(1)==Some(&b':'){2}else{0};
 let start=s.iter().rposition(|&c|c==b'/'||c==b'\\').map_or(d,|i|i+1).max(d);
 let dot=s[start..].iter().rposition(|&c|c==b'.').map_or(s.len(),|i|start+i);
 for (out,bytes,cap) in [(drive,&s[..d],3),(dir,&s[d..start],256),(name,&s[start..dot],256),(ext,&s[dot..],256)]{
 if out.is_null(){continue}
 if bytes.len()>=cap{loud_stop("_splitpath: name exceeds the CRT buffer")}
 unsafe{out.copy_from_nonoverlapping(bytes.as_ptr(),bytes.len());out.add(bytes.len()).write(0);}
 }
}}
host_fn! {fn GetFileTime[ctx](h:u64,create:*mut u64,access:*mut u64,write:*mut u64)->u32{
 let mut info=[0u32;13];if kernel!(ctx,"GetFileInformationByHandle",&[h,info.as_mut_ptr() as u64])==0{return 0}
 for (dst,index) in [(create,1),(access,3),(write,5)]{if !dst.is_null(){unsafe{dst.write_unaligned(u64::from(info[index])|(u64::from(info[index+1])<<32));}}}1
}}
host_fn! {fn _wstat64[ctx](path:*const u16,out:*mut u8)->i32{
 let Some(name)=narrow(path)else{return -1};
 if out.is_null(){return -1}
 let mut st=[0u64;6];let mut attr=[0u32;9];
 if shared!(ctx,"ucrtbase","_stat64i32",&[name.as_ptr() as u64,st.as_mut_ptr() as u64])as i32!=0||
 kernel!(ctx,"GetFileAttributesExA",&[name.as_ptr() as u64,0,attr.as_mut_ptr() as u64])==0{return -1}
 let size=(u64::from(attr[7])<<32)|u64::from(attr[8]);
 unsafe{
 out.copy_from_nonoverlapping(st.as_ptr().cast(),20);
 out.add(20).write_bytes(0,4);
 out.add(24).cast::<u64>().write_unaligned(size);
 out.add(32).copy_from_nonoverlapping(st.as_ptr().add(3).cast(),24);
 }0
}}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_paths() {
        let cwd = br"C:\Halo\halo1";
        assert_eq!(
            absolute(cwd, b"../halo1/maps/a10.map").unwrap(),
            b"C:\\Halo\\halo1\\maps\\a10.map\0"
        );
        assert_eq!(absolute(cwd, br"\windows\..\..\").unwrap(), b"C:\\\0");
        assert_eq!(absolute(cwd, br"\\remote\game"), None);
    }
}

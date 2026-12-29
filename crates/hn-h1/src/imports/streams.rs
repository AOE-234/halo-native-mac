//! Layout of the shared c/crt.c cfile, not Darwin's FILE. Guest descriptor
//! numbers are local IDs. Never accept a guest integer as a macOS descriptor.
use super::*;
use std::{collections::BTreeMap, ffi::CStr, sync::Mutex};
#[repr(C)]
struct Stream {
    file: *mut libc::FILE,
    text: i32,
    standard: i32,
    eof: i32,
    error: i32,
    ungot: i32,
    pad: [u8; 20],
}
const _: () = assert!(std::mem::size_of::<Stream>() == 48);
static STREAMS: Mutex<BTreeMap<i32, usize>> = Mutex::new(BTreeMap::new());
macro_rules! crt {
    ($ctx:expr, $name:literal, $args:expr $(,)?) => {
        shared!($ctx, "ucrtbase", $name, $args)
    };
}
fn stdio(ctx: *mut GuestCtx, index: u64) -> *mut Stream {
    crt!(ctx, "__acrt_iob_func", &[index]) as *mut Stream
}
fn lookup(ctx: *mut GuestCtx, id: i32) -> *mut Stream {
    if (0..3).contains(&id) {
        return stdio(ctx, id as u64);
    }
    STREAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .copied()
        .unwrap_or(0) as *mut Stream
}
unsafe extern "C-unwind" {
    fn hn_w32_fclose(ctx: *mut GuestCtx);
}
host_fn! {fn fclose[ctx](p:u64)->i32{
 STREAMS.lock().unwrap_or_else(|e|e.into_inner()).retain(|_,v|*v!=p as usize);
 unsafe{call_guest(ctx,hn_w32_fclose,&[p])as i32}
}}
host_fn! {fn _fileno[ctx](p:*mut Stream)->i32{
 if p.is_null()||unsafe{(*p).file.is_null()}{return -1}
 if unsafe{(*p).standard!=0}{return (0..3).find(|&n|stdio(ctx,n as u64)==p).unwrap_or(-1)}
 let mut map=STREAMS.lock().unwrap_or_else(|e|e.into_inner());
 if let Some((&id,_))=map.iter().find(|(_,v)|**v==p as usize){return id}
 let Some(id)=(3..515).find(|id|!map.contains_key(id))else{return -1};
 map.insert(id,p as usize);id
}}
host_fn! {fn _setmode[ctx](id:i32,mode:i32)->i32{
 let p=lookup(ctx,id);
 if p.is_null()||!matches!(mode,0x4000|0x8000){return -1}
 unsafe{let old=(*p).text;(*p).text=i32::from(mode==0x4000);if old!=0{0x4000}else{0x8000}}
}}
host_fn! {fn _fstat64i32[ctx](id:i32,out:*mut u8)->i32{
 let p=lookup(ctx,id);
 if p.is_null()||out.is_null(){return -1}
 unsafe{
 let mut st=std::mem::MaybeUninit::<libc::stat>::uninit();
 if (*p).file.is_null()||libc::fstat(libc::fileno((*p).file),st.as_mut_ptr())!=0{return -1}
 let st=st.assume_init();
 out.write_bytes(0,48);
 for off in [0,16]{out.add(off).cast::<u32>().write_unaligned(2)}
 out.add(6).cast::<u16>().write_unaligned(st.st_mode);
 out.add(8).cast::<u16>().write_unaligned(st.st_nlink);
 out.add(20).cast::<i32>().write_unaligned(st.st_size as i32);
 for (i,t) in [st.st_atime,st.st_mtime,st.st_birthtime].into_iter().enumerate(){out.add(24+8*i).cast::<i64>().write_unaligned(t)}
 }0
}}
host_fn! {fn _fseeki64(f:*mut Stream,off:i64,origin:i32)->i32{
 if f.is_null()||!(0..=2).contains(&origin){return -1}
 unsafe{
 if (*f).file.is_null(){return -1}
 let Some(off)=off.checked_sub(i64::from(origin==1&&(*f).ungot>=0))else{return -1};
 if libc::fseeko((*f).file,off,origin)!=0{return -1}
 (*f).ungot= -1;(*f).eof=0;
 }0
}}
host_fn! {fn _ftelli64(f:*mut Stream)->i64{
 if f.is_null()||unsafe{(*f).file.is_null()}{return -1}
 unsafe{let off=libc::ftello((*f).file);off-i64::from(off>0&&(*f).ungot>=0)}
}}
host_fn! {fn feof(f:*const Stream)->i32{if f.is_null(){0}else{unsafe{(*f).eof}}}}
host_fn! {fn ferror(f:*const Stream)->i32{if f.is_null(){0}else{unsafe{(*f).error}}}}
fn write(ctx: *mut GuestCtx, f: u64, b: &[u8]) -> bool {
    crt!(ctx, "fwrite", &[b.as_ptr() as u64, 1, b.len() as u64, f]) == b.len() as u64
}
fn put(ctx: *mut GuestCtx, p: *mut Stream, b: &[u16]) -> bool {
    if p.is_null() {
        return false;
    }
    if unsafe { (*p).text != 0 || (*p).standard != 0 } {
        let mut bytes = Vec::with_capacity(b.len());
        for &unit in b {
            let mut ch = 0;
            if unsafe { k32_w_to_acp(unit, &mut ch) } == 0 {
                return false;
            }
            bytes.push(ch);
        }
        write(ctx, p as u64, &bytes)
    } else {
        write(ctx, p as u64, unsafe {
            std::slice::from_raw_parts(b.as_ptr().cast(), std::mem::size_of_val(b))
        })
    }
}
unsafe extern "C" {
    fn k32_w_to_acp(w: u16, out: *mut u8) -> i32;
    fn k32_a2w(s: *const i8, n: i32, out: *mut u16, cap: i32) -> i32;
}
fn get(ctx: *mut GuestCtx, p: *mut Stream) -> u16 {
    if p.is_null() {
        return 0xffff;
    }
    let mut u = 0u16;
    let text = unsafe { (*p).text != 0 || (*p).standard != 0 };
    let n = if text { 1 } else { 2 };
    if crt!(ctx, "fread", &[&raw mut u as u64, n, 1, p as u64]) != 1 {
        return 0xffff;
    }
    if text {
        let b = u as i8;
        if unsafe { k32_a2w(&b, 1, &mut u, 1) } != 1 {
            return 0xffff;
        }
    }
    u
}
host_fn! {fn fgetwc[ctx](p:*mut Stream)->u16{get(ctx,p)}}
host_fn! {fn fgetws[ctx](out:*mut u16,n:i32,p:*mut Stream)->*mut u16{
 if out.is_null()||n<1{return std::ptr::null_mut()}
 let mut pos=0;
 while pos<n-1{
 let ch=get(ctx,p);
 if ch==0xffff{if pos==0{return std::ptr::null_mut()}break}
 unsafe{out.add(pos as usize).write_unaligned(ch)};pos+=1;
 if ch==10{break}
 }
 unsafe{out.add(pos as usize).write_unaligned(0)};out
}}
host_fn! {fn ungetwc(ch:u16,p:*mut Stream)->u16{
 if ch==0xffff||p.is_null(){return 0xffff}
 unsafe{
 if (*p).file.is_null()||(*p).ungot>=0{return 0xffff}
 let mut b=0;
 if (*p).text!=0||(*p).standard!=0{
 if k32_w_to_acp(ch,&mut b)==0{return 0xffff}
 }else{
 if libc::ungetc((ch>>8)as i32,(*p).file)<0{return 0xffff}
 b=ch as u8;
 }
 (*p).ungot=i32::from(b);(*p).eof=0;
 }ch
}}
host_fn! {fn fputwc[ctx](ch:u16,p:*mut Stream)->u16{if put(ctx,p,&[ch]){ch}else{0xffff}}}
host_fn! {fn fputws[ctx](s:*const u16,p:*mut Stream)->i32{if !s.is_null()&&put(ctx,p,unsafe{crate::crt::wide(s)}){0}else{-1}}}
host_fn! {fn _putws[ctx](s:*const u16)->i32{
 let p=stdio(ctx,1);
 if !s.is_null()&&put(ctx,p,unsafe{crate::crt::wide(s)})&&put(ctx,p,&[10]){0}else{-1}
}}
host_fn! {fn putchar[ctx](ch:i32)->i32{
 if write(ctx,stdio(ctx,1) as u64,&[ch as u8]){ch&255}else{-1}
}}
host_fn! {fn puts[ctx](s:*const i8)->i32{
 let p=stdio(ctx,1)as u64;
 if !s.is_null()&&write(ctx,p,unsafe{CStr::from_ptr(s)}.to_bytes())&&write(ctx,p,b"\n"){0}else{-1}
}}
host_fn! {fn __stdio_common_vfprintf_s[ctx](opt:u64,f:u64,fmt:u64,loc:u64,args:u64)->i32{
 if f==0||fmt==0{return -1}
 crt!(ctx,"__stdio_common_vfprintf",&[opt,f,fmt,loc,args])as i32
}}
fn print_wide(ctx: *mut GuestCtx, opt: u64, f: u64, fmt: u64, loc: u64, args: u64) -> i32 {
    if f == 0 || fmt == 0 {
        return -1;
    }
    let render = |buf: u64, n: u64| {
        crt!(
            ctx,
            "__stdio_common_vswprintf",
            &[opt | 2, buf, n, fmt, loc, args],
        ) as i32
    };
    let n = render(0, 0);
    if !(0..=16_777_216).contains(&n) {
        return -1;
    }
    let mut buf = vec![0u16; n as usize + 1];
    if render(buf.as_mut_ptr() as u64, buf.len() as u64) == n
        && put(ctx, f as *mut Stream, &buf[..n as usize])
    {
        n
    } else {
        -1
    }
}
host_fn! {fn __stdio_common_vfwprintf[ctx](opt:u64,f:u64,fmt:u64,loc:u64,args:u64)->i32{print_wide(ctx,opt,f,fmt,loc,args)}}
host_fn! {fn __stdio_common_vfwprintf_s[ctx](opt:u64,f:u64,fmt:u64,loc:u64,args:u64)->i32{print_wide(ctx,opt,f,fmt,loc,args)}}
host_fn! {fn __stdio_common_vsnprintf_s[ctx](opt:u64,out:*mut u8,size:u64,limit:u64,fmt:u64,loc:u64,args:u64)->i32{
 if out.is_null()||size==0||fmt==0{return -1}
 let cap=size.min(limit.saturating_add(1));
 let n=crt!(ctx,"__stdio_common_vsprintf",&[opt|2,out as u64,cap,fmt,loc,args])as i32;
 if n<0||n as u64>=cap{
 if limit!=u64::MAX&&limit>=size{unsafe{out.write(0)}}return -1
 }n
}}
host_fn! {fn _wperror[ctx](prefix:*const u16){
 let e=crt!(ctx,"_errno",&[])as *const i32;
 let msg=crt!(ctx,"strerror",&[unsafe{e.read()}as u64])as *const i8;
 let f=stdio(ctx,2);
 if !prefix.is_null()&&unsafe{prefix.read()}!=0{put(ctx,f,unsafe{crate::crt::wide(prefix)});write(ctx,f as u64,b": ");}
 if !msg.is_null(){write(ctx,f as u64,unsafe{CStr::from_ptr(msg)}.to_bytes());}
 write(ctx,f as u64,b"\n");
}}
pub(super) static STDIO: &[HostFunction] = host_table! {"api-ms-win-crt-stdio-l1-1-0.dll":_fileno,_setmode,_fseeki64,_ftelli64,feof,ferror,fgetwc,fgetws,fputwc,fputws,ungetwc,putchar,puts,_putws,__stdio_common_vfprintf_s,__stdio_common_vfwprintf,__stdio_common_vfwprintf_s,__stdio_common_vsnprintf_s};
pub(super) static CLOSE: &[HostFunction] = host_table! {"api-ms-win-crt-stdio-l1-1-0.dll":fclose};
pub(super) static FILES: &[HostFunction] =
    host_table! {"api-ms-win-crt-filesystem-l1-1-0.dll":_fstat64i32};
pub(super) static RUNTIME: &[HostFunction] =
    host_table! {"api-ms-win-crt-runtime-l1-1-0.dll":_wperror};

// Only descriptors issued by _fileno (or the three standard streams) can be
// reopened. Sharing the existing FILE preserves its ownership and buffering.
host_fn! {fn _wfdopen[ctx](fd:i32,mode:*const u16)->u64{
 let Some(mode)=paths::narrow(mode)else{return 0};
 let mode=mode.to_bytes();
 let p=lookup(ctx,fd);
 if !matches!(mode.first(),Some(b'r'|b'w'|b'a'))||p.is_null()||unsafe{(*p).file.is_null()}{return 0}
 unsafe{
 let flags=libc::fcntl(libc::fileno((*p).file),libc::F_GETFL);
 if flags<0{return 0}
 let access=flags&libc::O_ACCMODE;
 if (mode.contains(&b'+')&&access!=libc::O_RDWR)||(mode[0]==b'r'&&access==libc::O_WRONLY)||(mode[0]!=b'r'&&access==libc::O_RDONLY){return 0}
 if mode[0]==b'a'&&flags&libc::O_APPEND==0{return 0}
 (*p).text=i32::from(!mode.contains(&b'b'));
 }p as u64
}}
host_fn! {fn _wfreopen[ctx](path:*const u16,mode:*const u16,p:*mut Stream)->u64{
 if p.is_null()||unsafe{(*p).file.is_null()}{return 0}
 let (Some(path),Some(mode))=(paths::narrow(path),paths::narrow(mode))else{return 0};
 // Never freopen() one of the host process's own descriptors.
 if unsafe{(*p).standard!=0}{loud_stop("_wfreopen: redirecting inherited standard stream")}
 if crt!(ctx,"fflush",&[p as u64])!=0{return 0}
 let fresh=crt!(ctx,"fopen",&[path.as_ptr()as u64,mode.as_ptr()as u64])as *mut Stream;
 if fresh.is_null(){return 0}
 unsafe{std::ptr::swap(p,fresh);call_guest(ctx,hn_w32_fclose,&[fresh as u64]);}
 p as u64
}}
host_fn! {fn _getws_s[ctx](out:*mut u16,n:usize)->u64{
 if out.is_null()||n==0{return 0}
 let input=stdio(ctx,0);
 unsafe{out.write(0)}
 // The GUI host has no interactive console. Never read the player's terminal.
 if input.is_null()||unsafe{(*input).file.is_null()||libc::fileno((*input).file)==0}{return 0}
 let mut used=0;
 loop{
 let ch=get(ctx,input);
 if ch==0xffff&&used==0{return 0}
 if ch==0xffff||ch==10{break}
 if used+1<n{unsafe{out.add(used).write(ch)}}used+=1;
 }
 if used>=n{unsafe{out.write(0)};return 0}
 unsafe{out.add(used).write(0)};out as u64
}}
thread_local! {static TMP:std::cell::UnsafeCell<[u16;260]>=const{std::cell::UnsafeCell::new([0;260])};}
host_fn! {fn _wtmpnam[ctx](target:*mut u16)->u64{
 static NEXT:std::sync::atomic::AtomicU32=std::sync::atomic::AtomicU32::new(0);
 let out=if target.is_null(){TMP.with(|p|p.get().cast::<u16>())}else{target};
 for _ in 0..64{
 let n=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
 let path=format!("C:\\Users\\Player\\AppData\\Local\\Temp\\ce-{}-{n}.tmp\0",std::process::id());
 if kernel!(ctx,"GetFileAttributesA",&[path.as_ptr()as u64])as u32==u32::MAX&&kernel!(ctx,"GetLastError",&[])==2{
 for (i,c) in path.encode_utf16().enumerate(){unsafe{out.add(i).write_unaligned(c)}}
 return out as u64
 }
 }0
}}

// Split scanf into one directive at a time. The shared UCRT parser handles
// sizes, sign, base, floats and character sets. A private %n measures how
// much input to consume without reading beyond the guest's varargs.
fn directive(fmt: &[u8]) -> Option<(usize, usize, bool)> {
    if fmt.first() != Some(&b'%') {
        return Some((1, 0, false));
    }
    if fmt.get(1) == Some(&b'%') {
        return Some((2, 0, false));
    }
    let skip = fmt.get(1) == Some(&b'*');
    let mut i = 1 + usize::from(skip);
    while fmt
        .get(i)
        .is_some_and(|c| c.is_ascii_digit() || b"hlLjztwI".contains(c))
    {
        i += 1
    }
    let conv = *fmt.get(i)?;
    if !b"diuoxXpeEfFgGaAsScC[".contains(&conv) {
        return None;
    }
    i += 1;
    if conv == b'[' {
        if fmt.get(i) == Some(&b'^') {
            i += 1
        }
        if fmt.get(i) == Some(&b']') {
            i += 1
        }
        i += fmt.get(i..)?.iter().position(|&b| b == b']')? + 1;
    }
    Some((i, usize::from(!skip), b"scSC[".contains(&conv)))
}
host_fn! {fn __stdio_common_vfscanf[ctx](opt:u64,f:*mut Stream,fmt:*const i8,loc:u64,args:*const u64)->i32{
 if f.is_null()||fmt.is_null()||unsafe{(*f).file.is_null()}{return -1}
 if unsafe{(*f).standard!=0}{loud_stop("vfscanf: standard input")}
 let mut fmt=unsafe{CStr::from_ptr(fmt)}.to_bytes();
 let (mut next,mut assigned)=(0usize,0i32);
 while !fmt.is_empty(){
 let Some((end,count,string))=directive(fmt)else{loud_stop("vfscanf: unsupported directive")};
 let mut pat=fmt[..end].to_vec();pat.extend_from_slice(b"%n\0");
 let count=count+usize::from(string&&count!=0&&opt&1!=0);
 let mut consumed= -1i32;
 let mut av=[0u64;3];
 if count!=0{if args.is_null(){return -1}
 unsafe{av.as_mut_ptr().copy_from_nonoverlapping(args.add(next),count)}}
 av[count]=&raw mut consumed as u64;
 let pos=unsafe{call_guest(ctx,_ftelli64,&[f as u64])}as i64;
 if pos<0{return -1}
 let mut buf=[0u8;8193];
 let got=crt!(ctx,"fread",&[buf.as_mut_ptr()as u64,1,8192,f as u64])as usize;
 if unsafe{call_guest(ctx,_fseeki64,&[f as u64,pos as u64,0])}!=0{return -1}
 let matched=crt!(ctx,"__stdio_common_vsscanf",&[opt,buf.as_ptr()as u64,got as u64,pat.as_ptr()as u64,loc,av.as_ptr()as u64])as i32;
 if matched<0&&assigned==0{return -1}
 if consumed<0{break}
 if consumed==8192{loud_stop("vfscanf: directive exceeds lookahead")}
 if consumed>0{crt!(ctx,"fread",&[buf.as_mut_ptr()as u64,1,consumed as u64,f as u64]);}
 assigned+=matched.max(0);next+=count;fmt=&fmt[end..];
 }
 assigned
}}
pub(super) static MORE: &[HostFunction] = host_table! {"api-ms-win-crt-stdio-l1-1-0.dll":_wfdopen,_wfreopen,_getws_s,_wtmpnam,__stdio_common_vfscanf};

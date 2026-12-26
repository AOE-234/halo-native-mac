//! CE's offscreen bitmaps use the same hn-win32 GDI objects as DrawText.
//! Keep mapping modes per DC, discarding them before handles are reused.
use super::*;
use std::{collections::BTreeMap, sync::Mutex};
#[derive(Clone, Copy)]
struct Modes {
    map: i32,
    stretch: i32,
}
static MODES: Mutex<BTreeMap<u64, Modes>> = Mutex::new(BTreeMap::new());
unsafe extern "C-unwind" {
    fn hn_w32_DeleteDC(c: *mut GuestCtx);
    fn hn_w32_ReleaseDC(c: *mut GuestCtx);
}
macro_rules! gdi {
    ($ctx:expr, $name:literal, $args:expr $(,)?) => {
        shared!($ctx, "gdi32.dll", $name, $args)
    };
}
fn modes(h: u64, change: impl FnOnce(&mut Modes)) -> Modes {
    let mut map = MODES.lock().unwrap_or_else(|e| e.into_inner());
    let m = map.entry(h).or_insert(Modes { map: 1, stretch: 1 });
    let old = *m;
    change(m);
    old
}
fn forget(h: u64) {
    MODES.lock().unwrap_or_else(|e| e.into_inner()).remove(&h);
}
host_fn! {fn DeleteDC[ctx](dc:u64)->u32{
 let ok=unsafe{call_guest(ctx,hn_w32_DeleteDC,&[dc])}as u32;
 if ok!=0{forget(dc)}ok
}}
host_fn! {fn ReleaseDC[ctx](window:u64,dc:u64)->u32{
 let ok=unsafe{call_guest(ctx,hn_w32_ReleaseDC,&[window,dc])}as u32;
 if ok!=0{forget(dc)}ok
}}
host_fn! {fn GetMapMode(dc:u64)->i32{if dc==0{0}else{modes(dc,|_|{}).map}}}
host_fn! {fn SetMapMode(dc:u64,mode:i32)->i32{
 if dc==0||!(1..=8).contains(&mode){return 0}modes(dc,|m|m.map=mode).map
}}
host_fn! {fn SetStretchBltMode(dc:u64,mode:i32)->i32{
 if dc==0||!(1..=4).contains(&mode){return 0}modes(dc,|m|m.stretch=mode).stretch
}}
host_fn! {fn DPtoLP(dc:u64,pts:*mut [i32;2],n:i32)->u32{
 if dc==0||pts.is_null()||n<0{return 0}
 let units=match modes(dc,|_|{}).map{2=>254,3=>2540,4=>100,5=>1000,6=>1440,_=>return 1};
 for i in 0..n as usize{
 unsafe{
 let p=pts.add(i);
 let [x,y]=p.read_unaligned();
 let scale=|v:i32|((f64::from(v)*f64::from(units)/96.).round())as i32;
 p.write_unaligned([scale(x),scale(y).saturating_neg()]);
 }
 }1
}}
host_fn! {fn TextOutA[ctx](dc:u64,x:i32,y:i32,s:u64,n:i32)->u32{
 if s==0||n<0{return 0}
 if n>4095{loud_stop("TextOutA: string exceeds the shared GDI buffer")}
 let mut rect=[x,y,x,y];
 u32::from(shared!(ctx,"user32.dll","DrawTextA",&[dc,s,n as u64,rect.as_mut_ptr()as u64,0x920])!=0)
}}
host_fn! {fn GetPixel[ctx](dc:u64,x:i32,y:i32)->u32{
 static SCRATCH:std::sync::OnceLock<u64>=std::sync::OnceLock::new();
 let mem=*SCRATCH.get_or_init(||gdi!(ctx,"CreateCompatibleDC",&[dc]));
 if mem==0{return u32::MAX}
 let header=[40u32,1,1,0x200001,0,4,0,0,0,0];
 let mut bits=0u64;
 let bitmap=gdi!(ctx,"CreateDIBSection",&[mem,header.as_ptr()as u64,0,&raw mut bits as u64,0,0]);
 let mut rgb=u32::MAX;
 if bitmap!=0{
 let old=gdi!(ctx,"SelectObject",&[mem,bitmap]);
 if old!=0{
 if bits!=0&&gdi!(ctx,"BitBlt",&[mem,0,0,1,1,dc,x as u64,y as u64,0xcc0020])!=0{
 let pixel=unsafe{(bits as *const u32).read_unaligned()};
 rgb=(pixel&255)<<16|(pixel&0xff00)|((pixel>>16)&255);
 }
 gdi!(ctx,"SelectObject",&[mem,old]);
 }
 gdi!(ctx,"DeleteObject",&[bitmap]);
 }
 rgb
}}
host_fn! {fn StretchBlt[ctx](dst:u64,x:i32,y:i32,w:i32,h:i32,src:u64,a:i32,b:i32,sw:i32,sh:i32,rop:u32)->u32{
 if w==sw&&h==sh{return gdi!(ctx,"BitBlt",&[dst,x as u64,y as u64,w as u64,h as u64,src,a as u64,b as u64,rop.into()])as u32}
 if [w,h,sw,sh].iter().any(|n|*n<=0){return 0}
 if dst==src||modes(dst,|_|{}).stretch!=3{loud_stop("StretchBlt: unsupported stretch mode or overlapping bitmap")}
 // COLORONCOLOR nearest-neighbour mapping, using the shared raster operations.
 for dy in 0..h{
 let sy=b.saturating_add((i64::from(dy)*i64::from(sh)/i64::from(h))as i32);
 for dx in 0..w{
 let sx=a.saturating_add((i64::from(dx)*i64::from(sw)/i64::from(w))as i32);
 if gdi!(ctx,"BitBlt",&[dst,x.saturating_add(dx)as u64,y.saturating_add(dy)as u64,1,1,src,sx as u64,sy as u64,rop.into()])==0{return 0}
 }
 }1
}}
pub(super) static GDI: &[HostFunction] = host_table! {"gdi32.dll":GetMapMode,SetMapMode,DPtoLP,GetPixel,SetStretchBltMode,StretchBlt,TextOutA};
pub(super) static DELETE: &[HostFunction] = host_table! {"gdi32.dll":DeleteDC};
pub(super) static RELEASE: &[HostFunction] = host_table! {"user32.dll":ReleaseDC};

// CE requests BLACK_BRUSH at 0x1243512. GetObject initializes the shared
// stock table and verifies the brush's type, style and colour before use.
host_fn! {fn GetStockObject[ctx](id:i32)->u64{
 if !(0..=5).contains(&id){loud_stop("GetStockObject: non-brush stock object")}
 let color=[0xffffff,0xc0c0c0,0x808080,0x404040,0,0][id as usize];
 for index in 1..=16383{
 let handle=0x01020000|index;
 let mut brush=[0u32;4];
 if gdi!(ctx,"GetObjectA",&[handle,16,brush.as_mut_ptr()as u64])==16&&brush[0]==u32::from(id==5)&&brush[1]==color{return handle}
 }
 loud_stop("GetStockObject: shared stock brush unavailable")
}}
pub(super) static BRUSH: &[HostFunction] = host_table! {"gdi32.dll":GetStockObject};

// LoadImageA and GetPixel are paired in the CE functions at 0x3084f0
// and 0x37c3b0. Use the shared offscreen bitmap implementation. Reject
// compressed or truncated data before the C reader can observe it.
fn dib(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    if raw.len() < 54 || &raw[..2] != b"BM" {
        return None;
    }
    let u32_at = |i: usize| u32::from_le_bytes([raw[i], raw[i + 1], raw[i + 2], raw[i + 3]]);
    let offset = u32_at(10) as usize;
    let header = u32_at(14) as usize;
    let width = u32_at(18) as usize;
    let height = (u32_at(22) as i32).unsigned_abs() as usize;
    let depth = u16::from_le_bytes([raw[28], raw[29]]) as usize;
    if !matches!(header, 40 | 52 | 56 | 108 | 124)
        || !(1..=16384).contains(&width)
        || !(1..=16384).contains(&height)
        || raw[26..28] != [1, 0]
        || !matches!(depth, 1 | 4 | 8 | 16 | 24 | 32)
        || u32_at(30) != 0
    {
        return None;
    }
    let mut colors = 0;
    if depth <= 8 {
        colors = u32_at(46) as usize;
        if colors == 0 {
            colors = 1 << depth
        }
        if colors > 1 << depth {
            return None;
        }
    }
    if offset < 14 + header + colors * 4 {
        return None;
    }
    let size = (width * depth).div_ceil(32) * 4 * height;
    Some((
        raw.get(14..14 + header + colors * 4)?,
        raw.get(offset..offset + size)?,
    ))
}
host_fn! {fn LoadImageA[ctx](instance:u64,name:u64,kind:u32,w:i32,h:i32,flags:u32)->u64{
 // App icons are window resources and have no counterpart in the guest.
 if kind!=0||flags&0x10==0{return fail(ctx,1814)as u64}
 if instance!=0||name<=65535||w!=0||h!=0{return fail(ctx,87)as u64}
 let file=kernel!(ctx,"CreateFileA",&[name,0x80000000,1,0,3,0,0]);
 if file==u64::MAX{return 0}
 let mut len=0u64;
 let valid=kernel!(ctx,"GetFileSizeEx",&[file,&raw mut len as u64])!=0&&(54..=67108864).contains(&len);
 let mut raw=vec![0u8;if valid{len as usize}else{0}];
 let mut read=0u32;
 let ok=valid&&kernel!(ctx,"ReadFile",&[file,raw.as_mut_ptr()as u64,len,&raw mut read as u64,0])!=0&&u64::from(read)==len;
 kernel!(ctx,"CloseHandle",&[file]);
 if !ok{return fail(ctx,13)as u64}
 let Some((head,pixels))=dib(&raw)else{return fail(ctx,13)as u64};
 let mut info=[0u32;287];
 unsafe{info.as_mut_ptr().cast::<u8>().copy_from_nonoverlapping(head.as_ptr(),head.len())};
 let mut bits=0u64;
 let bitmap=gdi!(ctx,"CreateDIBSection",&[0,info.as_ptr()as u64,0,&raw mut bits as u64,0,0]);
 if bitmap==0||bits==0{return 0}
 unsafe{(bits as *mut u8).copy_from_nonoverlapping(pixels.as_ptr(),pixels.len())};bitmap
}}
pub(super) static IMAGES: &[HostFunction] = host_table! {"user32.dll":LoadImageA};

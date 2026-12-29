//! Synchronous Audio Compression Manager path used by FMOD's code inside `halo1.dll` (`fmodex64.dll` has it at
//! 0x403bc–0x40433 and 0x40a54–0x40ac4, but that file is never called). One hn-audio decoder for both APIs.
use super::*;
use hn_audio::source::{BufferDesc, Fetch, Format, Samples, Source};
use std::{collections::BTreeMap, sync::Mutex};
const IMPOSSIBLE: u32 = 512;
const PARAM: u32 = 11;
const PREPARED: u32 = 0x20000;
static OPEN: Mutex<BTreeMap<u64, Format>> = Mutex::new(BTreeMap::new());
fn stream(id: u64) -> Option<Format> {
    OPEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .copied()
}
fn format(p: u64) -> Option<Format> {
    if p == 0 {
        return None;
    }
    // SAFETY: caller supplies WAVEFORMATEX with its cbSize extra bytes.
    let f = unsafe { Format::read(p) }.ok()?;
    if let Samples::Adpcm(n) = f.samples
        && !((n - 2) * f.channels as u32).is_multiple_of(2)
    {
        return None;
    }
    Some(f)
}
fn sizes(f: Format) -> (u32, u32) {
    let frames = if let Samples::Adpcm(n) = f.samples {
        n
    } else {
        1
    };
    (f.block, frames * f.channels as u32 * 2)
}
host_fn! {fn acmFormatSuggest(driver:u64,src:u64,dst:*mut u8,len:u32,flags:u32)->u32{
 if driver!=0||dst.is_null()||len<16{return PARAM}
 let Some(f)=format(src)else{return IMPOSSIBLE};
 let ch=f.channels as u16;
 let align=ch*2;
 let mut wave=[0u8;18];
 wave[..2].copy_from_slice(&1u16.to_le_bytes());
 wave[2..4].copy_from_slice(&ch.to_le_bytes());
 wave[4..8].copy_from_slice(&f.rate.to_le_bytes());
 wave[8..12].copy_from_slice(&(f.rate*u32::from(align)).to_le_bytes());
 wave[12..14].copy_from_slice(&align.to_le_bytes());
 wave[14..16].copy_from_slice(&16u16.to_le_bytes());
 unsafe{
 for (flag,off,n) in [(0x10000,0,2),(0x20000,2,2),(0x40000,4,4),(0x80000,14,2)]{
 if flags&flag!=0&&std::slice::from_raw_parts(dst.add(off),n)!=&wave[off..off+n]{return IMPOSSIBLE}
 }
 dst.copy_from_nonoverlapping(wave.as_ptr(),(len as usize).min(18));
 }0
}}
host_fn! {fn acmStreamOpen(out:*mut u64,driver:u64,src:u64,dst:u64,filter:u64,callback:u64,_arg:u64,flags:u32)->u32{
 if driver!=0||filter!=0||callback!=0||flags&!5!=0{return IMPOSSIBLE}
 let (Some(a),Some(b))=(format(src),format(dst))else{return IMPOSSIBLE};
 if b.samples!=Samples::Pcm16||a.rate!=b.rate||a.channels!=b.channels{return IMPOSSIBLE}
 if flags&1!=0{return 0}
 if out.is_null(){return PARAM}
 let mut map=OPEN.lock().unwrap_or_else(|e|e.into_inner());
 let Some(id)=(0xace00001..0xace10000).find(|x|!map.contains_key(x))else{return 7};
 map.insert(id,a);unsafe{out.write_unaligned(id)};0
}}
host_fn! {fn acmStreamClose(id:u64,flags:u32)->u32{
 if flags!=0{return PARAM}
 if OPEN.lock().unwrap_or_else(|e|e.into_inner()).remove(&id).is_some(){0}else{5}
}}
host_fn! {fn acmStreamSize(id:u64,n:u32,out:*mut u32,flags:u32)->u32{
 let Some(f)=stream(id)else{return 5};
 if out.is_null()||flags>1{return PARAM}
 let (a,b)=sizes(f);
 let size=if flags==0{n.div_ceil(a).checked_mul(b)}else{n.div_ceil(b).checked_mul(a)};
 let Some(size)=size else{return IMPOSSIBLE};
 unsafe{out.write_unaligned(size)};0
}}
// Packed ACMSTREAMHEADER, x64. The guest supplies 124 bytes. Only use
// offsets through cbDstLengthUsed. No private pointers in reserved words.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Header {
    size: u32,
    status: u32,
    user: u64,
    src: u64,
    len: u32,
    used: u32,
    src_user: u64,
    dst: u64,
    room: u32,
    written: u32,
}
const _: () = assert!(std::mem::size_of::<Header>() == 56);
fn header(p: *mut Header) -> Option<Header> {
    if p.is_null() || unsafe { p.cast::<u32>().read_unaligned() } != 124 {
        return None;
    }
    Some(unsafe { p.read_unaligned() })
}
host_fn! {fn acmStreamPrepareHeader(id:u64,p:*mut Header,flags:u32)->u32{
 if stream(id).is_none(){return 5}
 let Some(mut h)=header(p)else{return PARAM};
 if h.src==0||h.dst==0||h.len==0||h.room==0||flags!=0{return PARAM}
 h.status=PREPARED;h.used=0;h.written=0;unsafe{p.write_unaligned(h)};0
}}
host_fn! {fn acmStreamUnprepareHeader(id:u64,p:*mut Header,flags:u32)->u32{
 if stream(id).is_none(){return 5}
 let Some(mut h)=header(p)else{return PARAM};
 if flags!=0{return PARAM}
 h.status&=!PREPARED;unsafe{p.write_unaligned(h)};0
}}
host_fn! {fn acmStreamConvert(id:u64,p:*mut Header,flags:u32)->u32{
 let Some(f)=stream(id)else{return 5};
 let Some(mut h)=header(p)else{return PARAM};
 if h.status&PREPARED==0{return 514}
 if flags&!0x34!=0||h.src==0||h.dst==0{return PARAM}
 let (input,output)=sizes(f);
 let blocks=(h.len/input).min(h.room/output);
 if blocks==0||blocks*output>64*1024*1024{return IMPOSSIBLE}
 let mut source=Source::new(f);
 if !source.submit(&BufferDesc{bytes:blocks*input,data:h.src,..Default::default()}){return IMPOSSIBLE}
 let frames=(blocks*output)as usize/2/f.channels;
 let mut samples=Vec::new();
 loop{
 match unsafe{source.fetch(&mut samples,frames)}{
 Fetch::Tell(_)=>continue,Fetch::Empty=>return IMPOSSIBLE,Fetch::Full=>break
 }
 }
 for (i,s) in samples.iter().enumerate(){unsafe{(h.dst as *mut i16).add(i).write_unaligned((s*32768.).round()as i16)}}
 h.used=blocks*input;h.written=blocks*output;h.status|=0x10000;
 unsafe{p.write_unaligned(h)};0
}}
pub(super) static ACM: &[HostFunction] = host_table! {"msacm32.dll":acmFormatSuggest,acmStreamOpen,acmStreamClose,acmStreamSize,acmStreamPrepareHeader,acmStreamConvert,acmStreamUnprepareHeader};

//! The one output owned by the off-screen presenter. CE +201770 counts
//! usable display modes and +4efda9 rejects a device with no outputs.
use hn_abi::{
    HostError, HostFunction, HostResult, ImageLoader, Win32Host, host_fn, host_table, loud_stop,
    memory::Protection,
};
use hn_image::Loader;
use hn_win32::{Windows, user32};
use std::sync::{
    OnceLock,
    atomic::{AtomicU32, Ordering::Relaxed},
};
const INVALID: u32 = 0x887a0001;
struct Output {
    address: u64,
    width: u32,
    height: u32,
    refs: AtomicU32,
}
static OUTPUT: OnceLock<Output> = OnceLock::new();
fn output() -> &'static Output {
    OUTPUT
        .get()
        .unwrap_or_else(|| loud_stop("uninitialized CE output"))
}
host_fn! {
    pub fn enumerate(_adapter:u64,index:u32,out:*mut u64)->u32 {
        if out.is_null(){return INVALID;}
        let display=output();
        if index!=0 {unsafe{out.write_unaligned(0)};return 0x887a0002;}
        display.refs.fetch_add(1,Relaxed);
        unsafe{out.write_unaligned(display.address)};
        0
    }
}
host_fn! {fn AddRef(_this:u64)->u32 {output().refs.fetch_add(1,Relaxed)+1}}
host_fn! {fn Release(_this:u64)->u32 {
    let old=output().refs.fetch_sub(1,Relaxed);
    if old==0 {loud_stop("unbalanced CE output release");}
    old-1
}}
host_fn! {fn GetDesc(_this:u64,dst:*mut u8)->u32{
    if dst.is_null(){return INVALID;}
    let d=output();
    let mut record=[0u8;96];
    for (i,c) in r"\\.\DISPLAY1".encode_utf16().enumerate(){record[i*2..i*2+2].copy_from_slice(&c.to_le_bytes());}
    // DXGI_OUTPUT_DESC: Rect, AttachedToDesktop, identity rotation and
    // the opaque guest monitor handle. Never a macOS window.
    record[72..76].copy_from_slice(&d.width.to_le_bytes());
    record[76..80].copy_from_slice(&d.height.to_le_bytes());
    record[80]=1;
    record[84]=1;
    record[88..].copy_from_slice(&d.address.to_le_bytes());
    unsafe {dst.copy_from_nonoverlapping(record.as_ptr(),record.len())};
    0
}}
host_fn! {fn GetDisplayModeList(_this:u64,format:u32,flags:u32,count:*mut u32,modes:*mut [u32;7])->u32{
    if count.is_null()||flags&!3!=0{return INVALID;}
    let d=output();
    if format!=28{loud_stop(&format!("CE requested DXGI output format {format}"));}
    // Format 28 is the actual swap chain. One progressive mode. The
    // refresh is the requested cadence, never a speed measurement.
    unsafe {
        let room=if modes.is_null(){0}else{count.read_unaligned()};
        count.write_unaligned(1);
        if !modes.is_null(){
            if room==0{return 0x887a0003;}
            modes.write_unaligned([d.width,d.height,120,1,format,1,0]);
        }
    }
    0
}}
pub fn install(width: u32, height: u32) -> HostResult<()> {
    let mut methods:Vec<HostFunction>=host_table!{"IDXGIOutput":;unfinished:QueryInterface,AddRef,Release,SetPrivateData,SetPrivateDataInterface,GetPrivateData,GetParent,GetDesc,GetDisplayModeList,FindClosestMatchingMode,WaitForVBlank,TakeOwnership,ReleaseOwnership,GetGammaControlCapabilities,SetGammaControl,GetGammaControl,SetDisplaySurface,GetDisplaySurfaceData,GetFrameStatistics}.to_vec();
    for f in host_table! {"IDXGIOutput":AddRef,Release,GetDesc,GetDisplayModeList} {
        let slot = methods
            .iter_mut()
            .find(|m| m.name == f.name)
            .ok_or_else(|| HostError("missing output method".into()))?;
        *slot = *f;
    }
    let address = Windows
        .allocate(None, 8 * (methods.len() as u64 + 1), Protection::ReadWrite)?
        .address;
    // SAFETY: one aligned allocation for this object and its method table.
    unsafe {
        let at = address as *mut u64;
        at.write(address + 8);
        for (i, m) in methods.iter().enumerate() {
            at.add(1 + i).write(Loader.address_of(m));
        }
    }
    OUTPUT
        .set(Output {
            address,
            width,
            height,
            refs: AtomicU32::new(0),
        })
        .map_err(|_| HostError("duplicate CE display".into()))?;
    user32::set_window(Some(user32::Window {
        width: width as i32,
        height: height as i32,
        visible: false,
        focused: true,
        pointer: ((width / 2) as i32, (height / 2) as i32),
    }));
    Ok(())
}

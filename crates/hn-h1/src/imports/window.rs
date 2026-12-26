//! One borderless window. All accessibility and cursor settings are local to
//! the guest. CE must never change the player's macOS accessibility settings.
use super::*;
use hn_win32::user32::WINDOW;
use std::{cell::Cell, sync::Mutex};
macro_rules! user {
    ($ctx:expr, $name:literal, $args:expr $(,)?) => {
        shared!($ctx, "user32.dll", $name, $args)
    };
}
fn rect(c: *mut GuestCtx) -> Option<[i32; 4]> {
    let mut r = [0; 4];
    (user!(c, "GetClientRect", &[WINDOW, r.as_mut_ptr() as u64]) != 0).then_some(r)
}
host_fn! {fn GetSystemMetrics[ctx](i:i32)->i32{
 match i{
 0|16|61|78=>rect(ctx).map_or(0,|r|r[2]),
 1|17|62|79=>rect(ctx).map_or(0,|r|r[3]),
 19|75|80|81=>1, // mouse, wheel, one monitor with one format
 43=>3,
 13|14|49|50=>32,
 36|37|68|69=>4,
 23|76|77|87|0x1000=>0, // standard buttons, origin, no tablet or remote session
 _=>loud_stop(&format!("CE GetSystemMetrics({i})"))
 }
}}
host_fn! {fn GetDC[ctx](h:u64)->u64{user!(ctx,"GetWindowDC",&[h])}}
host_fn! {fn GetDoubleClickTime()->u32{500}}
host_fn! {fn MapWindowPoints[ctx](src:u64,dst:u64,_pts:u64,_count:u32)->i32{
 // Screen, desktop and client coordinates have the same origin.
 if ![src,dst].iter().all(|h|matches!(*h,0|0x10000|WINDOW)){fail(ctx,1400);}else{fail(ctx,0);}0
}}
host_fn! {fn AdjustWindowRectEx[ctx](p:*mut [i32;4],style:u32,menu:u32,ex:u32)->u32{
 if p.is_null(){return fail(ctx,87)}
 // 96 DPI virtual desktop. WS_POPUP (our game) has no frame.
 let frame=if style&0x40000!=0{8}else if style&0xc00000!=0||ex&1!=0{1}else{0};
 let edge=frame+if ex&0x200!=0{2}else{0};
 let top=edge+if style&0xc00000==0xc00000{23}else{0}+if menu!=0{19}else{0};
 unsafe{let [x,y,r,b]=p.read_unaligned();p.write_unaligned([x.saturating_sub(edge),y.saturating_sub(top),r.saturating_add(edge),b.saturating_add(edge)])};1
}}
host_fn! {fn EnumDisplaySettingsA[ctx](device:*const i8,mode:u32,out:*mut u8)->u32{
 if out.is_null()||!matches!(mode,0|0xffffffff|0xfffffffe){return 0}
 let name=br"\\.\DISPLAY1";
 if !device.is_null()&&!unsafe{std::ffi::CStr::from_ptr(device)}.to_bytes().eq_ignore_ascii_case(name){return 0}
 let Some([_,_,w,h])=rect(ctx)else{return 0};
 // DEVMODEA, through dmDisplayFrequency. Only report fields the host supplies.
 unsafe{
 let len=out.add(36).cast::<u16>().read_unaligned();
 if len<124{return fail(ctx,87)}
 out.write_bytes(0,usize::from(len.min(156)));
 out.copy_from_nonoverlapping(name.as_ptr(),name.len());
 out.add(36).cast::<u16>().write_unaligned(len);
 for (off,v) in [(40,0x1c0000u32),(104,32),(108,w as u32),(112,h as u32)]{
 out.add(off).cast::<u32>().write_unaligned(v);
 }
 }1
}}
static SETTINGS: Mutex<[[u32; 6]; 3]> =
    Mutex::new([[8, 0, 0, 0, 0, 0], [8, 0, 0, 0, 0, 0], [24, 0, 0, 0, 0, 0]]);
static SAVER: Mutex<bool> = Mutex::new(false);
host_fn! {fn SystemParametersInfoA[ctx](action:u32,n:u32,p:*mut u32,_flags:u32)->u32{
 if action==17{*SAVER.lock().unwrap_or_else(|e|e.into_inner())=n!=0;return 1}
 if p.is_null(){return fail(ctx,87)}
 if action==16{unsafe{p.write_unaligned(u32::from(*SAVER.lock().unwrap_or_else(|e|e.into_inner())))};return 1}
 if action==48{let Some(r)=rect(ctx)else{return 0};unsafe{p.cast::<[i32;4]>().write_unaligned(r)};return 1}
 let i=match action&!1{0x3a=>0,0x34=>1,0x32=>2,_=>loud_stop(&format!("CE SystemParametersInfoA({action:#x})"))};
 let mut state=SETTINGS.lock().unwrap_or_else(|e|e.into_inner());
 let data=&mut state[i];
 if n!=data[0]||unsafe{p.read_unaligned()}!=n{return fail(ctx,87)}
 unsafe{if action&1==0{p.copy_from_nonoverlapping(data.as_ptr(),n as usize/4)}else{data.as_mut_ptr().copy_from_nonoverlapping(p,n as usize/4)}}
 1
}}
thread_local! {
 static DISPLAY:Cell<i32>=const{Cell::new(0)};
 static CURSOR:Cell<u64>=const{Cell::new(0)};
 static DATA:Cell<u64>=const{Cell::new(0)};
}
host_fn! {fn ShowCursor(show:i32)->i32{
 let count=DISPLAY.get().saturating_add(if show!=0{1}else{-1});
 DISPLAY.set(count);count
}}
host_fn! {fn SetCursor(cursor:u64)->u64{CURSOR.replace(cursor)}}
fn long(c: *mut GuestCtx, h: u64, index: i32, set: Option<u64>) -> u64 {
    if h != WINDOW || rect(c).is_none() {
        return fail(c, 1400) as u64;
    }
    match (index, set) {
        (-16, None) => 0x80000000 | (user!(c, "IsWindowVisible", &[h]) << 28),
        (-20 | -8 | -12, None) => 0,
        (-21, None) => DATA.get(),
        (-21, Some(v)) => DATA.replace(v),
        _ => fail(c, 1413) as u64,
    }
}
host_fn! {fn GetWindowLongPtrA[ctx](h:u64,i:i32)->u64{long(ctx,h,i,None)}}
host_fn! {fn GetWindowLongA[ctx](h:u64,i:i32)->i32{long(ctx,h,i,None)as i32}}
host_fn! {fn SetWindowLongPtrA[ctx](h:u64,i:i32,v:u64)->u64{long(ctx,h,i,Some(v))}}
host_fn! {fn SetWindowLongA[ctx](h:u64,i:i32,v:u32)->i32{long(ctx,h,i,Some(v.into()))as i32}}
host_fn! {fn EnumThreadWindows[ctx](id:u32,callback:u64,arg:u64)->u32{
 if user!(ctx,"GetWindowThreadProcessId",&[WINDOW,0])!=u64::from(id)||id==0||callback==0{return 0}
 unsafe{y0_guest_call(ctx,callback,2,[WINDOW,arg].as_ptr())as u32}
}}
host_fn! {fn RegisterClassA[ctx](class:*const u64)->u16{
 if class.is_null(){return 0}
 let mut ex=[0u64;10];ex[0]=80;
 unsafe{ex[0]|=(class.cast::<u32>().read_unaligned() as u64)<<32;
 ex.as_mut_ptr().add(1).copy_from_nonoverlapping(class.add(1),8)}
 user!(ctx,"RegisterClassExA",&[ex.as_ptr() as u64])as u16
}}
pub(super) static USER: &[HostFunction] = host_table! {"user32.dll":GetSystemMetrics,GetDC,GetDoubleClickTime,MapWindowPoints,AdjustWindowRectEx,EnumDisplaySettingsA,SystemParametersInfoA,ShowCursor,SetCursor,GetWindowLongPtrA,GetWindowLongA,SetWindowLongPtrA,SetWindowLongA,EnumThreadWindows,RegisterClassA};

// Only virtual resources. The actual foreground application, pointer and
// window frame belong to the presenter. No AppKit calls from engine threads.
static TITLE: Mutex<Option<Vec<u8>>> = Mutex::new(None);
static ENABLED: Mutex<bool> = Mutex::new(true);
host_fn! {fn LoadCursorA[ctx](instance:u64,name:u64)->u64{
 if instance!=0||!matches!(name,32512..=32516|32640..=32646|32648..=32651){return fail(ctx,1814)as u64}
 // Resource handles live outside the kernel handle table, like HWND.
 0x43450000_00000000|name
}}
host_fn! {fn GetWindowTextA[ctx](h:u64,out:*mut u8,cap:i32)->i32{
 if h!=WINDOW||rect(ctx).is_none(){return fail(ctx,1400)as i32}
 if out.is_null()||cap<=0{return 0}
 let title=TITLE.lock().unwrap_or_else(|e|e.into_inner());
 let s=title.as_deref().unwrap_or(b"Halo Native");
 let n=s.len().min(cap as usize-1);
 unsafe{out.copy_from_nonoverlapping(s.as_ptr(),n);out.add(n).write(0)};n as i32
}}
host_fn! {fn SetWindowTextA[ctx](h:u64,p:*const i8)->u32{
 if h!=WINDOW||rect(ctx).is_none(){return fail(ctx,1400)}
 let s=if p.is_null(){vec![]}else{unsafe{std::ffi::CStr::from_ptr(p)}.to_bytes().to_vec()};
 *TITLE.lock().unwrap_or_else(|e|e.into_inner())=Some(s);1
}}
host_fn! {fn EnableWindow[ctx](h:u64,on:u32)->u32{
 if h!=WINDOW||rect(ctx).is_none(){return fail(ctx,1400)}
 let mut enabled=ENABLED.lock().unwrap_or_else(|e|e.into_inner());
 let old=!*enabled;*enabled=on!=0;u32::from(old)
}}
host_fn! {fn SetForegroundWindow[ctx](h:u64)->u32{
 // A background game may never steal focus from another Mac app.
 u32::from(h==WINDOW&&user!(ctx,"GetForegroundWindow",&[])==WINDOW&&*ENABLED.lock().unwrap_or_else(|e|e.into_inner()))
}}
host_fn! {fn SetFocus[ctx](h:u64)->u64{
 let current=user!(ctx,"GetFocus",&[]);
 if h==WINDOW&&current==WINDOW&&*ENABLED.lock().unwrap_or_else(|e|e.into_inner()){current}else{fail(ctx,if h==WINDOW{5}else{1400})as u64}
}}
host_fn! {fn MoveWindow[ctx](h:u64,x:i32,y:i32,w:i32,height:i32,repaint:u32)->u32{
 if h!=WINDOW{return fail(ctx,1400)}
 if rect(ctx)!=Some([x,y,w,height])||x!=0||y!=0{return fail(ctx,5)}
 if repaint!=0{return user!(ctx,"InvalidateRect",&[h,0,1])as u32}1
}}
pub(super) static RESOURCES: &[HostFunction] = host_table! {"user32.dll":LoadCursorA,SetWindowTextA,EnableWindow,SetForegroundWindow,SetFocus,MoveWindow};
pub(super) static TITLE_READ: &[HostFunction] = host_table! {"user32.dll":GetWindowTextA};

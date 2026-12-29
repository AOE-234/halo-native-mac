//! The one-window game pump. Message timers are delivered by the calling
//! thread, never by a macOS callback. Waits release the game turn via Sleep.
use super::*;
use hn_win32::{tick_count_ms, timer_clock, user32::WINDOW};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    time::Duration,
};
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Message {
    window: u64,
    id: u32,
    pad: u32,
    w: u64,
    l: u64,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
const _: () = assert!(std::mem::size_of::<Message>() == 48);
struct Timer {
    /// By [`timer_clock`], as every time here.
    at: Duration,
    period: Duration,
    callback: u64,
}
#[derive(Default)]
struct Pump {
    posts: VecDeque<Message>,
    timers: BTreeMap<(u64, u64), Timer>,
    serial: u64,
}
thread_local! {static PUMP:RefCell<Pump>=RefCell::default();}
fn message(h: u64, id: u32, w: u64, l: u64) -> Message {
    Message {
        window: h,
        id,
        w,
        l,
        time: tick_count_ms() as u32,
        ..Default::default()
    }
}
fn post(m: Message) -> bool {
    PUMP.with_borrow_mut(|p| {
        if p.posts.len() >= 10000 {
            return false;
        }
        p.posts.push_back(m);
        true
    })
}
fn peek(window: u64, min: u32, max: u32, remove: bool, mask: u32) -> Option<Message> {
    PUMP.with_borrow_mut(|pump| {
        let now = timer_clock();
        let Pump { posts, timers, .. } = pump;
        for (&(hwnd, id), t) in timers {
            if now >= t.at
                && !posts
                    .iter()
                    .any(|m| m.id == 0x113 && m.window == hwnd && m.w == id)
            {
                posts.push_back(message(hwnd, 0x113, id, t.callback));
                t.at = now + t.period;
            }
        }
        let i = posts.iter().position(|m| {
            let kind = match m.id {
                0x113 => 16,
                0xf => 32,
                0x100..=0x109 => 1,
                _ => 8,
            };
            let matches_window =
                window == 0 || window == m.window || (window == u64::MAX && m.window == 0);
            m.id == 18
                || (matches_window
                    && ((min == 0 && max == 0) || (min..=max).contains(&m.id))
                    && (mask == 0 || mask & kind != 0))
        })?;
        if remove {
            posts.remove(i)
        } else {
            posts.get(i).copied()
        }
    })
}
host_fn! {fn PostMessageA[ctx](h:u64,id:u32,w:u64,l:u64)->u32{
 if h!=0&&h!=WINDOW{return fail(ctx,1400)}
 if !post(message(h,id,w,l)){return fail(ctx,1816)}1
}}
host_fn! {fn PeekMessageA[ctx](p:*mut Message,h:u64,min:u32,max:u32,flags:u32)->u32{
 if p.is_null(){return fail(ctx,87)}
 let Some(m)=peek(h,min,max,flags&1!=0,flags>>16)else{return 0};
 unsafe{p.write_unaligned(m)};1
}}
host_fn! {fn GetMessageA[ctx](p:*mut Message,h:u64,min:u32,max:u32)->i32{
 if p.is_null()||!matches!(h,0|WINDOW|u64::MAX){fail(ctx,87);return -1}
 loop{
 if let Some(m)=peek(h,min,max,true,0){unsafe{p.write_unaligned(m)};return i32::from(m.id!=18)}
 kernel!(ctx,"Sleep",&[1]);
 }
}}
host_fn! {fn SetTimer[ctx](h:u64,id:u64,ms:u32,callback:u64)->u64{
 if !matches!(h,0|WINDOW){return fail(ctx,1400)as u64}
 let period=Duration::from_millis(u64::from(ms.clamp(10,0x7fffffff)));
 PUMP.with_borrow_mut(|p|{
 let mut id=id;
 if h==0&&!p.timers.contains_key(&(h,id)){p.serial=p.serial.wrapping_add(1).max(1);id=p.serial}
 p.timers.insert((h,id),Timer{at:timer_clock()+period,period,callback});
 id.max(1)
 })
}}
host_fn! {fn KillTimer(h:u64,id:u64)->u32{u32::from(PUMP.with_borrow_mut(|p|p.timers.remove(&(h,id)).is_some()))}}
host_fn! {fn WaitMessage[ctx]()->u32{
 while peek(0,0,0,false,0).is_none(){kernel!(ctx,"Sleep",&[1]);}1
}}
host_fn! {fn MsgWaitForMultipleObjects[ctx](n:u32,handles:u64,all:u32,ms:u32,mask:u32)->u32{
 if n>63||(n!=0&&handles==0){fail(ctx,87);return u32::MAX}
 let start=timer_clock();
 loop{
 let event=mask!=0&&peek(0,0,0,false,mask).is_some();
 if n!=0&&(all==0||event){
 let r=kernel!(ctx,"WaitForMultipleObjects",&[n.into(),handles,all.into(),0])as u32;
 if r!=258{return r}
 }
 if event&&(all==0||n==0){return n}
 if ms!=u32::MAX&&timer_clock()-start>=Duration::from_millis(ms.into()){return 258}
 kernel!(ctx,"Sleep",&[1]);
 }
}}
host_fn! {fn TranslateMessage(p:*const Message)->u32{
 if p.is_null(){return 0}
 let m=unsafe{p.read_unaligned()};
 if matches!(m.id,0x100|0x104){
 let c=match m.w{65..=90=>m.w+32,48..=57|8|9|13|27|32=>m.w,_=>return 1};
 post(message(m.window,m.id+2,c,m.l));
 }
 u32::from(matches!(m.id,0x100|0x101|0x104|0x105))
}}
fn default_message(c: *mut GuestCtx, h: u64, id: u32, w: u64, l: u64) -> u64 {
    if h != WINDOW {
        return fail(c, 1400) as u64;
    }
    match id {
        0x0d => shared!(c, "user32.dll", "GetWindowTextA", &[h, l, w]),
        0x0e => {
            let mut s = [0u8; 256];
            shared!(
                c,
                "user32.dll",
                "GetWindowTextA",
                &[h, s.as_mut_ptr() as u64, 256],
            )
        }
        0x10 => {
            post(message(0, 18, 0, 0));
            0
        }
        0x84 => 1,
        0 | 0xf | 0x113 | 0x100..=0x109 | 0x200..=0x20e => 0,
        _ => loud_stop(&format!("CE window message {id:#x}")),
    }
}
host_fn! {fn DispatchMessageA[ctx](p:*const Message)->u64{
 if p.is_null(){return 0}
 let m=unsafe{p.read_unaligned()};
 if m.id==0x113&&m.l!=0{
 unsafe{y0_guest_call(ctx,m.l,4,[m.window,0x113,m.w,m.time.into()].as_ptr())};return 0
 }
 if m.window==0{return 0}
 default_message(ctx,m.window,m.id,m.w,m.l)
}}
host_fn! {fn DefWindowProcA[ctx](h:u64,id:u32,w:u64,l:u64)->u64{default_message(ctx,h,id,w,l)}}
host_fn! {fn SendMessageA[ctx](h:u64,id:u32,w:u64,l:u64)->u64{default_message(ctx,h,id,w,l)}}
host_fn! {fn InvalidateRect[ctx](h:u64,_rect:u64,_erase:u32)->u32{
 if !matches!(h,0|WINDOW){return fail(ctx,1400)}
 u32::from(peek(WINDOW,15,15,false,32).is_some()||post(message(WINDOW,15,0,0)))
}}
host_fn! {fn UpdateWindow[ctx](h:u64)->u32{
 if h!=WINDOW{return fail(ctx,1400)}
 if let Some(m)=peek(h,15,15,true,32){default_message(ctx,h,m.id,m.w,m.l);}
 1
}}
pub(super) static USER: &[HostFunction] = host_table! {"user32.dll":PostMessageA,PeekMessageA,GetMessageA,SetTimer,KillTimer,WaitMessage,MsgWaitForMultipleObjects,TranslateMessage,DispatchMessageA,DefWindowProcA,SendMessageA,InvalidateRect,UpdateWindow};

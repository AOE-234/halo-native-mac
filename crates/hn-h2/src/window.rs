//! The presentation window belongs to hn-present. The game can also
//! register private message windows. Queue and dispatch only inside the
//! guest, never through AppKit. Do not hold the lock across a callback.
use crate::imports::{call, k, wide};
use hn_abi::{GuestCtx, HostFunction, ImageLoader, call_guest, host_fn, host_table, loud_stop};
use hn_win32::user32::WINDOW;
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::CStr,
    sync::{LazyLock, Mutex},
};
#[derive(Default)]
struct Window {
    thread: u32,
    class: u64,
    data: BTreeMap<i32, u64>,
    enabled: bool,
    rect: [i32; 4],
    tracking: Option<(u32, u32, u32, (i32, i32))>,
}
#[derive(Default)]
struct State {
    classes: BTreeMap<String, (u64, u64)>,
    windows: BTreeMap<u64, Window>,
    messages: VecDeque<(u32, Message)>,
    next: u64,
    controls: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Message {
    window: u64,
    code: u32,
    pad: u32,
    w: u64,
    l: u64,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    let mut s = State::default();
    // Full-screen, borderless host. Only the guest's window metadata changes.
    s.windows.insert(
        WINDOW,
        Window {
            enabled: true,
            data: BTreeMap::from([(-16, 0x90000000), (-6, crate::FILES[0].base)]),
            ..Window::default()
        },
    );
    Mutex::new(s)
});
fn name(p: u64, unicode: bool) -> String {
    if p <= 65535 {
        return format!("#{p}");
    }
    if unicode {
        String::from_utf16_lossy(&wide(p as *const u16)).to_lowercase()
    } else {
        unsafe { CStr::from_ptr(p as *const i8) }
            .to_string_lossy()
            .to_lowercase()
    }
}
fn register(ctx: *mut GuestCtx, p: *const u64, extended: bool, unicode: bool) -> u16 {
    if p.is_null() || extended && unsafe { p.cast::<u32>().read_unaligned() } != 80 {
        return 0;
    }
    let key = name(unsafe { p.add(8).read_unaligned() }, unicode);
    let proc = unsafe { p.add(1).read_unaligned() };
    let mut s = STATE.lock().unwrap();
    if s.classes.contains_key(&key) {
        drop(s);
        k!(ctx, "SetLastError", &[1410]);
        return 0;
    }
    let id = (0xc000..0x10000).find(|&a| !s.classes.values().any(|&(n, _)| a == n));
    let Some(id) = id else { return 0 };
    s.classes.insert(key, (id, proc));
    id as u16
}
host_fn! {
    fn RegisterClassA[ctx](p: *const u64) -> u16 {
        register(ctx, p, false, false)
    }
}
host_fn! {
    fn RegisterClassExA[ctx](p:*const u64)->u16 {
        register(ctx,p,true,false)
    }
}
host_fn! {
    fn RegisterClassExW[ctx](p: *const u64) -> u16 {
        register(ctx, p, true, true)
    }
}
host_fn! {
    fn UnregisterClassA(p: u64, _module: u64) -> u32 {
        let key = name(p, false);
        let mut s = STATE.lock().unwrap();
        let Some(&(id, _)) = s.classes.get(&key) else {
            return 0;
        };
        if s.windows.values().any(|w| w.class == id) {
            return 0;
        }
        s.classes.remove(&key);
        1
    }
}
fn value(h: u64, idx: i32, new: Option<u64>) -> u64 {
    let mut s = STATE.lock().unwrap();
    let Some(win) = s.windows.get_mut(&h) else {
        return 0;
    };
    if let Some(v) = new {
        win.data.insert(idx, v).unwrap_or(0)
    } else {
        win.data.get(&idx).copied().unwrap_or(0)
    }
}
host_fn! {
    fn GetWindowLongA(h: u64, i: i32) -> u32 {
        value(h, i, None) as u32
    }
}
host_fn! {
    fn GetWindowLongPtrA(h: u64, i: i32) -> u64 {
        value(h, i, None)
    }
}
host_fn! {
    fn GetWindowLongPtrW(h: u64, i: i32) -> u64 {
        value(h, i, None)
    }
}
host_fn! {
    fn SetWindowLongA(h: u64, i: i32, v: u32) -> u32 {
        value(h, i, Some(v.into())) as u32
    }
}
host_fn! {
    fn SetWindowLongPtrA(h: u64, i: i32, v: u64) -> u64 {
        value(h, i, Some(v))
    }
}
host_fn! {
    fn EnableWindow(h: u64, enable: u32) -> u32 {
        let mut s = STATE.lock().unwrap();
        if let Some(w) = s.windows.get_mut(&h) {
            let old = w.enabled;
            w.enabled = enable != 0;
            return (!old).into();
        }
        0
    }
}
fn default_proc(ctx: *mut GuestCtx, h: u64, m: u32, w: u64, l: u64) -> u64 {
    let class = STATE.lock().unwrap().windows.get(&h).map(|win| win.class);
    match (class, m) {
        (Some(0x81), 0x402) => return value(h, 0x402, Some(w)),
        (Some(0x81), 0x408) => return value(h, 0x402, None),
        (Some(0x82), 0x464) => {
            value(h, 0x465, Some(0));
            value(h, 0x469, Some(0));
            return 0;
        }
        (Some(0x82), 0x465) => {
            value(h, 0x465, Some(l));
            value(h, 0x469, Some(4));
            return 0;
        }
        (Some(0x82), 0x466) if l != 0 => {
            unsafe { (l as *mut u32).write_unaligned(value(h, 0x465, None) as u32) };
            return value(h, 0x469, None);
        }
        (Some(0x82), 0x469) => return u64::from(value(h, 0x469, None) == 0),
        _ => {}
    }
    match m {
        0x81 | 0x84 => 1, // WM_NCCREATE, HTCLIENT
        0x10 => {
            destroy(ctx, h);
            0
        }
        0xf => {
            let mut paint = [0u64; 9];
            let p = paint.as_mut_ptr() as u64;
            if paint_begin(ctx, h, p) != 0 {
                call!(ctx, "user32.dll", "ReleaseDC", &[h, paint[0]]);
            }
            0
        }
        0xf0 => value(h, 0xf0, None),
        0xf1 => {
            value(h, 0xf0, Some(w));
            0
        }
        0xd => call!(ctx, "user32.dll", "GetWindowTextA", &[h, l, w]),
        _ => 0, // unhandled window messages have no result
    }
}
fn send(ctx: *mut GuestCtx, h: u64, m: u32, w: u64, l: u64) -> u64 {
    let addr = value(h, -4, None);
    if addr == 0 {
        return default_proc(ctx, h, m, w, l);
    }
    let f = hn_image::Loader
        .function_at(addr)
        .unwrap_or_else(|| loud_stop("Halo 2: invalid WNDPROC"));
    unsafe { call_guest(ctx, f, &[h, m.into(), w, l]) }
}
fn destroy(ctx: *mut GuestCtx, h: u64) -> u32 {
    if h == WINDOW || h == 0 {
        return 0;
    }
    let Some(mut win) = STATE.lock().unwrap().windows.remove(&h) else {
        return 0;
    };
    if let Some(addr) = win.data.remove(&-4).filter(|&x| x != 0) {
        let f = hn_image::Loader
            .function_at(addr)
            .unwrap_or_else(|| loud_stop("DestroyWindow WNDPROC"));
        for msg in [2, 0x82] {
            unsafe {
                call_guest(ctx, f, &[h, msg, 0, 0]);
            }
        }
    }
    STATE
        .lock()
        .unwrap()
        .messages
        .retain(|(_, m)| m.window != h);
    1
}
host_fn! {
    fn DestroyWindow[ctx](h: u64) -> u32 {
        destroy(ctx, h)
    }
}
macro_rules! create_window {
    ($create:ident,$unicode:literal) => {
    host_fn! {
    fn $create[ctx](
        ex: u32,
        class: u64,
        title: u64,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: u64,
        menu: u64,
        module: u64,
        param: u64,
    ) -> u64 {
        let thread = k!(ctx, "GetCurrentThreadId", &[]) as u32;
        create(ctx, thread, $unicode, Create {ex,class,title,style,x,y,width,height,parent,menu,module,param})
    }
}
    };
}
create_window!(CreateWindowExW, true);
create_window!(CreateWindowExA, false);
struct Create {
    ex: u32,
    class: u64,
    title: u64,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: u64,
    menu: u64,
    module: u64,
    param: u64,
}
fn create(ctx: *mut GuestCtx, thread: u32, unicode: bool, c: Create) -> u64 {
    let Create {
        ex,
        class,
        title,
        style,
        x,
        y,
        width,
        height,
        parent,
        menu,
        module,
        param,
    } = c;
    let key = name(class, unicode);
    let h = {
        let mut s = STATE.lock().unwrap();
        let found = if class <= 65535 {
            s.classes.values().find(|&&(a, _)| a == class)
        } else {
            s.classes.get(&key)
        };
        let (atom, proc) = match found {
            Some(&p) => p,
            None if key == "button" => (0x80, 0),
            None if key == "msctls_progress32" && s.controls & 32 != 0 => (0x81, 0),
            None if key == "sysipaddress32" && s.controls & 0x800 != 0 => (0x82, 0),
            None => {
                drop(s);
                k!(ctx, "SetLastError", &[1407]);
                return 0;
            }
        };
        s.next += 1;
        let h = 0x20000 + s.next;
        let data = BTreeMap::from([
            (-4, proc),
            (-6, module),
            (-8, parent),
            (-12, menu),
            (-16, style.into()),
            (-20, ex.into()),
        ]);
        s.windows.insert(
            h,
            Window {
                thread,
                rect: [
                    x,
                    y,
                    x.saturating_add(width.max(0)),
                    y.saturating_add(height.max(0)),
                ],
                tracking: None,
                class: atom,
                data,
                enabled: style & 0x8000000 == 0,
            },
        );
        h
    };
    let pair = |lo: i32, hi: i32| lo as u32 as u64 | ((hi as u64) << 32);
    let mut create = [
        param,
        module,
        menu,
        parent,
        pair(height, width),
        pair(y, x),
        style.into(),
        title,
        class,
        ex.into(),
    ];
    let p = create.as_mut_ptr() as u64;
    if send(ctx, h, 0x81, 0, p) == 0 || send(ctx, h, 1, 0, p) as i32 == -1 {
        destroy(ctx, h);
        return 0;
    }
    h
}
host_fn! {
    fn PostMessageA[ctx](h: u64, code: u32, w: u64, l: u64) -> u32 {
        let current = k!(ctx, "GetCurrentThreadId", &[]) as u32;
        let time = k!(ctx, "GetTickCount", &[]) as u32;
        let mut s = STATE.lock().unwrap();
        let id = match s.windows.get(&h) {
            Some(win) if win.thread != 0 => win.thread,
            Some(_) => current,
            None if h == 0 => current,
            None => return 0,
        };
        if s.messages.len() >= 10000 {
            return 0;
        }
        s.messages.push_back((
            id,
            Message {
                window: h,
                code,
                w,
                l,
                time,
                ..Message::default()
            },
        ));
        1
    }
}
fn get(
    ctx: *mut GuestCtx,
    out: *mut Message,
    h: u64,
    min: u32,
    max: u32,
    flags: u32,
    wait: bool,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    let tid = k!(ctx, "GetCurrentThreadId", &[]) as u32;
    loop {
        mouse_events(ctx, tid);
        {
            let mut s = STATE.lock().unwrap();
            if let Some(i) = s.messages.iter().position(|(id, m)| {
                *id == tid
                    && (h == 0 || h == m.window || (h == u64::MAX && m.window == 0))
                    && (m.code == 18 || (min == 0 && max == 0) || (min..=max).contains(&m.code))
            }) {
                let msg = s.messages[i].1;
                if flags & 1 != 0 {
                    s.messages.remove(i);
                }
                unsafe { out.write_unaligned(msg) };
                return i32::from(!wait || msg.code != 18);
            }
        }
        if !wait {
            return 0;
        }
        k!(ctx, "Sleep", &[1]);
    }
}
macro_rules! messages{
 ($peek:ident,$get:ident,$send:ident,$def:ident,$dispatch:ident)=>{
 host_fn!{fn $peek[ctx](out:*mut Message,h:u64,a:u32,b:u32,f:u32)->i32{get(ctx,out,h,a,b,f,false)}}
 host_fn!{fn $get[ctx](out:*mut Message,h:u64,a:u32,b:u32)->i32{get(ctx,out,h,a,b,1,true)}}
 host_fn!{fn $send[ctx](h:u64,m:u32,w:u64,l:u64)->u64{send(ctx,h,m,w,l)}}
 host_fn!{fn $def[ctx](h:u64,m:u32,w:u64,l:u64)->u64{default_proc(ctx,h,m,w,l)}}
 host_fn!{fn $dispatch[ctx](p:*const Message)->u64{
    if p.is_null(){return 0}
    let m=unsafe{p.read_unaligned()};if m.window==0{return 0}
    send(ctx,m.window,m.code,m.w,m.l)
 }}
 }}
messages!(
    PeekMessageA,
    GetMessageA,
    SendMessageA,
    DefWindowProcA,
    DispatchMessageA
);
messages!(
    PeekMessageW,
    GetMessageW,
    SendMessageW,
    DefWindowProcW,
    DispatchMessageW
);
host_fn! {
    fn WaitMessage[ctx]() -> u32 {
        let mut msg = Message::default();
        get(ctx, &raw mut msg, 0, 0, 0, 0, true);
        1
    }
}
host_fn! {
    fn TranslateMessage[ctx](p: *const Message) -> u32 {
        if p.is_null() {
            return 0;
        }
        let m = unsafe { p.read_unaligned() };
        match m.code {
            0x100 | 0x104 => {
                let key = m.w as u32;
                let shifted = call!(ctx, "user32.dll", "GetKeyState", &[16]) & 0x8000 != 0;
                let Some(ch) = crate::keys::character(key, shifted, false) else {
                    return 0;
                };
                call!(
                    ctx,
                    "user32.dll",
                    "PostMessageA",
                    &[m.window, (m.code + 2).into(), ch.into(), m.l],
                ) as u32
            }
            _ => 0,
        }
    }
}
host_fn! {
    fn GetDC[ctx](h: u64) -> u64 {
        call!(ctx, "user32.dll", "GetWindowDC", &[h])
    }
}
fn paint_begin(ctx: *mut GuestCtx, h: u64, p: u64) -> u64 {
    if p == 0 {
        return 0;
    }
    let mut paint = [0u64; 9];
    let dc = call!(ctx, "user32.dll", "GetWindowDC", &[h]);
    paint[0] = dc;
    if h == WINDOW {
        call!(
            ctx,
            "user32.dll",
            "GetClientRect",
            &[h, paint.as_mut_ptr() as u64 + 12],
        );
    }
    unsafe { (p as *mut [u64; 9]).write_unaligned(paint) };
    dc
}
host_fn! {
    fn BeginPaint[ctx](h: u64, p: u64) -> u64 {
        paint_begin(ctx, h, p)
    }
}
host_fn! {
    fn EndPaint[ctx](h: u64, p: *const u64) -> u32 {
        if p.is_null() {
            return 0;
        }
        call!(
            ctx,
            "user32.dll",
            "ReleaseDC",
            &[h, unsafe { p.read_unaligned() }],
        ) as u32
    }
}
host_fn! {
    fn PatBlt[ctx](dc: u64, x: i32, y: i32, w: i32, h: i32, rop: u32) -> u32 {
        if !matches!(rop, 0x42 | 0xff0062 | 0xf00021 | 0x5a0049 | 0x550009)
            || w == i32::MIN
            || h == i32::MIN
        {
            return 0;
        }
        call!(
            ctx,
            "gdi32.dll",
            "BitBlt",
            &[
                dc,
                x as u64,
                y as u64,
                w as u64,
                h as u64,
                0,
                0,
                0,
                rop.into(),
            ],
        ) as u32
    }
}
host_fn! {
    fn SetKeyboardState(p: *const u8) -> u32 {
        if p.is_null() {
            return 0;
        }
        for i in 0..256 {
            hn_win32::user32::set_key(i as u8, unsafe { p.add(i).read() } & 128 != 0)
        }
        1
    }
}
thread_local! {static CURSOR:std::cell::Cell<i32>=const{std::cell::Cell::new(0)};}
host_fn! {
    fn ShowCursor(show: u32) -> i32 {
        CURSOR.with(|c| {
            let n = c.get().saturating_add(if show != 0 { 1 } else { -1 });
            c.set(n);
            n
        })
    }
}
host_fn! {
    fn SetForegroundWindow[ctx](h: u64) -> u32 {
        u32::from(h != 0 && call!(ctx, "user32.dll", "GetForegroundWindow", &[]) == h)
    }
}
host_fn! {
    fn SetFocus[ctx](h: u64) -> u64 {
        let focused = call!(ctx, "user32.dll", "GetFocus", &[]);
        if focused == h { h } else { 0 }
    }
}
host_fn! {
    fn UpdateWindow[ctx](h: u64) -> u32 {
        if !STATE.lock().unwrap().windows.contains_key(&h) {
            return 0;
        }
        send(ctx, h, 15, 0, 0);
        1
    }
}
host_fn! {
    fn MoveWindow[ctx](h: u64, x: i32, y: i32, w: i32, height: i32, repaint: u32) -> u32 {
        unsafe { call_guest(ctx,SetWindowPos,&[
                h,
                0,
                x as u64,
                y as u64,
                w as u64,
                height as u64,
                if repaint == 0 { 28 } else { 20 },
            ],
        ) as u32 }
    }
}
pub const GDI: &[HostFunction] = host_table! {"gdi32.dll":PatBlt,GetStockObject};
pub const USER: &[HostFunction] = host_table! {"user32.dll":GetDC,BeginPaint,EndPaint,SetKeyboardState,ShowCursor,SetForegroundWindow,SetFocus,MoveWindow,UpdateWindow,EnableWindow,GetWindowLongA,GetWindowLongPtrA,GetWindowLongPtrW,SetWindowLongA,SetWindowLongPtrA,RegisterClassA,RegisterClassExW,UnregisterClassA,CreateWindowExA,CreateWindowExW,DestroyWindow,PostMessageA,PeekMessageA,GetMessageA,SendMessageA,DefWindowProcA,DispatchMessageA,PeekMessageW,GetMessageW,SendMessageW,DefWindowProcW,DispatchMessageW,WaitMessage,TranslateMessage};

// The one mode the guest sees is the host's current drawing surface.
// A different mode is not available. Never touch macOS display settings.
fn extent(ctx: *mut GuestCtx) -> Option<(u32, u32)> {
    let mut rect = [0i32; 4];
    if call!(
        ctx,
        "user32.dll",
        "GetClientRect",
        &[WINDOW, rect.as_mut_ptr() as u64],
    ) == 0
    {
        return None;
    }
    Some((rect[2] as u32, rect[3] as u32))
}
host_fn! {
    fn EnumDisplaySettingsA[ctx](name: u64, index: u32, mode: *mut u8) -> u32 {
        if name != 0
            || !matches!(index, 0 | 0xffffffff | 0xfffffffe)
            || mode.is_null()
            || unsafe { mode.add(36).cast::<u16>().read_unaligned() } < 156
        {
            return 0;
        }
        let Some((w, h)) = extent(ctx) else { return 0 };
        let mut bytes = [0u8; 156];
        bytes[..11].copy_from_slice(b"Halo Native");
        bytes[36..38].copy_from_slice(&156u16.to_le_bytes());
        // 0 Hz denotes the hardware default, not a measured refresh rate.
        for (at, value) in [(40, 0x5c0000u32), (104, 32), (108, w), (112, h), (120, 0)] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        unsafe { mode.copy_from_nonoverlapping(bytes.as_ptr(), 156) };
        1
    }
}
host_fn! {
    fn ChangeDisplaySettingsA[ctx](mode: *const u8, flags: u32) -> i32 {
        if flags & !6 != 0 {
            return -4;
        }
        if mode.is_null() {
            return 0;
        }
        if unsafe { mode.add(36).cast::<u16>().read_unaligned() } < 156 {
            return -5;
        }
        let Some((w, h)) = extent(ctx) else { return -1 };
        let field = |at| unsafe { mode.add(at).cast::<u32>().read_unaligned() };
        let bits = field(40);
        for (mask, at, want) in [
            (0x40000, 104, 32),
            (0x80000, 108, w),
            (0x100000, 112, h),
            (0x400000, 120, 0),
        ] {
            if bits & mask != 0 && field(at) != want {
                return -2;
            }
        }
        0
    }
}
pub const DISPLAY: &[HostFunction] =
    host_table! {"user32.dll":EnumDisplaySettingsA,ChangeDisplaySettingsA};

// The two startup registrations use the default arrow and application
// icon. There are no icon resources in this DLL. Return the normal missing
// resource error so 950c42 and 95613a select the stock application icon.
fn resource(ctx: *mut GuestCtx, module: u64, id: u64, kind: u32) -> u64 {
    if module == 0 && id == 0x7f00 && matches!(kind, 1 | 2) {
        return 0x4842_0000_0000 | (u64::from(kind) << 16) | id;
    }
    k!(ctx, "SetLastError", &[1813]);
    0
}
host_fn! {fn LoadCursorA[ctx](module:u64,id:u64)->u64 {resource(ctx,module,id,2)}}
host_fn! {fn LoadIconA[ctx](module:u64,id:u64)->u64 {resource(ctx,module,id,1)}}
host_fn! {
    fn LoadImageA[ctx](module:u64,id:u64,kind:u32,_x:i32,_y:i32,flags:u32)->u64{
        if flags&0x10!=0 {k!(ctx,"SetLastError",&[5]);return 0}
        resource(ctx,module,id,kind)
    }
}
host_fn! {
    fn GetStockObject[ctx](id:u32)->u64 {
        // hn-win32/c/gdi.c init_stock allocates the six brushes first.
        // GetObjectA initializes the table and checks the shared handle
        // really identifies the requested brush before it is handed out.
        let Some(&color)=[0xffffffu32,0xc0c0c0,0x808080,0x404040,0,0].get(id as usize) else {
            loud_stop("Halo 2 GetStockObject: expected a stock brush")
        };
        let brush=0x0102_0001+u64::from(id);
        let mut data=[0u32;4];
        if call!(ctx,"gdi32.dll","GetObjectA",&[brush,16,data.as_mut_ptr()as u64])!=16
            || data[0]!=u32::from(id==5) || data[1]!=color {
            loud_stop("Halo 2 GetStockObject: shared brush layout changed")
        }
        brush
    }
}
// 2ebc90 saves/restores StickyKeys, ToggleKeys and FilterKeys. These are
// private guest preferences. The host never changes Mac accessibility.
static ACCESS: Mutex<[[u32; 6]; 3]> =
    Mutex::new([[8, 0, 0, 0, 0, 0], [8, 0, 0, 0, 0, 0], [24, 0, 0, 0, 0, 0]]);
host_fn! {
    fn SystemParametersInfoA[ctx](action:u32,size:u32,data:*mut u32,flags:u32)->u32 {
        let index=match action {
            0x3a|0x3b=>0,0x34|0x35=>1,0x32|0x33=>2,
            _=>loud_stop("Halo 2 SystemParametersInfoA: unknown action")
        };
        let expected=if index==2{24}else{8};
        if flags!=0 || size!=expected || data.is_null() || unsafe{data.read_unaligned()}!=size {
            k!(ctx,"SetLastError",&[87]);return 0;
        }
        let mut settings=ACCESS.lock().unwrap();
        for (i, item) in settings[index][..size as usize/4].iter_mut().enumerate().skip(1) {
            let field=unsafe{data.add(i)};
            if action&1==0 {unsafe{field.write_unaligned(*item)}}
            else {*item=unsafe{field.read_unaligned()}}
        }
        1
    }
}
// No title bar, menu or non-client border in the presentation host.
fn adjust(ctx: *mut GuestCtx, p: *mut [i32; 4], menu: u32) -> u32 {
    if p.is_null() || menu != 0 {
        k!(ctx, "SetLastError", &[87]);
        return 0;
    }
    let [x, y, r, b] = unsafe { p.read_unaligned() };
    u32::from(x <= r && y <= b)
}
host_fn! {fn AdjustWindowRect[ctx](p:*mut [i32;4],_style:u32,menu:u32)->u32{adjust(ctx,p,menu)}}
host_fn! {fn AdjustWindowRectEx[ctx](p:*mut [i32;4],_style:u32,menu:u32,_ex:u32)->u32{adjust(ctx,p,menu)}}
host_fn! {
    fn SwitchToThisWindow[ctx](h:u64,_alt:u32){
        // EnumWindows exposes only the presentation window. Respect the
        // same focus policy as SetForegroundWindow.
        if h!=0 {call!(ctx,"user32.dll","SetForegroundWindow",&[h]);}
    }
}
host_fn! {fn InitCommonControls(){STATE.lock().unwrap().controls|=0x20;}}
host_fn! {
    fn InitCommonControlsEx[ctx](p:*const [u32;2])->u32{
        if !p.is_null(){
            let [size,classes]=unsafe{p.read_unaligned()};
            if size==8 && classes & !0x820 ==0 {
                STATE.lock().unwrap().controls|=classes;
                return 1;
            }
        }
        k!(ctx,"SetLastError",&[87]);0
    }
}
pub const CONTROLS: &[HostFunction] = &[
    HostFunction {
        dll: "comctl32.dll",
        name: "#17",
        finished: true,
        call: InitCommonControls,
    },
    HostFunction {
        dll: "comctl32.dll",
        name: "InitCommonControlsEx",
        finished: true,
        call: InitCommonControlsEx,
    },
];

pub(crate) fn rectangle(ctx: *mut GuestCtx, h: u64, client: bool, out: *mut [i32; 4]) -> u32 {
    if out.is_null() {
        return 0;
    }
    if h == WINDOW {
        let args = [h, out as u64];
        return if client {
            call!(ctx, "user32.dll", "GetClientRect", &args)
        } else {
            call!(ctx, "user32.dll", "GetWindowRect", &args)
        } as u32;
    }
    let s = STATE.lock().unwrap();
    let Some(w) = s.windows.get(&h) else { return 0 };
    let [x, y, r, b] = w.rect;
    let rect = if client {
        [0, 0, r.saturating_sub(x), b.saturating_sub(y)]
    } else {
        w.rect
    };
    unsafe { out.write_unaligned(rect) };
    1
}
host_fn! {fn GetWindowRect[ctx](h:u64,out:*mut [i32;4])->u32{rectangle(ctx,h,false,out)}}
host_fn! {fn GetClientRect[ctx](h:u64,out:*mut [i32;4])->u32{rectangle(ctx,h,true,out)}}
host_fn! {
    fn SetWindowPos[ctx](h:u64,after:u64,x:i32,y:i32,w:i32,height:i32,flags:u32)->u32{
        if h==WINDOW{return call!(ctx,"user32.dll","SetWindowPos",&[h,after,x as u64,y as u64,w as u64,height as u64,flags.into()])as u32}
        let mut s=STATE.lock().unwrap();
        let Some(win)=s.windows.get_mut(&h) else{return 0};
        let [a,b,r,d]=win.rect;
        let (w,height)=if flags&1!=0{(r.saturating_sub(a),d.saturating_sub(b))}else{(w.max(0),height.max(0))};
        let (x,y)=if flags&2!=0{(a,b)}else{(x,y)};
        win.rect=[x,y,x.saturating_add(w),y.saturating_add(height)];
        let style=win.data.entry(-16).or_default();
        if flags&0x40!=0{*style|=0x10000000}
        if flags&0x80!=0{*style&=!0x10000000}
        1
    }
}
host_fn! {
    fn ShowWindow[ctx](h:u64,mode:u32)->u32{
        if h==WINDOW{return call!(ctx,"user32.dll","ShowWindow",&[h,mode.into()])as u32}
        let mut s=STATE.lock().unwrap();
        let Some(win)=s.windows.get_mut(&h) else{return 0};
        let style=win.data.entry(-16).or_default();
        let old=*style & 0x10000000;
        if mode==0{*style&=!0x10000000}else{*style|=0x10000000}
        u32::from(old!=0)
    }
}
fn pointer(ctx: *mut GuestCtx) -> (i32, i32) {
    let mut point = (0i32, 0i32);
    call!(ctx, "user32.dll", "GetCursorPos", &[&raw mut point as u64]);
    point
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Track {
    size: u32,
    flags: u32,
    h: u64,
    delay: u32,
    pad: u32,
}
host_fn! {
    fn TrackMouseEvent[ctx](p:*const Track)->u32{
        if p.is_null(){return 0}
        let t=unsafe{p.read_unaligned()};
        if t.size!=24 || !matches!(t.flags,1|2){return 0}
        let now=k!(ctx,"GetTickCount",&[])as u32;
        let pos=pointer(ctx);
        let mut s=STATE.lock().unwrap();
        let Some(w)=s.windows.get_mut(&t.h) else{return 0};
        w.tracking=Some((t.flags,if t.delay==u32::MAX{400}else{t.delay},now,pos));
        1
    }
}
fn mouse_events(ctx: *mut GuestCtx, tid: u32) {
    let handles: Vec<_> = STATE
        .lock()
        .unwrap()
        .windows
        .iter()
        .filter(|(_, w)| w.tracking.is_some() && (w.thread == 0 || w.thread == tid))
        .map(|(&h, _)| h)
        .collect();
    if handles.is_empty() {
        return;
    }
    let pos = pointer(ctx);
    let now = k!(ctx, "GetTickCount", &[]) as u32;
    for h in handles {
        let mut rect = [0; 4];
        if rectangle(ctx, h, false, &raw mut rect) == 0 {
            continue;
        }
        let [x, y, r, b] = rect;
        let inside = (x..r).contains(&pos.0) && (y..b).contains(&pos.1);
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&h) else {
            continue;
        };
        let Some((flags, delay, start, prev)) = w.tracking else {
            continue;
        };
        let (code, l) = if flags == 2 && !inside {
            (0x2a3, 0)
        } else if flags == 1 && inside && pos == prev && now.wrapping_sub(start) >= delay {
            (
                0x2a1,
                u64::from(pos.0.wrapping_sub(x) as u16)
                    | u64::from(pos.1.wrapping_sub(y) as u16) << 16,
            )
        } else {
            if pos != prev {
                w.tracking = Some((flags, delay, now, pos))
            }
            continue;
        };
        w.tracking = None;
        s.messages.push_back((
            tid,
            Message {
                window: h,
                code,
                l,
                time: now,
                x: pos.0,
                y: pos.1,
                ..Message::default()
            },
        ));
    }
}
pub const STARTUP: &[HostFunction] = host_table! {"user32.dll":AdjustWindowRect,AdjustWindowRectEx,LoadCursorA,LoadIconA,LoadImageA,SystemParametersInfoA,SwitchToThisWindow,TrackMouseEvent};
pub const SCOPED: &[HostFunction] =
    host_table! {"user32.dll":RegisterClassExA,GetClientRect,GetWindowRect,SetWindowPos,ShowWindow};

#[test]
fn private_startup() {
    use hn_abi::Win32Host;
    crate::imports::provide();
    let mut stack = [0u64; 256];
    let mut ctx = GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let ctx = &raw mut ctx;
    let host = crate::host::Host(&hn_win32::Windows);
    let run = |dll, name, args: &[u64]| {
        let f = host.function(dll, name).unwrap();
        unsafe { call_guest(ctx, f.call, args) }
    };
    let user = |name, args: &[u64]| run("user32.dll", name, args);
    let module = crate::FILES[0].base;
    assert_eq!(user("LoadIconA", &[module, 101]), 0);
    let icon = user("LoadIconA", &[0, 0x7f00]);
    let cursor = user("LoadCursorA", &[0, 0x7f00]);
    assert_ne!(icon, 0);
    assert_ne!(cursor, icon);
    let brush = run("gdi32.dll", "GetStockObject", &[4]);
    let mut data = [9u32; 4];
    assert_eq!(
        run(
            "gdi32.dll",
            "GetObjectA",
            &[brush, 16, data.as_mut_ptr() as u64]
        ),
        16
    );
    assert_eq!(data, [0; 4]);
    let class = c"H2-private".as_ptr() as u64;
    let wc = [80u64, 0, 0, module, icon, cursor, brush, 0, class, 0];
    let atom = user("RegisterClassExA", &[wc.as_ptr() as u64]);
    assert_ne!(atom, 0);
    let h = create(
        ctx,
        37,
        false,
        Create {
            class,
            ex: 0,
            title: 0,
            style: 0,
            x: 5,
            y: 10,
            width: 640,
            height: 360,
            parent: 0,
            menu: 0,
            module,
            param: 0,
        },
    );
    assert_ne!(h, 0);
    assert_eq!(user("IsWindow", &[h]), 1);
    let mut rect = [0i32; 4];
    let p = rect.as_mut_ptr() as u64;
    assert_eq!(user("GetWindowRect", &[h, p]), 1);
    assert_eq!(rect, [5, 10, 645, 370]);
    assert_eq!(user("SetWindowPos", &[h, 0, 0, 0, 800, 600, 2]), 1);
    assert_eq!(user("GetClientRect", &[h, p]), 1);
    assert_eq!(user("AdjustWindowRect", &[p, 0, 0]), 1);
    assert_eq!(rect, [0, 0, 800, 600]);
    let track = Track {
        size: 24,
        flags: 2,
        h,
        delay: u32::MAX,
        pad: 0,
    };
    assert_eq!(user("TrackMouseEvent", &[&raw const track as u64]), 1);
    mouse_events(ctx, 37);
    assert!(
        STATE
            .lock()
            .unwrap()
            .messages
            .iter()
            .any(|(t, m)| *t == 37 && m.code == 0x2a3 && m.window == h)
    );
    assert_eq!(user("DestroyWindow", &[h]), 1);
    assert_eq!(user("IsWindow", &[h]), 0);
    assert_eq!(user("UnregisterClassA", &[class, module]), 1);
    hn_win32::user32::set_window(Some(hn_win32::user32::Window {
        width: 1920,
        height: 1080,
        visible: false,
        focused: false,
        pointer: (0, 0),
    }));
    for (id, n) in [(78, 1920), (79, 1080), (0x1000, 0)] {
        assert_eq!(user("GetSystemMetrics", &[id]), n);
    }
    hn_win32::user32::set_window(None);
}

#[test]
fn private_keys_and_controls() {
    crate::imports::provide();
    let mut stack = [0u64; 256];
    let mut ctx = GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let mut run = |dll, name, args: &[u64]| crate::imports::named(&raw mut ctx, dll, name, args);
    let ctl = [8u32, 0x800];
    run("comctl32.dll", "#17", &[]);
    assert_eq!(
        run(
            "comctl32.dll",
            "InitCommonControlsEx",
            &[ctl.as_ptr() as u64]
        ),
        1
    );
    assert_eq!(STATE.lock().unwrap().controls & 0x820, 0x820);
    for (action, size) in [(0x3a, 8), (0x34, 8), (0x32, 24)] {
        let mut data: [u32; 6] = [size, 12, 0, 0, 0, 0];
        let p = data.as_mut_ptr() as u64;
        assert_eq!(
            run(
                "user32.dll",
                "SystemParametersInfoA",
                &[action + 1, size.into(), p, 0]
            ),
            1
        );
        data[1] = 0;
        assert_eq!(
            run(
                "user32.dll",
                "SystemParametersInfoA",
                &[action, size.into(), p, 0]
            ),
            1
        );
        assert_eq!(data[1], 12);
    }
}

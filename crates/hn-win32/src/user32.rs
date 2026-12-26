//! `user32`, for a program with one window that is not the engine's: hn-present makes it, tells us about it with
//! [`set_window`], and the engine only looks.
use crate::{
    glue::{self, set_error},
    heap,
};
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table, loud_stop};
use std::{
    collections::BTreeMap,
    ffi::{CStr, c_char, c_int},
    sync::{Mutex, MutexGuard, PoisonError},
};

/// The handle of the one window.
pub const WINDOW: u64 = 0x1_0010;
const DESKTOP: u64 = 0x1_0000;
/// The window's thread. Never a game thread, whose numbers start higher.
const WINDOW_THREAD: u32 = 4;
const INVALID_WINDOW: u32 = 1400;

/// What the engine can find out. Sizes and places are in pixels of the game's picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub width: i32,
    pub height: i32,
    pub visible: bool,
    pub focused: bool,
    /// The mouse pointer, from the window's upper left corner.
    pub pointer: (i32, i32),
}

struct State {
    window: Option<Window>,
    /// Windows' key numbers.
    keys: [bool; 256],
    classes: Vec<String>,
    clipboard_open: bool,
    /// Format to game block.
    clipboard: BTreeMap<u32, u64>,
}
static STATE: Mutex<State> = Mutex::new(State {
    window: None,
    keys: [false; 256],
    classes: Vec::new(),
    clipboard_open: false,
    clipboard: BTreeMap::new(),
});
fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// From hn-present, whenever something changes. `None` when there is no window.
pub fn set_window(window: Option<Window>) {
    state().window = window;
}
pub fn set_key(key: u8, down: bool) {
    state().keys[key as usize] = down;
}

fn window(handle: u64) -> Option<Window> {
    let window = state().window.filter(|_| handle == WINDOW);
    if window.is_none() {
        set_error(INVALID_WINDOW);
    }
    window
}
fn if_there(test: impl FnOnce(&Window) -> bool) -> u64 {
    if state().window.as_ref().is_some_and(test) {
        WINDOW
    } else {
        0
    }
}

host_fn! {
    /// `GetSystemMetrics` for `c/gdi.c`: width (0) and height (1) of the screen, which our window fills.
    native pub fn hn_w32_system_metric(index: c_int) -> c_int {
        match (state().window, index) {
            (Some(window), 0) => window.width,
            (Some(window), 1) => window.height,
            _ => loud_stop(&format!("GetSystemMetrics({index}) without a window")),
        }
    }
}

host_fn! {
    fn EnumWindows[ctx](see: u64, argument: u64) -> u32 {
        if if_there(|_| true) == 0 {
            return 1;
        }
        // SAFETY: the game's own function.
        (unsafe { glue::call(ctx, see, &[WINDOW, argument]) } as u32 != 0).into()
    }
}
host_fn! {
    /// Other programs' windows are none of the game's business.
    fn FindWindowA(_class: *const c_char, _title: *const c_char) -> u64 { 0 }
}
fn rectangle(handle: u64, answer: *mut [i32; 4]) -> u32 {
    if answer.is_null() {
        return 0;
    }
    let Some(window) = window(handle) else {
        return 0;
    };
    // SAFETY: the game's RECT.
    unsafe { answer.write([0, 0, window.width, window.height]) };
    1
}
host_fn! { fn GetClientRect(window: u64, answer: *mut [i32; 4]) -> u32 { rectangle(window, answer) } }
host_fn! { fn GetWindowRect(window: u64, answer: *mut [i32; 4]) -> u32 { rectangle(window, answer) } }
host_fn! {
    fn GetCursorPos(answer: *mut (i32, i32)) -> u32 {
        if answer.is_null(){return 0;}
        let pointer = state().window.map_or((0, 0), |window| window.pointer);
        // SAFETY: the game's POINT.
        unsafe { answer.write(pointer) };
        1
    }
}
host_fn! {
    /// The window fills the screen, so both count from the same corner.
    fn ScreenToClient(handle: u64, point: *mut (i32, i32)) -> u32 { (!point.is_null() && window(handle).is_some()).into() }
}
host_fn! { fn GetDesktopWindow() -> u64 { DESKTOP } }
host_fn! { fn GetFocus() -> u64 { if_there(|window| window.focused) } }
host_fn! { fn GetForegroundWindow() -> u64 { if_there(|window| window.focused) } }
host_fn! { fn GetActiveWindow() -> u64 { if_there(|window| window.focused) } }
host_fn! {
    fn GetKeyState(key: i32) -> u16 {
        let down = usize::try_from(key).ok().and_then(|key| state().keys.get(key).copied());
        if down == Some(true) { 0x8000 } else { 0 }
    }
}
host_fn! { fn GetParent(handle: u64) -> u64 { window(handle); 0 } }
host_fn! {
    /// Child, owner or neighbour: our window has none.
    fn GetWindow(handle: u64, _which: u32) -> u64 { window(handle); 0 }
}
host_fn! { fn GetTopWindow(handle: u64) -> u64 { if handle == 0 { if_there(|_| true) } else { 0 } } }
host_fn! {
    fn GetWindowTextA(handle: u64, buffer: *mut u8, room: i32) -> i32 {
        const TITLE: &[u8] = b"Halo Native";
        if buffer.is_null() || window(handle).is_none() || room <= 0 {
            return 0;
        }
        let length = TITLE.len().min(room as usize - 1);
        // SAFETY: the game's buffer, with room.
        unsafe {
            std::ptr::copy_nonoverlapping(TITLE.as_ptr(), buffer, length);
            buffer.add(length).write(0);
        }
        length as i32
    }
}
host_fn! {
    fn GetWindowThreadProcessId(handle: u64, process: *mut u32) -> u32 {
        if window(handle).is_none() {
            return 0;
        }
        if !process.is_null() {
            // SAFETY: the game's variable.
            unsafe { process.write(std::process::id()) };
        }
        WINDOW_THREAD
    }
}
host_fn! { fn IsWindowVisible(handle: u64) -> u32 { window(handle).is_some_and(|w| w.visible).into() } }
host_fn! {
    /// Size and place are the player's choice, so a request is heard and changes nothing.
    fn SetWindowPos(handle: u64) -> u32 { window(handle).is_some().into() }
}
host_fn! {
    /// Gives back whether the window was visible.
    fn ShowWindow(handle: u64, _how: i32) -> u32 { window(handle).is_some_and(|w| w.visible).into() }
}
host_fn! { fn SetProcessDPIAware() -> u32 { 1 } }
host_fn! {
    fn RegisterClassExA(class: *const u64) -> u16 {
        if class.is_null(){return 0;}
        const CLASS_EXISTS: u32 = 1410;
        const FIRST_ATOM: usize = 0xC000;
        // SAFETY: the game's WNDCLASSEXA, with the name in its ninth 8-byte word.
        let name = unsafe { class.add(8).read() };
        if name <= 0xffff {
            loud_stop("unfinished: RegisterClassExA with a number for a name");
        }
        // SAFETY: a string, since it is no number.
        let name = unsafe { CStr::from_ptr(name as *const c_char) }.to_string_lossy().to_ascii_lowercase();
        let mut state = state();
        if state.classes.contains(&name) {
            set_error(CLASS_EXISTS);
            return 0;
        }
        state.classes.push(name);
        (FIRST_ATOM + state.classes.len()) as u16
    }
}
unsafe extern "C-unwind" fn message_box(ctx: *mut GuestCtx) {
    // SAFETY: the game's own strings, or null.
    let [text, title] = unsafe { [(*ctx).rdx, (*ctx).r8] }.map(|text| match text {
        0 => String::new(),
        // SAFETY: as above.
        text => unsafe { CStr::from_ptr(text as *const c_char) }
            .to_string_lossy()
            .into_owned(),
    });
    loud_stop(&format!(
        "unfinished function USER32.dll!MessageBoxA: \"{title}\": {text}"
    ))
}

// --- the clipboard, which stays inside the program ---

const NOT_OPEN: u32 = 1418;
fn open_clipboard() -> Option<MutexGuard<'static, State>> {
    let state = state();
    if !state.clipboard_open {
        set_error(NOT_OPEN);
        return None;
    }
    Some(state)
}
host_fn! {
    fn OpenClipboard(_owner: u64) -> u32 {
        const ACCESS_DENIED: u32 = 5;
        let mut state = state();
        if state.clipboard_open {
            set_error(ACCESS_DENIED);
            return 0;
        }
        state.clipboard_open = true;
        1
    }
}
host_fn! {
    fn CloseClipboard() -> u32 {
        open_clipboard().map(|mut state| state.clipboard_open = false).is_some().into()
    }
}
host_fn! {
    fn EmptyClipboard() -> u32 {
        let Some(mut state) = open_clipboard() else { return 0 };
        for handle in std::mem::take(&mut state.clipboard).into_values() {
            crate::memory::free(handle);
        }
        1
    }
}
host_fn! {
    /// The block belongs to the clipboard from now on.
    fn SetClipboardData(format: u32, handle: u64) -> u64 {
        const INVALID_HANDLE: u32 = 6;
        let Some(mut state) = open_clipboard() else { return 0 };
        if heap::block(handle).is_none() {
            set_error(INVALID_HANDLE);
            return 0;
        }
        if let Some(old) = state.clipboard.insert(format, handle).filter(|&old| old != handle) {
            crate::memory::free(old);
        }
        handle
    }
}
host_fn! {
    fn GetClipboardData(format: u32) -> u64 {
        open_clipboard().and_then(|state| state.clipboard.get(&format).copied()).unwrap_or(0)
    }
}
host_fn! { fn IsClipboardFormatAvailable(format: u32) -> u32 { state().clipboard.contains_key(&format).into() } }

pub static USER32: &[HostFunction] = host_table! {
    "USER32.dll": EnumWindows, FindWindowA, GetClientRect, GetWindowRect, GetCursorPos, ScreenToClient, GetDesktopWindow,
        GetFocus, GetForegroundWindow, GetActiveWindow, GetKeyState, GetParent, GetWindow, GetTopWindow, GetWindowTextA,
        GetWindowThreadProcessId, IsWindowVisible, SetWindowPos, ShowWindow, SetProcessDPIAware, RegisterClassExA,
        OpenClipboard, CloseClipboard, EmptyClipboard, SetClipboardData, GetClipboardData, IsClipboardFormatAvailable;
    unfinished: CreateWindowExA, GetWindowLongA, GetWindowLongPtrA
};
pub static MESSAGE_BOX: &[HostFunction] = &[HostFunction {
    dll: "USER32.dll",
    name: "MessageBoxA",
    call: message_box,
    finished: false,
}];

//! DLLs as the game sees them: the images that are loaded, and the ones that are really this program.
use crate::{
    glue::{self, set_error},
    setup, table,
};
use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, ImageLoader, host_fn, host_table,
    memory::{HOST_FUNCTIONS, image_base},
};
use hn_image::Loader;
use std::{
    ffi::{CStr, c_char},
    sync::{Mutex, MutexGuard, PoisonError},
};

const MODULE_NOT_FOUND: u32 = 126;
const PROCEDURE_NOT_FOUND: u32 = 127;
const INVALID_PARAMETER: u32 = 87;
const INSUFFICIENT_BUFFER: u32 = 122;
const INIT_FAILED: u32 = 1114;

/// Handles of DLLs that are part of this program: this plus 64 KiB times their place in the table. Nothing is mapped here.
const OWN: u64 = HOST_FUNCTIONS.end;
const OWN_STEP: u64 = 0x1_0000;

/// Images whose start-up code has run, in that order, and whether they want to hear of threads.
static STARTED: Mutex<Vec<(u64, bool)>> = Mutex::new(Vec::new());

fn started() -> MutexGuard<'static, Vec<(u64, bool)>> {
    STARTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs an image's start-up code, if it has not run yet: what Windows does on loading. Start companions before the engine.
///
/// # Safety
/// `ctx` is valid, belongs to this thread, has a game stack and an environment block; the thread holds the turn.
pub unsafe fn start_image(ctx: *mut GuestCtx, base: u64) -> HostResult<()> {
    const PROCESS_ATTACH: u64 = 1;
    let image = Loader
        .image(base)
        .ok_or_else(|| HostError(format!("no image at {base:#x}")))?;
    if started().iter().any(|&(at, _)| at == base) {
        return Ok(());
    }
    started().push((base, true));
    let entry = base + u64::from(image.headers().entry);
    for code in image.start_code() {
        // SAFETY: the caller's promises. All of these take (image, reason, reserved).
        let result = unsafe { glue::call(ctx, code, &[base, PROCESS_ATTACH, 0]) };
        if code == entry && result as u32 == 0 {
            return Err(HostError(format!(
                "{} does not want to start",
                image.name()
            )));
        }
    }
    Ok(())
}

host_fn! {
    /// See `c/k32_obj.c`.
    native pub fn hn_w32_tell_images(ctx: *mut GuestCtx, reason: u32) {
        let images = started().clone();
        for (base, entry_too) in images {
            let Some(image) = Loader.image(base) else { continue };
            let entry = base + u64::from(image.headers().entry);
            for code in image.start_code() {
                if entry_too || code != entry {
                    // SAFETY: a thread that begins or ends, with its own registers and the turn.
                    unsafe { glue::call(ctx, code, &[base, reason.into(), 0]) };
                }
            }
        }
    }
}

/// # Safety
/// Null or a string of 16-bit characters.
unsafe fn wide(text: *const u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller's promise.
    unsafe {
        let length = (0..).take_while(|&i| text.add(i).read() != 0).count();
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(
            text, length,
        )))
    }
}
/// # Safety
/// Null or a C string.
unsafe fn narrow(text: *const c_char) -> Option<String> {
    // SAFETY: the caller's promise.
    (!text.is_null()).then(|| {
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    })
}

/// The file name alone, with `.dll` if it has no ending.
fn file_name(path: &str) -> String {
    let name = path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    if name.contains('.') {
        name
    } else {
        name + ".dll"
    }
}

fn handle_of(path: &str) -> Option<u64> {
    let name = file_name(path);
    if let Some(image) = Loader.image_named(&name) {
        return Some(image.base());
    }
    table::place_of_dll(&name).map(|place| OWN + place as u64 * OWN_STEP)
}

/// Null means the program itself. The game's own program is not here, so that is the engine.
fn module(name: Option<String>) -> u64 {
    let handle = name.map_or(Some(image_base(0)), |name| handle_of(&name));
    handle.unwrap_or_else(|| {
        set_error(MODULE_NOT_FOUND);
        0
    })
}

fn load(ctx: *mut GuestCtx, name: Option<String>) -> u64 {
    let Some(name) = name else {
        set_error(INVALID_PARAMETER);
        return 0;
    };
    let handle = module(Some(name));
    // SAFETY: a function the game called on this thread.
    if Loader.image(handle).is_some() && unsafe { start_image(ctx, handle) }.is_err() {
        set_error(INIT_FAILED);
        return 0;
    }
    handle
}

host_fn! {
    fn GetModuleHandleA(name: *const c_char) -> u64 {
        // SAFETY: the game's string.
        module(unsafe { narrow(name) })
    }
}
host_fn! {
    fn GetModuleHandleW(name: *const u16) -> u64 {
        // SAFETY: the game's string.
        module(unsafe { wide(name) })
    }
}
host_fn! {
    fn GetModuleHandleExW(flags: u32, name: *const u16, answer: *mut u64) -> u32 {
        const FROM_ADDRESS: u32 = 4;
        if answer.is_null() || flags & !7 != 0 {
            set_error(INVALID_PARAMETER);
            return 0;
        }
        let handle = if flags & FROM_ADDRESS != 0 {
            Loader.image_at(name as u64).map_or_else(|| {
                set_error(MODULE_NOT_FOUND);
                0
            }, |image| image.base())
        } else {
            // SAFETY: the game's string.
            module(unsafe { wide(name) })
        };
        // SAFETY: the game's variable.
        unsafe { answer.write(handle) };
        (handle != 0).into()
    }
}
host_fn! {
    fn LoadLibraryA[ctx](name: *const c_char) -> u64 {
        // SAFETY: the game's string.
        load(ctx, unsafe { narrow(name) })
    }
}
host_fn! {
    fn LoadLibraryW[ctx](name: *const u16) -> u64 {
        // SAFETY: the game's string.
        load(ctx, unsafe { wide(name) })
    }
}
host_fn! {
    /// The flags say where to look; there is one place.
    fn LoadLibraryExA[ctx](name: *const c_char, _file: u64, _flags: u32) -> u64 {
        // SAFETY: the game's string.
        load(ctx, unsafe { narrow(name) })
    }
}

/// Null, after setting the error, for a handle that is none.
fn dll_name(handle: u64) -> Option<String> {
    let handle = if handle == 0 { image_base(0) } else { handle };
    let name = match Loader.image(handle) {
        Some(image) => Some(image.name().to_string()),
        None => {
            let offset = handle.wrapping_sub(OWN);
            let place = (offset / OWN_STEP) as usize;
            let dll = table::dll_at(place).filter(|_| offset.is_multiple_of(OWN_STEP));
            dll.map(str::to_string)
        }
    };
    if name.is_none() {
        set_error(MODULE_NOT_FOUND);
    }
    name
}

host_fn! {
    /// Images stay for as long as the program runs.
    fn FreeLibrary(module: u64) -> u32 {
        (module != 0 && dll_name(module).is_some()).into()
    }
}
host_fn! {
    fn DisableThreadLibraryCalls(module: u64) -> u32 {
        // Windows refuses for an image that has thread data.
        if Loader.image(module).is_none_or(|image| image.thread_index().is_some()) {
            set_error(MODULE_NOT_FOUND);
            return 0;
        }
        for (_, entry_too) in started().iter_mut().filter(|(base, _)| *base == module) {
            *entry_too = false;
        }
        1
    }
}
host_fn! {
    fn GetProcAddress(module: u64, name: u64) -> u64 {
        const LAST_ORDINAL: u64 = 0xffff;
        let Some(dll) = dll_name(module) else { return 0 };
        let name = if name <= LAST_ORDINAL {
            format!("#{name}")
        } else {
            // SAFETY: the game's string.
            unsafe { narrow(name as *const c_char) }.unwrap_or_default()
        };
        let base = if module == 0 { image_base(0) } else { module };
        let found = match Loader.image(base) {
            Some(_) => Loader.export(base, &name),
            None => table::find(&dll, &name).map(|function| Loader.address_of(&function)),
        };
        found.unwrap_or_else(|| {
            set_error(PROCEDURE_NOT_FOUND);
            0
        })
    }
}

fn path_of(module: u64) -> Option<String> {
    let file = dll_name(module)?;
    let setup = setup();
    if Loader.image_named(&file).is_none() {
        return Some(format!("C:\\Windows\\System32\\{file}"));
    }
    let known = setup
        .module_paths
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(&file));
    let path = known.map_or(file.as_str(), |(_, path)| path);
    Some(format!("C:\\{}\\{path}", setup.name))
}

/// Copies what fits, always with a zero at the end, as Windows does.
///
/// # Safety
/// `buffer` has room for `room` characters.
unsafe fn copy<T: Copy>(text: &[T], zero: T, buffer: *mut T, room: u32) -> u32 {
    if room == 0 {
        set_error(INSUFFICIENT_BUFFER);
        return 0;
    }
    let length = text.len().min(room as usize - 1);
    // SAFETY: the caller's promise.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), buffer, length);
        buffer.add(length).write(zero);
    }
    if length < text.len() {
        set_error(INSUFFICIENT_BUFFER);
        return room;
    }
    set_error(0);
    length as u32
}

host_fn! {
    fn GetModuleFileNameA(module: u64, buffer: *mut u8, room: u32) -> u32 {
        // SAFETY: the game's buffer.
        path_of(module).map_or(0, |path| unsafe { copy(path.as_bytes(), 0, buffer, room) })
    }
}
host_fn! {
    fn GetModuleFileNameW(module: u64, buffer: *mut u16, room: u32) -> u32 {
        path_of(module).map_or(0, |path| {
            let path: Vec<u16> = path.encode_utf16().collect();
            // SAFETY: the game's buffer.
            unsafe { copy(&path, 0, buffer, room) }
        })
    }
}

pub static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": GetModuleHandleA, GetModuleHandleW, GetModuleHandleExW, LoadLibraryA, LoadLibraryW, LoadLibraryExA,
        FreeLibrary, DisableThreadLibraryCalls, GetProcAddress, GetModuleFileNameA, GetModuleFileNameW
};

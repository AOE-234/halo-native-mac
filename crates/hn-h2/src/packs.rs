//! Halo 2's `preload\paks\cache.pck` holds shader texts, scripts and lists for the anniversary renderer. The engine keeps
//! it in memory behind ONE stream, and every open file is a window on that stream. Opening moves the stream to the
//! file's start and reading goes on from wherever the stream stands, without a lock. When another thread opens or reads
//! a file in between, the first one gets another file's bytes, or none at all and no error: the text of zeros that
//! stopped Metropolis on 28 December 2026. Here each window reads from its own place, in one go, so no thread can come
//! between. Windows on other streams keep the engine's code.
use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, ImageLoader, finish, host_fn, memory::image_base,
};
use hn_image::{Loader, page_flags};

const BASE: u64 = image_base(10);
/// The functions of the engine's stream in memory.
const MEMORY_STREAM: u64 = BASE + 0xbe6f88;
/// The window's functions: whether it is at its end, and reading.
const AT_END: (u64, u64) = (BASE + 0xbf98d8 + 0x18, BASE + 0x20f430);
const READ: (u64, u64) = (BASE + 0xbf98d8 + 0x68, BASE + 0x20f490);

/// The start of every stream of the engine.
#[repr(C)]
struct Stream {
    functions: u64,
    _8: u64,
    /// Where it stands. The engine moves a window's own on after each read.
    place: i64,
    size: i64,
    _20: [u64; 2],
    /// 0 unless the engine reads ahead.
    ahead: u64,
    _38: u32,
    flags: u32,
}
#[repr(C)]
struct Memory {
    stream: Stream,
    data: u64,
    next: u64,
}
#[repr(C)]
struct Window {
    stream: Stream,
    under: *mut Memory,
    start: i64,
    end: i64,
}

/// The stream under the window, if it is the kind that is mended here.
unsafe fn memory(window: *const Window) -> Option<*mut Memory> {
    unsafe {
        let under = (*window).under;
        ((*under).stream.functions == MEMORY_STREAM && (*under).stream.ahead == 0).then_some(under)
    }
}
/// The engine's own function, with the caller's registers and stack as they are.
unsafe fn engines(ctx: *mut GuestCtx, address: u64) {
    let own = Loader.function_at(address).unwrap_or_else(|| {
        hn_abi::loud_stop("Halo 2's reading of packed files is not where it was")
    });
    unsafe { own(ctx) }
}

host_fn! {
    native fn hn_h2_window_at_end(ctx: *mut GuestCtx) {
        unsafe {
            let window = (*ctx).rcx as *const Window;
            let Some(under) = memory(window) else { return engines(ctx, AT_END.1) };
            let at = (*window).start + (*window).stream.place;
            finish(ctx, u32::from(at >= (*window).end || at >= (*under).stream.size));
        }
    }
}
host_fn! {
    native fn hn_h2_window_read(ctx: *mut GuestCtx) {
        unsafe {
            let window = (*ctx).rcx as *const Window;
            let Some(under) = memory(window) else { return engines(ctx, READ.1) };
            let (to, want) = ((*ctx).rdx, (*ctx).r8 as i32);
            let at = (*window).start + (*window).stream.place;
            let count = i64::from(want).min((*window).end - at);
            if count > 0 {
                if at + count > (*under).stream.size {
                    // As the engine: marked as read past its end, and nothing copied.
                    (*under).stream.flags |= 0x20;
                } else {
                    let from = (*under).data + at as u64;
                    std::ptr::copy(from as *const u8, to as *mut u8, count as usize);
                    (*under).stream.place = at + count;
                    (*under).next = from + count as u64;
                }
            }
            finish(ctx, ());
        }
    }
}

/// Puts the two functions above in the window's table. The engine's image is loaded and none of its code has run.
pub(crate) fn mend() -> HostResult<()> {
    let image = Loader
        .image_at(BASE)
        .ok_or_else(|| HostError("Halo 2 is not loaded".into()))?;
    for ((entry, own), name, call) in [
        (
            AT_END,
            "hn_h2_window_at_end",
            hn_h2_window_at_end as hn_abi::GuestFn,
        ),
        (READ, "hn_h2_window_read", hn_h2_window_read),
    ] {
        let entry = entry as *mut u64;
        if unsafe { entry.read() } != own {
            return Err(HostError(
                "Halo 2's table for packed files is another one".into(),
            ));
        }
        let ours = Loader.address_of(&HostFunction {
            dll: "halo2.dll",
            name,
            call,
            finished: true,
        });
        let flags = image.pages_at(entry as u64).flags;
        image.protect(entry as u64, 8, page_flags::READ_WRITE);
        unsafe { entry.write(ours) };
        image.protect(entry as u64, 8, flags);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(functions: u64, size: i64) -> Stream {
        Stream {
            functions,
            _8: 0,
            place: 0,
            size,
            _20: [0; 2],
            ahead: 0,
            _38: 0,
            flags: 1,
        }
    }
    fn window(under: *mut Memory, start: i64, end: i64) -> Window {
        Window {
            stream: stream(0, end - start),
            under,
            start,
            end,
        }
    }
    fn call(function: hn_abi::GuestFn, args: &[u64]) -> u64 {
        let mut stack = [0u64; 256];
        let mut ctx = GuestCtx::new();
        ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
        unsafe { hn_abi::call_guest(&raw mut ctx, function, args) }
    }
    /// As the engine reads (halo2.dll c8cc0): the window's function, then its own place moves on.
    fn read(window: &mut Window, count: usize) -> Vec<u8> {
        let mut to = vec![0u8; count];
        let args = [
            &raw mut *window as u64,
            to.as_mut_ptr() as u64,
            count as u64,
            1,
        ];
        call(hn_h2_window_read, &args);
        window.stream.place += count as i64;
        to
    }
    fn at_end(window: &Window) -> bool {
        call(hn_h2_window_at_end, &[&raw const *window as u64]) as u32 != 0
    }

    #[test]
    fn a_file_opened_or_read_in_between_changes_nothing() {
        let data = *b"first file|the second|";
        let from = data.as_ptr() as u64;
        let mut under = Memory {
            stream: stream(MEMORY_STREAM, data.len() as i64),
            data: from,
            next: from,
        };
        let shared = &raw mut under;
        let (mut first, mut second) = (window(shared, 0, 10), window(shared, 11, 21));
        // Opening the second moved the shared stream to its start, or a reader left it at its end.
        for place in [11, 21, 22] {
            unsafe { ((*shared).stream.place, (*shared).next) = (place, from + place as u64) };
            first.stream.place = 0;
            assert!(!at_end(&first));
            assert_eq!(read(&mut first, 10), b"first file");
        }
        assert!(at_end(&first));
        first.stream.place = 0;
        assert_eq!(read(&mut first, 6), b"first ");
        assert_eq!(read(&mut second, 4), b"the ");
        assert_eq!(read(&mut first, 4), b"file");
        // The end of a window cuts a read short, as before.
        assert_eq!(read(&mut second, 9), b"second\0\0\0");
        assert!(at_end(&second));
        assert_eq!(read(&mut second, 3), [0; 3]);
        // The shared stream still ends where the last read did.
        assert_eq!(
            unsafe { ((*shared).stream.place, (*shared).next) },
            (21, from + 21)
        );
    }

    #[test]
    #[ignore = "needs HN_COLLECTION, the folder with halo2"]
    fn the_table_is_where_we_mend_it() {
        use hn_image::pe::{Bytes, Headers};
        let root = std::env::var_os("HN_COLLECTION").expect("HN_COLLECTION");
        let data = std::fs::read(std::path::Path::new(&root).join(crate::FILES[0].path)).unwrap();
        let headers = Headers::read(Bytes(&data)).unwrap();
        let mut memory = vec![0; headers.size as usize];
        headers.lay_out(Bytes(&data), &mut memory).unwrap();
        for (entry, own) in [AT_END, READ] {
            let at = (entry - BASE) as usize;
            let there = u64::from_le_bytes(memory[at..at + 8].try_into().unwrap());
            assert_eq!(there - 0x1_8000_0000, own - BASE);
        }
    }
}

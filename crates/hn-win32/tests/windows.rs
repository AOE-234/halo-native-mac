//! The game's side of the Windows functions: every call goes through its address, as a converted import does.
//! One test at a time holds the turn, as in the game.
mod game;

use game::{Game, address, game, put, two_at_once, user_folder, word};
use hn_abi::{
    GuestCtx, Win32Host, finish,
    hooks::hn_live_allocations,
    memory::{HEAP, LiveAllocation},
};
use hn_win32::Windows;
use std::ffi::{CStr, c_void};

fn live() -> Vec<LiveAllocation> {
    unsafe extern "C-unwind" fn see(list: *mut c_void, allocation: *const LiveAllocation) {
        unsafe { (*list.cast::<Vec<LiveAllocation>>()).push(*allocation) }
    }
    let mut list = Vec::<LiveAllocation>::with_capacity(1 << 16);
    unsafe { hn_live_allocations(see, (&raw mut list).cast()) };
    list
}
#[test]
fn blocks() {
    game(|g| {
        let before = live().len();
        let mut blocks = Vec::new();
        for (i, size) in [
            0u64,
            1,
            16,
            17,
            100,
            129,
            4096,
            0x8000,
            0x8001,
            0x12345,
            5 << 20,
        ]
        .into_iter()
        .enumerate()
        {
            let p = g.call("malloc", &[size]);
            assert!(
                HEAP.contains(&p) && p.is_multiple_of(16),
                "{size:#x}: {p:#x}"
            );
            unsafe { (p as *mut u8).write_bytes(i as u8, size as usize) };
            blocks.push((p, size));
        }
        let aligned = g.call("_aligned_malloc", &[100, 4096]);
        assert!(aligned.is_multiple_of(4096));
        blocks.push((aligned, 100));
        // The referee's list: rising addresses, right sizes, and the place that asked.
        let list = live();
        assert_eq!(list.len(), before + blocks.len());
        assert!(
            list.is_sorted_by(|a, b| a.address + a.size.max(1) <= b.address),
            "in order, none overlap"
        );
        for &(p, size) in &blocks {
            let one = list.iter().find(|a| a.address == p).expect("listed");
            assert_eq!(
                (one.size, one.asked_by),
                (size, hn_abi::memory::HOST_RETURN)
            );
        }
        for (i, &(p, size)) in blocks[..11].iter().enumerate() {
            let bytes = unsafe { std::slice::from_raw_parts(p as *const u8, size as usize) };
            assert!(bytes.iter().all(|&b| b == i as u8), "block {i} changed");
        }
        // Growing keeps the content, shrinking too.
        let p = g.call("realloc", &[blocks[4].0, 0x2_0000]);
        assert_eq!(word(p), 0x0404_0404_0404_0404);
        let p = g.call("realloc", &[p, 50]);
        assert_eq!(word(p + 40), 0x0404_0404_0404_0404);
        assert_eq!(g.call("realloc", &[p, 0]), 0);
        blocks.remove(4);
        for (p, _) in blocks {
            g.call("free", &[p]);
        }
        assert_eq!(live().len(), before);
        // Memory that was used is zero again for calloc.
        for size in [64u64, 0x3000, 0x10_0000] {
            let p = g.call("malloc", &[size]);
            unsafe { (p as *mut u8).write_bytes(0xff, size as usize) };
            g.call("free", &[p]);
            let q = g.call("calloc", &[size / 8, 8]);
            assert_eq!(p, q, "the same calls give the same address");
            assert!((0..size / 8).all(|i| word(q + 8 * i) == 0));
            g.call("free", &[q]);
        }
        // Refused.
        assert_eq!(g.call("malloc", &[u64::MAX - 0x1f]), 0);
        assert_eq!(g.call("calloc", &[u64::MAX, 2]), 0);
        assert_eq!(g.call("_aligned_malloc", &[8, 24]), 0);
        // A heap of its own goes with everything in it.
        let heap = g.call("HeapCreate", &[0, 0, 0]);
        let keep = g.call("HeapAlloc", &[g.call("GetProcessHeap", &[]), 8, 40]);
        for size in [10, 10_000, 100_000] {
            assert_ne!(g.call("HeapAlloc", &[heap, 0, size]), 0);
        }
        assert_eq!(live().len(), before + 4);
        assert_eq!(g.call("HeapDestroy", &[heap]), 1);
        assert_eq!(
            (live().len(), g.call("HeapSize", &[0x1_0000, 0, keep])),
            (before + 1, 40)
        );
        assert_eq!((g.call("HeapAlloc", &[heap, 0, 8]), g.error()), (0, 6));
        assert_eq!(g.call("HeapFree", &[0x1_0000, 0, keep]), 1);
    });
}

#[test]
fn many_blocks_in_any_order() {
    game(|g| {
        let before = live().len();
        let mut random = 7u64;
        let mut next = |n: u64| {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (random >> 33) % n
        };
        let mut blocks: Vec<(u64, u64)> = Vec::new();
        for turn in 0..60_000u64 {
            if blocks.len() < 2000 && next(100) < 55 {
                let size = 8 + if next(20) == 0 {
                    next(200_000)
                } else {
                    next(600)
                };
                let p = g.call("malloc", &[size]);
                put(p, turn);
                blocks.push((p, turn));
            } else if !blocks.is_empty() {
                let (p, mark) = blocks.swap_remove(next(blocks.len() as u64) as usize);
                assert_eq!(word(p), mark);
                g.call("free", &[p]);
            }
        }
        let list = live();
        assert_eq!(list.len(), before + blocks.len());
        assert!(list.is_sorted_by(|a, b| a.address + a.size <= b.address));
        for (p, mark) in blocks {
            assert_eq!(word(p), mark);
            g.call("free", &[p]);
        }
        assert_eq!(live().len(), before);
    });
}

#[test]
fn pages() {
    const RESERVE: u64 = 0x2000;
    const COMMIT: u64 = 0x1000;
    game(|g| {
        let info = g.call("malloc", &[48]);
        let query = |at: u64| {
            assert_eq!(g.call("VirtualQuery", &[at, info, 48]), 48);
            let half = |n: u64| word(info + n) & 0xffff_ffff;
            (word(info + 8), word(info + 24), half(32), half(36)) // region, size, state, flags
        };
        let p = g.call("VirtualAlloc", &[0, 0x9_0000, RESERVE, 4]);
        assert!(p != 0 && p.is_multiple_of(0x1_0000));
        assert_eq!(query(p + 0x5123), (p, 0x8_b000, 0x2000, 0));
        // Three of Windows' pages, on a border between two of macOS'.
        assert_eq!(
            g.call("VirtualAlloc", &[p + 0x3000, 0x3000, COMMIT, 4]),
            p + 0x3000
        );
        for page in 3..6 {
            put(p + page * 0x1000, page);
        }
        assert_eq!(query(p + 0x3000), (p, 0x3000, 0x1000, 4));
        assert_eq!(g.call("VirtualFree", &[p + 0x4000, 0x1000, 0x4000]), 1);
        assert_eq!((word(p + 0x3000), word(p + 0x5000)), (3, 5));
        g.call("VirtualAlloc", &[p + 0x4000, 0x1000, COMMIT, 4]);
        assert_eq!(word(p + 0x4000), 0, "zero again");
        assert_eq!(
            g.call("VirtualProtect", &[p + 0x3000, 0x3000, 0x40, info]),
            1
        );
        assert_eq!(word(info) & 0xffff_ffff, 4);
        // Refused.
        assert_eq!(
            (g.call("VirtualProtect", &[p, 0x1000, 2, info]), g.error()),
            (0, 487)
        );
        assert_eq!(
            (g.call("VirtualAlloc", &[p, 0x1000, RESERVE, 4]), g.error()),
            (0, 487)
        );
        assert_eq!(
            (g.call("VirtualAlloc", &[0, 0, RESERVE, 4]), g.error()),
            (0, 87)
        );
        assert_eq!(
            (g.call("VirtualFree", &[p + 0x1_0000, 0, 0x8000]), g.error()),
            (0, 487)
        );
        assert_eq!((g.call("VirtualFree", &[p, 1, 0x8000]), g.error()), (0, 87));
        assert_eq!(g.call("VirtualFree", &[p, 0, 0x8000]), 1);
        assert_eq!(query(p).2, 0x1_0000, "free");
        // The same place can be asked for, and 2 GB at once from the top.
        assert_eq!(g.call("VirtualAlloc", &[p, 0x1000, RESERVE | COMMIT, 4]), p);
        let big = g.call(
            "VirtualAlloc",
            &[0, 0x8000_0000, 0x10_0000 | RESERVE | COMMIT, 4],
        );
        assert_eq!(big, HEAP.end - 0x8000_0000);
        put(big + 0x7fff_fff8, 1);
        assert_eq!(
            live().last().map(|a| (a.address, a.size)),
            Some((big, 0x8000_0000))
        );
        for at in [p, big] {
            assert_eq!(g.call("VirtualFree", &[at, 0, 0x8000]), 1);
        }
        g.call("free", &[info]);
    });
}

/// Argument: a list with the main fiber, this fiber, a counter, and the fiber-local slot.
unsafe extern "C-unwind" fn fiber(ctx: *mut GuestCtx) {
    unsafe {
        let g = Game(ctx);
        let list = (*ctx).rcx;
        loop {
            let data = word((*ctx).gs_base + 0x20);
            assert_eq!(
                (data, word(data)),
                (word(list + 8), list),
                "GetCurrentFiber, GetFiberData"
            );
            let slot = word(list + 24);
            assert_eq!(
                g.call("FlsGetValue", &[slot]),
                word(list + 16),
                "this fiber's own value"
            );
            put(list + 16, word(list + 16) + 1);
            g.call("FlsSetValue", &[slot, word(list + 16)]);
            (*ctx).rbx = list; // each fiber has its own registers
            g.call("SwitchToFiber", &[word(list)]);
            assert_eq!((*ctx).rbx, list);
        }
    }
}

#[test]
fn fibers() {
    game(|g| {
        let before = live().len();
        let slot = g.call("FlsAlloc", &[0]);
        g.call("FlsSetValue", &[slot, 1234]);
        assert_eq!((g.call("ConvertFiberToThread", &[]), g.error()), (0, 1281));
        let main = g.call("ConvertThreadToFiber", &[77]);
        assert_eq!(word(main), 77);
        assert_eq!((g.call("ConvertThreadToFiber", &[0]), g.error()), (0, 1280));
        let entry = address("fiber", fiber);
        let lists = [0, 1].map(|_| {
            let list = g.call("calloc", &[4, 8]);
            let new = g.call("CreateFiberEx", &[0x8000, 0x2_0000, 0, entry, list]);
            for (i, value) in [main, new, 0, slot].into_iter().enumerate() {
                put(list + 8 * i as u64, value);
            }
            list
        });
        let block = unsafe { (*g.0).gs_base };
        let stack = (word(block + 8), word(block + 16));
        for turn in 1..=50 {
            for list in lists {
                g.call("SwitchToFiber", &[word(list + 8)]);
                assert_eq!(word(list + 16), turn);
            }
            assert_eq!(g.call("FlsGetValue", &[slot]), 1234);
            assert_eq!(
                (word(block + 8), word(block + 16), word(block + 0x20)),
                (stack.0, stack.1, main)
            );
        }
        for list in lists {
            g.call("DeleteFiber", &[word(list + 8)]);
            g.call("free", &[list]);
        }
        assert_eq!(g.call("ConvertFiberToThread", &[]), 1);
        assert_eq!(word(block + 0x20), 0);
        g.call("FlsFree", &[slot]);
        assert_eq!(live().len(), before);
    });
}

/// Argument: a list with a lock (40 bytes), a counter, an event to wait for and a std::mutex.
unsafe extern "C-unwind" fn worker(ctx: *mut GuestCtx) {
    unsafe {
        let g = Game(ctx);
        let list = (*ctx).rcx;
        assert_eq!(
            g.call("WaitForSingleObject", &[word(list + 48), 0xffff_ffff]),
            0
        );
        for _ in 0..200 {
            g.call("EnterCriticalSection", &[list]);
            g.call("_Mtx_lock", &[list + 64]);
            let count = word(list + 40);
            g.call("Sleep", &[0]);
            put(list + 40, count + 1);
            g.call("_Mtx_unlock", &[list + 64]);
            g.call("LeaveCriticalSection", &[list]);
        }
        finish(ctx, 7u32);
    }
}

#[test]
fn threads_and_locks() {
    game(|g| {
        let list = g.call("calloc", &[20, 8]);
        g.call("InitializeCriticalSection", &[list]);
        g.call("_Mtx_init_in_situ", &[list + 64, 1]);
        let event = g.call("CreateEventA", &[0, 1, 0, 0]);
        put(list + 48, event);
        let entry = address("worker", worker);
        let handles = g.call("calloc", &[4, 8]);
        for i in 0..4 {
            let suspended = 4 * u64::from(i == 3);
            let handle = g.call("CreateThread", &[0, 0x2_0000, entry, list, suspended, 0]);
            assert_ne!(handle, 0);
            put(handles + 8 * i, handle);
        }
        assert_eq!(
            g.call("WaitForMultipleObjectsEx", &[4, handles, 1, 20, 0]),
            258,
            "time is up"
        );
        g.call("SetEvent", &[event]);
        assert_eq!(g.call("ResumeThread", &[word(handles + 24)]), 1);
        assert_eq!(
            g.call("WaitForMultipleObjectsEx", &[4, handles, 1, 20_000, 0]),
            0
        );
        assert_eq!(word(list + 40), 800);
        for i in 0..4 {
            assert_eq!(g.call("CloseHandle", &[word(handles + 8 * i)]), 1);
        }
        assert_eq!((g.call("CloseHandle", &[word(handles)]), g.error()), (0, 6));
        g.call("CloseHandle", &[event]);
        g.call("free", &[handles]);
        g.call("free", &[list]);
    });
}

#[test]
fn files_are_written_in_the_player_folder_only() {
    const WRITE: u64 = 0x4000_0000;
    const READ: u64 = 0x8000_0000;
    const NONE: u64 = 0xffff_ffff_ffff_ffff;
    game(|g| {
        let count = g.call("calloc", &[1, 8]);
        // The game's own files can be read and not changed.
        let own = g.text("C:\\Halo\\game.txt");
        let file = g.call("CreateFileA", &[own, READ, 1, 0, 3, 0, 0]);
        assert_ne!(file, NONE, "error {}", g.error());
        let buffer = g.call("calloc", &[1, 64]);
        assert_eq!(g.call("GetFileInformationByHandle", &[file, buffer]), 1);
        assert_eq!(word(buffer + 32), 9u64 << 32);
        assert_eq!(g.call("GetFileInformationByHandle", &[file, 0]), 0);
        unsafe { (buffer as *mut u8).write_bytes(0, 64) };
        assert_eq!(g.call("ReadFile", &[file, buffer, 9, count, 0]), 1);
        assert_eq!(
            (word(count), unsafe { CStr::from_ptr(buffer as *const _) }),
            (9, c"game file")
        );
        // Queue a completion, close the file, and still retrieve its packet.
        let port = g.call("CreateIoCompletionPort", &[file, 0, 77, 0]);
        assert_ne!(port, 0);
        let mut overlapped = [0u64; 4];
        let ov = overlapped.as_mut_ptr() as u64;
        assert_eq!(g.call("ReadFile", &[file, buffer, 9, count, ov]), 1);
        g.call("CloseHandle", &[file]);
        let mut key = 0u64;
        let mut address = 0u64;
        assert_eq!(
            g.call(
                "GetQueuedCompletionStatus",
                &[port, count, &raw mut key as u64, &raw mut address as u64, 0]
            ),
            1
        );
        assert_eq!((word(count), key, address), (9, 77, ov));
        g.call("CloseHandle", &[port]);
        // A directory produces a real I/O error, never a successful EOF.
        let directory = g.call(
            "CreateFileA",
            &[c"C:\\Halo".as_ptr() as u64, READ, 7, 0, 3, 0x0200_0000, 0],
        );
        assert_ne!(directory, NONE);
        for offset in [0, ov] {
            assert_eq!(
                g.call("ReadFile", &[directory, buffer, 1, count, offset]),
                0
            );
            assert_ne!(g.error(), 38);
            assert_eq!(word(count), 0);
        }
        g.call("CloseHandle", &[directory]);
        assert_eq!(
            (
                g.call("CreateFileA", &[own, WRITE, 0, 0, 3, 0, 0]),
                g.error()
            ),
            (NONE, 5)
        );
        let new = g.text("C:\\Halo\\new.txt");
        assert_eq!(
            (
                g.call("CreateFileA", &[new, WRITE, 0, 0, 2, 0, 0]),
                g.error()
            ),
            (NONE, 5)
        );
        assert_eq!((g.call("DeleteFileA", &[own]), g.error()), (0, 5));
        let missing = g.text("C:\\Halo\\missing.txt");
        assert_eq!(
            (
                g.call("CreateFileA", &[missing, READ, 1, 0, 3, 0, 0]),
                g.error()
            ),
            (NONE, 2)
        );
        // The player's folder takes files.
        let saves = g.text("C:\\Users\\Player\\save.bin");
        let file = g.call("CreateFileA", &[saves, WRITE | READ, 0, 0, 2, 0, 0]);
        assert_ne!(file, NONE, "error {}", g.error());
        assert_eq!(g.call("WriteFile", &[file, own, 10, count, 0]), 1);
        g.call("CloseHandle", &[file]);
        assert_eq!(g.call("DeleteFileA", &[saves]), 1);
        // A link does not lead back to the game's files.
        let home = user_folder().join("home");
        std::os::unix::fs::symlink(game::game_folder(), home.join("link")).expect("a link");
        let linked = g.text("C:\\Users\\Player\\link\\new.txt");
        assert_eq!(
            (
                g.call("CreateFileA", &[linked, WRITE, 0, 0, 2, 0, 0]),
                g.error()
            ),
            (NONE, 5)
        );
        let up = g.text("C:\\Users\\Player\\..\\..\\Halo\\new.txt");
        assert_eq!(
            (
                g.call("CreateFileA", &[up, WRITE, 0, 0, 2, 0, 0]),
                g.error()
            ),
            (NONE, 5)
        );
        for block in [count, own, buffer, new, missing, saves, linked, up] {
            g.call("free", &[block]);
        }
    });
}

unsafe extern "C-unwind" fn compare(ctx: *mut GuestCtx) {
    unsafe {
        let (a, b) = (word((*ctx).rcx) as u32, word((*ctx).rdx) as u32);
        finish(ctx, a.cmp(&b) as i32);
    }
}

#[test]
fn small_functions() {
    game(|g| {
        // qsort, for lengths around Microsoft's limit for short parts.
        let compare = address("compare", compare);
        for count in [0u64, 1, 2, 7, 8, 9, 10, 100, 1000] {
            let list = g.call("malloc", &[8 * count]);
            let mut wanted: Vec<u64> = (0..count).map(|i| i * 7919 % 97).collect();
            for (i, &value) in wanted.iter().enumerate() {
                put(list + 8 * i as u64, value);
            }
            g.call("qsort", &[list, count, 8, compare]);
            wanted.sort_unstable();
            let got: Vec<u64> = (0..count).map(|i| word(list + 8 * i)).collect();
            assert_eq!(got, wanted, "{count}");
            g.call("free", &[list]);
        }
        // printf: the unnamed arguments are 8 bytes each.
        let buffer = g.call("calloc", &[1, 100]);
        let format = g.text("%s %05d %.2f %llx");
        let name = g.text("Chief");
        let args = g.call("malloc", &[32]);
        for (i, value) in [
            name,
            (-42i32) as u32 as u64,
            1.005f64.to_bits(),
            0x1234_5678_9abc,
        ]
        .into_iter()
        .enumerate()
        {
            put(args + 8 * i as u64, value);
        }
        g.call(
            "__stdio_common_vsprintf",
            &[0, buffer, 100, format, 0, args],
        );
        assert_eq!(
            unsafe { CStr::from_ptr(buffer as *const _) },
            c"Chief -0042 1.00 123456789abc"
        );
        // No network, and that is what the game hears.
        g.call("WSAStartup", &[0x202, g.call("malloc", &[408])]);
        assert_eq!(
            (g.call("socket", &[2, 1, 6]), g.call("WSAGetLastError", &[])),
            (u64::MAX, 10050)
        );
        assert_eq!(
            Windows.function("WS2_32.dll", "#23").map(|f| f.name),
            Some("socket")
        );
        // DLLs that are really this program.
        let kernel = g.call("GetModuleHandleA", &[g.text("KERNEL32")]);
        assert_ne!(kernel, 0);
        let sleep = g.call("GetProcAddress", &[kernel, g.text("Sleep")]);
        assert_eq!(hn_image::describe(sleep), "KERNEL32.dll!Sleep");
        assert_eq!(
            (
                g.call("GetProcAddress", &[kernel, g.text("Nonsense")]),
                g.error()
            ),
            (0, 127)
        );
        assert_eq!(
            (g.call("LoadLibraryA", &[g.text("dbghelp.dll")]), g.error()),
            (0, 126)
        );
    });
}

/// Capital letters come from a table and long texts from a loop of its own: the same letters as one by one.
#[test]
fn capital_letters() {
    const CAPITALS: u64 = 0x200;
    const SMALL: u64 = 0x100;
    // Turns the two bytes of each letter around, which goes the long way.
    const TURNED: u64 = 0x800;
    game(|g| {
        let bytes = 2 * 65536;
        let [from, to, turned] = [(); 3].map(|()| g.call("malloc", &[bytes]));
        // SAFETY: just made, and nobody else has them.
        let [from_, to_, turned_] = [from, to, turned]
            .map(|at| unsafe { std::slice::from_raw_parts_mut(at as *mut u16, 65536) });
        for (c, at) in (0..=u16::MAX).zip(from_.iter_mut()) {
            *at = c;
        }
        let change = |flags, to| {
            let n = g.call(
                "LCMapStringEx",
                &[0, flags, from, 65536, to, 65536, 0, 0, 0],
            );
            assert_eq!(n, 65536);
        };
        change(CAPITALS, to);
        change(CAPITALS | TURNED, turned);
        for (c, (&a, &b)) in to_.iter().zip(turned_.iter()).enumerate() {
            assert_eq!(a, b.swap_bytes(), "{c:#x}");
        }
        for (small, capital) in "azéÿяω".encode_utf16().zip("AZÉŸЯΩ".encode_utf16()) {
            assert_eq!(to_[small as usize], capital);
        }
        for same in "AZ09_ß÷ıſ你".encode_utf16() {
            assert_eq!(to_[same as usize], same);
        }
        change(SMALL, to);
        for (small, capital) in "azéÿяω".encode_utf16().zip("AZÉŸЯΩ".encode_utf16()) {
            assert_eq!(to_[capital as usize], small);
        }
        for at in [from, to, turned] {
            g.call("free", &[at]);
        }
    });
}

/// The signature was made with `openssl dgst -sha1 -sign` and a key made for this test.
#[test]
fn a_signature() {
    let bytes = |hex: &str| -> Vec<u8> {
        (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex"))
            .collect()
    };
    let (modulus, digest, signature) = (bytes(MODULUS), bytes(DIGEST), bytes(SIGNATURE));
    game(|g| {
        let wide = |what: &str| {
            let at = g.call("calloc", &[what.len() as u64 + 1, 2]);
            for (i, c) in what.encode_utf16().enumerate() {
                unsafe { (at as *mut u16).add(i).write(c) };
            }
            at
        };
        let copy = |bytes: &[u8]| {
            let at = g.call("malloc", &[bytes.len() as u64]);
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len()) };
            at
        };
        let handle = g.call("calloc", &[1, 8]);
        assert_eq!(
            g.call("BCryptOpenAlgorithmProvider", &[handle, wide("RSA"), 0, 0]),
            0
        );
        let algorithm = word(handle);
        let mut blob = Vec::new();
        for value in [
            0x3141_5352,
            8 * modulus.len() as u32,
            3,
            modulus.len() as u32,
            0,
            0,
        ] {
            blob.extend_from_slice(&value.to_le_bytes());
        }
        blob.extend_from_slice(&[1, 0, 1]);
        blob.extend_from_slice(&modulus);
        let (kind, at, size) = (wide("RSAPUBLICBLOB"), copy(&blob), blob.len() as u64);
        assert_eq!(
            g.call(
                "BCryptImportKeyPair",
                &[algorithm, 0, kind, handle, at, size - 1, 0]
            ),
            0xC000_000D
        );
        assert_eq!(
            g.call(
                "BCryptImportKeyPair",
                &[algorithm, 0, kind, handle, at, size, 0]
            ),
            0
        );
        let key = word(handle);
        let (digest, signature, size) = (copy(&digest), copy(&signature), signature.len() as u64);
        assert_eq!(
            g.call(
                "BCryptVerifySignature",
                &[key, 0, digest, 20, signature, size, 2]
            ),
            0
        );
        put(digest, 0);
        assert_eq!(
            g.call(
                "BCryptVerifySignature",
                &[key, 0, digest, 20, signature, size, 2]
            ),
            0xC000_A000
        );
        assert_eq!(g.call("BCryptDestroyKey", &[key]), 0);
        assert_eq!(g.call("BCryptDestroyKey", &[key]), 0xC000_0008);
    });
}
const MODULUS: &str = "a1aa35f26c0311d090686d22ae537a2624fa26275cf8a013b5412d469eb6415112b16457e3a9f56718f998da9c5d67e2f4cd420f5fde039a12b992872e3d89d67f30660649ebef66fe9941a8f042ec62539e90c89f7e2d981687664ea6fc9f60c79b84c86f358ab6c472193743fc5a72137e96ed9f5810cc651b8f756916a1a7";
const DIGEST: &str = "33b1eac210971fb02a3b90afce9dbff758be794d";
const SIGNATURE: &str = "13bea1719f5519b5f8d72adac87c91465ecc66e5ff5802f6bbca53683769400658b2a54cecc9ade1cc4d06ddb6ac69d56ac97a0076df10862937279fb739d97987161ef9ec6a87d161872b846fdee5948592916e3c2b98bb31cf90feba305f695adfda14e097ecf18b751ec76d3989eca35fa982f37f1a2e545ed91e16904bd4";

/// Both let the turn go for something this long, and must still have it afterwards and do the same.
#[test]
fn long_copies_and_hashes_without_the_turn() {
    hn_win32::copy_outside();
    game(|g| {
        const BYTES: u64 = 1 << 20;
        let (from, to) = (
            g.call("malloc", &[BYTES]),
            g.call("calloc", &[1, BYTES + 8]),
        );
        for at in (0..BYTES).step_by(8) {
            put(from + at, at.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        }
        assert_eq!(g.call("memcpy", &[to, from, BYTES]), to);
        assert!(hn_abi::TurnScheduler::holds_turn(&game::TURNS));
        assert_eq!(g.call("memcmp", &[to, from, BYTES]) as u32, 0);
        assert_eq!(word(to + BYTES), 0, "a byte too many");
        // In one go, and in pieces too short to let the turn go.
        let algorithm = g.call("calloc", &[4, 8]);
        // "SHA1" and its end, two bytes a letter.
        let name = g.call("calloc", &[2, 8]);
        put(name, 0x0031_0041_0048_0053);
        assert_eq!(
            g.call("BCryptOpenAlgorithmProvider", &[algorithm, name, 0, 0]),
            0
        );
        let digests = [BYTES, 4096].map(|piece| {
            let hash = g.call("calloc", &[1, 8]);
            let made = [word(algorithm), hash, 0, 0, 0, 0, 0];
            assert_eq!(g.call("BCryptCreateHash", &made), 0);
            for at in (0..BYTES).step_by(piece as usize) {
                assert_eq!(
                    g.call("BCryptHashData", &[word(hash), from + at, piece, 0]),
                    0
                );
            }
            let digest = g.call("calloc", &[3, 8]);
            assert_eq!(g.call("BCryptFinishHash", &[word(hash), digest, 20, 0]), 0);
            [word(digest), word(digest + 8), word(digest + 16)]
        });
        assert_eq!(digests[0], digests[1]);
        assert!(hn_abi::TurnScheduler::holds_turn(&game::TURNS));
    });
}

#[test]
fn wsprintf_consumes_only_the_actual_arguments_at_the_stack_edge() {
    game(|g| {
        let mut out = [0u16; 1024];
        let call = |text: &str, args: &[u64], out: &mut [u16; 1024]| {
            let fmt: Vec<_> = text.encode_utf16().chain([0]).collect();
            let mut input = vec![out.as_mut_ptr() as u64, fmt.as_ptr() as u64];
            input.extend_from_slice(args);
            let n = g.call("wsprintfW", &input) as usize;
            String::from_utf16(&out[..n]).unwrap()
        };
        // Make the caller's shadow space the final bytes of the writable page.
        unsafe {
            let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
            let mem = libc::mmap(
                std::ptr::null_mut(),
                2 * page,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANON | libc::MAP_PRIVATE,
                -1,
                0,
            );
            assert_ne!(mem, libc::MAP_FAILED);
            assert_eq!(libc::mprotect(mem.add(page), page, libc::PROT_NONE), 0);
            let old = (*g.0).rsp;
            (*g.0).rsp = mem.add(page) as u64;
            let plain = call("hello%", &[], &mut out);
            let two = call("%d %d %% %q%0", &[42, 7], &mut out);
            (*g.0).rsp = old;
            assert_eq!(libc::munmap(mem, page * 2), 0);
            assert_eq!(plain, "hello");
            assert_eq!(two, "42 7 % %q");
        }
        assert_eq!(call("%d%d%d", &[1, 2, 3], &mut out), "123");
        assert_eq!(call(&"%d".repeat(65), &[1; 64], &mut out), "1".repeat(64));
        assert_eq!(g.call("wsprintfW", &[0, 0]), 0);
    });
}

#[test]
fn format_message_rejects_bad_insert_formats() {
    game(|g| {
        let mut buf = [0u8; 64];
        let arg = 42u64;
        for (s, want) in [
            (c"%1!!", 0),
            (c"%1!%n!", 0),
            (c"%1!*s!", 0),
            (c"%1!n!", 0),
            (c"%1!04X!", 4),
        ] {
            let n = g.call(
                "FormatMessageA",
                &[
                    0x2400,
                    s.as_ptr() as u64,
                    0,
                    0,
                    buf.as_mut_ptr() as u64,
                    64,
                    &raw const arg as u64,
                ],
            );
            assert_eq!(n, want);
        }
        assert_eq!(&buf[..5], b"002A\0");
    });
}

#[test]
fn crt_precision_exponents_and_invalid_wide_characters() {
    game(|g| {
        let mut buf = [0u8; 1024];
        let dst = buf.as_mut_ptr() as u64;
        let args = [42u64, 5, 1.0f64.to_bits()];
        let format = c"%.100d %b %e";
        let n = g.call(
            "__stdio_common_vsprintf_s",
            &[
                16,
                dst,
                1024,
                format.as_ptr() as u64,
                0,
                args.as_ptr() as u64,
            ],
        );
        let expected = format!("{:0100} 101 1.000000e+000", 42);
        assert_eq!(n, expected.len() as u64);
        assert_eq!(&buf[..n as usize], expected.as_bytes());
        let n = g.call(
            "__stdio_common_vsprintf",
            &[
                16,
                dst,
                1024,
                c"%.505e".as_ptr() as u64,
                0,
                args[2..].as_ptr() as u64,
            ],
        );
        assert_eq!(n, 511);
        assert_eq!(buf[511], 0);
        let n = g.call(
            "__stdio_common_vsprintf",
            &[
                0,
                dst,
                1024,
                c"%.700d".as_ptr() as u64,
                0,
                args.as_ptr() as u64,
            ],
        );
        assert_eq!(n, 700);
        assert_eq!(&buf[698..701], b"42\0");
        let bad = [0x100u16, 0];
        buf.fill(33);
        assert_eq!(
            g.call("wcstombs", &[dst, bad.as_ptr() as u64, 1024]),
            u64::MAX
        );
        assert_eq!(unsafe { *(g.call("_errno", &[]) as *const i32) }, 42);
        assert_eq!(buf, [33; 1024]);
        for name in ["div", "ldiv"] {
            assert_eq!(g.call(name, &[0x80000000, u64::MAX]), 0x80000000);
        }
        for name in ["fread", "fwrite"] {
            let stream = g.call("__acrt_iob_func", &[0]);
            assert_eq!(g.call(name, &[dst, 1 << 63, 2, stream]), 0);
        }
        assert_eq!(
            g.call("__stdio_common_vsprintf", &[0, dst, 1024, 0, 0, 0]),
            u32::MAX as u64
        );
        let scan = [dst, 0];
        assert_eq!(
            g.call(
                "__stdio_common_vsscanf",
                &[
                    1,
                    c"x".as_ptr() as u64,
                    1,
                    c"%s".as_ptr() as u64,
                    0,
                    scan.as_ptr() as u64
                ]
            ),
            0
        );
        assert_eq!(buf[0], 33);
    });
}

#[test]
fn completion_ports_keep_exactly_one_file_reference() {
    game(|g| {
        let open = || g.call("CreateFileA", &[c"NUL".as_ptr() as u64, 0, 0, 0, 3, 0, 0]);
        let first = open();
        assert_ne!(first, u64::MAX);
        let port = g.call("CreateIoCompletionPort", &[first, 0, 31, 0]);
        assert_ne!(port, 0);
        let second = open();
        let next = open();
        assert_eq!(g.call("CloseHandle", &[next]), 1);
        assert_eq!(g.call("CreateIoCompletionPort", &[0, 0, 0, 0]), 0);
        assert_eq!(
            g.call("CreateIoCompletionPort", &[second, port, 32, 0]),
            port
        );
        assert_eq!(g.call("CreateIoCompletionPort", &[second, 0, 0, 0]), 0);
        let probe = open();
        assert_eq!(probe, next, "no hidden handle");
        for handle in [probe, second, first] {
            assert_eq!(g.call("CloseHandle", &[handle]), 1);
        }
        let mut outputs = [0u64; 3];
        let p = outputs.as_mut_ptr() as u64;
        assert_eq!(
            g.call("GetQueuedCompletionStatus", &[port, p, p + 8, p + 16, 0]),
            0
        );
        assert_eq!(g.error(), 258);
        assert_eq!(g.call("CloseHandle", &[port]), 1);
    });
}

#[test]
fn hash_keeps_its_kind_after_its_provider_closes() {
    game(|g| {
        let name: Vec<_> = "SHA256\0".encode_utf16().collect();
        let (mut provider, mut hash) = (0u64, 0u64);
        let mut bytes = [0u8; 32];
        assert_eq!(
            g.call(
                "BCryptOpenAlgorithmProvider",
                &[&raw mut provider as u64, name.as_ptr() as u64, 0, 0]
            ),
            0
        );
        assert_eq!(
            g.call(
                "BCryptCreateHash",
                &[provider, &raw mut hash as u64, 0, 0, 0, 0, 0]
            ),
            0
        );
        assert_eq!(g.call("BCryptCloseAlgorithmProvider", &[provider, 0]), 0);
        assert_eq!(
            g.call("BCryptHashData", &[hash, c"abc".as_ptr() as u64, 3, 0]),
            0
        );
        assert_eq!(
            g.call(
                "BCryptFinishHash",
                &[hash, bytes.as_mut_ptr() as u64, 32, 0]
            ),
            0
        );
        assert_eq!(
            bytes.map(|b| format!("{b:02x}")).concat(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(g.call("BCryptDestroyHash", &[hash]), 0);
        for bad in [hash, provider, u64::MAX] {
            assert_eq!(g.call("BCryptDestroyHash", &[bad]), 0xc0000008);
        }
    });
}

#[test]
fn deleted_graphics_objects_free_their_slots_and_negative_lengths_never_write() {
    unsafe extern "C" {
        fn hn_w32_new_brush(color: u32) -> u32;
    }
    game(|g| {
        let dc = g.call("CreateCompatibleDC", &[0]);
        assert_ne!(dc, 0);
        let brush = unsafe { hn_w32_new_brush(0x123456) } as u64;
        let mut dst = [42u8; 64];
        assert_ne!(brush, 0);
        assert_eq!(
            g.call("GetObjectA", &[brush, u64::MAX, dst.as_mut_ptr() as u64]),
            0
        );
        assert_eq!(dst, [42; 64]);
        assert_ne!(g.call("SelectObject", &[dc, brush]), 0);
        assert_eq!(g.call("DeleteObject", &[brush]), 1);
        assert_eq!(g.call("DeleteDC", &[dc]), 1);
        assert_eq!(
            g.call("GetObjectA", &[brush, 16, dst.as_mut_ptr() as u64]),
            0
        );
        let again = g.call("CreateCompatibleDC", &[0]);
        assert_eq!(again, dc);
        let another = unsafe { hn_w32_new_brush(0) } as u64;
        assert_eq!(another, brush);
        assert_eq!(g.call("DeleteObject", &[another]), 1);
        assert_eq!(g.call("DeleteDC", &[again]), 1);
    });
}

#[test]
fn invalid_waits_and_depth_wrap_do_not_corrupt_sequence() {
    game(|g| {
        for n in [0, 1] {
            assert_eq!(
                g.call("WaitForMultipleObjects", &[n, 0, 0, 0]),
                u32::MAX as u64
            );
            assert_eq!(g.error(), 87);
        }
        let mut head = [0x1ffffu64, 0];
        let mut item = 0u64;
        let ptr = head.as_mut_ptr() as u64;
        g.call("InterlockedPushEntrySList", &[ptr, &raw mut item as u64]);
        assert_eq!(head[0], 0x20000);
        g.call("InterlockedPopEntrySList", &[ptr]);
        assert_eq!(head[0], 0x3ffff);
        assert_eq!(g.call("__WSAFDIsSet", &[1, 0]), 0);
        assert_eq!(g.call("GetClientRect", &[0, 0]), 0);
        assert_eq!(g.call("VirtualQuery", &[0, 0, 48]), 0);
    });
}

#[test]
fn overlapping_copies_and_realloc_preserve_data() {
    hn_win32::copy_outside();
    game(|g| {
        let mut values: Vec<u8> = (0..8192).map(|i| (i % 251) as u8).collect();
        let mut wanted = values.clone();
        wanted.copy_within(0..8000, 13);
        let p = values.as_mut_ptr() as u64;
        g.call("memcpy", &[p + 13, p, 8000]);
        assert_eq!(values, wanted);
        let old = g.call("malloc", &[8192]);
        g.call("memcpy", &[old, p, 8192]);
        let new = g.call("realloc", &[old, 100_000]);
        assert_ne!(new, 0);
        assert_eq!(g.call("memcmp", &[new, p, 8192]), 0);
        g.call("free", &[new]);
    });
}

#[test]
fn size_queries_ignore_the_upper_half_of_win32_lengths() {
    game(|g| {
        const HIGH: u64 = 0xdead_0000_0000;
        let src = c"abc".as_ptr() as u64;
        let map = |len, cap| g.call("LCMapStringA", &[0x409, 0x200, src, len, 0, cap]);
        assert_eq!(map(HIGH | 3, HIGH), 3);
        assert_eq!((map(HIGH, 0), g.error()), (0, 87));
        assert_eq!((map(3, HIGH | 1), g.error()), (0, 87));

        let needed = g.call("GetCurrentDirectoryA", &[0, 0]);
        assert!(needed > 1);
        assert_eq!(g.call("GetCurrentDirectoryA", &[HIGH, 0]), needed);
        assert_eq!(g.call("GetCurrentDirectoryA", &[HIGH | 1, 0]), 0);
        assert_eq!(g.error(), 87);
    });
}

#[test]
fn invalid_text_and_file_parameters_fail_without_writing() {
    game(|g| {
        let mut out = [0x55u16; 8];
        let p = out.as_mut_ptr() as u64;
        assert_eq!(g.call("GetStringTypeW", &[1, 0, 1, p]), 0);
        assert_eq!(g.call("GetStringTypeA", &[0, 1, 0, 1, p]), 0);
        assert_eq!(g.call("LCMapStringA", &[0, 0, 0, 1, p, 8]), 0);
        assert_eq!(g.call("LCMapStringW", &[0, 0, 0, 1, p, 8]), 0);
        assert_eq!(g.call("GetLocaleInfoA", &[0x409, 2, 0, 8]), 0);
        assert_eq!(g.call("GetCurrentDirectoryA", &[32, 0]), 0);
        assert_eq!(g.call("GetFileAttributesExA", &[0, 0, 0]), 0);
        assert_eq!(g.call("GetEnvironmentVariableA", &[0, p, 8]), 0);
        assert_eq!(out, [0x55; 8]);
        for n in [8, 1024] {
            let text = vec![b'a'; n];
            let mut wide = vec![0u16; n];
            let mut decoded = vec![0u8; n];
            let w = wide.as_mut_ptr() as u64;
            assert_eq!(
                g.call(
                    "MultiByteToWideChar",
                    &[65001, 0, text.as_ptr() as u64, n as u64, w, n as u64]
                ),
                n as u64
            );
            assert_eq!(
                g.call(
                    "WideCharToMultiByte",
                    &[
                        65001,
                        0,
                        w,
                        n as u64,
                        decoded.as_mut_ptr() as u64,
                        n as u64,
                        0,
                        0
                    ]
                ),
                n as u64
            );
            assert_eq!(text, decoded);
        }
    });
}

#[test]
fn match_event_accepts_a_signal_from_outside_the_turn() {
    game(|g| {
        let event = g.call("CreateEventW", &[0, 0, 0, 0]);
        let never = g.call("CreateEventW", &[0, 0, 0, 0]);
        assert_ne!(event, 0);
        assert_ne!(never, 0);
        let handles = [never, event];
        let signal = Windows.function("KERNEL32.dll", "SetEvent").unwrap().call;
        let caller = std::thread::spawn(move || {
            let mut ctx = GuestCtx {
                rcx: event,
                ..Default::default()
            };
            unsafe { signal(&raw mut ctx) };
            ctx.rax
        });
        assert_eq!(
            g.call(
                "WaitForMultipleObjects",
                &[2, handles.as_ptr() as u64, 0, 2000]
            ),
            1
        );
        assert_eq!(caller.join().unwrap(), 1);
        assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 258);
        for h in handles {
            assert_eq!(g.call("CloseHandle", &[h]), 1);
        }
    });
}

#[test]
fn move_file_ex_replaces_existing_and_enforces_sandbox() {
    use std::os::unix::fs::PermissionsExt;
    game(|g| {
        let home = user_folder().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let src_path = home.join("save.tmp");
        let dst_path = home.join("save.bin");
        let ro_dst_path = home.join("save.ro");
        let dir_path = home.join("dir_dst");
        std::fs::write(&src_path, b"new-save").unwrap();
        std::fs::write(&dst_path, b"old-save").unwrap();
        let _ = std::fs::set_permissions(&ro_dst_path, std::fs::Permissions::from_mode(0o644));
        std::fs::write(&ro_dst_path, b"locked").unwrap();
        std::fs::set_permissions(&ro_dst_path, std::fs::Permissions::from_mode(0o444)).unwrap();
        let _ = std::fs::remove_dir(&dir_path);
        std::fs::create_dir(&dir_path).unwrap();
        let src = g.text(r"C:\Users\Player\save.tmp");
        let dst = g.text(r"C:\Users\Player\save.bin");
        let ro_dst = g.text(r"C:\Users\Player\save.ro");
        let dir = g.text(r"C:\Users\Player\dir_dst");
        let ro = g.text("game.txt");
        // Without MOVEFILE_REPLACE_EXISTING, an existing target fails with ERROR_ALREADY_EXISTS (183).
        assert_eq!((g.call("MoveFileExA", &[src, dst, 0]), g.error()), (0, 183));
        assert_eq!(std::fs::read(&dst_path).unwrap(), b"old-save");
        // Replacing a directory or a read-only target fails with ERROR_ACCESS_DENIED (5).
        assert_eq!((g.call("MoveFileExA", &[src, dir, 1]), g.error()), (0, 5));
        assert_eq!(
            (g.call("MoveFileExA", &[src, ro_dst, 1]), g.error()),
            (0, 5)
        );
        assert_eq!(std::fs::read(&ro_dst_path).unwrap(), b"locked");
        // Writing outside the user sandbox is refused.
        assert_eq!((g.call("MoveFileExA", &[src, ro, 1]), g.error()), (0, 5));
        // Atomic replace succeeds even with dirty upper 32 bits in the flags register.
        assert_eq!(
            g.call("MoveFileExA", &[src, dst, (0xdead_beefu64 << 32) | 1 | 8]),
            1
        );
        assert!(!src_path.exists());
        assert_eq!(std::fs::read(&dst_path).unwrap(), b"new-save");
        let _ = std::fs::set_permissions(&ro_dst_path, std::fs::Permissions::from_mode(0o644));
        let _ = std::fs::remove_file(&ro_dst_path);
        let _ = std::fs::remove_file(&dst_path);
        let _ = std::fs::remove_dir(&dir_path);
    });
}

/// Two threads of a game do it in the same moment. Each time one of them is first, and the other one hears so.
#[test]
fn two_threads_that_move_and_make_the_same_do_not_undo_each_other() {
    use std::sync::Mutex;
    let home = user_folder().join("home");
    let path = |name: &str| format!(r"C:\Users\Player\{name}");
    let answers = Mutex::new(Vec::new());
    two_at_once(200, |g, me, round| {
        let mine = format!("from-{me}-{round}");
        std::fs::write(home.join(&mine), &mine).unwrap();
        let (from, to) = (g.text(&path(&mine)), g.text(&path(&format!("to-{round}"))));
        let moved = g.call("MoveFileA", &[from, to]);
        let moved = (moved, if moved == 0 { g.error() } else { 0 });
        let folder = g.text(&path(&format!("folder-{round}")));
        let made = g.call("CreateDirectoryA", &[folder, 0]);
        let made = (made, if made == 0 { g.error() } else { 0 });
        // Both may replace a file, and nobody finds it half written.
        std::fs::write(home.join(format!("new-{me}")), [me as u8; 5000]).unwrap();
        let (new, save) = (
            g.text(&path(&format!("new-{me}"))),
            g.text(&path("both.bin")),
        );
        let replaced = g.call("MoveFileExA", &[new, save, 1 | 8]);
        let save = std::fs::read(home.join("both.bin")).unwrap();
        let whole = save.len() == 5000 && save.iter().all(|b| *b == save[0]);
        let mut all = answers.lock().unwrap();
        all.push((round, me, moved, made, replaced == 1 && whole));
    });
    let mut all = answers.into_inner().unwrap();
    all.sort_unstable();
    let mut wrong = vec![];
    for (round, both) in all.chunks(2).enumerate() {
        let one_is_first = |mut two: [(u64, u64); 2]| {
            two.sort_unstable();
            two == [(0, 183), (1, 0)]
        };
        let moved = [both[0].2, both[1].2];
        // What the loser had is still there, and what the winner had is in its place.
        let kept = (0..2).all(|me| {
            let mine = format!("from-{me}-{round}");
            let place = if moved[me].0 == 1 {
                format!("to-{round}")
            } else {
                mine.clone()
            };
            std::fs::read(home.join(place)).is_ok_and(|text| text == mine.as_bytes())
        });
        if !one_is_first(moved) || !kept {
            wrong.push(format!("round {round}: moved {moved:?}, kept {kept}"));
        }
        assert!(
            one_is_first([both[0].3, both[1].3]),
            "folder {round}: {both:?}"
        );
        assert!(both[0].4 && both[1].4, "replaced {round}: {both:?}");
        for left in [
            format!("from-0-{round}"),
            format!("from-1-{round}"),
            format!("to-{round}"),
        ] {
            let _ = std::fs::remove_file(home.join(left));
        }
        std::fs::remove_dir(home.join(format!("folder-{round}"))).unwrap();
    }
    std::fs::remove_file(home.join("both.bin")).unwrap();
    assert!(wrong.is_empty(), "{} of 200, {}", wrong.len(), wrong[0]);
}

#[test]
fn a_listed_file_can_be_opened_by_its_name() {
    game(|g| {
        let home = user_folder().join("home");
        std::fs::create_dir_all(&home).unwrap();
        // Windows' Western letters have the first name, but not the second.
        let names = ["Café.bin", "Łódź.bin"];
        for name in names {
            std::fs::write(home.join(name), name).unwrap();
        }
        let found = g.call("calloc", &[1, 320]);
        for (begin, name) in ["Caf", "Ł"].into_iter().zip(names) {
            let pattern = g.text(&format!(r"C:\Users\Player\{begin}*"));
            let search = g.call("FindFirstFileA", &[pattern, found]);
            assert_ne!(search, u64::MAX, "{name}: error {}", g.error());
            g.call("FindClose", &[search]);
            // SAFETY: WIN32_FIND_DATAA has the name at 44.
            let listed = unsafe { CStr::from_ptr((found + 44) as *const _) };
            let listed = listed.to_str().expect("text that can be passed on");
            let path = g.text(&format!(r"C:\Users\Player\{listed}"));
            let file = g.call("CreateFileA", &[path, 0x8000_0000, 0, 0, 3, 0, 0]);
            assert_ne!(file, u64::MAX, "{listed}: error {}", g.error());
            g.call("CloseHandle", &[file]);
        }
        for name in names {
            std::fs::remove_file(home.join(name)).unwrap();
        }
    });
}

/// Nobody can put the Mac to sleep in a test. `CLOCK_MONOTONIC` goes on then, and the limit of a wait must not.
#[test]
fn a_wait_does_not_count_the_time_the_mac_slept() {
    for (name, text) in [
        ("k32_obj.c", include_str!("../c/k32_obj.c")),
        ("k32_file.c", include_str!("../c/k32_file.c")),
    ] {
        assert!(!text.contains("CLOCK_MONOTONIC"), "{name}");
    }
}

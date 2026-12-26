//! A waiter publishes its own auto-reset event before dropping the critical
//! section. SetEvent remembers an early wake. The Windows layer handles the
//! scheduler turn and timeout in WaitForSingleObject.
use crate::imports::{call, k};
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table, loud_stop};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};
static WAIT: Mutex<BTreeMap<u64, VecDeque<u64>>> = Mutex::new(BTreeMap::new());
/// Takes a waiter out of the queue. False when a waker already took it, and with it the one wake it was given.
fn leave(cv: u64, event: u64) -> bool {
    let mut map = WAIT.lock().unwrap();
    let Some(q) = map.get_mut(&cv) else {
        return false;
    };
    let before = q.len();
    q.retain(|&h| h != event);
    let waiting = q.len() != before;
    if q.is_empty() {
        map.remove(&cv);
    }
    waiting
}
/// What `SleepConditionVariableCS` answers. A wait that timed out after a waker had already chosen it was
/// woken: calling that a timeout would lose the wake, because no other waiter gets it.
fn woken(result: u64, still_waiting: bool) -> Option<bool> {
    match result {
        0 => Some(true),
        258 => Some(!still_waiting),
        _ => None,
    }
}
fn wake(ctx: *mut GuestCtx, cv: u64, all: bool) {
    loop {
        let event = WAIT
            .lock()
            .unwrap()
            .get_mut(&cv)
            .and_then(VecDeque::pop_front);
        let Some(event) = event else { return };
        if k!(ctx, "SetEvent", &[event]) == 0 {
            loud_stop("WakeConditionVariable invalid event")
        }
        if !all {
            return;
        }
    }
}
host_fn! {
    fn WakeConditionVariable[ctx](cv: u64) {
        wake(ctx, cv, false)
    }
}
host_fn! {
    fn WakeAllConditionVariable[ctx](cv: u64) {
        wake(ctx, cv, true)
    }
}
host_fn! {
    fn SleepConditionVariableCS[ctx](cv: u64, cs: u64, ms: u32) -> u32 {
        if cv == 0 || cs == 0 {
            k!(ctx, "SetLastError", &[87]);
            return 0;
        }
        let event = k!(ctx, "CreateEventW", &[0, 0, 0, 0]);
        if event == 0 {
            return 0;
        }
        WAIT.lock().unwrap().entry(cv).or_default().push_back(event);
        k!(ctx, "LeaveCriticalSection", &[cs]);
        let result = k!(ctx, "WaitForSingleObject", &[event, ms.into()]);
        let still_waiting = leave(cv, event);
        k!(ctx, "CloseHandle", &[event]);
        k!(ctx, "EnterCriticalSection", &[cs]);
        match woken(result, still_waiting) {
            Some(true) => 1,
            Some(false) => {
                k!(ctx, "SetLastError", &[1460]);
                0
            }
            None => loud_stop("SleepConditionVariableCS failed"),
        }
    }
}
host_fn! {
    fn WaitForMultipleObjects[ctx](n: u32, handles: u64, all: u32, ms: u32) -> u32 {
        k!(
            ctx,
            "WaitForMultipleObjectsEx",
            &[n.into(), handles, all.into(), ms.into(), 0],
        ) as u32
    }
}
host_fn! {
    fn CoInitialize[ctx](reserved: u64) -> u32 {
        call!(ctx, "ole32.dll", "CoInitializeEx", &[reserved, 2]) as u32
    }
}
pub const KERNEL: &[HostFunction] = host_table! {"kernel32.dll":SetThreadAffinityMask,GetExitCodeThread,WaitForMultipleObjects,WakeConditionVariable,WakeAllConditionVariable,SleepConditionVariableCS};
pub const OLE: &[HostFunction] = host_table! {"ole32.dll":CoInitialize};

// Prefix of hn-win32/c/k32.h hobj. The Windows object table owns all
// handles. Read the result under its own lock before the handle can close.
#[repr(C)]
struct Object {
    kind: i32,
    refs: i32,
    fd: i32,
    manual: i32,
    signaled: i32,
    count: i64,
    max: i64,
    owner: usize,
    recursion: i32,
    abandoned: i32,
    thread: usize,
    exit_code: u64,
}
const _: () = assert!(std::mem::offset_of!(Object, exit_code) == 64);
unsafe extern "C" {
    static mut k32_dlk: libc::pthread_mutex_t;
    fn k32_hget_type(h: u64, kind: i32) -> *const Object;
}
host_fn! {
    fn GetExitCodeThread[ctx](handle: u64, out: *mut u32) -> u32 {
        if out.is_null() {
            k!(ctx, "SetLastError", &[87]);
            return 0;
        }
        let result = if handle == u64::MAX - 1 {
            Some(259)
        } else {
            unsafe {
                libc::pthread_mutex_lock(&raw mut k32_dlk);
                let object = k32_hget_type(handle, 5);
                let code = if object.is_null() {
                    None
                } else {
                    Some((*object).exit_code as u32)
                };
                libc::pthread_mutex_unlock(&raw mut k32_dlk);
                code
            }
        };
        if let Some(code) = result {
            unsafe { out.write_unaligned(code) };
            1
        } else {
            k!(ctx, "SetLastError", &[6]);
            0
        }
    }
}

// 0xde0eb takes TH32CS_SNAPTHREAD and reopens the guest threads to
// restore normal priority. Never enumerate threads of other Mac processes.
#[repr(C)]
struct ThreadHead {
    tid: u32,
    turn: u32,
    object: *mut Object,
}
unsafe extern "C" {
    fn k32_handle_add(o: *mut Object) -> u64;
    fn k32_self() -> *mut ThreadHead;
}
struct Snapshot {
    threads: Vec<u32>,
    pos: usize,
}
static SNAPSHOTS: Mutex<BTreeMap<u64, Snapshot>> = Mutex::new(BTreeMap::new());
fn threads(wanted: Option<u32>) -> (Vec<u32>, Option<u64>) {
    // hn-win32/c/k32_obj.c has HMAX=65536, four bytes per handle.
    // The current thread may not have a public handle. Hold a new
    // reference under the lock before publishing a duplicate.
    let mut ids = std::collections::BTreeSet::new();
    let mut found = std::ptr::null_mut();
    unsafe {
        let current = k32_self();
        libc::pthread_mutex_lock(&raw mut k32_dlk);
        for i in 0..65536 {
            let obj = if i == 0 {
                (*current).object
            } else {
                k32_hget_type(i * 4, 5).cast_mut()
            };
            if obj.is_null() || (*obj).signaled != 0 || (*obj).thread == 0 {
                continue;
            }
            let tid = (*((*obj).thread as *const ThreadHead)).tid;
            ids.insert(tid);
            if Some(tid) == wanted {
                (*obj).refs += 1;
                found = obj;
                break;
            }
        }
        libc::pthread_mutex_unlock(&raw mut k32_dlk);
        let h = if found.is_null() {
            None
        } else {
            Some(k32_handle_add(found))
        };
        (ids.into_iter().collect(), h)
    }
}
host_fn! {
    fn OpenThread[ctx](_access: u32, _inherit: u32, id: u32) -> u64 {
        threads(Some(id)).1.unwrap_or_else(|| {
            k!(ctx, "SetLastError", &[87]);
            0
        })
    }
}
host_fn! {
    fn CreateToolhelp32Snapshot[ctx](flags: u32, _process: u32) -> u64 {
        if flags != 4 {
            loud_stop("Halo 2 CreateToolhelp32Snapshot: only guest threads")
        }
        let handle = k!(ctx, "CreateEventW", &[0, 1, 0, 0]);
        if handle == 0 {
            return u64::MAX;
        }
        let threads = threads(None).0;
        SNAPSHOTS
            .lock()
            .unwrap()
            .insert(handle, Snapshot { threads, pos: 0 });
        handle
    }
}
fn next(ctx: *mut GuestCtx, h: u64, entry: *mut u32, first: bool) -> u32 {
    if entry.is_null() || unsafe { entry.read_unaligned() } < 28 {
        k!(ctx, "SetLastError", &[24]);
        return 0;
    }
    let tid = {
        let mut snaps = SNAPSHOTS.lock().unwrap();
        snaps.get_mut(&h).and_then(|s| {
            if first {
                s.pos = 0
            }
            let id = *s.threads.get(s.pos)?;
            s.pos += 1;
            Some(id)
        })
    };
    let Some(id) = tid else {
        k!(ctx, "SetLastError", &[18]);
        return 0;
    };
    let row = [28u32, 0, id, std::process::id(), 8, 0, 0];
    unsafe { entry.copy_from_nonoverlapping(row.as_ptr(), 7) };
    1
}
host_fn! {
    fn Thread32First[ctx](h: u64, p: *mut u32) -> u32 {
        next(ctx, h, p, true)
    }
}
host_fn! {
    fn Thread32Next[ctx](h: u64, p: *mut u32) -> u32 {
        next(ctx, h, p, false)
    }
}
host_fn! {
    fn CloseHandle[ctx](h: u64) -> u32 {
        SNAPSHOTS.lock().unwrap().remove(&h);
        k!(ctx, "CloseHandle", &[h]) as u32
    }
}
pub const THREADS: &[HostFunction] =
    host_table! {"kernel32.dll":CreateToolhelp32Snapshot,Thread32First,Thread32Next,OpenThread};
pub const SCOPED: &[HostFunction] = host_table! {"kernel32.dll":CloseHandle};

// 6cb728 and 6cb744 request CPUs 4 and 5 for the Miles timer and I/O
// threads. The cooperative scheduler cannot pin a thread to physical CPUs.
// Return ERROR_NOT_SUPPORTED to both callers (neither uses the return),
// never claim that a core has been reserved.
host_fn! {
    fn SetThreadAffinityMask[ctx](thread: u64, mask: u64) -> u64 {
        let valid = thread == u64::MAX - 1
            || unsafe {
                libc::pthread_mutex_lock(&raw mut k32_dlk);
                let ok = !k32_hget_type(thread, 5).is_null();
                libc::pthread_mutex_unlock(&raw mut k32_dlk);
                ok
            };
        if !valid {
            k!(ctx, "SetLastError", &[6]);
            return 0;
        }
        let mut process = 0u64;
        let mut system = 0u64;
        if k!(
            ctx,
            "GetProcessAffinityMask",
            &[u64::MAX, &raw mut process as u64, &raw mut system as u64],
        ) == 0
        {
            return 0;
        }
        if mask == 0 || mask & !process != 0 {
            k!(ctx, "SetLastError", &[87]);
            return 0;
        }
        if mask == process {
            return process;
        }
        k!(ctx, "SetLastError", &[50]);
        0
    }
}
#[test]
fn affinity_failure_is_visible() {
    crate::imports::provide();
    let mut stack = [0u64; 128];
    let mut c = GuestCtx::new();
    c.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    assert_eq!(k!(&raw mut c, "SetThreadAffinityMask", &[0, 0x30]), 0);
    assert_eq!(k!(&raw mut c, "GetLastError", &[]), 6);
    assert_eq!(
        k!(&raw mut c, "SetThreadAffinityMask", &[u64::MAX - 1, 0x30]),
        0
    );
    assert!(matches!(k!(&raw mut c, "GetLastError", &[]), 50 | 87));
}
#[test]
fn a_wake_that_crosses_a_timeout_is_kept() {
    let cv = &raw const WAIT as u64;
    WAIT.lock().unwrap().insert(cv, VecDeque::from([1, 2]));
    // The waker chose waiter 1 just before its wait timed out.
    let chosen = WAIT.lock().unwrap().get_mut(&cv).unwrap().pop_front();
    assert_eq!(chosen, Some(1));
    assert_eq!(woken(258, leave(cv, 1)), Some(true));
    // Nobody chose waiter 2.
    assert_eq!(woken(258, leave(cv, 2)), Some(false));
    assert!(!WAIT.lock().unwrap().contains_key(&cv));
    assert_eq!(woken(0, false), Some(true));
    assert_eq!(woken(u64::from(u32::MAX), true), None);
}

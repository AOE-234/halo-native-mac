//! Win32 objects are owned by hn-win32. These prefixes follow c/k32.h.
//! A timer worker only signals an event under k32_dlk. It never touches
//! a guest pointer, guest context, or the turn scheduler.
use super::*;
use hn_win32::timer_clock;
use std::{
    collections::BTreeMap,
    sync::{Mutex, mpsc},
    time::Duration,
};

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
    fn k32_hget_type(h: u64, kind: i32) -> *mut Object;
    fn k32_open_named(kind: i32, name: *const i8, wide: i32) -> u64;
    fn k32_signal(o: *mut Object);
    fn k32_filetime_now() -> u64;
    fn k32_close(h: u64) -> i32;
}
fn locked<T>(f: impl FnOnce() -> T) -> T {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                libc::pthread_mutex_unlock(&raw mut k32_dlk);
            }
        }
    }
    unsafe {
        libc::pthread_mutex_lock(&raw mut k32_dlk);
    }
    let _guard = Guard;
    f()
}
pub(super) fn file_descriptor(h: u64) -> Option<i32> {
    locked(|| unsafe { k32_hget_type(h, 1).as_ref().map(|o| o.fd) })
}
host_fn! {fn OpenEventA[ctx](_access:u32,_inherit:u32,name:*const i8)->u64{
 if name.is_null(){return fail(ctx,87) as u64}
 unsafe{k32_open_named(2,name,0)}
}}
host_fn! {fn GetExitCodeThread[ctx](h:u64,out:*mut u32)->u32{
 if out.is_null(){return fail(ctx,87)}
 let code=if h==u64::MAX-1{Some(259)}else{locked(||unsafe{k32_hget_type(h,5).as_ref().map(|o|o.exit_code as u32)})};
 let Some(code)=code else{return fail(ctx,6)};
 unsafe{out.write_unaligned(code)};1
}}
host_fn! {fn __vcrt_InitializeCriticalSectionEx[ctx](p:u64,spin:u32,_flags:u32)->u32{
 kernel!(ctx,"InitializeCriticalSectionAndSpinCount",&[p,spin as u64]) as u32
}}
host_fn! {fn FreeLibraryAndExitThread[ctx](module:u64,code:u32){
 kernel!(ctx,"FreeLibrary",&[module]);kernel!(ctx,"ExitThread",&[code as u64]);
 loud_stop("FreeLibraryAndExitThread returned from ExitThread")
}}
host_fn! {fn LoadLibraryExW[ctx](name:u64,file:u64,flags:u32)->u64{
 if file!=0||flags&0x62!=0{return fail(ctx,87) as u64}
 kernel!(ctx,"LoadLibraryW",&[name])
}}

#[derive(Clone, Copy)]
struct Arm {
    /// By [`timer_clock`].
    at: Duration,
    period: Duration,
    generation: u64,
}
struct Timer {
    tx: mpsc::Sender<Arm>,
    worker: std::thread::JoinHandle<()>,
    generation: Arc<AtomicU64>,
}
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
static TIMERS: Mutex<BTreeMap<u64, Timer>> = Mutex::new(BTreeMap::new());
fn run_timer(h: u64, rx: mpsc::Receiver<Arm>, current: Arc<AtomicU64>) {
    let mut next = None;
    loop {
        let Some(Arm {
            at,
            period,
            generation,
        }) = next
        else {
            next = rx.recv().ok();
            if next.is_none() {
                return;
            }
            continue;
        };
        match rx.recv_timeout(at.saturating_sub(timer_clock())) {
            Ok(new) => next = Some(new),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            // The game stood still meanwhile, and the timer with it.
            Err(mpsc::RecvTimeoutError::Timeout) if timer_clock() < at => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                locked(|| unsafe {
                    // CloseHandle joins the worker before recycling its event.
                    let o = k32_hget_type(h, 2);
                    if !o.is_null() && generation == current.load(Ordering::Acquire) {
                        (*o).signaled = 1;
                        k32_signal(o)
                    }
                });
                next = if period.is_zero() {
                    None
                } else {
                    let now = timer_clock();
                    Some(Arm {
                        at: if at + period > now {
                            at + period
                        } else {
                            now + period
                        },
                        period,
                        generation,
                    })
                };
            }
        }
    }
}
host_fn! {fn CreateWaitableTimerA[ctx](sa:u64,manual:u32,name:u64)->u64{
 if name!=0 {loud_stop("CreateWaitableTimerA: named timer")}
 let h=kernel!(ctx,"CreateEventA",&[sa,manual as u64,0,0]);
 if h==0{return 0}
 let (tx,rx)=mpsc::channel();
 let generation=Arc::new(AtomicU64::new(0));
 let worker_generation=generation.clone();
 let Ok(worker)=std::thread::Builder::new().name("CE waitable timer".into()).spawn(move||run_timer(h,rx,worker_generation))else{
 unsafe{k32_close(h)};return fail(ctx,8) as u64
 };
 TIMERS.lock().unwrap_or_else(|e|e.into_inner()).insert(h,Timer{tx,worker,generation});h
}}
host_fn! {fn SetWaitableTimer[ctx](h:u64,due:*const i64,period:i32,callback:u64,_arg:u64,resume:u32)->u32{
 if due.is_null()||period<0{return fail(ctx,87)}
 if callback!=0{loud_stop("SetWaitableTimer: APC callback")}
 let due=unsafe{due.read_unaligned()};
 let ticks=if due<0{due.unsigned_abs()}else{(due as u64).saturating_sub(unsafe{k32_filetime_now()})};
 let delay=Duration::new(ticks/10_000_000,(ticks%10_000_000)as u32*100);
 let Some(at)=timer_clock().checked_add(delay)else{return fail(ctx,87)};
 let map=TIMERS.lock().unwrap_or_else(|e|e.into_inner());
 let Some(timer)=map.get(&h)else{return fail(ctx,6)};
 let generation=timer.generation.fetch_add(1,Ordering::AcqRel).wrapping_add(1);
 if kernel!(ctx,"ResetEvent",&[h])==0{return 0}
 if timer.tx.send(Arm{at,period:Duration::from_millis(period as u64),generation}).is_err(){return fail(ctx,6)}
 if resume!=0{kernel!(ctx,"SetLastError",&[50]);}
 1
}}
host_fn! {fn CloseHandle(h:u64)->u32{
 let timer=TIMERS.lock().unwrap_or_else(|e|e.into_inner()).remove(&h);
 if let Some(Timer{tx,worker,..})=timer{
 drop(tx);if worker.join().is_err(){loud_stop("CE waitable timer worker failed")}
 }
 unsafe{k32_close(h) as u32}
}}
pub(super) static KERNEL: &[HostFunction] = host_table! {"kernel32.dll":GetExitCodeThread,OpenEventA,CreateWaitableTimerA,SetWaitableTimer,FreeLibraryAndExitThread,LoadLibraryExW};
pub(super) static CLOSE: &[HostFunction] = host_table! {"kernel32.dll":CloseHandle};
pub(super) static CRT: &[HostFunction] =
    host_table! {"vcruntime140.dll":__vcrt_InitializeCriticalSectionEx};

// The guest sees virtual CPUs. The Mac's cooperative turn runs wherever
// macOS schedules it, just like hn-win32's virtual thread priorities.
static MASKS: Mutex<BTreeMap<u32, u64>> = Mutex::new(BTreeMap::new());
host_fn! {fn SetThreadAffinityMask[ctx](h:u64,mask:u64)->u64{
 let id=if h==u64::MAX-1{kernel!(ctx,"GetCurrentThreadId",&[])as u32}else{
 let tid=locked(||unsafe{
 let o=k32_hget_type(h,5).as_ref()?;
 if o.thread==0||o.signaled!=0{return None}
 Some((o.thread as *const u32).read())
 });
 let Some(id)=tid else{return fail(ctx,6)as u64};
 id
 };
 let all=u64::MAX>>(64-std::thread::available_parallelism().map_or(1,usize::from).min(64));
 if mask==0||mask&!all!=0{return fail(ctx,87)as u64}
 MASKS.lock().unwrap_or_else(|e|e.into_inner()).insert(id,mask).unwrap_or(all)
}}
pub(super) static AFFINITY: &[HostFunction] = host_table! {"kernel32.dll":SetThreadAffinityMask};

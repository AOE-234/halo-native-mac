//! Cooperative suspension at turn boundaries. The scheduler must publish each
//! outgoing thread's registers and consult can_enter before handing it the turn.
//! Never suspend a macOS thread or copy a host register into a game CONTEXT.
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table, loud_stop};
use std::{collections::BTreeMap, sync::Mutex};
#[derive(Clone)]
struct Snapshot {
    depth: u32,
    words: [u64; 17],
    flags: u32,
    mxcsr: u32,
    xmm: [hn_abi::Xmm; 16],
    floating: [u8; 512],
}
static SAVED: Mutex<BTreeMap<u64, Snapshot>> = Mutex::new(BTreeMap::new());
pub fn parked(handle: u64, c: &GuestCtx) {
    let mut map = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    let depth = map.get(&handle).map_or(0, |s| s.depth);
    map.insert(
        handle,
        Snapshot {
            depth,
            words: [
                c.rax, c.rcx, c.rdx, c.rbx, c.rsp, c.rbp, c.rsi, c.rdi, c.r8, c.r9, c.r10, c.r11,
                c.r12, c.r13, c.r14, c.r15, c.rip,
            ],
            flags: c.rflags as u32,
            mxcsr: c.mxcsr,
            xmm: c.xmm,
            floating: c.x87,
        },
    );
}
/// Atomically claim the saved thread for execution, or keep it parked.
pub fn can_enter(handle: u64) -> bool {
    let mut map = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    if map.get(&handle).is_some_and(|s| s.depth != 0) {
        return false;
    }
    map.remove(&handle);
    true
}
pub fn exited(handle: u64) {
    SAVED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&handle);
}
fn adjust(handle: u64, suspend: bool) -> Option<u32> {
    let mut map = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    let s = map.get_mut(&handle)?;
    let previous = s.depth;
    if suspend {
        if previous >= 127 {
            return Some(u32::MAX);
        }
        s.depth += 1;
    } else if previous > 0 {
        s.depth -= 1;
    }
    Some(previous)
}
fn context(handle: u64, buf: &mut [u8]) -> bool {
    let Some(s) = SAVED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&handle)
        .cloned()
    else {
        return false;
    };
    if s.depth == 0 || buf.len() < 1232 {
        return false;
    }
    let flags = u32::from_le_bytes([buf[48], buf[49], buf[50], buf[51]]);
    // AMD64 control, integer, segments and SSE. Debug and extended state are not available.
    if flags & 0x100000 == 0 || flags & 0xffff & !15 != 0 {
        return false;
    }
    for (i, w) in s.words.iter().enumerate() {
        if flags & (if i == 4 || i == 16 { 1 } else { 2 }) != 0 {
            buf[120 + 8 * i..128 + 8 * i].copy_from_slice(&w.to_le_bytes());
        }
    }
    if flags & 1 != 0 {
        buf[56..58].copy_from_slice(&0x33u16.to_le_bytes());
        buf[66..68].copy_from_slice(&0x2bu16.to_le_bytes());
        buf[68..72].copy_from_slice(&s.flags.to_le_bytes());
    }
    if flags & 4 != 0 {
        for (i, n) in [0x2bu16, 0x2b, 0x53, 0x2b].iter().enumerate() {
            buf[58 + i * 2..60 + i * 2].copy_from_slice(&n.to_le_bytes());
        }
    }
    if flags & 8 != 0 {
        buf[256..768].copy_from_slice(&s.floating);
        buf[52..56].copy_from_slice(&s.mxcsr.to_le_bytes());
        buf[280..284].copy_from_slice(&s.mxcsr.to_le_bytes());
        for (i, v) in s.xmm.iter().enumerate() {
            for (j, x) in v.0.iter().enumerate() {
                let p = 416 + i * 16 + j * 8;
                buf[p..p + 8].copy_from_slice(&x.to_le_bytes());
            }
        }
    }
    true
}
host_fn! {fn SuspendThread(handle:u64)->u32{adjust(handle,true).unwrap_or_else(||loud_stop("SuspendThread: no parked CE thread for this handle"))}}
host_fn! {fn GetThreadContext(handle:u64,out:*mut u8)->u32{
 if out.is_null(){return 0}
 // SAFETY: caller supplies the AMD64 CONTEXT output object.
 u32::from(context(handle,unsafe{std::slice::from_raw_parts_mut(out,1232)}))
}}
static RESUME: std::sync::OnceLock<hn_abi::GuestFn> = std::sync::OnceLock::new();
pub(crate) fn resume_with(original: hn_abi::GuestFn) {
    RESUME.get_or_init(|| original);
}
host_fn! {fn ResumeThread[ctx](handle:u64)->u32{
 if let Some(n)=adjust(handle,false).filter(|n|*n>0){return n}
 let original=RESUME.get().unwrap_or_else(||loud_stop("ResumeThread: shared scheduler not installed"));
 unsafe{hn_abi::call_guest(ctx,*original,&[handle]) as u32}
}}
pub static FUNCTIONS: &[HostFunction] =
    host_table! {"kernel32.dll":SuspendThread,GetThreadContext,ResumeThread};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot() {
        let c = GuestCtx {
            rip: 0x1234,
            rax: 49,
            rsp: 28,
            ..Default::default()
        };
        parked(42, &c);
        assert_eq!(adjust(42, true), Some(0));
        assert_eq!(adjust(42, true), Some(1));
        let mut out = [0; 1232];
        out[48..52].copy_from_slice(&0x100003u32.to_le_bytes());
        assert!(context(42, &mut out));
        assert_eq!(out[120], 49);
        assert_eq!(&out[248..250], &[52, 18]);
        assert_eq!(out[152], 28);
        assert_eq!(adjust(42, false), Some(2));
        assert!(!can_enter(42));
        assert_eq!(adjust(42, false), Some(1));
        assert!(can_enter(42));
        assert!(!context(42, &mut out));
    }
}

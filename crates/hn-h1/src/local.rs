//! Slots 41–43 in referee/host/src/callbacks.rs. One local match at a time.
use hn_abi::{HostFunction, host_fn};
use std::{collections::VecDeque, sync::Mutex};
const MACHINE: u64 = 0x434f_5543_4800_0001;
type Queue = VecDeque<(u32, Vec<u8>)>;
static INBOX: Mutex<Queue> = Mutex::new(Queue::new());
pub fn clear() {
    INBOX.lock().unwrap_or_else(|e| e.into_inner()).clear();
}
host_fn! {
 fn submit(_this:u64,peer:u64,data:*const u8,len:u32,channel:u32)->i32{
 if peer!=MACHINE||data.is_null()||!(1..=65536).contains(&len){return -3}
 let mut queue=INBOX.lock().unwrap_or_else(|e|e.into_inner());
 if queue.len()>=256{return -2}
 // SAFETY: supplied by the engine for this call. Never retain a guest pointer.
 let bytes=unsafe{std::slice::from_raw_parts(data,len as usize)};
 queue.push_back((channel,bytes.to_vec()));len as i32
 }
}
host_fn! {
 fn receive(_this:u64,data:*mut u8,cap:u32,peer:*mut u64,channel:u32)->i32{
 if peer.is_null()||data.is_null()||cap==0{return 0}
 let mut queue=INBOX.lock().unwrap_or_else(|e|e.into_inner());
 let Some(index)=queue.iter().position(|p|p.0==channel) else{return 0};
 let Some((_,bytes))=queue.remove(index) else{return 0};
 let n=bytes.len().min(cap as usize);
 // SAFETY: guest supplied two writable outputs. Queue storage is private.
 unsafe{data.copy_from_nonoverlapping(bytes.as_ptr(),n);peer.write_unaligned(MACHINE);}
 n as i32
 }
}
pub const CALLBACKS: [(usize, HostFunction); 3] = [
    (
        41,
        HostFunction {
            dll: "hn-h1",
            name: "submit",
            call: submit,
            finished: true,
        },
    ),
    (
        42,
        HostFunction {
            dll: "hn-h1",
            name: "submit",
            call: submit,
            finished: true,
        },
    ),
    (
        43,
        HostFunction {
            dll: "hn-h1",
            name: "receive",
            call: receive,
            finished: true,
        },
    ),
];
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channels() {
        let _guard = crate::classic_tests::common::alone();
        let mut stack = [0u64; 128];
        let mut c = hn_abi::GuestCtx {
            rsp: stack.as_mut_ptr() as u64 + 1024,
            ..Default::default()
        };
        let data = *b"CE";
        let mut peer = 0u64;
        let mut out = [0u8; 2];
        // SAFETY: our private stack has space for arguments, outputs live through each call.
        unsafe {
            assert_eq!(
                hn_abi::call_guest(&mut c, submit, &[0, 0, data.as_ptr() as u64, 2, 1]) as i32,
                -3
            );
            assert_eq!(
                hn_abi::call_guest(&mut c, submit, &[0, MACHINE, data.as_ptr() as u64, 2, 1]),
                2
            );
            for (ch, n) in [(2, 0), (1, 2)] {
                assert_eq!(
                    hn_abi::call_guest(
                        &mut c,
                        receive,
                        &[0, out.as_mut_ptr() as u64, 2, &raw mut peer as u64, ch]
                    ),
                    n
                );
            }
        }
        assert_eq!(peer, MACHINE);
        assert_eq!(out, data);
    }
}

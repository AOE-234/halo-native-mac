//! CE additions to the common version-70 host. See Halo Couch's callbacks.rs,
//! engine.rs and the post-start message in main.rs.
use crate::launch;
use hn_abi::{HostError, HostFunction, HostResult, ImageLoader, host_fn};
use std::{collections::BTreeMap, sync::Mutex};

#[path = "classic.rs"]
mod classic;
pub use classic::*;

const CE_MESSAGE: bool = true;
const BASE: u64 = crate::IMAGES[0].base;
const SEPARATE_CAMPAIGN: bool = false;
/// FMOD's sound goes on only when somebody asks.
const TICK: fn() = crate::audio::service;
static ROSTERS: Mutex<BTreeMap<u64, Option<i32>>> = Mutex::new(BTreeMap::new());

host_fn! {
    fn roster(this: u64, list: *const u8) {
        if !list.is_null() {
            let n = unsafe { list.add(0x210).cast::<i32>().read_unaligned() };
            if let Some(count) = ROSTERS.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&this) {
                *count = Some(n);
            }
        }
    }
}
// Slot 48 only prefixes paths for Halo 2. CE keeps the original spelling.
host_fn! { fn asset(_this: u64, _kind: i32, _path: *mut u8, _cap: u32) -> u8 { 0 } }

fn roster_count(host: u64) -> Option<i32> {
    ROSTERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&host)
        .copied()
        .flatten()
}

unsafe fn install(
    host: u64,
    table: &mut [u64; 256],
    _: *mut [[u8; 66]; 4],
    _: usize,
    images: &dyn ImageLoader,
) -> HostResult<()> {
    let mut all = ROSTERS.lock().unwrap_or_else(|e| e.into_inner());
    if !all.is_empty() {
        return Err(HostError("a Halo CE match is already attached".into()));
    }
    crate::local::clear();
    for (slot, f) in crate::local::CALLBACKS {
        table[slot] = images.address_of(&f);
    }
    for (slot, name, call) in [
        (30, "roster", roster as hn_abi::GuestFn),
        (48, "asset", asset),
    ] {
        table[slot] = images.address_of(&HostFunction {
            dll: "halo1-host",
            name,
            call,
            finished: true,
        });
    }
    all.insert(host, None);
    Ok(())
}
fn detach(host: u64) {
    ROSTERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&host);
}

//! Game memory and game objects: reading, writing, and calling a method.
use crate::AudioServices;
use hn_abi::{GuestCtx, call_guest, loud_stop};

/// # Safety
/// `at` holds a `T`, and any bits make a valid `T`.
pub unsafe fn read<T: Copy>(at: u64) -> T {
    // SAFETY: the caller's promise.
    unsafe { (at as *const T).read_unaligned() }
}

/// # Safety
/// `at` has room for a `T` that game code may see.
pub unsafe fn write<T: Copy>(at: u64, value: T) {
    // SAFETY: the caller's promise.
    unsafe { (at as *mut T).write_unaligned(value) }
}

/// Calls method `slot` of the game object `object`, whose first word leads to its method table.
///
/// # Safety
/// `ctx` is this thread's, the thread holds the turn, and `object` has such a method with these arguments.
pub unsafe fn method(
    services: &AudioServices,
    ctx: *mut GuestCtx,
    object: u64,
    (slot, name): (u64, &str),
    args: &[u64],
) -> u64 {
    let mut all = [0; 6];
    all[0] = object;
    all[1..=args.len()].copy_from_slice(args);
    // SAFETY: the caller's promise.
    unsafe {
        let target: u64 = read(read::<u64>(object) + 8 * slot);
        match services.images.function_at(target) {
            Some(function) => call_guest(ctx, function, &all[..=args.len()]),
            None => loud_stop(&format!(
                "XAudio2: unknown call target {target:#x} for {name}"
            )),
        }
    }
}

/// Room on the game stack for `bytes` of zeroes while `work` runs. Everything the game is given an address of has to be
/// in game memory, and this is the one place that belongs to the call alone.
///
/// # Safety
/// `ctx` is this thread's and its stack has the room.
pub unsafe fn with_locals<R>(
    ctx: *mut GuestCtx,
    bytes: usize,
    work: impl FnOnce(*mut GuestCtx, u64) -> R,
) -> R {
    // SAFETY: the caller's promise. No reference to `ctx` is alive while `work` runs.
    unsafe {
        let before = (*ctx).rsp;
        let at = (before - bytes as u64) & !15;
        (at as *mut u8).write_bytes(0, bytes);
        (*ctx).rsp = at;
        let result = work(ctx, at);
        (*ctx).rsp = before;
        result
    }
}

//! Fibers as the game sees them. hn-turn owns the stacks, the switch, and the block that is a fiber's handle: its first
//! word is the argument, which is what `GetFiberData` reads through `gs:[20h]`. Here are the fiber-local values, which
//! move with the fiber.
use crate::{
    glue::USUAL_STACK,
    glue::{self, hn_w32_set_caller, k32_exit_thread, k32_fls, set_error},
    setup,
};
use hn_abi::{
    GuestCtx, HostFunction, TurnScheduler, host_fn, host_table, loud_stop,
    services::{FiberId, ThreadStart},
    thread_environment,
};
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

const ALREADY_FIBER: u32 = 1280;
const ALREADY_THREAD: u32 = 1281;
const NOT_ENOUGH_MEMORY: u32 = 8;

struct Fiber {
    /// The game's function. 0 for a thread that became a fiber.
    function: u64,
    /// Its fiber-local values while it does not run.
    slots: Box<[u64; 512]>,
}
static FIBERS: Mutex<BTreeMap<u32, Fiber>> = Mutex::new(BTreeMap::new());

fn fibers() -> MutexGuard<'static, BTreeMap<u32, Fiber>> {
    FIBERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Remembers a new fiber and gives its handle.
fn add(id: FiberId, function: u64) -> u64 {
    let turns = setup().turns;
    let mut fibers = fibers();
    // Some go without a call: a thread that ends takes the fiber it is on with it.
    fibers.retain(|&id, _| turns.fiber_address(FiberId(id)).is_some());
    let slots = Box::new([0; 512]);
    fibers.insert(id.0, Fiber { function, slots });
    match turns.fiber_address(id) {
        Some(handle) => handle,
        None => loud_stop("a new fiber without an address"),
    }
}

fn convert(argument: u64) -> u64 {
    let turns = setup().turns;
    if turns.current_fiber().is_some() {
        set_error(ALREADY_FIBER);
        return 0;
    }
    match turns.convert_thread_to_fiber(argument) {
        Ok(id) => add(id, 0),
        Err(_) => {
            set_error(NOT_ENOUGH_MEMORY);
            0
        }
    }
}
host_fn! { fn ConvertThreadToFiber(argument: u64) -> u64 { convert(argument) } }
host_fn! {
    /// The one flag asks to keep float settings, which hn-turn always does.
    fn ConvertThreadToFiberEx(argument: u64, _flags: u32) -> u64 { convert(argument) }
}
host_fn! {
    fn ConvertFiberToThread() -> u32 {
        let turns = setup().turns;
        let Some(id) = turns.current_fiber() else {
            set_error(ALREADY_THREAD);
            return 0;
        };
        if let Err(e) = turns.convert_fiber_to_thread() {
            loud_stop(&format!("ConvertFiberToThread: {e}"));
        }
        fibers().remove(&id.0);
        1
    }
}

/// Runs on the new fiber when it is first switched to, with the game's argument.
unsafe extern "C-unwind" fn fiber_entry(ctx: *mut GuestCtx) {
    let id = setup().turns.current_fiber();
    let function = id.and_then(|id| fibers().get(&id.0).map(|fiber| fiber.function));
    let Some(function) = function else {
        loud_stop("a fiber that nobody made");
    };
    // SAFETY: called by the scheduler with the turn, on the fiber's own registers and stack.
    unsafe {
        hn_w32_set_caller(ctx);
        glue::call(ctx, function, &[(*ctx).rcx]);
        // As in Windows, the thread ends with a fiber's function.
        k32_exit_thread(0)
    }
}

fn create(stack: u64, function: u64, argument: u64) -> u64 {
    let start = ThreadStart {
        entry: fiber_entry,
        argument,
        stack_size: if stack == 0 { USUAL_STACK } else { stack },
        priority: 0,
        suspended: false,
    };
    match setup().turns.create_fiber(start) {
        Ok(id) => add(id, function),
        Err(_) => {
            set_error(NOT_ENOUGH_MEMORY);
            0
        }
    }
}
host_fn! {
    /// The size is what Windows commits at first. The stack may grow to the usual size.
    fn CreateFiber(commit: u64, function: u64, argument: u64) -> u64 {
        create(commit.max(USUAL_STACK), function, argument)
    }
}
host_fn! {
    fn CreateFiberEx(_commit: u64, reserve: u64, _flags: u32, function: u64, argument: u64) -> u64 {
        create(reserve, function, argument)
    }
}
host_fn! {
    /// The engines unpack their files on a fiber, which goes back to the other one whenever it needs more or its room is
    /// full. That is the only call of it which may come from outside the turn (`hn_turn::outside`). The other fiber needs
    /// the turn, and this one goes out again when it is back.
    fn SwitchToFiber[ctx](fiber: u64) {
        // SAFETY: this fiber's own registers, on the thread that runs it.
        setup().turns.inside(|| unsafe { switch(ctx, fiber) })
    }
}

/// # Safety
/// `ctx` is what the running fiber was called with, and the thread has the turn.
unsafe fn switch(ctx: *mut GuestCtx, fiber: u64) {
    let turns = setup().turns;
    let Some(from) = turns.current_fiber() else {
        loud_stop("SwitchToFiber on a thread that is not a fiber");
    };
    let Some(to) = turns.fiber_at(fiber) else {
        loud_stop(&format!("SwitchToFiber({fiber:#x}): no such fiber"));
    };
    if from == to {
        return;
    }
    let mut all = fibers();
    // SAFETY: this thread's own slots, which nobody else knows.
    let words = unsafe { glue::k32_fls_high() } as usize * 2;
    let slots = unsafe { &mut (&mut *k32_fls())[..words] };
    if let Some(from) = all.get_mut(&from.0) {
        from.slots[..words].copy_from_slice(slots);
    }
    if let Some(to) = all.get(&to.0) {
        slots.copy_from_slice(&to.slots[..words]);
    }
    drop(all);

    turns.switch_to_fiber(to);

    // Here again, perhaps on another thread. Whoever switched has put this fiber's values back.
    // SAFETY: this fiber's own registers.
    unsafe {
        (*ctx).gs_base = thread_environment() as u64;
        hn_w32_set_caller(ctx);
    }
}
host_fn! {
    fn DeleteFiber(fiber: u64) {
        let turns = setup().turns;
        let Some(id) = turns.fiber_at(fiber) else {
            loud_stop(&format!("DeleteFiber({fiber:#x}): no such fiber"));
        };
        if turns.current_fiber() == Some(id) {
            // SAFETY: with the turn. As in Windows, this ends the thread.
            unsafe { k32_exit_thread(1) }
        }
        fibers().remove(&id.0);
        turns.delete_fiber(id);
    }
}

pub static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": ConvertThreadToFiber, ConvertThreadToFiberEx, ConvertFiberToThread, CreateFiber, CreateFiberEx,
        SwitchToFiber, DeleteFiber
};

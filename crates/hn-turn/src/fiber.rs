//! Fibers: several stacks that take turns on one thread. Each has a game stack, registers and a macOS stack of its own,
//! because converted functions keep part of their data on the macOS stack.
//!
//! Whoever switches has the turn and keeps it. Switching also carries over the callee-saved registers and the float
//! rules (`arm64.s`), points the fiber's registers at the thread it now runs on, and tells the Windows thread block.
use crate::{
    os::{INTEL_FLOATS, Locked, Mapping},
    thread::{self, GameStack},
    tsan, turn,
};
use hn_abi::{
    GuestCtx, HostError, HostResult, call_guest, loud_stop, memory::MemoryRange,
    services::ThreadStart, thread_environment,
};
use std::{collections::BTreeMap, ptr::null_mut};

/// What `arm64.s` keeps on a stack that is not running, in 8-byte words, and the places of three of them.
const FRAME: usize = 22;
const X19: usize = 0;
const FLOATS: usize = 18;
const X30: usize = 21;

const NATIVE_STACK: usize = 8 << 20;

pub struct Fiber {
    /// Where the macOS stack stopped. 0 while the fiber runs.
    stopped_at: usize,
    ctx: *mut GuestCtx,
    range: MemoryRange,
    block: u64,
    start: Option<ThreadStart>,
    /// Both `None` for a thread that became a fiber: those stacks are the thread's.
    _game: Option<GameStack>,
    _native: Option<Mapping>,
    /// The block of a thread that has no game stack.
    _own_block: Option<Box<[u64; 8]>>,
    known_as: tsan::Stack,
}
// SAFETY: used only by the thread that has the turn, or that has just made it.
unsafe impl Send for Fiber {}

struct Table {
    last: u32,
    fibers: BTreeMap<u32, Box<Fiber>>,
}
static TABLE: Locked<Table> = Locked::new(Table {
    last: 0,
    fibers: BTreeMap::new(),
});

unsafe extern "C-unwind" {
    fn hn_turn_switch(keep: *mut usize, to: usize);
    fn hn_turn_fiber_start();
}

fn add(fiber: Fiber) -> u32 {
    TABLE.with(|t| {
        t.last += 1;
        t.fibers.insert(t.last, Box::new(fiber));
        t.last
    })
}

/// Takes a fiber out of the table. The caller decides when its stacks go.
pub fn take(id: u32) -> Option<Fiber> {
    TABLE.with(|t| t.fibers.remove(&id)).map(|f| *f)
}

/// `ConvertThreadToFiberEx`.
pub fn convert_thread(argument: u64) -> HostResult<u32> {
    if thread::current_fiber().is_some() {
        return Err(HostError("this thread is a fiber already".into()));
    }
    let own = thread::own_stack();
    let mut own_block = own.is_none().then(|| Box::new([0u64; 8]));
    let (ctx, range, block) = own.unwrap_or_else(|| {
        let nothing = MemoryRange {
            address: 0,
            size: 0,
        };
        let block = own_block.as_mut().map_or(0, |b| b.as_mut_ptr() as u64);
        let range = thread::stack_in_environment().unwrap_or(nothing);
        (null_mut(), range, block)
    });
    // SAFETY: the fiber block of this thread, or the box just made.
    unsafe { (block as *mut u64).write(argument) };
    let id = add(Fiber {
        stopped_at: 0,
        ctx,
        range,
        block,
        start: None,
        _game: None,
        _native: None,
        _own_block: own_block,
        known_as: tsan::Stack::current(),
    });
    thread::set_current_fiber(Some(id));
    thread::tell_environment(range, block);
    Ok(id)
}

/// `ConvertFiberToThread`.
pub fn convert_back() -> HostResult<()> {
    let Some(id) = thread::current_fiber() else {
        return Err(HostError("this thread is not a fiber".into()));
    };
    thread::set_current_fiber(None);
    if let Some(fiber) = take(id) {
        thread::tell_environment(fiber.range, 0);
        if fiber.start.is_some() {
            thread::keep_until_end(fiber); // we are standing on it
        }
    }
    Ok(())
}

/// `CreateFiberEx`.
pub fn create(start: ThreadStart) -> HostResult<u32> {
    let mut game = GameStack::new(start.stack_size)?;
    let native = Mapping::new(NATIVE_STACK, 0, 0)
        .ok_or_else(|| HostError("no memory for a fiber".into()))?;
    let (ctx, range, block) = (&raw mut *game.ctx, game.range(), game.block());
    let stopped_at = native.end() as usize - FRAME * 8;
    let id = add(Fiber {
        stopped_at,
        ctx,
        range,
        block,
        start: Some(start),
        _game: Some(game),
        _native: Some(native),
        _own_block: None,
        known_as: tsan::Stack::new(),
    });
    // SAFETY: the top of a new stack, and the block at the top of a new game stack. All other words are 0 already.
    unsafe {
        (block as *mut u64).write(start.argument);
        let frame = stopped_at as *mut u64;
        frame.add(X19).write(u64::from(id));
        frame.add(FLOATS).write(INTEL_FLOATS);
        frame
            .add(X30)
            .write(hn_turn_fiber_start as *const () as u64);
    }
    Ok(id)
}

/// `SwitchToFiber`.
pub fn switch(to: u32) {
    if !turn::holds_turn() {
        loud_stop("hn-turn: a fiber switch without the turn");
    }
    let Some(from) = thread::current_fiber() else {
        loud_stop("hn-turn: a fiber switch on a thread that is not a fiber");
    };
    if from == to {
        return;
    }
    // Boxes keep their address when the table changes. Nobody else changes either fiber: that takes the turn.
    let places = TABLE.with(|t| {
        let keep = &raw mut t.fibers.get_mut(&from)?.stopped_at;
        let next = t.fibers.get_mut(&to)?;
        let at = std::mem::take(&mut next.stopped_at);
        let known_as: *const tsan::Stack = &next.known_as;
        Some((keep, at, next.ctx, next.range, next.block, known_as))
    });
    let Some((keep, at, ctx, range, block, known_as)) = places else {
        loud_stop(&format!(
            "hn-turn: a switch to fiber {to}, which does not exist"
        ));
    };
    if at == 0 {
        loud_stop(&format!(
            "hn-turn: a switch to fiber {to}, which another thread is running"
        ));
    }
    if !ctx.is_null() {
        // SAFETY: the registers of a fiber that is not running.
        unsafe { (*ctx).gs_base = thread_environment() as u64 };
    }
    thread::tell_environment(range, block);
    thread::set_current_fiber(Some(to));
    // SAFETY: `keep` is this fiber's place and `at` a stack that stopped here or was made by `create`. Nothing about the
    // thread is remembered over the call: the fiber may go on on another one. `known_as` lies in the next fiber's box.
    unsafe {
        (*known_as).switch_to();
        hn_turn_switch(keep, at)
    };
}

/// The bottom of every fiber.
#[unsafe(no_mangle)]
unsafe extern "C-unwind" fn hn_turn_fiber_main(id: u64) -> ! {
    let found = TABLE.with(|t| {
        let fiber = t.fibers.get(&(id as u32))?;
        Some((fiber.ctx, fiber.start?))
    });
    let Some((ctx, start)) = found else {
        loud_stop("hn-turn: a fiber without a beginning");
    };
    // SAFETY: fresh registers and a fresh stack; the thread has the turn; a fiber's function takes one argument.
    unsafe { call_guest(ctx, start.entry, &[start.argument]) };
    // Windows ends the thread when a fiber's function returns.
    thread::exit(0)
}

/// `DeleteFiber`.
pub fn delete(id: u32) {
    if thread::current_fiber() == Some(id) {
        thread::exit(1); // as Windows does
    }
    let running = TABLE.with(|t| t.fibers.get(&id).map(|f| f.stopped_at == 0));
    match running {
        None => loud_stop(&format!(
            "hn-turn: fiber {id} does not exist, so it cannot be deleted"
        )),
        Some(true) => loud_stop(&format!(
            "hn-turn: fiber {id} cannot be deleted, another thread is running it"
        )),
        Some(false) => drop(take(id)),
    }
}

/// The thread whose game stack has this block ends, and with it the fiber it once became.
pub fn forget_own(block: u64) {
    TABLE.with(|t| {
        t.fibers
            .retain(|_, f| f.start.is_some() || f.block != block)
    });
}

/// The address Windows programs know a fiber by: what `CreateFiber` returns. Its first word is the argument.
pub fn address_of(id: u32) -> Option<u64> {
    TABLE.with(|t| t.fibers.get(&id).map(|f| f.block))
}
pub fn at_address(address: u64) -> Option<u32> {
    TABLE.with(|t| {
        t.fibers
            .iter()
            .find(|(_, f)| f.block == address)
            .map(|(id, _)| *id)
    })
}

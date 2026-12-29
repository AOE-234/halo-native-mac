//! Game threads. Each has a macOS thread of its own, a game stack, registers and a Windows thread environment block.
use crate::{
    fiber::Fiber,
    os::{self, Event, Locked, Mapping, SignalStack},
    tsan, turn,
};
use hn_abi::{
    GuestCtx, HostError, HostResult, ImageLoader, call_guest, loud_stop,
    memory::{MemoryRange, THREADS},
    services::ThreadStart,
    set_thread_environment, thread_environment,
};
use libc::c_void;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ptr::{NonNull, null_mut},
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering::Relaxed},
    },
    time::Duration,
};

/// Game stacks go here and up; hn-image's thread blocks are above, in the last 4 GB of `THREADS`. Nothing breaks if the
/// two meet: macOS only gives out memory that is free.
const GAME_STACKS: u64 = THREADS.start + (THREADS.end - THREADS.start) / 2;
/// What Windows gives when a program asks for 0.
const USUAL_STACK: u64 = 1 << 20;
/// Converted functions also use a macOS stack, and more of it than of the game's. Only pages that are touched cost memory.
const NATIVE_STACK: usize = 16 << 20;
/// Kept free at the upper end of every game stack: the block Windows calls the fiber. Its first word is the argument.
const FIBER_BLOCK: u64 = 64;

// Places in Windows' thread environment block.
const STACK_BASE: usize = 0x08;
const STACK_LIMIT: usize = 0x10;
const FIBER_DATA: usize = 0x20;

enum State {
    Suspended(ThreadStart),
    Running,
    Ended(u32),
}
struct Entry {
    priority: Arc<AtomicI32>,
    state: State,
    /// Goes by itself when the thread ends.
    unwanted: bool,
}
struct Table {
    last: u32,
    threads: BTreeMap<u32, Entry>,
}
static TABLE: Locked<Table> = Locked::new(Table {
    last: 0,
    threads: BTreeMap::new(),
});
/// A thread has ended.
static ENDS: Event = Event::new();

impl Table {
    fn add(&mut self, priority: i32, state: State) -> u32 {
        self.last += 1;
        let entry = Entry {
            priority: Arc::new(AtomicI32::new(priority)),
            state,
            unwanted: false,
        };
        self.threads.insert(self.last, entry);
        self.last
    }
}

/// A number for a thread that hn-turn did not start.
pub fn register() -> u32 {
    TABLE.with(|t| t.add(0, State::Running))
}

pub fn shared_priority(id: u32) -> Arc<AtomicI32> {
    TABLE.with(|t| {
        t.threads
            .get(&id)
            .map(|e| Arc::clone(&e.priority))
            .unwrap_or_else(|| Arc::new(AtomicI32::new(0)))
    })
}

pub fn set_priority(id: u32, priority: i32) {
    let known = TABLE.with(|t| {
        t.threads
            .get(&id)
            .map(|e| e.priority.store(priority, Relaxed))
    });
    if known.is_none() {
        loud_stop(&format!(
            "hn-turn: priority for thread {id}, which does not exist"
        ));
    }
    turn::new_priority(id, priority);
}

pub fn priority(id: u32) -> i32 {
    let known = TABLE.with(|t| t.threads.get(&id).map(|e| e.priority.load(Relaxed)));
    known.unwrap_or_else(|| {
        loud_stop(&format!(
            "hn-turn: priority of thread {id}, which does not exist"
        ))
    })
}

pub fn ended(id: u32, code: u32) {
    TABLE.with(|t| match t.threads.get_mut(&id) {
        Some(e) if e.unwanted => drop(t.threads.remove(&id)),
        Some(e) => e.state = State::Ended(code),
        None => {}
    });
    ENDS.happened();
}

/// Forgets a thread that has ended, when the game closes its last handle. False if it has not ended.
pub fn forget(id: u32) -> bool {
    TABLE.with(|t| {
        let over = matches!(t.threads.get(&id), Some(e) if matches!(e.state, State::Ended(_)));
        over && t.threads.remove(&id).is_some()
    })
}

/// Forgets a thread now or, if it still runs, when it ends. One that was never resumed stays.
pub fn forget_when_over(id: u32) {
    TABLE.with(|t| {
        let Some(e) = t.threads.get_mut(&id) else {
            return;
        };
        if matches!(e.state, State::Ended(_)) {
            t.threads.remove(&id);
        } else {
            e.unwanted = true;
        }
    });
}

/// A game stack, with registers that are ready to run on it.
pub struct GameStack {
    pub ctx: Box<GuestCtx>,
    memory: Mapping,
}
impl GameStack {
    pub fn new(size: u64) -> HostResult<Self> {
        let size = if size == 0 { USUAL_STACK } else { size };
        #[cfg(feature = "trial")]
        let anywhere = crate::trial::STACKS_ANYWHERE.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(feature = "trial"))]
        let anywhere = cfg!(hn_tsan);
        let near = if anywhere { 0 } else { GAME_STACKS };
        let memory = usize::try_from(size)
            .ok()
            .and_then(|size| Mapping::new(size, near as usize, THREADS.end as usize))
            .ok_or_else(|| HostError(format!("no memory for a game stack of {size} bytes")))?;
        let mut stack = Self {
            ctx: Box::default(),
            memory,
        };
        stack.ctx.rsp = stack.block();
        Ok(stack)
    }
    pub fn range(&self) -> MemoryRange {
        MemoryRange {
            address: self.memory.start() as u64,
            size: self.memory.size() as u64 - FIBER_BLOCK,
        }
    }
    /// Address of the fiber block.
    pub fn block(&self) -> u64 {
        self.memory.end() as u64 - FIBER_BLOCK
    }
}

/// Everything a running game thread owns. It lives at the bottom of the thread's own macOS stack.
struct Running {
    stack: GameStack,
    environment: Option<NonNull<u8>>,
    /// Address of the stack position that ends the thread. See [`exit`].
    way_out: usize,
    code: u32,
    /// Fibers whose stacks may still be in use until the thread is back on its own.
    leftover: Vec<Fiber>,
    /// The thread's own stack, for ThreadSanitizer.
    own: tsan::Stack,
}
// SAFETY: made by the thread that starts another, then used by that one only.
unsafe impl Send for Running {}

struct Birth {
    id: u32,
    start: ThreadStart,
    images: Option<&'static dyn ImageLoader>,
    running: Running,
}

thread_local! {
    static RUNNING: Cell<*mut Running> = const { Cell::new(null_mut()) };
    /// The fiber this thread is now, or none.
    static FIBER: RefCell<Option<u32>> = const { RefCell::new(None) };
}

pub fn spawn(start: ThreadStart, images: Option<&'static dyn ImageLoader>) -> HostResult<u32> {
    if start.suspended {
        return Ok(TABLE.with(|t| t.add(start.priority, State::Suspended(start))));
    }
    let id = TABLE.with(|t| t.add(start.priority, State::Running));
    launch(id, start, images).inspect_err(|_| {
        TABLE.with(|t| t.threads.remove(&id));
    })?;
    Ok(id)
}

/// Starts a thread that was made suspended. One that is running already is left alone.
pub fn resume(id: u32, images: Option<&'static dyn ImageLoader>) -> HostResult<()> {
    let start = TABLE.with(|t| {
        let entry = t.threads.get_mut(&id)?;
        Some(match entry.state {
            State::Suspended(start) => {
                entry.state = State::Running;
                Some(start)
            }
            _ => None,
        })
    });
    match start {
        None => Err(HostError(format!("no thread {id}"))),
        Some(None) => Ok(()),
        Some(Some(start)) => launch(id, start, images).inspect_err(|_| {
            TABLE.with(|t| {
                if let Some(e) = t.threads.get_mut(&id) {
                    e.state = State::Suspended(start);
                }
            });
        }),
    }
}

fn launch(id: u32, start: ThreadStart, images: Option<&'static dyn ImageLoader>) -> HostResult<()> {
    let mut stack = GameStack::new(start.stack_size)?;
    let environment = images
        .map(|i| i.create_thread_environment(stack.range()))
        .transpose()?;
    stack.ctx.gs_base = environment.map_or(0, |e| e.as_ptr() as u64);
    let birth = Box::into_raw(Box::new(Birth {
        id,
        start,
        images,
        running: Running {
            stack,
            environment,
            way_out: 0,
            code: 0,
            leftover: Vec::new(),
            own: tsan::Stack::none(),
        },
    }));
    os::start_thread(NATIVE_STACK, hn_turn_thread_main, birth.cast()).map_err(|code| {
        // SAFETY: made above, and no thread got it.
        let birth = unsafe { Box::from_raw(birth) };
        if let (Some(images), Some(block)) = (images, birth.running.environment) {
            // SAFETY: made above, and its thread never ran.
            unsafe { images.free_thread_environment(block) };
        }
        HostError(format!("macOS would not start a thread: error {code}"))
    })
}

unsafe extern "C-unwind" {
    fn hn_turn_run(
        keep: *mut usize,
        f: unsafe extern "C-unwind" fn(*mut c_void) -> !,
        a: *mut c_void,
    );
    fn hn_turn_end(to: usize) -> !;
}

/// The first function of every game thread.
pub extern "C" fn hn_turn_thread_main(birth: *mut c_void) -> *mut c_void {
    // SAFETY: from `launch`, for this thread alone.
    let mut birth = unsafe { Box::from_raw(birth.cast::<Birth>()) };
    let signals = SignalStack::install();
    turn::begin(birth.id);
    birth.running.own = tsan::Stack::current();
    RUNNING.set(&raw mut birth.running);
    // SAFETY: the block belongs to this thread until it is freed below, and null is set first.
    unsafe {
        set_thread_environment(
            birth
                .running
                .environment
                .map_or(null_mut(), NonNull::as_ptr),
        )
    };
    turn::enter_after(turn::TURN);
    tell_environment(birth.running.stack.range(), 0);

    let keep = &raw mut birth.running.way_out;
    // SAFETY: `game` never returns. It ends through `exit`, which comes back here, on this thread's own stack.
    unsafe { hn_turn_run(keep, game, (&raw mut *birth).cast()) };

    // The thread is over and still has the turn. Nothing of the game runs on it any more.
    let Birth {
        id,
        images,
        running,
        ..
    } = *birth;
    RUNNING.set(null_mut());
    FIBER.take();
    // SAFETY: null is always allowed.
    unsafe { set_thread_environment(null_mut()) };
    if let (Some(images), Some(block)) = (images, running.environment) {
        // SAFETY: made in `launch` by this loader. The thread runs no more game code.
        unsafe { images.free_thread_environment(block) };
    }
    crate::fiber::forget_own(running.stack.block());
    drop((running.stack, running.leftover));
    turn::leave();
    turn::forget_me();
    drop(signals);
    ended(id, running.code);
    null_mut()
}

/// Runs the game's function on the new thread. Never returns, so that it does not matter on which macOS thread its fiber
/// ends up.
unsafe extern "C-unwind" fn game(birth: *mut c_void) -> ! {
    let birth = birth.cast::<Birth>();
    // SAFETY: `birth` lives in the frame below this one. No reference to it is kept while the game runs.
    let (ctx, start) = unsafe { (&raw mut *(*birth).running.stack.ctx, (*birth).start) };
    // SAFETY: fresh registers and a fresh stack; the thread has the turn; a thread's function takes one argument.
    let code = unsafe { call_guest(ctx, start.entry, &[start.argument]) };
    exit(code as u32)
}

/// Ends the current game thread at once: `ExitThread`, and what a thread or fiber does when its function returns. As in
/// Windows, functions that are still open are not finished, and their clean-up does not run.
pub fn exit(code: u32) -> ! {
    let running = RUNNING.get();
    if running.is_null() {
        loud_stop("hn-turn: a thread that hn-turn did not start cannot be ended");
    }
    if !turn::holds_turn() {
        turn::enter_after(turn::TURN);
    }
    // The fiber we stand on, if it is not the thread's own stack, goes when we have left it.
    let fiber = FIBER.take().and_then(crate::fiber::take);
    // SAFETY: set by `hn_turn_thread_main` of this thread, whose frame is still there: only this function ends it.
    unsafe {
        (*running).code = code;
        (*running).leftover.extend(fiber);
        (*running).own.switch_to();
        hn_turn_end((*running).way_out)
    }
}

/// Keeps a fiber's stacks until the thread ends.
pub fn keep_until_end(fiber: Fiber) {
    let running = RUNNING.get();
    if running.is_null() {
        loud_stop("hn-turn: a thread that hn-turn did not start cannot stay on a fiber's stack");
    }
    // SAFETY: as in `exit`.
    unsafe { (*running).leftover.push(fiber) };
}

/// Tells the Windows thread environment block, if there is one, which stack and which fiber the thread is on.
pub fn tell_environment(stack: MemoryRange, fiber_block: u64) {
    let block = thread_environment();
    if block.is_null() {
        return;
    }
    // SAFETY: whoever set the block promised Windows' layout, and we are on its thread, with the turn.
    unsafe {
        let word = |at| block.add(at).cast::<u64>();
        word(STACK_BASE).write(stack.address + stack.size);
        word(STACK_LIMIT).write(stack.address);
        word(FIBER_DATA).write(fiber_block);
    }
}

/// The stack that the Windows thread environment block names, if there is a block.
pub fn stack_in_environment() -> Option<MemoryRange> {
    let block = NonNull::new(thread_environment())?;
    // SAFETY: as in `tell_environment`.
    let (end, address) = unsafe {
        let word = |at| block.add(at).cast::<u64>().read();
        (word(STACK_BASE), word(STACK_LIMIT))
    };
    Some(MemoryRange {
        address,
        size: end.saturating_sub(address),
    })
}

pub fn current_fiber() -> Option<u32> {
    FIBER.with_borrow(|f| *f)
}
pub fn set_current_fiber(id: Option<u32>) {
    FIBER.set(id);
}

/// The registers and the game stack this thread started with, if hn-turn started it.
pub fn own_stack() -> Option<(*mut GuestCtx, MemoryRange, u64)> {
    // SAFETY: as in `exit`; the reference ends with this function.
    let running = unsafe { RUNNING.get().as_mut() }?;
    let (range, block) = (running.stack.range(), running.stack.block());
    Some((&raw mut *running.stack.ctx, range, block))
}

pub fn join(id: u32, limit: Option<Duration>) -> Option<u32> {
    let end =
        limit.map(|l| os::now().saturating_add(u64::try_from(l.as_nanos()).unwrap_or(u64::MAX)));
    loop {
        let seen = ENDS.seen();
        let code = TABLE.with(|t| {
            let entry = t.threads.get(&id)?;
            Some(match entry.state {
                State::Ended(code) => Some(code),
                _ => None,
            })
        });
        let Some(code) = code else {
            loud_stop(&format!(
                "hn-turn: waiting for thread {id}, which does not exist"
            ));
        };
        let left = end.map(|e| e.saturating_sub(os::now()));
        if code.is_some() || left == Some(0) {
            return code;
        }
        ENDS.wait(seen, left);
    }
}

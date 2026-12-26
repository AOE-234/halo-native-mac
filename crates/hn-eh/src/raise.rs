//! One exception from throw to catch (docs/plan.md, 1.2).
//!
//! 1. **Search.** Walk the open functions and read their tables. `__except` filters run now, before anything is undone, as
//!    in Windows. Nobody catches: exit code 70.
//! 2. **Test walk.** The macOS stack must lead from here to the function that catches. If not: exit code 70.
//! 3. **One native throw.** Every open function on the way stops it, leaves the native catch at once and calls
//!    [`hn_eh_land`], which runs its clean-up code and throws on, or lets it go on.
//!
//! The game's own stack is not given back before the catch code is over, because the thrown object lies there: whatever
//! runs in between starts below [`Flight::low`].
use crate::{
    frame::{CXX, Frame, SEH, open_functions, read, set_newest, write},
    jump::Buffer,
    tables::{Delivery, Object, States, scopes},
    unwind::{CONTEXT_SIZE, capture},
    vectored,
};
use hn_abi::{EXIT_STD_TERMINATE, GuestCtx, hooks::call_guest_at, host_fn, loud_stop, stop};
use hn_image::describe;
use std::{
    ffi::{c_int, c_void},
    ptr::null_mut,
};

pub const CXX_EXCEPTION: u32 = 0xE06D_7363;
const CXX_MAGIC: u64 = 0x1993_0520;
const LONGJUMP: u32 = 0x8000_0026;
const NONCONTINUABLE: u32 = 1;
const RECORD_SIZE: u64 = 152;

/// Values of [`Frame::cleaning`].
const CLEAN_UP: u32 = 1;
const FILTER: u32 = 2;

/// Where an exception ends.
enum Goal {
    Open,
    /// `catch`: its code, the state its `try` begins with, and the state outside that `try`.
    Catch {
        code: u64,
        low: i32,
        outer: i32,
    },
    /// `__except`: number of the line in the table, and where the function goes on.
    Except {
        scope: usize,
        onward: u64,
    },
    Jump {
        buffer: Box<Buffer>,
        value: u64,
    },
}

/// One exception, or one `longjmp`, on its way.
pub struct Flight {
    code: u32,
    flags: u32,
    /// Return address of the call that raised it.
    address: u64,
    parameters: Vec<u64>,
    /// The game's stack is free below this address.
    low: u64,
    target: *mut Frame,
    goal: Goal,
}

unsafe extern "C" {
    fn hn_eh_native_walk(native: *mut c_void) -> c_int;
    fn hn_eh_native_net(stop: extern "C" fn());
}
#[allow(improper_ctypes)] // C++ only carries the address
unsafe extern "C-unwind" {
    fn hn_eh_native_throw(flight: *mut Flight) -> !;
}

extern "C" fn terminated() {
    stop(EXIT_STD_TERMINATE, "std::terminate")
}
/// Once at the start of the program: a mistake with a native exception ends with exit code 73, not with an abort.
pub fn install_net() {
    // SAFETY: only stores the function.
    unsafe { hn_eh_native_net(terminated) };
}

impl Flight {
    pub fn cxx(object: Object, address: u64) -> Self {
        let parameters = vec![CXX_MAGIC, object.at, object.info, object.base];
        Self::new(CXX_EXCEPTION, NONCONTINUABLE, address, parameters)
    }
    pub fn new(code: u32, flags: u32, address: u64, parameters: Vec<u64>) -> Self {
        Self {
            code,
            flags,
            address,
            parameters,
            low: 0,
            target: null_mut(),
            goal: Goal::Open,
        }
    }
    pub fn jump(target: *mut Frame, buffer: Buffer, value: u64, address: u64) -> Self {
        Self {
            target,
            goal: Goal::Jump {
                buffer: Box::new(buffer),
                value,
            },
            ..Self::new(LONGJUMP, 0, address, Vec::new())
        }
    }
    /// The game's stack is free below this address.
    pub fn free_below(&mut self, from: u64) {
        self.low = from & !15;
    }
    /// The thrown object, if this is a C++ exception.
    fn object(&self) -> Option<Object> {
        match self.parameters[..] {
            [_, at, info, base] if self.code == CXX_EXCEPTION => Some(Object { at, info, base }),
            _ => None,
        }
    }
    fn describe(&self) -> String {
        let what = match self.object() {
            Some(object) if object.info != 0 => {
                format!("a C++ exception of type {}", object.type_name())
            }
            _ if self.code == LONGJUMP => "a longjmp".into(),
            _ => format!("exception {:#x}", self.code),
        };
        format!("{what} from {}", describe(self.address))
    }
    /// Writes `EXCEPTION_RECORD`, `CONTEXT` and `EXCEPTION_POINTERS` below `from` on the game's stack, for filters.
    unsafe fn put_record(&mut self, ctx: *const GuestCtx, from: u64) -> u64 {
        let context = (from & !15) - CONTEXT_SIZE;
        let record = (context - RECORD_SIZE) & !15;
        let pointers = record - 16;
        // SAFETY: free game stack of the running fiber.
        unsafe {
            (record as *mut u8).write_bytes(0, RECORD_SIZE as usize);
            write(record, self.code);
            write(record + 4, self.flags);
            write(record + 16, self.address);
            write(record + 24, self.parameters.len() as u32);
            for (k, &p) in self.parameters.iter().enumerate() {
                write(record + 32 + 8 * k as u64, p);
            }
            capture(ctx, context);
            write(pointers, record);
            write(pointers + 8, context);
        }
        self.low = pointers;
        pointers
    }
}

/// Runs a piece of the function `frame` belongs to: catch code, clean-up code or a filter.
unsafe fn run(ctx: *mut GuestCtx, low: u64, code: u64, arguments: &[u64]) -> u64 {
    // SAFETY: the game's stack is free below `low`, and the code takes these arguments.
    unsafe {
        (*ctx).rsp = low;
        call_guest_at(ctx, code, arguments)
    }
}

/// The state a C++ function is in, and the `try` block whose catch code it is, if it is one.
fn state_of(frame: &Frame, states: &States) -> (i32, Option<crate::tables::Try>) {
    let state = if frame.caught.is_null() {
        states.at(frame.place())
    } else {
        frame.outer
    };
    let function = frame.function();
    let own = (function.funclet != 0).then(|| states.caught_by(function));
    (state, own.flatten())
}

/// `throw;`: the exception that is being handled.
unsafe fn thrown_again(ctx: *const GuestCtx, flight: &mut Flight) {
    // SAFETY: the running fiber's registers. A caught flight lives until its catch code ends.
    let caught = unsafe {
        open_functions(ctx)
            .map(|f| (*f).caught)
            .find(|c| !c.is_null())
    };
    let Some(caught) = caught else {
        loud_stop(&format!(
            "`throw;` at {}, but nothing is caught (std::terminate)",
            describe(flight.address)
        ));
    };
    // SAFETY: as above.
    let caught = unsafe { &*caught };
    (flight.code, flight.flags) = (caught.code, caught.flags);
    flight.parameters.clone_from(&caught.parameters);
}

/// Raises an exception. `from`: the game's stack is free below it. Comes back only when a filter or a vectored handler says
/// that the program goes on where it was.
///
/// # Safety
/// Called by game code on the running fiber, with the turn.
pub unsafe fn raise(ctx: *mut GuestCtx, mut flight: Flight, from: u64) {
    // SAFETY: the caller's promise.
    unsafe {
        if flight.object().is_some_and(|o| o.info == 0) {
            thrown_again(ctx, &mut flight);
        }
        let rsp = (*ctx).rsp;
        let pointers = flight.put_record(ctx, from);
        let goes_on = vectored::ask(|handler| {
            run(ctx, pointers, handler, &[pointers]) as i32 == -1
        }) || { search(ctx, &mut flight, pointers) };
        if goes_on {
            if flight.flags & NONCONTINUABLE != 0 {
                loud_stop(&format!(
                    "a filter wants to go on after {}, which cannot be",
                    flight.describe()
                ));
            }
            (*ctx).rsp = rsp;
            return;
        }
        throw(flight)
    }
}

/// Steps 2 and 3. The flight knows its target.
pub unsafe fn throw(flight: Flight) -> ! {
    // SAFETY: the target is an open function.
    let frames = unsafe { hn_eh_native_walk((*flight.target).native) };
    if frames <= 0 {
        loud_stop(&format!(
            "{}: the macOS stack ends after {} frames, before the function that catches",
            flight.describe(),
            -frames
        ));
    }
    // SAFETY: the walk just now went all the way, and the target catches it.
    unsafe { hn_eh_native_throw(Box::into_raw(Box::new(flight))) }
}

/// Finds who catches it. True: the program goes on where it was.
unsafe fn search(ctx: *mut GuestCtx, flight: &mut Flight, pointers: u64) -> bool {
    // SAFETY: the caller's promise.
    for at in unsafe { open_functions(ctx) } {
        // SAFETY: as above. No reference is alive while game code runs.
        let (function, busy, frame) = unsafe { ((*at).function(), (*at).cleaning, (*at).frame) };
        refuse_busy(busy, flight);
        match function.kind {
            CXX => {
                let states = States::of(function);
                // SAFETY: as above.
                let (state, own) = state_of(unsafe { &*at }, &states);
                let object = flight.object();
                // Clean-up code has no `try` of its own; the function it belongs to comes next and is busy.
                if function.funclet != 0 && own.is_none() || object.is_none() && states.cxx_only() {
                    continue;
                }
                let inside = |low: i32| own.is_none_or(|own| low > own.high);
                for block in states
                    .tries()
                    .filter(|t| (t.low..=t.high).contains(&state) && inside(t.low))
                {
                    for handler in states.handlers(block) {
                        let delivery = match &object {
                            Some(object) => handler.takes(object, frame),
                            None => handler.takes_anything().then_some(Delivery::Nothing),
                        };
                        let Some(delivery) = delivery else { continue };
                        // SAFETY: the frame of an open function, and the copy constructor of the caught type.
                        unsafe { deliver(ctx, flight.low, delivery) };
                        flight.target = at;
                        let outer = states.out_of(block.low).0;
                        flight.goal = Goal::Catch {
                            code: handler.code,
                            low: block.low,
                            outer,
                        };
                        return false;
                    }
                }
                if states.throws_nothing() {
                    loud_stop(&format!(
                        "{} would leave a function that throws nothing, at {} (std::terminate)",
                        flight.describe(),
                        describe(function.base + u64::from(function.start))
                    ));
                }
            }
            SEH => {
                // SAFETY: as above.
                let place = unsafe { (*at).place() };
                for (scope, s) in scopes(function).enumerate() {
                    let Some(onward) = s.onward.filter(|_| (s.begin..s.end).contains(&place))
                    else {
                        continue;
                    };
                    let verdict = s.code.map_or(1, |filter| {
                        // SAFETY: a filter takes the pointers and the frame.
                        unsafe {
                            (*at).cleaning = FILTER;
                            let verdict = run(ctx, flight.low, filter, &[pointers, frame]) as i32;
                            (*at).cleaning = 0;
                            verdict
                        }
                    });
                    if verdict < 0 {
                        return true;
                    }
                    if verdict > 0 {
                        flight.target = at;
                        flight.goal = Goal::Except { scope, onward };
                        return false;
                    }
                }
            }
            _ => {}
        }
    }
    loud_stop(&format!("nobody catches {}", flight.describe()))
}

pub fn refuse_busy(busy: u32, flight: &Flight) {
    if busy != 0 {
        let what = if busy == FILTER {
            "a filter"
        } else {
            "clean-up code"
        };
        loud_stop(&format!(
            "{} would leave {what} (std::terminate)",
            flight.describe()
        ));
    }
}

unsafe fn deliver(ctx: *mut GuestCtx, low: u64, delivery: Delivery) {
    // SAFETY: the caller's promise.
    unsafe {
        match delivery {
            Delivery::Nothing => {}
            Delivery::Pointer { to, value } => write(to, value),
            Delivery::Bytes { to, from, size } => {
                std::ptr::copy(from as *const u8, to as *mut u8, size as usize);
            }
            Delivery::Copy {
                to,
                from,
                constructor,
                whole,
            } => {
                run(
                    ctx,
                    low,
                    constructor,
                    &[to, from, 1][..if whole { 3 } else { 2 }],
                );
            }
        }
    }
}

/// The catch code of `caught` is over, or `next` leaves it. Destroys the object, unless somebody still has it.
unsafe fn let_go(ctx: *mut GuestCtx, caught: *mut Flight, next: Option<&Flight>, low: u64) {
    // SAFETY: made by `throw`, and the function that caught it has just given it up.
    let caught = unsafe { Box::from_raw(caught) };
    let Some(object) = caught.object() else {
        return;
    };
    // SAFETY: the running fiber's registers.
    let held = unsafe {
        open_functions(ctx)
            .any(|f| !(*f).caught.is_null() && (*(*f).caught).object() == Some(object))
    };
    if held || next.is_some_and(|n| n.object() == Some(object)) {
        return;
    }
    if let Some(destructor) = object.destructor() {
        // SAFETY: the object's own destructor, for the one time.
        unsafe { run(ctx, low, destructor, &[object.at]) };
    }
}

host_fn! {
    /// See `include/hn_eh.h`.
    native pub fn hn_eh_land(at: *mut Frame, ctx: *mut GuestCtx, flight: *mut Flight) {
        // SAFETY: from the converted function that `at` belongs to, with the flight it has just stopped.
        unsafe {
            set_newest(ctx, at);
            let low = (*flight).low;
            let here = (*flight).target == at;
            (*at).cleaning = CLEAN_UP;
            let caught = std::mem::replace(&mut (*at).caught, null_mut());
            let place = (*at).place();
            if !caught.is_null() {
                let_go(ctx, caught, Some(&*flight), low);
            }
            clean_up(at, ctx, &*flight, here, (!caught.is_null()).then_some((*at).outer), place);
            (*at).cleaning = 0;
            if !here {
                set_newest(ctx, (*at).prev);
                hn_eh_native_throw(flight)
            }
            (*at).resume = 0;
            if let Goal::Catch { outer, .. } = (*flight).goal {
                (*at).outer = outer;
                (*at).caught = flight;
                return;
            }
            let flight = Box::from_raw(flight);
            (*ctx).rsp = (*at).rsp;
            match flight.goal {
                Goal::Except { onward, .. } => {
                    (*at).resume = onward;
                    (*ctx).rax = u64::from(flight.code);
                }
                Goal::Jump { buffer, value } => {
                    (*at).resume = buffer.restore(ctx);
                    (*ctx).rax = value;
                }
                Goal::Catch { .. } | Goal::Open => loud_stop("exceptions: a flight without a goal"),
            }
        }
    }
}

/// Runs the clean-up code of one function, as far out as this flight takes it. `outer`: it was in its catch code, and this is
/// the state outside.
unsafe fn clean_up(
    at: *mut Frame,
    ctx: *mut GuestCtx,
    flight: &Flight,
    here: bool,
    outer: Option<i32>,
    place: u64,
) {
    // SAFETY: the caller's promise. No reference is alive while game code runs.
    let (function, frame) = unsafe { ((*at).function(), (*at).frame) };
    let jump_to = match &flight.goal {
        // A buffer without a frame asks for a plain jump.
        Goal::Jump { buffer, .. } if !buffer.cleans_up() => return,
        Goal::Jump { buffer, .. } if here => Some(buffer.place()),
        _ => None,
    };
    match function.kind {
        CXX => {
            let states = States::of(function);
            if flight.code != CXX_EXCEPTION && flight.code != LONGJUMP && states.cxx_only() && !here
            {
                return;
            }
            let own = (function.funclet != 0)
                .then(|| states.caught_by(function))
                .flatten();
            let end = match (&flight.goal, jump_to) {
                (_, Some(to)) => states.at(to),
                (Goal::Catch { low, .. }, _) if here => *low,
                _ => own.map_or(-1, |own| own.high),
            };
            let mut state = outer.unwrap_or_else(|| states.at(place));
            while state > end {
                let (to, code) = states.out_of(state);
                state = to;
                if let Some(code) = code {
                    // SAFETY: clean-up code takes the frame as its second argument.
                    unsafe { run(ctx, flight.low, code, &[frame, frame]) };
                }
            }
        }
        SEH => {
            for (k, s) in scopes(function).enumerate() {
                if matches!(flight.goal, Goal::Except { scope, .. } if here && scope == k) {
                    break;
                }
                let stays = jump_to.is_some_and(|to| (s.begin..s.end).contains(&to));
                if let (None, Some(code), false) = (s.onward, s.code, stays)
                    && (s.begin..s.end).contains(&place)
                {
                    // SAFETY: __finally code takes "it did not end by itself" and the frame.
                    unsafe { run(ctx, flight.low, code, &[1, frame]) };
                }
            }
        }
        _ => {}
    }
}

host_fn! {
    /// See `include/hn_eh.h`.
    native pub fn hn_eh_catch(at: *mut Frame, ctx: *mut GuestCtx) {
        // SAFETY: `hn_eh_land` has just put a flight there.
        unsafe {
            let flight = (*at).caught;
            let Goal::Catch { code, .. } = (*flight).goal else {
                loud_stop("exceptions: catch code without a catch")
            };
            let (low, frame) = ((*flight).low, (*at).frame);
            let onward = run(ctx, low, code, &[frame, frame]);
            (*at).caught = null_mut();
            (*at).cleaning = CLEAN_UP;
            let_go(ctx, flight, None, low);
            (*at).cleaning = 0;
            (*at).resume = onward;
            (*ctx).rsp = (*at).rsp;
        }
    }
}

host_fn! {
    /// See `include/hn_eh.h`.
    native pub fn hn_eh_lost(at: *const Frame) {
        // SAFETY: from the converted function that `at` belongs to.
        let (function, to) = unsafe { ((*at).function(), (*at).resume) };
        let from = describe(function.base + u64::from(function.start));
        loud_stop(&format!("the function at {from} cannot go on at {}", describe(to)))
    }
}

/// True while clean-up code of an exception runs: `std::uncaught_exception`.
pub fn is_cleaning(ctx: *const GuestCtx) -> bool {
    // SAFETY: the running fiber's registers.
    unsafe { open_functions(ctx).any(|f| (*f).cleaning == CLEAN_UP) }
}

/// What a host function's caller pushed.
pub fn return_address(ctx: *const GuestCtx) -> u64 {
    // SAFETY: a host function starts with the return address at `[rsp]`.
    unsafe { read((*ctx).rsp) }
}

#[test]
#[inline(never)]
fn walk_requires_the_exact_native_frame() {
    let frame: usize;
    // The walk only inspects unwind information and never throws.
    unsafe {
        std::arch::asm!("mov {}, x29",out(reg)frame,options(nostack,nomem,preserves_flags));
        assert!(hn_eh_native_walk(frame as *mut c_void) > 0);
        assert!(hn_eh_native_walk((frame - 1) as *mut c_void) < 0);
    }
}

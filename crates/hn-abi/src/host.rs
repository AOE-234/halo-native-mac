//! Functions that game code can call, and calls back into game code.
//!
//! **One rule for both sides.** A [`GuestFn`] starts as an Intel function does: `[rsp]` holds the return address, the
//! first four arguments are in rcx, rdx, r8 and r9 (or xmm0 to xmm3), the others are at `[rsp+0x28]` and up. It ends as
//! after `ret`: the result is in rax or xmm0 and rsp is 8 higher. Converted functions and host functions both keep this
//! rule, so whoever calls through an address needs to know nothing about what is there.
use crate::{GuestCtx, Xmm, loud_stop, memory::HOST_RETURN};

/// Any function that game code can call, converted or ours. "C-unwind", because a game exception may pass through it.
pub type GuestFn = unsafe extern "C-unwind" fn(ctx: *mut GuestCtx);

/// One entry of the host-function table. `finished` is false for a function that only stops by name.
#[derive(Clone, Copy, Debug)]
pub struct HostFunction {
    pub dll: &'static str,
    pub name: &'static str,
    pub call: GuestFn,
    pub finished: bool,
}

/// A type that can be an argument of a Windows function.
pub trait GuestArg: Sized {
    const FLOAT: bool = false;
    /// From the 64 bits of its register or stack place. Unused upper bits may hold anything.
    fn from_bits(bits: u64) -> Self;
}

/// A type that can be the result of a Windows function.
pub trait GuestRet {
    fn store(self, ctx: &mut GuestCtx);
}

macro_rules! whole_numbers {
    ($($t:ty as $u:ty),*) => {$(
        impl GuestArg for $t {
            fn from_bits(bits: u64) -> Self {
                bits as $t
            }
        }
        impl GuestRet for $t {
            fn store(self, ctx: &mut GuestCtx) {
                ctx.rax = u64::from(self as $u);
            }
        }
    )*};
}
whole_numbers!(
    u8 as u8, i8 as u8, u16 as u16, i16 as u16, u32 as u32, i32 as u32, u64 as u64, i64 as u64
);

impl GuestArg for usize {
    fn from_bits(bits: u64) -> Self {
        bits as usize
    }
}
impl GuestRet for usize {
    fn store(self, ctx: &mut GuestCtx) {
        ctx.rax = self as u64;
    }
}
impl<T> GuestArg for *const T {
    fn from_bits(bits: u64) -> Self {
        bits as *const T
    }
}
impl<T> GuestRet for *const T {
    fn store(self, ctx: &mut GuestCtx) {
        ctx.rax = self as u64;
    }
}
impl<T> GuestArg for *mut T {
    fn from_bits(bits: u64) -> Self {
        bits as *mut T
    }
}
impl<T> GuestRet for *mut T {
    fn store(self, ctx: &mut GuestCtx) {
        ctx.rax = self as u64;
    }
}
impl GuestArg for f32 {
    const FLOAT: bool = true;
    fn from_bits(bits: u64) -> Self {
        f32::from_bits(bits as u32)
    }
}
impl GuestRet for f32 {
    fn store(self, ctx: &mut GuestCtx) {
        ctx.xmm[0] = Xmm::from_f32(self);
    }
}
impl GuestArg for f64 {
    const FLOAT: bool = true;
    fn from_bits(bits: u64) -> Self {
        f64::from_bits(bits)
    }
}
impl GuestRet for f64 {
    fn store(self, ctx: &mut GuestCtx) {
        ctx.xmm[0] = Xmm::from_f64(self);
    }
}
impl GuestRet for () {
    fn store(self, _: &mut GuestCtx) {}
}

/// Reads a function's arguments one after the other. [`host_fn!`](crate::host_fn) does this for named arguments; use it
/// yourself for the unnamed ones of functions like `printf`. **There, Windows passes a float as its bits in the
/// ordinary register, so read those as `u64`.**
pub struct ArgReader {
    ctx: *const GuestCtx,
    index: usize,
}

impl ArgReader {
    /// `skip` is the number of arguments already read.
    ///
    /// # Safety
    /// `ctx` is valid and as it was when the function began, for as long as the reader is used.
    pub unsafe fn new(ctx: *const GuestCtx, skip: usize) -> Self {
        Self { ctx, index: skip }
    }

    /// # Safety
    /// The caller passed at least this many arguments, and this one has type `T`.
    #[allow(clippy::should_implement_trait)] // each argument has a type of its own
    pub unsafe fn next<T: GuestArg>(&mut self) -> T {
        let i = self.index;
        self.index += 1;
        // SAFETY: the promises made to `new` and to this function.
        let bits = unsafe {
            let c = &*self.ctx;
            match i {
                0..4 if T::FLOAT => c.xmm[i].0[0],
                0 => c.rcx,
                1 => c.rdx,
                2 => c.r8,
                3 => c.r9,
                _ => ((c.rsp + 8 + 8 * i as u64) as *const u64).read_unaligned(),
            }
        };
        T::from_bits(bits)
    }
}

/// Ends a [`GuestFn`]: stores its result and takes the return address off the stack, as `ret` does.
///
/// # Safety
/// `ctx` is valid, and `rsp` is where it was when the function began.
pub unsafe fn finish<R: GuestRet>(ctx: *mut GuestCtx, result: R) {
    // SAFETY: the caller's promise.
    let ctx = unsafe { &mut *ctx };
    result.store(ctx);
    ctx.rsp += 8;
}

/// Calls `function` as the Intel instruction `call` does: pushes [`HOST_RETURN`] as the return address, which the
/// function takes off again, so `rsp` is the same before and after. The caller has set up arguments, 32 free bytes at
/// `[rsp]` and a 16-byte line. This is the second half of [`hn_call_guest`](crate::hooks::hn_call_guest); with
/// arguments to pass, use [`call_guest`].
///
/// Stops loudly if the function comes back with another `rsp`: from there on every register could be wrong.
///
/// # Safety
/// `ctx` is valid, belongs to this thread and has a game stack with room; the thread holds the turn; and the registers
/// and stack are as `function` expects.
pub unsafe fn enter_guest(ctx: *mut GuestCtx, function: GuestFn) {
    // SAFETY: the caller's promises. No reference to `ctx` is alive during the call.
    unsafe {
        let before = (*ctx).rsp;
        (*ctx).rsp = before - 8;
        ((*ctx).rsp as *mut u64).write(HOST_RETURN);
        function(ctx);
        let after = (*ctx).rsp;
        if after != before {
            loud_stop(&format!(
                "game code came back with rsp {after:#x} instead of {before:#x}"
            ));
        }
    }
}

/// Calls game code from a host function, a thread or a hook, with whole numbers or addresses as arguments. Returns rax;
/// a float result is in `ctx.xmm[0]`. `rsp` is the same before and after. Game code may change every other register that
/// Windows lets a function change.
///
/// # Safety
/// `ctx` is valid, belongs to this thread and has a game stack with room; the thread holds the turn; and `function`
/// takes these arguments.
pub unsafe fn call_guest(ctx: *mut GuestCtx, function: GuestFn, args: &[u64]) -> u64 {
    // SAFETY: the caller's promises; `with_arguments` leaves the stack as `enter_guest` wants it.
    unsafe { with_arguments(ctx, args, |ctx| enter_guest(ctx, function)) }
}

/// Puts the arguments in place, runs `call`, and gives back rax and the old `rsp`.
///
/// # Safety
/// `ctx` is valid and has a game stack with room.
pub(crate) unsafe fn with_arguments(
    ctx: *mut GuestCtx,
    args: &[u64],
    call: impl FnOnce(*mut GuestCtx),
) -> u64 {
    // SAFETY: the caller's promises. No reference to `ctx` is alive during the call.
    unsafe {
        let before = (*ctx).rsp;
        // Room for at least four arguments, on a 16-byte line.
        let room = 8 * args.len().max(4) as u64;
        let rsp = (before - room) & !15;
        for (i, &arg) in args.iter().enumerate() {
            match i {
                0 => (*ctx).rcx = arg,
                1 => (*ctx).rdx = arg,
                2 => (*ctx).r8 = arg,
                3 => (*ctx).r9 = arg,
                _ => ((rsp + 8 * i as u64) as *mut u64).write(arg),
            }
        }
        (*ctx).rsp = rsp;
        call(ctx);
        (*ctx).rsp = before;
        (*ctx).rax
    }
}

/// The one way to write a Rust function that can have game code above it on the stack. All forms are
/// `extern "C-unwind"`, so a game exception passes through and Rust's clean-up runs. Do not put `catch_unwind` around
/// game code.
///
/// ```
/// use hn_abi::{GuestCtx, call_guest, host_fn, host_table};
///
/// host_fn! {
///     /// Arguments and result by type. The body is ordinary Rust.
///     pub fn MulDiv(a: i32, b: i32, c: i32) -> i32 {
///         if c == 0 { return -1 }
///         (i64::from(a) * i64::from(b) / i64::from(c)) as i32
///     }
/// }
/// host_fn! {
///     /// `[ctx]` gives the body the registers too, for calls back into the game.
///     pub fn Sleep[ctx](_milliseconds: u32) {
///         let _: *mut GuestCtx = ctx;
///     }
/// }
/// host_fn! {
///     /// With arguments as in C: for the dispatcher, hooks and anything else that converted C calls by name.
///     native pub fn example_dispatch(ctx: *mut GuestCtx, target: u64) {
///         let _ = (ctx, target);
///     }
/// }
///
/// // The functions of one DLL. Those not written yet stop by name when the game calls them.
/// pub static KERNEL32: &[hn_abi::HostFunction] = host_table! {
///     "KERNEL32.dll": MulDiv, Sleep;
///     unfinished: CreateFileW, ReadFile
/// };
/// assert!(KERNEL32[1].finished && !KERNEL32[2].finished);
/// ```
#[macro_export]
macro_rules! host_fn {
    ($(#[$meta:meta])* native $vis:vis fn $name:ident($($arg:ident: $type:ty),* $(,)?) $(-> $ret:ty)? $body:block) => {
        $(#[$meta])*
        /// # Safety
        /// Called by converted code only, with the registers of the current thread.
        #[unsafe(no_mangle)]
        $vis unsafe extern "C-unwind" fn $name($($arg: $type),*) $(-> $ret)? $body
    };
    ($(#[$meta:meta])* $vis:vis fn $name:ident($($args:tt)*) $($rest:tt)*) => {
        $crate::host_fn! { $(#[$meta])* $vis fn $name[_ctx]($($args)*) $($rest)* }
    };
    ($(#[$meta:meta])* $vis:vis fn $name:ident[$ctx:ident]($($arg:ident: $type:ty),* $(,)?) $body:block) => {
        $crate::host_fn! { $(#[$meta])* $vis fn $name[$ctx]($($arg: $type),*) -> () $body }
    };
    ($(#[$meta:meta])* $vis:vis fn $name:ident[$ctx:ident]($($arg:ident: $type:ty),* $(,)?) -> $ret:ty $body:block) => {
        $(#[$meta])*
        /// # Safety
        /// Called by game code only, with the registers of the current thread.
        #[allow(non_snake_case)]
        $vis unsafe extern "C-unwind" fn $name(ctx: *mut $crate::GuestCtx) {
            #[inline(always)]
            #[allow(non_snake_case, clippy::too_many_arguments)]
            fn body($ctx: *mut $crate::GuestCtx, $($arg: $type),*) -> $ret $body
            // SAFETY: the caller's promise. Arguments are read in order, before the body can change a register.
            unsafe {
                #[allow(unused_mut, unused_variables)]
                let mut args = $crate::ArgReader::new(ctx, 0);
                $(let $arg = args.next::<$type>();)*
                let result: $ret = body(ctx, $($arg),*);
                $crate::finish(ctx, result);
            }
        }
    };
}

/// The host functions of one DLL, for the table that answers its imports. See [`host_fn!`].
#[macro_export]
macro_rules! host_table {
    ($dll:literal: $($done:ident),* $(,)? $(; unfinished: $($open:ident),* $(,)?)?) => {
        &[
            $($crate::HostFunction { dll: $dll, name: stringify!($done), call: $done, finished: true },)*
            $($($crate::HostFunction {
                dll: $dll,
                name: stringify!($open),
                call: {
                    unsafe extern "C-unwind" fn unfinished(_: *mut $crate::GuestCtx) {
                        $crate::loud_stop(concat!("unfinished function ", $dll, "!", stringify!($open)))
                    }
                    unfinished
                },
                finished: false,
            },)*)?
        ]
    };
}

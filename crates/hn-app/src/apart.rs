//! Direct3D on a thread of its own.
//!
//! One thread at a time runs game code (docs/plan.md 1.2). Reach, Halo 4 and Groundhog with four players need more than
//! that one turn, and in Halo 4 more than a third of the drawing thread's part of it went into our own Direct3D, which
//! needs no turn: it has a lock, and gives the game ordinary memory. So here the drawing thread only **notes** what it
//! asks of the context, and a thread without the turn does it in the same order (plan 1.2, rule 4: it uses a queue).
//!
//! What a game may do to its own memory after a call has to be the same as before:
//!
//! * **Arrays** (views, buffers, viewports, colors) are copied into the note.
//! * **Objects.** Direct3D keeps what is bound, but a noted call has not bound it yet. So the game's last reference is given
//!   back by a note as well, behind all calls that name the object.
//! * **`Map` that throws the old contents away** gives a fresh piece of our memory, which is copied into the buffer in its
//!   turn. For small buffers: constants, a few hundred bytes each.
//! * **`Map` that keeps them** (`WRITE_NO_OVERWRITE`) gives the buffer's own memory. The game promises to leave alone what
//!   earlier draws read. A growing or large buffer rotates through three blocks of its own. The next
//!   discard can reuse a block once the reader has swapped away from it. Only the first NO_OVERWRITE
//!   after small page-backed discards needs to bring earlier writes into private memory.
//! * **`GetData`** of a query whose `End` is not done yet answers "not yet", which Direct3D may do at any time. Reading a
//!   staging texture back waits for the last copy that names it, or answers "still drawing" if the game asked for that.
//! * **Whatever gives an answer**, and everything rare, waits until all before it is done, and is then called as always.
//!
//! `Present` is noted too, with the step it shows. The game is never more than one picture ahead.
//!
//! [`method`] puts the notes in front of the methods. A complete discard goes to hn-d3d11 in one call.
use crate::{TURNS, steps};
use hn_abi::{
    GuestCtx, GuestFn, HostError, HostFunction, HostResult, ImageLoader, TurnScheduler, Win32Host,
    finish, hooks::call_guest_at, loud_stop, memory::Protection, services::blocking,
};
use hn_image::Loader;
use hn_turn::Event;
use hn_win32::Windows;
use std::{
    cell::{Cell, UnsafeCell},
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*},
    },
    time::{Duration, Instant},
};

// --- the notes: a ring of words, with one thread that reads and whoever has the turn writing ---

/// Alone on its cache lines: one side writes it all the time, the other one reads it.
#[repr(align(128))]
struct Place(AtomicU64);

/// Positions only grow. A note is a header, then its words, and never goes over the end of the ring.
struct Ring {
    words: *mut u64,
    len: u64,
    /// Everything before this may be read.
    head: Place,
    /// Everything before this is done.
    tail: Place,
    asleep: AtomicBool,
    work: Event,
    /// The smallest place somebody waits for.
    wanted: AtomicU64,
    done: Event,
}
// SAFETY: the words before `head` belong to the reader until `tail` passes them, all others to whoever has the turn.
unsafe impl Send for Ring {}
// SAFETY: as above.
unsafe impl Sync for Ring {}

/// A side stays awake this long before it sleeps: waking up takes longer than most waits. The thread that does the notes
/// stays awake longer, because the drawing thread would have to wake it, and does that with the turn.
const AWAKE: Duration = Duration::from_micros(50);
const READER_AWAKE: Duration = Duration::from_micros(300);
/// After so many words the other side hears of them, at the latest. Telling moves a cache line between two cores.
const TELL_EVERY: u64 = 512;
/// Only against a wake-up that got lost, which has not been seen.
const LOOK_AGAIN: u64 = 1_000_000;

fn awake_until(awake: Duration, mut there: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    loop {
        for _ in 0..32 {
            if there() {
                return true;
            }
            std::hint::spin_loop();
        }
        if began.elapsed() > awake {
            return false;
        }
    }
}

impl Ring {
    fn new(len: usize) -> &'static Self {
        assert!(len.is_power_of_two());
        let words = Box::leak(vec![0u64; len].into_boxed_slice());
        Box::leak(Box::new(Self {
            words: words.as_mut_ptr(),
            len: len as u64,
            head: Place(AtomicU64::new(0)),
            tail: Place(AtomicU64::new(0)),
            asleep: AtomicBool::new(false),
            work: Event::new(),
            wanted: AtomicU64::new(u64::MAX),
            done: Event::new(),
        }))
    }

    fn at(&self, place: u64) -> *mut u64 {
        // SAFETY: inside the ring.
        unsafe { self.words.add((place & (self.len - 1)) as usize) }
    }

    /// For the writer: everything before `head` may be read.
    fn publish(&self, head: u64) {
        self.head.0.store(head, SeqCst);
        if self.asleep.load(SeqCst) && self.asleep.swap(false, SeqCst) {
            self.work.happened();
        }
    }

    /// For the reader: waits until there is more than `at`.
    fn more(&self, at: u64) -> u64 {
        loop {
            if awake_until(READER_AWAKE, || self.head.0.load(Relaxed) != at) {
                return self.head.0.load(Acquire);
            }
            let seen = self.work.seen();
            self.asleep.store(true, SeqCst);
            if self.head.0.load(SeqCst) == at {
                self.work.wait(seen, None);
            }
            self.asleep.store(false, SeqCst);
        }
    }

    /// For the reader: everything before `at` is done.
    fn tell(&self, at: u64) {
        self.tail.0.store(at, SeqCst);
        if at >= self.wanted.load(SeqCst) {
            self.wanted.store(u64::MAX, SeqCst);
            self.done.happened();
        }
    }

    fn is_done(&self, place: u64) -> bool {
        self.tail.0.load(Acquire) >= place
    }

    /// Waits until everything before `place` is done. Without the turn, and only for what is published.
    fn wait(&self, place: u64) {
        while !awake_until(AWAKE, || self.is_done(place)) {
            let seen = self.done.seen();
            self.wanted.fetch_min(place, SeqCst);
            if self.tail.0.load(SeqCst) < place {
                self.done.wait(seen, Some(LOOK_AGAIN));
            }
        }
    }
}

/// Of a header: what to do. Methods of the context are their number in [`SLOTS`].
const SKIP: u64 = 0xffff;
const FILL: u64 = 0xfffe;
const SWAP: u64 = 0xfffa;
const TOUCH: u64 = 0xfffd;
const PRESENT: u64 = 0xfffc;
const RELEASE: u64 = 0xfffb;
// A compact note still names the original method. Only the low byte is needed for its slot.
const POINTER_LIST: u64 = 0x100;
const ONE_VERTEX: u64 = 0x200;
const INDEXED: u64 = 0x300;
const _: () = assert!(MOST <= 256);

#[inline]
fn pair(low: u64, high: u64) -> u64 {
    u64::from(low as u32) | high << 32
}

fn header(what: u64, words: usize) -> u64 {
    what | (words as u64) << 16
}

/// The writer's side of a ring. A full ring gives the place to wait for.
struct Writer {
    ring: &'static Ring,
    at: u64,
    published: u64,
    tail: u64,
    // VS and PS constant buffers. A queued binding keeps the object alive, either by the
    // ordered last Release or by the context itself. No address can be reused meanwhile.
    constants: [[Option<u64>; 14]; 2],
}

impl Writer {
    fn new(ring: &'static Ring) -> Self {
        Self {
            ring,
            at: 0,
            published: 0,
            tail: 0,
            constants: [[None; 14]; 2],
        }
    }

    fn publish(&mut self) {
        if self.published != self.at {
            self.published = self.at;
            self.ring.publish(self.at);
        }
    }

    /// Room for a note of `all` words with its header, which [`added`](Self::added) then gives to the reader. A full ring
    /// gives the place to wait for.
    #[inline]
    fn room(&mut self, all: usize) -> Result<*mut u64, u64> {
        let left = self.ring.len - (self.at & (self.ring.len - 1));
        let skip = if left < all as u64 { left } else { 0 };
        let end = self.at + skip + all as u64;
        if end - self.tail > self.ring.len {
            if all as u64 > self.ring.len / 2 {
                loud_stop(&format!("Direct3D: a note of {all} words"));
            }
            self.tail = self.ring.tail.0.load(Acquire);
            if end - self.tail > self.ring.len {
                self.publish();
                return Err(end - self.ring.len);
            }
        }
        if skip != 0 {
            // SAFETY: free, as was just found, and nobody reads it before it is published.
            unsafe { self.ring.at(self.at).write(header(SKIP, skip as usize)) };
            self.at += skip;
        }
        Ok(self.ring.at(self.at))
    }
    /// [`room`](Self::room) and [`added`](Self::added) in one, for a note that needs neither to skip, nor to look at the
    /// reader, nor to tell it. `None`: nothing has changed, and those two do it.
    #[inline(always)]
    fn quick(&mut self, all: usize) -> Option<*mut u64> {
        let (at, len, end) = (self.at, self.ring.len, self.at + all as u64);
        let whole = (at & (len - 1)) + all as u64 <= len;
        if !whole || end - self.tail > len || end - self.published >= TELL_EVERY {
            return None;
        }
        self.at = end;
        Some(self.ring.at(at))
    }
    fn added(&mut self, all: usize) {
        self.at += all as u64;
        if self.at - self.published >= TELL_EVERY {
            self.publish();
        }
    }
    #[inline]
    fn note(&mut self, what: u64, words: &[u64]) -> Result<(), u64> {
        let all = 1 + words.len();
        let to = self.room(all)?;
        // SAFETY: there is room for `all` words.
        unsafe {
            to.write(header(what, all));
            to.add(1)
                .copy_from_nonoverlapping(words.as_ptr(), words.len());
        }
        self.added(all);
        Ok(())
    }
    /// Notes the call of a method with the arguments in these registers, and copies of its arrays.
    ///
    /// # Safety
    /// The registers of the method, which has just been called.
    #[inline]
    unsafe fn note_call(&mut self, n: usize, m: &Noted, ctx: *const GuestCtx) -> Result<(), u64> {
        // SAFETY: these shapes are set only for the signatures below. The first argument (the
        // context) is a pointer. Only UINT and INT arguments may lose their upper 32 bits.
        unsafe {
            let c = &*ctx;
            let op = n as u64;
            // Unlike texture views these slots are never implicitly unbound by a target.
            // Map and Unmap still run in order and invalidate the reader's tables themselves.
            if let Shape::Constants(stage) = m.shape {
                let first = c.rdx as u32 as usize;
                if c.r8 as u32 == 1 && first < 14 && c.r9 >= 0x1_0000 {
                    let buffer = (c.r9 as *const u64).read_unaligned();
                    if self.constants[stage][first] == Some(buffer) {
                        return Ok(());
                    }
                    self.note(POINTER_LIST | op, &[c.rcx, pair(c.rdx, 1), buffer])?;
                    self.constants[stage][first] = Some(buffer);
                    return Ok(());
                }
                // Null arrays and range binds go through the regular checked path.
                self.constants[stage].fill(None);
            }
            match m.shape {
                Shape::Indexed => {
                    return self.note(INDEXED | op, &[c.rcx, pair(c.rdx, c.r8), c.r9]);
                }
                Shape::Four => return self.note(op, &[c.rcx, c.rdx, c.r8, c.r9]),
                Shape::Reset => {
                    self.constants = [[None; 14]; 2];
                    return self.note(op, &[c.rcx]);
                }
                Shape::List | Shape::Constants(_)
                    if c.r9 != 0 && (1..=128).contains(&(c.r8 as u32)) =>
                {
                    let count = c.r8 as u32 as usize;
                    if !may_be_an_array(c.r9, count) {
                        no_array(m.name, c.r9, count);
                    }
                    let all = 3 + count;
                    let to = self.room(all)?;
                    to.write(header(POINTER_LIST | op, all));
                    to.add(1).write(c.rcx);
                    to.add(2).write(pair(c.rdx, c.r8));
                    copy_words(c.r9, to.add(3), count * 8);
                    self.added(all);
                    return Ok(());
                }
                Shape::Vertices if c.r8 as u32 == 1 => {
                    let (strides, offsets) = (argument(ctx, 4), argument(ctx, 5));
                    if [c.r9, strides, offsets].iter().all(|&p| p >= 0x1_0000) {
                        let read = |p| (p as *const u32).read_unaligned() as u64;
                        return self.note(
                            ONE_VERTEX | op,
                            &[
                                c.rcx,
                                c.rdx,
                                (c.r9 as *const u64).read_unaligned(),
                                pair(read(strides), read(offsets)),
                            ],
                        );
                    }
                }
                _ => {}
            }
            self.general(n, m, ctx)
        }
    }
    /// # Safety
    /// As for [`Self::note_call`].
    unsafe fn general(&mut self, n: usize, m: &Noted, ctx: *const GuestCtx) -> Result<(), u64> {
        // SAFETY: the caller's promise, Direct3D's rules for the arrays, and there is room for `all` words.
        unsafe {
            // Plain loops: this runs up to 76,000 times a picture, and the arrays have one to four words.
            let mut extra = 0;
            let mut sizes = [0; 3];
            let mut k = 0;
            while k < m.arrays.len() {
                let (i, each, many) = m.arrays[k];
                let place = argument(ctx, i);
                if place != 0 {
                    let many = many.of(ctx);
                    if !may_be_an_array(place, many) {
                        no_array(m.name, place, many);
                    }
                    sizes[k] = each * many;
                    extra += sizes[k].div_ceil(8);
                }
                k += 1;
            }
            let all = 1 + m.arguments + extra;
            let to = self.room(all)?;
            to.write(header(n as u64, all));
            let mut i = 0;
            while i < m.arguments {
                to.add(1 + i).write(argument(ctx, i));
                i += 1;
            }
            if let Some(f) = m.float {
                to.add(1 + f).write((*ctx).xmm[f].0[0]);
            }
            let mut copy = to.add(1 + m.arguments);
            k = 0;
            while k < m.arrays.len() {
                let size = sizes[k];
                if size != 0 {
                    let i = m.arrays[k].0;
                    copy_words(argument(ctx, i), copy, size);
                    to.add(1 + i).write(copy as u64);
                    copy = copy.add(size.div_ceil(8));
                }
                k += 1;
            }
            self.added(all);
        }
        Ok(())
    }
}

// --- the methods ---

/// How many things an array has.
#[derive(Clone, Copy)]
enum Many {
    One,
    /// As many as this argument says.
    Argument(usize),
}
impl Many {
    /// # Safety
    /// As for [`argument`].
    unsafe fn of(self, ctx: *const GuestCtx) -> usize {
        match self {
            Self::One => 1,
            // SAFETY: the caller's promise.
            Self::Argument(i) => match unsafe { argument(ctx, i) } as u32 {
                // "Leave as it is", for the two numbers of OMSetRenderTargetsAndUnorderedAccessViews. No array then.
                u32::MAX => 0,
                many => many as usize,
            },
        }
    }
}
/// An argument that is the address of an array: which one, bytes of one thing, how many.
type Array = (usize, usize, Many);

/// A method that gives no answer: how many arguments, the one that is a float, and its arrays.
struct Noted {
    shape: Shape,
    name: &'static str,
    /// What is remembered with its place in the ring: a query, or the resources of a copy.
    names: &'static [(usize, Option<usize>)],
    arguments: usize,
    float: Option<usize>,
    arrays: &'static [Array],
}
#[derive(Clone, Copy)]
enum Shape {
    General,
    Four,
    List,
    Constants(usize),
    Reset,
    Vertices,
    Indexed,
}
const fn plain(name: &'static str, arguments: usize) -> Noted {
    Noted {
        shape: if arguments == 4 {
            Shape::Four
        } else {
            Shape::General
        },
        ..with_arrays(name, arguments, &[])
    }
}
const fn with_arrays(name: &'static str, arguments: usize, arrays: &'static [Array]) -> Noted {
    Noted {
        shape: Shape::General,
        name,
        names: &[],
        arguments,
        float: None,
        arrays,
    }
}
const fn naming(names: &'static [(usize, Option<usize>)], noted: Noted) -> Noted {
    Noted { names, ..noted }
}
const fn with_float(name: &'static str, arguments: usize, float: usize) -> Noted {
    Noted {
        shape: Shape::General,
        float: Some(float),
        ..plain(name, arguments)
    }
}
const MOST_ARGUMENTS: usize = 9;
const fn list(name: &'static str) -> Noted {
    Noted {
        shape: Shape::List,
        ..with_arrays(name, 4, &[(3, 8, Many::Argument(2))])
    }
}

macro_rules! stages {
    ($($stage:literal => $shape:expr),*) => { [$(
        plain(concat!($stage, "SetShader"), 4),
        list(concat!($stage, "SetShaderResources")),
        list(concat!($stage, "SetSamplers")),
        Noted { shape: $shape, ..list(concat!($stage, "SetConstantBuffers")) },
    )*] };
}
static STAGES: [Noted; 24] = stages! {
    "VS" => Shape::Constants(0), "PS" => Shape::Constants(1),
    "CS" => Shape::List, "HS" => Shape::List, "DS" => Shape::List, "GS" => Shape::List
};
static OTHERS: [Noted; 29] = [
    plain("IASetInputLayout", 2),
    Noted {
        shape: Shape::Vertices,
        ..with_arrays(
            "IASetVertexBuffers",
            6,
            &[
                (3, 8, Many::Argument(2)),
                (4, 4, Many::Argument(2)),
                (5, 4, Many::Argument(2)),
            ],
        )
    },
    plain("IASetIndexBuffer", 4),
    plain("IASetPrimitiveTopology", 2),
    with_arrays("OMSetRenderTargets", 4, &[(2, 8, Many::Argument(1))]),
    with_arrays(
        "OMSetRenderTargetsAndUnorderedAccessViews",
        8,
        &[
            (2, 8, Many::Argument(1)),
            (6, 8, Many::Argument(5)),
            (7, 4, Many::Argument(5)),
        ],
    ),
    with_arrays("OMSetBlendState", 4, &[(2, 16, Many::One)]),
    plain("OMSetDepthStencilState", 3),
    plain("RSSetState", 2),
    with_arrays("RSSetViewports", 3, &[(2, 24, Many::Argument(1))]),
    with_arrays("RSSetScissorRects", 3, &[(2, 16, Many::Argument(1))]),
    with_arrays(
        "CSSetUnorderedAccessViews",
        5,
        &[(3, 8, Many::Argument(2)), (4, 4, Many::Argument(2))],
    ),
    Noted {
        shape: Shape::Indexed,
        ..plain("DrawIndexed", 4)
    },
    plain("Draw", 3),
    plain("DrawIndexedInstanced", 6),
    plain("DrawInstanced", 5),
    plain("DrawInstancedIndirect", 3),
    plain("Dispatch", 4),
    with_arrays("ClearRenderTargetView", 3, &[(2, 16, Many::One)]),
    with_arrays("ClearUnorderedAccessViewUint", 3, &[(2, 16, Many::One)]),
    with_float("ClearDepthStencilView", 5, 3),
    naming(
        &[(1, Some(2)), (6, Some(7))],
        with_arrays("CopySubresourceRegion", 9, &[(8, 24, Many::One)]),
    ),
    naming(&[(1, None), (2, None)], plain("CopyResource", 3)),
    plain("GenerateMips", 2),
    with_float("SetResourceMinLOD", 3, 2),
    Noted {
        shape: Shape::Reset,
        ..plain("ClearState", 1)
    },
    plain("Flush", 1),
    plain("Begin", 2),
    naming(&[(1, None)], plain("End", 2)),
];

#[derive(Clone, Copy)]
enum Kind {
    Noted(&'static Noted),
    Map,
    Unmap,
    GetData,
    Release,
    Present,
    /// Everything before it is done first.
    Answers,
}

/// What a method of hn-d3d11 needs, by its name in the tables. `None`: it does not matter what is still to be done.
fn kind(name: &str) -> Option<Kind> {
    let (interface, method) = name.split_once("::")?;
    match (interface, method) {
        ("IDXGISwapChain", "Present") => return Some(Kind::Present),
        ("IDXGISwapChain", "QueryInterface" | "AddRef") => return None,
        ("IDXGISwapChain", _) => return Some(Kind::Answers),
        // The device and its context live as long as the program, and no note names anything else of DXGI.
        ("ID3D11DeviceContext", "Release") => return None,
        ("ID3D11DeviceContext", _) => {}
        ("ID3D11Device", _) => return None,
        (_, "Release") if interface.starts_with("ID3D11") => return Some(Kind::Release),
        _ => return None,
    }
    let noted = STAGES.iter().chain(&OTHERS).find(|n| n.name == method);
    match (noted, method) {
        (Some(noted), _) => Some(Kind::Noted(noted)),
        (_, "Map") => Some(Kind::Map),
        (_, "Unmap") => Some(Kind::Unmap),
        (_, "GetData") => Some(Kind::GetData),
        (_, "QueryInterface" | "AddRef" | "GetDevice" | "GetType" | "GetContextFlags") => None,
        (_, "GetPrivateData" | "SetPrivateData" | "SetPrivateDataInterface") => None,
        _ => Some(Kind::Answers),
    }
}

struct Slot {
    theirs: GuestFn,
    kind: Kind,
    /// Of a `Release`: hn-d3d11's `AddRef` of the same object. Asking the object for it means two look-ups each time.
    add_ref: Option<GuestFn>,
}
const MOST: usize = 192;
static SLOTS: [OnceLock<Slot>; MOST] = [const { OnceLock::new() }; MOST];
static USED: AtomicUsize = AtomicUsize::new(0);

fn slot(n: usize) -> &'static Slot {
    match SLOTS.get(n).and_then(OnceLock::get) {
        Some(slot) => slot,
        None => loud_stop("Direct3D: a method without a place"),
    }
}

/// What the game calls in place of method `N`.
unsafe extern "C-unwind" fn in_front<const N: usize>(ctx: *mut GuestCtx) {
    // SAFETY: called by game code as the method itself would be, with the turn.
    unsafe { called(ctx, N) }
}
macro_rules! fronts {
    ($front:ident: $($tens:literal)*) => { [$(
        $front::<{ $tens * 8 }>, $front::<{ $tens * 8 + 1 }>, $front::<{ $tens * 8 + 2 }>, $front::<{ $tens * 8 + 3 }>,
        $front::<{ $tens * 8 + 4 }>, $front::<{ $tens * 8 + 5 }>, $front::<{ $tens * 8 + 6 }>, $front::<{ $tens * 8 + 7 }>,
    )*] };
    ($front:ident) => { fronts!($front: 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23) };
}
static FRONTS: [GuestFn; MOST] = fronts!(in_front);

/// The methods that make up 99% of the 84,000 calls of a crowded picture (work/reports/89) have a short way of their own.
/// It does the usual case, with the same words in the same order. For anything else it changes nothing and gives the call
/// to [`called`] as it came.
macro_rules! short_ways {
    ($($fronts:ident $front:ident $way:path;)*) => { $(
        unsafe extern "C-unwind" fn $front<const N: usize>(ctx: *mut GuestCtx) {
            // SAFETY: as for `in_front`, and `front` gives this only to the methods that the way is for.
            unsafe {
                if !$way(ctx, N) {
                    called(ctx, N);
                }
            }
        }
        static $fronts: [GuestFn; MOST] = fronts!($front);
    )* };
}
short_ways! {
    TWOS two short_plain::<2>;
    THREES three short_plain::<3>;
    FOURS four short_plain::<4>;
    LISTS list_front short_list;
    VS_CONSTANTS vs_constants short_constants::<0>;
    PS_CONSTANTS ps_constants short_constants::<1>;
    VERTICES vertices short_vertices;
    INDEXED_DRAWS indexed_draw short_indexed;
    MAPS map_front short_map;
    UNMAPS unmap_front short_unmap;
}

/// Which functions stand in front of a method of this kind, by its number.
fn front(kind: &Kind) -> &'static [GuestFn; MOST] {
    match kind {
        Kind::Map => &MAPS,
        Kind::Unmap => &UNMAPS,
        Kind::Noted(m) if m.names.is_empty() && m.float.is_none() => match (m.shape, m.arguments) {
            (Shape::General, 2) if m.arrays.is_empty() => &TWOS,
            (Shape::General, 3) if m.arrays.is_empty() => &THREES,
            (Shape::Four, 4) => &FOURS,
            (Shape::List, _) => &LISTS,
            (Shape::Constants(0), _) => &VS_CONSTANTS,
            (Shape::Constants(1), _) => &PS_CONSTANTS,
            (Shape::Vertices, _) => &VERTICES,
            (Shape::Indexed, _) => &INDEXED_DRAWS,
            _ => &FRONTS,
        },
        _ => &FRONTS,
    }
}

/// Writes the short note `[header, words]`, if there is room at once.
#[inline(always)]
fn short_note<const W: usize>(s: &mut Side, what: u64, words: [u64; W]) -> bool {
    let Some(to) = s.notes.quick(1 + W) else {
        return false;
    };
    // SAFETY: `quick` found room for the header and the words.
    unsafe {
        to.write(header(what, 1 + W));
        to.add(1).cast::<[u64; W]>().write(words);
    }
    true
}
/// The end of a call that is noted, or not.
///
/// # Safety
/// The registers of the method, which has just been called.
#[inline(always)]
unsafe fn over(ctx: *mut GuestCtx, noted: bool) -> bool {
    if noted {
        // SAFETY: the caller's promise.
        unsafe { finish(ctx, ()) };
    }
    noted
}

/// A method with `A` plain arguments.
///
/// # Safety
/// For this and the ways below: the registers of method `n`, which game code has just called with the turn, and a method of
/// the kind that [`front`] names. True: the call is over. False: nothing has been done.
#[inline(never)]
unsafe fn short_plain<const A: usize>(ctx: *mut GuestCtx, n: usize) -> bool {
    // SAFETY: the caller's promise.
    unsafe {
        let (c, op) = (&*ctx, n as u64);
        let noted = side(|s| match A {
            2 => short_note(s, op, [c.rcx, c.rdx]),
            3 => short_note(s, op, [c.rcx, c.rdx, c.r8]),
            4 => short_note(s, op, [c.rcx, c.rdx, c.r8, c.r9]),
            _ => false,
        });
        over(ctx, noted)
    }
}
/// # Safety
/// As for [`short_plain`].
#[inline(never)]
unsafe fn short_indexed(ctx: *mut GuestCtx, n: usize) -> bool {
    // SAFETY: the caller's promise.
    unsafe {
        let c = &*ctx;
        let words = [c.rcx, pair(c.rdx, c.r8), c.r9];
        let noted = side(|s| short_note(s, INDEXED | n as u64, words));
        over(ctx, noted)
    }
}
/// # Safety
/// As for [`short_plain`].
#[inline(never)]
unsafe fn short_list(ctx: *mut GuestCtx, n: usize) -> bool {
    // SAFETY: the caller's promise, and Direct3D's rules for the array.
    unsafe {
        let c = &*ctx;
        let count = c.r8 as u32 as usize;
        if count == 0 || c.r9 == 0 || !may_be_an_array(c.r9, count) {
            return false;
        }
        let all = 3 + count;
        let noted = side(|s| {
            let Some(to) = s.notes.quick(all) else {
                return false;
            };
            to.write(header(POINTER_LIST | n as u64, all));
            to.add(1).write(c.rcx);
            to.add(2).write(pair(c.rdx, c.r8));
            copy_words(c.r9, to.add(3), count * 8);
            true
        });
        over(ctx, noted)
    }
}
/// # Safety
/// As for [`short_plain`].
#[inline(never)]
unsafe fn short_constants<const STAGE: usize>(ctx: *mut GuestCtx, n: usize) -> bool {
    // SAFETY: the caller's promise, and Direct3D's rules for the array.
    unsafe {
        let c = &*ctx;
        let first = c.rdx as u32 as usize;
        if c.r8 as u32 != 1 || first >= 14 || c.r9 < 0x1_0000 {
            return false;
        }
        let buffer = (c.r9 as *const u64).read_unaligned();
        let noted = side(|s| {
            if s.notes.constants[STAGE][first] == Some(buffer) {
                return true;
            }
            let words = [c.rcx, pair(c.rdx, 1), buffer];
            let noted = short_note(s, POINTER_LIST | n as u64, words);
            if noted {
                s.notes.constants[STAGE][first] = Some(buffer);
            }
            noted
        });
        over(ctx, noted)
    }
}
/// # Safety
/// As for [`short_plain`].
#[inline(never)]
unsafe fn short_vertices(ctx: *mut GuestCtx, n: usize) -> bool {
    // SAFETY: the caller's promise, and Direct3D's rules for the arrays.
    unsafe {
        let c = &*ctx;
        let (strides, offsets) = (argument(ctx, 4), argument(ctx, 5));
        if c.r8 as u32 != 1 || c.r9.min(strides).min(offsets) < 0x1_0000 {
            return false;
        }
        let read = |p| u64::from((p as *const u32).read_unaligned());
        let words = [
            c.rcx,
            c.rdx,
            (c.r9 as *const u64).read_unaligned(),
            pair(read(strides), read(offsets)),
        ];
        let noted = side(|s| short_note(s, ONE_VERTEX | n as u64, words));
        over(ctx, noted)
    }
}
/// # Safety
/// As for [`short_plain`].
#[inline(never)]
unsafe fn short_map(ctx: *mut GuestCtx, _: usize) -> bool {
    // SAFETY: the caller's promise; `out` is null or has room for the answer.
    unsafe {
        let c = &*ctx;
        let Some((at, bytes)) = side(|s| s.open_at_once(c.rdx, c.r9 as u32)) else {
            return false;
        };
        let out = argument(ctx, 5);
        if out != 0 {
            let answer = [at, bytes as u64 | (bytes as u64) << 32];
            (out as *mut [u64; 2]).write_unaligned(answer);
        }
        finish(ctx, 0u32);
        true
    }
}
/// # Safety
/// As for [`short_plain`].
#[inline(never)]
unsafe fn short_unmap(ctx: *mut GuestCtx, _: usize) -> bool {
    // SAFETY: the caller's promise.
    unsafe {
        let resource = (*ctx).rdx;
        let noted = side(|s| s.close_at_once(resource));
        over(ctx, noted)
    }
}

/// Every `AddRef` of hn-d3d11, by interface. Written and read only while the tables of methods are made.
static ADD_REFS: Mutex<Vec<(&str, GuestFn)>> = Mutex::new(Vec::new());
/// Keeps an interface's `AddRef`, or finds it for that interface's `Release`: in every table it comes just before.
fn add_ref(name: &'static str, call: GuestFn) -> Option<GuestFn> {
    let (interface, method) = name.split_once("::")?;
    let mut all = ADD_REFS.lock().unwrap_or_else(PoisonError::into_inner);
    match method {
        "AddRef" => all.push((interface, call)),
        "Release" => return all.iter().rfind(|a| a.0 == interface).map(|a| a.1),
        _ => {}
    }
    None
}

/// The game's address for a method of hn-d3d11: for `GameSide::address_of`.
pub fn method(function: &HostFunction) -> u64 {
    let add_ref = add_ref(function.name, function.call);
    let Some(kind) = kind(function.name).filter(|_| function.finished) else {
        return Loader.address_of(function);
    };
    let n = USED.fetch_add(1, Relaxed);
    let fronts = front(&kind);
    let new = Slot {
        theirs: function.call,
        kind,
        add_ref,
    };
    match (SLOTS.get(n).map(|s| s.set(new)), fronts.get(n)) {
        (Some(Ok(())), Some(&call)) => Loader.address_of(&HostFunction { call, ..*function }),
        _ => loud_stop("Direct3D has more methods than places for them"),
    }
}

// --- the drawing thread's side ---

/// A dynamic buffer the game writes to.
struct Rewritten {
    bytes: usize,
    rotation: Option<Box<Rotation>>,
    /// Current private block, never a temporary DISCARD page.
    own: Option<u64>,
    /// The game adds to it, so it always gets one of its own blocks.
    grows: bool,
    open: Option<Open>,
}
struct Rotation {
    blocks: [u64; 3],
    free_after: [u64; 3],
    current: usize,
}
impl Rotation {
    fn new(blocks: [u64; 3]) -> Self {
        Self {
            blocks,
            free_after: [0; 3],
            current: 0,
        }
    }
    fn next(&self, ring: &Ring) -> Result<u64, u64> {
        let i = (self.current + 1) % 3;
        let at = self.free_after[i];
        if ring.is_done(at) {
            Ok(self.blocks[i])
        } else {
            Err(at)
        }
    }
    fn swapped(&mut self, at: u64) {
        self.free_after[self.current] = at;
        self.current = (self.current + 1) % 3;
    }
}

#[derive(Default)]
struct Last {
    all: u64,
    parts: HashMap<u32, u64, ByAddress>,
}
impl Last {
    fn at(&self, part: u32) -> u64 {
        self.parts.get(&part).copied().unwrap_or(0).max(self.all)
    }
}

#[derive(Clone, Copy)]
enum Open {
    Swap(u64),
    Own,
    /// Our memory, and where it begins, counted as in `Side::fresh`.
    Ours {
        at: u64,
        begins: u64,
    },
}

/// Buffers up to this size get fresh memory for every rewriting. The largest constant buffer has 64 KiB.
const SMALL: usize = 64 << 10;
/// Direct3D's lines, and hn-d3d11's.
const LINE: u64 = 64;

/// Everything here belongs to whoever has the turn.
struct Side {
    notes: Writer,
    /// Memory for [`Open::Ours`]: a ring of bytes, used up to `fresh`. The reader says what is free again.
    memory: u64,
    fresh: u64,
    /// Where the pieces begin that the game still writes to. Rarely more than one.
    open: Vec<u64>,
    buffers: HashMap<u64, Option<Rewritten>, ByAddress>,
    /// Where the last note is that names a query's end or a staging resource.
    last: HashMap<u64, Last, ByAddress>,
    /// Read-only staging maps have no work for the reader at Unmap.
    reading: Vec<(u64, u32)>,
    presented: u64,
}

/// Addresses are spread well enough already for a table that is asked thousands of times a picture.
#[derive(Default)]
struct Spread(u64);
impl Hasher for Spread {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b.into());
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0 ^ n)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
    }
}
type ByAddress = BuildHasherDefault<Spread>;

const MEMORY: u64 = 16 << 20;
const NOTES: usize = 1 << 20;
/// Of `Side::memory`: everything before this is free.
static FREE: Place = Place(AtomicU64::new(0));

struct WithTurn(UnsafeCell<Side>);
// SAFETY: only `side` gives it out, to the thread that has the turn.
unsafe impl Send for WithTurn {}
// SAFETY: as above.
unsafe impl Sync for WithTurn {}
static SIDE: OnceLock<WithTurn> = OnceLock::new();

/// `work` must not give up the turn.
#[inline(always)]
fn side<R>(work: impl FnOnce(&mut Side) -> R) -> R {
    let Some(side) = SIDE.get() else {
        loud_stop("Direct3D was called before apart::start")
    };
    if !TURNS.holds_turn() {
        loud_stop("Direct3D was called without the turn");
    }
    // SAFETY: one thread has the turn, and keeps it during `work`, which calls no game code either.
    work(unsafe { &mut *side.0.get() })
}

/// Waits until everything before `place` is done, without the turn unless it is over at once.
fn wait_for(place: u64) {
    let ring = side(|s| {
        s.notes.publish();
        s.notes.ring
    });
    if !(0..64).any(|_| {
        std::hint::spin_loop();
        ring.is_done(place)
    }) {
        blocking(&TURNS, || ring.wait(place));
    }
}
/// Is everything before `place` done? If not, the thread that does it hears of all there is.
fn is_done(place: u64) -> bool {
    side(|s| {
        let done = s.notes.ring.is_done(place);
        if !done {
            s.notes.publish();
        }
        done
    })
}
fn wait_for_all() {
    wait_for(side(|s| s.notes.at));
}

fn note(what: u64, words: &[u64]) {
    while let Err(full) = side(|s| s.notes.note(what, words)) {
        wait_for(full);
    }
}

/// Can the game mean this? Windows gives out no memory below 64 KiB, and no array of Direct3D's has more than 128 things
/// (`D3D11_COMMONSHADER_INPUT_RESOURCE_SLOT_COUNT`). An empty one may be anywhere.
fn may_be_an_array(place: u64, many: usize) -> bool {
    many == 0 || place >= 0x1_0000 && many <= 128
}
#[cold]
fn no_array(method: &str, place: u64, many: usize) -> ! {
    loud_stop(&format!(
        "Direct3D: {method} with {many} things at {place:#x}"
    ))
}

/// Copies `bytes`, a multiple of 4, to whole words.
///
/// # Safety
/// `from` has that many bytes, and `to` room for them.
#[inline(always)]
unsafe fn copy_words(from: u64, to: *mut u64, bytes: usize) {
    let from = from as *const u64;
    // SAFETY: the caller's promise.
    unsafe {
        let whole = bytes / 8;
        for i in 0..whole {
            to.add(i).write(from.add(i).read_unaligned());
        }
        if !bytes.is_multiple_of(8) {
            let last = from.add(whole).cast::<u32>().read_unaligned();
            to.add(whole).write(last.into());
        }
    }
}

/// Argument `i` of a method, as whole bits. As `ArgReader` reads them.
///
/// # Safety
/// The registers of a method that has just been called, with that many arguments.
#[inline(always)]
unsafe fn argument(ctx: *const GuestCtx, i: usize) -> u64 {
    // SAFETY: the caller's promise.
    unsafe {
        match i {
            0 => (*ctx).rcx,
            1 => (*ctx).rdx,
            2 => (*ctx).r8,
            3 => (*ctx).r9,
            _ => (((*ctx).rsp + 8 + 8 * i as u64) as *const u64).read_unaligned(),
        }
    }
}

/// `D3D11_MAP`, a flag of `Map` and one of its answers.
const READ: u32 = 1;
const READ_WRITE: u32 = 3;
const DISCARD: u32 = 4;
const NO_OVERWRITE: u32 = 5;
const DO_NOT_WAIT: u32 = 0x10_0000;
const STILL_DRAWING: u32 = 0x887a_000a;

/// # Safety
/// The registers of method `n`, which game code has just called with the turn.
unsafe fn called(ctx: *mut GuestCtx, n: usize) {
    let slot = slot(n);
    // SAFETY: the caller's promise, and Direct3D's rules for each method's arguments.
    unsafe {
        let a = |i| argument(ctx, i);
        match slot.kind {
            Kind::Noted(m) => {
                while let Err(full) = side(|s| s.notes.note_call(n, m, ctx)) {
                    wait_for(full);
                }
                for &(i, part) in m.names {
                    side(|s| {
                        let last = s.last.entry(a(i)).or_default();
                        if let Some(part) = part {
                            last.parts.insert(a(part) as u32, s.notes.at);
                        } else {
                            last.all = s.notes.at;
                        }
                    });
                }
                finish(ctx, ());
            }
            Kind::Map => {
                let [this, resource, part, mode, flags, out] = [a(0), a(1), a(2), a(3), a(4), a(5)];
                if let Some((at, bytes)) = map(ctx, this, resource, mode as u32) {
                    if out != 0 {
                        let answer = [at, bytes as u64 | (bytes as u64) << 32];
                        (out as *mut [u64; 2]).write_unaligned(answer);
                    }
                    return finish(ctx, 0u32);
                }
                let last = side(|s| match mode as u32 {
                    READ..=READ_WRITE if mode as u32 == READ || hn_d3d11::staging(resource) => {
                        s.last.get(&resource).map_or(0, |last| last.at(part as u32))
                    }
                    _ => s.notes.at,
                });
                if flags as u32 & DO_NOT_WAIT != 0 && !is_done(last) {
                    return finish(ctx, STILL_DRAWING);
                }
                if !is_done(last) {
                    wait_for(last);
                }
                let all = [this, resource, part, mode, flags, out];
                let answer = call(ctx, slot.theirs, &all) as u32;
                if answer == 0 && mode as u32 == READ {
                    side(|s| s.reading.push((resource, part as u32)));
                }
                finish(ctx, answer);
            }
            Kind::Unmap => {
                let [this, resource, part] = [a(0), a(1), a(2)];
                loop {
                    let result = side(|s| {
                        if let Some(i) =
                            s.reading.iter().position(|&r| r == (resource, part as u32))
                        {
                            s.reading.swap_remove(i);
                            return Ok(true);
                        }
                        s.unmap(n, this, resource, part).map(|_| false)
                    });
                    match result {
                        // A read-only Unmap only clears the mapped flag under the device lock.
                        // It cannot change the resource, submit, or depend on intervening draws.
                        Ok(true) => return (slot.theirs)(ctx),
                        Ok(false) => break,
                        Err(full) => {
                            wait_for(full);
                        }
                    }
                }
                finish(ctx, ());
            }
            Kind::GetData => {
                const NOT_YET: u32 = 1;
                let query = a(1);
                match is_done(side(|s| s.last.get(&query).map_or(0, |last| last.all))) {
                    true => (slot.theirs)(ctx),
                    false => finish(ctx, NOT_YET),
                }
            }
            Kind::Release => {
                let object = a(0);
                let Some(add_ref) = slot.add_ref else {
                    loud_stop("Direct3D: an object without AddRef")
                };
                let with_ours = call(ctx, add_ref, &[object]) as u32;
                call(ctx, slot.theirs, &[object]);
                let left = if with_ours == 2 {
                    side(|s| s.forget(object));
                    while let Err(full) =
                        side(|s| s.notes.note(RELEASE, &[object, n as u64, s.free_after()]))
                    {
                        wait_for(full);
                    }
                    0
                } else {
                    call(ctx, slot.theirs, &[object]) as u32
                };
                finish(ctx, left);
            }
            Kind::Present => {
                let [this, interval, flags] = [a(0), a(1), a(2)];
                wait_for(side(|s| s.presented));
                note(PRESENT, &[this, interval, flags, steps::look().into()]);
                side(|s| {
                    s.presented = s.notes.at;
                    s.notes.publish();
                });
                let owed =
                    std::mem::take(&mut *OWED.lock().unwrap_or_else(PoisonError::into_inner));
                for (function, object) in owed {
                    call_guest_at(ctx, function, &[object]);
                }
                finish(ctx, 0u32);
            }
            Kind::Answers => {
                wait_for_all();
                (slot.theirs)(ctx);
            }
        }
    }
}

/// Calls a method of hn-d3d11 itself, with registers and a stack of ours, on any thread.
///
/// # Safety
/// The arguments are the method's.
unsafe fn plainly(theirs: GuestFn, arguments: &[u64]) -> u64 {
    let mut stack = [0u64; 1 + MOST_ARGUMENTS];
    stack[1..=arguments.len()].copy_from_slice(arguments);
    let mut ctx = GuestCtx::new();
    // SAFETY: the caller's promise; the stack is laid out as at the start of a function.
    unsafe {
        registers(&mut ctx, stack.as_ptr(), arguments.len());
        theirs(&mut ctx);
    }
    ctx.rax
}
/// The same for a method that may call game code: with the game's registers.
///
/// # Safety
/// As for [`plainly`], and the registers of this thread, which has the turn.
unsafe fn call(ctx: *mut GuestCtx, theirs: GuestFn, arguments: &[u64]) -> u64 {
    // SAFETY: the caller's promise.
    unsafe { hn_abi::call_guest(ctx, theirs, arguments) }
}

/// Registers for a function whose return address is at `frame` and whose arguments follow, all of them. That is how a
/// note lies in the ring: its header is where the return address would be.
///
/// # Safety
/// `frame` has `1 + arguments` words.
unsafe fn registers(ctx: &mut GuestCtx, frame: *const u64, arguments: usize) {
    // SAFETY: the caller's promise.
    let word = |i| unsafe {
        if i < arguments {
            frame.add(1 + i).read()
        } else {
            0
        }
    };
    (ctx.rcx, ctx.rdx, ctx.r8, ctx.r9) = (word(0), word(1), word(2), word(3));
    // One of the two may be a float. The method knows which register it reads.
    (ctx.xmm[2].0[0], ctx.xmm[3].0[0]) = (word(2), word(3));
    ctx.rsp = frame as u64;
}

/// Memory for the game to write a dynamic buffer into, and the buffer's size. `None`: anything else, which hn-d3d11 does.
///
/// # Safety
/// The registers of this thread, which has the turn, and a living resource.
unsafe fn map(ctx: *mut GuestCtx, this: u64, resource: u64, mode: u32) -> Option<(u64, usize)> {
    if !matches!(mode, DISCARD | NO_OVERWRITE) {
        return None;
    }
    // Nearly always: a buffer that is known, and nothing to wait for.
    if let Some(at_once) = side(|s| s.open_at_once(resource, mode)) {
        return Some(at_once);
    }
    if !side(|s| s.buffers.contains_key(&resource)) {
        // SAFETY: the caller's promise.
        let new = unsafe { look_at(ctx, resource) };
        side(|s| s.buffers.insert(resource, new));
    }
    let (bytes, own, grows) = side(|s| {
        let b = s.buffers.get(&resource)?.as_ref()?;
        if b.open.is_some() {
            loud_stop("Map: a buffer that is mapped already");
        }
        Some((b.bytes, b.own, b.grows))
    })?;
    let (at, open) = if mode == DISCARD && (grows || bytes > SMALL) {
        if side(|s| s.buffers[&resource].as_ref().unwrap().rotation.is_none()) {
            // SAFETY: the game holds the buffer. Only the two spare blocks can be selected first.
            let blocks = unsafe { hn_d3d11::dynamic_blocks(resource) };
            side(|s| {
                s.buffers
                    .get_mut(&resource)
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .rotation = Some(Box::new(Rotation::new(blocks)))
            });
        }
        let at = loop {
            match side(|s| {
                s.buffers[&resource]
                    .as_ref()
                    .unwrap()
                    .rotation
                    .as_ref()
                    .unwrap()
                    .next(s.notes.ring)
            }) {
                Ok(at) => break at,
                Err(place) => wait_for(place),
            }
        };
        (at, Open::Swap(at))
    } else if mode == NO_OVERWRITE {
        let address = if let Some(address) = own {
            address
        } else {
            // Only the first transition from direct pages needs to migrate their contents.
            wait_for_all();
            // SAFETY: the caller holds the buffer and the preceding FILL is complete.
            unsafe { own_memory(this, resource) }
        };
        (address, Open::Own)
    } else {
        let size = (bytes as u64).next_multiple_of(LINE);
        let mut piece = side(|s| s.take(size));
        if piece.is_none() {
            wait_for_all();
            piece = side(|s| s.take(size));
        }
        let Some((at, begins)) = piece else {
            loud_stop("Map: 16 MiB of constants without an Unmap")
        };
        (at, Open::Ours { at, begins })
    };
    side(|s| {
        if let Some(Some(b)) = s.buffers.get_mut(&resource) {
            if matches!(open, Open::Own | Open::Swap(_)) {
                b.own = Some(at);
            }
            b.open = Some(open);
            b.grows |= mode == NO_OVERWRITE;
        }
    });
    Some((at, bytes))
}

/// A resource that is mapped for the first time. `None`: it is no dynamic buffer.
///
/// # Safety
/// As for [`map`].
unsafe fn look_at(ctx: *mut GuestCtx, resource: u64) -> Option<Rewritten> {
    const GET_TYPE: usize = 7;
    const GET_DESC: usize = 10;
    const BUFFER: u32 = 1;
    const DYNAMIC: u32 = 2;
    // SAFETY: the caller's promise; every resource begins with the address of its methods, and these two are at the same
    // places in all of them. What the methods write lives until they are over.
    unsafe {
        let methods = (resource as *const *const u64).read();
        let mut kind = 0u32;
        call_guest_at(
            ctx,
            methods.add(GET_TYPE).read(),
            &[resource, &raw mut kind as u64],
        );
        if kind != BUFFER {
            return None;
        }
        let mut description = [0u32; 6];
        let place = &raw mut description as u64;
        call_guest_at(ctx, methods.add(GET_DESC).read(), &[resource, place]);
        let [bytes, usage, ..] = description;
        if usage != DYNAMIC {
            return None;
        }
        Some(Rewritten {
            bytes: bytes as usize,
            own: None,
            rotation: None,
            grows: false,
            open: None,
        })
    }
}

/// Tells hn-d3d11 that the game writes, or wrote, into a dynamic buffer's own memory, and says where that is: always at
/// the same place. All that was written to the buffer before is there afterwards.
///
/// # Safety
/// The context and a living dynamic buffer that hn-d3d11 has not mapped, with no note being done on another thread.
unsafe fn own_memory(this: u64, resource: u64) -> u64 {
    // SAFETY: the caller's promise, with the device's own methods.
    unsafe { permanent(theirs(), this, resource) }
}

/// # Safety
/// As for [`own_memory`], with the corresponding methods.
unsafe fn permanent(methods: &Theirs, this: u64, resource: u64) -> u64 {
    let mut own = [0u64; 2];
    let place = &raw mut own as u64;
    // SAFETY: the caller's promise; what `Map` writes lives until it is over.
    unsafe {
        let mode = NO_OVERWRITE.into();
        plainly(methods.map, &[this, resource, 0, mode, 0, place]);
        plainly(methods.unmap, &[this, resource, 0]);
    }
    own[0]
}

/// See [`Side::take`]. Of its own, so that a buffer of the side can be in use meanwhile.
#[inline(always)]
fn take(memory: u64, fresh: &mut u64, open: &mut Vec<u64>, size: u64) -> Option<(u64, u64)> {
    let left = MEMORY - *fresh % MEMORY;
    let begins = *fresh + if left < size { left } else { 0 };
    if begins + size - FREE.0.load(Acquire) > MEMORY {
        return None;
    }
    *fresh = begins + size;
    open.push(begins);
    Some((memory + begins % MEMORY, begins))
}

impl Side {
    /// What [`map`] does, if it needs neither to wait nor to ask Direct3D.
    fn open_at_once(&mut self, resource: u64, mode: u32) -> Option<(u64, usize)> {
        let b = self.buffers.get_mut(&resource)?.as_mut()?;
        if b.open.is_some() {
            return None; // `map` says so
        }
        let (at, open) = match mode {
            NO_OVERWRITE if b.grows => (b.own?, Open::Own),
            DISCARD if !b.grows && b.bytes <= SMALL => {
                let size = (b.bytes as u64).next_multiple_of(LINE);
                let (at, begins) = take(self.memory, &mut self.fresh, &mut self.open, size)?;
                (at, Open::Ours { at, begins })
            }
            _ => return None,
        };
        b.open = Some(open);
        Some((at, b.bytes))
    }
    /// What [`unmap`](Self::unmap) does with a buffer that [`open_at_once`](Self::open_at_once) opened, if there is room
    /// for the note at once. False: nothing has changed.
    fn close_at_once(&mut self, resource: u64) -> bool {
        if !self.reading.is_empty() {
            return false; // it may be one of those
        }
        let Some(Some(b)) = self.buffers.get_mut(&resource) else {
            return false;
        };
        match b.open {
            Some(Open::Ours { at, begins }) => {
                let Some(to) = self.notes.quick(5) else {
                    return false;
                };
                b.open = None;
                let bytes = b.bytes as u64;
                self.closed(begins);
                let words = [header(FILL, 5), resource, at, bytes, self.free_after()];
                // SAFETY: `quick` found room for the note, which has not been published.
                unsafe { to.cast::<[u64; 5]>().write(words) };
                true
            }
            Some(Open::Own) => {
                let Some(to) = self.notes.quick(2) else {
                    return false;
                };
                b.open = None;
                // SAFETY: as above.
                unsafe { to.cast::<[u64; 2]>().write([header(TOUCH, 2), resource]) };
                true
            }
            _ => false,
        }
    }
    /// `size` bytes in one piece, and their place in the ring of bytes.
    fn take(&mut self, size: u64) -> Option<(u64, u64)> {
        take(self.memory, &mut self.fresh, &mut self.open, size)
    }
    fn unmap(
        &mut self,
        n: usize,
        this: u64,
        resource: u64,
        part: u64,
    ) -> Result<Option<(Open, usize)>, u64> {
        // Reserve before closing. If full, the mapping must stay open while the turn is
        // released, or another thread's Unmap could free these bytes before their FILL.
        let b = self.buffers.get_mut(&resource).and_then(Option::as_mut);
        let closed = b.as_ref().and_then(|b| b.open.map(|open| (open, b.bytes)));
        match b.and_then(|b| b.open.map(|open| (b, open))) {
            Some((b, Open::Swap(at))) => {
                self.notes.note(SWAP, &[resource, at])?;
                b.rotation.as_mut().unwrap().swapped(self.notes.at);
                b.open = None;
            }
            Some((b, Open::Own)) => {
                self.notes.note(TOUCH, &[resource])?;
                b.open = None;
            }
            Some((b, Open::Ours { at, begins })) => {
                let to = self.notes.room(5)?;
                b.open = None;
                let bytes = b.bytes as u64;
                self.closed(begins);
                let words = [header(FILL, 5), resource, at, bytes, self.free_after()];
                // SAFETY: the entire note was reserved above and has not been published.
                unsafe { to.cast::<[u64; 5]>().write(words) };
                self.notes.added(5);
            }
            None => {
                self.notes.note(n as u64, &[this, resource, part])?;
                self.last
                    .entry(resource)
                    .or_default()
                    .parts
                    .insert(part as u32, self.notes.at);
            }
        }
        Ok(closed)
    }
    fn forget(&mut self, object: u64) {
        if let Some(Some(Rewritten {
            open: Some(Open::Ours { begins, .. }),
            ..
        })) = self.buffers.remove(&object)
        {
            self.closed(begins);
        }
        self.last.remove(&object);
        self.reading.retain(|&(r, _)| r != object);
    }
    fn closed(&mut self, begins: u64) {
        if self.open.last() == Some(&begins) {
            self.open.pop();
        } else {
            self.open.retain(|&b| b != begins);
        }
    }
    /// What is free once everything noted so far is done: up to the first piece that the game still writes to.
    fn free_after(&self) -> u64 {
        self.open.iter().copied().min().unwrap_or(self.fresh)
    }
}

// --- the thread that does it ---

/// Methods that notes other than [`Kind::Noted`] need.
struct Theirs {
    map: GuestFn,
    unmap: GuestFn,
    present: GuestFn,
}
fn theirs() -> &'static Theirs {
    static THEIRS: OnceLock<Theirs> = OnceLock::new();
    THEIRS.get_or_init(|| {
        let find = |wanted: fn(&Kind) -> bool| {
            let mut all = SLOTS.iter().filter_map(OnceLock::get);
            match all.find(|s| wanted(&s.kind)) {
                Some(slot) => slot.theirs,
                None => loud_stop("Direct3D without Map, Unmap or Present"),
            }
        };
        Theirs {
            map: find(|k| matches!(k, Kind::Map)),
            unmap: find(|k| matches!(k, Kind::Unmap)),
            present: find(|k| matches!(k, Kind::Present)),
        }
    })
}

thread_local! {
    /// On the thread that does it: the step of the picture that is being presented.
    static STEP: Cell<Option<u64>> = const { Cell::new(None) };
}
/// The step a picture shows, for Direct3D's question at every `Present`.
pub fn step() -> u64 {
    STEP.get().unwrap_or_else(|| steps::look().into())
}
/// Runs what Direct3D has to wait for. The thread without the turn just waits.
pub fn wait(work: &mut dyn FnMut()) {
    match STEP.get() {
        Some(_) => work(),
        None => blocking(&TURNS, work),
    }
}

/// Game code that Direct3D wants called, and its one argument: `AddRef` or `Release` of an object that the game had
/// attached to one that is gone now. That takes the turn, so the game's thread does it at the next `Present`.
static OWED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
/// Calls game code for Direct3D: see `GameSide::call`.
///
/// # Safety
/// As for `call_guest_at` on a game thread.
pub unsafe fn call_game(ctx: *mut GuestCtx, function: u64, arguments: &[u64]) -> u64 {
    match (STEP.get(), arguments) {
        // SAFETY: the caller's promise.
        (None, _) => unsafe { call_guest_at(ctx, function, arguments) },
        (Some(_), &[object]) => {
            let mut owed = OWED.lock().unwrap_or_else(PoisonError::into_inner);
            owed.push((function, object));
            0
        }
        _ => loud_stop("Direct3D calls the game from its own thread"),
    }
}

/// Rebuild the argument registers and, for a vertex buffer, the two stack arguments.
/// The pointer list and the two consecutive UINTs live in the note through the call.
///
/// # Safety
/// A complete compact note of the given shape. Keep both buffers live until the method returns.
#[inline]
unsafe fn unpack(op: u64, note: *const u64, ctx: &mut GuestCtx, stack: &mut [u64; 7]) {
    // SAFETY: the compact layouts in Writer::note_call, on this little-endian host.
    unsafe {
        ctx.rcx = note.add(1).read();
        let packed = note.add(2).read();
        ctx.rdx = u64::from(packed as u32);
        ctx.r8 = packed >> 32;
        ctx.rsp = note as u64;
        match op & !0xff {
            POINTER_LIST => ctx.r9 = note.add(3) as u64,
            INDEXED => ctx.r9 = note.add(3).read(),
            ONE_VERTEX => {
                ctx.r8 = 1;
                ctx.r9 = note.add(3) as u64;
                stack[5] = note.add(4) as u64;
                stack[6] = stack[5] + 4;
                ctx.rsp = stack.as_ptr() as u64;
            }
            _ => unreachable!("unknown compact note"),
        }
    }
}

/// Does one note and gives the place of the next.
///
/// # Safety
/// `at` is the place of a published note, and everything before it is done.
unsafe fn act(ring: &Ring, at: u64, ctx: &mut GuestCtx) -> u64 {
    // SAFETY: the caller's promise; every note was written by `note` with the words that are read here.
    unsafe {
        let note = ring.at(at);
        let head = note.read();
        let word = |i: usize| note.add(1 + i).read();
        match head & 0xffff {
            SKIP => {}
            FILL => {
                hn_d3d11::write_discard(word(0), word(1) as *const u8, word(2) as usize);
                FREE.0.store(word(3), Release);
            }
            TOUCH => hn_d3d11::touch_dynamic(word(0)),
            SWAP => hn_d3d11::swap_dynamic(word(0), word(1)),
            RELEASE => {
                plainly(self::slot(word(1) as usize).theirs, &[word(0)]);
                FREE.0.store(word(2), Release);
            }
            PRESENT => {
                STEP.set(Some(word(3)));
                plainly(theirs().present, &[word(0), word(1), word(2)]);
            }
            op if op >= POINTER_LIST => {
                let mut stack = [0; 7];
                unpack(op, note, ctx, &mut stack);
                (slot((op & 0xff) as usize).theirs)(ctx);
            }
            n => {
                let slot = slot(n as usize);
                let arguments = match slot.kind {
                    Kind::Noted(m) => m.arguments,
                    _ => 3, // Unmap of something that hn-d3d11 mapped
                };
                registers(ctx, note, arguments);
                (slot.theirs)(ctx);
            }
        }
        at + (head >> 16)
    }
}

fn run(ring: &'static Ring) {
    hn_turn::adopt_thread();
    STEP.set(Some(0));
    let mut ctx = GuestCtx::new();
    let (mut at, mut told) = (0, 0);
    loop {
        let head = ring.more(at);
        objc2::rc::autoreleasepool(|_| {
            while at < head {
                // SAFETY: published notes, one after the other.
                at = unsafe { act(ring, at, &mut ctx) };
                if at - told >= TELL_EVERY || at >= ring.wanted.load(Relaxed) {
                    told = at;
                    ring.tell(at);
                }
            }
        });
        told = at;
        ring.tell(at);
    }
}

static RING: OnceLock<&'static Ring> = OnceLock::new();

/// Before the program ends: what is published is done. Up to 511 words noted after the last publish (a `Present` is one)
/// are not waited for, which is harmless at the end of a match. An engine that does not end in time may go on noting, so
/// this waits for a while only.
pub fn finish_notes() {
    let Some(ring) = RING.get() else { return };
    let (end, began) = (ring.head.0.load(Acquire), Instant::now());
    while !ring.is_done(end) && began.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Before the first call of a method, with the turn.
pub fn start() -> HostResult<()> {
    let memory = Windows
        .allocate(None, MEMORY, Protection::ReadWrite)?
        .address;
    let ring = *RING.get_or_init(|| Ring::new(NOTES));
    // The other work that needs no turn: the engine unpacks its files and decodes its sounds beside the rest.
    hn_mcc::off_turn::install(hn_turn::outside);
    hn_win32::copy_outside();
    let new = WithTurn(UnsafeCell::new(Side {
        notes: Writer::new(ring),
        memory,
        fresh: 0,
        open: Vec::new(),
        buffers: HashMap::default(),
        last: HashMap::default(),
        reading: vec![],
        presented: 0,
    }));
    if SIDE.set(new).is_err() {
        return Err(HostError("Direct3D has a thread of its own already".into()));
    }
    let thread = std::thread::Builder::new().name("Direct3D".into());
    thread
        .spawn(move || run(ring))
        .map(drop)
        .map_err(|e| HostError(format!("no thread for Direct3D: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(rcx: u64, rdx: u64, r8: u64, r9: u64, stack: &[u64]) -> GuestCtx {
        let mut ctx = GuestCtx::new();
        (ctx.rcx, ctx.rdx, ctx.r8, ctx.r9) = (rcx, rdx, r8, r9);
        ctx.rsp = stack.as_ptr() as u64;
        ctx
    }
    fn noted(name: &str) -> &'static Noted {
        let mut all = STAGES.iter().chain(&OTHERS);
        all.find(|n| n.name == name).unwrap()
    }

    #[test]
    fn notes_arrive_whole_and_in_order_through_a_small_ring() {
        const ALL: u64 = 300_000;
        let ring = Ring::new(4096);
        // The reader begins once the ring is full, so that this happens on a busy Mac as well.
        static FULL: AtomicBool = AtomicBool::new(false);
        let reader = std::thread::spawn(move || {
            while !FULL.load(Acquire) {
                std::thread::yield_now();
            }
            let (mut at, mut wanted) = (0, 0);
            while wanted < ALL {
                let head = ring.more(at);
                while at < head {
                    // SAFETY: a published note, and nobody writes there before `tell`.
                    let note = |i| unsafe { ring.at(at).add(i).read() };
                    let (what, words) = (note(0) & 0xffff, note(0) >> 16);
                    if what != SKIP {
                        assert_eq!((what, words), (wanted % 100, 2 + wanted % 37));
                        for i in 1..words {
                            assert_eq!(note(i as usize), wanted * 1000 + i);
                        }
                        wanted += 1;
                    }
                    at += words;
                }
                ring.tell(at);
            }
            at
        });
        let mut notes = Writer::new(ring);
        let mut full = 0;
        for n in 0..ALL {
            let words: Vec<u64> = (1..2 + n % 37).map(|i| n * 1000 + i).collect();
            while let Err(place) = notes.note(n % 100, &words) {
                full += 1;
                FULL.store(true, Release);
                ring.wait(place);
            }
        }
        notes.publish();
        ring.wait(notes.at);
        assert!(ring.is_done(notes.at));
        assert_eq!(reader.join().unwrap(), notes.at);
        assert!(full > 0, "the ring was never full");
    }

    #[test]
    fn a_note_holds_the_arguments_and_its_own_copy_of_the_arrays() {
        let ring = Ring::new(256);
        let mut notes = Writer::new(ring);
        let mut buffers = [71u64, 72, 73];
        let (mut strides, mut offsets) = ([16u32, 32, 48], [0u32, 4, 8]);
        // The return address, room for four registers, then the fifth and sixth argument.
        let stack = [
            1,
            0,
            0,
            0,
            0,
            strides.as_ptr() as u64,
            offsets.as_ptr() as u64,
        ];
        // The upper half of a register that holds a 32-bit argument may be anything.
        let ctx = game(5, 1, 3 | 9 << 32, buffers.as_ptr() as u64, &stack);
        let m = noted("IASetVertexBuffers");
        // SAFETY: the arguments are laid out as the method's.
        unsafe { notes.note_call(7, m, &ctx) }.unwrap();
        (buffers, strides, offsets) = ([0; 3], [0; 3], [0; 3]);
        assert_eq!((buffers[0], strides[0], offsets[0]), (0, 0, 0));
        let mut back = GuestCtx::new();
        // SAFETY: the note that was just written.
        unsafe {
            assert_eq!(ring.at(0).read() & 0xffff, 7);
            registers(&mut back, ring.at(0), m.arguments);
            assert_eq!((back.rcx, back.rdx, back.r8 as u32), (5, 1, 3));
            assert_eq!((back.r9 as *const [u64; 3]).read(), [71, 72, 73]);
            assert_eq!((argument(&back, 4) as *const [u32; 3]).read(), [16, 32, 48]);
            assert_eq!((argument(&back, 5) as *const [u32; 3]).read(), [0, 4, 8]);
        }
        // The header, six arguments, and the arrays, each on whole words.
        assert_eq!(notes.at, 1 + 6 + 3 + 2 + 2);
    }

    #[test]
    fn compact_calls_keep_arrays_and_signed_base_after_wrap() {
        let ring = Ring::new(512);
        let mut writer = Writer::new(ring);
        let mut back = GuestCtx::new();
        let mut stack = [0; 7];
        for (name, shape, count) in [
            ("VSSetConstantBuffers", POINTER_LIST, 1),
            ("PSSetConstantBuffers", POINTER_LIST, 14),
            ("PSSetShaderResources", POINTER_LIST, 128),
            ("IASetVertexBuffers", ONE_VERTEX, 1),
            ("DrawIndexed", INDEXED, 101),
        ] {
            let mut pointers =
                std::array::from_fn::<_, 128, _>(|i| 0xabcd_0000_0000_0000u64 + i as u64);
            let (mut stride, mut offset) = (24u32, 0x8000_0123u32);
            let guest_stack = [
                0,
                0,
                0,
                0,
                0,
                &raw mut stride as u64,
                &raw mut offset as u64,
            ];
            let last = if shape == INDEXED {
                (-13i32) as u64
            } else {
                pointers.as_ptr() as u64
            };
            let ctx = game(
                0x1_0000_0000,
                0x1_0000_0003,
                (4u64 << 32) | count,
                last,
                &guest_stack,
            );
            writer.at = 510;
            writer.tail = 510;
            // SAFETY: the arrays above contain every element of the requested signatures.
            unsafe { writer.note_call(86, noted(name), &ctx) }.unwrap();
            let expected = pointers;
            pointers.fill(0);
            (stride, offset) = (0, 0);
            assert_eq!((pointers[0], stride, offset), (0, 0, 0));
            // SAFETY: the writer skipped two words and began the complete note at 512.
            unsafe {
                assert_eq!(ring.at(510).read(), header(SKIP, 2));
                let op = ring.at(512).read() & 0xffff;
                assert_eq!(op, shape | 86);
                unpack(op, ring.at(512), &mut back, &mut stack);
                assert_eq!((back.rcx, back.rdx, back.r8), (ctx.rcx, 3, count));
                if shape == INDEXED {
                    assert_eq!(back.r9 as i32, -13);
                } else {
                    assert_eq!(
                        std::slice::from_raw_parts(back.r9 as *const u64, count as usize),
                        &expected[..count as usize]
                    );
                }
                if shape == ONE_VERTEX {
                    assert_eq!((argument(&back, 4) as *const u32).read(), 24);
                    assert_eq!((argument(&back, 5) as *const u32).read(), 0x8000_0123);
                }
            }
        }
    }

    #[test]
    fn redundant_constant_binds_obey_stage_range_reset_and_retry() {
        let ring = Ring::new(32);
        let mut writer = Writer::new(ring);
        let buffers = [0x1234_0000u64, 0x1234_0040];
        let single = game(5, 2, 1, buffers.as_ptr() as u64, &[]);
        let both = game(5, 2, 2, buffers.as_ptr() as u64, &[]);
        let null = game(5, 2, 1, 0, &[]);
        let bind = |w: &mut Writer, name, ctx: &GuestCtx| {
            // SAFETY: one or two valid pointers, or a null array, as requested.
            unsafe { w.note_call(1, noted(name), ctx) }
        };
        let vs = "VSSetConstantBuffers";
        bind(&mut writer, vs, &single).unwrap();
        bind(&mut writer, vs, &single).unwrap();
        bind(&mut writer, "PSSetConstantBuffers", &single).unwrap();
        assert_eq!(writer.at, 8);
        bind(&mut writer, vs, &both).unwrap();
        bind(&mut writer, vs, &single).unwrap();
        assert_eq!(writer.at, 17);
        bind(&mut writer, vs, &null).unwrap();
        bind(&mut writer, vs, &single).unwrap();
        assert_eq!(writer.at, 26);
        bind(&mut writer, "ClearState", &single).unwrap();
        bind(&mut writer, vs, &single).unwrap();
        assert_eq!(writer.at, 32);
        let ps = "PSSetConstantBuffers";
        assert_eq!(bind(&mut writer, ps, &single), Err(4));
        ring.tell(32);
        bind(&mut writer, ps, &single).unwrap();
        assert_eq!(writer.at, 36);
    }

    #[test]
    fn only_no_overwrite_can_supply_the_permanent_address() {
        unsafe extern "C-unwind" fn stub(ctx: *mut GuestCtx) {
            // SAFETY: permanent supplies the output and registers. A discard page is transient.
            unsafe {
                let out = argument(ctx, 5) as *mut u64;
                out.write(if argument(ctx, 3) == u64::from(NO_OVERWRITE) {
                    0x20000
                } else {
                    0x30000
                });
            }
        }
        unsafe extern "C-unwind" fn nothing(_: *mut GuestCtx) {}
        let methods = Theirs {
            map: stub,
            unmap: nothing,
            present: nothing,
        };
        // SAFETY: the stubs do not dereference the dummy context or resource.
        assert_eq!(unsafe { permanent(&methods, 1, 2) }, 0x20000);
    }

    #[test]
    fn full_note_ring_keeps_discard_storage_pinned_until_retry() {
        let ring = Ring::new(16);
        let mut side = Side {
            notes: Writer::new(ring),
            memory: 0x10000,
            fresh: 0,
            open: Vec::new(),
            buffers: HashMap::default(),
            last: HashMap::default(),
            reading: vec![],
            presented: 0,
        };
        side.buffers.insert(
            5,
            Some(Rewritten {
                bytes: 64,
                own: None,
                rotation: None,
                grows: false,
                open: None,
            }),
        );
        assert_eq!(side.open_at_once(5, DISCARD), Some((0x10000, 64)));
        side.notes.note(1, &[0; 7]).unwrap();
        side.notes.note(2, &[0; 7]).unwrap();
        assert!(matches!(side.unmap(7, 2, 5, 0), Err(5)));
        assert_eq!(side.free_after(), 0);
        ring.tell(16);
        side.unmap(7, 2, 5, 0).unwrap();
        assert_eq!(side.free_after(), 64);
        // SAFETY: just written, no reader.
        assert_eq!(
            unsafe { ring.at(16).cast::<[u64; 5]>().read() },
            [header(FILL, 5), 5, 0x10000, 64, 64]
        );
        assert_eq!(side.open_at_once(5, NO_OVERWRITE), None);
        // Release instead of Unmap must not pin this piece forever.
        assert!(side.open_at_once(5, DISCARD).is_some());
        assert_eq!(side.free_after(), 64);
        side.forget(5);
        assert_eq!(side.free_after(), 128);
    }

    #[test]
    fn three_private_blocks_only_wait_for_the_oldest_swap() {
        let ring = Ring::new(256);
        let mut notes = Writer::new(ring);
        let mut rotation = Rotation::new([1, 2, 3]);
        for expected in [2, 3] {
            assert_eq!(rotation.next(ring), Ok(expected));
            notes.note(SWAP, &[7, expected]).unwrap();
            rotation.swapped(notes.at);
        }
        assert_eq!(rotation.next(ring), Err(3));
        ring.tell(3);
        assert_eq!(rotation.next(ring), Ok(1));
        assert!(!ring.is_done(notes.at));
    }

    /// The only test with a side of the program's own, which is there once.
    #[test]
    fn a_short_way_leaves_the_same_notes_as_the_long_one() {
        const OP: usize = 7;
        hn_turn::adopt_thread();
        TURNS.enter();
        let empty = || Side {
            notes: Writer::new(Ring::new(256)),
            memory: 0x10_0000,
            fresh: 0,
            open: Vec::new(),
            buffers: HashMap::default(),
            last: HashMap::default(),
            reading: vec![],
            presented: 0,
        };
        assert!(SIDE.set(WithTurn(UnsafeCell::new(empty()))).is_ok());
        let mut long = Writer::new(Ring::new(256));
        // SAFETY: read below what was written.
        let words =
            |w: &Writer| -> Vec<u64> { (0..w.at).map(|i| unsafe { *w.ring.at(i) }).collect() };
        let same = |long: &Writer| side(|s| assert_eq!(words(&s.notes), words(long)));

        let array: [u64; 8] = std::array::from_fn(|i| 0x7000 + i as u64);
        let numbers = [0x1111_u32, 0x2222];
        let place = |p: *const u64| p as u64;
        let (strides, offsets) = (&raw const numbers[0] as u64, &raw const numbers[1] as u64);
        let mut out = [0u64; 2];
        let stack = [1, 0, 0, 0, 0, strides, offsets];
        let top = 0xffff_ffff_0000_0000;
        type Way = unsafe fn(*mut GuestCtx, usize) -> bool;
        let ways: [(&str, Way, [u64; 4]); 13] = [
            ("IASetInputLayout", short_plain::<2>, [5, 6 | top, 7, 8]),
            (
                "OMSetDepthStencilState",
                short_plain::<3>,
                [5, 6, 7 | top, 8],
            ),
            ("PSSetShader", short_plain::<4>, [5, 6, 7, 8 | top]),
            ("DrawIndexed", short_indexed, [5, 6 | top, 7 | top, 8 | top]),
            (
                "PSSetShaderResources",
                short_list,
                [5, 3 | top, 8 | top, place(&array[0])],
            ),
            ("PSSetSamplers", short_list, [5, 0, 1, place(&array[2])]),
            (
                "VSSetConstantBuffers",
                short_constants::<0>,
                [5, 2 | top, 1 | top, place(&array[0])],
            ),
            (
                "PSSetConstantBuffers",
                short_constants::<1>,
                [5, 2, 1, place(&array[0])],
            ),
            // Bound already, so no note. Then another buffer, and the first again.
            (
                "PSSetConstantBuffers",
                short_constants::<1>,
                [5, 2, 1, place(&array[0])],
            ),
            (
                "PSSetConstantBuffers",
                short_constants::<1>,
                [5, 2, 1, place(&array[1])],
            ),
            (
                "PSSetConstantBuffers",
                short_constants::<1>,
                [5, 2, 1, place(&array[0])],
            ),
            (
                "IASetVertexBuffers",
                short_vertices,
                [5, 3 | top, 1 | top, place(&array[4])],
            ),
            ("IASetIndexBuffer", short_plain::<4>, [5, 6, 7, 8]),
        ];
        for (name, way, [rcx, rdx, r8, r9]) in ways {
            let mut ctx = game(rcx, rdx, r8, r9, &stack);
            // SAFETY: registers, stack and arrays as the method's, with the turn.
            unsafe {
                long.note_call(OP, noted(name), &ctx).unwrap();
                assert!(way(&mut ctx, OP), "{name}");
            }
            assert_eq!(
                ctx.rsp,
                stack.as_ptr() as u64 + 8,
                "{name} took its return address off"
            );
            same(&long);
        }
        // What is not usual is left to the long way, and nothing has changed.
        let unusual: [(&str, Way, [u64; 4]); 6] = [
            ("no array", short_list, [5, 0, 1, 0]),
            ("an empty one", short_list, [5, 0, 0, place(&array[0])]),
            ("a place that cannot be", short_list, [5, 0, 1, 0x10]),
            (
                "two at once",
                short_constants::<0>,
                [5, 0, 2, place(&array[0])],
            ),
            (
                "no such place",
                short_constants::<0>,
                [5, 14, 1, place(&array[0])],
            ),
            ("no buffers", short_vertices, [5, 0, 1, 0]),
        ];
        for (name, way, [rcx, rdx, r8, r9]) in unusual {
            let mut ctx = game(rcx, rdx, r8, r9, &stack);
            // SAFETY: as above.
            assert!(!unsafe { way(&mut ctx, OP) }, "{name}");
            assert_eq!(ctx.rsp, stack.as_ptr() as u64, "{name}");
            same(&long);
        }

        // A buffer that is written anew, by both ways.
        let buffer = |grows: bool| Rewritten {
            bytes: 100,
            own: grows.then_some(0x9000),
            rotation: None,
            grows,
            open: None,
        };
        let mut other = empty();
        let fill = |s: &mut Side| {
            s.notes = Writer::new(Ring::new(256));
            s.buffers.insert(21, Some(buffer(false)));
            s.buffers.insert(22, Some(buffer(true)));
        };
        fill(&mut other);
        side(fill);
        let map_stack = [1, 0, 0, 0, 0, 0, out.as_mut_ptr() as u64];
        for (resource, mode) in [(21, DISCARD), (22, NO_OVERWRITE), (21, DISCARD)] {
            let mut ctx = game(5, resource, 0, mode.into(), &map_stack);
            // SAFETY: as above, with room for the answer.
            assert!(unsafe { short_map(&mut ctx, OP) });
            let (at, bytes) = other.open_at_once(resource, mode).unwrap();
            // SAFETY: written by the short way just now.
            let told = unsafe { (&raw const out).read_volatile() };
            assert_eq!(
                (told, ctx.rax),
                ([at, bytes as u64 | (bytes as u64) << 32], 0)
            );
            let mut again = game(5, resource, 0, mode.into(), &map_stack);
            // SAFETY: as above.
            assert!(!unsafe { short_map(&mut again, OP) }, "it is open");
            let mut ctx = game(5, resource, 0, 0, &stack);
            // A staging texture that is being read may be the one, so the long way looks.
            side(|s| s.reading.push((99, 0)));
            // SAFETY: as above.
            assert!(!unsafe { short_unmap(&mut ctx, OP) });
            side(|s| s.reading.clear());
            // SAFETY: as above.
            assert!(unsafe { short_unmap(&mut ctx, OP) });
            other.unmap(OP, 5, resource, 0).unwrap();
            same(&other.notes);
            side(|s| {
                assert_eq!((s.free_after(), s.open.len()), (other.free_after(), 0));
                assert!(!s.close_at_once(resource), "closed already");
            });
        }

        // No room: at the end of the ring, behind a reader that has not come this far, and when it is time to tell it.
        let mut w = Writer::new(Ring::new(1024));
        (w.at, w.published, w.tail) = (1020, 1020, 1020);
        assert!(w.quick(5).is_none() && w.quick(4).is_some() && w.at == 1024);
        (w.at, w.published, w.tail) = (1030, 1030, 8);
        assert!(w.quick(3).is_none() && w.quick(2).is_some() && w.at == 1032);
        (w.at, w.published, w.tail) = (TELL_EVERY - 4, 0, 0);
        assert!(w.quick(4).is_none() && w.quick(3).is_some() && w.at == TELL_EVERY - 1);
        TURNS.leave();
    }

    #[test]
    fn copying_a_different_part_does_not_delay_a_read() {
        let mut last = Last {
            all: 10,
            ..Last::default()
        };
        last.parts.insert(5, 21);
        assert_eq!(last.at(0), 10);
        assert_eq!(last.at(5), 21);
        last.all = 30;
        assert_eq!(last.at(5), 30);
    }

    #[test]
    fn a_float_comes_from_its_own_register() {
        let ring = Ring::new(256);
        let mut notes = Writer::new(ring);
        let stack = [1, 0, 0, 0, 0, 9];
        let mut ctx = game(5, 6, 3, 0xdead, &stack);
        ctx.xmm[3].0[0] = u64::from(0.25f32.to_bits());
        let m = noted("ClearDepthStencilView");
        let mut back = GuestCtx::new();
        // SAFETY: the arguments are laid out as the method's, and the note was just written.
        unsafe {
            notes.note_call(1, m, &ctx).unwrap();
            registers(&mut back, ring.at(0), m.arguments);
            assert_eq!(f32::from_bits(back.xmm[3].0[0] as u32), 0.25);
            assert_eq!((back.r8, argument(&back, 4)), (3, 9));
        }
    }

    #[test]
    fn no_array_is_copied_for_null_or_leave_as_it_is() {
        const LEAVE: u64 = u32::MAX as u64;
        let ring = Ring::new(256);
        let mut notes = Writer::new(ring);
        // A real array all the same, so that no mistake here can read where nothing is.
        let array = [7u64; 8];
        let place = array.as_ptr() as u64;
        // The return address, room for four registers, then the fifth to eighth argument.
        let stack = [1, 0, 0, 0, 0, 0, LEAVE, place, place];
        let m = noted("OMSetRenderTargetsAndUnorderedAccessViews");
        assert_eq!(1 + 4 + (m.arguments - 4), stack.len());
        let ctx = game(5, LEAVE, place, 0, &stack);
        // SAFETY: the arguments are laid out as the method's.
        unsafe { notes.note_call(1, m, &ctx) }.unwrap();
        assert_eq!(notes.at, 1 + 8);
        let ctx = game(5, 0, 8, 0, &stack);
        // SAFETY: as above.
        unsafe { notes.note_call(1, noted("PSSetShaderResources"), &ctx) }.unwrap();
        assert_eq!(notes.at, 1 + 8 + 1 + 4);
    }

    /// The first is what a wrong test once gave `note_call`, which read there. Now it stops and names the method.
    #[test]
    fn what_cannot_be_an_array_is_not_read() {
        for (place, many, may) in [
            (0x10, 16, false),
            (0xffff, 1, false),
            (0x1_0000, 1, true),
            (0x7000_0000_0000, 128, true),
            (0x7000_0000_0000, 129, false),
            (0x10, 0, true),
        ] {
            assert_eq!(may_be_an_array(place, many), may, "{many} at {place:#x}");
        }
    }

    #[test]
    fn constants_are_free_only_when_nobody_writes_them_any_more() {
        let mut side = Side {
            notes: Writer::new(Ring::new(256)),
            memory: 0,
            fresh: 0,
            open: Vec::new(),
            buffers: HashMap::default(),
            last: HashMap::default(),
            reading: vec![],
            presented: 0,
        };
        for resource in [1, 2] {
            let (at, begins) = side.take(4096).unwrap();
            let new = Rewritten {
                bytes: 4090,
                own: None,
                rotation: None,
                grows: false,
                open: Some(Open::Ours { at, begins }),
            };
            side.buffers.insert(resource, Some(new));
        }
        // The second one first: the first is still being written.
        assert!(matches!(
            side.unmap(1, 2, 2, 0).unwrap(),
            Some((Open::Ours { at: 4096, .. }, 4090))
        ));
        assert_eq!(side.free_after(), 0);
        assert!(side.unmap(1, 2, 2, 0).unwrap().is_none(), "closed already");
        assert!(side.unmap(1, 2, 1, 0).unwrap().is_some());
        assert_eq!(side.free_after(), 8192);
        assert!(side.unmap(1, 2, 3, 0).unwrap().is_none(), "never mapped");
        // Nothing has been freed, so no more than all of it, and no piece goes over the end.
        side.fresh = MEMORY - 64;
        assert!(side.take(128).is_none());
        assert_eq!(side.take(64), Some((MEMORY - 64, MEMORY - 64)));
        assert!(side.take(64).is_none());
    }

    #[test]
    fn every_method_of_direct3d_has_its_kind() {
        let all: Vec<_> = hn_d3d11::com::tables().into_iter().flatten().collect();
        for noted in STAGES.iter().chain(&OTHERS) {
            let name = format!("ID3D11DeviceContext::{}", noted.name);
            assert!(all.iter().any(|&(n, _)| n == name), "{name}");
            assert!(matches!(kind(&name), Some(Kind::Noted(n)) if n.name == noted.name));
            assert!(noted.arguments <= MOST_ARGUMENTS);
            for &(i, _, many) in noted.arrays {
                assert!(i < noted.arguments, "{name}");
                assert!(!matches!(many, Many::Argument(n) if n >= noted.arguments));
            }
        }
        let of = |name: &str| kind(name);
        // What gives the game an answer has to wait, unless the answer cannot depend on the notes.
        for (name, _) in &all {
            let Some(method) = name.strip_prefix("ID3D11DeviceContext::") else {
                continue;
            };
            let asks = method.contains("Get") || method.starts_with("UpdateSub");
            let harmless = ["GetDevice", "GetType", "GetContextFlags", "GetPrivateData"];
            if asks && method != "GetData" && !harmless.contains(&method) {
                assert!(matches!(of(name), Some(Kind::Answers)), "{name}");
            }
        }
        assert!(matches!(
            of("ID3D11DeviceContext::GetData"),
            Some(Kind::GetData)
        ));
        assert!(matches!(of("IDXGISwapChain::Present"), Some(Kind::Present)));
        assert!(matches!(
            of("IDXGISwapChain::ResizeBuffers"),
            Some(Kind::Answers)
        ));
        assert!(matches!(of("ID3D11Buffer::Release"), Some(Kind::Release)));
        assert!(of("ID3D11DeviceContext::Release").is_none());
        assert!(of("ID3D11Device::CreateBuffer").is_none());
        let places = all.iter().filter(|(n, done)| *done && of(n).is_some());
        assert!(places.count() <= MOST);
        // Every object whose last `Release` becomes a note has its own `AddRef` in the table before it.
        unsafe extern "C-unwind" fn nothing(_: *mut GuestCtx) {}
        for (name, _) in &all {
            let found = add_ref(name, nothing).is_some();
            assert!(found || !matches!(of(name), Some(Kind::Release)), "{name}");
        }
    }
}

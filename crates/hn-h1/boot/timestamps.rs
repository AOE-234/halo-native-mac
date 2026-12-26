//! Classic renderers allocate timestamp (2), disjoint (3), and statistics
//! (4) query pools. Statistics objects support lifetime and descriptor calls.
//! Stop at actual statistics collection until the encoder exposes counters.
//!
//! A timestamp is the GPU's own clock, read when the game asks for one, without
//! waiting for anything: not for the GPU, and not for the screen. So it says when
//! the work was handed over, not when the GPU was done with it, and the disjoint
//! query around it says so: `Disjoint` is TRUE, which Direct3D allows at any time
//! and which tells the game not to work with these numbers. Halo 4 and Groundhog
//! get the same answer (`hn-h4/src/timers.rs`). In recorded matches neither
//! engine has ever started one of these timers; both only make them.
use hn_abi::{
    GuestCtx, GuestFn, HostError, HostFunction, HostResult, ImageLoader, Win32Host, finish,
    host_fn, host_table, loud_stop, memory::Protection,
};
use hn_d3d11::Direct3D;
use hn_image::Loader;
use hn_win32::Windows;
use objc2_metal::MTLDevice;
use std::{
    collections::BTreeMap,
    ptr::NonNull,
    sync::{Mutex, OnceLock},
};
/// `sampleTimestamps` counts nanoseconds. (`queryTimestampFrequency` is about another
/// count, the one of Metal 4's counter heaps.)
const FREQUENCY: u64 = 1_000_000_000;
struct Clock {
    table: u64,
}
struct Timer {
    refs: u32,
    kind: u32,
    /// Between Begin and End. Only a disjoint query has a Begin.
    open: bool,
    result: Option<[u64; 2]>,
}
static CLOCK: OnceLock<Clock> = OnceLock::new();
static QUERIES: Mutex<BTreeMap<u64, Timer>> = Mutex::new(BTreeMap::new());
static ORIGINAL: [OnceLock<GuestFn>; 4] = [const { OnceLock::new() }; 4];
fn clock() -> &'static Clock {
    CLOCK.get().unwrap_or_else(|| loud_stop("no GPU clock"))
}
/// The GPU's clock now. Waits for nothing.
fn sample() -> u64 {
    let dev = hn_metal::device().unwrap_or_else(|e| loud_stop(&e));
    let (mut cpu, mut gpu) = (0, 0);
    // SAFETY: two distinct words filled immediately by Metal.
    unsafe {
        dev.sampleTimestamps_gpuTimestamp(NonNull::from(&mut cpu), NonNull::from(&mut gpu));
    }
    gpu
}
/// Whether a query is one of ours: every object starts with the address of its methods.
///
/// # Safety
/// `query` is null or a living COM object.
unsafe fn is_ours(query: u64) -> bool {
    // SAFETY: the caller's promise.
    query != 0
        && CLOCK
            .get()
            .is_some_and(|c| unsafe { *(query as *const u64) } == c.table)
}
fn timed<T>(address: u64, work: impl FnOnce(&mut Timer) -> T) -> T {
    let mut all = QUERIES.lock().unwrap_or_else(|p| p.into_inner());
    work(
        all.get_mut(&address)
            .unwrap_or_else(|| loud_stop("released GPU query")),
    )
}
host_fn! {fn AddRef(this:u64)->u32{timed(this,|q|{q.refs+=1;q.refs})}}
host_fn! {fn Release(this:u64)->u32{
    let n=timed(this,|q|{q.refs-=1;q.refs});
    if n==0{
        QUERIES.lock().unwrap_or_else(|p|p.into_inner()).remove(&this);
        Windows.free(this).unwrap_or_else(|e|loud_stop(&e.0));
    }
    n
}}
host_fn! {fn GetDataSize(this:u64)->u32{timed(this,|q|match q.kind {2=>8,3=>16,4=>88,_=>loud_stop("unknown GPU query kind")})}}
host_fn! {fn GetDesc(this:u64,out:*mut [u32;2]){
    if !out.is_null(){unsafe{out.write_unaligned(timed(this,|q|[q.kind,0]))};}
}}
/// Once Direct3D is there, because its device has the clock.
pub fn install(_: &'static Direct3D) -> HostResult<()> {
    make()
}
fn make() -> HostResult<()> {
    let mut methods=host_table!{"ID3D11Query":;unfinished:QueryInterface,AddRef,Release,GetDevice,GetPrivateData,SetPrivateData,SetPrivateDataInterface,GetDataSize,GetDesc}.to_vec();
    for f in host_table! {"ID3D11Query":AddRef,Release,GetDataSize,GetDesc} {
        let entry = methods
            .iter_mut()
            .find(|m| m.name == f.name)
            .ok_or_else(|| HostError("missing query method".into()))?;
        *entry = *f;
    }
    let table = Windows
        .allocate(None, methods.len() as u64 * 8, Protection::ReadWrite)?
        .address;
    for (i, m) in methods.iter().enumerate() {
        unsafe {
            (table as *mut u64).add(i).write(Loader.address_of(m));
        }
    }
    CLOCK
        .set(Clock { table })
        .map_err(|_| HostError("duplicate GPU clock".into()))
}
fn create(kind: u32, out: u64) -> u32 {
    if out == 0 {
        return 1;
    } // D3D11 validation only
    let at = Windows
        .allocate(None, 8, Protection::ReadWrite)
        .unwrap_or_else(|e| loud_stop(&e.0))
        .address;
    unsafe {
        (at as *mut u64).write(clock().table);
        (out as *mut u64).write_unaligned(at);
    }
    QUERIES.lock().unwrap_or_else(|p| p.into_inner()).insert(
        at,
        Timer {
            refs: 1,
            kind,
            open: false,
            result: None,
        },
    );
    0
}
fn end(q: &mut Timer) {
    q.result = Some(match q.kind {
        2 => [sample(), 0],
        _ if !std::mem::take(&mut q.open) => loud_stop("GPU disjoint End without Begin"),
        // `Frequency`, then `Disjoint`.
        _ => [FREQUENCY, 1],
    });
}
unsafe extern "C-unwind" fn redirect<const I: usize>(ctx: *mut GuestCtx) {
    // SAFETY: the unchanged frame of CreateQuery, Begin, End or GetData.
    let (arg, out, len) = unsafe { ((*ctx).rdx, (*ctx).r8, (*ctx).r9 as u32) };
    if I == 0 && arg != 0 {
        let [kind, flags] = unsafe { (arg as *const [u32; 2]).read_unaligned() };
        if matches!(kind, 2..=4) {
            let status = if flags == 0 {
                create(kind, out)
            } else {
                0x80070057
            };
            return unsafe { finish(ctx, status) };
        }
    // SAFETY: the game gives a living query or null.
    } else if I != 0 && unsafe { is_ours(arg) } {
        if timed(arg, |q| q.kind == 4) {
            loud_stop("D3D11_QUERY_PIPELINE_STATISTICS: Metal stage counters unavailable");
        }
        let answer = match I {
            1 => {
                timed(arg, |q| {
                    if q.kind != 3 || std::mem::replace(&mut q.open, true) {
                        loud_stop("invalid GPU query Begin");
                    }
                    q.result = None;
                });
                0u32
            }
            2 => {
                timed(arg, end);
                0
            }
            _ => timed(arg, |q| {
                let size = if q.kind == 2 { 8 } else { 16 };
                if out == 0 && len != 0 || out != 0 && len != size {
                    return 0x80070057;
                }
                let Some(data) = q.result else {
                    return 1;
                };
                if out != 0 {
                    unsafe {
                        (out as *mut u8)
                            .copy_from_nonoverlapping(data.as_ptr().cast(), size as usize);
                    }
                }
                0
            }),
        };
        return unsafe { finish(ctx, answer) };
    }
    unsafe {
        ORIGINAL[I]
            .get()
            .unwrap_or_else(|| loud_stop("unbound query operation"))(ctx)
    }
}
pub fn bind(f: &HostFunction) -> HostFunction {
    let (i, call): (usize, GuestFn) = match f.name {
        "ID3D11Device::CreateQuery" => (0, redirect::<0>),
        "ID3D11DeviceContext::Begin" => (1, redirect::<1>),
        "ID3D11DeviceContext::End" => (2, redirect::<2>),
        "ID3D11DeviceContext::GetData" => (3, redirect::<3>),
        _ => return *f,
    };
    ORIGINAL[i].get_or_init(|| f.call);
    HostFunction { call, ..*f }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const TICKS: u32 = 2;
    const DISJOINT: u32 = 3;

    unsafe extern "C-unwind" fn direct3d(ctx: *mut GuestCtx) {
        // SAFETY: the registers of the test.
        unsafe { finish(ctx, 77u32) }
    }

    #[test]
    fn a_timer_answers_at_once_and_warns_about_it() {
        make().expect("a clock");
        let names = ["ID3D11Device::CreateQuery", "ID3D11DeviceContext::Begin"];
        let more = ["ID3D11DeviceContext::End", "ID3D11DeviceContext::GetData"];
        let [create, begin, end, data] = [names, more]
            .concat()
            .try_into()
            .map(|n: [_; 4]| {
                n.map(|name| {
                    let theirs = HostFunction {
                        dll: "d3d11.dll",
                        name,
                        call: direct3d,
                        finished: true,
                    };
                    bind(&theirs).call
                })
            })
            .expect("four");
        let mut stack = vec![0u64; 64];
        let mut ctx = GuestCtx::new();
        ctx.rsp = &raw mut stack[32] as u64;
        let mut call = |f: GuestFn, args: &[u64]| {
            // SAFETY: a stack with room, and the arguments that the function takes.
            unsafe { hn_abi::call_guest(&mut ctx, f, args) as u32 }
        };
        let mut make = |kind: u32| {
            let (description, mut query) = ([kind, 0], 0u64);
            let args = [1, description.as_ptr() as u64, &raw mut query as u64];
            assert_eq!(call(create, &args), 0);
            query
        };
        let (around, first, second) = (make(DISJOINT), make(TICKS), make(TICKS));
        let mut read = [0u64; 2];
        let place = &raw mut read as u64;
        // Nothing has ended yet.
        assert_eq!(call(data, &[1, first, place, 8]), 1);

        let began = Instant::now();
        call(begin, &[1, around]);
        assert_eq!(call(data, &[1, around, place, 16]), 1);
        call(end, &[1, first]);
        std::thread::sleep(Duration::from_millis(20));
        call(end, &[1, second]);
        call(end, &[1, around]);
        let passed = began.elapsed().as_secs_f64();

        let mut ticks = |query| {
            assert_eq!(call(data, &[1, query, place, 8]), 0);
            // SAFETY: just written.
            unsafe { *(place as *const u64) }
        };
        let (from, to) = (ticks(first), ticks(second));
        assert_eq!(call(data, &[1, around, place, 16]), 0);
        // SAFETY: just written.
        let [frequency, disjoint] = unsafe { *(place as *const [u64; 2]) };
        assert_eq!(disjoint, 1);
        // The frequency is that of these ticks.
        let seconds = (to - from) as f64 / frequency as f64;
        assert!(
            (0.019..=passed).contains(&seconds),
            "{seconds} of {passed} s"
        );
        assert_eq!(call(data, &[1, around, place, 8]), 0x8007_0057);

        // Direct3D's own queries go to Direct3D.
        let theirs = [0x1234u64];
        for f in [begin, end, data] {
            assert_eq!(call(f, &[1, theirs.as_ptr() as u64, 0, 0]), 77);
            assert_eq!(call(f, &[1, 0, 0, 0]), 77);
        }
    }
}

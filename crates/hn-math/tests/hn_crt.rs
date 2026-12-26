//! The imports as the game calls them, with Intel's not-a-numbers on.
use hn_abi::{GuestCtx, GuestFn, Xmm, enter_guest};
use hn_math::{double, settings, single, windows::CRT_MATH};

fn import(name: &str) -> GuestFn {
    let f = CRT_MATH.iter().find(|f| f.name == name).expect("imported");
    assert!(f.finished && f.dll == "api-ms-win-crt-math-l1-1-0.dll");
    f.call
}

fn call(name: &str, set: impl FnOnce(&mut GuestCtx)) -> GuestCtx {
    settings::use_intel_nans();
    let mut stack = [0u64; 32];
    let mut ctx = GuestCtx::new();
    ctx.rsp = (&raw mut stack[16]).addr() as u64 & !15;
    set(&mut ctx);
    // SAFETY: the registers are set for this function, and the stack has room.
    unsafe { enter_guest(&mut ctx, import(name)) };
    assert_ne!(settings::read() & settings::INTEL_NANS, 0);
    ctx
}

#[test]
fn all_of_halo_3s_imports_and_no_others() {
    let mut names: Vec<_> = CRT_MATH.iter().map(|f| f.name).collect();
    names.sort_unstable();
    let halo3 = "_set_FMA3_enable acosf asinf atan2f atanf ceilf cosf expf floor floorf fmod fmodf ldexp log log10f logf \
                 pow powf sin sinf sqrt sqrtf tanf";
    assert_eq!(names, halo3.split_whitespace().collect::<Vec<_>>());
}

#[test]
fn set_fma3_enable_says_0() {
    for on in [0, 1] {
        let ctx = call("_set_FMA3_enable", |c| {
            c.rcx = on;
            c.rax = u64::MAX;
        });
        assert_eq!(ctx.rax, 0);
    }
}

#[test]
fn arguments_come_from_the_right_registers() {
    let y = call("atan2f", |c| {
        c.xmm[0] = Xmm::from_f32(1.0);
        c.xmm[1] = Xmm::from_f32(-1.0);
    });
    assert_eq!(y.xmm[0].f32(), 3.0 * std::f32::consts::FRAC_PI_4);
    let y = call("ldexp", |c| {
        c.xmm[0] = Xmm::from_f64(3.0);
        c.rdx = 0xdead_beef_ffff_fffe; // -2, with rubbish above it
    });
    assert_eq!(y.xmm[0].f64(), 0.75);
    let y = call("pow", |c| {
        c.xmm[0] = Xmm::from_f64(-2.0);
        c.xmm[1] = Xmm::from_f64(3.0);
    });
    assert_eq!(y.xmm[0].f64(), -8.0);
}

#[test]
fn undefined_results_are_intels() {
    // Not a number, with the sign bit that Intel sets. Without FPCR.AH it would be missing.
    settings::use_intel_nans();
    let x = std::hint::black_box(-1.0f32);
    for y in [
        single::sqrtf(x),
        single::logf(x),
        single::acosf(2.0 * x),
        single::powf(x, 0.5),
        single::fmodf(x, 0.0),
    ] {
        assert_eq!(y.to_bits(), 0xffc0_0000);
    }
    let x = std::hint::black_box(f64::INFINITY);
    for y in [
        double::sin(x),
        double::log(-x),
        double::sqrt(-x),
        double::fmod(x, 1.0),
    ] {
        assert_eq!(y.to_bits(), 0xfff8_0000_0000_0000);
    }
}

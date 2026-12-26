//! The check program for P1.5. `checks/P1.5.zsh` runs it; the referee uses it on answers recorded in today's app.
//!
//! ```text
//! hn-math-check samples DIR [COUNT]      writes NAME.in for each of the 22 functions, 100,000 random calls or COUNT
//! hn-math-check answer DIR OUT           writes our NAME.out for each NAME.in, called the way the game calls
//! hn-math-check compare DIR OTHER        our answers for DIR/NAME.in against OTHER/NAME.out, bit for bit
//! hn-math-check reciprocals              the built-in rcpps and rsqrtps against Intel's limit, on every fraction
//! hn-math-check table RECORDING OUT      makes the small table from the referee's recording, and proves it repeats it
//! hn-math-check made-up-recording DIR    writes such a recording (800 MB) of a processor that does not exist
//! hn-math-check table-self-test          the same with made-up recordings, good and bad
//! ```
//!
//! **Files.** NAME.in is 16 bytes per call: two little-endian 64-bit words with the bits of the arguments, the second
//! 0 if there is only one. Floats are in the low 32 bits. `ldexp`'s number is a 32-bit integer in the low half.
//! NAME.out is 8 bytes per call: the bits of the result. RECORDING is the folder that
//! `referee/code_compare/reciprocals.py` describes. Any not-a-number equals any other in `compare`, and only there.
//!
//! Exit 0: all good. 1: something differs or is outside a limit. 2: could not check. `FPCR.AH` is 1 throughout, and is
//! looked at after every single call.
use core::arch::aarch64::{uint32x4_t, vld1q_u32, vst1q_u32};
use hn_abi::{GuestCtx, HostFunction, Xmm, enter_guest};
use hn_math::{
    reciprocal::{
        BadTable, LIMIT, Operation, RECORDED_EXPONENTS, Table, allowed, estimate, rcpps,
        recorded_inputs, rsqrtps,
    },
    settings,
    windows::CRT_MATH,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

type Checked<T> = Result<T, String>;

fn main() -> ExitCode {
    settings::use_intel_nans();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["samples", dir] => write_samples(Path::new(dir), 100_000),
        ["samples", dir, count] => match count.parse() {
            Ok(count) => write_samples(Path::new(dir), count),
            Err(_) => Err("COUNT is not a number".into()),
        },
        ["answer", dir, out] => write_answers(Path::new(dir), Path::new(out)),
        ["compare", dir, other] => compare(Path::new(dir), Path::new(other)),
        ["reciprocals"] => reciprocals(),
        ["table", recording, out] => table(Path::new(recording), Path::new(out)),
        ["made-up-recording", dir] => write_made_up(Path::new(dir)),
        ["table-self-test"] => table_self_test(),
        _ => Err("see the top of crates/hn-math/examples/hn-math-check.rs".into()),
    };
    if settings::read() & settings::INTEL_NANS == 0 {
        eprintln!("FPCR.AH was turned off");
        return ExitCode::from(1);
    }
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(why) => {
            eprintln!("could not check: {why}");
            ExitCode::from(2)
        }
    }
}

fn read(path: PathBuf) -> Checked<Vec<u8>> {
    fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: PathBuf, bytes: &[u8]) -> Checked<()> {
    fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

// --- the 22 functions

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Single,
    Double,
}

/// A function's number type and arguments, with the range that gets half of the random inputs.
struct Shape {
    kind: Kind,
    ranges: &'static [(f64, f64)],
    whole_second: bool,
}

fn shape(name: &str) -> Shape {
    let ranges: &[(f64, f64)] = match name {
        "acosf" | "asinf" => &[(-1.0, 1.0)],
        "atan2f" => &[(-1000.0, 1000.0), (-1000.0, 1000.0)],
        "atanf" => &[(-10.0, 10.0)],
        "expf" => &[(-104.0, 89.0)],
        "log" | "log10f" | "logf" => &[(0.0, 100.0)],
        "sqrt" | "sqrtf" => &[(0.0, 1e6)],
        "pow" | "powf" => &[(0.0, 20.0), (-10.0, 10.0)],
        "fmod" | "fmodf" => &[(-10_000.0, 10_000.0), (-100.0, 100.0)],
        "ldexp" => &[(-1000.0, 1000.0), (-60.0, 60.0)],
        "sin" | "sinf" | "cosf" | "tanf" => &[(-100.0, 100.0)],
        _ => &[(-1e5, 1e5)],
    };
    let kind = if name.ends_with('f') {
        Kind::Single
    } else {
        Kind::Double
    };
    Shape {
        kind,
        ranges,
        whole_second: name == "ldexp",
    }
}

fn functions() -> impl Iterator<Item = &'static HostFunction> {
    CRT_MATH.iter().filter(|f| f.name != "_set_FMA3_enable")
}

/// Registers and a small stack, to call functions as converted code does.
struct Game {
    ctx: GuestCtx,
    _stack: Vec<u64>,
}

impl Game {
    fn new() -> Self {
        let mut stack = vec![0u64; 64];
        let mut ctx = GuestCtx::new();
        ctx.rsp = (&raw mut stack[32]).addr() as u64 & !15;
        Self { ctx, _stack: stack }
    }

    fn call(&mut self, f: &HostFunction, kind: Kind, [a, b]: [u64; 2]) -> Checked<u64> {
        // Windows leaves the rest of the registers undefined, so nothing may depend on it.
        let junk = 0xdead_beef_u64 << 32;
        let high = if kind == Kind::Single { junk } else { 0 };
        self.ctx.xmm[0] = Xmm([a | high, junk]);
        self.ctx.xmm[1] = Xmm([b | high, junk]);
        self.ctx.rdx = b | junk;
        // SAFETY: the registers are as the function expects them, with room on the stack. No other thread is involved.
        unsafe { enter_guest(&mut self.ctx, f.call) };
        if settings::read() & settings::INTEL_NANS == 0 {
            return Err(format!("{} turned FPCR.AH off", f.name));
        }
        let y = self.ctx.xmm[0].0[0];
        Ok(if kind == Kind::Single {
            y & 0xffff_ffff
        } else {
            y
        })
    }
}

fn inputs(dir: &Path, name: &str) -> Checked<Vec<[u64; 2]>> {
    let bytes = read(dir.join(format!("{name}.in")))?;
    let (calls, rest) = bytes.as_chunks::<16>();
    if calls.is_empty() || !rest.is_empty() {
        return Err(format!("{name}.in is empty or cut off"));
    }
    let word = |c: &[u8; 16], i: usize| u64::from_le_bytes(std::array::from_fn(|k| c[i + k]));
    Ok(calls.iter().map(|c| [word(c, 0), word(c, 8)]).collect())
}

fn answers(f: &HostFunction, calls: &[[u64; 2]]) -> Checked<Vec<u64>> {
    let (mut game, kind) = (Game::new(), shape(f.name).kind);
    calls.iter().map(|&args| game.call(f, kind, args)).collect()
}

fn write_answers(dir: &Path, out: &Path) -> Checked<bool> {
    let mut calls = 0;
    for f in functions() {
        let ours = answers(f, &inputs(dir, f.name)?)?;
        calls += ours.len();
        let bytes: Vec<u8> = ours.iter().flat_map(|y| y.to_le_bytes()).collect();
        write(out.join(format!("{}.out", f.name)), &bytes)?;
    }
    println!(
        "{calls} calls to {} functions, FPCR.AH on after each",
        functions().count()
    );
    Ok(true)
}

fn compare(dir: &Path, other: &Path) -> Checked<bool> {
    let (mut all, mut differ) = (0, 0);
    for f in functions() {
        let calls = inputs(dir, f.name)?;
        let bytes = read(other.join(format!("{}.out", f.name)))?;
        let (theirs, rest) = bytes.as_chunks::<8>();
        if theirs.len() != calls.len() || !rest.is_empty() {
            return Err(format!("{}.out does not have one answer per input", f.name));
        }
        let nan = |y: u64| match shape(f.name).kind {
            Kind::Single => f32::from_bits(y as u32).is_nan(),
            Kind::Double => f64::from_bits(y).is_nan(),
        };
        let (mut wrong, mut other_nan) = (0, 0);
        for ((args, ours), theirs) in calls.iter().zip(answers(f, &calls)?).zip(theirs) {
            let theirs = u64::from_le_bytes(*theirs);
            if ours == theirs {
                continue;
            }
            if nan(ours) && nan(theirs) {
                other_nan += 1;
                continue;
            }
            wrong += 1;
            if wrong <= 3 {
                println!(
                    "  {}({:x}, {:x}): ours {ours:x}, theirs {theirs:x}",
                    f.name, args[0], args[1]
                );
            }
        }
        println!(
            "{:7} {:7} inputs, {wrong} differ, {other_nan} other not-a-numbers",
            f.name,
            calls.len()
        );
        all += calls.len();
        differ += wrong;
    }
    println!("{all} inputs, {differ} differ");
    Ok(differ == 0)
}

// --- inputs

/// SplitMix64.
struct Random(u64);

impl Random {
    fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }
    fn between(&mut self, (low, high): (f64, f64)) -> f64 {
        low + (high - low) * ((self.bits() >> 11) as f64 / (1u64 << 53) as f64)
    }
}

const SEED: u64 = 20_261_224;

fn bits(kind: Kind, v: f64) -> u64 {
    match kind {
        Kind::Single => u64::from((v as f32).to_bits()),
        Kind::Double => v.to_bits(),
    }
}

/// `v`'s bits with both neighbours, and all three with the other sign.
fn neighbours(kind: Kind, v: f64) -> impl Iterator<Item = u64> {
    let sign = if kind == Kind::Single {
        1 << 31
    } else {
        1 << 63
    };
    let b = bits(kind, v);
    [b.saturating_sub(1), b, b + 1]
        .into_iter()
        .flat_map(move |b| [b, b ^ sign])
}

/// Zeros, infinities, not-a-numbers of both kinds, the smallest and largest of the small and the normal numbers.
fn odd_ones(kind: Kind) -> Vec<u64> {
    let (sign, inf, fraction) = match kind {
        Kind::Single => (1u64 << 31, 0x7f80_0000, 23),
        Kind::Double => (1 << 63, 0x7ff0_0000_0000_0000, 52),
    };
    let one = 1u64 << fraction;
    let quiet = one >> 1;
    [
        0,
        1,
        2,
        one - 1,
        one,
        one + 1,
        inf - 1,
        inf,
        inf + 1,
        inf + quiet - 1,
        inf + quiet,
        inf + quiet + 0x1234,
        inf + one - 1,
    ]
    .into_iter()
    .flat_map(|b| [b, b | sign])
    .collect()
}

fn specials(name: &str) -> Vec<[u64; 2]> {
    let shape = shape(name);
    let kind = shape.kind;
    let powers = if kind == Kind::Single {
        -149..=127
    } else {
        -1074..=1023
    };
    let near = |v: f64| neighbours(kind, v);
    if shape.ranges.len() == 1 {
        let mut x = odd_ones(kind);
        x.extend(powers.flat_map(|e| near(hn_math::double::ldexp(1.0, e))));
        let turns = (1..=1000)
            .map(f64::from)
            .chain((10..100).map(|e| hn_math::double::ldexp(1.0, e)));
        x.extend(turns.flat_map(|n| near(n * std::f64::consts::FRAC_PI_2)));
        // Whole and half numbers, and where exp leaves the range of a float.
        x.extend((1..=64).flat_map(|n| near(f64::from(n) / 2.0)));
        x.extend(
            [88.0, 88.722_839, 103.278_93, 103.972_08]
                .into_iter()
                .flat_map(near),
        );
        return x.into_iter().map(|x| [x, 0]).collect();
    }
    let common = [
        1.0,
        0.5,
        2.0,
        3.0,
        10.0,
        1.0 / 3.0,
        std::f64::consts::FRAC_PI_2,
        8_388_608.0,
        16_777_216.0,
        9e15,
        1.8e16,
    ];
    let mut x = odd_ones(kind);
    x.extend(common.into_iter().flat_map(near));
    x.extend(
        powers
            .step_by(if kind == Kind::Single { 12 } else { 93 })
            .flat_map(|e| near(hn_math::double::ldexp(1.0, e))),
    );
    let second = if shape.whole_second {
        let n = [
            0,
            1,
            2,
            51,
            52,
            53,
            54,
            969,
            1021,
            1022,
            1023,
            1024,
            1074,
            1075,
            1076,
            2045,
            2046,
            2047,
            2098,
            2099,
            i32::MAX,
        ];
        n.into_iter()
            .flat_map(|n| [n, -n])
            .chain([i32::MIN])
            .map(|n| u64::from(n as u32))
            .collect()
    } else {
        x.clone()
    };
    x.iter()
        .flat_map(|&a| second.iter().map(move |&b| [a, b]))
        .collect()
}

fn write_samples(dir: &Path, count: u64) -> Checked<bool> {
    let mut all = 0;
    for (i, f) in functions().enumerate() {
        let shape = shape(f.name);
        let mut calls = specials(f.name);
        let special = calls.len();
        let mut random = Random(SEED + i as u64);
        for n in 0..count {
            // Of every four: two in the range, one of any size up to 2^30, one of any bits at all.
            let mut args = [0; 2];
            for (k, &range) in shape.ranges.iter().enumerate() {
                let any = random.bits();
                args[k] = if shape.whole_second && k == 1 {
                    let widest = [60.0, 60.0, 1100.0, 2200.0][n as usize % 4];
                    u64::from(random.between((-widest, widest)) as i32 as u32)
                } else {
                    match n % 4 {
                        0 | 1 => bits(shape.kind, random.between(range)),
                        2 => {
                            let size = random.between((-30.0, 30.0)).exp2();
                            bits(
                                shape.kind,
                                if any & 1 == 0 || range.0 == 0.0 {
                                    size
                                } else {
                                    -size
                                },
                            )
                        }
                        _ if shape.kind == Kind::Single => any >> 32,
                        _ => any,
                    }
                };
            }
            calls.push(args);
        }
        println!("{:7} {special:6} special and {count} random inputs", f.name);
        all += calls.len();
        let bytes: Vec<u8> = calls
            .iter()
            .flatten()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        write(dir.join(format!("{}.in", f.name)), &bytes)?;
    }
    println!("{all} inputs, seed {SEED}");
    Ok(true)
}

// --- the reciprocals

fn four(f: fn(uint32x4_t) -> uint32x4_t, x: [u32; 4]) -> [u32; 4] {
    let mut y = [0; 4];
    // SAFETY: both arrays hold four words.
    unsafe { vst1q_u32(y.as_mut_ptr(), f(vld1q_u32(x.as_ptr()))) };
    y
}

fn vector(op: Operation) -> fn(uint32x4_t) -> uint32x4_t {
    match op {
        Operation::Rcp => rcpps,
        Operation::Rsqrt => rsqrtps,
    }
}

fn reciprocals() -> Checked<bool> {
    // The two exponents that differ for a square root, one far from them on either side; both signs.
    const EXPONENTS: [u32; 4] = [1, 126, 127, 252];
    let mut good = true;
    for op in [Operation::Rcp, Operation::Rsqrt] {
        let f = vector(op);
        let (mut outside, mut worst, mut count) = (0u64, 0f64, 0u64);
        for sign in [0, 1 << 31] {
            for e in EXPONENTS {
                for fraction in (0..1 << 23).step_by(4) {
                    let x: [u32; 4] =
                        std::array::from_fn(|i| sign | e << 23 | (fraction + i as u32));
                    let y = four(f, x);
                    for (x, y) in x.into_iter().zip(y) {
                        count += 1;
                        if !allowed(op, x, y) {
                            outside += 1;
                        } else if op == Operation::Rcp || sign == 0 {
                            let v = f64::from(f32::from_bits(x));
                            let v = if op == Operation::Rcp { v } else { v.sqrt() };
                            worst = worst.max((f64::from(f32::from_bits(y)) * v - 1.0).abs());
                        }
                    }
                }
            }
        }
        // Special values and the edge around 2^126, in every place of the vector beside three ordinary numbers.
        let edge = 0x7e7f_d000..0x7e80_1000;
        let special: Vec<u32> = odd_ones(Kind::Single)
            .iter()
            .map(|&x| x as u32)
            .chain(edge)
            .collect();
        for x in special.iter().flat_map(|&x| [x, x ^ 1 << 31]) {
            for place in 0..4 {
                let mut lanes = [0x3f80_0000, 0x4040_0000, 0x3e99_999a, 0x42c8_0000];
                lanes[place] = x;
                let y = four(f, lanes);
                count += 1;
                for (x, y) in lanes.into_iter().zip(y) {
                    let tiny = y << 1 != 0 && y << 1 < 0x0080_0000 << 1;
                    if !allowed(op, x, y) || tiny || y != estimate(op, x) {
                        outside += 1;
                    }
                }
            }
        }
        println!(
            "{op:?}: {count} answers, {outside} not as Intel allows, largest error {:.6} * 2^-12 (limit {})",
            worst * 4096.0,
            LIMIT * 4096.0
        );
        good &= outside == 0 && worst < LIMIT;
    }
    Ok(good)
}

/// Today's app's answers, from the referee's folder.
struct Recording {
    answers: [Vec<u8>; 2],
    samples: [Vec<u8>; 2],
}

impl Recording {
    fn open(folder: &Path) -> Checked<Self> {
        let manifest = read(folder.join("manifest.json"))?;
        let m: serde_json::Value =
            serde_json::from_slice(&manifest).map_err(|e| format!("manifest.json: {e}"))?;
        let app = m["recorded_from"]["app"].as_str().unwrap_or_default();
        if m["schema"] != 1
            || m["fraction_bits"] != 23
            || m["exponents"] != serde_json::json!(RECORDED_EXPONENTS)
            || app.is_empty()
        {
            return Err("manifest.json: not schema 1 with 23 fraction bits, our exponents and the app's name".into());
        }
        println!("recorded from {app}");
        let file = |op: &str, kind: &str| {
            let name = m[op][kind].as_str().unwrap_or_default();
            if name.is_empty() || Path::new(name).file_name() != Some(name.as_ref()) {
                return Err(format!("manifest.json: {op} has no {kind} in this folder"));
            }
            let bytes = read(folder.join(name))?;
            if m[op][format!("{kind}_sha256")] != sha256(&bytes) {
                return Err(format!("{name} is not the file that was recorded"));
            }
            Ok(bytes)
        };
        let answers = [file("rcp", "answers")?, file("rsqrt", "answers")?];
        if answers.iter().any(|a| a.len() != 48 << 23) {
            return Err("wrong size of answers".into());
        }
        Ok(Self {
            answers,
            samples: [file("rcp", "samples")?, file("rsqrt", "samples")?],
        })
    }

    fn answer(&self, op: Operation, x: u32) -> u32 {
        let exponent = x >> 23 & 255;
        let row = RECORDED_EXPONENTS
            .iter()
            .position(|&e| e == exponent)
            .expect("only recorded exponents");
        let place = (((x >> 31) as usize * 6 + row) << 23 | (x & 0x7f_ffff) as usize) * 4;
        u32::from_le_bytes(std::array::from_fn(|i| {
            self.answers[op as usize][place + i]
        }))
    }

    fn samples(&self, op: Operation) -> impl Iterator<Item = (u32, u32)> {
        let word = |c: &[u8; 8], i: usize| u32::from_le_bytes(std::array::from_fn(|k| c[i + k]));
        self.samples[op as usize]
            .as_chunks::<8>()
            .0
            .iter()
            .map(move |c| (word(c, 0), word(c, 4)))
    }
}

fn sha256(bytes: &[u8]) -> String {
    unsafe extern "C" {
        /// macOS's own, in libSystem.
        fn CC_SHA256(data: *const u8, length: u32, digest: *mut u8) -> *mut u8;
    }
    let mut digest = [0; 32];
    let length = u32::try_from(bytes.len()).expect("less than 4 GB");
    // SAFETY: the lengths are right.
    unsafe { CC_SHA256(bytes.as_ptr(), length, digest.as_mut_ptr()) };
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn table(folder: &Path, out: &Path) -> Checked<bool> {
    let recording = Recording::open(folder)?;
    let recorded = |op, x| recording.answer(op, x);
    for op in [Operation::Rcp, Operation::Rsqrt] {
        // By exponent, because that shows the cause: 0 is very small x, 253 and 254 very small results.
        let count = |wrong: &dyn Fn(u32, u32) -> bool| {
            let mut by = [0u64; 6];
            for (i, (_, x)) in recorded_inputs().filter(|&(o, _)| o == op).enumerate() {
                by[(i >> 23) % 6] += u64::from(wrong(x, recorded(op, x)));
            }
            by
        };
        println!("{op:?}, by exponent {RECORDED_EXPONENTS:?}:");
        println!(
            "  not as Intel allows  {:?}",
            count(&|x, y| !allowed(op, x, y))
        );
        println!(
            "  not as built in      {:?}",
            count(&|x, y| estimate(op, x) != y)
        );
    }
    let table = match Table::from_recording(recorded) {
        Ok(table) => table,
        Err(why) => {
            println!("no table: {why:x?}");
            return Ok(false);
        }
    };
    let bytes = table.to_bytes();
    let table = Table::from_bytes(&bytes).map_err(|e| format!("our own file: {e:?}"))?;
    let missed = recorded_inputs()
        .filter(|&(op, x)| table.answer(op, x) != recorded(op, x))
        .count();
    let (mut samples, mut samples_missed) = (0, 0);
    for op in [Operation::Rcp, Operation::Rsqrt] {
        for (x, y) in recording.samples(op) {
            samples += 1;
            samples_missed += usize::from(table.answer(op, x) != y);
        }
    }
    println!(
        "table: {} bytes, steps {:?}, {missed} of {} answers and {samples_missed} of {samples} samples differ",
        bytes.len(),
        table.steps(),
        recorded_inputs().count()
    );
    let good = missed == 0 && samples_missed == 0 && samples > 0;
    if good {
        write(out.to_path_buf(), &bytes)?;
    }
    Ok(good)
}

/// A made-up processor: the middle of each of 2,048 steps, rounded to 12 bits, as Intel's own look.
fn made_up(op: Operation, x: u32) -> u32 {
    let plain = estimate(op, x);
    let size = x & !(1 << 31);
    let ordinary = (0x0080_0000..0x7f80_0000).contains(&size);
    if !ordinary || plain == 0xffc0_0000 || op == Operation::Rcp && size >= 0x7e80_0000 {
        return if op == Operation::Rcp && size == 0x7e80_0000 {
            x & 1 << 31
        } else {
            plain
        };
    }
    let middle = f64::from(f32::from_bits(size & !0xfff | 0x800));
    let exact = if op == Operation::Rcp {
        1.0 / middle
    } else {
        1.0 / middle.sqrt()
    };
    (((exact as f32).to_bits() + 0x400) & !0x7ff) | x & 1 << 31
}

fn write_made_up(dir: &Path) -> Checked<bool> {
    let mut manifest = serde_json::json!({
        "schema": 1, "fraction_bits": 23, "exponents": RECORDED_EXPONENTS, "recorded_from": {"app": "nothing, made up"},
    });
    for (op, name) in [(Operation::Rcp, "rcp"), (Operation::Rsqrt, "rsqrt")] {
        let mut answers = Vec::with_capacity(48 << 23);
        for (_, x) in recorded_inputs().filter(|&(o, _)| o == op) {
            answers.extend(made_up(op, x).to_le_bytes());
        }
        let mut random = Random(SEED);
        let samples: Vec<u8> = (0..100_000)
            .map(|_| random.bits() as u32)
            .flat_map(|x| [x, made_up(op, x)])
            .flat_map(u32::to_le_bytes)
            .collect();
        for (kind, bytes) in [("answers", answers), ("samples", samples)] {
            let file = format!("{name}-{kind}.bin");
            manifest[name][format!("{kind}_sha256")] = sha256(&bytes).into();
            write(dir.join(&file), &bytes)?;
            manifest[name][kind] = file.into();
        }
    }
    write(dir.join("manifest.json"), manifest.to_string().as_bytes())?;
    Ok(true)
}

fn table_self_test() -> Checked<bool> {
    let built_in =
        Table::from_recording(estimate).map_err(|e| format!("our own answers: {e:x?}"))?;
    println!(
        "our own answers: {} bytes, steps {:?}",
        built_in.to_bytes().len(),
        built_in.steps()
    );
    let mut good = built_in.steps() == [None; 3];

    let steps = Table::from_recording(made_up).map_err(|e| format!("made-up steps: {e:x?}"))?;
    let bytes = steps.to_bytes();
    let again = Table::from_bytes(&bytes).map_err(|e| format!("our own file: {e:?}"))?;
    let missed = recorded_inputs()
        .filter(|&(op, x)| again.answer(op, x) != made_up(op, x))
        .count();
    println!(
        "made-up steps: {} bytes, steps {:?}, {missed} differ",
        bytes.len(),
        steps.steps()
    );
    good &= missed == 0 && steps.steps() == [Some(4096); 3];

    // One wrong answer each: too far off, inside the limit but only with one sign, and too small a number taken as is.
    let spoilt = |place: u32, value: u32| {
        Table::from_recording(move |op, x| {
            if op == Operation::Rcp && x == place {
                value
            } else {
                made_up(op, x)
            }
        })
    };
    let far = spoilt(0x3f80_0000, 0x3f80_2000);
    let one_sign = spoilt(0xbfc0_0001, made_up(Operation::Rcp, 0xbfc0_0001) + 1);
    let small = spoilt(1, 0x7f7f_ffff);
    println!("planted: {far:x?}\n         {one_sign:x?}\n         {small:x?}");
    good &= matches!(far, Err(BadTable::Outside { count: 1, .. }))
        && matches!(one_sign, Err(BadTable::Irregular { count: 1, .. }))
        && matches!(small, Err(BadTable::Outside { count: 1, .. }));

    // And in use: the installed table answers through the vector functions.
    good &= hn_math::reciprocal::install(again) && !hn_math::reciprocal::install(built_in);
    let mut random = Random(SEED);
    let mut wrong = 0;
    for _ in 0..4_000_000 {
        let (a, b) = (random.bits(), random.bits());
        let x = [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32];
        for op in [Operation::Rcp, Operation::Rsqrt] {
            wrong += usize::from(four(vector(op), x) != x.map(|x| steps.answer(op, x)));
        }
    }
    println!("installed: {wrong} of 8000000 vectors differ from the table");
    Ok(good && wrong == 0)
}

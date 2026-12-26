//! Compares X3DAudio with the original's answers. usage: x3d_compare CASES, a file from tests/reference/x3daudio.py.
//! Exits 1 if any answer is further off than rounding explains.
use hn_audio::x3d;

const BASE: u64 = 0x1000_0000;
const SIZE: usize = 2048;
const LISTENER: usize = 64;
const EMITTER: usize = 128;
const SETTINGS: usize = 256;
const MATRIX: usize = 1024;
const DELAYS: usize = 1280;
const LIMIT: f32 = 2e-5;

/// Every place in a block that may hold an address.
fn addresses() -> Vec<usize> {
    let mut all = vec![LISTENER + 48, EMITTER, SETTINGS, SETTINGS + 8];
    all.extend((0..6).map(|n| EMITTER + 72 + 8 * n));
    all.extend((0..5).map(|n| 416 + 16 * n));
    all
}

fn float(block: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(std::array::from_fn(|n| block[at + n]))
}
fn whole(block: &[u8], at: usize) -> u32 {
    float(block, at).to_bits()
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: x3d_compare CASES");
    let file = std::fs::read(path).expect("the cases");
    let (cases, rest) = file.as_chunks::<{ 2 * SIZE }>();
    assert!(
        !cases.is_empty() && rest.is_empty(),
        "the file is cut short"
    );
    let names = [
        "matrix",
        "LPF direct",
        "LPF reverb",
        "reverb",
        "doppler",
        "angle",
        "distance",
        "emitter speed",
        "listener speed",
        "delay",
    ];
    let (mut worst, mut wrong, mut compared) = ([0.0f32; 10], [0u32; 10], 0u64);
    let (mut bad, mut handles) = (0, 0);
    for (n, case) in cases.iter().enumerate() {
        let (question, answer) = case.split_at(SIZE);
        // A game address is an ordinary address here, on an 8-byte line.
        let mut words = [0u64; SIZE / 8];
        let base = words.as_mut_ptr() as u64;
        // SAFETY: `words` has SIZE bytes, and nothing else looks at them until the end of this block.
        let ours = unsafe {
            let block = std::slice::from_raw_parts_mut(base as *mut u8, SIZE);
            block.copy_from_slice(question);
            for at in addresses() {
                let old = u64::from_le_bytes(std::array::from_fn(|n| block[at + n]));
                if old != 0 {
                    block[at..at + 8].copy_from_slice(&(old - BASE + base).to_le_bytes());
                }
            }
            let (mask, speed) = (whole(block, SIZE - 16), float(block, SIZE - 12));
            let handle = x3d::handle(mask, speed).expect("a good handle");
            (base as *mut x3d::Handle).write_unaligned(handle);
            let place = |at: usize| base + at as u64;
            let flags = whole(question, SIZE - 8);
            x3d::calculate(
                base,
                place(LISTENER),
                place(EMITTER),
                flags,
                place(SETTINGS),
            );
            &*std::ptr::from_ref(block)
        };
        handles += u32::from(ours[..20] != answer[..20]);
        let mut worst_here = 0.0f32;
        let mut compare = |kind: usize, at: usize| {
            let (a, b) = (float(ours, at), float(answer, at));
            let off = if a == b {
                0.0
            } else {
                (a - b).abs() / b.abs().max(1.0)
            };
            compared += 1;
            worst[kind] = worst[kind].max(off);
            wrong[kind] += u32::from(off > LIMIT);
            worst_here = worst_here.max(off);
        };
        let levels = (whole(question, SETTINGS + 16) * whole(question, SETTINGS + 20)) as usize;
        (0..levels).for_each(|k| compare(0, MATRIX + 4 * k));
        (1..9).for_each(|k| compare(k, SETTINGS + 20 + 4 * k));
        (0..2).for_each(|k| compare(9, DELAYS + 4 * k));
        if worst_here > LIMIT {
            bad += 1;
            if bad <= 4 {
                println!(
                    "case {n}: off by {worst_here}, mask {:#x} flags {:#x} channels {}",
                    whole(question, SIZE - 16),
                    whole(question, SIZE - 8),
                    whole(question, EMITTER + 64)
                );
            }
        }
    }
    for ((name, worst), wrong) in names.iter().zip(worst).zip(wrong) {
        println!("{name}: furthest off {worst:e}, {wrong} beyond {LIMIT:e}");
    }
    println!(
        "{} cases, {compared} numbers, {handles} handles differ, {bad} cases differ",
        cases.len()
    );
    std::process::exit(i32::from(bad + handles != 0));
}

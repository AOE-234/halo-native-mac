//! The game's five compute shaders on made-up particles: the GPU, through `ID3D11DeviceContext`, against the processor.
#[path = "game/dxbc.rs"]
mod dxbc;
#[path = "game/mod.rs"]
mod game;

use dxbc::{Program, World, from_half};
use game::{at, buffer, ctx, dev, dynamic, texture};
use hn_d3d11::abi::*;
use std::collections::BTreeSet;

/// Numbers that look random and are the same every time.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as u32
    }
    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * (self.next() % 65536) as f32 / 65536.0
    }
}

fn near(a: f32, b: f32, part: f32) -> bool {
    a == b || (a.is_nan() && b.is_nan()) || (a - b).abs() <= part * a.abs().max(b.abs()).max(1.0)
}
/// The processor's sine, logarithm and square root differ from the GPU's in the last bits. A word may be one float or
/// two halves.
fn agree(a: u32, b: u32) -> bool {
    close(a, b, 1e-3)
}
fn close(a: u32, b: u32, part: f32) -> bool {
    let halves = |v: u32| [from_half(v & 0xffff), from_half(v >> 16)];
    let ([a0, a1], [b0, b1]) = (halves(a), halves(b));
    a == b
        || near(f32::from_bits(a), f32::from_bits(b), part)
        || (near(a0, b0, 4.0 * part) && near(a1, b1, 4.0 * part))
}

struct Shader {
    id: &'static str,
    constants: &'static [usize],
    /// Bytes of one entry of u0.
    stride: usize,
    /// Copies from t5 to the places listed in t4.
    scatter: bool,
    /// The part of the instructions the made-up inputs must reach.
    reach: f64,
}
const SHADERS: [Shader; 5] = [
    Shader {
        id: "01f7e1ff",
        constants: &[1],
        stride: 0x50,
        scatter: true,
        reach: 1.0,
    },
    Shader {
        id: "22cfb5e3",
        constants: &[1],
        stride: 0x40,
        scatter: true,
        reach: 1.0,
    },
    Shader {
        id: "0ed5f448",
        constants: &[119, 1, 26, 1],
        stride: 0x40,
        scatter: false,
        reach: 0.8,
    },
    Shader {
        id: "28e08422",
        constants: &[18, 121, 27, 1],
        stride: 0x50,
        scatter: false,
        reach: 0.85,
    },
    Shader {
        id: "58708ee8",
        constants: &[112, 18, 9, 1],
        stride: 0x20,
        scatter: false,
        reach: 0.6,
    },
];

#[test]
fn five_compute_shaders_do_what_their_code_says() {
    let dir = game::archive_dir().join("dxbc");
    let files: Vec<_> = std::fs::read_dir(&dir)
        .expect("the shaders")
        .map(|e| e.expect("a file").path())
        .collect();
    let mut g = game::shared(|_| [0; 4]);
    for s in SHADERS {
        let name = |p: &&std::path::PathBuf| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(s.id))
        };
        let code = std::fs::read(files.iter().find(name).expect("the shader")).expect("readable");
        let program = Program::read(&code);
        let shader = g.create(dev::COMPUTE_SHADER, &[at(&code[..]), code.len() as u64, 0]);
        let (mut used, mut words, mut off, mut changed, mut rounds, mut shaky) =
            (BTreeSet::new(), 0, 0, 0, 0, 0);
        for seed in 0..100u64 {
            let mut dice = Dice(seed * 977 + 5);
            const ENTRIES: usize = 192;
            let entry = |dice: &mut Dice| match dice.next() % 4 {
                0 => dice.next() & 0x3bff_3bff, // two halves from 0 to 1
                1 => dice.next() % 4,
                _ => dice.between(-1.0, 2.0).to_bits(),
            };
            // Two halves stand for finite numbers in the game, so none here has the exponent of infinity.
            let finite = |v: u32| if v & 0x7c00 == 0x7c00 { v & !0x400 } else { v };
            // Constants are floats, and often whole ones that hold small numbers side by side: they choose between ways
            // to move.
            let constant = |dice: &mut Dice| match dice.next() % 8 {
                0 | 1 => ((dice.next() % 9) as f32).to_bits(),
                2 => {
                    let [a, b, c, d] = [0; 4].map(|_| dice.next() % 4);
                    (((a & 1) << 15 | b << 11 | c << 5 | d) as f32).to_bits()
                }
                3 | 4 => dice.between(0.0, 1.0).to_bits(),
                _ => dice.between(-1.0, 2.0).to_bits(),
            };
            let row = |dice: &mut Dice| [0; 4].map(|_| constant(dice));
            let mut constants: Vec<Vec<[u32; 4]>> = s
                .constants
                .iter()
                .map(|n| (0..*n).map(|_| row(&mut dice)).collect())
                .collect();
            let mut many =
                |n: usize| -> Vec<u32> { (0..n).map(|_| finite(entry(&mut dice))).collect() };
            let (first, count) = (3 + seed as u32 % 5, 128);
            // Which particles: the last constant buffer says it in its first two words.
            let which = if s.scatter {
                [first, count, first, count]
            } else {
                [first, count, 0, 0]
            };
            constants.last_mut().expect("some")[0] = which;
            if s.id == "58708ee8" {
                // The places the groups of 16 particles go to. Two in one place would race.
                for (n, row) in constants[2].iter_mut().enumerate() {
                    row[0] = ((n * 4 % 9) as f32).to_bits();
                }
            }
            let before = many(ENTRIES * s.stride / 4);
            let source = many(ENTRIES * s.stride / 4);
            let list: Vec<u32> = (0..ENTRIES as u32)
                .map(|n| n * 7 % ENTRIES as u32)
                .collect();
            let none = || (4, vec![]);
            let mut w = World {
                constants,
                resources: vec![
                    none(),
                    none(),
                    none(),
                    none(),
                    (4, list),
                    (s.stride, source),
                ],
                unordered: (s.stride, before.clone()),
                texel: [0.25, 0.5, 0.75, 1.0],
                nudge: 0,
                patch: Default::default(),
            };
            let constants = w.constants.clone();
            // The processor first: what never ends there must not reach the GPU.
            if program.run(&mut w, 128, &mut used).is_none() {
                continue;
            }
            rounds += 1;
            // Some results are the fraction of a huge number and can only be 0 or a half, so a few tries would often agree
            // by chance.
            let (program, constants, before, w) = (&program, &constants, &before, &w);
            let tries = |some: std::ops::RangeInclusive<u32>| {
                let mut steady = vec![true; before.len()];
                for nudge in some {
                    let mut other = World {
                        constants: constants.clone(),
                        resources: w.resources.clone(),
                        unordered: (s.stride, before.clone()),
                        nudge,
                        patch: Default::default(),
                        ..*w
                    };
                    let ends = program.run(&mut other, 128, &mut BTreeSet::new()).is_some();
                    for (n, s) in steady.iter_mut().enumerate() {
                        *s &= ends && close(other.unordered.1[n], w.unordered.1[n], 2.5e-4);
                    }
                }
                steady
            };
            let parts: Vec<_> = std::thread::scope(|t| {
                let parts = [1..=6, 7..=12, 13..=18, 19..=24].map(|some| t.spawn(|| tries(some)));
                parts
                    .into_iter()
                    .map(|p| p.join().expect("no panic"))
                    .collect()
            });
            let steady: Vec<bool> = (0..before.len())
                .map(|n| parts.iter().all(|p| p[n]))
                .collect();
            shaky += steady.iter().filter(|s| !**s).count();

            let mut made = vec![];
            for (n, c) in constants.iter().enumerate() {
                let bytes: Vec<u8> = c
                    .as_flattened()
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                let b = g.buffer(dynamic(bytes.len() as u32, BIND_CONSTANT), None);
                g.write(b, MAP_WRITE_DISCARD, 0, &bytes);
                g.context(ctx::CS_CONSTANTS, &[n as u64, 1, at(&b)]);
                made.push(b);
            }
            let bytes = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|v| v.to_le_bytes()).collect() };
            for (slot, (stride, data)) in
                w.resources.iter().enumerate().filter(|_| s.scatter).skip(4)
            {
                let desc = BufferDesc {
                    misc: MISC_STRUCTURED,
                    stride: *stride as u32,
                    ..buffer(4 * data.len() as u32, BIND_SHADER)
                };
                let b = g.buffer(desc, Some(&bytes(data)));
                let view = SrvDesc {
                    format: 0,
                    dimension: 1,
                    union: [0, desc.bytes / desc.stride, 0, 0],
                };
                let v = g.create(dev::SHADER_VIEW, &[b, at(&view)]);
                g.context(ctx::CS_VIEWS, &[slot as u64, 1, at(&v)]);
                made.extend([v, b]);
            }
            let desc = BufferDesc {
                misc: MISC_STRUCTURED,
                stride: s.stride as u32,
                ..buffer(4 * before.len() as u32, BIND_UNORDERED)
            };
            let particles = g.buffer(desc, Some(&bytes(before)));
            let view = RtvDesc {
                format: 0,
                dimension: 1,
                union: [0, ENTRIES as u32, 0],
            };
            let writable = g.create(dev::UNORDERED_VIEW, &[particles, at(&view)]);
            g.context(ctx::CS_WRITABLE, &[0, 1, at(&writable), 0]);
            let flat = texture(4, 4, 2, BIND_SHADER);
            let texels: Vec<u8> = (0..16)
                .flat_map(|_| w.texel)
                .flat_map(f32::to_le_bytes)
                .collect();
            let data = SubresourceData {
                data: texels.as_ptr() as u64,
                row: 64,
                slice: 0,
            };
            let picture = g.create(dev::TEXTURE_2D, &[at(&flat), at(&data)]);
            let seen = g.create(dev::SHADER_VIEW, &[picture, 0]);
            let filter = SamplerDesc {
                filter: 0x15,
                address: [1; 3],
                lod_bias: 0.0,
                anisotropy: 1,
                compare: 1,
                border: [0.0; 4],
                min_lod: 0.0,
                max_lod: f32::MAX,
            };
            let sampler = g.create(dev::SAMPLER, &[at(&filter)]);
            g.context(ctx::CS_VIEWS, &[1, 1, at(&seen)]);
            g.context(ctx::CS_SAMPLERS, &[1, 1, at(&sampler)]);
            g.context(ctx::CS_SHADER, &[shader, 0, 0]);
            g.context(ctx::DISPATCH, &[2, 1, 1]);
            let got = g.read_buffer(particles, desc.bytes);
            g.context(ctx::CLEAR_STATE, &[]);
            made.extend([writable, particles, seen, picture, sampler]);
            made.into_iter().for_each(|o| assert_eq!(g.release(o), 0));

            for (n, got) in got
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| u32::from_le_bytes(*v))
                .enumerate()
            {
                let (want, was) = (w.unordered.1[n], before[n]);
                words += 1;
                changed += usize::from(want != was);
                let wrong = steady[n] && !agree(got, want);
                off += usize::from(wrong);
                if wrong && off < 9 {
                    println!(
                        "{} seed {seed} entry {} +{:#x}: {want:08x}, got {got:08x}, was {was:08x}",
                        s.id,
                        n / (s.stride / 4),
                        4 * (n % (s.stride / 4))
                    );
                }
            }
        }
        assert_eq!(g.release(shader), 0);
        assert!(
            rounds >= 15 && 5 * changed > words && 5 * shaky < words,
            "the inputs say too little"
        );
        let reached = used.len() as f64 / program.len() as f64;
        println!(
            "{}: {rounds} rounds, {words} words, {changed} changed, {shaky} depend on rounding, {off} differ, {:.0} % of {} instructions reached",
            s.id,
            100.0 * reached,
            program.len()
        );
        assert_eq!(off, 0);
        assert!(reached >= s.reach);
    }
}

/// A shader may read a constant buffer past the bytes it declares, at a place it works out: it gets what is bound. Halo 2
/// keeps the bones of many objects in one buffer and its shaders declare 200 rows, so an object further back was drawn
/// with whatever lay behind the copy: no weapon in the hands, and huge black pieces before the view.
///
/// `58708ee8` moves particle `n` to `16 * cb2[n / 16 + 1].x + n % 16` and declares 9 rows of `cb2`. Here it moves 160 to
/// 223, so rows 11 to 14 say where to.
#[test]
fn constants_past_the_declared_ones_are_the_bound_ones() {
    const ROWS: usize = 64;
    const PLACES: usize = 16;
    const STRIDE: usize = 0x20;
    let dir = game::archive_dir().join("dxbc");
    let file = std::fs::read_dir(dir)
        .expect("the shaders")
        .map(|e| e.expect("a file").path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("58708ee8"))
        });
    let code = std::fs::read(file.expect("the shader")).expect("readable");
    let bytes = |rows: &[[u32; 4]]| -> Vec<u8> {
        let words = rows.as_flattened().iter();
        words.flat_map(|v| v.to_le_bytes()).collect()
    };
    // Every other row names place 0, where nothing may arrive.
    let mut rows = vec![[0u32; 4]; ROWS];
    for (row, place) in [(11, 9f32), (12, 3.0), (13, 14.0), (14, 6.0)] {
        rows[row][0] = place.to_bits();
    }
    let rows = bytes(&rows);
    let mut lengths = vec![[0u32; 4]; 18];
    lengths[3][0] = 2f32.to_bits();
    let others = [
        (0, vec![[0u32; 4]; 112]),
        (1, lengths),
        (3, vec![[160, 224, 0, 0]]),
    ];

    let mut g = game::shared(|_| [0; 4]);
    let shader = g.create(dev::COMPUTE_SHADER, &[at(&code[..]), code.len() as u64, 0]);
    for way in ["thrown away", "updated", "thrown away with no page left"] {
        let mut made = vec![];
        for (slot, rows) in &others {
            let b = g.buffer(
                dynamic(16 * rows.len() as u32, BIND_CONSTANT),
                Some(&bytes(rows)),
            );
            g.context(ctx::CS_CONSTANTS, &[*slot, 1, at(&b)]);
            made.push(b);
        }
        if way.ends_with("left") {
            // A crowded picture: 16 MiB of rewritten buffers that are all still in use.
            for _ in 0..70 {
                let b = g.buffer(dynamic(256 << 10, 1), None);
                g.write(b, MAP_WRITE_DISCARD, 0, &[1]);
                made.push(b);
            }
        }
        let places = if way == "updated" {
            let b = g.buffer(buffer(rows.len() as u32, BIND_CONSTANT), None);
            g.context(ctx::UPDATE, &[b, 0, 0, at(&rows[..]), 0, 0]);
            b
        } else {
            let b = g.buffer(dynamic(rows.len() as u32, BIND_CONSTANT), None);
            g.write(b, MAP_WRITE_DISCARD, 0, &rows);
            b
        };
        g.context(ctx::CS_CONSTANTS, &[2, 1, at(&places)]);
        let desc = BufferDesc {
            misc: MISC_STRUCTURED,
            stride: STRIDE as u32,
            ..buffer((PLACES * 16 * STRIDE) as u32, BIND_UNORDERED)
        };
        let before = vec![0x5a; desc.bytes as usize];
        let particles = g.buffer(desc, Some(&before));
        let view = RtvDesc {
            format: 0,
            dimension: 1,
            union: [0, (PLACES * 16) as u32, 0],
        };
        let writable = g.create(dev::UNORDERED_VIEW, &[particles, at(&view)]);
        g.context(ctx::CS_WRITABLE, &[0, 1, at(&writable), 0]);
        g.context(ctx::CS_SHADER, &[shader, 0, 0]);
        g.context(ctx::DISPATCH, &[1, 1, 1]);
        let after = g.read_buffer(particles, desc.bytes);
        g.context(ctx::CLEAR_STATE, &[]);
        made.extend([places, writable, particles]);
        made.into_iter().for_each(|o| assert_eq!(g.release(o), 0));

        let written: Vec<usize> = (0..PLACES)
            .filter(|p| {
                let place = p * 16 * STRIDE..(p + 1) * 16 * STRIDE;
                after[place.clone()] != before[place]
            })
            .collect();
        assert_eq!(written, [3, 6, 9, 14], "{way}");
    }
    assert_eq!(g.release(shader), 0);
}

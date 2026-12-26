//! Runs a compute shader's own Direct3D code on the processor, one thread after the other: the answer the GPU's result
//! is compared with. Knows the instructions Halo 3's five compute shaders and Halo 2's two domain shaders use and
//! refuses any other.
use std::{cell::Cell, collections::BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
enum File {
    Temp,
    Indexed,
    Immediate,
    Constant,
    Icb,
    Resource,
    Unordered,
    Sampler,
    ThreadId,
    Corner,
    Domain,
    Output,
    Null,
}
#[derive(Clone, Debug)]
struct Operand {
    file: File,
    /// Component read for each of x, y, z, w.
    from: [usize; 4],
    mask: u32,
    negative: bool,
    absolute: bool,
    index: Vec<(u32, Option<Operand>)>,
    value: [u32; 4],
}
#[derive(Debug)]
struct Step {
    op: u32,
    saturate: bool,
    if_not_zero: bool,
    operands: Vec<Operand>,
    /// For `if`, `else`, `loop`, `endloop`, `breakc`: where to go on.
    to: usize,
}
pub struct Program {
    steps: Vec<Step>,
    icb: Vec<[u32; 4]>,
}

/// What a dispatch reads and writes. Buffers are (stride in bytes, words).
pub struct World {
    pub constants: Vec<Vec<[u32; 4]>>,
    pub resources: Vec<(usize, Vec<u32>)>,
    pub unordered: (usize, Vec<u32>),
    /// Every texture has the same value everywhere.
    pub texel: [f32; 4],
    /// Not 0: every calculated float is off by a few of its last bits, differently for each number here. Results that
    /// change a lot say nothing about the GPU, which rounds in its own way too.
    pub nudge: u32,
    pub patch: Patch,
}

/// What a slot has at a place.
pub type Texture = fn(u32, [u32; 4]) -> [u32; 4];

/// What only a domain shader has.
#[derive(Default)]
pub struct Patch {
    pub corners: Vec<Vec<[u32; 4]>>,
    /// The weights of the corners.
    pub at: [u32; 4],
    pub output: [[u32; 4]; 8],
    /// Texel or sample of texture `.0`, in place of `World::texel`.
    pub texture: Option<Texture>,
}

fn operand(t: &[u32], i: &mut usize) -> Operand {
    let mut next = || {
        *i += 1;
        t[*i - 1]
    };
    let k = next();
    let (mut negative, mut absolute) = (false, false);
    let mut more = k >> 31 != 0;
    while more {
        let x = next();
        more = x >> 31 != 0;
        if x & 63 == 1 {
            (negative, absolute) = (x >> 6 & 1 != 0, x >> 7 & 1 != 0);
        }
    }
    let file = match k >> 12 & 255 {
        0 => File::Temp,
        2 => File::Output,
        3 => File::Indexed,
        4 => File::Immediate,
        6 => File::Sampler,
        7 => File::Resource,
        8 => File::Constant,
        9 => File::Icb,
        13 => File::Null,
        25 => File::Corner,
        28 => File::Domain,
        30 => File::Unordered,
        32 => File::ThreadId,
        n => panic!("operand type {n}"),
    };
    let mut value = [0; 4];
    if file == File::Immediate {
        value = match k & 3 {
            1 => [next(); 4],
            _ => [next(), next(), next(), next()],
        };
    }
    let mut index = vec![];
    for d in 0..k >> 20 & 3 {
        index.push(match k >> (22 + 3 * d) & 7 {
            0 => (t[inc(i)], None),
            2 => (0, Some(operand(t, i))),
            3 => (t[inc(i)], Some(operand(t, i))),
            n => panic!("index representation {n}"),
        });
    }
    let bits = k >> 4;
    let (from, mask) = match (k & 3, k >> 2 & 3) {
        (2, 0) => ([0, 1, 2, 3], bits & 15),
        (2, 1) => ([0, 2, 4, 6].map(|n| (bits >> n & 3) as usize), 15),
        (2, _) => ([(bits & 3) as usize; 4], 15),
        _ => ([0, 1, 2, 3], 15),
    };
    Operand {
        file,
        from,
        mask,
        negative,
        absolute,
        index,
        value,
    }
}
fn inc(i: &mut usize) -> usize {
    *i += 1;
    *i - 1
}

const IF: u32 = 31;
const ELSE: u32 = 18;
const ENDIF: u32 = 21;
const LOOP: u32 = 48;
const ENDLOOP: u32 = 22;
const BREAK: u32 = 2;
const BREAKC: u32 = 3;

impl Program {
    pub fn read(dxbc: &[u8]) -> Self {
        let word = |at: usize| u32::from_le_bytes(dxbc[at..at + 4].try_into().expect("4 bytes"));
        let chunk = (0..word(28) as usize)
            .map(|n| word(32 + 4 * n) as usize)
            .find(|at| matches!(&dxbc[*at..at + 4], b"SHEX" | b"SHDR"))
            .expect("code");
        let t: Vec<u32> = (0..word(chunk + 4) as usize / 4)
            .map(|n| word(chunk + 8 + 4 * n))
            .collect();
        let (mut steps, mut icb, mut open, mut i) = (Vec::<Step>::new(), vec![], vec![], 2);
        while i < t[1] as usize {
            let (k, op) = (t[i], t[i] & 0x7ff);
            if op == 53 {
                let end = i + t[i + 1] as usize;
                assert_eq!(k >> 11, 3, "custom data that is no table of constants");
                icb = t[i + 2..end].as_chunks::<4>().0.to_vec();
                i = end;
                continue;
            }
            let end = i + (k >> 24 & 127) as usize;
            // 88 to 106 and 147 to 162 declare things.
            if !matches!(op, 88..=106 | 147..=162) {
                let mut at = i + 1;
                let mut more = k >> 31 != 0;
                while more {
                    more = t[inc(&mut at)] >> 31 != 0;
                }
                let mut operands = vec![];
                while at < end {
                    operands.push(operand(&t, &mut at));
                }
                let here = steps.len();
                match op {
                    IF | LOOP => open.push(vec![here]),
                    BREAK | BREAKC => {
                        let inner = open.iter_mut().rfind(|o| steps[o[0]].op == LOOP);
                        inner.expect("inside a loop").push(here);
                    }
                    ELSE => {
                        let o = open.last_mut().expect("inside an if");
                        steps[o[0]].to = here + 1;
                        o.push(here);
                    }
                    ENDIF => {
                        let last = *open.pop().expect("an open if").last().expect("not empty");
                        steps[last].to = here;
                    }
                    ENDLOOP => open
                        .pop()
                        .expect("an open loop")
                        .iter()
                        .for_each(|s| steps[*s].to = here + 1),
                    _ => {}
                }
                let back = match op {
                    ENDLOOP => {
                        steps
                            .iter()
                            .rposition(|s| s.op == LOOP && s.to == here + 1)
                            .expect("its loop")
                            + 1
                    }
                    _ => 0,
                };
                steps.push(Step {
                    op,
                    saturate: k >> 13 & 1 != 0,
                    if_not_zero: k >> 18 & 1 != 0,
                    operands,
                    to: back,
                });
            }
            i = end;
        }
        assert!(open.is_empty());
        Self { steps, icb }
    }
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Runs the threads `0..threads`. `used` collects the instructions that ran. `None` if a thread takes too long or reads
    /// past the end of its constants, which the game's own never do: such inputs must not go to the GPU.
    pub fn run(&self, w: &mut World, threads: u32, used: &mut BTreeSet<usize>) -> Option<()> {
        (0..threads).try_for_each(|id| self.thread(w, id, used))
    }

    fn thread(&self, w: &mut World, id: u32, used: &mut BTreeSet<usize>) -> Option<()> {
        let mut s = Registers {
            temps: [[0; 4]; 64],
            indexed: [[0; 4]; 64],
            id,
            output: [[0; 4]; 8],
            icb: &self.icb,
            outside: Cell::new(false),
        };
        let mut at = 0;
        for _ in 0..100_000 {
            if s.outside.get() {
                return None;
            }
            let step = &self.steps[at];
            used.insert(at);
            at += 1;
            let o = &step.operands;
            // A minus means another thing for whole numbers: add, compare, multiply, largest, to float.
            let whole_number = matches!(step.op, 30 | 32 | 33 | 35 | 36 | 43);
            let a = |n: usize| match whole_number && o[n].negative {
                true => s.get(w, &o[n]).map(|v| (v ^ 1 << 31).wrapping_neg()),
                false => s.get(w, &o[n]),
            };
            let f = |n: usize| a(n).map(|v| f32::from_bits(flushed(v)));
            let one = |g: &dyn Fn(f32) -> f32, n: usize| f(n).map(|v| g(v).to_bits());
            let two = |g: &dyn Fn(f32, f32) -> f32| {
                let (x, y) = (f(1), f(2));
                [0, 1, 2, 3].map(|c| g(x[c], y[c]).to_bits())
            };
            let is = |g: &dyn Fn(f32, f32) -> bool| {
                let (x, y) = (f(1), f(2));
                [0, 1, 2, 3].map(|c| if g(x[c], y[c]) { u32::MAX } else { 0 })
            };
            let whole = |g: &dyn Fn(u32, u32) -> u32| {
                let (x, y) = (a(1), a(2));
                [0, 1, 2, 3].map(|c| g(x[c], y[c]))
            };
            let all = |b: bool| if b { u32::MAX } else { 0 };
            // Where products are added up, each may be rounded on its own, or not at all: a sum near 0 depends on it.
            let floats = |w: &World, n: usize| s.get(w, &o[n]).map(|v| f32::from_bits(flushed(v)));
            let products = |w: &mut World| {
                let (x, y) = (floats(w, 1), floats(w, 2));
                let p = [0, 1, 2, 3].map(|c| flushed((x[c] * y[c]).to_bits()));
                nudged(w, p, -23).map(f32::from_bits)
            };
            let result = match step.op {
                0 => two(&|x, y| x + y),
                1 => whole(&|x, y| x & y),
                BREAKC => {
                    if (a(0)[0] != 0) == step.if_not_zero {
                        at = step.to;
                    }
                    continue;
                }
                14 => two(&|x, y| x / y),
                16 | 17 => {
                    let n = step.op as usize - 13;
                    [products(w)[..n].iter().sum::<f32>().to_bits(); 4]
                }
                BREAK | ELSE | ENDLOOP => {
                    at = step.to;
                    continue;
                }
                ENDIF | LOOP => continue,
                24 => is(&|x, y| x == y),
                25 => one(&f32::exp2, 1),
                26 => one(&|v| v - v.floor(), 1),
                27 => f(1).map(|v| v as i32 as u32),
                28 => f(1).map(|v| v as u32),
                29 => is(&|x, y| x >= y),
                30 => whole(&u32::wrapping_add),
                IF => {
                    if (a(0)[0] != 0) != step.if_not_zero {
                        at = step.to;
                    }
                    continue;
                }
                32 => whole(&|x, y| all(x == y)),
                33 => whole(&|x, y| all(x as i32 >= y as i32)),
                35 => {
                    let (x, y, z) = (a(1), a(2), a(3));
                    [0, 1, 2, 3].map(|c| x[c].wrapping_mul(y[c]).wrapping_add(z[c]))
                }
                36 => whole(&|x, y| (x as i32).max(y as i32) as u32),
                38 => {
                    let (x, y) = (a(2), a(3));
                    s.set(
                        w,
                        &o[1],
                        [0, 1, 2, 3].map(|c| x[c].wrapping_mul(y[c])),
                        false,
                    );
                    continue;
                }
                45 => {
                    let look = w.patch.texture.expect("a texture");
                    let v = look(o[2].index[0].0, a(1));
                    o[2].from.map(|c| v[c])
                }
                40 => a(1).map(u32::wrapping_neg),
                41 => whole(&|x, y| x << (y & 31)),
                43 => a(1).map(|v| (v as i32 as f32).to_bits()),
                47 => one(&f32::log2, 1),
                49 => is(&|x, y| x < y),
                50 => {
                    let (p, z) = (products(w), floats(w, 3));
                    [0, 1, 2, 3].map(|c| (p[c] + z[c]).to_bits())
                }
                52 => two(&f32::max),
                54 => a(1),
                55 => {
                    let (x, y, z) = (a(1), a(2), a(3));
                    [0, 1, 2, 3].map(|c| if x[c] != 0 { y[c] } else { z[c] })
                }
                56 => two(&|x, y| x * y),
                59 => a(1).map(|v| !v),
                60 => whole(&|x, y| x | y),
                62 => {
                    w.patch.output = s.output;
                    return Some(());
                }
                65 => one(&f32::floor, 1),
                68 => one(&|v| 1.0 / v.sqrt(), 1),
                72 => {
                    let v = match w.patch.texture {
                        Some(look) => look(o[2].index[0].0, a(1)),
                        None => w.texel.map(f32::to_bits),
                    };
                    o[2].from.map(|c| v[c])
                }
                75 => one(&f32::sqrt, 1),
                77 => {
                    let (sin, cos) = (one(&f32::sin, 2), one(&f32::cos, 2));
                    let (sin, cos) = (nudged(w, sin, -16), nudged(w, cos, -16));
                    s.set(w, &o[0], sin, step.saturate);
                    s.set(w, &o[1], cos, step.saturate);
                    continue;
                }
                79 => whole(&|x, y| all(x < y)),
                85 => whole(&|x, y| x >> (y & 31)),
                86 => a(1).map(|v| (v as f32).to_bits()),
                87 => whole(&|x, y| x ^ y),
                130 => f(1).map(to_half),
                131 => a(1).map(|v| from_half(v & 0xffff).to_bits()),
                136 => a(1).map(|v| if v == 0 { u32::MAX } else { v.trailing_zeros() }),
                138 | 139 => {
                    let (width, offset, v) = (a(1), a(2), a(3));
                    [0, 1, 2, 3].map(|c| {
                        let (n, at) = (width[c] & 31, offset[c] & 31);
                        let up = 32 - (n + at).min(32);
                        match (n, step.op) {
                            (0, _) => 0,
                            (_, 138) => v[c] << up >> (32 - n.min(32 - at)),
                            _ => ((v[c] << up) as i32 >> (32 - n.min(32 - at))) as u32,
                        }
                    })
                }
                140 => {
                    let (width, offset, v, base) = (a(1), a(2), a(3), a(4));
                    [0, 1, 2, 3].map(|c| {
                        let mask = ((1u32 << (width[c] & 31)) - 1) << (offset[c] & 31);
                        v[c] << (offset[c] & 31) & mask | base[c] & !mask
                    })
                }
                167 => {
                    let at = [a(1)[0] as usize, a(2)[0] as usize];
                    let (stride, words) = match (o[3].file, o[3].index[0].0) {
                        (File::Unordered, 0) => &w.unordered,
                        (File::Resource, n) => &w.resources[n as usize],
                        (file, n) => panic!("a structure from {file:?} {n}"),
                    };
                    let start = (at[0] * stride + at[1]) / 4;
                    o[3].from
                        .map(|c| words.get(start + c).copied().unwrap_or(0))
                }
                168 => {
                    let (n, offset, v) = (a(1)[0] as usize, a(2)[0] as usize, a(3));
                    assert_eq!((o[0].file, o[0].index[0].0), (File::Unordered, 0));
                    let start = (n * w.unordered.0 + offset) / 4;
                    for c in (0..4).filter(|c| o[0].mask >> c & 1 != 0) {
                        if let Some(to) = w.unordered.1.get_mut(start + c) {
                            *to = v[c];
                        }
                    }
                    continue;
                }
                n => panic!("instruction {n}"),
            };
            let result = match step.op {
                0 | 14 | 16 | 17 | 50 | 56 | 72 => nudged(w, result.map(flushed), -20),
                25 | 47 | 68 | 75 => nudged(w, result.map(flushed), -16),
                _ => result,
            };
            s.set(w, &o[0], result, step.saturate);
        }
        None
    }
}

/// Direct3D and the GPU both take floats too small for the usual form as 0.
fn flushed(v: u32) -> u32 {
    if v & 0x7f80_0000 == 0 { v & 1 << 31 } else { v }
}

/// Off by at most one part in 2 to the `-most`: Metal promises less for sine, logarithm and roots than for sums.
fn nudged(w: &mut World, v: [u32; 4], most: i32) -> [u32; 4] {
    v.map(|v| {
        let f = f32::from_bits(v);
        if w.nudge == 0 || f == 0.0 || !f.is_finite() {
            return v;
        }
        w.nudge = w.nudge.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f) | 1;
        (f * (1.0 + ((w.nudge >> 16) as f32 / 32768.0 - 1.0) * 2f32.powi(most))).to_bits()
    })
}

struct Registers<'a> {
    temps: [[u32; 4]; 64],
    indexed: [[u32; 4]; 64],
    id: u32,
    output: [[u32; 4]; 8],
    icb: &'a [[u32; 4]],
    outside: Cell<bool>,
}
impl Registers<'_> {
    fn index(&self, w: &World, o: &Operand, n: usize) -> usize {
        let (fixed, relative) = &o.index[n];
        let more = relative.as_ref().map_or(0, |r| self.get(w, r)[0]);
        fixed.wrapping_add(more) as usize
    }
    fn inside(&self, rows: &[[u32; 4]], n: usize) -> [u32; 4] {
        rows.get(n).copied().unwrap_or_else(|| {
            self.outside.set(true);
            [0; 4]
        })
    }
    fn get(&self, w: &World, o: &Operand) -> [u32; 4] {
        let v = match o.file {
            File::Temp => self.temps[o.index[0].0 as usize],
            File::Indexed => self.indexed[self.index(w, o, 1)],
            File::Immediate => o.value,
            File::Constant => {
                let row = self.index(w, o, 1);
                self.inside(&w.constants[o.index[0].0 as usize], row)
            }
            File::Icb => self.inside(self.icb, self.index(w, o, 0)),
            File::ThreadId => [self.id, 0, 0, 0],
            File::Domain => w.patch.at,
            File::Corner => w.patch.corners[self.index(w, o, 0)][self.index(w, o, 1)],
            f => panic!("a value from {f:?}"),
        };
        o.from.map(|c| {
            let mut v = v[c];
            if o.absolute {
                v &= !(1 << 31);
            }
            if o.negative {
                v ^= 1 << 31;
            }
            v
        })
    }
    fn set(&mut self, w: &World, o: &Operand, v: [u32; 4], saturate: bool) {
        let to = match o.file {
            File::Temp => &mut self.temps[o.index[0].0 as usize],
            File::Indexed => {
                let n = self.index(w, o, 1);
                &mut self.indexed[n]
            }
            File::Output => &mut self.output[o.index[0].0 as usize],
            File::Null => return,
            f => panic!("a result to {f:?}"),
        };
        for c in (0..4).filter(|c| o.mask >> c & 1 != 0) {
            to[c] = match saturate {
                // Not a number counts as 0.
                true if f32::from_bits(v[c]) > 0.0 => f32::from_bits(v[c]).min(1.0).to_bits(),
                true => 0,
                false => v[c],
            };
        }
    }
}

pub fn from_half(h: u32) -> f32 {
    let sign = if h >> 15 & 1 != 0 { -1.0 } else { 1.0 };
    let part = (h & 1023) as f32;
    sign * match h >> 10 & 31 {
        0 => part * 2f32.powi(-24),
        31 if part == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + part / 1024.0) * 2f32.powi(e as i32 - 15),
    }
}
/// The nearest half; the one with an even last bit if two are equally near.
pub fn to_half(v: f32) -> u32 {
    let sign = v.to_bits() >> 16 & 0x8000;
    let a = v.abs();
    if a.is_nan() {
        return sign | 0x7e00;
    }
    if a >= 65520.0 {
        return sign | 0x7c00;
    }
    let e = (a.to_bits() >> 23) as i32 - 127;
    let step = 2f32.powi(e.max(-14) - 10);
    let n = (a / step).round_ties_even() as u32;
    sign | if e < -14 {
        n
    } else {
        (((e + 15) as u32) << 10) + n - 1024
    }
}

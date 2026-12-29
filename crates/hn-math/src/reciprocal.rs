//! `rcpps` and `rsqrtps`: Intel's quick estimates of 1/x and 1/sqrt(x). The converted games do not use this module:
//! their code divides (`y0_rcpps` in `convert/include/y0rt.h`). Halo CE has 2,226 such instructions, Halo 3 22
//! (`docs/measured-facts.md`). Only the check program calls what is here.
//!
//! Intel's manual fixes the special cases and allows an error of 1.5 * 2^-12 elsewhere, so the exact bits depend on the
//! processor. Which ones count is decided by today's app, as recorded by the referee (docs/plan.md 1.7):
//!
//! * Without a [`Table`], the answer is the divided one, 1/x or 1/sqrt(x), well inside the limit.
//! * [`Table::from_recording`] turns a recording into a small table that repeats it bit for bit. [`install`] puts it to
//!   use, before the game starts.
//!
//! A recording has an answer for every fraction, but the exponent only moves the result. So a table needs 1/x for one
//! exponent, 1/sqrt(x) for two, and the few numbers around 2^126 whose reciprocal is almost too small. `from_recording`
//! checks that all of this is true of the recording, and refuses it otherwise.
use core::arch::aarch64::*;
use hn_abi::Xmm;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// 1/x
    Rcp,
    /// 1/sqrt(x)
    Rsqrt,
}
use Operation::{Rcp, Rsqrt};

/// The largest error Intel allows, as a part of the true result.
pub const LIMIT: f64 = 1.5 / 4096.0;

const INFINITY: u32 = 0x7f80_0000;
const SMALLEST_NORMAL: u32 = 0x0080_0000;
/// Sizes from here have a reciprocal that may be too small for a normal float, which Intel then makes zero.
const EDGE: u32 = 0x7e7f_e801;
/// Sizes from here always have.
const TOO_LARGE: u32 = 0x7e80_0c01;
const EDGE_COUNT: usize = (TOO_LARGE - EDGE) as usize;
const FRACTIONS: u32 = 1 << 23;

/// The answers that Intel's manual gives in full (volume 2, RCPPS and RSQRTPS).
fn fixed(op: Operation, x: u32) -> Option<u32> {
    let (sign, size) = (x & 1 << 31, x & !(1 << 31));
    if size > INFINITY {
        Some(x | 0x0040_0000)
    } else if size < SMALLEST_NORMAL {
        Some(sign | INFINITY) // very small numbers count as zero
    } else if op == Rsqrt && sign != 0 {
        Some(0xffc0_0000)
    } else if size == INFINITY || op == Rcp && size >= TOO_LARGE {
        Some(sign)
    } else {
        None
    }
}

/// For x that is not [`fixed`]. Zero instead of a result below the normal floats.
fn divided(op: Operation, x: u32) -> u32 {
    let v = f32::from_bits(x);
    let y = match op {
        Rcp => 1.0 / v,
        Rsqrt => 1.0 / v.sqrt(),
    };
    if y.abs() < f32::MIN_POSITIVE {
        x & 1 << 31
    } else {
        y.to_bits()
    }
}

/// Does Intel's manual allow `y` as the answer for `x`? The referee's own rule, `referee/code_compare/reciprocals.py`.
pub fn allowed(op: Operation, x: u32, y: u32) -> bool {
    if let Some(only) = fixed(op, x) {
        return y == only;
    }
    let (size, got) = (x & !(1 << 31), y & !(1 << 31));
    if (x ^ y) >> 31 != 0 {
        return false;
    }
    if got == 0 {
        return op == Rcp && size >= EDGE;
    }
    let v = f64::from(f32::from_bits(size));
    let exact = if op == Rcp { 1.0 / v } else { 1.0 / v.sqrt() };
    got < INFINITY && (f64::from(f32::from_bits(got)) - exact).abs() <= LIMIT * exact
}

/// The answers for all fractions at one exponent.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// Equal to [`divided`].
    Divided,
    /// One answer for every 2^shift neighbouring fractions.
    Steps { shift: u32, answers: Vec<u32> },
}

impl Row {
    fn new(op: Operation, first: u32, recorded: &impl Fn(Operation, u32) -> u32) -> Self {
        let answers: Vec<u32> = (first..first + FRACTIONS)
            .map(|x| recorded(op, x))
            .collect();
        if answers
            .iter()
            .zip(first..)
            .all(|(&y, x)| y == divided(op, x))
        {
            return Self::Divided;
        }
        // The first place where the answer changes, as a power of two, for all places together.
        let changes = answers.windows(2).zip(1u32..).filter(|(w, _)| w[0] != w[1]);
        let shift = changes.fold(23, |shift, (_, i)| shift.min(i.trailing_zeros()));
        Self::Steps {
            shift,
            answers: answers.into_iter().step_by(1 << shift).collect(),
        }
    }

    fn answer(&self, op: Operation, x: u32) -> u32 {
        match self {
            Self::Divided => divided(op, x),
            Self::Steps { shift, answers } => answers[((x & (FRACTIONS - 1)) >> shift) as usize],
        }
    }
}

/// Recorded answers, made small. See the top of this file.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// 1/x for x from 1 to 2, 1/sqrt(x) from 1 to 2, and 1/sqrt(x) from 0.5 to 1.
    rows: [Row; 3],
    /// 1/x for sizes from [`EDGE`] to [`TOO_LARGE`].
    edge: Vec<u32>,
}

/// Where each row starts.
const ROWS: [(Operation, u32); 3] = [(Rcp, 127 << 23), (Rsqrt, 127 << 23), (Rsqrt, 126 << 23)];
/// The exponents a recording has in full. All others follow from these.
pub const RECORDED_EXPONENTS: [u32; 6] = [0, 126, 127, 253, 254, 255];
const MAGIC: &[u8; 8] = b"HNRECIP1";

/// Why a recording or a file is not usable.
#[derive(Debug, PartialEq)]
pub enum BadTable {
    /// Intel does not allow this many of the recorded answers. The referee has to rule (docs/plan.md 1.7).
    Outside {
        count: u64,
        first: (Operation, u32, u32),
    },
    /// This many answers do not follow from the others by moving the exponent, so the table cannot repeat them.
    Irregular {
        count: u64,
        first: (Operation, u32, u32),
    },
    /// The file is cut off, damaged or something else.
    Damaged,
}

impl Table {
    /// `recorded` gives today's app's answer for any x whose exponent is in [`RECORDED_EXPONENTS`].
    pub fn from_recording(recorded: impl Fn(Operation, u32) -> u32) -> Result<Self, BadTable> {
        let count = |wrong: &dyn Fn(Operation, u32, u32) -> bool| {
            let (mut count, mut first) = (0, None);
            for (op, x) in recorded_inputs() {
                let y = recorded(op, x);
                if wrong(op, x, y) {
                    count += 1;
                    first = first.or(Some((op, x, y)));
                }
            }
            first.map(|first| (count, first))
        };
        if let Some((count, first)) = count(&|op, x, y| !allowed(op, x, y)) {
            return Err(BadTable::Outside { count, first });
        }
        let table = Self {
            rows: ROWS.map(|(op, first)| Row::new(op, first, &recorded)),
            edge: (EDGE..TOO_LARGE)
                .map(|x| {
                    if x >> 23 == 253 {
                        recorded(Rcp, x)
                    } else {
                        u32::MAX
                    }
                })
                .collect(),
        };
        // The end of exponent 252 is not recorded, so it follows from the row like everything before it.
        let edge = (EDGE..TOO_LARGE).zip(&table.edge);
        let edge = edge
            .map(|(x, &y)| {
                if y == u32::MAX {
                    table.moved(Rcp, x)
                } else {
                    y
                }
            })
            .collect();
        let table = Self { edge, ..table };
        if let Some((count, first)) = count(&|op, x, y| table.answer(op, x) != y) {
            return Err(BadTable::Irregular { count, first });
        }
        Ok(table)
    }

    pub fn answer(&self, op: Operation, x: u32) -> u32 {
        let size = x & !(1 << 31);
        if let Some(y) = fixed(op, x) {
            y
        } else if op == Rcp && size >= EDGE {
            self.edge[(size - EDGE) as usize] | x & 1 << 31
        } else {
            self.moved(op, size) | x & 1 << 31
        }
    }

    /// The row's answer with its exponent moved. For normal, positive x with a normal result.
    fn moved(&self, op: Operation, x: u32) -> u32 {
        let exponent = x >> 23;
        let (row, base, down) = match op {
            Rcp => (0, 127, exponent as i32 - 127),
            Rsqrt if exponent & 1 == 1 => (1, 127, (exponent as i32 - 127) / 2),
            Rsqrt => (2, 126, (exponent as i32 - 126) / 2),
        };
        let y = self.rows[row].answer(op, base << 23 | x & (FRACTIONS - 1));
        y.wrapping_sub((down << 23) as u32)
    }

    /// True if dividing gives this operation's recorded answers, so that no lookup is needed.
    pub fn is_divided(&self, op: Operation) -> bool {
        match op {
            Rcp => {
                let edge = (EDGE..TOO_LARGE).zip(&self.edge);
                self.rows[0] == Row::Divided && edge.into_iter().all(|(x, &y)| y == divided(op, x))
            }
            Rsqrt => self.rows[1..] == [Row::Divided, Row::Divided],
        }
    }

    /// For the three rows: how many neighbouring fractions share an answer, or none if the row is just divided.
    pub fn steps(&self) -> [Option<u32>; 3] {
        [0, 1, 2].map(|i| match self.rows[i] {
            Row::Divided => None,
            Row::Steps { shift, .. } => Some(1 << shift),
        })
    }

    /// The file: [`MAGIC`]; per row its shift (or 255 for divided) and answers; the edge; a checksum. All little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let mut put = |words: &[u32]| words.iter().for_each(|w| out.extend(w.to_le_bytes()));
        for row in &self.rows {
            match row {
                Row::Divided => put(&[255]),
                Row::Steps { shift, answers } => {
                    put(&[*shift]);
                    put(answers);
                }
            }
        }
        put(&self.edge);
        let sum = checksum(&out);
        out.extend(sum.to_le_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, BadTable> {
        let read = || {
            let (body, sum) = bytes.split_last_chunk::<8>()?;
            if checksum(body) != u64::from_le_bytes(*sum) {
                return None;
            }
            let (words, rest) = body.strip_prefix(MAGIC)?.as_chunks::<4>();
            let mut words = words.iter().map(|w| u32::from_le_bytes(*w));
            let mut take = |count: usize| {
                let taken: Vec<u32> = words.by_ref().take(count).collect();
                (taken.len() == count).then_some(taken)
            };
            let mut row = || match take(1)?[0] {
                255 => Some(Row::Divided),
                shift @ 0..=23 => Some(Row::Steps {
                    shift,
                    answers: take(1 << (23 - shift))?,
                }),
                _ => None,
            };
            let rows = [row()?, row()?, row()?];
            let edge = take(EDGE_COUNT)?;
            (rest.is_empty() && words.next().is_none()).then_some(Self { rows, edge })
        };
        read().ok_or(BadTable::Damaged)
    }
}

/// Every x that a recording answers.
pub fn recorded_inputs() -> impl Iterator<Item = (Operation, u32)> {
    [Rcp, Rsqrt].into_iter().flat_map(|op| {
        [0, 1 << 31].into_iter().flat_map(move |sign| {
            RECORDED_EXPONENTS
                .into_iter()
                .flat_map(move |e| (0..FRACTIONS).map(move |f| (op, sign | e << 23 | f)))
        })
    })
}

/// FNV-1a, on words of 8 bytes. Against damage, not against intent.
fn checksum(bytes: &[u8]) -> u64 {
    let (words, rest) = bytes.as_chunks::<8>();
    let start = 0xcbf2_9ce4_8422_2325 ^ bytes.len() as u64;
    let step = |sum: u64, v: u64| (sum ^ v).wrapping_mul(0x0100_0000_01b3);
    let sum = words
        .iter()
        .fold(start, |sum, w| step(sum, u64::from_le_bytes(*w)));
    rest.iter().fold(sum, |sum, &b| step(sum, u64::from(b)))
}

struct Installed {
    table: Table,
    divided: [bool; 2],
}
static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// Makes [`rcpps`] and [`rsqrtps`] use this table from now on. Once, before the game starts; false if there is one.
pub fn install(table: Table) -> bool {
    let divided = [Rcp, Rsqrt].map(|op| table.is_divided(op));
    INSTALLED.set(Installed { table, divided }).is_ok()
}

/// One answer, from the installed table if there is one.
pub fn estimate(op: Operation, x: u32) -> u32 {
    match INSTALLED.get() {
        Some(i) => i.table.answer(op, x),
        None => fixed(op, x).unwrap_or_else(|| divided(op, x)),
    }
}

#[inline]
fn dividing_is_right(op: Operation) -> bool {
    INSTALLED.get().is_none_or(|i| i.divided[op as usize])
}

#[cold]
#[inline(never)]
fn one_by_one(op: Operation, x: uint32x4_t) -> uint32x4_t {
    // SAFETY: both types are 16 plain bytes.
    unsafe {
        let lanes: [u32; 4] = core::mem::transmute(x);
        core::mem::transmute(lanes.map(|x| estimate(op, x)))
    }
}

/// Four estimates of 1/x.
#[inline]
pub fn rcpps(x: uint32x4_t) -> uint32x4_t {
    // SAFETY: NEON is part of every arm64 Mac.
    unsafe {
        let size = vandq_u32(x, vdupq_n_u32(!(1 << 31)));
        let from_smallest = vsubq_u32(size, vdupq_n_u32(SMALLEST_NORMAL));
        let ordinary = vcltq_u32(from_smallest, vdupq_n_u32(EDGE - SMALLEST_NORMAL));
        if vminvq_u32(ordinary) != 0 && dividing_is_right(Rcp) {
            return vreinterpretq_u32_f32(vdivq_f32(vdupq_n_f32(1.0), vreinterpretq_f32_u32(x)));
        }
    }
    one_by_one(Rcp, x)
}

/// Four estimates of 1/sqrt(x).
#[inline]
pub fn rsqrtps(x: uint32x4_t) -> uint32x4_t {
    // SAFETY: NEON is part of every arm64 Mac.
    unsafe {
        let from_smallest = vsubq_u32(x, vdupq_n_u32(SMALLEST_NORMAL));
        let ordinary = vcltq_u32(from_smallest, vdupq_n_u32(INFINITY - SMALLEST_NORMAL));
        if vminvq_u32(ordinary) != 0 && dividing_is_right(Rsqrt) {
            let root = vsqrtq_f32(vreinterpretq_f32_u32(x));
            return vreinterpretq_u32_f32(vdivq_f32(vdupq_n_f32(1.0), root));
        }
    }
    one_by_one(Rsqrt, x)
}

fn to_vector(x: Xmm) -> uint32x4_t {
    // SAFETY: both types are 16 plain bytes.
    unsafe { core::mem::transmute(x) }
}
fn from_vector(x: uint32x4_t) -> Xmm {
    // SAFETY: both types are 16 plain bytes.
    unsafe { core::mem::transmute(x) }
}

hn_abi::host_fn! {
    /// [`rcpps`] for converted C; see `include/hn_math.h`.
    native pub fn hn_rcpps(x: Xmm) -> Xmm {
        from_vector(rcpps(to_vector(x)))
    }
}
hn_abi::host_fn! {
    /// [`rsqrtps`] for converted C; see `include/hn_math.h`.
    native pub fn hn_rsqrtps(x: Xmm) -> Xmm {
        from_vector(rsqrtps(to_vector(x)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built_in() -> Table {
        Table {
            rows: [Row::Divided, Row::Divided, Row::Divided],
            edge: (EDGE..TOO_LARGE).map(|x| divided(Rcp, x)).collect(),
        }
    }

    #[test]
    fn special_values() {
        for (op, x, y) in [
            (Rcp, 0, 0x7f80_0000),
            (Rcp, 0x8000_0000, 0xff80_0000),
            (Rcp, 0x807f_ffff, 0xff80_0000),
            (Rcp, 0x7f80_0000, 0),
            (Rcp, 0xff80_0000, 0x8000_0000),
            (Rcp, 0x7e80_0000, 0x0080_0000),
            (Rcp, 0xfe80_0001, 0x8000_0000),
            (Rcp, 0x7f7f_ffff, 0),
            (Rcp, 0x7f80_0001, 0x7fc0_0001),
            (Rsqrt, 0x8000_0000, 0xff80_0000),
            (Rsqrt, 0x8000_0001, 0xff80_0000),
            (Rsqrt, 0xbf80_0000, 0xffc0_0000),
            (Rsqrt, 0xff80_0000, 0xffc0_0000),
            (Rsqrt, 0x7f80_0000, 0),
            (Rsqrt, 0xffa0_0000, 0xffe0_0000),
            (Rsqrt, 0x4080_0000, 0x3f00_0000),
        ] {
            assert_eq!(estimate(op, x), y, "{op:?} {x:08x}");
            assert_eq!(built_in().answer(op, x), y, "{op:?} {x:08x} from a table");
            assert!(allowed(op, x, y));
        }
    }

    #[test]
    fn the_limit_is_intels() {
        let limit = 0x3f80_0000 + 0xc00; // 1.5 * 2^-12 above 1
        assert!(allowed(Rcp, 0x3f80_0000, limit) && !allowed(Rcp, 0x3f80_0000, limit + 1));
        assert!(!allowed(Rcp, 1, 0x7f7f_ffff) && !allowed(Rcp, 0x3f80_0000, 0xbf80_0000));
        assert!(allowed(Rcp, 0x7e80_0001, 0) && !allowed(Rcp, 0x7e7f_e800, 0));
    }

    #[test]
    fn exponents_move() {
        let table = built_in();
        for i in 0..2_000_000u32 {
            let x = i.wrapping_mul(0x9e37_79b1);
            for op in [Rcp, Rsqrt] {
                assert_eq!(table.answer(op, x), estimate(op, x), "{op:?} {x:08x}");
            }
        }
    }

    #[test]
    fn damaged_files_are_refused() {
        let table = Table {
            rows: [
                Row::Steps {
                    shift: 22,
                    answers: vec![0x3f80_0000, 0x3f2a_a000],
                },
                Row::Divided,
                Row::Divided,
            ],
            ..built_in()
        };
        let good = table.to_bytes();
        assert_eq!(Table::from_bytes(&good), Ok(table));
        for cut in [0, 7, 8, 15, good.len() - 1] {
            assert_eq!(Table::from_bytes(&good[..cut]), Err(BadTable::Damaged));
        }
        for place in [0, 8, 12, 5000, good.len() - 1] {
            let mut bad = good.clone();
            bad[place] ^= 1;
            assert_eq!(Table::from_bytes(&bad), Err(BadTable::Damaged));
        }
    }
}

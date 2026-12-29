//! A compiled Direct3D shader ("DXBC"): identity, chunks, stage, signatures. Moved here from Step 0 with its tests.
use crate::{
    Res,
    bytes::{text_at, u32_at},
};
use hn_abi::pipeline::ShaderId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Pixel,
    Vertex,
    Compute,
}

/// One line of an input or output signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub semantic: String,
    pub index: u32,
    /// `D3D_NAME`, as the file has it.
    pub system_value: u32,
    /// 1 uint, 2 sint, 3 float
    pub component: u32,
    pub register: u32,
    pub mask: u8,
    /// Inputs: the components the shader really reads. Outputs: those it never writes.
    pub used: u8,
}

pub struct Dxbc<'a> {
    pub id: ShaderId,
    pub stage: Stage,
    /// The version word of the code: stage << 16 | major << 4 | minor.
    pub version: u32,
    pub inputs: Vec<Param>,
    pub outputs: Vec<Param>,
    /// Name and contents, in the file's order.
    pub chunks: Vec<([u8; 4], &'a [u8])>,
}

fn signature(chunk: &[u8]) -> Res<Vec<Param>> {
    let count = u32_at(chunk, 0)? as usize;
    (0..count)
        .map(|i| {
            let o = 8 + i * 24;
            let masks = u32_at(chunk, o + 20)?;
            Ok(Param {
                semantic: text_at(chunk, u32_at(chunk, o)? as usize)?,
                index: u32_at(chunk, o + 4)?,
                system_value: u32_at(chunk, o + 8)?,
                component: u32_at(chunk, o + 12)?,
                register: u32_at(chunk, o + 16)?,
                mask: masks as u8,
                used: (masks >> 8) as u8,
            })
        })
        .collect()
}

/// One round of MD5 (RFC 1321) over a 64-byte block.
fn md5_block(state: &mut [u32; 4], block: &[u8; 64]) {
    static K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    const TURN: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    let word = |i: usize| {
        let o = 4 * i;
        u32::from_le_bytes([block[o], block[o + 1], block[o + 2], block[o + 3]])
    };
    let [mut a, mut b, mut c, mut d] = *state;
    for (i, &k) in K.iter().enumerate() {
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let sum = a.wrapping_add(f).wrapping_add(k).wrapping_add(word(g));
        (a, d, c) = (d, c, b);
        b = b.wrapping_add(sum.rotate_left(TURN[i / 16][i % 4]));
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d]) {
        *s = s.wrapping_add(v);
    }
}

/// The checksum in bytes 4..20 of a container: MD5 over everything after it,
/// with Microsoft's own ending in place of the standard one.
fn checksum(body: &[u8]) -> [u8; 16] {
    let mut state = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let (blocks, rest) = body.as_chunks::<64>();
    for b in blocks {
        md5_block(&mut state, b);
    }
    let bits = (body.len() as u32).wrapping_mul(8);
    let mut last = [0u8; 64];
    if rest.len() < 56 {
        last[4..4 + rest.len()].copy_from_slice(rest);
        last[4 + rest.len()] = 0x80;
    } else {
        let mut full = [0u8; 64];
        full[..rest.len()].copy_from_slice(rest);
        full[rest.len()] = 0x80;
        md5_block(&mut state, &full);
    }
    last[..4].copy_from_slice(&bits.to_le_bytes());
    last[60..].copy_from_slice(&((bits >> 2) | 1).to_le_bytes());
    md5_block(&mut state, &last);
    let mut out = [0u8; 16];
    for (o, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *o = s.to_le_bytes();
    }
    out
}

/// Puts chunks into a container with a right checksum. Same layout as Microsoft's.
pub fn container(chunks: &[([u8; 4], &[u8])]) -> Vec<u8> {
    let mut b = b"DXBC".to_vec();
    b.extend([0; 16]);
    let mut at = 32 + 4 * chunks.len() as u32;
    let total = at + chunks.iter().map(|c| 8 + c.1.len() as u32).sum::<u32>();
    for v in [1, total, chunks.len() as u32] {
        b.extend(v.to_le_bytes());
    }
    for c in chunks {
        b.extend(at.to_le_bytes());
        at += 8 + c.1.len() as u32;
    }
    for (name, body) in chunks {
        b.extend(name);
        b.extend((body.len() as u32).to_le_bytes());
        b.extend(*body);
    }
    let sum = checksum(&b[20..]);
    b[4..20].copy_from_slice(&sum);
    b
}

/// `D3DGetInputSignatureBlob`: a container that holds only the input signature.
pub fn input_signature_blob(code: &[u8]) -> Res<Vec<u8>> {
    let d = Dxbc::parse(code)?;
    let chunk = d
        .chunk(b"ISGN")
        .ok_or("the shader has no input signature")?;
    Ok(container(&[(*b"ISGN", chunk)]))
}

/// One operand of an instruction, and those that its indexes are made of: kind, and register if the code names one.
fn operand(words: &[u32], at: &mut usize, uses: &mut Vec<(u32, Option<u32>)>) -> Option<()> {
    let mut next = || {
        *at += 1;
        words.get(*at - 1).copied()
    };
    let token = next()?;
    let mut last = token;
    while last >> 31 == 1 {
        last = next()?;
    }
    let (parts, kind) = (token & 3, token >> 12 & 0xff);
    // A number written in the code itself, of 32 or 64 bits.
    if let 4 | 5 = kind {
        *at += if parts == 2 { 4 } else { 1 } * (kind as usize - 3);
        return (*at <= words.len()).then_some(());
    }
    let mine = uses.len();
    uses.push((kind, None));
    for i in 0..token >> 20 & 3 {
        match token >> (22 + 3 * i) & 7 {
            0 => {
                let n = *words.get(*at)?;
                *at += 1;
                if i == 0 {
                    uses[mine].1 = Some(n);
                }
            }
            2 => operand(words, at, uses)?,
            3 => {
                *at += 1;
                operand(words, at, uses)?;
            }
            _ => return None,
        }
    }
    Some(())
}

impl<'a> Dxbc<'a> {
    /// Registers this pixel shader reads and `vertex` leaves (partly) unwritten. Direct3D allows it and gives any value;
    /// Metal refuses to build the pipeline. Values the hardware makes itself (6 to 10: primitive, front face, ...) do
    /// not count.
    pub fn reads_unwritten(&self, vertex: &Dxbc) -> Vec<u32> {
        let written = |r: u32| {
            let same = vertex.outputs.iter().filter(|o| o.register == r);
            same.fold(0, |m, o| m | o.mask)
        };
        self.inputs
            .iter()
            .filter(|i| !(6..=10).contains(&i.system_value))
            .filter(|i| i.used & !written(i.register) != 0)
            .map(|i| i.register)
            .collect()
    }

    /// The output registers that depend on input register `v`, for a shader that uses it for nothing but writing them
    /// straight from it. `None` if it does more with it, or does something this does not follow.
    pub fn handed_on(&self, v: u32) -> Option<Vec<u32>> {
        const INPUT: u32 = 1;
        const OUTPUT: u32 = 2;
        let code: Vec<_> = self
            .code()
            .ok()?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w))
            .collect();
        let (mut rest, mut out) = (&code[..], vec![]);
        while let Some(&first) = rest.first() {
            let op = first & 0x7ff;
            // A table of constants says its length in the second word.
            let long = match op {
                53 => *rest.get(1)?,
                _ => first >> 24 & 0x7f,
            } as usize;
            if long == 0 || long > rest.len() {
                return None;
            }
            let words;
            (words, rest) = rest.split_at(long);
            // Declarations use nothing.
            if matches!(op, 53 | 88..=106 | 143..=162) {
                continue;
            }
            let (mut at, mut last) = (1, first);
            while last >> 31 == 1 {
                last = *words.get(at)?;
                at += 1;
            }
            let mut uses = vec![];
            while at < words.len() {
                operand(words, &mut at, &mut uses)?;
            }
            let ours = |u: &(u32, Option<u32>)| u.0 == INPUT && u.1.is_none_or(|n| n == v);
            if uses.iter().any(ours) {
                match uses[0] {
                    (OUTPUT, Some(o)) => out.push(o),
                    _ => return None,
                }
            }
        }
        Some(out)
    }

    pub fn chunk(&self, name: &[u8; 4]) -> Option<&'a [u8]> {
        self.chunks.iter().find(|c| c.0 == *name).map(|c| c.1)
    }

    /// The shader's code, without the 8 bytes of version and length in front.
    pub fn code(&self) -> Res<&'a [u8]> {
        let c = self.chunk(b"SHEX").or_else(|| self.chunk(b"SHDR"));
        c.and_then(|c| c.get(8..))
            .ok_or_else(|| "no shader code".into())
    }

    /// Damaged files stop here. airconv must never see one: it can abort, hang, or turn it into different code without a
    /// word.
    pub fn parse(b: &'a [u8]) -> Res<Self> {
        if b.get(..4) != Some(b"DXBC") || b.len() < 32 {
            return Err("not a DXBC container".into());
        }
        let says = u32_at(b, 24)?;
        if says as usize != b.len() {
            return Err(format!("damaged: {} bytes, header says {says}", b.len()));
        }
        if checksum(&b[20..]) != b[4..20] {
            return Err("damaged: its contents do not match its checksum".into());
        }
        let mut id = [0; 16];
        id.copy_from_slice(&b[4..20]);
        let (mut chunks, mut version) = (vec![], None);
        for i in 0..u32_at(b, 28)? as usize {
            let o = u32_at(b, 32 + 4 * i)? as usize;
            let len = u32_at(b, o + 4)? as usize;
            let body = b
                .get(o + 8..)
                .and_then(|r| r.get(..len))
                .ok_or("chunk past the end")?;
            let name = [b[o], b[o + 1], b[o + 2], b[o + 3]];
            match &name {
                b"ISG1" | b"OSG1" | b"OSG5" => return Err("newer signature chunk".into()),
                b"SHEX" | b"SHDR" => version = Some(u32_at(body, 0)?),
                _ => {}
            }
            chunks.push((name, body));
        }
        let version = version.ok_or("no shader code")?;
        let mut d = Self {
            id: ShaderId(id),
            stage: match version >> 16 {
                0 => Stage::Pixel,
                1 => Stage::Vertex,
                5 => Stage::Compute,
                n => return Err(format!("shader stage {n} is not supported here")),
            },
            version,
            inputs: vec![],
            outputs: vec![],
            chunks,
        };
        d.inputs = d.chunk(b"ISGN").map_or(Ok(vec![]), signature)?;
        d.outputs = d.chunk(b"OSGN").map_or(Ok(vec![]), signature)?;
        Ok(d)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn pixel(padding: usize) -> Vec<u8> {
        let mut code = 0x50u32.to_le_bytes().to_vec(); // ps_5_0
        code.extend(vec![7; padding]);
        container(&[(*b"SHEX", &code)])
    }

    #[test]
    fn a_whole_container_is_accepted_at_every_length() {
        // Both endings of the checksum, and the edges between them.
        for padding in 0..130 {
            assert_eq!(Dxbc::parse(&pixel(padding)).unwrap().stage, Stage::Pixel);
        }
    }

    #[test]
    fn checksum_matches_an_independent_program() {
        // From a separate Python version of the algorithm, run over the bytes 0, 1, 2, ...
        for (len, want) in VECTORS {
            let body: Vec<u8> = (0..len).map(|i| i as u8).collect();
            assert_eq!(
                ShaderId(checksum(&body)).to_string(),
                want.concat(),
                "length {len}"
            );
        }
    }

    const VECTORS: [(usize, [&str; 2]); 5] = [
        (0, ["140d60f6b775e2ba", "4e4abed401b2e9a1"]),
        (55, ["842e55534ba93daa", "93e94bd5af9b0c03"]),
        (56, ["00f9cc964ff2ec81", "959d4a3f092ce63f"]),
        (63, ["4400d428a41d0e75", "dc98b936693f7bfb"]),
        (200, ["4f00219611b1e112", "f7e7cbd15d64269a"]),
    ];

    #[test]
    fn any_flipped_bit_is_refused() {
        let good = pixel(40);
        for bit in 0..good.len() * 8 {
            let mut bad = good.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            assert!(Dxbc::parse(&bad).is_err(), "bit {bit} went unnoticed");
        }
        let mut bad = good;
        bad[50] ^= 1;
        let why = Dxbc::parse(&bad).map(|d| d.id).unwrap_err();
        assert!(why.contains("checksum"), "{why}");
    }

    #[test]
    fn a_container_that_lies_about_its_chunks_is_refused() {
        // The checksum is right, so only the bounds checks stand in the way.
        for (at, value) in [
            (28, 9),
            (28, u32::MAX),
            (32, 5000),
            (32, u32::MAX - 3),
            (40, 5000),
            (40, u32::MAX),
        ] {
            let mut bad = pixel(40);
            bad[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
            let sum = checksum(&bad[20..]);
            bad[4..20].copy_from_slice(&sum);
            assert!(Dxbc::parse(&bad).is_err(), "{value} at {at}");
        }
    }

    #[test]
    fn unwritten_registers_are_found() {
        let param = |register, mask, used, system_value| Param {
            semantic: "T".into(),
            index: register,
            system_value,
            component: 3,
            register,
            mask,
            used,
        };
        let shader = |inputs, outputs| Dxbc {
            id: ShaderId([0; 16]),
            stage: Stage::Pixel,
            version: 0x50,
            inputs,
            outputs,
            chunks: vec![],
        };
        let vs = shader(
            vec![],
            vec![param(0, 15, 0, 1), param(1, 3, 0, 0), param(1, 4, 0, 0)],
        );
        let reads = |i| shader(vec![i], vec![]).reads_unwritten(&vs);
        assert!(reads(param(1, 7, 7, 0)).is_empty()); // two outputs share the register
        assert_eq!(reads(param(1, 15, 15, 0)), [1]); // w is missing
        assert!(reads(param(1, 15, 7, 0)).is_empty()); // declared, never read
        assert_eq!(reads(param(2, 15, 1, 0)), [2]);
        assert!(reads(param(2, 1, 1, 9)).is_empty()); // front face
    }

    /// Instructions as the compiler writes them: operands are 0x0010_1000 (input), 0x0010_2000 (output) and
    /// 0x0010_0000 (temporary) with one register number each.
    #[test]
    fn inputs_that_only_fill_an_output_are_found() {
        const V: u32 = 0x0010_1e46;
        const O: u32 = 0x0010_20f2;
        const R: u32 = 0x0010_00f2;
        const MOV: u32 = 54 | 5 << 24;
        const ADD: u32 = 7 << 24;
        const RET: u32 = 62 | 1 << 24;
        let to = |words: &[u32], v| {
            let mut code: Vec<u8> = 0x1_0050u32.to_le_bytes().to_vec();
            code.extend((words.len() as u32 + 2).to_le_bytes());
            code.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            let file = container(&[(*b"SHEX", &code)]);
            Dxbc::parse(&file).unwrap().handed_on(v)
        };
        // The declaration of input 6, a table of constants, then the code.
        let dcl = [95 | 3 << 24, V, 6, 53, 4, 6, 6];
        let with = |code: &[u32]| [&dcl[..], code, &[RET]].concat();
        assert_eq!(to(&with(&[MOV, O, 5, V, 6]), 6), Some(vec![5]));
        assert_eq!(to(&with(&[MOV, O, 5, V, 4]), 6), Some(vec![]));
        assert_eq!(to(&with(&[ADD, O, 3, V, 4, V, 6]), 6), Some(vec![3]));
        // Kept for later: what becomes of it is not followed.
        assert_eq!(to(&with(&[MOV, R, 0, V, 6]), 6), None);
        // An input chosen by a number, `v[r0.x]`, could be any, so it counts as ours.
        let chosen = 0x0010_1e46 | 2 << 22;
        let code = [54 | 6 << 24, O, 5, chosen, 0x0010_000a, 0];
        assert_eq!(to(&with(&code), 6), Some(vec![5]));
        // `l(0, 0, 0, 0)` with the number 6 in it is no register.
        let code = [54 | 8 << 24, O, 5, 0x4002, 6, 6, 6, 6];
        assert_eq!(to(&with(&code), 6), Some(vec![]));
        assert_eq!(to(&[MOV, O, 5], 6), None);
        assert_eq!(to(&[0], 6), None);
    }

    #[test]
    fn cut_short_or_foreign_files_are_refused() {
        let good = pixel(40);
        for end in 0..good.len() {
            assert!(Dxbc::parse(&good[..end]).is_err(), "cut at {end}");
        }
        let mut longer = good;
        longer.push(0);
        assert!(Dxbc::parse(&longer).is_err());
        assert!(Dxbc::parse(b"PK\x03\x04 not a shader at all, but long enough").is_err());
    }
}

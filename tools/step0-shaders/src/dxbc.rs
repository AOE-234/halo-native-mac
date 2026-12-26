//! The few parts of a DXBC container the tools need: identity, stage, signatures.
use crate::Res;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Pixel,
    Vertex,
    Compute,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub semantic: String,
    pub index: u32,
    pub system_value: u32,
    /// 1 uint, 2 sint, 3 float
    pub component: u32,
    pub register: u32,
    pub mask: u8,
    /// Inputs only: the components the shader really reads.
    pub read: u8,
}

pub struct Dxbc {
    pub id: String,
    pub stage: Stage,
    pub inputs: Vec<Param>,
    pub outputs: Vec<Param>,
}

fn u32_at(b: &[u8], o: usize) -> Res<u32> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("container ends before byte {o}"))
}

fn signature(chunk: &[u8]) -> Res<Vec<Param>> {
    let count = u32_at(chunk, 0)? as usize;
    (0..count)
        .map(|i| {
            let o = 8 + i * 24;
            let name = u32_at(chunk, o)? as usize;
            let text = chunk.get(name..).ok_or("bad semantic name offset")?;
            let end = text.iter().position(|c| *c == 0).ok_or("open semantic")?;
            let masks = u32_at(chunk, o + 20)?;
            Ok(Param {
                semantic: String::from_utf8_lossy(&text[..end]).into_owned(),
                index: u32_at(chunk, o + 4)?,
                system_value: u32_at(chunk, o + 8)?,
                component: u32_at(chunk, o + 12)?,
                register: u32_at(chunk, o + 16)?,
                mask: masks as u8,
                read: (masks >> 8) as u8,
            })
        })
        .collect()
}

/// One round of MD5 (RFC 1321) over a 64-byte block.
fn md5_block(state: &mut [u32; 4], block: &[u8; 64]) {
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
    for i in 0..64 {
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let k = (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32;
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

impl Dxbc {
    /// Registers this pixel shader reads and `vertex` leaves (partly) unwritten.
    /// D3D11 allows it and gives any value; Metal refuses to build the pipeline.
    /// Values the hardware makes itself (6 to 10: primitive, front face, ...) do not count.
    pub fn reads_unwritten(&self, vertex: &Self) -> Vec<u32> {
        let written = |r: u32| {
            let same = vertex.outputs.iter().filter(|o| o.register == r);
            same.fold(0, |m, o| m | o.mask)
        };
        self.inputs
            .iter()
            .filter(|i| !(6..=10).contains(&i.system_value))
            .filter(|i| i.read & !written(i.register) != 0)
            .map(|i| i.register)
            .collect()
    }

    /// Damaged files stop here. airconv must never see one: it can abort,
    /// hang, or turn it into different code without a word.
    pub fn parse(b: &[u8]) -> Res<Self> {
        if b.get(..4) != Some(b"DXBC") || b.len() < 32 {
            return Err("not a DXBC container".into());
        }
        if u32_at(b, 24)? as usize != b.len() {
            return Err(format!(
                "damaged: {} bytes, header says {}",
                b.len(),
                u32_at(b, 24)?
            ));
        }
        if checksum(&b[20..]) != b[4..20] {
            return Err("damaged: its contents do not match its checksum".into());
        }
        let id = b[4..20].iter().map(|c| format!("{c:02x}")).collect();
        let (mut stage, mut inputs, mut outputs) = (None, vec![], vec![]);
        for i in 0..u32_at(b, 28)? as usize {
            let o = u32_at(b, 32 + 4 * i)? as usize;
            let len = u32_at(b, o + 4)? as usize;
            let body = b.get(o + 8..o + 8 + len).ok_or("chunk past the end")?;
            match &b[o..o + 4] {
                b"ISGN" => inputs = signature(body)?,
                b"OSGN" => outputs = signature(body)?,
                b"ISG1" | b"OSG1" | b"OSG5" => return Err("newer signature chunk".into()),
                b"SHEX" | b"SHDR" => {
                    stage = Some(match u32_at(body, 0)? >> 16 {
                        0 => Stage::Pixel,
                        1 => Stage::Vertex,
                        5 => Stage::Compute,
                        n => return Err(format!("shader stage {n} is not supported here")),
                    })
                }
                _ => {}
            }
        }
        Ok(Self {
            id,
            stage: stage.ok_or("no shader code")?,
            inputs,
            outputs,
        })
    }

    pub fn load(dir: &str, id: &str) -> Res<(Self, Vec<u8>)> {
        let path = format!("{dir}/{id}.dxbc");
        let raw = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
        let parsed = Self::parse(&raw).map_err(|e| format!("{path}: {e}"))?;
        if parsed.id != id {
            return Err(format!("{path}: holds shader {}", parsed.id));
        }
        Ok((parsed, raw))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A container made here, with the given chunks and a right checksum.
    pub(crate) fn container(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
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
            b.extend(*name);
            b.extend((body.len() as u32).to_le_bytes());
            b.extend(body);
        }
        let sum = checksum(&b[20..]);
        b[4..20].copy_from_slice(&sum);
        b
    }

    fn pixel(padding: usize) -> Vec<u8> {
        let mut code = 0x50u32.to_le_bytes().to_vec(); // ps_5_0
        code.extend(vec![7; padding]);
        container(&[(b"SHEX", code)])
    }

    #[test]
    fn a_whole_container_is_accepted_at_every_length() {
        // both endings of the checksum, and the edges between them
        for padding in 0..130 {
            let b = pixel(padding);
            assert_eq!(Dxbc::parse(&b).expect("whole").stage, Stage::Pixel);
        }
    }

    #[test]
    fn checksum_matches_an_independent_program() {
        // From a separate Python version of the algorithm, run over the bytes 0, 1, 2, ...
        for (len, want) in VECTORS {
            let body: Vec<u8> = (0..len).map(|i| i as u8).collect();
            let got: String = checksum(&body).iter().map(|c| format!("{c:02x}")).collect();
            assert_eq!(got, want, "length {len}");
        }
    }

    const VECTORS: [(usize, &str); 5] = [
        (0, "140d60f6b775e2ba4e4abed401b2e9a1"),
        (55, "842e55534ba93daa93e94bd5af9b0c03"),
        (56, "00f9cc964ff2ec81959d4a3f092ce63f"),
        (63, "4400d428a41d0e75dc98b936693f7bfb"),
        (200, "4f00219611b1e112f7e7cbd15d64269a"),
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
        let why = Dxbc::parse(&bad).map(|d| d.id).expect_err("refused");
        assert!(why.contains("checksum"), "{why}");
    }

    #[test]
    fn unwritten_registers_are_found() {
        let param = |register, mask, read, system_value| Param {
            semantic: "T".into(),
            index: register,
            system_value,
            component: 3,
            register,
            mask,
            read,
        };
        let shader = |inputs, outputs| Dxbc {
            id: String::new(),
            stage: Stage::Pixel,
            inputs,
            outputs,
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

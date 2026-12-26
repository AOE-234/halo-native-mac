//! Compiled Direct3D shaders inside a bigger file. Halo 4's and Groundhog's maps hold them as they are.
use hn_abi::pipeline::ShaderId;

/// Longer than any shader of these games by far.
const LONGEST: usize = 4 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Pixel,
    Vertex,
    Geometry,
    Hull,
    Domain,
    Compute,
}

#[derive(Clone, Copy, Debug)]
pub struct Shader<'a> {
    pub at: usize,
    pub id: ShaderId,
    pub stage: Stage,
    pub bytes: &'a [u8],
}

fn number(data: &[u8], at: usize) -> Option<usize> {
    let four = data.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_le_bytes(*four) as usize)
}

/// The shader that starts at `at`, if the container is whole: its sizes add up and it has code of a known kind.
fn read(data: &[u8], at: usize) -> Option<Shader<'_>> {
    let rest = data.get(at..)?;
    if !rest.starts_with(b"DXBC") || number(rest, 20)? != 1 {
        return None;
    }
    let size = number(rest, 24)?;
    let chunks = number(rest, 28)?;
    if !(36..=LONGEST).contains(&size) || !(1..=16).contains(&chunks) {
        return None;
    }
    let bytes = rest.get(..size)?;
    let mut stage = None;
    for n in 0..chunks {
        let chunk = number(bytes, 32 + 4 * n)?;
        let length = number(bytes, chunk.checked_add(4)?)?;
        let body = bytes.get(chunk + 8..(chunk + 8).checked_add(length)?)?;
        if matches!(&bytes[chunk..chunk + 4], b"SHEX" | b"SHDR") {
            stage = Some(match number(body, 0)? >> 16 {
                0 => Stage::Pixel,
                1 => Stage::Vertex,
                2 => Stage::Geometry,
                3 => Stage::Hull,
                4 => Stage::Domain,
                5 => Stage::Compute,
                _ => return None,
            });
        }
    }
    Some(Shader {
        at,
        id: ShaderId(*bytes.get(4..)?.first_chunk()?),
        stage: stage?,
        bytes,
    })
}

/// Every whole shader in `data`, and how many places start like one but are not whole.
pub fn all(data: &[u8]) -> (Vec<Shader<'_>>, usize) {
    let (mut found, mut broken, mut from) = (Vec::new(), 0, 0);
    while let Some(skip) = data[from..].iter().position(|&b| b == b'D') {
        let at = from + skip;
        from = at + 1;
        if data[at..].starts_with(b"DXBC") {
            match read(data, at) {
                Some(shader) => {
                    from = at + shader.bytes.len();
                    found.push(shader);
                }
                None => broken += 1,
            }
        }
    }
    (found, broken)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest container: one chunk of code with its version word.
    fn small(program: u32) -> Vec<u8> {
        let mut b = b"DXBC".to_vec();
        b.extend([7; 16]);
        for n in [1u32, 48, 1, 36] {
            b.extend(n.to_le_bytes());
        }
        b.extend(b"SHEX");
        b.extend(4u32.to_le_bytes());
        b.extend((program << 16 | 0x50).to_le_bytes());
        b
    }

    #[test]
    fn finds_whole_shaders_only() {
        let mut data = b"xxDXBCxx".to_vec();
        data.extend(small(5));
        data.extend(small(1));
        data.extend(&small(0)[..40]);
        let (found, broken) = all(&data);
        let stages: Vec<_> = found.iter().map(|s| (s.at, s.stage)).collect();
        assert_eq!(stages, [(8, Stage::Compute), (56, Stage::Vertex)]);
        assert_eq!(broken, 2);
        assert!(all(&small(9)).0.is_empty());
    }
}

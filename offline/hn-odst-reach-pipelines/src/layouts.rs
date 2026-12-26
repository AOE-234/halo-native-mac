//! What `hn-d3d11` leaves out of a pipeline's vertex layout: elements that the vertex shader does not read. The engines
//! bind one layout for a kind of vertex, whatever the shader reads, and so do the rules here.
use crate::map::Result;
use crate::tags::Codes;
use hn_abi::pipeline::{PipelineDesc, ShaderId};
use std::collections::{HashMap, hash_map::Entry};

/// The names a shader reads its vertices by, without what the hardware gives it.
fn inputs(code: &[u8]) -> Option<Vec<(String, u32)>> {
    let word = |b: &[u8], at: usize| -> Option<usize> {
        let bytes: [u8; 4] = b.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes) as usize)
    };
    let mut names = Vec::new();
    for chunk in 0..word(code, 28)? {
        let at = word(code, 32 + 4 * chunk)?;
        if code.get(at..at + 4)? != b"ISGN" {
            continue;
        }
        let signature = code.get(at + 8..)?;
        for i in 0..word(signature, 0)? {
            let at = 8 + 24 * i;
            let name = signature.get(word(signature, at)?..)?;
            let name = &name[..name.iter().position(|c| *c == 0)?];
            if word(signature, at + 8)? == 0 {
                let name = String::from_utf8_lossy(name).to_ascii_uppercase();
                names.push((name, word(signature, at + 4)? as u32));
            }
        }
    }
    Some(names)
}

/// Layouts as `hn-d3d11` looks them up (`Shader::reads` there, with its one exception for a position's name).
#[derive(Default)]
pub struct Layouts(HashMap<ShaderId, Vec<(String, u32)>>);

impl Layouts {
    pub fn as_drawn(&mut self, desc: PipelineDesc, codes: &Codes) -> Result<PipelineDesc> {
        let PipelineDesc::Render(mut r) = desc else {
            return Ok(desc);
        };
        let read = match self.0.entry(r.vs) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let read = codes.get(&r.vs).and_then(|code| inputs(code));
                e.insert(read.ok_or_else(|| format!("shader {}: no input signature", r.vs))?)
            }
        };
        let named = |name: &str, index| read.iter().any(|(n, i)| n == name && *i == index);
        r.input_layout.retain(|e| {
            let position = e.semantic == "POSITION" && !named("POSITION", e.index);
            named(&e.semantic, e.index) || (position && named("SV_POSITION", e.index))
        });
        Ok(PipelineDesc::Render(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shader file with one chunk: two inputs, the second given by the hardware.
    fn code() -> Vec<u8> {
        let mut signature: Vec<u8> = Vec::new();
        for n in [2u32, 8, 56, 3, 0, 0, 0, 0, 65, 0, 6, 0, 1, 0] {
            signature.extend(n.to_le_bytes());
        }
        signature.extend(b"TEXCOORD\0SV_VertexID\0");
        let mut code = vec![0u8; 28];
        code.extend(1u32.to_le_bytes());
        code.extend(36u32.to_le_bytes());
        code.extend(b"ISGN");
        code.extend((signature.len() as u32).to_le_bytes());
        code.extend(signature);
        code
    }

    #[test]
    fn reads_the_names_that_vertices_give() {
        assert_eq!(inputs(&code()), Some(vec![("TEXCOORD".into(), 3)]));
        assert_eq!(inputs(&code()[..40]), None);
    }
}

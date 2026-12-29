//! Reads the little this layer needs from a compiled Direct3D shader: its checksum, which names it everywhere, the kind
//! of shader, the inputs of a vertex shader and how much of each constant buffer it reads.
use crate::Res;
use hn_abi::pipeline::{InputElement, ShaderId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pixel,
    Vertex,
    Geometry,
    Hull,
    Domain,
    Compute,
}

#[derive(Clone, Debug)]
pub struct Input {
    pub semantic: String,
    pub index: u32,
    /// Filled by the GPU itself, not from a buffer.
    pub system: bool,
}

#[derive(Clone, Debug)]
pub struct Shader {
    pub id: ShaderId,
    pub kind: Option<Kind>,
    pub inputs: Vec<Input>,
    /// Bytes of each constant buffer that the shader declares.
    pub constants: [u32; 14],
    /// A bit for each constant buffer that is read at a place the shader works out. That may lie past the declared bytes:
    /// Direct3D's cards read whatever is bound. Halo 2 keeps the bones of many objects in one buffer that way.
    pub indexed: u16,
}

fn word(b: &[u8], at: usize) -> Res<u32> {
    let four = b.get(at..at + 4).ok_or("the shader file is cut short")?;
    Ok(u32::from_le_bytes(four.try_into().expect("4 bytes")))
}

/// The length of a compiled shader, from its header.
///
/// # Safety
/// `at` points to a compiled shader or at least 28 readable bytes.
pub unsafe fn length(at: *const u8) -> Res<usize> {
    // SAFETY: the caller's promise.
    let head = unsafe { std::slice::from_raw_parts(at, 28) };
    if head[..4] != *b"DXBC" {
        return Err("not a compiled Direct3D shader".into());
    }
    Ok(word(head, 24)? as usize)
}

impl Shader {
    pub fn parse(b: &[u8]) -> Res<Self> {
        if b.get(..4) != Some(b"DXBC") {
            return Err("not a compiled Direct3D shader".into());
        }
        let id = b.get(4..20).ok_or("the shader file is cut short")?;
        let mut s = Self {
            id: ShaderId(id.try_into().expect("16 bytes")),
            kind: None,
            inputs: vec![],
            constants: [0; 14],
            indexed: 0,
        };
        for i in 0..word(b, 28)? as usize {
            let at = word(b, 32 + 4 * i)? as usize;
            let len = word(b, at + 4)? as usize;
            let body = b
                .get(at + 8..at + 8 + len)
                .ok_or("the shader file is cut short")?;
            match &b[at..at + 4] {
                b"ISGN" => s.read_inputs(body)?,
                b"SHEX" | b"SHDR" => s.read_code(body)?,
                _ => {}
            }
        }
        Ok(s)
    }

    /// Whether a vertex shader takes this element of a layout. The lists are made by the same rule.
    pub fn reads(&self, e: &InputElement) -> bool {
        hn_shaders::state::takes(e, |semantic, index| {
            let mut inputs = self.inputs.iter().filter(|i| !i.system);
            inputs.any(|i| i.index == index && i.semantic.eq_ignore_ascii_case(semantic))
        })
    }

    fn read_inputs(&mut self, b: &[u8]) -> Res<()> {
        for i in 0..word(b, 0)? as usize {
            let at = 8 + 24 * i;
            let name = b
                .get(word(b, at)? as usize..)
                .ok_or("a name outside the shader file")?;
            let end = name
                .iter()
                .position(|c| *c == 0)
                .ok_or("a name without an end")?;
            self.inputs.push(Input {
                semantic: String::from_utf8_lossy(&name[..end]).into_owned(),
                index: word(b, at + 4)?,
                system: word(b, at + 8)? != 0,
            });
        }
        Ok(())
    }

    /// Walks the declarations. `dcl_constantbuffer cb[slot][registers]` is opcode 0x59.
    fn read_code(&mut self, b: &[u8]) -> Res<()> {
        self.kind = Some(match word(b, 0)? >> 16 {
            0 => Kind::Pixel,
            1 => Kind::Vertex,
            2 => Kind::Geometry,
            3 => Kind::Hull,
            4 => Kind::Domain,
            5 => Kind::Compute,
            n => return Err(format!("shader kind {n}")),
        });
        let (mut at, end) = (2, word(b, 4)? as usize);
        while at < end {
            let token = word(b, 4 * at)?;
            let opcode = token & 0x7ff;
            // Custom data, such as a table of constants, has its length in the next word.
            let len = match opcode {
                0x35 => word(b, 4 * at + 4)? as usize,
                _ => (token >> 24 & 0x7f) as usize,
            };
            if len == 0 {
                return Err(format!("shader word {at} has no length"));
            }
            if opcode == 0x59 {
                let (slot, registers) = (word(b, 4 * at + 8)?, word(b, 4 * at + 12)?);
                let known = self.constants.get_mut(slot as usize);
                *known.ok_or_else(|| format!("constant buffer {slot}"))? =
                    16 * registers.clamp(1, 4096);
                self.indexed |= ((token >> 11 & 1) as u16) << slot;
            }
            at += len;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_with_the_systems_name_takes_the_position_element() {
        let input = |semantic: &str| Input {
            semantic: semantic.into(),
            index: 0,
            system: false,
        };
        let shader = |names: &[&str]| Shader {
            id: ShaderId([1; 16]),
            kind: Some(Kind::Vertex),
            inputs: names.iter().map(|n| input(n)).collect(),
            constants: [0; 14],
            indexed: 0,
        };
        let element = |semantic: &str| InputElement {
            semantic: semantic.into(),
            index: 0,
            format: 16,
            slot: 0,
            offset: 0,
            per_instance: false,
            step_rate: 0,
        };
        let hud = shader(&["SV_Position", "TEXCOORD"]);
        assert!(hud.reads(&element("POSITION")) && hud.reads(&element("texcoord")));
        assert!(!hud.reads(&element("NORMAL")));
        // With a POSITION of its own, the names count and nothing else.
        let both = shader(&["SV_Position", "POSITION"]);
        assert!(both.reads(&element("POSITION")));
        assert!(!shader(&["TEXCOORD"]).reads(&element("POSITION")));
    }

    #[test]
    fn a_file_that_is_no_shader_is_refused() {
        for bad in [
            &b""[..],
            b"DXBC",
            b"MTLB0000000000000000000000000000000000000000",
        ] {
            assert!(Shader::parse(bad).is_err());
        }
        let mut cut = b"DXBC".to_vec();
        cut.extend([0; 24]);
        cut.extend(1u32.to_le_bytes());
        cut.extend(4000u32.to_le_bytes());
        assert!(Shader::parse(&cut).is_err());
    }
}

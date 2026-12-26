//! `D3DReflect` in Rust: what a compiled shader says about its own constants, bindings and signatures.
//!
//! Halo 3 asks for the shader description, each constant buffer's description and each binding (`crates/hn-h3` and
//! plan 1.4). The rest of `ID3D11ShaderReflection` is here too, because it is the same file section and Microsoft's own
//! answers were there to compare with: [`Reflection::dump`] writes every answer in the words of
//! `offline/hn-build/windows/ms-compiler.c`, and `checks/P1.6.zsh` compares the two for all 15,008 Halo 3 shaders.
use crate::{
    Res,
    bytes::{text_at, u16_at, u32_at},
    dxbc::{Dxbc, Param, Stage},
};
use std::fmt::Write;

/// Counts from the file's `STAT` section, by the names of `D3D11_SHADER_DESC`. Where each one lies was found by
/// comparing with Microsoft's answers. Those marked (0) were zero in every Halo 3 shader, so for them only the zero is
/// proven.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub instructions: u32,
    pub temps: u32,
    pub temp_arrays: u32,
    pub defines: u32,
    pub declarations: u32,
    pub texture_normal: u32,
    pub texture_load: u32,
    pub texture_compare: u32,
    pub texture_bias: u32,
    /// (0)
    pub texture_gradient: u32,
    pub float: u32,
    pub int: u32,
    pub uint: u32,
    pub static_flow: u32,
    pub dynamic_flow: u32,
    /// (0)
    pub macros: u32,
    pub arrays: u32,
    /// (0)
    pub cuts: u32,
    /// (0)
    pub emits: u32,
    pub texture_store: u32,
    pub mov: u32,
    pub movc: u32,
    pub conversion: u32,
    /// (0)
    pub bitwise: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Type {
    /// `D3D_SHADER_VARIABLE_CLASS` and `D3D_SHADER_VARIABLE_TYPE`.
    pub class: u32,
    pub kind: u32,
    pub rows: u32,
    pub columns: u32,
    pub elements: u32,
    /// Inside the structure this is a member of; 0 otherwise.
    pub offset: u32,
    pub name: Option<String>,
    pub members: Vec<(String, Type)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub start: u32,
    pub size: u32,
    pub flags: u32,
    pub default: Option<Vec<u8>>,
    pub start_texture: u32,
    pub texture_size: u32,
    pub start_sampler: u32,
    pub sampler_size: u32,
    pub kind: Type,
}

/// `D3D11_SHADER_BUFFER_DESC` and its variables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buffer {
    pub name: String,
    pub kind: u32,
    pub size: u32,
    pub flags: u32,
    pub variables: Vec<Variable>,
}

/// `D3D11_SHADER_INPUT_BIND_DESC`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub name: String,
    pub kind: u32,
    pub point: u32,
    pub count: u32,
    pub flags: u32,
    pub returns: u32,
    pub dimension: u32,
    pub samples: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reflection {
    pub version: u32,
    pub creator: String,
    pub flags: u32,
    pub counts: Counts,
    pub thread_group: [u32; 3],
    pub buffers: Vec<Buffer>,
    pub bindings: Vec<Binding>,
    pub inputs: Vec<Param>,
    pub outputs: Vec<Param>,
}

/// Deeper structures than this do not come from a compiler.
const DEEPEST: usize = 16;

/// The sizes of the records in the `RDEF` section, which newer compilers write into it.
struct Layout {
    remaining: std::cell::Cell<usize>,
    buffer: usize,
    binding: usize,
    variable: usize,
    member: usize,
}

fn kind_at(d: &[u8], at: usize, offset: u32, l: &Layout, depth: usize) -> Res<Type> {
    // Shared across all variables. A small graph of repeated children can
    // otherwise expand exponentially without exceeding the nesting limit.
    l.remaining.set(
        l.remaining
            .get()
            .checked_sub(1)
            .ok_or("too many shader type nodes")?,
    );
    if depth > DEEPEST {
        return Err("structures inside each other without end".into());
    }
    let half = |n: usize| u16_at(d, at + 2 * n).map(u32::from);
    let (count, first) = (half(5)? as usize, u32_at(d, at + 12)? as usize);
    let name = match u32_at(d, at + 32)? {
        0 => None,
        n => Some(text_at(d, n as usize)?),
    };
    let members = (0..count).map(|i| {
        let m = first + i * l.member;
        let inner = u32_at(d, m + 4)? as usize;
        let kind = kind_at(d, inner, u32_at(d, m + 8)?, l, depth + 1)?;
        Ok((text_at(d, u32_at(d, m)? as usize)?, kind))
    });
    Ok(Type {
        class: half(0)?,
        kind: half(1)?,
        rows: half(2)?,
        columns: half(3)?,
        elements: half(4)?,
        offset,
        name,
        members: members.collect::<Res<_>>()?,
    })
}

fn variable_at(d: &[u8], at: usize, l: &Layout) -> Res<Variable> {
    let word = |n: usize| u32_at(d, at + 4 * n);
    let size = word(2)?;
    let default = match word(5)? as usize {
        0 => None,
        o => {
            let bytes = d.get(o..).and_then(|r| r.get(..size as usize));
            Some(bytes.ok_or("a default value past the end")?.to_vec())
        }
    };
    Ok(Variable {
        name: text_at(d, word(0)? as usize)?,
        start: word(1)?,
        size,
        flags: word(3)?,
        default,
        start_texture: word(6)?,
        texture_size: word(7)?,
        start_sampler: word(8)?,
        sampler_size: word(9)?,
        kind: kind_at(d, word(4)? as usize, 0, l, 0)?,
    })
}

fn counts(stat: &[u8]) -> Res<Counts> {
    let at = |n: usize| u32_at(stat, 4 * n);
    Ok(Counts {
        instructions: at(0)?,
        temps: at(1)?,
        defines: at(2)?,
        declarations: at(3)?,
        float: at(4)?,
        int: at(5)?,
        uint: at(6)?,
        static_flow: at(7)?,
        dynamic_flow: at(8)?,
        macros: at(9)?,
        temp_arrays: at(10)?,
        arrays: at(11)?,
        cuts: at(12)?,
        emits: at(13)?,
        texture_normal: at(14)?,
        texture_load: at(15)?,
        texture_compare: at(16)?,
        texture_bias: at(17)?,
        texture_gradient: at(18)?,
        mov: at(19)?,
        movc: at(20)?,
        conversion: at(21)?,
        bitwise: at(22)?,
        texture_store: at(36)?,
    })
}

/// `dcl_thread_group`, from the code itself.
fn thread_group(code: &[u8]) -> Res<[u32; 3]> {
    let mut at = 0;
    while at < code.len() {
        let token = u32_at(code, at)?;
        let words = match token & 0x7ff {
            155 => {
                return Ok([
                    u32_at(code, at + 4)?,
                    u32_at(code, at + 8)?,
                    u32_at(code, at + 12)?,
                ]);
            }
            53 => u32_at(code, at + 4)?, // custom data has its length in the next word
            _ => token >> 24 & 0x7f,
        };
        if words == 0 {
            return Err(format!("an instruction without length at {at}"));
        }
        at += 4 * words as usize;
    }
    Err("a compute shader without a thread group".into())
}

/// The file leaves a pixel shader's outputs unnamed; Direct3D gives them their `D3D_NAME`.
fn output(stage: Stage, p: &Param) -> Param {
    let names = [
        ("SV_Target", 64),
        ("SV_Depth", 65),
        ("SV_Coverage", 66),
        ("SV_DepthGreaterEqual", 67),
        ("SV_DepthLessEqual", 68),
    ];
    let mut p = p.clone();
    if stage == Stage::Pixel
        && p.system_value == 0
        && let Some((_, value)) = names.iter().find(|n| n.0.eq_ignore_ascii_case(&p.semantic))
    {
        p.system_value = *value;
    }
    p
}

/// `D3DReflect`. Only shader model 5 is accepted: that is all there was to compare with.
pub fn reflect(code: &[u8]) -> Res<Reflection> {
    let d = Dxbc::parse(code)?;
    let rdef = d
        .chunk(b"RDEF")
        .ok_or("the shader has no resource section")?;
    let word = |n: usize| u32_at(rdef, 4 * n);
    if d.version & 0xff != 0x50 || rdef.get(28..32) != Some(b"RD11") {
        return Err(format!(
            "reflection of shader version {:#x} was never compared",
            d.version
        ));
    }
    let size = |n: usize| word(8 + n).map(|v| v as usize);
    let l = Layout {
        remaining: std::cell::Cell::new(65536),
        buffer: size(1)?,
        binding: size(2)?,
        variable: size(3)?,
        member: size(5)?,
    };
    if (l.buffer, l.binding, l.variable, size(4)?, l.member) != (24, 32, 40, 36, 12) {
        return Err("the resource section has records of unknown size".into());
    }
    let (first, first_binding) = (word(1)? as usize, word(3)? as usize);
    let buffers = (0..word(0)? as usize).map(|i| {
        let word = |n: usize| u32_at(rdef, first + i * l.buffer + 4 * n);
        let variables = word(2)? as usize;
        let one = |j: usize| variable_at(rdef, variables + j * l.variable, &l);
        Ok(Buffer {
            name: text_at(rdef, word(0)? as usize)?,
            variables: (0..word(1)? as usize).map(one).collect::<Res<_>>()?,
            size: word(3)?,
            flags: word(4)?,
            kind: word(5)?,
        })
    });
    let bindings = (0..word(2)? as usize).map(|i| {
        let word = |n: usize| u32_at(rdef, first_binding + i * l.binding + 4 * n);
        Ok(Binding {
            name: text_at(rdef, word(0)? as usize)?,
            kind: word(1)?,
            returns: word(2)?,
            dimension: word(3)?,
            samples: word(4)?,
            point: word(5)?,
            count: word(6)?,
            flags: word(7)?,
        })
    });
    Ok(Reflection {
        version: d.version,
        creator: text_at(rdef, word(6)? as usize)?,
        flags: word(5)?,
        counts: d.chunk(b"STAT").map_or(Ok(Counts::default()), counts)?,
        thread_group: if d.stage == Stage::Compute {
            thread_group(d.code()?)?
        } else {
            [0; 3]
        },
        buffers: buffers.collect::<Res<_>>()?,
        bindings: bindings.collect::<Res<_>>()?,
        outputs: d.outputs.iter().map(|p| output(d.stage, p)).collect(),
        inputs: d.inputs,
    })
}

fn dump_type(out: &mut String, t: &Type, depth: usize) {
    let name = t.name.as_deref().unwrap_or("(null)");
    let (pad, members) = (" ".repeat(depth), t.members.len());
    let Type {
        class,
        kind,
        rows,
        columns,
        elements,
        offset,
        ..
    } = t;
    let _ = writeln!(
        out,
        "{pad}type {class} {kind} {rows} {columns} {elements} {members} {offset} {name}"
    );
    for (name, inner) in &t.members {
        let _ = writeln!(out, "{pad}member {name}");
        dump_type(out, inner, depth + 1);
    }
}

impl Reflection {
    /// Every answer, line by line as `ms-compiler.c` prints Microsoft's.
    pub fn dump(&self) -> String {
        let (mut out, c) = (String::new(), &self.counts);
        let (buffers, bindings) = (self.buffers.len() as u32, self.bindings.len() as u32);
        let (inputs, outputs) = (self.inputs.len() as u32, self.outputs.len() as u32);
        let mut desc = vec![self.version, self.flags, buffers, bindings, inputs, outputs];
        desc.extend([
            c.instructions,
            c.temps,
            c.temp_arrays,
            c.defines,
            c.declarations,
        ]);
        desc.extend([
            c.texture_normal,
            c.texture_load,
            c.texture_compare,
            c.texture_bias,
            c.texture_gradient,
        ]);
        desc.extend([
            c.float,
            c.int,
            c.uint,
            c.static_flow,
            c.dynamic_flow,
            c.macros,
            c.arrays,
            c.cuts,
            c.emits,
        ]);
        // Geometry and tessellation, barriers and atomics: `reflect` accepts no such stage, and Halo 3 has none.
        desc.extend([0; 11]);
        desc.push(c.texture_store);
        let desc: Vec<String> = desc.iter().map(u32::to_string).collect();
        // Writing to a String cannot fail.
        let _ = writeln!(out, "desc {}\ncreator {}", desc.join(" "), self.creator);
        let _ = writeln!(
            out,
            "counts {} {} {} {} 0 0 0",
            c.mov, c.movc, c.conversion, c.bitwise
        );
        let [x, y, z] = self.thread_group;
        let _ = writeln!(
            out,
            "level 00000000 b000\ngroup {x} {y} {z} {}\nneeds 0",
            x * y * z
        );
        for b in &self.buffers {
            let (kind, count) = (b.kind, b.variables.len());
            let _ = writeln!(
                out,
                "buffer {} {kind} {count} {} {}",
                b.name, b.size, b.flags
            );
            for v in &b.variables {
                let Variable {
                    name,
                    start,
                    size,
                    flags,
                    ..
                } = v;
                let (texture, sampler) = (
                    (v.start_texture, v.texture_size),
                    (v.start_sampler, v.sampler_size),
                );
                let _ = write!(
                    out,
                    " variable {name} {start} {size} {flags} {} {} ",
                    texture.0, texture.1
                );
                let _ = write!(out, "{} {} ", sampler.0, sampler.1);
                match &v.default {
                    None => out.push('-'),
                    Some(bytes) => bytes.iter().for_each(|b| {
                        let _ = write!(out, "{b:02x}");
                    }),
                }
                out.push('\n');
                dump_type(&mut out, &v.kind, 2);
            }
        }
        for b in &self.bindings {
            let Binding {
                name,
                kind,
                point,
                count,
                flags,
                returns,
                dimension,
                samples,
            } = b;
            let _ = writeln!(
                out,
                "bind {name} {kind} {point} {count} {flags} {returns} {dimension} {samples}"
            );
        }
        for (label, list) in [("in", &self.inputs), ("out", &self.outputs)] {
            for p in list {
                let Param {
                    semantic,
                    index,
                    system_value,
                    component,
                    register,
                    mask,
                    used,
                } = p;
                let _ = write!(
                    out,
                    "{label} {semantic} {index} {register} {system_value} {component} "
                );
                let _ = writeln!(out, "{mask} {used} 0 0");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxbc::container;

    fn shader(rdef: &[u8], version: u32) -> Vec<u8> {
        let code = [version.to_le_bytes(), 2u32.to_le_bytes()].concat();
        container(&[(*b"RDEF", rdef), (*b"SHEX", &code)])
    }

    /// One buffer "b" of 16 bytes with one float4 "v", whose type is at `kind`.
    fn rdef(kind: u32, members: u16) -> Vec<u8> {
        let mut words: Vec<u32> = vec![1, 60, 0, 60, 0xffff_0500, 7, 164];
        words.push(u32::from_le_bytes(*b"RD11"));
        words.extend([60, 24, 32, 40, 36, 12, 0]);
        words.extend([160, 1, 84, 16, 0, 0]); // the buffer, at 60
        words.extend([162, 0, 16, 2, kind, 0, u32::MAX, 0, u32::MAX, 0]); // the variable, at 84
        let mut b: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        for half in [1, 3, 1, 4, 0, members] {
            b.extend(u16::to_le_bytes(half)); // the type, at 124
        }
        b.extend(148u32.to_le_bytes());
        b.extend([0; 8]);
        // A member that is its own structure, at 148: name, type, offset.
        b.extend([160u32, 124, 0].iter().flat_map(|w| w.to_le_bytes()));
        b.extend(b"b\0v\0me\0\0");
        b
    }

    #[test]
    fn a_small_shader_reads_back() {
        let r = reflect(&shader(&rdef(124, 0), 0x50)).unwrap();
        assert_eq!((r.creator.as_str(), r.flags, r.buffers.len()), ("me", 7, 1));
        let b = &r.buffers[0];
        assert_eq!(
            (b.name.as_str(), b.size, b.variables[0].name.as_str()),
            ("b", 16, "v")
        );
        assert_eq!(b.variables[0].kind.columns, 4);
        assert!(r.dump().contains(
            "buffer b 0 1 16 0\n variable v 0 16 2 4294967295 0 4294967295 0 -\n  type 1 3 1 4 "
        ));
    }

    #[test]
    fn nonsense_is_refused_and_never_runs_away() {
        for (rdef, version, says) in [
            (rdef(124, 0), 0x40, "never compared"),
            (rdef(124, 1), 0x50, "without end"), // a structure inside itself
            (rdef(9999, 0), 0x50, "ends before"),
            (rdef(124, 0)[..100].to_vec(), 0x50, "past the end"),
        ] {
            let why = reflect(&shader(&rdef, version)).unwrap_err();
            assert!(why.contains(says), "wanted {says}, got {why}");
        }
    }
}

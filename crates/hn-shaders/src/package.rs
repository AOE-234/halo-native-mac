//! The shader package: every converted shader and every pipeline of the list, in one file that starts with its own
//! checksum. hn-build writes it once on this Mac; the app reads it and has each pipeline compiled for its own GPU by the
//! prepare step, or finds the compiled one in the archive.
use crate::{
    Res,
    bytes::{Reader, Writer},
    sha256::{Digest, sha256},
    state::{ColorState, canonical},
};
use hn_abi::pipeline::{
    Blend, BlendTarget, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc, ShaderId,
};
use std::collections::{HashMap, HashSet};

const MAGIC: [u8; 8] = *b"HNSHADE1";

/// Magic, SHA-256 of the contents, contents.
pub(crate) fn seal(magic: [u8; 8], body: &[u8]) -> Vec<u8> {
    [&magic, &sha256(body).0[..], body].concat()
}

/// The contents and their checksum, or an error if a byte of the file is not as it was written.
pub(crate) fn unseal(magic: [u8; 8], file: &[u8]) -> Res<(Digest, &[u8])> {
    let Some((head, body)) = file.split_at_checked(40).filter(|(h, _)| h[..8] == magic) else {
        return Err("not a file of this kind".into());
    };
    let is = sha256(body);
    if is.0 != head[8..] {
        return Err("the file does not match its checksum, not opened".into());
    }
    Ok((is, body))
}

/// Where a converted shader looks for one thing the game binds. DXMT v0.80, `MTL_SM50_SHADER_ARGUMENT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Argument {
    /// 0 constant buffer, 1 sampler, 2 texture or buffer, 3 writable one
    pub kind: u32,
    pub slot: u32,
    pub flags: u32,
    /// In 8-byte words from the start of the table.
    pub offset: u32,
}

/// One converted shader: an Apple library with one function, and how to bind for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// Also the function's name inside the library.
    pub name: String,
    /// The Direct3D shader it was made from.
    pub shader: ShaderId,
    pub constant_table_index: u32,
    pub argument_table_index: u32,
    pub argument_table_words: u32,
    pub threadgroup: [u32; 3],
    /// Pixel shaders: one bit per target it writes.
    pub targets_written: u32,
    /// Vertex shaders: the buffer slots its layout reads. The table at index 16 has one entry per bit, in slot order.
    pub vertex_slots: u32,
    pub arguments: Vec<Argument>,
    pub library: Vec<u8>,
}

/// What Metal needs besides the functions. Metal 4 does not ask for the depth format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recipe {
    Compute {
        function: u32,
    },
    Render {
        vertex: u32,
        fragment: Option<u32>,
        colors: Vec<ColorState>,
        /// `MTLPrimitiveTopologyClass`
        topology: u32,
        samples: u32,
        alpha_to_coverage: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// What messages call it. Several when the list has the same pipeline under several names.
    pub names: Vec<String>,
    /// In the one spelling of [`canonical`].
    pub desc: PipelineDesc,
    pub recipe: Recipe,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// Checksum of the contents: the "pipeline list hash" of plan 1.4. It covers every shader too.
    pub digest: Digest,
    pub functions: Vec<Function>,
    pub entries: Vec<Entry>,
}

fn write_target(w: &mut Writer, t: &BlendTarget) {
    w.flag(t.enable);
    for v in [
        t.src,
        t.dst,
        t.op,
        t.src_alpha,
        t.dst_alpha,
        t.op_alpha,
        t.write_mask,
    ] {
        w.u32(v);
    }
}

fn read_target(r: &mut Reader) -> Res<BlendTarget> {
    Ok(BlendTarget {
        enable: r.flag()?,
        src: r.u32()?,
        dst: r.u32()?,
        op: r.u32()?,
        src_alpha: r.u32()?,
        dst_alpha: r.u32()?,
        op_alpha: r.u32()?,
        write_mask: r.u32()?,
    })
}

fn write_option<T>(w: &mut Writer, v: Option<T>, one: impl FnOnce(&mut Writer, T)) {
    w.flag(v.is_some());
    if let Some(v) = v {
        one(w, v);
    }
}

fn read_option<'a, T>(
    r: &mut Reader<'a>,
    one: impl FnOnce(&mut Reader<'a>) -> Res<T>,
) -> Res<Option<T>> {
    if r.flag()? {
        one(r).map(Some)
    } else {
        Ok(None)
    }
}

fn write_desc(w: &mut Writer, desc: &PipelineDesc) {
    let r = match desc {
        PipelineDesc::Compute(c) => {
            w.u8(0);
            return w.raw(&c.cs.0);
        }
        PipelineDesc::Render(r) => r,
    };
    w.u8(1);
    w.raw(&r.vs.0);
    write_option(w, r.ps, |w, id| w.raw(&id.0));
    w.len(r.input_layout.len());
    for e in &r.input_layout {
        w.text(&e.semantic);
        for v in [e.index, e.format, e.slot, e.offset, e.step_rate] {
            w.u32(v);
        }
        w.flag(e.per_instance);
    }
    w.len(r.rtv_formats.len());
    r.rtv_formats.iter().for_each(|f| w.u32(*f));
    for v in [r.topology, r.dsv_format, r.sample_count, r.sample_mask] {
        w.u32(v);
    }
    w.flag(r.blend.alpha_to_coverage);
    w.flag(r.blend.independent);
    w.len(r.blend.targets.len());
    r.blend.targets.iter().for_each(|t| write_target(w, t));
    w.flag(r.depth_output == DepthOutput::Shader);
}

fn read_desc(r: &mut Reader) -> Res<PipelineDesc> {
    if !r.flag()? {
        return Ok(PipelineDesc::Compute(ComputeDesc {
            cs: ShaderId(r.id()?),
        }));
    }
    let vs = ShaderId(r.id()?);
    let ps = read_option(r, |r| r.id().map(ShaderId))?;
    let input_layout = r.list(|r| {
        Ok(InputElement {
            semantic: r.text()?,
            index: r.u32()?,
            format: r.u32()?,
            slot: r.u32()?,
            offset: r.u32()?,
            step_rate: r.u32()?,
            per_instance: r.flag()?,
        })
    })?;
    Ok(PipelineDesc::Render(Box::new(RenderDesc {
        vs,
        hs: None,
        ds: None,
        ps,
        input_layout,
        rtv_formats: r.list(Reader::u32)?,
        topology: r.u32()?,
        dsv_format: r.u32()?,
        sample_count: r.u32()?,
        sample_mask: r.u32()?,
        blend: Blend {
            alpha_to_coverage: r.flag()?,
            independent: r.flag()?,
            targets: r.list(read_target)?,
        },
        depth_output: if r.flag()? {
            DepthOutput::Shader
        } else {
            DepthOutput::Metal
        },
    })))
}

/// Also how hn-build's workers hand over what they made.
pub fn write_function(w: &mut Writer, f: &Function) {
    w.text(&f.name);
    w.raw(&f.shader.0);
    for v in [
        f.constant_table_index,
        f.argument_table_index,
        f.argument_table_words,
    ] {
        w.u32(v);
    }
    f.threadgroup.iter().for_each(|v| w.u32(*v));
    w.u32(f.targets_written);
    w.u32(f.vertex_slots);
    w.len(f.arguments.len());
    for a in &f.arguments {
        [a.kind, a.slot, a.flags, a.offset]
            .iter()
            .for_each(|v| w.u32(*v));
    }
    w.bytes(&f.library);
}

pub fn read_function(r: &mut Reader) -> Res<Function> {
    Ok(Function {
        name: r.text()?,
        shader: ShaderId(r.id()?),
        constant_table_index: r.u32()?,
        argument_table_index: r.u32()?,
        argument_table_words: r.u32()?,
        threadgroup: [r.u32()?, r.u32()?, r.u32()?],
        targets_written: r.u32()?,
        vertex_slots: r.u32()?,
        arguments: r.list(|r| {
            Ok(Argument {
                kind: r.u32()?,
                slot: r.u32()?,
                flags: r.u32()?,
                offset: r.u32()?,
            })
        })?,
        library: r.bytes()?.to_vec(),
    })
}

fn write_recipe(w: &mut Writer, recipe: &Recipe) {
    match recipe {
        Recipe::Compute { function } => {
            w.u8(0);
            w.u32(*function);
        }
        Recipe::Render {
            vertex,
            fragment,
            colors,
            topology,
            samples,
            alpha_to_coverage,
        } => {
            w.u8(1);
            w.u32(*vertex);
            write_option(w, *fragment, Writer::u32);
            w.len(colors.len());
            for c in colors {
                w.flag(c.blend);
                for v in [
                    c.format,
                    c.src,
                    c.dst,
                    c.op,
                    c.src_alpha,
                    c.dst_alpha,
                    c.op_alpha,
                    c.write_mask,
                ] {
                    w.u32(v);
                }
            }
            w.u32(*topology);
            w.u32(*samples);
            w.flag(*alpha_to_coverage);
        }
    }
}

fn read_recipe(r: &mut Reader) -> Res<Recipe> {
    if !r.flag()? {
        return Ok(Recipe::Compute { function: r.u32()? });
    }
    Ok(Recipe::Render {
        vertex: r.u32()?,
        fragment: read_option(r, Reader::u32)?,
        colors: r.list(|r| {
            Ok(ColorState {
                blend: r.flag()?,
                format: r.u32()?,
                src: r.u32()?,
                dst: r.u32()?,
                op: r.u32()?,
                src_alpha: r.u32()?,
                dst_alpha: r.u32()?,
                op_alpha: r.u32()?,
                write_mask: r.u32()?,
            })
        })?,
        topology: r.u32()?,
        samples: r.u32()?,
        alpha_to_coverage: r.flag()?,
    })
}

impl Package {
    /// Refuses lists that could not be looked up later: a name or a description twice, or a function that is not there.
    pub fn new(functions: Vec<Function>, entries: Vec<Entry>) -> Res<Self> {
        let mut p = Self {
            digest: Digest([0; 32]),
            functions,
            entries,
        };
        p.check()?;
        p.digest = sha256(&p.body());
        Ok(p)
    }

    fn check(&self) -> Res<()> {
        let (mut names, mut descs) = (HashSet::new(), HashSet::new());
        for e in &self.entries {
            let called = e.names.join(", ");
            if e.names.is_empty() || !e.names.iter().all(|n| names.insert(n)) {
                return Err(format!(
                    "pipeline \"{called}\": no name, or one that is taken"
                ));
            }
            if canonical(&e.desc) != e.desc || !descs.insert(&e.desc) {
                return Err(format!(
                    "pipeline {called}: its description is not in its one spelling, or is there twice"
                ));
            }
            let there = |i: &u32| (*i as usize) < self.functions.len();
            let good = match &e.recipe {
                Recipe::Compute { function } => there(function),
                Recipe::Render {
                    vertex,
                    fragment,
                    colors,
                    ..
                } => there(vertex) && fragment.as_ref().is_none_or(there) && colors.len() <= 8,
            };
            if !good {
                return Err(format!(
                    "pipeline {called}: its shaders are not in the package"
                ));
            }
        }
        let mut names = HashSet::new();
        match self.functions.iter().find(|f| !names.insert(&f.name)) {
            Some(f) => Err(format!("shader {} is there twice", f.name)),
            None => Ok(()),
        }
    }

    fn body(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.len(self.functions.len());
        self.functions
            .iter()
            .for_each(|f| write_function(&mut w, f));
        w.len(self.entries.len());
        for e in &self.entries {
            w.len(e.names.len());
            e.names.iter().for_each(|n| w.text(n));
            write_desc(&mut w, &e.desc);
            write_recipe(&mut w, &e.recipe);
        }
        w.0
    }

    pub fn write(&self) -> Vec<u8> {
        seal(MAGIC, &self.body())
    }

    /// Reads a package. A changed byte anywhere is refused by its checksum before anything is looked at.
    pub fn read(file: &[u8]) -> Res<Self> {
        let (digest, body) = unseal(MAGIC, file)?;
        let mut r = Reader::new(body);
        let functions = r.list(read_function)?;
        let entries = r.list(|r| {
            Ok(Entry {
                names: r.list(Reader::text)?,
                desc: read_desc(r)?,
                recipe: read_recipe(r)?,
            })
        })?;
        r.end()?;
        let p = Self {
            digest,
            functions,
            entries,
        };
        p.check()?;
        Ok(p)
    }

    /// How many names the list has. More than there are entries if some are the same pipeline.
    pub fn names(&self) -> usize {
        self.entries.iter().map(|e| e.names.len()).sum()
    }

    /// Entry numbers by description.
    pub fn index(&self) -> HashMap<&PipelineDesc, usize> {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| (&e.desc, i))
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::state;

    pub(crate) fn small() -> Package {
        let function = |name: &str| Function {
            name: name.into(),
            shader: ShaderId([7; 16]),
            constant_table_index: 29,
            argument_table_index: 30,
            argument_table_words: 4,
            threadgroup: [8, 4, 1],
            targets_written: 3,
            vertex_slots: 1,
            arguments: vec![Argument {
                kind: 1,
                slot: 2,
                flags: 3,
                offset: 4,
            }],
            library: vec![1, 2, 3],
        };
        let render = canonical(&PipelineDesc::Render(Box::new(state::tests::good())));
        let PipelineDesc::Render(r) = &render else {
            unreachable!()
        };
        let colors = state::colors(r, 1).unwrap();
        let entries = vec![
            Entry {
                names: vec!["p0".into(), "p2".into()],
                recipe: Recipe::Render {
                    vertex: 0,
                    fragment: Some(1),
                    colors,
                    topology: 3,
                    samples: 1,
                    alpha_to_coverage: false,
                },
                desc: render,
            },
            Entry {
                names: vec!["p1".into()],
                desc: PipelineDesc::Compute(ComputeDesc {
                    cs: ShaderId([9; 16]),
                }),
                recipe: Recipe::Compute { function: 2 },
            },
        ];
        let functions = vec![function("v"), function("f"), function("c")];
        Package::new(functions, entries).unwrap()
    }

    #[test]
    fn a_package_reads_back_as_it_was() {
        let p = small();
        let back = Package::read(&p.write()).unwrap();
        assert_eq!(back, p);
        assert_eq!((back.names(), back.index().len()), (3, 2));
    }

    #[test]
    fn any_changed_or_missing_byte_is_refused() {
        let file = small().write();
        for at in 0..file.len() {
            let mut bad = file.clone();
            bad[at] ^= 0x10;
            assert!(Package::read(&bad).is_err(), "byte {at}");
            assert!(Package::read(&file[..at]).is_err(), "cut at {at}");
        }
        assert!(Package::read(&[&file[..], &[0]].concat()).is_err());
    }

    #[test]
    fn wrong_contents_with_a_right_checksum_are_refused_too() {
        let p = small();
        let body = p.body();
        for end in 0..body.len() {
            assert!(
                Package::read(&seal(MAGIC, &body[..end])).is_err(),
                "cut at {end}"
            );
        }
        let spoiled = |spoil: &dyn Fn(&mut Package)| {
            let mut p = small();
            spoil(&mut p);
            Package::new(p.functions, p.entries).unwrap_err()
        };
        assert!(spoiled(&|p| p.entries[1].names[0] = "p2".into()).contains("taken"));
        assert!(spoiled(&|p| p.functions.truncate(2)).contains("not in the package"));
        assert!(spoiled(&|p| p.functions[1].name = "v".into()).contains("twice"));
        assert!(spoiled(&|p| p.entries[1].desc = p.entries[0].desc.clone()).contains("twice"));
        assert!(
            spoiled(&|p| {
                if let PipelineDesc::Render(r) = &mut p.entries[0].desc {
                    r.topology = 5;
                }
            })
            .contains("one spelling")
        );
    }
}

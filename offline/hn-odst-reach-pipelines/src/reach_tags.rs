//! Reach's shader, material and mesh tags. The kinds have Halo 3's names, but the records are larger and a material's
//! vertex shader is always a shared one.
use crate::reach_map::{At, Block, Kind, Map, Result, TagId};
use crate::reach_tables::{mode, topology};
use crate::tags::{Codes, keep, shader_id};
use hn_abi::pipeline::ShaderId;
use std::collections::{BTreeSet, HashMap};

/// Size of one compiled shader's record in every shader tag.
const SHADER: usize = 0x98;
/// Where the size and the pointer of the compiled code are in it. A record has places for three versions of the shader, 20
/// bytes apart from offset 4, and the engine asks a function which to make (264214, 264294, 264354). That function always
/// says 1 (72640), so the third, at 0x2c and 0x38, is in the maps and never used.
const CODE: [usize; 2] = [0x18, 0x24];
/// Size of one numbered shader in `rasg`: an id, then the vertex, pixel and compute shader's references.
const NUMBERED: usize = 0x34;

/// A material's own data, whatever tag it sits in.
pub struct Material {
    definition: TagId,
    template: TagId,
    options: Vec<u16>,
    /// The engine's blend mode, `reach_tables::keys`.
    pub blend: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mesh {
    pub vertex: u8,
    pub topology: u32,
    pub transfer: u8,
    /// How it is lit: 0 by a colour in each vertex, 1 by harmonics, 2 by harmonics with light transfer.
    pub lighting: u8,
}

/// One use of a material by a mesh.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Part {
    pub material: TagId,
    pub mesh: Mesh,
    /// The mesh has it as a decal on itself.
    pub decal: bool,
}

/// Reads shader tags once each.
pub struct Reader<'a> {
    pub map: &'a Map,
    shaders: HashMap<At, Option<ShaderId>>,
    pub code: Codes,
}

impl<'a> Reader<'a> {
    pub fn new(map: &'a Map) -> Self {
        Self {
            map,
            shaders: HashMap::new(),
            code: Codes::new(),
        }
    }

    /// Shader `index` of the list at `list`. None: its record is empty.
    pub fn shader(&mut self, list: At, index: usize) -> Result<Option<ShaderId>> {
        let list = self.map.block(list)?;
        if index >= list.count {
            return Err(format!("shader {index} of a list of {}", list.count));
        }
        self.record(list.first + index * SHADER)
    }

    fn record(&mut self, at: At) -> Result<Option<ShaderId>> {
        if let Some(id) = self.shaders.get(&at) {
            return Ok(*id);
        }
        let size = self.map.u32(at + CODE[0])? as usize;
        let id = if size == 0 {
            None
        } else {
            let bytecode = self.map.bytes(at + CODE[1], size)?;
            let id = shader_id(bytecode)?;
            keep(&mut self.code, id, bytecode)?;
            Some(id)
        };
        self.shaders.insert(at, id);
        Ok(id)
    }

    /// Reads every shader of every shader tag, used or not.
    pub fn read_all(&mut self) -> Result<()> {
        for (kind, list) in [
            (b"vtsh", 0x14),
            (b"pixl", 0x14),
            (b"cmps", 0x10),
            (b"glvs", 0x10),
            (b"glps", 0x10),
        ] {
            for (_, tag) in self.map.of_kind(kind) {
                for at in self.map.block(tag.at + list)?.each(SHADER) {
                    self.record(at)
                        .map_err(|e| format!("{kind:?} {}: {e}", tag.name))?;
                }
            }
        }
        Ok(())
    }

    fn element(&self, list: At, index: usize, size: usize) -> Result<Option<At>> {
        let Block { count, first } = self.map.block(list)?;
        Ok((index < count).then(|| first + index * size))
    }

    /// A list's `(first shader, count)` byte pair. None: nothing there.
    fn single(&self, at: At) -> Result<Option<usize>> {
        match (self.map.u8(at)?, self.map.u8(at + 1)?) {
            (_, 0) => Ok(None),
            (first, 1) => Ok(Some(usize::from(first))),
            (_, n) => Err(format!("{n} shaders for one entry point")),
        }
    }

    /// A `vtsh` tag's shader.
    pub fn vertex(&mut self, tag: TagId, entry: u8, vertex: u8) -> Result<Option<ShaderId>> {
        let tag = self.map.tag(tag)?.at;
        let Some(types) = self.element(tag + 4, usize::from(entry), 12)? else {
            return Ok(None);
        };
        let Some(at) = self.element(types, usize::from(vertex), 2)? else {
            return Ok(None);
        };
        match self.single(at)? {
            Some(index) => self.shader(tag + 0x14, index),
            None => Ok(None),
        }
    }

    /// Where a `pixl` or `cmps` tag's list of entry points is. Its shaders are 16 bytes further.
    fn list(&self, tag: TagId) -> Result<At> {
        let tag = self.map.tag(tag)?;
        Ok(tag.at + if tag.kind == Kind(*b"cmps") { 0 } else { 4 })
    }

    /// A `pixl` or `cmps` tag's shader.
    pub fn pixel(&mut self, tag: TagId, entry: u8) -> Result<Option<ShaderId>> {
        let list = self.list(tag)?;
        let Some(at) = self.element(list, usize::from(entry), 2)? else {
            return Ok(None);
        };
        match self.single(at)? {
            Some(index) => self.shader(list + 0x10, index),
            None => Ok(None),
        }
    }

    /// How many entry points a `pixl` or `cmps` tag has a place for.
    pub fn entries(&self, tag: TagId) -> Result<u8> {
        let count = self.map.block(self.list(tag)?)?.count;
        u8::try_from(count).map_err(|_| format!("{count} entry points"))
    }

    /// The entry points and vertex types a `vtsh` tag has shaders for.
    pub fn vertex_uses(&self, tag: TagId) -> Result<Vec<(u8, u8)>> {
        let mut uses = Vec::new();
        let entries = self.map.block(self.map.tag(tag)?.at + 4)?;
        for (entry, types) in (0..).zip(entries.each(12)) {
            for (vertex, at) in (0..).zip(self.map.block(types)?.each(2)) {
                if self.single(at)?.is_some() {
                    uses.push((entry, vertex));
                }
            }
        }
        Ok(uses)
    }

    /// The numbered shaders of `rasg`: vertex, pixel and compute shader tag of each.
    pub fn numbered(&self) -> Result<Vec<[Option<TagId>; 3]>> {
        let map = self.map;
        let (_, rasg) = map.of_kind(b"rasg").next().ok_or("no rasg tag")?;
        map.block(rasg.at + 0x38)?
            .each(NUMBERED)
            .map(|at| {
                Ok([
                    map.reference(at + 4)?,
                    map.reference(at + 0x14)?,
                    map.reference(at + 0x24)?,
                ])
            })
            .collect()
    }

    /// The material at `at`: the start of an `rm??` tag, or inside an effect.
    pub fn material(&self, at: At) -> Result<Material> {
        let map = self.map;
        let need = |at, kind| {
            map.reference(at)?
                .ok_or_else(|| format!("no {kind} where one is needed"))
        };
        let post = map.block(at + 0x38)?;
        if post.count != 1 {
            return Err(format!("{} templates in one material", post.count));
        }
        let blend = map.u32(post.first + 0x68)?;
        Ok(Material {
            definition: need(at, "rmdf")?,
            template: need(post.first, "rmt2")?,
            options: map
                .block(at + 0x20)?
                .each(2)
                .map(|at| map.u16(at))
                .collect::<Result<_>>()?,
            blend: u8::try_from(blend)
                .ok()
                .filter(|&b| b < mode::COUNT)
                .ok_or_else(|| format!("blend mode {blend} is not one of the engine's"))?,
        })
    }

    /// The two shaders the engine picks for a material, entry point and vertex type (263e68, 251db0, 251d3c). None: the
    /// material skips this pass.
    pub fn pair(
        &mut self,
        m: &Material,
        entry: u8,
        vertex: u8,
    ) -> Result<Option<(ShaderId, ShaderId)>> {
        let map = self.map;
        let (definition, template) = (map.tag(m.definition)?.at, map.tag(m.template)?.at);
        if !crate::tags::has_entry(map.u32(template + 0x20)?, entry) {
            return Ok(None);
        }
        // A list of vertex types, each a list of entry points.
        let vs = match map.reference(definition + 0x44)? {
            None => None,
            Some(shared) => {
                let shared = map.tag(shared)?.at;
                match self.element(shared, usize::from(vertex), 12)? {
                    None => None,
                    Some(entries) => self.by_option(m, shared, entries, entry)?,
                }
            }
        };
        // Effects that fetch their own vertices have the shader in the template.
        let vs = match (vs, map.reference(template)?) {
            (None, Some(own)) => self.vertex(own, entry, vertex)?,
            (vs, _) => vs,
        };
        let Some(vs) = vs else { return Ok(None) };
        let ps = match map.reference(definition + 0x34)? {
            None => None,
            Some(shared) => {
                let shared = map.tag(shared)?.at;
                self.by_option(m, shared, shared, entry)?
            }
        };
        let ps = match (ps, map.reference(template + 0x10)?) {
            (None, Some(own)) => self.pixel(own, entry)?,
            (ps, _) => ps,
        };
        Ok(ps.map(|ps| (vs, ps)))
    }

    /// A shared shader, straight from the entry point or through one of the material's options (251db0).
    fn by_option(
        &mut self,
        m: &Material,
        shared: At,
        entries: At,
        entry: u8,
    ) -> Result<Option<ShaderId>> {
        let map = self.map;
        let Some(at) = self.element(entries, usize::from(entry), 16)? else {
            return Ok(None);
        };
        let by_option = map.block(at)?;
        let index = match by_option.count {
            0 => map.i32(at + 12)?,
            1 => {
                let category = usize::from(map.u16(by_option.first)?);
                let option = m
                    .options
                    .get(category)
                    .ok_or_else(|| format!("no option {category}"))?;
                // Below 0 counts as 0, and past the end as the last.
                let option = usize::try_from(*option as i16).unwrap_or(0);
                let choices = map.block(by_option.first + 4)?;
                if choices.count == 0 {
                    return Err(format!("option {category} has no choices"));
                }
                map.i32(choices.first + 4 * option.min(choices.count - 1))?
            }
            n => return Err(format!("a shared shader depends on {n} options")),
        };
        match usize::try_from(index) {
            Ok(index) => self.shader(shared + 0x10, index),
            Err(_) => Ok(None),
        }
    }

    /// Which material each mesh of a list uses.
    pub fn parts(&self, materials: Block, meshes: Block) -> Result<BTreeSet<Part>> {
        let map = self.map;
        let mut out = BTreeSet::new();
        for mesh in meshes.each(0x5c) {
            let parts = map.block(mesh)?;
            if parts.count == 0 {
                continue;
            }
            let kind = map.u8(mesh + 0x32)?;
            let mesh = Mesh {
                vertex: map.u8(mesh + 0x2f)?,
                topology: topology(kind).ok_or_else(|| format!("index buffer of kind {kind}"))?,
                transfer: map.u8(mesh + 0x30)?,
                lighting: map.u8(mesh + 0x31)?,
            };
            for part in parts.each(0x18) {
                // -1: no material.
                let Ok(index) = usize::try_from(map.u16(part)? as i16) else {
                    continue;
                };
                if index >= materials.count {
                    return Err(format!("material {index} of {}", materials.count));
                }
                if let Some(material) = map.reference(materials.first + index * 0x2c)? {
                    let decal =
                        map.u8(part + 0x11)? == 4 || map.tag(material)?.kind == Kind(*b"rmd ");
                    out.insert(Part {
                        material,
                        mesh,
                        decal,
                    });
                }
            }
        }
        Ok(out)
    }
}

//! The tags that decide what is drawn: shaders, templates, materials and meshes.
use crate::map::{At, Block, Map, Result, TagId};
use crate::tables::entry;
use hn_abi::pipeline::ShaderId;
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;

/// Size of one compiled shader's record in every shader tag.
const SHADER: usize = 0x90;

pub type Sha256 = [u8; 32];

/// Compiled shaders by the checksum inside them.
pub type Codes = BTreeMap<ShaderId, Vec<u8>>;

pub fn keep(codes: &mut Codes, id: ShaderId, bytecode: &[u8]) -> Result<()> {
    match codes.get(&id) {
        Some(old) if old != bytecode => Err(format!("two different shaders are called {id}")),
        Some(_) => Ok(()),
        None => {
            codes.insert(id, bytecode.to_vec());
            Ok(())
        }
    }
}

unsafe extern "C" {
    /// CommonCrypto, part of macOS's libSystem.
    fn CC_SHA256(data: *const c_void, size: u32, out: *mut u8) -> *mut u8;
}

pub fn sha256(data: &[u8]) -> Sha256 {
    let mut out = [0; 32];
    let size = u32::try_from(data.len()).expect("a shader is far below 4 GB");
    // SAFETY: `data` is readable for `size` bytes, and CC_SHA256 writes exactly 32.
    unsafe { CC_SHA256(data.as_ptr().cast(), size, out.as_mut_ptr()) };
    out
}

/// The checksum inside a compiled Direct3D shader.
pub fn shader_id(bytecode: &[u8]) -> Result<ShaderId> {
    match (bytecode.first_chunk::<4>(), bytecode.get(4..20)) {
        (Some(b"DXBC"), Some(id)) => Ok(ShaderId(id.try_into().expect("16 bytes"))),
        _ => Err("not a compiled Direct3D shader".into()),
    }
}

/// A material's own data, whatever tag it sits in.
#[derive(Clone, Debug)]
pub struct Material {
    definition: TagId,
    template: TagId,
    options: Vec<u16>,
    /// The engine's blend mode, `tables::blend`.
    pub blend: u8,
    /// Which of a shared vertex shader's two variants.
    variant: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mesh {
    pub vertex: u8,
    pub topology: u32,
    pub transfer: u8,
    pub vertex_colors: bool,
}

/// One use of a material by a mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Part {
    pub material: TagId,
    pub mesh: Mesh,
}

/// Does a template have this entry point? It has one bit for each of the first 32.
pub fn has_entry(entries: u32, entry: u8) -> bool {
    entries
        .checked_shr(entry.into())
        .is_some_and(|e| e & 1 != 0)
}

/// Reads shader tags once each.
pub struct Reader<'a> {
    pub map: &'a Map,
    shaders: HashMap<At, Option<ShaderId>>,
    /// Every shader seen, by the hash the captures use.
    pub seen: HashMap<Sha256, ShaderId>,
    /// Their bytes, for hn-build.
    pub code: Codes,
}

impl<'a> Reader<'a> {
    pub fn new(map: &'a Map) -> Self {
        Self {
            map,
            shaders: HashMap::new(),
            seen: HashMap::new(),
            code: Codes::new(),
        }
    }

    fn need(&self, at: At, kind: &str) -> Result<TagId> {
        self.map
            .reference(at)?
            .ok_or_else(|| format!("no {kind} where one is needed"))
    }

    /// Shader `index` of the list at `list`. None: its record is empty.
    fn shader(&mut self, list: At, index: usize) -> Result<Option<ShaderId>> {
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
        let size = self.map.u32(at + 0x14)? as usize;
        let id = if size == 0 {
            None
        } else {
            let bytecode = self.map.bytes(at + 0x20, size)?;
            let id = shader_id(bytecode)?;
            self.seen.insert(sha256(bytecode), id);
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
            (b"cmpu", 0x14),
            (b"glvs", 0x10),
            (b"glps", 0x10),
        ] {
            for (_, tag) in self.map.of_kind(kind) {
                for at in self.map.block(tag.at + list)?.each(SHADER) {
                    self.record(at)?;
                }
            }
        }
        Ok(())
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
        let Some(types) = self.element(tag + 4, entry, 12)? else {
            return Ok(None);
        };
        let Some(at) = self.element(types, vertex, 2)? else {
            return Ok(None);
        };
        match self.single(at)? {
            Some(index) => self.shader(tag + 0x14, index),
            None => Ok(None),
        }
    }

    /// A `pixl` or `cmpu` tag's shader.
    pub fn pixel(&mut self, tag: TagId, entry: u8) -> Result<Option<ShaderId>> {
        let tag = self.map.tag(tag)?.at;
        let Some(at) = self.element(tag + 4, entry, 2)? else {
            return Ok(None);
        };
        match self.single(at)? {
            Some(index) => self.shader(tag + 0x14, index),
            None => Ok(None),
        }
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

    /// Every shader of a `cmpu` tag that an entry point names.
    pub fn compute(&mut self, tag: TagId) -> Result<Vec<ShaderId>> {
        let entries = self.map.block(self.map.tag(tag)?.at + 4)?.count;
        let entries = u8::try_from(entries).map_err(|_| format!("{entries} entry points"))?;
        let mut all = Vec::new();
        for entry in 0..entries {
            all.extend(self.pixel(tag, entry)?);
        }
        Ok(all)
    }

    fn element(&self, list: At, index: u8, size: usize) -> Result<Option<At>> {
        let Block { count, first } = self.map.block(list)?;
        let index = usize::from(index);
        Ok((index < count).then(|| first + index * size))
    }

    /// The material at `at`: the start of an `rm??` tag, or inside an effect.
    pub fn material(&self, at: At) -> Result<Material> {
        let map = self.map;
        let options = map.block(at + 0x10)?;
        let post = map.block(at + 0x28)?;
        if post.count != 1 {
            return Err(format!("{} templates in one material", post.count));
        }
        let blend = map.u32(post.first + 0x68)?;
        Ok(Material {
            definition: self.need(at, "rmdf")?,
            template: self.need(post.first, "rmt2")?,
            options: options
                .each(2)
                .map(|at| map.u16(at))
                .collect::<Result<_>>()?,
            blend: u8::try_from(blend)
                .ok()
                .filter(|b| crate::tables::MODES.contains(b))
                .ok_or_else(|| format!("blend mode {blend} is not one of the engine's"))?,
            variant: usize::from(map.u8(at + 0x37)? & 1),
        })
    }

    /// The two shaders the engine picks for a material, entry point and vertex type (28a1f0, 28a0b0): the shared ones
    /// of its definition if there are any, else its template's. None: the material skips this pass.
    pub fn pair(
        &mut self,
        m: &Material,
        entry: u8,
        vertex: u8,
    ) -> Result<Option<(ShaderId, ShaderId)>> {
        let template = self.map.tag(m.template)?.at;
        if !has_entry(self.map.u32(template + 0x20)?, entry) {
            return Ok(None);
        }
        let Some(vs) = self.material_vertex(m, entry, vertex)? else {
            return Ok(None);
        };
        Ok(self.material_pixel(m, entry)?.map(|ps| (vs, ps)))
    }

    fn material_vertex(&mut self, m: &Material, entry: u8, vertex: u8) -> Result<Option<ShaderId>> {
        let definition = self.map.tag(m.definition)?.at;
        if let Some(shared) = self.map.reference(definition + 0x44)? {
            let shared = self.map.tag(shared)?.at;
            if let Some(entries) = self.element(shared, vertex, 12)?
                && let Some(at) = self.element(entries, entry, 20)?
                && let Ok(index) = usize::try_from(self.map.i32(at + 12 + 4 * m.variant)?)
            {
                return self.shader(shared + 0x10, index);
            }
        }
        match self.map.reference(self.map.tag(m.template)?.at)? {
            Some(own) => self.vertex(own, entry, vertex),
            None => Ok(None),
        }
    }

    pub fn material_pixel(&mut self, m: &Material, entry: u8) -> Result<Option<ShaderId>> {
        let map = self.map;
        let definition = map.tag(m.definition)?.at;
        if let Some(shared) = map.reference(definition + 0x34)? {
            let shared = map.tag(shared)?.at;
            if let Some(at) = self.element(shared, entry, 20)? {
                let by_option = map.block(at)?;
                let index = match by_option.count {
                    0 => map.i32(at + 12)?,
                    1 => {
                        let category = usize::from(map.u16(by_option.first)?);
                        let option = *m
                            .options
                            .get(category)
                            .ok_or_else(|| format!("no option {category}"))?;
                        let choices = map.block(by_option.first + 4)?;
                        if usize::from(option) >= choices.count {
                            return Err(format!("option {option} of {}", choices.count));
                        }
                        map.i32(choices.first + 4 * usize::from(option))?
                    }
                    n => return Err(format!("a shared pixel shader depends on {n} options")),
                };
                if let Ok(index) = usize::try_from(index) {
                    return self.shader(shared + 0x10, index);
                }
            }
        }
        match map.reference(map.tag(m.template)?.at + 0x10)? {
            Some(own) => self.pixel(own, entry),
            None => Ok(None),
        }
    }

    /// Which material each mesh of a `mode`, `sbsp` or `Lbsp` tag uses, given its material and mesh lists.
    pub fn parts(&self, materials: Block, meshes: Block, out: &mut Vec<Part>) -> Result<()> {
        let map = self.map;
        for mesh in meshes.each(0x4c) {
            let parts = map.block(mesh)?;
            if parts.count == 0 {
                continue;
            }
            let kind = map.u8(mesh + 0x30)?;
            let vertex = map.u8(mesh + 0x2e)?;
            let mesh = Mesh {
                vertex,
                topology: crate::tables::topology(kind)
                    .ok_or_else(|| format!("index buffer of kind {kind}"))?,
                transfer: map.u8(mesh + 0x2f)?,
                vertex_colors: map.u8(mesh + 0x2c)? & 1 != 0,
            };
            for part in parts.each(16) {
                // -1: no material. Kind 5: never drawn.
                let Ok(index) = usize::try_from(map.u16(part)? as i16) else {
                    continue;
                };
                if map.u8(part + 12)? == 5 {
                    continue;
                }
                if index >= materials.count {
                    return Err(format!("material {index} of {}", materials.count));
                }
                if let Some(material) = map.reference(materials.first + index * 0x24)? {
                    out.push(Part { material, mesh });
                }
            }
        }
        Ok(())
    }
}

/// Entry points for a mesh's stored lighting (static pass, objects): one colour per vertex, or spherical harmonics with
/// the mesh's light-transfer type. A quality setting can drop the second to plain harmonics, so both are listed.
pub fn object_lighting(mesh: Mesh) -> Vec<u8> {
    if mesh.vertex_colors {
        return vec![entry::PER_VERTEX_COLOR];
    }
    match mesh.transfer {
        1 => vec![entry::SH, entry::PRT_AMBIENT],
        2 => vec![entry::SH, entry::PRT_LINEAR],
        3 => vec![entry::SH, entry::PRT_QUADRATIC],
        _ => vec![entry::SH],
    }
}

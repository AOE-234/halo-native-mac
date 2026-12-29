//! Materials, their shaders, and the tags that put them on something.
use crate::Result;
use crate::left_out::LeftOut;
use crate::map::{At, Block, Map, TagId, u32_at};
use hn_abi::pipeline::ShaderId;
use hn_shaders::dxbc::Dxbc;
use std::collections::{BTreeMap, BTreeSet};

/// A `mats` tag: which shader each entry point uses. Vertex shaders are chosen by vertex type too.
pub struct Material {
    bank: TagId,
    vertex: BTreeMap<(u8, u8), usize>,
    pixel: BTreeMap<u8, usize>,
}

impl Material {
    /// Entry point and vertex type of every vertex shader.
    pub fn pairs(&self) -> impl Iterator<Item = (u8, u8)> {
        self.vertex.keys().copied()
    }
}

/// A `mtsb` tag: the compiled shaders that `mats` tags share.
#[derive(Default)]
struct Bank<'a> {
    vertex: Vec<Option<Dxbc<'a>>>,
    /// Vertex type and entry point whose input layout each vertex shader was made for.
    made_for: Vec<Option<(u8, u8)>>,
    pixel: Vec<Option<Dxbc<'a>>>,
}

/// A `mats` tag with the blend mode that its user chose.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Look {
    pub shaders: TagId,
    pub blend: u8,
}

/// One piece of a mesh as it is drawn.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Part {
    pub look: Look,
    pub vertex: u8,
    pub topology: u32,
}

/// One shader the engine asks for by number: the tags with its vertex and its pixel shader.
#[derive(Clone, Copy)]
pub struct Explicit {
    pub vertex: Option<TagId>,
    pub pixel: Option<TagId>,
}

/// Where a shader sits: at an entry point of a material.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Seat {
    /// The engine asks for it by this number.
    numbered: Option<u8>,
    entry: u8,
    pixel: bool,
}

impl std::fmt::Display for Seat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.numbered {
            Some(n) => write!(f, "rasg {n}")?,
            None => write!(f, "materials")?,
        }
        let stage = if self.pixel { "pixel" } else { "vertex" };
        write!(f, ", {stage} shader, entry {}", self.entry)
    }
}

pub struct Reader<'a> {
    pub map: Map<'a>,
    materials: BTreeMap<TagId, Material>,
    banks: BTreeMap<TagId, Bank<'a>>,
}

fn number(n: usize, what: &str) -> Result<u8> {
    u8::try_from(n).map_err(|_| format!("{what} {n}"))
}

/// The Direct3D 11 shader of one 0x80-byte record. (A second one in the record is for another machine.)
fn shader<'a>(map: &Map<'a>, record: At) -> Result<Option<Dxbc<'a>>> {
    let bytes = map.bytes(record + 0x18, record + 0x24)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let size = u32_at(bytes, 24)? as usize;
    Dxbc::parse(
        bytes
            .get(..size)
            .ok_or("a shader is longer than its record says")?,
    )
    .map(Some)
}

impl<'a> Reader<'a> {
    pub fn new(map: Map<'a>) -> Result<Self> {
        let (mut materials, mut banks) = (BTreeMap::new(), BTreeMap::new());
        for (id, tag) in map.of_kind(b"mats") {
            let Some(bank) = map.reference(tag.at + 0x24)? else {
                continue;
            };
            let mut m = Material {
                bank,
                vertex: BTreeMap::new(),
                pixel: BTreeMap::new(),
            };
            for (entry, at) in map.block(tag.at + 0x34)?.each(12).enumerate() {
                for (vertex, at) in map.block(at)?.each(8).enumerate() {
                    if let Ok(i) = usize::try_from(map.i32(at + 4)?) {
                        m.vertex.insert(
                            (
                                number(entry, "entry point")?,
                                number(vertex, "vertex type")?,
                            ),
                            i,
                        );
                    }
                }
            }
            for (entry, at) in map.block(tag.at + 0x40)?.each(8).enumerate() {
                if let Ok(i) = usize::try_from(map.i32(at + 4)?) {
                    m.pixel.insert(number(entry, "entry point")?, i);
                }
            }
            materials.insert(id, m);
        }
        for (id, tag) in map.of_kind(b"mtsb") {
            let read = |at| {
                map.block(at)?
                    .each(0x80)
                    .map(|r| shader(&map, r))
                    .collect::<Result<Vec<_>>>()
            };
            let made_for = map.block(tag.at + 0x18)?.each(12).map(|at| {
                let (vertex, entry) = (map.i32(at)?, map.i32(at + 4)?);
                Ok(u8::try_from(vertex).ok().zip(u8::try_from(entry).ok()))
            });
            let bank = Bank {
                vertex: read(tag.at)?,
                made_for: made_for.collect::<Result<_>>()?,
                pixel: read(tag.at + 0x24)?,
            };
            banks.insert(id, bank);
        }
        Ok(Self {
            map,
            materials,
            banks,
        })
    }

    pub fn material(&self, id: TagId) -> Option<&Material> {
        self.materials.get(&id)
    }

    fn bank(&self, m: &Material) -> Result<&Bank<'a>> {
        self.banks
            .get(&m.bank)
            .ok_or_else(|| format!("tag {} is no shader bank", m.bank))
    }

    /// The vertex shader, and the vertex type and entry point it was made for. None: the material has none there.
    #[expect(clippy::type_complexity, reason = "a shader and where it came from")]
    pub fn vertex(
        &self,
        id: TagId,
        entry: u8,
        vertex: u8,
    ) -> Result<Option<(&Dxbc<'a>, Option<(u8, u8)>)>> {
        let Some(m) = self.material(id) else {
            return Ok(None);
        };
        let Some(&i) = m.vertex.get(&(entry, vertex)) else {
            return Ok(None);
        };
        let bank = self.bank(m)?;
        let shader = bank
            .vertex
            .get(i)
            .ok_or("a vertex shader number outside its bank")?;
        Ok(shader
            .as_ref()
            .map(|s| (s, bank.made_for.get(i).copied().flatten())))
    }

    pub fn pixel(&self, id: TagId, entry: u8) -> Result<Option<&Dxbc<'a>>> {
        let Some(m) = self.material(id) else {
            return Ok(None);
        };
        let Some(&i) = m.pixel.get(&entry) else {
            return Ok(None);
        };
        Ok(self
            .bank(m)?
            .pixel
            .get(i)
            .ok_or("a pixel shader number outside its bank")?
            .as_ref())
    }

    /// The material at `at`: a `mat ` tag, or the same structure inside another tag.
    pub fn look(&self, at: At) -> Result<Option<Look>> {
        let Some(shaders) = self.map.reference(at)? else {
            return Ok(None);
        };
        let blend = match self.map.block(at + 0x1c)?.at(0, 0) {
            Some(first) => self.map.u8(first + 0x78)?,
            None => 0,
        };
        if blend >= crate::blend::COUNT {
            return Err(format!("a material at {at:#x} has blend mode {blend}"));
        }
        Ok(Some(Look { shaders, blend }))
    }

    /// The material that a reference to a `mat ` tag at `at` names.
    pub fn look_of(&self, at: At, named: &mut BTreeSet<TagId>) -> Result<Option<Look>> {
        let Some(id) = self.map.reference(at)? else {
            return Ok(None);
        };
        named.insert(id);
        let tag = self.map.tag(id)?;
        if tag.kind == *b"mat " {
            self.look(tag.at)
        } else {
            Ok(None)
        }
    }

    /// Every piece of the meshes of a model or a level.
    pub fn parts(
        &self,
        materials: Block,
        meshes: Block,
        named: &mut BTreeSet<TagId>,
        left_out: &mut LeftOut,
    ) -> Result<BTreeSet<Part>> {
        let looks = materials
            .each(0x2c)
            .map(|at| self.look_of(at, named))
            .collect::<Result<Vec<_>>>()?;
        let mut parts = BTreeSet::new();
        for mesh in meshes.each(0x70) {
            let (vertex, buffer) = (self.map.u8(mesh + 0x31)?, self.map.u8(mesh + 0x34)?);
            for part in self.map.block(mesh)?.each(0x18) {
                const NEVER_DRAWN: u8 = 1;
                let material = usize::from(self.map.u32(part)? as u16);
                let Some(look) = looks.get(material).copied().flatten() else {
                    let why = "a piece of a mesh without a material that can be drawn";
                    *left_out.entry(why.into()).or_default() += 1;
                    continue;
                };
                if self.map.u8(part + 0x12)? & NEVER_DRAWN != 0 {
                    let why = "a piece of a mesh with the mark \"never drawn\"";
                    *left_out.entry(why.into()).or_default() += 1;
                    continue;
                }
                let topology =
                    topology(buffer).ok_or_else(|| format!("index buffer type {buffer}"))?;
                parts.insert(Part {
                    look,
                    vertex,
                    topology,
                });
            }
        }
        Ok(parts)
    }

    /// Every shader of the shader banks, and at which entry points of which materials it sits, if at any.
    pub fn places(&self) -> Result<BTreeMap<ShaderId, BTreeSet<Seat>>> {
        let mut numbers = BTreeMap::<TagId, u8>::new();
        for (i, shader) in self.explicit()?.iter().enumerate() {
            for id in [shader.vertex, shader.pixel].into_iter().flatten() {
                let id = match self.map.tag(id)? {
                    t if t.kind == *b"mat " => self.look(t.at)?.map_or(id, |l| l.shaders),
                    _ => id,
                };
                numbers.entry(id).or_insert(number(i, "numbered shader")?);
            }
        }
        let mut all = BTreeMap::<_, BTreeSet<_>>::new();
        for bank in self.banks.values() {
            for shader in bank.vertex.iter().chain(&bank.pixel).flatten() {
                all.entry(shader.id).or_default();
            }
        }
        for (id, m) in &self.materials {
            let bank = self.bank(m)?;
            let numbered = numbers.get(id).copied();
            let vertex = m
                .vertex
                .iter()
                .map(|(&(e, _), &i)| (e, false, bank.vertex.get(i)));
            let pixel = m.pixel.iter().map(|(&e, &i)| (e, true, bank.pixel.get(i)));
            for (entry, pixel, shader) in vertex.chain(pixel) {
                if let Some(shader) = shader.ok_or("a shader number outside its bank")? {
                    all.entry(shader.id).or_default().insert(Seat {
                        numbered,
                        entry,
                        pixel,
                    });
                }
            }
        }
        Ok(all)
    }

    /// The shaders of the `rasg` tag, by number.
    pub fn explicit(&self) -> Result<Vec<Explicit>> {
        let Some((_, tag)) = self.map.of_kind(b"rasg").next() else {
            return Ok(vec![]);
        };
        let list = self.map.block(tag.at + 0x18)?.each(0x24);
        list.map(|at| {
            Ok(Explicit {
                vertex: self.map.reference(at + 4)?,
                pixel: self.map.reference(at + 0x14)?,
            })
        })
        .collect()
    }
}

/// `D3D11_PRIMITIVE_TOPOLOGY`.
pub const LIST: u32 = 4;

/// An index buffer's own type number to a topology.
fn topology(index_buffer_type: u8) -> Option<u32> {
    [1, 2, 3, 4, 0, 5]
        .get(usize::from(index_buffer_type))
        .copied()
        .filter(|&t| t != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topologies() {
        assert_eq!(
            [3, 4, 5, 9].map(topology),
            [Some(LIST), None, Some(5), None]
        );
    }
}

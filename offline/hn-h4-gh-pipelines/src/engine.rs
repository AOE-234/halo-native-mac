//! What the engine keeps in tables of its own file: the formats of its surfaces and its vertex layouts. Read from the
//! game's file itself, by name where there are names, because the two games number their surfaces differently.
use crate::Result;
use crate::map::{u32_at, u64_at};
use hn_abi::pipeline::InputElement;
use std::collections::BTreeMap;

/// A Windows library as it lies in its file.
struct Image<'a> {
    file: &'a [u8],
    base: u64,
    /// Address, size and place in the file of each section.
    sections: Vec<(usize, usize, usize)>,
}

impl<'a> Image<'a> {
    fn read(file: &'a [u8]) -> Result<Self> {
        let head = u32_at(file, 0x3c)? as usize;
        if file.get(head..head + 4) != Some(b"PE\0\0") {
            return Err("not a Windows library".into());
        }
        let count = u32_at(file, head + 4)? >> 16;
        let first = head + 24 + (u32_at(file, head + 20)? & 0xffff) as usize;
        let sections = (0..count as usize).map(|i| {
            let at = first + 40 * i;
            Ok((
                u32_at(file, at + 12)? as usize,
                u32_at(file, at + 16)? as usize,
                u32_at(file, at + 20)? as usize,
            ))
        });
        Ok(Self {
            file,
            base: u64_at(file, head + 48)?,
            sections: sections.collect::<Result<_>>()?,
        })
    }

    /// The bytes from an address on.
    fn at(&self, address: usize) -> Result<&'a [u8]> {
        let section = self
            .sections
            .iter()
            .find(|s| (s.0..s.0 + s.1).contains(&address));
        section
            .and_then(|s| self.file.get(address - s.0 + s.2..s.2 + s.1))
            .ok_or_else(|| format!("address {address:#x} is in no section"))
    }
    fn pointer(&self, from: &[u8], at: usize) -> Result<usize> {
        u64_at(from, at)?
            .checked_sub(self.base)
            .map(|a| a as usize)
            .ok_or_else(|| "a pointer below the library".into())
    }
    fn text(&self, address: usize) -> Result<&'a str> {
        let text = self
            .at(address)?
            .split(|&b| b == 0)
            .next()
            .unwrap_or_default();
        std::str::from_utf8(text).map_err(|e| e.to_string())
    }
}

/// Surfaces whose table entry has no format: the engine makes them while it runs, with the format given in its code.
/// Where the code gives several, each is here.
const MADE_WHILE_RUNNING: [(&str, &[u32]); 11] = [
    // Entries 0 and 1 of the table of variants: the scene is 1, its copy 0 (e84650).
    ("accum_LDR", &[26]),
    ("accum_LDR_temp", &[10]),
    // 93 is what a menu blurs in (3f6305).
    ("dynamic_cui_0", &[28, 29, 93]),
    ("dynamic_forge_lighting", &[24]),
    ("dynamic_forge_postprocess", &[28]),
    ("dynamic_forge_sun_half_width", &[28]),
    ("dynamic_forge_loading_screen", &[28]),
    ("dynamic_forge_per_vertex", &[85]),
    ("dynamic_forge_structure_sun_half_width", &[28]),
    ("dynamic_forge_compressed_lightmap", &[3]),
    ("dynamic_forge_compressed_structure_sun", &[3]),
];

pub const VERTEX_TYPES: u8 = 55;
/// A surface's entry: its name, then size, format and how it is used.
const SURFACE: usize = 88;

/// The second vertex buffer an entry point adds (397104).
fn stream(entry: u8) -> Option<usize> {
    match entry {
        2..=6 | 9 | 10 | 16 | 21 | 31 | 34..=36 => Some(2),
        17 => Some(1),
        20 => None,
        _ => Some(0),
    }
}
/// The engine stops joining at this many elements.
const MOST_ELEMENTS: usize = 16;
const WATER: u8 = 18;

pub struct Engine {
    surfaces: BTreeMap<String, Vec<u32>>,
    /// By vertex type.
    base: Vec<Vec<InputElement>>,
    streams: Vec<Vec<InputElement>>,
}

impl Engine {
    /// `layouts`: the address of the table of vertex layouts.
    pub fn read(file: &[u8], layouts: usize) -> Result<Self> {
        let image = Image::read(file)?;
        Ok(Self {
            surfaces: surfaces(&image)?,
            base: groups(&image, layouts, VERTEX_TYPES.into())?,
            streams: groups(&image, layouts + 0x3b0, 3)?,
        })
    }

    /// The formats a surface can have. A name with no entry is a mistake in a rule or a surface that only the other game
    /// has: None.
    pub fn formats(&self, surface: &str) -> Option<&[u32]> {
        self.surfaces.get(surface).map(Vec::as_slice)
    }

    /// None: the engine has no layout there, so such a draw cannot happen.
    pub fn layout(&self, vertex: u8, entry: u8) -> Option<Vec<InputElement>> {
        let extra = if vertex == WATER { 0 } else { stream(entry)? };
        let parts = [self.base.get(usize::from(vertex))?, &self.streams[extra]];
        Some(
            parts
                .into_iter()
                .flatten()
                .take(MOST_ELEMENTS)
                .cloned()
                .collect(),
        )
    }
}

fn surfaces(image: &Image<'_>) -> Result<BTreeMap<String, Vec<u32>>> {
    const FIRST: &[u8] = b"\0_surface_none\0";
    let position = |what: &[u8]| {
        let (section, i) = image.sections.iter().find_map(|s| {
            let bytes = image.file.get(s.2..s.2 + s.1)?;
            bytes
                .windows(what.len())
                .position(|w| w == what)
                .map(|i| (s, i))
        })?;
        Some(section.0 + i)
    };
    let name = position(FIRST).ok_or("no surface names in the game's file")? + 1;
    let table = position(&(image.base + name as u64).to_le_bytes())
        .ok_or("no surface table in the game's file")?;
    let mut all = BTreeMap::new();
    for i in 0.. {
        let entry = image.at(table + SURFACE * i)?;
        let Ok(name) = image.pointer(entry, 0).and_then(|p| image.text(p)) else {
            break;
        };
        let Some(name) = name.strip_prefix("_surface_") else {
            break;
        };
        let (format, srgb) = (u32_at(entry, 24)?, u32_at(entry, 32)?);
        let formats = match (format, srgb) {
            (0, _) => MADE_WHILE_RUNNING
                .iter()
                .find(|s| s.0 == name)
                .map_or(vec![], |s| s.1.to_vec()),
            (28, 1) => vec![29],
            (n, 0) => vec![n],
            (n, s) => return Err(format!("surface {name}: format {n} with sRGB {s}")),
        };
        all.insert(name.to_owned(), formats);
    }
    Ok(all)
}

fn groups(image: &Image<'_>, at: usize, count: usize) -> Result<Vec<Vec<InputElement>>> {
    let group = |i: usize| {
        let entry = image.at(at + 16 * i)?;
        if u64_at(entry, 0)? == 0 {
            return Ok(vec![]);
        }
        let elements = image.at(image.pointer(entry, 0)?)?;
        (0..u32_at(entry, 8)? as usize)
            .map(|n| element(image, elements, 32 * n))
            .collect()
    };
    (0..count).map(group).collect()
}

/// One `D3D11_INPUT_ELEMENT_DESC`.
fn element(image: &Image<'_>, from: &[u8], at: usize) -> Result<InputElement> {
    let field = |n: usize| u32_at(from, at + 8 + 4 * n);
    let semantic = image.text(image.pointer(from, at)?)?;
    let known = [
        "POSITION",
        "NORMAL",
        "TANGENT",
        "TEXCOORD",
        "COLOR",
        "BLENDINDICES",
        "BLENDWEIGHT",
    ];
    if !known.contains(&semantic) || field(4)? > 1 {
        return Err(format!(
            "the table of vertex layouts is not where it should be: {semantic:?}"
        ));
    }
    Ok(InputElement {
        semantic: semantic.into(),
        index: field(0)?,
        format: field(1)?,
        slot: field(2)?,
        offset: field(3)?,
        per_instance: field(4)? == 1,
        step_rate: field(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library with one section at address 0x1000 that lies at 0x200 in the file.
    fn library(section: &[u8]) -> Vec<u8> {
        let mut f = vec![0; 0x200];
        let mut put = |at: usize, n: u32| f[at..at + 4].copy_from_slice(&n.to_le_bytes());
        put(0x3c, 0x40);
        put(0x40, 0x4550);
        put(0x44, 1 << 16);
        put(0x54, 0xf0);
        put(0x70, 0x8000_0000);
        put(0x74, 1);
        for (i, n) in [0x1000, section.len() as u32, 0x200]
            .into_iter()
            .enumerate()
        {
            put(0x40 + 24 + 0xf0 + 12 + 4 * i, n);
        }
        f.extend(section);
        f
    }

    #[test]
    fn reads_surfaces_and_layouts() {
        let base = 0x1_8000_1000u64;
        let mut s = b"?\0_surface_none\0_surface_albedo\0POSITION\0".to_vec();
        s.resize(0x40, 0);
        for (name, format, srgb) in [(2u64, 0u32, 0u32), (16, 28, 1)] {
            let from = s.len();
            s.extend((base + name).to_le_bytes());
            s.resize(from + SURFACE, 0);
            s[from + 24..from + 28].copy_from_slice(&format.to_le_bytes());
            s[from + 32..from + 36].copy_from_slice(&srgb.to_le_bytes());
        }
        s.resize(0x200, 0);
        // One vertex type that has a layout; every other group is empty.
        s.extend((base + 0x800).to_le_bytes());
        s.extend(1u64.to_le_bytes());
        s.resize(0x800, 0);
        s.extend((base + 32).to_le_bytes());
        for n in [0u32, 2, 0, 0, 0, 0] {
            s.extend(n.to_le_bytes());
        }
        let engine = Engine::read(&library(&s), 0x1200).unwrap();
        assert_eq!(engine.formats("albedo"), Some(&[29][..]));
        assert_eq!(engine.formats("nothing"), None);
        let layout = engine.layout(0, 1).unwrap();
        assert_eq!(
            (layout.len(), layout[0].semantic.as_str(), layout[0].format),
            (1, "POSITION", 2)
        );
        assert!(engine.layout(0, 20).is_none() && engine.layout(55, 0).is_none());
        assert!(Engine::read(&library(&s), 0x1040).is_err());
        assert!(Engine::read(b"MZ", 0).is_err());
    }

    #[test]
    fn entry_points_add_the_stream_they_read() {
        assert_eq!(
            [0, 1, 3, 7, 17, 25, 34].map(stream),
            [0, 0, 2, 0, 1, 0, 2].map(Some)
        );
        assert_eq!(stream(20), None);
    }
}

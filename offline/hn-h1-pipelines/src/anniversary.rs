//! The Anniversary cache is two *stage* dictionaries, not a table of draws.
//! 21dd11..21ddaa serializes (stage+1, one-based enabled macro numbers) as a
//! byte string. 21db36..21db49 formats its lookup result as shaderbinary%06d.
//! Reconcile preload, direct lookup and DXBC stage independently before use.
use super::*;
use hn_shaders::dxbc::Stage;
use serde::Serialize;

#[derive(Serialize)]
pub struct Family {
    #[serde(skip)]
    pub references: usize,
    macros: Vec<String>,
    keys: Vec<(Vec<u8>, u32)>,
    binaries: Vec<ShaderId>,
}

// The S3D directory is in the inflated stream. Check all sizes before slicing.
pub fn files(pak: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut head = Reader::new(pak);
    let mut offsets = head.list(Reader::u32)?;
    if offsets.len() != 104 || offsets.first() != Some(&0x40000) {
        return Err("unexpected initial textures pack".into());
    }
    offsets.push(pak.len().try_into()?);
    let mut body = Vec::new();
    for pair in offsets.windows(2) {
        let block = pak
            .get(pair[0] as usize..pair[1] as usize)
            .ok_or("S3D block bounds")?;
        let size = Reader::new(block).u32()? as usize;
        if size > 131072 {
            return Err("oversized S3D block".into());
        }
        body.extend(inflate(&block[4..], size)?);
    }
    let mut r = Reader::new(&body);
    let count = r.u32()?;
    let mut files = BTreeMap::new();
    for _ in 0..count {
        let at = r.u32()? as usize;
        let size = r.u32()? as usize;
        let name = r.text()?;
        let kind = r.u32()?;
        r.raw(8)?;
        if kind == 3 {
            let bytes = body.get(at..at + size).ok_or("S3D file bounds")?;
            if files.insert(name, bytes.to_vec()).is_some() {
                return Err("duplicate S3D source".into());
            }
        }
    }
    Ok(files)
}

pub fn sources(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, u32> {
    let one = |(name, bytes): (&String, &Vec<u8>)| (name.clone(), crc(bytes));
    files.iter().map(one).collect()
}

fn crc(data: &[u8]) -> u32 {
    let mut x = !0_u32;
    for &b in data {
        x ^= u32::from(b);
        for _ in 0..8 {
            x = (x >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(x & 1));
        }
    }
    !x
}

impl Family {
    pub fn read(
        mut entries: BTreeMap<u32, Vec<u8>>,
        pack: &mut Pack,
        sources: &BTreeMap<String, u32>,
    ) -> Result<Self> {
        let mut take = |name: &str| {
            entries
                .remove(&crc(name.as_bytes()))
                .ok_or_else(|| format!("missing {name}"))
        };
        let m = take("macro")?;
        let keys = take("filenamespreload")?;
        let count = u32::from_le_bytes(take("binarydictionarysize")?.as_slice().try_into()?);
        let mut m = Reader::new(&m);
        let macros = m.list(Reader::text)?;
        m.end()?;
        let mut binaries = vec![];
        let mut stages = vec![];
        for i in 0..count {
            let code = take(&format!("shaderbinary{i:06}"))?;
            stages.push(match Dxbc::parse(&code)?.stage {
                Stage::Vertex => 1,
                Stage::Pixel => 2,
                _ => return Err("unexpected SDC stage".into()),
            });
            binaries.push(add(pack, &code)?);
        }
        let mut used = BTreeSet::new();
        let mut r = Reader::new(&keys);
        let keys = r.list(|r| {
            let key = r.bytes()?;
            let id = r.u32()?;
            let (&stage, flags) = key.split_first().ok_or("empty SDC key")?;
            if stages.get(id as usize) != Some(&stage)
                || flags
                    .iter()
                    .any(|&i| i == 0 || usize::from(i) > macros.len())
                || !flags.windows(2).all(|w| w[0] < w[1])
                || entries.remove(&crc(key)).as_deref() != Some(&id.to_le_bytes()[..])
            {
                return Err(format!("bad SDC key {key:?} for binary {id}"));
            }
            used.insert(id);
            Ok((key.to_vec(), id))
        })?;
        r.end()?;
        if used.len() != binaries.len() || entries.len() != 1 {
            return Err("unaccounted SDC entries".into());
        }
        let mut deps = Reader::new(entries.get(&0x6044248d).ok_or("SDC source list")?);
        let references = deps.u32()? as usize;
        if references == 0 {
            return Err("empty SDC source list".into());
        }
        for _ in 0..references {
            let name = deps.text()?;
            if sources.get(&name) != Some(&deps.u32()?) {
                return Err(format!("SDC source differs: {name}").into());
            }
        }
        deps.end()?;
        Ok(Self {
            references,
            macros,
            keys,
            binaries,
        })
    }
    pub fn len(&self) -> usize {
        self.binaries.len()
    }
    pub fn requests(&self) -> usize {
        self.keys.len()
    }

    /// Vertex and pixel shaders with the names of their switches.
    pub fn stages(&self) -> [Vec<(BTreeSet<&str>, ShaderId)>; 2] {
        let mut all = [vec![], vec![]];
        // `read` has checked the stage and every number.
        for (key, id) in &self.keys {
            let on = key[1..].iter().map(|&n| &*self.macros[usize::from(n) - 1]);
            all[usize::from(key[0] - 1)].push((on.collect(), self.binaries[*id as usize]));
        }
        all
    }

    /// Its switches, and each shader by the number of its stage and switches, as `h2/permutations.json` has them.
    pub fn choices(&self) -> serde_json::Value {
        let one = |(key, id): &(Vec<u8>, u32)| {
            let key: String = key.iter().map(|n| format!("{n:02x}")).collect();
            (key, self.binaries[*id as usize].to_string())
        };
        let choices: BTreeMap<_, _> = self.keys.iter().map(one).collect();
        serde_json::json!({"defines": self.macros, "choices": choices})
    }

    // Group only for offline validation. Matching the macro bits common to both
    // stages is necessary for a shared request, not proof it was ever issued.
    pub fn groups(&self) -> BTreeMap<Vec<u8>, [BTreeSet<ShaderId>; 2]> {
        let flags = |stage| {
            self.keys
                .iter()
                .filter(|(k, _)| k[0] == stage)
                .flat_map(|(k, _)| k[1..].iter().copied())
                .collect::<BTreeSet<_>>()
        };
        let shared = &flags(1) & &flags(2);
        let mut groups = BTreeMap::new();
        for (key, id) in &self.keys {
            let common = key[1..]
                .iter()
                .copied()
                .filter(|n| shared.contains(n))
                .collect::<Vec<_>>();
            groups
                .entry(common)
                .or_insert_with(<[BTreeSet<_>; 2]>::default)[usize::from(key[0] - 1)]
            .insert(self.binaries[*id as usize]);
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_keys() {
        assert_eq!(crc(b"shaderbinary000000"), 0x287ad6b4);
        assert_eq!(crc(b"filenamespreload"), 0xb8ca1e98);
        assert_eq!(crc(b"macro"), 0xae8fc643);
        assert!(Family::read(BTreeMap::new(), &mut Pack::new(), &BTreeMap::new()).is_err());
        assert!(files(&[0; 8]).is_err());
    }
}

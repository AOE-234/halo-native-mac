//! Both formats have independent compressed blocks. Bound each inflate by the
//! directory and reject an inconsistent total before examining any bytecode.
use hn_shaders::Res;
use std::{
    ffi::{c_uint, c_ulong},
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
#[link(name = "z")]
unsafe extern "C" {
    fn uncompress2(out: *mut u8, size: *mut c_ulong, input: *const u8, len: *mut c_ulong) -> i32;
}
pub(crate) fn inflate(src: &[u8], max: usize, padded: bool) -> Res<Vec<u8>> {
    if max > 128 << 20 {
        return Err("oversize block".into());
    }
    let (mut len, mut used) = (max as c_ulong, src.len() as c_ulong);
    let mut v = vec![0; max];
    // SAFETY: zlib has both slice lengths and no overlapping storage.
    let err = unsafe { uncompress2(v.as_mut_ptr(), &mut len, src.as_ptr(), &mut used) };
    if err != 0 || (!padded && used != src.len() as c_ulong) {
        return Err(format!("bad zlib block ({err}, {used}/{})", src.len()));
    }
    v.truncate(len as usize);
    Ok(v)
}
fn take<'a>(d: &mut &'a [u8], n: usize) -> Res<&'a [u8]> {
    let (head, rest) = d.split_at_checked(n).ok_or("truncated record")?;
    *d = rest;
    Ok(head)
}
fn word(d: &mut &[u8]) -> Res<usize> {
    Ok(u32::from_le_bytes(take(d, 4)?.try_into().unwrap()) as usize)
}
pub fn sdc(data: &[u8], mut add: impl FnMut(u32, &[u8]) -> Res<()>) -> Res<usize> {
    if data.is_empty() {
        return Ok(0);
    }
    let mut d = data;
    let (blocks, count, compressed, _version) =
        (word(&mut d)?, word(&mut d)?, word(&mut d)?, word(&mut d)?);
    if blocks * 8 + count * 12 + compressed > d.len() {
        return Err("SDC directory size".into());
    }
    let mut directory = {
        let len = d.len() - compressed;
        take(&mut d, len)?
    };
    let mut seen = 0;
    for _ in 0..blocks {
        let (size, n) = (word(&mut directory)?, word(&mut directory)?);
        let mut entries = Vec::new();
        let mut bytes = 0;
        for _ in 0..n {
            let (key, len, extra) = (
                word(&mut directory)?,
                word(&mut directory)?,
                word(&mut directory)?,
            );
            // Two colliding keys in zfill carry the original names.
            take(&mut directory, extra)?;
            bytes += len;
            entries.push((key, len));
        }
        let plain = inflate(take(&mut d, size)?, bytes, false)?;
        if plain.len() != bytes {
            return Err("SDC block size".into());
        }
        let mut items = plain.as_slice();
        for (key, len) in entries {
            let blob = take(&mut items, len)?;
            add(key as u32, blob)?;
            seen += 1;
        }
    }
    if !directory.is_empty() || !d.is_empty() || seen != count {
        return Err("SDC count".into());
    }
    Ok(count)
}
pub fn pack(path: &Path, mut block: impl FnMut(&[u8]) -> Res<()>) -> Res<u64> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut header = [0; 8];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    let count = word(&mut &header[..])?;
    if !(1..=1_000_000).contains(&count) {
        return Err("pack block count".into());
    }
    let mut buf = vec![0; count * 8];
    file.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let mut offsets: Vec<_> = buf
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u64::from_le_bytes(*b))
        .collect();
    offsets.push(file.metadata().map_err(|e| e.to_string())?.len());
    if offsets[0] < (8 + count * 8) as u64 {
        return Err("pack directory overlap".into());
    }
    file.seek(SeekFrom::Start(offsets[0]))
        .map_err(|e| e.to_string())?;
    let mut total = 0;
    let mut compressed = false;
    for (i, pair) in offsets.windows(2).enumerate() {
        let size = pair[1]
            .checked_sub(pair[0])
            .filter(|v| (1..=65536).contains(v))
            .ok_or("pack block size")?;
        buf.resize(size as usize, 0);
        file.read_exact(&mut buf).map_err(|e| e.to_string())?;
        if i == 0 {
            compressed = buf[0] == 0x78;
        }
        let plain;
        let chunk = if compressed {
            plain = inflate(&buf, 32768, true)?;
            &plain
        } else {
            &buf
        };
        if chunk.len() > 32768 || (i + 1 < count && chunk.len() != 32768) {
            return Err("bad unpacked length".into());
        }
        block(chunk)?;
        total += chunk.len() as u64;
    }
    Ok(total)
}
/// The names, offsets and sizes of cache.pck are separate arrays.
pub fn sources(cache: &[u8], csv: &str, mut add: impl FnMut(&str, &[u8]) -> Res<()>) -> Res<usize> {
    let mut dir = cache.get(295..).ok_or("cache header")?;
    let mut names = vec![];
    while dir.get(4) == Some(&b'<') {
        let n = word(&mut dir)?;
        let name = std::str::from_utf8(take(&mut dir, n)?).map_err(|e| e.to_string())?;
        names.push(name);
    }
    take(&mut dir, 1)?;
    let offsets = take(&mut dir, names.len() * 8)?;
    take(&mut dir, 1)?;
    let expected: std::collections::HashMap<_, _> = csv
        .lines()
        .filter_map(|l| l.strip_prefix("- ")?.rsplit_once(','))
        .collect();
    if expected.len() != names.len() {
        return Err(format!("{} names, {} listed", names.len(), expected.len()));
    }
    let mut n = 0;
    for (name, raw) in names.into_iter().zip(offsets.as_chunks::<8>().0.iter()) {
        let start = 217usize
            .checked_add(u64::from_le_bytes(*raw) as usize)
            .ok_or("offset")?;
        let size = word(&mut dir)?;
        if expected.get(name).and_then(|s| s.parse::<usize>().ok()) != Some(size) {
            return Err(format!("cache size {name}"));
        }
        let src = cache
            .get(start..)
            .and_then(|d| d.get(..size))
            .ok_or("cache range")?;
        if name.contains("\\prebuild\\shaders\\") {
            add(name, src)?;
            n += 1;
        }
    }
    Ok(n)
}
#[test]
fn invalid_directory() {
    for b in [vec![1; 4], vec![255; 16], vec![0; 17]] {
        assert!(sdc(&b, |_, _| Ok(())).is_err());
    }
}

// Each cache has a define dictionary, a permutation index and a parallel
// lookup keyed by CRC32 of the stage byte and one-based define numbers.
// Keep the original byte strings too: a hash alone is ambiguous in zfill.
use hn_abi::pipeline::ShaderId;
use std::collections::BTreeMap;
#[derive(Default)]
pub struct Permutations {
    dict: Vec<u8>,
    index: Vec<u8>,
    references: BTreeMap<u32, u32>,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Family {
    pub defines: Vec<String>,
    pub choices: BTreeMap<String, ShaderId>,
}
#[link(name = "z")]
unsafe extern "C" {
    fn crc32(crc: c_ulong, buf: *const u8, len: c_uint) -> c_ulong;
}
fn crc(data: &[u8]) -> u32 {
    // zlib takes a length of 32 bits and gives a sum of 32 bits, whatever the size of its numbers.
    data.chunks(1 << 30).fold(0, |sum, part| {
        // SAFETY: the pointer and the length are one slice's.
        unsafe { crc32(sum, part.as_ptr(), part.len() as c_uint) }
    }) as u32
}
impl Permutations {
    pub fn record(&mut self, key: u32, blob: &[u8]) -> Res<()> {
        match key {
            0xae8fc643 => self.dict = blob.to_vec(),
            0xb8ca1e98 => self.index = blob.to_vec(),
            _ if blob.len() == 4 => {
                let id = u32::from_le_bytes(blob.try_into().unwrap());
                if self.references.insert(key, id).is_some() {
                    return Err("repeated cache lookup key".into());
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn resolve(&self, keys: &BTreeMap<u32, ShaderId>) -> Res<Family> {
        let mut dict = &self.dict[..];
        let mut defines = Vec::new();
        for _ in 0..word(&mut dict)? {
            let n = word(&mut dict)?;
            defines.push(
                std::str::from_utf8(take(&mut dict, n)?)
                    .map_err(|e| e.to_string())?
                    .to_owned(),
            );
        }
        let mut entries = &self.index[..];
        let mut choices = BTreeMap::new();
        let count = word(&mut entries)?;
        for _ in 0..count {
            let len = word(&mut entries)?;
            let key = take(&mut entries, len)?;
            let index = word(&mut entries)?;
            if self.references.get(&crc(key)).copied() != Some(index as u32) {
                return Err(format!("shader permutation index {index} disagrees"));
            }
            let id = *keys
                .get(&crc(format!("shaderbinary{index:06}").as_bytes()))
                .ok_or_else(|| format!("no shader binary {index}"))?;
            let text = key.iter().map(|v| format!("{v:02x}")).collect::<String>();
            if choices.insert(text, id).is_some() {
                return Err("repeated permutation".into());
            }
        }
        if !entries.is_empty()
            || !dict.is_empty()
            || self.references.len() != count + 1
            || self.references.get(&0x529909c8).copied() != Some(keys.len() as u32)
        {
            return Err(format!(
                "permutations {count} lookups {} binaries {} declared {:?} trailing {}/{}",
                self.references.len(),
                keys.len(),
                self.references.get(&0x529909c8),
                dict.len(),
                entries.len()
            ));
        }
        Ok(Family { defines, choices })
    }
}

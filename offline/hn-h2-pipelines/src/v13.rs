//! Checked v13 heap reader shared by map inventory and live draw packaging.
use crate::cache;
use hn_shaders::Res;
pub(crate) fn slice(b: &[u8], at: usize, n: usize) -> Res<&[u8]> {
    b.get(at..)
        .and_then(|v| v.get(..n))
        .ok_or_else(|| format!("range {at:#x}+{n:#x} outside {:#x}", b.len()))
}
pub(crate) fn word(b: &[u8], at: usize) -> Res<usize> {
    Ok(u32::from_le_bytes(slice(b, at, 4)?.try_into().unwrap()) as usize)
}
/// The file from byte `start` on, unpacked.
fn unpack(file: &[u8], start: usize) -> Res<Vec<u8>> {
    let size = word(file, 8)?;
    let chunk = word(file, 0x308)?;
    let dir = word(file, 0x310)?;
    let count = word(file, 0x314)?;
    if chunk != 262144
        || start < 0x380
        || start >= size
        || size > 512 << 20
        || (size - 0x380).div_ceil(chunk) != count
    {
        return Err("invalid v13 compression directory".into());
    }
    let mut out = Vec::with_capacity(size - start);
    for i in (start - 0x380) / chunk..count {
        let record = dir + 8 * i;
        let len = word(file, record)? as i32;
        let bytes = slice(file, word(file, record + 4)?, len.unsigned_abs() as usize)?;
        let pos = 0x380 + i * chunk;
        let plain = if len < 0 {
            bytes.to_vec()
        } else {
            cache::inflate(bytes, chunk, false)?
        };
        if plain.len() != chunk.min(size - pos) {
            return Err("short tag block".into());
        }
        out.extend_from_slice(&plain[start.saturating_sub(pos)..]);
    }
    if out.len() != size - start {
        return Err("short tag file".into());
    }
    Ok(out)
}
pub(crate) fn tags(file: &[u8]) -> Res<Vec<u8>> {
    if slice(file, 0, 8)? != b"daeh\r\0\0\0" || slice(file, 0x37c, 4)? != b"toof" {
        return Err("unknown map".into());
    }
    let out = unpack(file, word(file, 16)?)?;
    if slice(&out, 28, 4)? != b"sgat" {
        return Err("invalid tag index".into());
    }
    Ok(out)
}
/// Every tag's path, by its place in the index.
#[allow(dead_code)] // The boot example shares this file and needs no names.
pub(crate) fn names(file: &[u8]) -> Res<Vec<String>> {
    let [count, text, index] = [word(file, 0x20)?, word(file, 0x24)?, word(file, 0x2c)?];
    let first = text.min(index);
    let b = unpack(file, first)?;
    (0..count)
        .map(|i| {
            let at = word(&b, index - first + 4 * i)?;
            if at == 0xffff_ffff {
                return Ok(String::new()); // An empty place in the index.
            }
            let name = b
                .get(text - first + at..)
                .and_then(|s| s.split(|&c| c == 0).next());
            Ok(String::from_utf8_lossy(name.ok_or("tag name")?).into_owned())
        })
        .collect()
}

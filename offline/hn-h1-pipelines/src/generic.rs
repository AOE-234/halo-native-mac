//! Classic transparent generic effects. See tools/games-prep/compile_routes.py.
use super::*;
type Key = [u8; 232];
type Variants = BTreeMap<Key, ShaderId>;
pub fn fx(b: &[u8], pack: &mut Pack, ids: &mut BTreeSet<ShaderId>) -> Result<Variants> {
    let mut r = Reader::new(b);
    if r.raw(4)? != b"SH02" {
        return Err("wrong fx.bin version".into());
    }
    let mut n = 0;
    for _ in 0..141 {
        let mut row = r.bytes()?;
        while let Some(p) = row.windows(4).position(|w| w == b"DXBC") {
            let len = word(row, p + 24)?;
            let code = row.get(p..p + len).ok_or("effect overrun")?;
            ids.insert(add(pack, code)?);
            n += 1;
            row = &row[p + len..];
        }
    }
    let _source = r.bytes()?;
    let mut keys = Variants::new();
    while r.end().is_err() {
        let size = r.u32()? as usize;
        let key: Key = r.bytes()?.try_into()?;
        if keys.insert(key, add(pack, r.raw(size)?)?).is_some() {
            return Err("duplicate generic key".into());
        }
    }
    if n + keys.len() != 368 || keys.len() != 84 {
        return Err(format!("{n} effects + {} variants", keys.len()).into());
    }
    Ok(keys)
}
fn word(b: &[u8], i: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(b.get(i..i + 4).ok_or("truncated map field")?.try_into()?) as usize)
}
fn key(tag: &[u8], stages: &[u8]) -> Key {
    let mut k = [0; 232];
    let count = stages.len() / 112;
    k[3] = u8::from(tag[42] != 0 || tag[43] != 0);
    k[4] = (count.max(1) + 1) as u8;
    k[5..8].copy_from_slice(&[tag[44], tag[46], tag[48]]);
    if count == 0 {
        for (i, v) in [(10, 5), (12, 1), (18, 1), (24, 5), (26, 1), (32, 1)] {
            k[i] = v;
        }
    }
    for (i, s) in stages.as_chunks::<112>().0.iter().enumerate() {
        let q = 8 + i * 28;
        k[q] = s[0] & 1;
        k[q + 1] = (s[0] >> 1) & 1;
        for j in 0..26 {
            k[q + 2 + j] = s[60 + 2 * j];
        }
    }
    let end = k[4] as usize * 28;
    let (lo, hi) = match k[6] {
        0 => (19, 9),
        1 => (20, 10),
        2 => (10, 20),
        _ => (0, 0),
    };
    if matches!(k[5], 1 | 2 | 5) {
        k[end - 14] = if k[5] == 2 { 2 } else { 1 };
        k[end - 12] = lo;
        k[end - 11] = 1;
    }
    if (1..=7).contains(&k[5]) {
        k[end - 18] = 11;
        k[end - 16] = lo;
        k[end - 6] = 1;
    }
    if matches!(k[5], 0 | 7) {
        k[end + 6] = 1;
        k[end - 2] = hi;
        k[end - 4] = 11;
    }
    k
}
fn keys(m: &[u8]) -> Result<BTreeSet<(Key, [u8; 50])>> {
    let start = word(m, 16)?;
    let base = word(m, start)?.checked_sub(40).ok_or("map base")?;
    let count = word(m, start + 12)?;
    let at = |a: usize, len: usize| {
        let p = start + a.checked_sub(base).ok_or("tag address")?;
        m.get(p..p + len).ok_or("tag past end")
    };
    let mut found = BTreeSet::new();
    for row in at(base + 40, count * 32)?.as_chunks::<32>().0 {
        if &row[..4] != b"rtos" {
            continue;
        }
        let tag = at(word(row, 20)?, 108)?;
        let n = word(tag, 96)?;
        if n > 7 {
            return Err("invalid stage count".into());
        }
        found.insert((
            key(
                tag,
                if n == 0 {
                    &[]
                } else {
                    at(word(tag, 100)?, 112 * n)?
                },
            ),
            tag[..50].try_into()?,
        ));
    }
    Ok(found)
}
/// What a map's pieces hand to their shaders: the class of the shader, the kind of the vertices (0 for the level, 4 for
/// models, whose vertices follow bones), and whether a second stream with the light map comes along.
pub type Piece = ([u8; 4], u32, bool);
/// Every kind of piece in a map, and how many there are of it.
pub fn pieces(m: &[u8]) -> Result<BTreeMap<Piece, usize>> {
    let start = word(m, 16)?;
    let base = word(m, start)?.checked_sub(40).ok_or("map base")?;
    // An empty list has no address.
    let tag = |a: usize, len: usize| -> Result<&[u8]> {
        if len == 0 {
            return Ok(&[]);
        }
        let p = start + a.checked_sub(base).ok_or("tag address")?;
        Ok(m.get(p..p + len).ok_or("tag past end")?)
    };
    let rows = tag(base + 40, word(m, start + 12)? * 32)?
        .as_chunks::<32>()
        .0;
    let class = |id: usize| -> Result<[u8; 4]> {
        let row = rows
            .iter()
            .find(|r| word(&r[..], 12).is_ok_and(|n| n == id));
        let [a, b, c, d, ..] = *row.ok_or("a piece with an unknown shader")?;
        Ok([d, c, b, a])
    };
    let mut found = BTreeMap::new();
    let mut add = |piece| *found.entry(piece).or_default() += 1;
    let mut models = 0;
    for row in rows {
        let data = word(row, 20)?;
        match &row[..4] {
            b"2dom" => {
                let t = tag(data, 232)?;
                let (shaders, regions) = (word(t, 220)?, word(t, 208)?);
                let shaders = tag(word(t, 224)?, 32 * shaders)?.as_chunks::<32>().0;
                for region in tag(word(t, 212)?, 48 * regions)?.as_chunks::<48>().0 {
                    let parts = tag(word(region, 40)?, 132 * word(region, 36)?)?;
                    for part in parts.as_chunks::<132>().0 {
                        let n = usize::from(u16::from_le_bytes([part[4], part[5]]));
                        let shader = shaders.get(n).ok_or("a part with no shader")?;
                        add((class(word(shader, 12)?)?, word(part, 84)? as u32, false));
                        models += 1;
                    }
                }
            }
            b"rncs" => {
                let t = tag(data, 1452)?;
                for section in tag(word(t, 1448)?, 32 * word(t, 1444)?)?
                    .as_chunks::<32>()
                    .0
                {
                    let (from, size, address) =
                        (word(section, 0)?, word(section, 4)?, word(section, 8)?);
                    let own = m.get(from..from + size).ok_or("a section past the end")?;
                    let at = |a: usize, len: usize| -> Result<&[u8]> {
                        if len == 0 {
                            return Ok(&[]);
                        }
                        let p = a.checked_sub(address).ok_or("section address")?;
                        Ok(own.get(p..p + len).ok_or("past the section")?)
                    };
                    let bsp = at(word(own, 0)?, 268)?;
                    let lights = at(word(bsp, 264)?, 32 * word(bsp, 260)?)?;
                    for light in lights.as_chunks::<32>().0 {
                        let materials = at(word(light, 24)?, 256 * word(light, 20)?)?;
                        for material in materials.as_chunks::<256>().0 {
                            let kind = word(material, 176)? as u32 & 0xffff;
                            add((class(word(material, 12)?)?, kind, word(material, 200)? != 0));
                        }
                    }
                }
            }
            // The first Halo's own form of a model. The Mac's maps have none.
            b"edom" => return Err("a model of the old form".into()),
            _ => {}
        }
    }
    if models == 0 {
        return Err("no models".into());
    }
    Ok(found)
}
#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq, serde::Serialize)]
pub struct Surface {
    pub pixel: ShaderId,
    pub selector: usize,
    pub blend: usize,
    pub cull: u32,
}
pub type Surfaces = BTreeMap<String, BTreeSet<Surface>>;
pub fn maps(
    root: &Path,
    variants: &Variants,
    surfaces: &mut Surfaces,
) -> Result<BTreeMap<String, BTreeSet<ShaderId>>> {
    let mut result = BTreeMap::new();
    let mut needed = BTreeSet::new();
    for entry in fs::read_dir(root)? {
        let p = entry?.path();
        if p.extension().is_none_or(|s| s != "map") {
            continue;
        }
        let data = fs::read(&p)?;
        if !data.starts_with(b"daeh") {
            continue;
        }
        let mut ids = BTreeSet::new();
        for (k, t) in keys(&data)? {
            ids.insert(
                *variants
                    .get(&k)
                    .ok_or_else(|| format!("missing variant in {}", p.display()))?,
            );
            // b4fac8 handles generic tags (type 5). The shader key alone
            // loses the coordinate mode and the two-sided flag.
            let mode = u16::from_le_bytes([t[42], t[43]]) as usize;
            let selector = if t[0] & 4 != 0 {
                5
            } else if mode == 0 && t[41] & 8 == 0 {
                0
            } else {
                mode + 1
            };
            if t[36] != 5 || t[37] != 0 || mode > 3 || t[45] != 0 || t[44] >= 8 {
                return Err(format!("unrecognized generic tag {:?}", t).into());
            }
            surfaces
                .entry(p.file_name().ok_or("map")?.to_string_lossy().into_owned())
                .or_default()
                .insert(Surface {
                    pixel: variants[&k],
                    selector,
                    blend: t[44] as usize,
                    cull: if t[41] & 4 != 0 { 1 } else { 3 },
                });
            needed.insert(k);
        }
        result.insert(
            p.file_name()
                .ok_or("map name")?
                .to_string_lossy()
                .into_owned(),
            ids,
        );
    }
    if result.len() != 30 || needed.len() != 67 {
        return Err(format!("{} maps, {} keys", result.len(), needed.len()).into());
    }
    println!("{} keys used of {} shipped", needed.len(), variants.len());
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stages() {
        let t = [0; 108];
        let k = key(&t, &[]);
        assert_eq!((k[4], k[10], k[54]), (2, 5, 9));
        assert_eq!(key(&t, &[0; 112 * 7])[230], 1);
    }
    #[test]
    fn truncated() {
        assert!(keys(b"daeh").is_err());
        assert!(fx(b"SH02", &mut Pack::new(), &mut BTreeSet::new()).is_err());
    }
}

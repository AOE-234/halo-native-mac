//! Metal failed to save one database with all 9,152 entries (MDB_MAP_FULL).
//! Derive smaller packages from the sealed master in the same order on both
//! sides. Each stamp covers exactly its own entries and referenced libraries.
use hn_metal::{
    archive::Confirmed,
    stamp::{Stamp, os_build},
};
use hn_shaders::package::{Package, Recipe};
use std::{collections::BTreeMap, fs, path::Path};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const APP: &str = "h1-ce";
pub const COUNT: usize = 9152;
const CHUNK: usize = 1144;

fn split(master: &Package, size: usize) -> Result<Vec<Package>> {
    let mut parts = vec![];
    for chunk in master.entries.chunks(size) {
        let mut functions = vec![];
        let mut indices = BTreeMap::new();
        let mut remap = |i: &mut u32| {
            *i = *indices.entry(*i).or_insert_with(|| {
                functions.push(master.functions[*i as usize].clone());
                (functions.len() - 1) as u32
            });
        };
        let mut entries = chunk.to_vec();
        for entry in &mut entries {
            match &mut entry.recipe {
                Recipe::Compute { function } => remap(function),
                Recipe::Render {
                    vertex, fragment, ..
                } => {
                    remap(vertex);
                    if let Some(pixel) = fragment {
                        remap(pixel);
                    }
                }
            }
        }
        parts.push(Package::new(functions, entries)?);
    }
    Ok(parts)
}

pub fn master(dir: &Path) -> Result<Package> {
    let package = Package::read(&fs::read(dir.join("ce.package"))?)?;
    if (
        package.names(),
        package.entries.len(),
        package.functions.len(),
    ) != (COUNT, COUNT, 8787)
    {
        return Err("unexpected CE package inventory".into());
    }
    Ok(package)
}
pub fn parts(master: &Package) -> Result<Vec<Package>> {
    split(master, CHUNK)
}

pub fn verify(dir: &Path, master: &Package) -> Result<Vec<(Confirmed, Package)>> {
    let os = os_build()?;
    parts(master)?
        .into_iter()
        .enumerate()
        .map(|(i, package)| {
            let path = dir.join(format!("part-{i}"));
            if Stamp::read(&path)?.pipelines != package.entries.len() {
                return Err("incomplete CE part".into());
            }
            Ok((Confirmed::new(&path, &package, &os, APP)?, package))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "needs HN_CE_FULL_ARCHIVE, the archive made by H1.zsh"]
    fn every_index_resolves_to_the_original_function() -> Result<()> {
        let dir = std::env::var_os("HN_CE_FULL_ARCHIVE").ok_or("HN_CE_FULL_ARCHIVE is not set")?;
        let master = master(Path::new(&dir))?;
        let packages = parts(&master)?;
        let mut source = master.entries.iter();
        assert_eq!(packages.len(), 8);
        for part in &packages {
            assert_eq!(part.entries.len(), CHUNK);
            for row in &part.entries {
                let original = source.next().ok_or("extra entry")?;
                assert_eq!(row.desc, original.desc);
                assert_eq!(row.names, original.names);
                let mut recipe = row.recipe.clone();
                let Recipe::Render {
                    vertex, fragment, ..
                } = &mut recipe
                else {
                    return Err("unexpected compute".into());
                };
                let Recipe::Render {
                    vertex: v,
                    fragment: p,
                    ..
                } = &original.recipe
                else {
                    return Err("unexpected compute".into());
                };
                assert_eq!(
                    part.functions[*vertex as usize],
                    master.functions[*v as usize]
                );
                *vertex = *v;
                if let (Some(index), Some(original)) = (fragment, p) {
                    assert_eq!(
                        part.functions[*index as usize],
                        master.functions[*original as usize]
                    );
                    *index = *original;
                }
                assert_eq!(recipe, original.recipe);
            }
        }
        assert!(source.next().is_none());
        Ok(())
    }
}

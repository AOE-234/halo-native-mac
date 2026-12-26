//! An engine's own reading of every rule and layout file it comes with. Lines and order are those of Halo Couch's
//! catalogue (`HALO/work/catalog/*.tsv`), so that the two can be compared.
use crate::{Engine, EngineRules, Folders, checksum::hex, options::VARIANT};
use hn_abi::{HostError, HostResult};
use std::fs;

const FOLDERS: [&str; 5] = [
    "game_variants",
    "hopper_game_variants",
    "spops_variants",
    "map_variants",
    "hopper_map_variants",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogueRow {
    /// Folder and file, relative to the engine's folder.
    pub file: String,
    /// The kind of rules, or the map of a layout.
    pub kind: i32,
    pub title: String,
    pub description: String,
    /// The start of the engine's own part of the start options. For a rule file, bytes 4 to 11 are an address in the
    /// engine.
    pub start: [u8; 48],
}

impl CatalogueRow {
    pub fn line(&self) -> String {
        let Self {
            file,
            kind,
            title,
            description,
            start,
        } = self;
        format!("{file}\t{kind}\t{title}\t{description}\t{}", hex(start))
    }

    pub fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let mut next = || fields.next();
        let (file, kind, title, description, bytes) = (next()?, next()?, next()?, next()?, next()?);
        let mut start = [0; 48];
        if next().is_some() || bytes.len() != 96 || !bytes.is_ascii() {
            return None;
        }
        for (byte, two) in start.iter_mut().zip(bytes.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()?;
        }
        Some(Self {
            file: file.into(),
            kind: kind.parse().ok()?,
            title: title.into(),
            description: description.into(),
            start,
        })
    }
}

/// Reads every file through the engine's `CreateDataAccess`. Also gives the files the engine refuses. Call it on a game
/// thread that holds the turn, for instance with [`on_game_thread`](crate::on_game_thread).
pub fn catalogue(
    engine: Engine<'_>,
    rules: &EngineRules,
    folders: &Folders,
) -> HostResult<(Vec<CatalogueRow>, Vec<String>)> {
    let access = engine.data_access()?;
    let (mut rows, mut refused) = (Vec::new(), Vec::new());
    for folder in FOLDERS {
        let layouts = folder.contains("map_variants");
        let path = folders.game().join(rules.folder).join(folder);
        if !path.is_dir() {
            continue;
        }
        let failed = |e| HostError(format!("{}: {e}", path.display()));
        let mut names = Vec::new();
        for entry in fs::read_dir(&path).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let ending = if layouts { ".mvar" } else { ".bin" };
            if entry.file_type().map_err(failed)?.is_file()
                && name.to_ascii_lowercase().ends_with(ending)
            {
                names.push(name);
            }
        }
        // As Windows lists a folder: by capitals, so `_` comes after the letters.
        names.sort_by_key(|name| name.to_ascii_uppercase());
        for name in names {
            let file = format!("{folder}/{name}");
            let bytes = folders.asset(rules.folder, &file)?;
            let object = access.parse(&bytes, layouts);
            if !object.exists() {
                refused.push(file);
                continue;
            }
            // Words, so that it lies on a line an engine may expect.
            let mut block = vec![[0u64; 8]; crate::BLOCK_SIZE.div_ceil(64)];
            let at = block.as_mut_ptr().cast::<u8>();
            object.write_to(at);
            let mut start = [0; 48];
            // SAFETY: inside the block.
            unsafe { start.as_mut_ptr().copy_from(at.add(VARIANT), 48) };
            let [a, b, c, d, ..] = start;
            rows.push(CatalogueRow {
                kind: match layouts {
                    true => object.map().unwrap_or(-1),
                    false => i32::from_le_bytes([a, b, c, d]),
                },
                title: object.name(),
                description: object.description(),
                file,
                start,
            });
            object.release();
        }
    }
    Ok((rows, refused))
}

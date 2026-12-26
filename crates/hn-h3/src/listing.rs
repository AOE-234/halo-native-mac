//! The engine's own reading of its rule and layout files, and the comparison with today's (`HALO/work/catalog/halo3.tsv`):
//! the first step of gate G2.
use hn_abi::{HostError, HostResult};
use hn_mcc::{CatalogueRow, Engine, Folders, catalogue};

/// Files in this release: 383 with rules and 333 layouts.
pub const FILES: usize = 716;

/// In a rule file's part of the start options, bytes 4 to 11 are the address of the table of its class in the engine:
/// one for each kind. `halo3.tsv` has them as addresses of the run that made it, where the engine was at
/// [`LISTED_AT`]. That is the only place where all eleven are tables of functions.
pub const CLASS_TABLES: [(i32, u32); 11] = [
    (1, 0x769f00),
    (2, 0x769db0),
    (3, 0x769d40),
    (4, 0x769e90),
    (5, 0x7699f0),
    (6, 0x769cd0),
    (7, 0x769c60),
    (8, 0x769bf0),
    (9, 0x769b80),
    (10, 0x769e20),
    (12, 0x769af0),
];
/// Where the engine was when `halo3.tsv` was made.
pub const LISTED_AT: u64 = 0x6fff_fa43_0000;

/// Reads a listing in the form of `halo3.tsv`.
pub fn read(text: &str) -> HostResult<Vec<CatalogueRow>> {
    let rows = text.split_terminator('\n').enumerate();
    rows.map(|(n, line)| {
        CatalogueRow::parse(line).ok_or_else(|| HostError(format!("line {} is no row", n + 1)))
    })
    .collect()
}

/// A row with the class table as an offset, so that rows of different runs can be compared. An error if it is not the
/// table of the row's kind.
fn placed(row: &CatalogueRow, engine_at: u64) -> Result<CatalogueRow, String> {
    let mut row = row.clone();
    if !row.file.ends_with(".bin") {
        return Ok(row);
    }
    let address = u64::from_le_bytes(std::array::from_fn(|i| row.start[4 + i]));
    let place = address.wrapping_sub(engine_at);
    let known = CLASS_TABLES.iter().find(|(kind, _)| *kind == row.kind);
    if known.is_none_or(|&(_, rva)| u64::from(rva) != place) {
        return Err(format!(
            "{}: kind {} with a table at engine offset {place:#x}",
            row.file, row.kind
        ));
    }
    row.start[4..12].copy_from_slice(&place.to_le_bytes());
    Ok(row)
}

/// Every difference, in words; empty if the two agree. Each listing says where its engine was.
pub fn differences(ours: (&[CatalogueRow], u64), theirs: (&[CatalogueRow], u64)) -> Vec<String> {
    let mut found = Vec::new();
    for (name, rows) in [("ours", ours.0), ("theirs", theirs.0)] {
        if rows.len() != FILES {
            found.push(format!("{name} has {} rows instead of {FILES}", rows.len()));
        }
    }
    for (a, b) in ours.0.iter().zip(theirs.0) {
        match (placed(a, ours.1), placed(b, theirs.1)) {
            (Ok(a), Ok(b)) if a == b => {}
            (Ok(a), Ok(b)) => found.push(format!("ours   {}\ntheirs {}", a.line(), b.line())),
            (a, b) => found.extend(
                [("ours", a), ("theirs", b)]
                    .into_iter()
                    .filter_map(|(name, row)| Some(format!("{name}: {}", row.err()?))),
            ),
        }
    }
    found
}

/// G2's first step: all files through the running engine, against `halo3.tsv`. Gives the number of equal rows. Call it
/// on a game thread that holds the turn, for instance with [`hn_mcc::on_game_thread`].
pub fn check(engine: Engine<'_>, folders: &Folders, listing: &str) -> HostResult<usize> {
    let (rows, refused) = catalogue(engine, &crate::RULES, folders)?;
    let mut found = differences((&rows, engine.base()), (&read(listing)?, LISTED_AT));
    found.extend(refused.iter().map(|file| format!("refused: {file}")));
    match found.first() {
        None => Ok(rows.len()),
        Some(first) => Err(HostError(format!(
            "{} differences, the first: {first}",
            found.len()
        ))),
    }
}

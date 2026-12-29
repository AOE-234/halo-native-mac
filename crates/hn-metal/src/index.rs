//! Where each pipeline of a game is: a sorted table, so that a match looks at the few it needs and not at all of them.
//!
//! `hn-app index` writes it when the app is packed, one file for each game. It is mapped and not read. It names the sums of
//! the packages that it was made from, and a table that does not fit them is never used: then it is made anew in memory
//! ([`Index::of`]), which takes as long as opening a game took before there was one.
//!
//! All numbers are little-endian. After the magic and the sum of the rest:
//! * a number for the [rules] that names are made by: with other ones the names are others, so the table is not used;
//! * five counts: packages, pixel shaders, pipelines, marks, functions;
//! * for each package its sum, how many functions the ones before it have, and its number of pipelines;
//! * for each pixel shader its number and the targets it writes, sorted;
//! * for each different pipeline its [name](mark_of), its place in the package, the package, and whether its pixel shader has
//!   a depth of its own, sorted by name;
//! * for each listed pipeline its [`mark`](crate::archive::mark) and which one of those it is, sorted by mark;
//! * for each function its place in its package.
use crate::{
    Res,
    archive::{READERS, fnv, mark_of, pixel_shader, plain, writes_depth},
    sealed::{Bytes, Sealed},
    seen::Seen,
    side_by_side,
};
use hn_abi::pipeline::{PipelineDesc, ShaderId};
use hn_shaders::{
    bytes::Writer,
    package::{self, Entry, Recipe, seal, unseal},
};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    path::Path,
};

/// Its name in a game's folder of pipelines. An app from before it does not look for it.
pub const FILE: &str = "pipelines.index";
const MAGIC: [u8; 8] = *b"HNINDEX1";
const COUNTS: usize = 40 + 8;
const HEAD: usize = COUNTS + 5 * 4;
/// The size of a line of each table.
const PART: usize = 32 + 4 + 4;
const WRITTEN: usize = 16 + 4;
const SLOT: usize = 8 + 4 + 2 + 2;
const MARK: usize = 8 + 4;
const FUNCTION: usize = 4;

/// Two programs that make the same names have the same number here. It is made from the code that says what counts for a
/// name, so nobody has to remember to change it.
fn rules() -> u64 {
    let code = [
        include_str!("archive.rs"),
        include_str!("index.rs"),
        include_str!("../../hn-shaders/src/state.rs"),
        include_str!("../../hn-abi/src/pipeline.rs"),
    ];
    fnv(&code)
}

pub struct Index {
    file: Bytes,
    parts: Range<usize>,
    written: Range<usize>,
    slots: Range<usize>,
    marks: Range<usize>,
    functions: Range<usize>,
}

/// Where one pipeline is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    pub part: usize,
    pub place: u32,
    pub own_depth: bool,
}

fn u32_in(line: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([line[at], line[at + 1], line[at + 2], line[at + 3]])
}
fn u64_in(line: &[u8], at: usize) -> u64 {
    u64::from(u32_in(line, at)) | u64::from(u32_in(line, at + 4)) << 32
}

impl Index {
    /// The one that lies in this file, if every byte of it is as it was written.
    pub fn open(path: &Path, seen: &Seen) -> Res<Self> {
        let named = |e: String| format!("{}: {e}", path.display());
        let before = Seen::before(path);
        let file = Bytes::map(path)?;
        let known = seen
            .sum(path)
            .filter(|sum| file.len() >= HEAD && file[..8] == MAGIC && file[8..40] == sum.0);
        if known.is_none() {
            let (sum, _) = unseal(MAGIC, &file).map_err(named)?;
            seen.note(path, before, sum);
        }
        Self::over(file).map_err(named)
    }
    /// Makes it from the packages, all of which are gone through for that.
    pub fn of(packages: &[&Sealed]) -> Res<Self> {
        Self::over(Bytes::Own(make(packages)?))
    }

    fn over(file: Bytes) -> Res<Self> {
        if file.len() < HEAD {
            return Err("the table of pipelines ends too early".into());
        }
        if u64_in(&file, 40) != rules() {
            return Err("the table of pipelines was made by another version".into());
        }
        let mut at = HEAD;
        let mut next = |n: usize, line: usize| {
            let from = at;
            at += u32_in(&file, COUNTS + n * 4) as usize * line;
            from..at
        };
        let (parts, written) = (next(0, PART), next(1, WRITTEN));
        let (slots, marks) = (next(2, SLOT), next(3, MARK));
        let functions = next(4, FUNCTION);
        if functions.end != file.len() {
            return Err("the table of pipelines has another length than it says".into());
        }
        Ok(Self {
            file,
            parts,
            written,
            slots,
            marks,
            functions,
        })
    }
    pub fn bytes(&self) -> &[u8] {
        &self.file
    }

    fn lines<const N: usize>(&self, table: &Range<usize>) -> &[[u8; N]] {
        self.file[table.clone()].as_chunks::<N>().0
    }

    /// Whether it was made from these packages, in this order.
    pub fn fits<'a>(&self, packages: impl Iterator<Item = &'a Sealed>) -> bool {
        let sums = self.lines::<PART>(&self.parts).iter().map(|l| &l[..32]);
        sums.eq(packages.map(|p| &p.digest.0[..]))
    }
    /// How many pipelines are different, for the picture and for Metal.
    pub fn len(&self) -> usize {
        self.slots.len() / SLOT
    }
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
    /// How many are listed, in all packages together.
    pub fn listed(&self) -> usize {
        self.marks.len() / MARK
    }

    /// The targets that a pixel shader writes, one bit each. All, if no package has it.
    fn written(&self, shader: &ShaderId) -> u32 {
        let all = self.lines::<WRITTEN>(&self.written);
        let found = all.binary_search_by(|l| l[..16].cmp(&shader.0));
        found.map_or(u32::MAX, |n| u32_in(&all[n], 16))
    }
    /// What a [`canonical`](hn_shaders::state::canonical) description is looked up by: [`plain`].
    pub(crate) fn key(&self, desc: PipelineDesc) -> PipelineDesc {
        plain(desc, |ps| self.written(ps))
    }
    /// The one with exactly this key. The table has only short names, so the description decides, which `listed` reads.
    pub(crate) fn find_key(
        &self,
        key: &PipelineDesc,
        listed: impl Fn(usize) -> Res<Entry>,
    ) -> Option<usize> {
        let n = self.find(key)?;
        let entry = listed(n).ok()?;
        (self.key(entry.desc) == *key).then_some(n)
    }
    /// Whether every description has the same [`key`](Self::key) here as there.
    pub(crate) fn names_like(&self, other: &Self) -> bool {
        self.file[self.written.clone()] == other.file[other.written.clone()]
    }
    fn find(&self, key: &PipelineDesc) -> Option<usize> {
        let name = mark_of(key);
        let all = self.lines::<SLOT>(&self.slots);
        all.binary_search_by_key(&name, |l| u64_in(l, 0)).ok()
    }
    pub(crate) fn slot(&self, n: usize) -> Slot {
        let line = &self.lines::<SLOT>(&self.slots)[n];
        Slot {
            place: u32_in(line, 8),
            part: usize::from(u16::from_le_bytes([line[12], line[13]])),
            own_depth: line[14] != 0,
        }
    }
    /// The pipelines with this mark: hardly ever more than one.
    pub(crate) fn marked(&self, mark: u64) -> impl Iterator<Item = usize> {
        let all = self.lines::<MARK>(&self.marks);
        let first = all.partition_point(|l| u64_in(l, 0) < mark);
        let same = all[first..]
            .iter()
            .take_while(move |l| u64_in(&l[..], 0) == mark);
        same.map(|l| u32_in(l, 8) as usize)
    }
    fn part(&self, part: usize) -> Option<(usize, usize)> {
        let all = self.lines::<PART>(&self.parts);
        let first = |n: usize| all.get(n).map(|l| u32_in(l, 32) as usize);
        let end = first(part + 1).unwrap_or(self.functions.len() / FUNCTION);
        Some((first(part)?, end))
    }
    pub(crate) fn functions(&self, part: usize) -> usize {
        self.part(part)
            .map_or(0, |(first, end)| end.saturating_sub(first))
    }
    /// The place of a package's function number `n`.
    pub(crate) fn function(&self, part: usize, n: u32) -> Option<u32> {
        let (first, end) = self.part(part)?;
        let n = first.checked_add(n as usize).filter(|n| *n < end)?;
        let line = self.lines::<FUNCTION>(&self.functions).get(n)?;
        Some(u32_in(line, 0))
    }
}

/// A listed pipeline while the table is made.
struct Row {
    key: PipelineDesc,
    name: u64,
    mark: u64,
    part: u16,
    place: u32,
    own_depth: bool,
}
struct Read<'a> {
    functions: Vec<(u32, u32, &'a [u8])>,
    entries: Vec<(u32, PipelineDesc, Option<u32>)>,
}

fn make(packages: &[&Sealed]) -> Res<Vec<u8>> {
    let read = side_by_side(READERS, packages.len(), |n| -> Res<Read> {
        let (mut functions, mut entries, mut most) = (vec![], vec![], 0);
        package::walk(
            &packages[n].file,
            |place, f, library| functions.push((place, f.targets_written, library)),
            |place, e| {
                most = most.max(match e.recipe {
                    Recipe::Compute { function } => function,
                    Recipe::Render {
                        vertex, fragment, ..
                    } => vertex.max(fragment.unwrap_or(0)),
                });
                entries.push((place, pixel_shader(&e), e.desc));
            },
        )?;
        if !entries.is_empty() && most as usize >= functions.len() {
            return Err("a pipeline's shaders are not in its package".into());
        }
        let entries = entries.into_iter().map(|(p, f, d)| (p, d, f)).collect();
        Ok(Read { functions, entries })
    });
    let read = read.into_iter().collect::<Res<Vec<_>>>()?;
    let mut written = BTreeMap::<[u8; 16], u32>::new();
    for part in &read {
        for (_, desc, fragment) in &part.entries {
            if let (PipelineDesc::Render(r), Some(f)) = (desc, fragment)
                && let Some(ps) = r.ps
            {
                // Every copy of a shader says the same; if not, the more careful answer counts.
                *written.entry(ps.0).or_default() |= part.functions[*f as usize].1;
            }
        }
    }
    let targets = |ps: &ShaderId| written.get(&ps.0).copied().unwrap_or(u32::MAX);
    let rows = side_by_side(READERS, read.len(), |part| -> Vec<Row> {
        let mut own = HashMap::new();
        let shaders = &read[part].functions;
        let row = |(place, desc, fragment): &(u32, PipelineDesc, Option<u32>)| {
            let key = plain(desc.clone(), targets);
            Row {
                name: mark_of(&key),
                mark: mark_of(desc),
                key,
                part: part as u16,
                place: *place,
                own_depth: fragment.is_some_and(|f| {
                    *own.entry(f)
                        .or_insert_with(|| writes_depth(shaders[f as usize].2))
                }),
            }
        };
        read[part].entries.iter().map(row).collect()
    });
    let mut rows: Vec<Row> = rows.into_iter().flatten().collect();
    if packages.len() > usize::from(u16::MAX) || u32::try_from(rows.len()).is_err() {
        return Err("more pipelines than the table can count".into());
    }
    // Stable: where the same pipeline is listed more than once, the later one stays the last, and that one counts.
    rows.sort_by_key(|r| r.name);
    let (mut slots, mut marks) = (Writer::default(), Vec::with_capacity(rows.len()));
    let mut different = 0u32;
    for same in rows.chunk_by(|a, b| a.name == b.name) {
        let last = &same[same.len() - 1];
        if same.iter().any(|r| r.key != last.key) {
            return Err(format!("two pipelines have one name: {:?}", last.key));
        }
        slots.u64(last.name);
        slots.u32(last.place);
        slots.raw(&last.part.to_le_bytes());
        slots.raw(&u16::from(last.own_depth).to_le_bytes());
        marks.extend(same.iter().map(|r| (r.mark, different)));
        different += 1;
    }
    marks.sort_unstable();

    let mut w = Writer::default();
    w.u64(rules());
    let functions: usize = read.iter().map(|p| p.functions.len()).sum();
    for n in [
        packages.len(),
        written.len(),
        different as usize,
        marks.len(),
        functions,
    ] {
        w.len(n);
    }
    let mut before = 0;
    for (package, read) in packages.iter().zip(&read) {
        w.raw(&package.digest.0);
        w.len(before);
        w.len(read.entries.len());
        before += read.functions.len();
    }
    for (shader, targets) in &written {
        w.raw(shader);
        w.u32(*targets);
    }
    w.raw(&slots.0);
    for (mark, slot) in marks {
        w.u64(mark);
        w.u32(slot);
    }
    for (place, ..) in read.iter().flat_map(|p| &p.functions) {
        w.u32(*place);
    }
    Ok(seal(MAGIC, &w.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{mark, tests::package};
    use std::fs;

    fn sealed(depths: &[u32]) -> Sealed {
        package(depths).into()
    }

    #[test]
    fn every_listed_pipeline_is_found_in_the_last_package_that_has_it() {
        let parts = [sealed(&[0, 20]), sealed(&[20, 40])];
        let index = Index::of(&parts.each_ref()).unwrap();
        assert_eq!((index.len(), index.listed()), (3, 4));
        for (part, sealed) in parts.iter().enumerate() {
            for e in &sealed.read().unwrap().entries {
                let n = index.find(&index.key(e.desc.clone())).unwrap();
                let slot = index.slot(n);
                assert!(slot.part >= part, "the later one counts");
                let found = package::entry_at(&parts[slot.part].file, slot.place).unwrap();
                assert_eq!(found.desc, e.desc);
                assert!(index.marked(mark(&e.desc)).all(|m| m == n));
                assert!(index.marked(mark(&e.desc)).count() > 0);
            }
        }
        let other = &package(&[45]).entries[0].desc;
        assert_eq!(index.find(&index.key(other.clone())), None);
        assert_eq!(index.marked(mark(other)).count(), 0);
        assert_eq!(index.functions(1), 1);
        assert!(index.function(1, 0).is_some());
        assert_eq!((index.function(1, 1), index.function(2, 0)), (None, None));
        // The same packages in another order, one less, or another one.
        let [a, b] = &parts;
        assert!(index.fits([a, b].into_iter()));
        assert!(!index.fits([b, a].into_iter()));
        assert!(!index.fits([a].into_iter()));
        assert!(!index.fits([a, &sealed(&[55])].into_iter()));
    }

    #[test]
    fn a_table_with_one_wrong_byte_or_a_missing_one_is_refused() {
        let file = std::env::temp_dir().join(format!("hn-index-{}", std::process::id()));
        let good = Index::of(&[&sealed(&[0, 20])]).unwrap().bytes().to_vec();
        let refused = |bytes: &[u8]| {
            // Another file each time: what is mapped must not change below the one who looks.
            let _ = fs::remove_file(&file);
            fs::write(&file, bytes).unwrap();
            Index::open(&file, &Seen::default()).err()
        };
        assert_eq!(refused(&good), None);
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 1;
            assert!(refused(&bad).is_some(), "byte {at}");
            assert!(refused(&good[..at]).is_some(), "cut at {at}");
        }
        // Whole by its sum, but it says that it has more than it has.
        let mut long = good[40..].to_vec();
        long[8 + 8] += 1;
        assert!(refused(&seal(MAGIC, &long)).unwrap().contains("length"));
        let mut older = good[40..].to_vec();
        older[0] ^= 1;
        assert!(refused(&seal(MAGIC, &older)).unwrap().contains("version"));
        fs::remove_file(&file).unwrap();
    }
}

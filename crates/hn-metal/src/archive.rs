//! Takes ready-built pipelines out of an archive. There is no compiler object here and no other way to a pipeline: one
//! that is not in the archive is a stop with exit code 71 that prints its full description.
//!
//! The order is fixed by types. [`Confirmed::new`] compares the stamp and the archive's checksum without touching Metal;
//! only a [`Confirmed`] can be opened. A damaged archive opens fine and crashes later (work/reports/05), so a successful
//! open would prove nothing.
//!
//! **Not all at once.** Apple's driver keeps room for a fixed amount of finished shader code. With 13,560 pipelines of
//! Halo 4 it was still content, with 20,397 it said "exceeded compiled variants footprint limit"; the large games have
//! 40,000 to 138,000 (work/reports/66). So a game with more than [`MOST_AHEAD`] has only those of its map taken out
//! before the match, and any other when it is first drawn with. That is a look into the open archive, 0.05 to 0.1 ms, and
//! never a compile.
//!
//! **Only what is needed.** Metal opens every converted shader inside an archive file when it opens the file, and sums each
//! one up, 15 to 30 ms a file; nothing in its headers turns that off, and every process pays it again (work/reports/101).
//! The [`Index`] says which files have the map's pipelines, those are opened side by side, and the others after them. A
//! converted shader is handed to Metal when the first pipeline needs it. Whoever asks for something that is being opened
//! waits for it, so nothing is ever called missing because it came too early.
use crate::{
    Device, Res,
    describe::{Descriptor, Libraries, describe, function},
    file_url, gpu_name,
    index::{Index, Slot},
    open_library, prepare, say,
    sealed::Sealed,
    seen::Seen,
    side_by_side,
    stamp::{Key, Stamp},
};
use hn_abi::{
    EXIT_MISSING_PIPELINE, ShaderArchive, loud_stop,
    pipeline::{BlendTarget, PipelineDesc, ShaderId},
    services::Pipeline,
    stop,
};
use hn_shaders::{
    lit_particles::is_captured,
    package::{Entry, Function, Package, Recipe, entry_at, function_at, walk},
    sha256::Digest,
    state::{canonical, without_target_alpha},
};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject as Obj,
};
use objc2_metal::*;
use std::io::Write as _;
use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// So many pipelines are taken out before a match at most. Halo 3's 11,970 and ODST's 6,556 are fewer, so for those two
/// nothing is left for later, and no list of what a map draws with comes with them (28 December; the manifest's larger
/// number counts names, of which some are for one pipeline). `checks/archives.py` reads this line and refuses a game that
/// has grown beyond it without such lists.
pub const MOST_AHEAD: usize = 12_000;

/// An archive that is byte for byte the one that was built, for this macOS, package and app.
pub struct Confirmed {
    path: PathBuf,
    stamp: Stamp,
}

impl Confirmed {
    /// Calls nothing of Metal. The GPU is compared when it is opened.
    pub fn new(dir: &Path, package: &Package, os: &str, app: &str) -> Res<Self> {
        Self::seen(dir, package.digest, os, app, &Seen::default())
    }
    /// The same, without reading an archive that was read before and has not changed since.
    pub fn seen(dir: &Path, package: Digest, os: &str, app: &str, seen: &Seen) -> Res<Self> {
        let stamp = Stamp::read(dir)?;
        let now = Key {
            os: os.into(),
            gpu: stamp.key.gpu.clone(),
            package,
            app: app.into(),
        };
        if let Some(why) = now.change(&stamp.key) {
            return Err(format!("the archive is out of date and not opened: {why}"));
        }
        stamp.confirm_seen(dir, seen)?;
        Ok(Self {
            path: stamp.archive_path(dir),
            stamp,
        })
    }

    /// One that was made for exactly this and that `seen` knows, so that nothing but its stamp is read. `None`: it has to
    /// be looked at.
    pub fn known(dir: &Path, key: &Key, seen: &Seen) -> Option<Self> {
        let stamp = Stamp::read(dir).ok()?;
        let path = stamp.archive_path(dir);
        let same = *key == stamp.key && seen.sum(&path) == Some(stamp.checksum);
        same.then_some(Self { path, stamp })
    }

    /// Takes every pipeline of the package out of the archive. Those it does not have are in [`Archive::missing`].
    pub fn open(self, device: &Device, package: Package) -> Res<Archive> {
        Archive::open_all(device, vec![(self, package)])
    }
}

enum State {
    Compute(Retained<Obj<dyn MTLComputePipelineState>>),
    Render(Retained<Obj<dyn MTLRenderPipelineState>>),
}

/// Never compiles: without the pipeline in the archive this is Metal's error.
fn take_out(archive: &Obj<dyn MTL4Archive>, d: &Descriptor) -> Res<State> {
    match d {
        Descriptor::Compute(d) => archive
            .newComputePipelineStateWithDescriptor_error(d)
            .map(State::Compute),
        Descriptor::Render(d) => archive
            .newRenderPipelineStateWithDescriptor_error(d)
            .map(State::Render),
    }
    .map_err(|e| say(&e))
}
fn open_archive(device: &Device, path: &Path) -> Res<Retained<Obj<dyn MTL4Archive>>> {
    device
        .newArchiveWithURL_error(&*file_url(path)?)
        .map_err(|e| format!("{}: {}", path.display(), say(&e)))
}

/// One archive file and its package. Metal's headers call archives and libraries safe to use from any thread
/// (`NS_SWIFT_SENDABLE`), and the descriptions, which are not, are made for each pipeline.
struct Piece {
    path: PathBuf,
    package: Sealed,
    archive: OnceLock<Res<Retained<Obj<dyn MTL4Archive>>>>,
    /// The converted shaders that were needed so far.
    libraries: Box<[OnceLock<Res<Library>>]>,
}
type Library = Retained<Obj<dyn MTLLibrary>>;

impl Piece {
    /// Whoever comes while another thread opens it waits.
    fn archive(&self, device: &Device) -> Res<&Obj<dyn MTL4Archive>> {
        let open = || open_archive(device, &self.path);
        let found = self.archive.get_or_init(open);
        found.as_deref().map_err(Clone::clone)
    }
}

/// In a fresh, non-compiling process, check the exact bytes the builder sent
/// and look up every entry. No stamp exists yet and no missing entry is fatal.
pub fn verify_candidate(
    device: &Device,
    path: &Path,
    expected: hn_shaders::sha256::Digest,
    package: &Package,
) -> Res<()> {
    hn_shaders::sha256::confirm_file(path, expected)?;
    prepare::now_playing();
    let (libraries, archive) = (
        Libraries::open(device, package)?,
        open_archive(device, path)?,
    );
    for entry in &package.entries {
        let look = || take_out(&archive, &describe(entry, |f| libraries.get(f))?).map(drop);
        autoreleasepool(|_| look()).map_err(|why| told(entry, &why))?;
    }
    Ok(())
}

/// A short name of a pipeline that stays the same when the archive is built again: 64-bit FNV-1a of its [`canonical`]
/// description. Two with one name do no harm: it only says what to take out early.
pub fn mark(desc: &PipelineDesc) -> u64 {
    mark_of(&canonical(desc))
}

/// The same for a description that is in its one spelling, as they are in a package.
pub(crate) fn mark_of(desc: &PipelineDesc) -> u64 {
    fnv(desc)
}
/// 64-bit FNV-1a.
pub(crate) fn fnv(what: &impl Hash) -> u64 {
    struct Fnv(u64);
    impl Hasher for Fnv {
        fn write(&mut self, bytes: &[u8]) {
            for b in bytes {
                self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        fn finish(&self) -> u64 {
            self.0
        }
    }
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    what.hash(&mut h);
    h.finish()
}

/// Every depth format of a depth buffer, the most usual first.
const DEPTHS: [u32; 4] = [20, 40, 45, 55];

/// The descriptions that share a pipeline with this one although their depth buffer is another one, or this one has none.
/// Metal 4 does not ask for the depth format, and the converted shaders only depend on whether there is a depth buffer
/// (`hn_shaders::state::Variant`): without one, a pixel shader's own depth is left out. So for a draw without a depth
/// buffer the answer only counts if the found pixel shader writes none, see [`Archive::find_slot`]. What stays bound from one
/// draw to the next made this matter: a lens flare after an effect that had turned depth off (work/reports/96).
///
/// The other way, from "with depth" to a pipeline listed without, is not taken: there the depth that the game's shader
/// may write is gone already. Nor is it for a draw without any target, which is no picture but a step that writes memory
/// (`hn_shaders::lit_particles::is_captured`).
fn other_depths(desc: &PipelineDesc) -> impl Iterator<Item = PipelineDesc> + '_ {
    let render = match desc {
        PipelineDesc::Render(r) if !is_captured(r) => Some(r),
        _ => None,
    };
    render.into_iter().flat_map(|r| {
        let others = DEPTHS.into_iter().filter(move |d| *d != r.dsv_format);
        others.map(move |dsv_format| {
            let mut r = r.clone();
            r.dsv_format = dsv_format;
            PipelineDesc::Render(r)
        })
    })
}

/// The channels that a colour format has, as bits of a write mask: red 1, green 2, blue 4, alpha 8. The formats 88 and 93
/// have no alpha for Direct3D; Metal stores one, but nobody can see it (`state::without_target_alpha`, and every view of
/// such a texture answers 1). A format that is not here counts as whole.
fn channels(format: u32) -> u32 {
    match format {
        26 | 85 | 88 | 93 => 7,
        16..=18 | 34..=38 | 49..=52 => 3,
        41..=43 | 54 | 56..=59 | 61..=64 => 1,
        65 => 8,
        _ => 15,
    }
}

/// Colour formats with numbers from 0 or -1 to 1. In one with floating point there can be an infinite value, and that times
/// zero is not a number: there "one times the new, zero times the old" is not the same as no blending (Direct3D 11.3, 17.5).
const FIXED: [u32; 21] = [
    11, 13, 24, 28, 29, 31, 35, 37, 49, 51, 56, 58, 61, 63, 65, 85, 86, 87, 88, 91, 93,
];

/// Of one [`canonical`] target, only what makes a difference to what is written. `written`: the pixel shader writes it.
fn fold(t: &mut BlendTarget, format: u32, written: bool) {
    const ZERO: u32 = 1;
    const ONE: u32 = 2;
    const ADD: u32 = 1;
    const NEW: (u32, u32, u32) = (ONE, ZERO, ADD);
    let off = |write_mask| BlendTarget {
        enable: false,
        src: 0,
        dst: 0,
        op: 0,
        src_alpha: 0,
        dst_alpha: 0,
        op_alpha: 0,
        write_mask,
    };
    t.write_mask &= channels(format);
    if !written || t.write_mask == 0 {
        *t = off(0);
    }
    if !t.enable {
        return;
    }
    if matches!(format, 88 | 93) {
        *t = without_target_alpha(t);
    }
    // The smaller or the larger of the two: the factors are ignored.
    if matches!(t.op, 4 | 5) {
        (t.src, t.dst) = (ONE, ONE);
    }
    if matches!(t.op_alpha, 4 | 5) {
        (t.src_alpha, t.dst_alpha) = (ONE, ONE);
    }
    // SRC_ALPHA_SAT is 1 for alpha.
    for f in [&mut t.src_alpha, &mut t.dst_alpha] {
        if *f == 11 {
            *f = ONE;
        }
    }
    if t.write_mask & 8 == 0 {
        (t.src_alpha, t.dst_alpha, t.op_alpha) = NEW;
    }
    if t.write_mask & 7 == 0 {
        (t.src, t.dst, t.op) = NEW;
    }
    let new = (t.src, t.dst, t.op) == NEW && (t.src_alpha, t.dst_alpha, t.op_alpha) == NEW;
    if new && FIXED.contains(&format) {
        *t = off(t.write_mask);
    }
}

/// As in `hn_shaders::state::pixel_variant`.
fn two_colours(t: &BlendTarget) -> bool {
    let factors = [t.src, t.dst, t.src_alpha, t.dst_alpha];
    t.enable && factors.iter().any(|f| (16..=19).contains(f))
}

/// Which targets each pixel shader writes, one bit each. It gives the keys that pipelines are kept and looked up by.
#[derive(Default)]
pub struct Written(HashMap<ShaderId, u32>);

impl Written {
    pub fn of<'a>(packages: impl IntoIterator<Item = &'a Package>) -> Self {
        let mut all = HashMap::new();
        for p in packages {
            for e in &p.entries {
                if let (PipelineDesc::Render(r), Some(f)) = (&e.desc, pixel_shader(e))
                    && let Some(ps) = r.ps
                {
                    // Every copy of a shader says the same; if not, the more careful answer counts.
                    *all.entry(ps).or_default() |= p.functions[f as usize].targets_written;
                }
            }
        }
        Self(all)
    }

    /// See [`plain`].
    pub fn key(&self, desc: PipelineDesc) -> PipelineDesc {
        plain(desc, |ps| self.0.get(ps).copied().unwrap_or(u32::MAX))
    }
}

/// What a [`canonical`] description is kept and looked up by: without what makes no difference to the picture but
/// stays from the draw before, so that a list need not name every mixture. Any that is listed will do. The table is
/// the one of the audit of 27 December 2026. `written`: the targets that a pixel shader writes, one bit each.
/// * A draw without a pixel shader writes no colour at all, so its blending and write masks say nothing.
/// * For the others see [`fold`].
///
/// The formats stay, also of targets that are not written: the shader rounds for some of them.
pub(crate) fn plain(mut desc: PipelineDesc, written: impl Fn(&ShaderId) -> u32) -> PipelineDesc {
    if let PipelineDesc::Render(r) = &mut desc {
        let written = r.ps.as_ref().map_or(0, written);
        if r.ps.is_none() {
            r.blend.targets.clear();
        }
        for (rt, (t, format)) in r.blend.targets.iter_mut().zip(&r.rtv_formats).enumerate() {
            let mut plain = t.clone();
            fold(&mut plain, *format, written >> rt & 1 != 0);
            // Whether the first target blends with a second colour is part of the pixel shader itself.
            if rt > 0 || two_colours(&plain) == two_colours(t) {
                *t = plain;
            }
        }
    }
    desc
}

/// Whether a converted pixel shader has a depth of its own. The word is in the list of what it gives back.
pub(crate) fn writes_depth(library: &[u8]) -> bool {
    memchr::memmem::find(library, b"air.depth").is_some()
}

type Told = Box<dyn Fn(u64) + Send + Sync>;

/// Both versions shipped with the same pipeline key. Only the new expansion kernel
/// takes a grid index and atomically raises the vertex count. An unrecognized library
/// also works with the original 75-wide groups and direct draw.
pub fn counts_corners(library: &[u8]) -> bool {
    [
        b"air.thread_position_in_grid".as_slice(),
        b"air.atomic.global.max.u.i32",
    ]
    .iter()
    .all(|mark| library.windows(mark.len()).any(|w| w == *mark))
}

/// What a pipeline's description says, and what is needed to bind for its shaders.
pub struct Listed<'a> {
    pub entry: Entry,
    package: &'a Sealed,
    index: &'a Index,
    part: usize,
}
impl Listed<'_> {
    /// The function that the recipe calls number `n`, without its converted shader.
    pub fn function(&self, n: u32) -> Res<Function> {
        Ok(function_in(self.package, self.index, self.part, n)?.0)
    }
}
/// The entry of line `n` of the table.
pub(crate) fn listed<'a>(
    index: &Index,
    package: impl Fn(usize) -> Option<&'a Sealed>,
    n: usize,
) -> Res<Entry> {
    let Slot { part, place, .. } = index.slot(n);
    let package =
        package(part).ok_or("the table of pipelines names a package that is not there")?;
    entry_at(&package.file, place)
}
fn function_in<'a>(
    package: &'a Sealed,
    index: &Index,
    part: usize,
    n: u32,
) -> Res<(Function, &'a [u8])> {
    let place = index.function(part, n);
    function_at(
        &package.file,
        place.ok_or("a shader that is not in the package")?,
    )
}

/// So many threads open files: Halo CE's 40 take 544 ms on one, 166 on four, 95 on eight.
pub(crate) const READERS: usize = 8;
/// So many threads take pipelines out. They stand in each other's way inside the driver: Halo 3's 11,893 take 780 ms on
/// one, 530 on two, 450 on three, 480 on four, 570 on eight.
const TAKERS: usize = 3;
/// So many pipelines a thread takes out at a time.
const HANDFUL: usize = 32;

/// What waits until everything is there.
type Then = Box<dyn FnOnce() + Send>;

pub struct Archive {
    pub lit_indirect: bool,
    device: Device,
    index: Index,
    pieces: Vec<Piece>,
    /// Each pipeline once it was taken out, or Metal's words why not. It then stays for as long as the archive.
    states: Box<[OnceLock<Res<State>>]>,
    /// Those that are taken out before the match. `None`: all.
    map: Option<HashSet<usize>>,
    /// Hears of each pipeline that was not taken out ahead, once.
    told: OnceLock<Told>,
    whole: OnceLock<Vec<Package>>,
    /// `None`: everything is there.
    waiting: Mutex<Option<Vec<Then>>>,
    /// What the threads needed to take pipelines out, together and at most, in nanoseconds.
    total: AtomicU64,
    longest: AtomicU64,
}

impl Archive {
    /// Several confirmed archives, each with its package, as one, with every pipeline taken out.
    /// See [`folder`](crate::folder).
    pub fn open_all<P: Into<Sealed>>(device: &Device, shards: Vec<(Confirmed, P)>) -> Res<Self> {
        Self::open(device, shards, None)
    }

    /// The same for one map of a game: if the game has more than [`MOST_AHEAD`] pipelines, only those with these
    /// [`mark`]s are taken out now, the others on first use.
    pub fn open_for<P: Into<Sealed>>(
        device: &Device,
        shards: Vec<(Confirmed, P)>,
        map: &HashSet<u64>,
    ) -> Res<Self> {
        Self::open(device, shards, Some(map))
    }

    fn open<P: Into<Sealed>>(
        device: &Device,
        shards: Vec<(Confirmed, P)>,
        map: Option<&HashSet<u64>>,
    ) -> Res<Self> {
        let shards: Vec<_> = shards.into_iter().map(|(c, p)| (c, p.into())).collect();
        let index = Index::of(&shards.iter().map(|(_, p)| p).collect::<Vec<_>>())?;
        let made = Self::begin(device, shards, index, map)?;
        made.open_rest()?;
        Ok(made)
    }

    /// Opens no file yet and takes nothing out: whatever is asked for before [`take_ahead`](Self::take_ahead) and
    /// [`open_files`](Self::open_files) have come to it is opened for the one who asks, who waits that long. `map`: as in
    /// [`open_for`](Self::open_for); `None` takes out all.
    pub fn begin(
        device: &Device,
        shards: Vec<(Confirmed, Sealed)>,
        index: Index,
        map: Option<&HashSet<u64>>,
    ) -> Res<Self> {
        prepare::now_playing();
        let gpu = gpu_name(device);
        if let Some((other, _)) = shards.iter().find(|(c, _)| c.stamp.key.gpu != gpu) {
            return Err(format!(
                "the archive was built for {}, not {gpu}, and is not opened",
                other.stamp.key.gpu
            ));
        }
        if !index.fits(shards.iter().map(|(_, p)| p)) {
            return Err("the table of pipelines belongs to other packages".into());
        }
        let map = map.filter(|_| index.listed() > MOST_AHEAD);
        let map = map.map(|marks| marks.iter().flat_map(|m| index.marked(*m)).collect());
        let pieces = shards.into_iter().enumerate();
        let pieces = pieces.map(|(n, (confirmed, package))| Piece {
            path: confirmed.path,
            package,
            archive: OnceLock::new(),
            libraries: (0..index.functions(n)).map(|_| OnceLock::new()).collect(),
        });
        let mut made = Self {
            lit_indirect: false,
            device: device.clone(),
            pieces: pieces.collect(),
            states: (0..index.len()).map(|_| OnceLock::new()).collect(),
            index,
            map,
            told: OnceLock::new(),
            whole: OnceLock::new(),
            waiting: Mutex::new(Some(vec![])),
            total: AtomicU64::new(0),
            longest: AtomicU64::new(0),
        };
        if let Some(n) = made.find_key(&hn_shaders::lit_particles::expand())
            && let Recipe::Compute { function } = made.listed(n)?.recipe
        {
            let part = made.index.slot(n).part;
            let package = &made.pieces[part].package;
            made.lit_indirect =
                counts_corners(function_in(package, &made.index, part, function)?.1);
        }
        Ok(made)
    }

    /// Opens the files with the pipelines that the map is known to draw with, or with all of a small game, and takes these
    /// out, on several threads. Afterwards [`missing`](Self::missing) has what was not there.
    pub fn take_ahead(&self) {
        let mut of = vec![vec![]; self.pieces.len()];
        let mut sort = |n: usize| of[self.index.slot(n).part].push(n);
        match &self.map {
            Some(map) => map.iter().copied().for_each(&mut sort),
            None => (0..self.states.len()).for_each(&mut sort),
        }
        let needed: Vec<usize> = (0..of.len()).filter(|n| !of[*n].is_empty()).collect();
        // One that cannot be opened says so for each of its pipelines.
        self.open_these(&needed);
        let jobs: Vec<&[usize]> = of.iter().flat_map(|all| all.chunks(HANDFUL)).collect();
        side_by_side(TAKERS, jobs.len(), |job| {
            autoreleasepool(|_| {
                for &n in jobs[job] {
                    self.states[n].get_or_init(|| self.take(n));
                }
            });
        });
    }

    fn open_these(&self, files: &[usize]) -> Vec<Res<()>> {
        side_by_side(READERS, files.len(), |n| {
            autoreleasepool(|_| self.pieces[files[n]].archive(&self.device).map(drop))
        })
    }

    /// Opens every file that is not open yet. An error if one cannot be.
    pub fn open_files(&self) -> Res<()> {
        let all: Vec<usize> = (0..self.pieces.len()).collect();
        self.open_these(&all).into_iter().collect()
    }

    /// Everything that a match has before its first picture: what is [taken out ahead](Self::take_ahead), then every file.
    /// Whoever waits for that with [`when_there`](Self::when_there) is told, unless a file could not be opened.
    pub fn open_rest(&self) -> Res<()> {
        self.take_ahead();
        self.open_files()?;
        // In their order: whoever comes while the first are being told is told after them.
        loop {
            let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            let all = waiting.as_mut().map(std::mem::take).unwrap_or_default();
            if all.is_empty() {
                *waiting = None;
                return Ok(());
            }
            drop(waiting);
            all.into_iter().for_each(|then| then());
        }
    }
    /// Does it as soon as everything is there, on the thread that opened the last file; at once if it is there already.
    pub fn when_there(&self, then: impl FnOnce() + Send + 'static) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(all) = &mut *waiting {
            all.push(Box::new(then));
            return;
        }
        drop(waiting);
        then();
    }

    fn listed(&self, n: usize) -> Res<Entry> {
        listed(&self.index, |part| Some(&self.pieces.get(part)?.package), n)
    }

    /// Looks a pipeline up in its archive.
    fn take(&self, n: usize) -> Res<State> {
        let entry = self.listed(n)?;
        let part = self.index.slot(n).part;
        let piece = &self.pieces[part];
        let archive = piece.archive(&self.device)?;
        let shader = |f: u32| -> Res<_> {
            let (said, bytes) = function_in(&piece.package, &self.index, part, f)?;
            let open = || open_library(&self.device, &said.name, bytes);
            let library = piece.libraries[f as usize].get_or_init(open);
            Ok(function(
                &said.name,
                library.as_ref().map_err(Clone::clone)?,
            ))
        };
        let d = describe(&entry, shader)?;
        let start = Instant::now();
        let state = take_out(archive, &d);
        let took = start.elapsed().as_nanos() as u64;
        self.total.fetch_add(took, Relaxed);
        self.longest.fetch_max(took, Relaxed);
        state
    }

    /// What Metal took to look the pipelines up: for all together, and for the slowest.
    pub fn times(&self) -> (Duration, Duration) {
        let time = |t: &AtomicU64| Duration::from_nanos(t.load(Relaxed));
        (time(&self.total), time(&self.longest))
    }

    /// How many files are open, and how many there are.
    pub fn files(&self) -> (usize, usize) {
        let open = |p: &&Piece| p.archive.get().is_some();
        (self.pieces.iter().filter(open).count(), self.pieces.len())
    }

    /// How many pipelines are out of the archive now.
    pub fn ahead(&self) -> usize {
        let taken = |s: &&OnceLock<Res<State>>| matches!(s.get(), Some(Ok(_)));
        self.states.iter().filter(taken).count()
    }

    /// `tell` hears the [`mark`] of every pipeline that was not taken out ahead, when it is first asked for.
    pub fn tell_of_late_ones(&self, tell: impl Fn(u64) + Send + Sync + 'static) {
        self.told.get_or_init(|| Box::new(tell));
    }

    /// Takes each pipeline that is still in the archives out once and lets it go again. The answer is how many were
    /// looked at; one that is not there is an error with its full description.
    ///
    /// [`require_all`](Self::require_all) knows nothing of those, and an archive can lack one that it took when it was
    /// built (docs/tried.md, "Halo 2's lit smoke"). So this has to run once for a new archive, before a match.
    pub fn try_all(&self) -> Res<usize> {
        let (mut looked, mut missing) = (0, vec![]);
        for (n, state) in self.states.iter().enumerate() {
            if state.get().is_some() {
                continue;
            }
            looked += 1;
            if let Err(why) = autoreleasepool(|_| self.take(n).map(drop)) {
                missing.push(told(&self.listed(n)?, &why));
            }
        }
        match missing.is_empty() {
            true => Ok(looked),
            false => Err(not_built(&missing)),
        }
    }

    /// The pipelines that the archives do not have, of those that were asked for, and why.
    pub fn missing(&self) -> impl Iterator<Item = (Entry, &str)> {
        let states = self.states.iter().enumerate();
        states.filter_map(|(n, s)| Some((self.listed(n).ok()?, s.get()?.as_ref().err()?.as_str())))
    }

    /// Before the first picture: a missing pipeline ends the program, exit code 71, with the names and full descriptions of
    /// all.
    pub fn require_all(&self) {
        let all: Vec<String> = self.missing().map(|(e, why)| told(&e, why)).collect();
        if !all.is_empty() {
            stop(EXIT_MISSING_PIPELINE, &not_built(&all));
        }
    }

    /// Everything that the packages say, without the converted shaders. They are gone through for that when it is first
    /// asked for: the warm-up and the checks do, a match does not.
    pub fn packages(&self) -> &[Package] {
        self.whole.get_or_init(|| {
            let read = side_by_side(READERS, self.pieces.len(), |n| {
                let package = &self.pieces[n].package;
                let (mut functions, mut entries) = (vec![], vec![]);
                walk(
                    &package.file,
                    |_, f, _| functions.push(f),
                    |_, e| entries.push(e),
                )
                .map(|()| Package {
                    digest: package.digest,
                    functions,
                    entries,
                })
            });
            let read = read.into_iter().collect::<Res<Vec<_>>>();
            read.unwrap_or_else(|why| loud_stop(&format!("a package of pipelines: {why}")))
        })
    }

    /// Every listed pipeline, in all packages.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.packages().iter().flat_map(|p| &p.entries)
    }
    /// Whether all are taken out ahead, and none is left for later.
    pub fn takes_all(&self) -> bool {
        self.map.is_none()
    }
    /// How many are listed, in all packages.
    pub fn listed_count(&self) -> usize {
        self.index.listed()
    }

    fn find_key(&self, key: &PipelineDesc) -> Option<usize> {
        self.index.find_key(key, |n| self.listed(n))
    }
    fn find_slot(&self, desc: &PipelineDesc) -> Option<usize> {
        let desc = self.index.key(canonical(desc));
        let bound = !matches!(&desc, PipelineDesc::Render(r) if r.dsv_format == 0);
        self.find_key(&desc).or_else(|| {
            other_depths(&desc)
                .filter_map(|d| self.find_key(&d))
                .find(|n| bound || !self.index.slot(*n).own_depth)
        })
    }

    /// The pipeline's entry, and the functions its recipe counts in: how to bind for its shaders.
    pub fn entry(&self, desc: &PipelineDesc) -> Option<Listed<'_>> {
        let n = self.find_slot(desc)?;
        let part = self.index.slot(n).part;
        Some(Listed {
            entry: self.listed(n).ok()?,
            package: &self.pieces[part].package,
            index: &self.index,
            part,
        })
    }

    fn state(&self, desc: &PipelineDesc) -> Option<&State> {
        let n = self.find_slot(desc)?;
        let mut late = false;
        // Another thread may be taking it out: then this one waits.
        let state = self.states[n].get_or_init(|| {
            late = self.map.as_ref().is_some_and(|map| !map.contains(&n));
            autoreleasepool(|_| self.take(n))
        });
        if late && let Ok(entry) = self.listed(n) {
            match (state, self.told.get()) {
                (Ok(_), Some(tell)) => tell(mark_of(&entry.desc)),
                (Err(why), _) => {
                    let _ = writeln!(std::io::stderr(), "{}", told(&entry, why));
                }
                _ => {}
            }
        }
        state.as_ref().ok()
    }

    pub fn render(&self, desc: &PipelineDesc) -> Option<&Obj<dyn MTLRenderPipelineState>> {
        match self.state(desc) {
            Some(State::Render(s)) => Some(s),
            _ => None,
        }
    }
    pub fn compute(&self, desc: &PipelineDesc) -> Option<&Obj<dyn MTLComputePipelineState>> {
        match self.state(desc) {
            Some(State::Compute(s)) => Some(s),
            _ => None,
        }
    }
}

pub(crate) fn pixel_shader(entry: &Entry) -> Option<u32> {
    match entry.recipe {
        Recipe::Render { fragment, .. } => fragment,
        Recipe::Compute { .. } => None,
    }
}

fn told(entry: &Entry, why: &str) -> String {
    format!("{} ({why}): {:?}", entry.names.join(", "), entry.desc)
}
fn not_built(all: &[String]) -> String {
    format!(
        "{} pipelines not built ahead:\n  {}",
        all.len(),
        all.join("\n  ")
    )
}

impl ShaderArchive for Archive {
    /// The spelling of the description does not matter ([`canonical`]). Keep the answer: this is for the first draw with
    /// a state, not for every draw.
    fn find(&self, desc: &PipelineDesc) -> Option<Pipeline> {
        Some(Pipeline(match self.state(desc)? {
            State::Compute(s) => NonNull::from(&**s).cast(),
            State::Render(s) => NonNull::from(&**s).cast(),
        }))
    }
    /// All that can be asked for, taken out or not.
    fn count(&self) -> usize {
        let failed = |s: &&OnceLock<Res<State>>| matches!(s.get(), Some(Err(_)));
        self.states.len() - self.states.iter().filter(failed).count()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use hn_abi::pipeline::{Blend, DepthOutput, RenderDesc, ShaderId};
    use hn_shaders::state::ColorState;
    use std::collections::hash_map::Entry as Slots;

    fn desc(dsv_format: u32) -> PipelineDesc {
        canonical(&PipelineDesc::Render(Box::new(RenderDesc {
            vs: ShaderId([1; 16]),
            hs: None,
            ds: None,
            ps: None,
            input_layout: vec![],
            topology: 4,
            rtv_formats: vec![28],
            dsv_format,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![BlendTarget {
                    enable: false,
                    src: 2,
                    dst: 1,
                    op: 1,
                    src_alpha: 2,
                    dst_alpha: 1,
                    op_alpha: 1,
                    write_mask: 15,
                }],
            },
            depth_output: DepthOutput::Metal,
        })))
    }

    /// The key if every pixel shader writes every target.
    fn key(desc: &PipelineDesc) -> PipelineDesc {
        Written::default().key(canonical(desc))
    }

    /// One pipeline for each depth format, on one RGBA8 target. Its shader is none.
    pub fn package(depths: &[u32]) -> Package {
        let function = Function {
            name: "v".into(),
            shader: ShaderId([1; 16]),
            constant_table_index: 0,
            argument_table_index: 0,
            argument_table_words: 0,
            threadgroup: [0; 3],
            targets_written: 0,
            vertex_slots: 0,
            arguments: vec![],
            library: vec![],
        };
        let entry = |&dsv: &u32| Entry {
            names: vec![format!("depth-{dsv}")],
            desc: desc(dsv),
            recipe: Recipe::Render {
                vertex: 0,
                fragment: None,
                colors: vec![ColorState {
                    format: MTLPixelFormat::RGBA8Unorm.0 as u32,
                    write_mask: 15,
                    ..ColorState::default()
                }],
                topology: 3,
                samples: 1,
                alpha_to_coverage: false,
            },
        };
        Package::new(vec![function], depths.iter().map(entry).collect()).unwrap()
    }

    /// Files that came with the app have these names in them. If this changes, they have to be made again.
    #[test]
    fn a_mark_stays_the_same() {
        assert_eq!(mark(&desc(20)), 13_426_079_004_935_847_805);
        let PipelineDesc::Render(mut strip) = desc(20) else {
            unreachable!()
        };
        strip.topology = 5;
        assert_eq!(mark(&PipelineDesc::Render(strip)), mark(&desc(20)));
        assert_ne!(mark(&desc(0)), mark(&desc(20)));
    }

    /// The outline of a shadow or a light goes into the stencil only, with the blending of whatever was drawn before it.
    #[test]
    fn blending_does_not_matter_without_a_pixel_shader() {
        let with = |ps, src, write_mask| {
            let PipelineDesc::Render(mut r) = desc(20) else {
                unreachable!()
            };
            r.ps = ps;
            r.blend.targets[0] = BlendTarget {
                enable: true,
                src,
                dst: 6,
                op: 1,
                src_alpha: 2,
                dst_alpha: 1,
                op_alpha: 1,
                write_mask,
            };
            key(&PipelineDesc::Render(r))
        };
        assert_eq!(with(None, 5, 7), with(None, 2, 15));
        assert_eq!(with(None, 5, 7), key(&desc(20)));
        assert_ne!(with(None, 5, 7), key(&desc(40)));
        let pixels = Some(ShaderId([2; 16]));
        assert_ne!(with(pixels, 5, 7), with(pixels, 2, 7));
        assert_ne!(with(pixels, 5, 7), with(pixels, 5, 15));
    }

    /// One target: format; colour and alpha as source, destination and operation; write mask.
    type Draw = (u32, [u32; 3], [u32; 3], u32);
    const NEW: [u32; 3] = [2, 1, 1];

    fn target((_, rgb, alpha, write_mask): Draw) -> BlendTarget {
        BlendTarget {
            enable: true,
            src: rgb[0],
            dst: rgb[1],
            op: rgb[2],
            src_alpha: alpha[0],
            dst_alpha: alpha[1],
            op_alpha: alpha[2],
            write_mask,
        }
    }
    fn drawn(targets: &[(u32, BlendTarget)]) -> PipelineDesc {
        let PipelineDesc::Render(mut r) = desc(20) else {
            unreachable!()
        };
        r.ps = Some(ShaderId([2; 16]));
        r.rtv_formats = targets.iter().map(|t| t.0).collect();
        r.blend.independent = true;
        r.blend.targets = targets.iter().map(|t| t.1.clone()).collect();
        canonical(&PipelineDesc::Render(r))
    }
    fn of(draw: Draw) -> PipelineDesc {
        key(&drawn(&[(draw.0, target(draw))]))
    }
    /// The same without blending.
    fn off(format: u32, write_mask: u32) -> PipelineDesc {
        let t = BlendTarget {
            enable: false,
            ..target((format, NEW, NEW, write_mask))
        };
        key(&drawn(&[(format, t)]))
    }

    /// One pair for each row of the table that must meet, and one that must not.
    #[test]
    fn what_makes_no_difference_shares_a_pipeline() {
        const BLEND: [u32; 3] = [5, 6, 1];
        // Channels: 26 has no alpha, 28 has; 49 has two, 41 one, 65 alpha alone; 37, 51, 58, 63 and 85 as well.
        assert_eq!(of((26, BLEND, NEW, 7)), of((26, BLEND, NEW, 15)));
        assert_ne!(of((28, BLEND, NEW, 7)), of((28, BLEND, NEW, 15)));
        assert_ne!(of((26, BLEND, NEW, 3)), of((26, BLEND, NEW, 7)));
        for (format, mask) in [
            (85, 7),
            (49, 3),
            (37, 3),
            (51, 3),
            (41, 1),
            (58, 1),
            (63, 1),
        ] {
            assert_eq!(of((format, BLEND, NEW, mask)), of((format, BLEND, NEW, 15)));
            assert_ne!(
                of((format, BLEND, NEW, mask)),
                of((format, BLEND, NEW, mask - 1))
            );
        }
        assert_eq!(off(65, 8), off(65, 15));
        assert_ne!(off(65, 7), off(65, 15));
        // 88 and 93: Metal has an alpha there, Direct3D reads 1.
        for format in [88, 93] {
            assert_eq!(
                of((format, [7, 8, 1], NEW, 15)),
                of((format, [2, 1, 1], NEW, 7))
            );
            assert_eq!(
                of((format, [11, 2, 1], NEW, 15)),
                of((format, [1, 2, 1], NEW, 15))
            );
        }
        assert_ne!(of((87, [7, 8, 1], NEW, 15)), of((87, [2, 1, 1], NEW, 15)));
        // The smaller and the larger ignore the factors; adding does not.
        for op in [4, 5] {
            assert_eq!(of((28, [5, 6, op], NEW, 15)), of((28, [1, 3, op], NEW, 15)));
            assert_eq!(
                of((28, BLEND, [5, 6, op], 15)),
                of((28, BLEND, [1, 2, op], 15))
            );
        }
        assert_ne!(of((28, [5, 6, 1], NEW, 15)), of((28, [1, 3, 1], NEW, 15)));
        assert_ne!(of((28, [5, 6, 4], NEW, 15)), of((28, [5, 6, 5], NEW, 15)));
        // SRC_ALPHA_SAT is 1 for alpha, and not for the colours.
        assert_eq!(
            of((28, BLEND, [11, 6, 1], 15)),
            of((28, BLEND, [2, 6, 1], 15))
        );
        assert_ne!(of((28, [11, 6, 1], NEW, 15)), of((28, [2, 6, 1], NEW, 15)));
        // One times the new and zero times the old: that is no blending, unless the old can be infinite.
        for format in FIXED {
            assert_eq!(of((format, NEW, NEW, 15)), off(format, 15), "{format}");
        }
        for format in [2, 10, 16, 26, 34, 41, 54] {
            assert_ne!(of((format, NEW, NEW, 15)), off(format, 15), "{format}");
        }
    }

    /// A shader made for two colours must never answer for an ordinary draw, nor the other way round.
    #[test]
    fn two_colours_stay_what_they_are() {
        for alpha in [[18, 1, 1], [2, 19, 1], [18, 1, 4]] {
            for mask in [0, 7, 15] {
                let two = (26, NEW, alpha, mask);
                assert_eq!(of(two), drawn(&[(26, target(two))]));
                assert_ne!(of(two), of((26, NEW, NEW, mask)));
            }
        }
    }

    #[test]
    fn a_target_that_the_shader_does_not_write_does_not_matter() {
        let second = |t: Draw, written| {
            let first = (28, target((28, NEW, NEW, 15)));
            let written = Written([(ShaderId([2; 16]), written)].into());
            written.key(drawn(&[first, (t.0, target(t))]))
        };
        let (one, other) = ((28, [5, 6, 1], NEW, 15), (28, [2, 2, 1], NEW, 7));
        assert_eq!(second(one, 0b01), second(other, 0b01));
        assert_ne!(second(one, 0b11), second(other, 0b11));
        // Its format does: the shader rounds for some.
        assert_ne!(second(one, 0b01), second((26, [5, 6, 1], NEW, 15), 0b01));
        // A shader that no package has.
        let twice = drawn(&[(28, target(one)), (28, target(one))]);
        let unknown = Written::default().key(twice.clone());
        assert_eq!(unknown, twice);
    }

    /// What Direct3D 11.3 (17.5 and 17.6) leaves in a target after a draw over `old`, as far as it can be seen. `new` and
    /// `second` are the shader's colours.
    fn left(
        format: u32,
        t: &BlendTarget,
        new: [f32; 4],
        second: [f32; 4],
        old: [f32; 4],
    ) -> [f32; 4] {
        // The channels in Microsoft's names of the formats.
        let name = match format {
            2 | 10 | 11 | 13 | 24 | 28 | 29 | 31 | 86 | 87 | 91 => "RGBA",
            26 | 85 | 88 | 93 => "RGB", // R11G11B10, B5G6R5 and the two with an X
            16 | 34 | 35 | 37 | 49 | 51 => "RG",
            41 | 54 | 56 | 58 | 61 | 63 => "R",
            65 => "A",
            _ => unreachable!(),
        };
        let has = |c: usize| name.contains(["R", "G", "B", "A"][c]);
        let old: [f32; 4] = std::array::from_fn(|c| match (has(c), c) {
            (true, _) => old[c],
            (false, 3) => 1.0,
            (false, _) => 0.0,
        });
        let factor = |f, c: usize| match f {
            1 => 0.0,
            2 => 1.0,
            3 => new[c],
            4 => 1.0 - new[c],
            5 => new[3],
            6 => 1.0 - new[3],
            7 => old[3],
            8 => 1.0 - old[3],
            9 => old[c],
            10 => 1.0 - old[c],
            11 if c == 3 => 1.0,
            11 => new[3].min(1.0 - old[3]),
            14 => 0.375,
            15 => 0.625,
            16 => second[c],
            17 => 1.0 - second[c],
            18 => second[3],
            19 => 1.0 - second[3],
            _ => unreachable!(),
        };
        std::array::from_fn(|c| {
            let (src, dst, op) = match c {
                3 => (t.src_alpha, t.dst_alpha, t.op_alpha),
                _ => (t.src, t.dst, t.op),
            };
            if !has(c) || t.write_mask >> c & 1 == 0 {
                return old[c];
            }
            if !t.enable {
                return new[c];
            }
            let (a, b) = (new[c] * factor(src, c), old[c] * factor(dst, c));
            match op {
                1 => a + b,
                2 => a - b,
                3 => b - a,
                4 => new[c].min(old[c]),
                5 => new[c].max(old[c]),
                _ => unreachable!(),
            }
        })
    }

    /// Two draws with one key leave the same picture, and need the same converted shader, for every colour format.
    #[test]
    fn draws_with_one_key_leave_the_same_picture() {
        let colours: Vec<[u32; 3]> = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 14, 16, 18]
            .iter()
            .flat_map(|&f| {
                [
                    [f, 1, 1],
                    [f, 2, 1],
                    [2, f, 1],
                    [f, 6, 5],
                    [2, f, 4],
                    [f, 1, 3],
                ]
            })
            .collect();
        let alphas = [
            NEW,
            [1, 2, 1],
            [5, 6, 1],
            [11, 6, 1],
            [2, 11, 1],
            [7, 8, 1],
            [2, 2, 4],
            [5, 1, 4],
            [2, 1, 5],
            [2, 18, 1],
        ];
        let formats = [
            2, 10, 11, 13, 16, 24, 26, 28, 29, 31, 34, 35, 37, 41, 49, 51, 54, 56, 58, 61, 63, 65,
            85, 86, 87, 88, 91, 93,
        ];
        let endless = f32::INFINITY;
        let mut met = 0;
        for format in formats {
            let float = matches!(format, 2 | 10 | 16 | 26 | 34 | 41 | 54);
            let mut olds = vec![[0.25, 0.5, 0.75, 0.125], [0.0, 1.0, 0.5, 1.0]];
            olds.extend(float.then_some([endless, 0.5, endless, endless]));
            let mut seen = HashMap::new();
            for (&rgb, &alpha) in colours
                .iter()
                .flat_map(|c| alphas.iter().map(move |a| (c, a)))
            {
                for mask in [0, 1, 3, 7, 8, 9, 12, 15] {
                    for enable in [true, false] {
                        let t = BlendTarget {
                            enable,
                            ..target((format, rgb, alpha, mask))
                        };
                        let d = drawn(&[(format, t.clone())]);
                        let PipelineDesc::Render(r) = &d else {
                            unreachable!()
                        };
                        let picture: Vec<u32> = olds
                            .iter()
                            .flat_map(|old| {
                                left(
                                    format,
                                    &t,
                                    [0.5, 0.25, 1.0, 0.75],
                                    [0.875, 0.5, 0.25, 0.625],
                                    *old,
                                )
                            })
                            // All that are not a number are one.
                            .map(|v| {
                                if v.is_nan() {
                                    u32::MAX
                                } else {
                                    (v + 0.0).to_bits()
                                }
                            })
                            .collect();
                        let now = (picture, hn_shaders::state::pixel_variant(r));
                        match seen.entry(key(&d)) {
                            Slots::Vacant(place) => drop(place.insert((now, t))),
                            Slots::Occupied(place) => {
                                let (before, other) = place.get();
                                assert_eq!(*before, now, "{format}: {other:?} and {t:?}");
                                met += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(met > 100_000, "{met} met");
    }

    /// Halo 4 and Halo 2 Anniversary: a screen effect of the Infection modes with the alpha blending of the draw before.
    #[test]
    fn blending_of_what_is_not_written_does_not_matter() {
        type Factors = [u32; 3];
        let with = |place: usize, colour: Factors, alpha: Factors, write_mask| {
            let PipelineDesc::Render(mut r) = desc(0) else {
                unreachable!()
            };
            r.ps = Some(ShaderId([2; 16]));
            r.rtv_formats = vec![28; place + 1];
            let off = BlendTarget {
                enable: false,
                src: 2,
                dst: 1,
                op: 1,
                src_alpha: 2,
                dst_alpha: 1,
                op_alpha: 1,
                write_mask: 15,
            };
            r.blend.independent = true;
            r.blend.targets = vec![off; place + 1];
            r.blend.targets[place] = BlendTarget {
                enable: true,
                src: colour[0],
                dst: colour[1],
                op: colour[2],
                src_alpha: alpha[0],
                dst_alpha: alpha[1],
                op_alpha: alpha[2],
                write_mask,
            };
            let looked_up = key(&PipelineDesc::Render(r.clone()));
            let PipelineDesc::Render(l) = &looked_up else {
                unreachable!()
            };
            let variant = hn_shaders::state::pixel_variant;
            assert_eq!(variant(l), variant(&r), "another pixel shader");
            looked_up
        };
        let (multiply, over) = ([9, 1, 1], [5, 6, 1]);
        let (one, other) = ([2, 1, 1], [7, 6, 1]);
        for place in [0, 1] {
            let with = |colour, alpha, mask| with(place, colour, alpha, mask);
            assert_eq!(with(multiply, one, 7), with(multiply, other, 7));
            assert_ne!(with(multiply, one, 15), with(multiply, other, 15));
            assert_ne!(with(multiply, one, 7), with(multiply, one, 15));
            assert_ne!(with(multiply, one, 7), with(over, one, 7));
            // One channel of the colour is enough.
            assert_ne!(with(multiply, one, 1), with(over, one, 1));
            assert_eq!(with(multiply, one, 8), with(over, one, 8));
            assert_ne!(with(multiply, one, 8), with(multiply, other, 8));
            assert_eq!(with(multiply, one, 0), with(over, other, 0));
        }
        // A second colour, even if only alpha would use it, stays: the pixel shader has it too.
        let second = [2, 18, 1];
        assert_ne!(with(0, multiply, second, 7), with(0, multiply, one, 7));
        assert_ne!(with(0, second, one, 8), with(0, multiply, one, 8));
        assert_ne!(with(0, second, one, 0), with(0, multiply, one, 0));
        assert_eq!(with(0, second, one, 7), with(0, second, other, 7));
    }

    #[test]
    fn every_depth_buffer_has_the_same_pipelines_and_none_may_have_them_too() {
        let others = |d: &PipelineDesc| other_depths(d).collect::<Vec<_>>();
        assert_eq!(others(&desc(40)), [desc(20), desc(45), desc(55)]);
        assert_eq!(others(&desc(20)), [desc(40), desc(45), desc(55)]);
        // Never back to "without": a depth of the shader's own is gone there.
        assert_eq!(others(&desc(0)), DEPTHS.map(desc));
        // A step that writes memory is no draw.
        let PipelineDesc::Render(mut r) = desc(0) else {
            unreachable!()
        };
        r.rtv_formats.clear();
        r.blend.targets.clear();
        assert!(others(&PipelineDesc::Render(r)).is_empty());
        // What reaches Metal is the same, by the same code that built the archives.
        let variant = |dsv| {
            let PipelineDesc::Render(r) = desc(dsv) else {
                unreachable!()
            };
            hn_shaders::state::pixel_variant(&r)
        };
        for dsv in DEPTHS {
            assert_eq!(variant(dsv), variant(20));
        }
        assert_ne!(variant(0), variant(20));
    }
}

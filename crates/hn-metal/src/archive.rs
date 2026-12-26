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
use crate::{
    Device, Res,
    describe::{Descriptor, Libraries, describe},
    file_url, gpu_name, prepare, say,
    stamp::{Key, Stamp},
};
use hn_abi::{
    EXIT_MISSING_PIPELINE, ShaderArchive, pipeline::PipelineDesc, services::Pipeline, stop,
};
use hn_shaders::{package::Entry, package::Package, state::canonical};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject as Obj,
};
use objc2_metal::*;
use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

/// So many pipelines are taken out before a match at most. Halo 3's 11,852 and ODST's 6,507 are fewer, so for those two
/// nothing is left for later.
pub const MOST_AHEAD: usize = 12_000;

/// An archive that is byte for byte the one that was built, for this macOS, package and app.
pub struct Confirmed {
    path: PathBuf,
    stamp: Stamp,
}

impl Confirmed {
    /// Calls nothing of Metal. The GPU is compared when it is opened.
    pub fn new(dir: &Path, package: &Package, os: &str, app: &str) -> Res<Self> {
        let stamp = Stamp::read(dir)?;
        let now = Key {
            os: os.into(),
            gpu: stamp.key.gpu.clone(),
            package: package.digest,
            app: app.into(),
        };
        if let Some(why) = now.change(&stamp.key) {
            return Err(format!("the archive is out of date and not opened: {why}"));
        }
        stamp.confirm(dir)?;
        Ok(Self {
            path: stamp.archive_path(dir),
            stamp,
        })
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

/// An open archive and the converted shaders that its pipelines are asked for with.
struct Source {
    archive: Retained<Obj<dyn MTL4Archive>>,
    libraries: Libraries,
}
// SAFETY: the archive may be used from any thread. The descriptions of the functions belong to no thread, but may not be
// used by two at once: a `Source` is always behind a `Mutex`.
unsafe impl Send for Source {}

impl Source {
    /// Never compiles: without the pipeline in the archive this is Metal's error.
    fn take(&self, entry: &Entry) -> Res<State> {
        match describe(entry, &self.libraries) {
            Descriptor::Compute(d) => self
                .archive
                .newComputePipelineStateWithDescriptor_error(&d)
                .map(State::Compute),
            Descriptor::Render(d) => self
                .archive
                .newRenderPipelineStateWithDescriptor_error(&d)
                .map(State::Render),
        }
        .map_err(|e| say(&e))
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
    let source = Source {
        libraries: Libraries::open(device, package)?,
        archive: device
            .newArchiveWithURL_error(&*file_url(path)?)
            .map_err(|e| say(&e))?,
    };
    for entry in &package.entries {
        autoreleasepool(|_| source.take(entry).map(drop)).map_err(|why| told(entry, &why))?;
    }
    Ok(())
}

/// Where a pipeline is listed, and the pipeline once it was taken out. It then stays for as long as the archive.
struct Slot {
    package: usize,
    entry: usize,
    state: OnceLock<State>,
}

/// A short name of a pipeline that stays the same when the archive is built again: 64-bit FNV-1a of its [`canonical`]
/// description. Two with one name do no harm: it only says what to take out early.
pub fn mark(desc: &PipelineDesc) -> u64 {
    mark_canonical(&canonical(desc))
}

/// Packages already validated each description's one spelling.
fn mark_canonical(desc: &PipelineDesc) -> u64 {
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
    desc.hash(&mut h);
    h.finish()
}

/// The two formats of 32-bit depth, `D32_FLOAT` and `D32_FLOAT_S8X24_UINT`. Metal 4 does not ask for the depth format and
/// the converted shaders only depend on whether there is one (`hn_shaders::state::Variant`), so both have the same
/// pipeline, and a list needs only one of them.
fn other_depth(desc: &PipelineDesc) -> Option<PipelineDesc> {
    let PipelineDesc::Render(r) = desc else {
        return None;
    };
    let mut r = r.clone();
    r.dsv_format = match r.dsv_format {
        40 => 20,
        20 => 40,
        _ => return None,
    };
    Some(PipelineDesc::Render(r))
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

pub struct Archive {
    pub lit_indirect: bool,
    /// One per archive: a small game has one, a large one several.
    packages: Vec<Package>,
    /// One for each package, or none if every pipeline was taken out.
    sources: Vec<Mutex<Source>>,
    slots: HashMap<PipelineDesc, Slot>,
    /// Package and entry number, and Metal's words.
    missing: Vec<(usize, usize, String)>,
    /// Hears of each pipeline that was not taken out ahead, once.
    told: OnceLock<Told>,
    pub total: Duration,
    pub longest: Duration,
}

impl Archive {
    /// Several confirmed archives, each with its package, as one, with every pipeline taken out.
    /// See [`folder`](crate::folder).
    pub fn open_all(device: &Device, shards: Vec<(Confirmed, Package)>) -> Res<Self> {
        Self::open(device, shards, |_| true)
    }

    /// The same for one map of a game: if the game has more than [`MOST_AHEAD`] pipelines, only those with these
    /// [`mark`]s are taken out now, the others on first use.
    pub fn open_for(
        device: &Device,
        shards: Vec<(Confirmed, Package)>,
        map: &HashSet<u64>,
    ) -> Res<Self> {
        let all: usize = shards.iter().map(|(_, p)| p.entries.len()).sum();
        Self::open(device, shards, |e| {
            all <= MOST_AHEAD || map.contains(&mark_canonical(&e.desc))
        })
    }

    fn open(
        device: &Device,
        shards: Vec<(Confirmed, Package)>,
        ahead: impl Fn(&Entry) -> bool,
    ) -> Res<Self> {
        prepare::now_playing();
        let gpu = gpu_name(device);
        if let Some((other, _)) = shards.iter().find(|(c, _)| c.stamp.key.gpu != gpu) {
            return Err(format!(
                "the archive was built for {}, not {gpu}, and is not opened",
                other.stamp.key.gpu
            ));
        }
        let mut slots = HashMap::with_capacity(shards.iter().map(|(_, p)| p.entries.len()).sum());
        for (package, (_, p)) in shards.iter().enumerate() {
            for (entry, e) in p.entries.iter().enumerate() {
                // Two pieces may have the same pipeline: the later one counts, and only that is taken out.
                slots.insert(
                    e.desc.clone(),
                    Slot {
                        package,
                        entry,
                        state: OnceLock::new(),
                    },
                );
            }
        }
        let lit_indirect = slots.get(&hn_shaders::lit_particles::expand()).is_some_and(|slot| {
            let p = &shards[slot.package].1;
            matches!(p.entries[slot.entry].recipe, hn_shaders::package::Recipe::Compute {function}
                if counts_corners(&p.functions[function as usize].library))
        });
        let mut made = Self {
            lit_indirect,
            packages: Vec::with_capacity(shards.len()),
            sources: Vec::with_capacity(shards.len()),
            slots,
            missing: vec![],
            told: OnceLock::new(),
            total: Duration::ZERO,
            longest: Duration::ZERO,
        };
        for (shard, (confirmed, mut package)) in shards.into_iter().enumerate() {
            autoreleasepool(|_| -> Res<()> {
                let source = Source {
                    libraries: Libraries::open(device, &package)?,
                    archive: device
                        .newArchiveWithURL_error(&*file_url(&confirmed.path)?)
                        .map_err(|e| format!("{}: {}", confirmed.path.display(), say(&e)))?,
                };
                for (i, entry) in package.entries.iter().enumerate() {
                    let slot = &made.slots[&entry.desc];
                    if (slot.package, slot.entry) != (shard, i) || !ahead(entry) {
                        continue;
                    }
                    let start = Instant::now();
                    let state = source.take(entry);
                    let took = start.elapsed();
                    made.total += took;
                    made.longest = made.longest.max(took);
                    match state {
                        Ok(state) => drop(slot.state.set(state)),
                        Err(why) => made.missing.push((shard, i, why)),
                    }
                }
                made.sources.push(Mutex::new(source));
                Ok(())
            })?;
            // Libraries::open handed Metal an independent copy. Keep only binding metadata.
            for f in &mut package.functions {
                f.library = Vec::new();
            }
            made.packages.push(package);
        }
        if made.ahead() + made.missing.len() == made.slots.len() {
            made.sources.clear();
        }
        Ok(made)
    }

    /// How many pipelines are out of the archive now.
    pub fn ahead(&self) -> usize {
        let taken = |s: &&Slot| s.state.get().is_some();
        self.slots.values().filter(taken).count()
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
        let mut looked = 0;
        let mut missing = vec![];
        for (n, source) in self.sources.iter().enumerate() {
            let source = source.lock().unwrap_or_else(PoisonError::into_inner);
            for (i, entry) in self.packages[n].entries.iter().enumerate() {
                let slot = &self.slots[&entry.desc];
                if (slot.package, slot.entry) != (n, i) || slot.state.get().is_some() {
                    continue;
                }
                looked += 1;
                if let Err(why) = autoreleasepool(|_| source.take(entry).map(drop)) {
                    missing.push(told(entry, &why));
                }
            }
        }
        match missing.is_empty() {
            true => Ok(looked),
            false => Err(not_built(&missing)),
        }
    }

    /// Names and reasons of the packages' pipelines that the archives do not have, of those that were asked for.
    pub fn missing(&self) -> impl Iterator<Item = (&Entry, &str)> {
        self.missing
            .iter()
            .map(|(p, i, why)| (&self.packages[*p].entries[*i], why.as_str()))
    }

    /// Before the menu: a missing pipeline ends the program, exit code 71, with the names and full descriptions of all.
    pub fn require_all(&self) {
        let all: Vec<String> = self.missing().map(|(e, why)| told(e, why)).collect();
        if !all.is_empty() {
            stop(EXIT_MISSING_PIPELINE, &not_built(&all));
        }
    }

    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// Every listed pipeline, in all packages.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.packages.iter().flat_map(|p| &p.entries)
    }

    fn slot(&self, desc: &PipelineDesc) -> Option<&Slot> {
        let desc = canonical(desc);
        self.slots
            .get(&desc)
            .or_else(|| self.slots.get(&other_depth(&desc)?))
    }

    /// The pipeline's entry, and the package whose functions its recipe counts in: how to bind for its shaders.
    pub fn entry(&self, desc: &PipelineDesc) -> Option<(&Package, &Entry)> {
        let slot = self.slot(desc)?;
        let package = &self.packages[slot.package];
        Some((package, &package.entries[slot.entry]))
    }

    fn state(&self, desc: &PipelineDesc) -> Option<&State> {
        let slot = self.slot(desc)?;
        if let Some(state) = slot.state.get() {
            return Some(state);
        }
        let entry = &self.packages[slot.package].entries[slot.entry];
        let source = self.sources.get(slot.package)?;
        let source = source.lock().unwrap_or_else(PoisonError::into_inner);
        // Another thread may have taken it out while this one waited.
        if slot.state.get().is_none() {
            match autoreleasepool(|_| source.take(entry)) {
                Ok(state) => drop(slot.state.set(state)),
                Err(why) => {
                    eprintln!("{}", told(entry, &why));
                    return None;
                }
            }
            if let Some(tell) = self.told.get() {
                tell(mark_canonical(&entry.desc));
            }
        }
        slot.state.get()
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
        self.slots.len() - self.missing.len()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use hn_abi::pipeline::{Blend, BlendTarget, DepthOutput, RenderDesc, ShaderId};
    use hn_shaders::{package::Function, package::Recipe, state::ColorState};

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

    #[test]
    fn depth_without_a_stencil_has_the_pipeline_of_depth_with_one() {
        assert_eq!(other_depth(&desc(40)), Some(desc(20)));
        assert_eq!(other_depth(&desc(20)), Some(desc(40)));
        // 24 bits have a bias of their own, and no depth another pixel shader.
        for dsv in [0, 45, 55] {
            assert_eq!(other_depth(&desc(dsv)), None);
        }
        // What reaches Metal is the same for both, by the same code that built the archives.
        let variant = |dsv| {
            let PipelineDesc::Render(r) = desc(dsv) else {
                unreachable!()
            };
            hn_shaders::state::pixel_variant(&r)
        };
        assert_eq!(variant(20), variant(40));
        assert_ne!(variant(0), variant(40));
    }
}

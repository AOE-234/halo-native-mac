//! A game's lists of pipelines, asked the way the app asks them, without Metal and without archives. Offline only:
//! `hn-build shorten` leaves out what no draw can be given, `hn-build finds` and `hn-build same` show that nothing is lost.
//!
//! The rules that make the lists spell out every mixture of blending and write masks. The app's look-up puts those together
//! that make no difference ([`plain`](crate::archive::plain)) and has one line in its table for each kind. Whatever has no
//! line is never taken out of an archive, so it need not be built. Who has one is asked of the [`Index`] itself, not worked
//! out a second time here.
use crate::{
    Res,
    archive::{listed, mark_of},
    folder,
    index::Index,
    sealed::Sealed,
    seen::Seen,
};
use hn_abi::pipeline::PipelineDesc;
use hn_shaders::{
    package::{Entry, Function, Package, Recipe, function_at, walk},
    state::canonical,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub struct Lists {
    index: Index,
    packages: Vec<Sealed>,
}

impl Lists {
    /// The packages of one folder, in the order in which the app has them.
    pub fn open(root: &Path) -> Res<Self> {
        let parts = folder::parts(root)?;
        let open = |(_, package): &(PathBuf, PathBuf)| Sealed::open(package, &Seen::default());
        Self::of(parts.iter().map(open).collect::<Res<_>>()?)
    }
    pub fn of(packages: Vec<Sealed>) -> Res<Self> {
        let index = Index::of(&packages.iter().collect::<Vec<_>>())?;
        Ok(Self { index, packages })
    }
    /// How many pipelines are listed, and how many of them a draw can be given.
    pub fn counts(&self) -> (usize, usize) {
        (self.index.listed(), self.index.len())
    }

    fn entry(&self, n: usize) -> Res<Entry> {
        listed(&self.index, |part| self.packages.get(part), n)
    }
    /// Whether the app finds this one under its own name. That one with another depth buffer would do does not count.
    pub fn has(&self, desc: &PipelineDesc) -> bool {
        let key = self.index.key(canonical(desc));
        self.index.find_key(&key, |n| self.entry(n)).is_some()
    }

    /// Each package with only what a draw can be given, and the shaders for that.
    pub fn shorter(&self) -> Res<Vec<Package>> {
        let mut kept = vec![vec![]; self.packages.len()];
        for n in 0..self.index.len() {
            let slot = self.index.slot(n);
            kept[slot.part].push(slot.place);
        }
        let short = |(package, kept): (&Sealed, &mut Vec<u32>)| {
            kept.sort_unstable();
            let mut places = vec![];
            walk(&package.file, |_, _, _| (), |place, _| places.push(place))?;
            let whole = package.read()?;
            let entries = places.iter().zip(whole.entries);
            let entries = entries.filter(|(place, _)| kept.binary_search(place).is_ok());
            only(whole.functions, entries.map(|(_, e)| e).collect())
        };
        self.packages.iter().zip(&mut kept).map(short).collect()
    }

    /// A map's [`mark`](crate::archive::mark) may name a spelling that was left out: the marks of what the app takes out for
    /// it. None if no pipeline has this mark.
    pub fn marks_now(&self, mark: u64) -> Res<Vec<u64>> {
        let now = |n| Ok(mark_of(&self.entry(n)?.desc));
        self.index.marked(mark).map(now).collect()
    }

    /// Whether the app gets from `other` what it gets from this one, for every description there could be, listed or not:
    /// the names that a description is looked up by are made from the same table of what pixel shaders write, both have the
    /// same names, and behind each is the same pipeline with the same shaders, byte for byte. How many that are.
    pub fn answers_like(&self, other: &Self) -> Res<usize> {
        if !self.index.names_like(&other.index) {
            return Err("the tables of what the pixel shaders write are not the same".into());
        }
        let mut wrong = vec![];
        for n in 0..self.index.len() {
            let one = self.entry(n)?;
            let key = self.index.key(one.desc.clone());
            let Some(m) = other.index.find_key(&key, |m| other.entry(m)) else {
                wrong.push(format!("gone: {}: {:?}", one.names.join(", "), one.desc));
                continue;
            };
            let two = other.entry(m)?;
            let depth = |of: &Self, n| of.index.slot(n).own_depth;
            if one.desc != two.desc
                || depth(self, n) != depth(other, m)
                || self.made_of(n, &one)? != other.made_of(m, &two)?
            {
                wrong.push(format!("another one: {}", one.names.join(", ")));
            }
        }
        if self.index.len() != other.index.len() {
            let (one, two) = (self.index.len(), other.index.len());
            wrong.push(format!("{one} different pipelines here, {two} there"));
        }
        match wrong.is_empty() {
            true => Ok(self.index.len()),
            false => {
                wrong.truncate(20);
                Err(wrong.join("\n  "))
            }
        }
    }

    /// The recipe without the numbers of its shaders, and the shaders themselves.
    fn made_of(&self, n: usize, entry: &Entry) -> Res<(Recipe, Vec<Shader<'_>>)> {
        let part = self.index.slot(n).part;
        let mut recipe = entry.recipe.clone();
        let mut made = vec![];
        for f in functions(&mut recipe) {
            let place = self.index.function(part, *f);
            let place = place.ok_or("a shader that is not in the package")?;
            made.push(function_at(&self.packages[part].file, place)?);
            *f = 0;
        }
        Ok((recipe, made))
    }
}

/// What is said of a converted shader, and the shader.
type Shader<'a> = (Function, &'a [u8]);

fn functions(recipe: &mut Recipe) -> impl Iterator<Item = &mut u32> {
    let (first, second) = match recipe {
        Recipe::Compute { function } => (function, None),
        Recipe::Render {
            vertex, fragment, ..
        } => (vertex, fragment.as_mut()),
    };
    std::iter::once(first).chain(second)
}

/// A package of these pipelines, without the shaders that none of them needs.
fn only(all: Vec<Function>, mut entries: Vec<Entry>) -> Res<Package> {
    let mut used = BTreeMap::new();
    for e in &mut entries {
        functions(&mut e.recipe).for_each(|f| *used.entry(*f).or_default() = 0);
    }
    used.values_mut().zip(0..).for_each(|(new, n)| *new = n);
    for e in &mut entries {
        functions(&mut e.recipe).for_each(|f| *f = used[f]);
    }
    let all = all.into_iter().zip(0..);
    let kept = all.filter(|(_, n)| used.contains_key(n)).map(|(f, _)| f);
    Package::new(kept.collect(), entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{mark, tests::package};

    /// The package of the tests with a second shader, which only its last pipeline uses.
    fn two_shaders(depths: &[u32]) -> Package {
        let Package {
            mut functions,
            mut entries,
            ..
        } = package(depths);
        let mut more = functions[0].clone();
        (more.name, more.library) = ("w".into(), vec![1]);
        functions.push(more);
        let last = entries.last_mut().unwrap();
        super::functions(&mut last.recipe).for_each(|f| *f = 1);
        Package::new(functions, entries).unwrap()
    }
    fn lists(all: &[&Package]) -> Lists {
        Lists::of(all.iter().map(|p| Sealed::from((*p).clone())).collect()).unwrap()
    }
    /// The same draw with the blending that was left from the one before. It has no pixel shader, so that says nothing.
    fn left_over(mut p: Package, write_mask: u32) -> Package {
        for e in &mut p.entries {
            if let PipelineDesc::Render(r) = &mut e.desc {
                r.blend.targets[0].write_mask = write_mask;
            }
        }
        Package::new(p.functions, p.entries).unwrap()
    }

    #[test]
    fn what_no_draw_can_be_given_is_left_out_and_nothing_else() {
        // 20 and 40 are listed twice, in two spellings. The later one is the one that the app takes.
        let (first, second) = (
            two_shaders(&[0, 40, 20]),
            left_over(package(&[20, 40, 55]), 7),
        );
        let old = lists(&[&first, &second]);
        assert_eq!(old.counts(), (6, 4));
        let short = old.shorter().unwrap();
        assert_eq!([short[0].entries.len(), short[1].entries.len()], [1, 3]);
        assert_eq!(short[0].functions, first.functions[..1], "w is not needed");
        let new = lists(&[&short[0], &short[1]]);
        assert_eq!(new.counts(), (4, 4));
        assert_eq!(old.answers_like(&new), Ok(4));
        assert_eq!(new.answers_like(&old), Ok(4));
        for e in first.entries.iter().chain(&second.entries) {
            assert!(new.has(&e.desc), "{:?}", e.desc);
            // A map's list may have the mark of either spelling.
            let now = old.marks_now(mark(&e.desc)).unwrap();
            assert_eq!(new.marks_now(now[0]).unwrap(), now);
        }
        assert_eq!(new.marks_now(mark(&first.entries[2].desc)), Ok(vec![]));
        assert!(!new.has(&package(&[45]).entries[0].desc));
        // Short is short: once more changes nothing.
        assert_eq!(new.shorter().unwrap(), short);
    }

    #[test]
    fn one_pipeline_less_or_another_shader_is_noticed() {
        let whole = package(&[0, 20]);
        let old = lists(&[&whole]);
        let less = |new: &Package| old.answers_like(&lists(&[new])).unwrap_err();
        assert!(less(&package(&[0])).contains("gone: depth-20"));
        let mut other = whole.clone();
        other.functions[0].library = vec![1];
        let other = Package::new(other.functions, other.entries).unwrap();
        assert!(less(&other).contains("another one: depth-0"));
        assert!(less(&package(&[0, 20, 40])).contains("2 different pipelines here, 3 there"));
    }
}

//! Which rules a map or a layout can be played with, from the games' own files, so that the lobby offers no match that the
//! game refuses with "map and game incompatible".
//!
//! Halo: Reach, Halo 4 and Halo 2: Anniversary's multiplayer ask this before every match, all three in the same way
//! (haloreach.dll 0x18017b3a0, halo4.dll 0x180238610, groundhog.dll 0x180237748). The other games never do.
//! * The map knows every type of object that the rule uses.
//! * A map as it comes: the rule's own list of maps allows it.
//! * A layout: for each label that the rule must have, at least one object that lies there carries it.
//!
//! What cannot be read is taken as playable. The lobby then says so if the game refuses ([`refusal`]).
use crate::{Level, Rule};
use std::{
    collections::{BTreeSet, HashMap},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    thread,
};

mod bits;
mod layouts;
mod rules;
use bits::*;
use layouts::layout_facts;
use rules::rule_facts;

/// How one game writes its files: the numbers that differ.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Reach,
    Halo4,
    Groundhog,
}
use Way::*;
impl Way {
    fn of(game: &str) -> Option<Self> {
        Some(match game {
            "haloreach" => Reach,
            "halo4" => Halo4,
            "groundhog" => Groundhog,
            _ => return None,
        })
    }
}

type Types = [u32; 64];
type Named<T> = HashMap<(String, String), T>;

/// A label that a rule must find on the map, with a team or a number if it asks for one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Need {
    label: String,
    team: Option<i32>,
    number: Option<i32>,
}
#[derive(Debug)]
struct RuleFacts {
    /// The maps of the list, by the number in the map's own file, and whether they are the only ones or the forbidden ones.
    maps: Vec<i32>,
    only_these: bool,
    needs: Vec<Need>,
    types: Types,
}
/// An object of a layout that carries a label. Team and number only count for some.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Mark {
    label: String,
    place: Option<(i32, i32)>,
}
#[derive(Debug, Clone)]
struct LayoutFacts {
    map: i32,
    /// The game takes it for the map as it comes, and asks the rule's list instead of the objects.
    untouched: bool,
    marks: BTreeSet<Mark>,
}

/// What the files of a collection say. Read once at the start; the players' own layouts when they are asked for.
#[derive(Debug, Default)]
pub struct Fits {
    rules: Named<RuleFacts>,
    layouts: Named<LayoutFacts>,
    maps: HashMap<(String, i32), Types>,
    private: PathBuf,
    /// A layout of our own is never written over, so once is enough.
    own: Mutex<HashMap<String, Option<LayoutFacts>>>,
}
impl PartialEq for Fits {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Eq for Fits {}

enum Fact {
    Rule(RuleFacts),
    Layout(LayoutFacts),
    Map(i32, Types),
}

impl Fits {
    /// Reads the files of these games. `private` is the folder with our own layouts.
    pub fn read<'a>(
        collection: &Path,
        private: &Path,
        games: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let mut files = Vec::new();
        for game in games {
            let Some(way) = Way::of(game) else { continue };
            for (folder, ending) in [
                ("game_variants", "bin"),
                ("hopper_game_variants", "bin"),
                ("map_variants", "mvar"),
                ("hopper_map_variants", "mvar"),
                ("maps/info", "mapinfo"),
            ] {
                let there = std::fs::read_dir(collection.join(game).join(folder));
                for item in there.into_iter().flatten().flatten() {
                    let path = item.path();
                    if path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case(ending))
                    {
                        let name = item.file_name().to_string_lossy().into_owned();
                        files.push((way, game.to_owned(), format!("{folder}/{name}"), path));
                    }
                }
            }
        }
        let next = AtomicUsize::new(0);
        let work = || {
            let mut found = Vec::new();
            while let Some((way, game, name, path)) = files.get(next.fetch_add(1, Relaxed)) {
                let bytes = if name.ends_with("info") {
                    beginning(path)
                } else {
                    std::fs::read(path)
                };
                if let Some(fact) = bytes.ok().and_then(|b| read(*way, name, &b)) {
                    found.push((game, name, fact));
                }
            }
            found
        };
        let count = thread::available_parallelism().map_or(4, |n| n.get().min(8));
        let found: Vec<_> = thread::scope(|s| {
            let all: Vec<_> = (0..count).map(|_| s.spawn(work)).collect();
            all.into_iter()
                .flat_map(|t| t.join().unwrap_or_default())
                .collect()
        });
        let mut this = Self {
            private: private.to_owned(),
            ..Self::default()
        };
        for (game, name, fact) in found {
            // As a game list may write a name in other letters than the disk does.
            let key = (game.clone(), name.to_ascii_lowercase());
            match fact {
                Fact::Rule(rule) => drop(this.rules.insert(key, rule)),
                Fact::Layout(layout) => drop(this.layouts.insert(key, layout)),
                Fact::Map(number, types) => drop(this.maps.insert((key.0, number), types)),
            }
        }
        this
    }

    /// How many rules, layouts and maps could be read.
    pub fn known(&self) -> (usize, usize, usize) {
        (self.rules.len(), self.layouts.len(), self.maps.len())
    }

    /// Does the game play this rule on this map with this layout? `""` is the map as it comes.
    pub fn plays(&self, game: &str, rule: &Rule, level: &Level, layout: &str) -> bool {
        let Some(way) = Way::of(game) else {
            return true;
        };
        let key = |file: &str| (game.to_owned(), file.to_ascii_lowercase());
        let Some(rule) = self.rules.get(&key(&rule.file)) else {
            return true;
        };
        if layout.starts_with("Creations/") {
            let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
            let facts = own.entry(layout.to_owned()).or_insert_with(|| {
                let bytes = std::fs::read(self.private.join(layout)).ok()?;
                layout_facts(way, &bytes)
            });
            return facts
                .as_ref()
                .is_none_or(|facts| self.fits(game, rule, facts));
        }
        if !layout.is_empty() {
            let facts = self.layouts.get(&key(layout));
            return facts.is_none_or(|facts| self.fits(game, rule, facts));
        }
        // The map's own number stands in every layout that was made on it.
        let map = level
            .layouts
            .iter()
            .find_map(|l| self.layouts.get(&key(&l.file)))
            .map(|facts| facts.map);
        map.is_none_or(|map| {
            let as_it_comes = LayoutFacts {
                map,
                untouched: true,
                marks: BTreeSet::new(),
            };
            self.fits(game, rule, &as_it_comes)
        })
    }
    fn fits(&self, game: &str, rule: &RuleFacts, layout: &LayoutFacts) -> bool {
        let known = self.maps.get(&(game.to_owned(), layout.map));
        if known.is_some_and(|known| {
            rule.types
                .iter()
                .zip(known)
                .any(|(uses, has)| uses & !has != 0)
        }) {
            return false;
        }
        if layout.untouched {
            return rule.maps.contains(&layout.map) == rule.only_these;
        }
        rule.needs.iter().all(|need| {
            layout.marks.iter().any(|mark| {
                mark.label == need.label
                    && mark.place.is_none_or(|(team, number)| {
                        need.team.is_none_or(|t| t == 9 || t == team)
                            && need.number.is_none_or(|n| n == number)
                    })
            })
        })
    }
}

/// Is this why a match ended? It is the game's own sentence for it.
pub fn refusal(why: &str) -> bool {
    why.contains("map and game incompatible")
}

/// All that is asked of a map's description, which is long.
fn beginning(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path)?;
    file.take(0x1898).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn read(way: Way, name: &str, bytes: &[u8]) -> Option<Fact> {
    Some(match name.rsplit_once('.')?.1 {
        "mvar" => Fact::Layout(layout_facts(way, bytes)?),
        "mapinfo" => {
            let at = if way == Reach { 0x1158 } else { 0x1798 };
            let mut types = [0; 64];
            for (i, word) in types.iter_mut().enumerate() {
                *word = word_at(bytes, at + 4 * i)?;
            }
            Fact::Map(word_at(bytes, 0x3c)? as i32, types)
        }
        _ => Fact::Rule(rule_facts(way, bytes)?),
    })
}

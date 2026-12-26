//! Checks against the user's own game files, which are never in Git and only read here. `checks/P2.3.zsh` runs these and says
//! where the files are.
use hn_h3::{files, group, listing, maps::MAPS, menu::Menu, presets};
use hn_mcc::{BLOCK_SIZE, Table, options};
use std::{collections::BTreeSet, path::PathBuf};

fn path(variable: &str) -> PathBuf {
    std::env::var_os(variable)
        .unwrap_or_else(|| panic!("{variable} is not set"))
        .into()
}

/// `halo3.dll` as it lies in the file.
struct Dll(Vec<u8>);
impl Dll {
    fn open() -> Self {
        let file = files::ENGINE.verify(&path("HN_COLLECTION")).unwrap();
        Self(std::fs::read(file).unwrap())
    }
    fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.0[at..at + 4].try_into().unwrap())
    }
    /// The bytes at an offset of the loaded image, and the name of their section.
    fn at(&self, rva: u32) -> (&[u8], &[u8]) {
        let pe = self.u32(0x3c) as usize;
        let count = usize::from(self.0[pe + 6]);
        let first = pe + 24 + usize::from(self.0[pe + 20]) + 256 * usize::from(self.0[pe + 21]);
        for section in (0..count).map(|n| first + 40 * n) {
            let (start, size, place) = (
                self.u32(section + 12),
                self.u32(section + 16),
                self.u32(section + 20),
            );
            if (start..start + size).contains(&rva) {
                return (
                    &self.0[(place + rva - start) as usize..],
                    &self.0[section..section + 8],
                );
            }
        }
        panic!("{rva:#x} is not in the file")
    }
}

#[test]
#[ignore = "needs the user's game files"]
fn the_engine_and_its_companions_are_the_right_ones() {
    assert_eq!(files::verify_all(&path("HN_COLLECTION")).unwrap().len(), 6);
}

#[test]
#[ignore = "needs the user's game files"]
fn the_places_in_the_engine_are_what_we_say() {
    let dll = Dll::open();
    assert!(dll.at(group::PLACE).0.starts_with(&group::STARTS_WITH));
    for (kind, table) in listing::CLASS_TABLES {
        let (bytes, section) = dll.at(table);
        assert!(section.starts_with(b".rdata"));
        let function = u64::from_le_bytes(bytes[..8].try_into().unwrap()) - 0x1_8000_0000;
        assert!(
            dll.at(function as u32).1.starts_with(b".text"),
            "kind {kind}"
        );
    }
}

#[test]
#[ignore = "needs the user's game files"]
fn the_list_of_716_files_can_be_compared() {
    let text = std::fs::read_to_string(path("HN_LISTING")).unwrap();
    let rows = listing::read(&text).unwrap();
    // Read and written again, it is the same to the byte.
    let again: String = rows.iter().map(|r| r.line() + "\n").collect();
    assert!(again == text);
    let rules = rows.iter().filter(|r| r.file.ends_with(".bin")).count();
    assert_eq!((rows.len(), rules), (listing::FILES, 383));
    // Every file is there, in the order we read them.
    let folder = path("HN_COLLECTION").join("halo3");
    assert!(rows.iter().all(|r| folder.join(&r.file).is_file()));

    // As our engine will give them: the same tables at another address.
    let here = 0x5A00_0000_0000u64;
    let moved: Vec<_> = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            if r.file.ends_with(".bin") {
                let address = u64::from_le_bytes(r.start[4..12].try_into().unwrap());
                let address = address - listing::LISTED_AT + here;
                r.start[4..12].copy_from_slice(&address.to_le_bytes());
            }
            r
        })
        .collect();
    let theirs = (&rows[..], listing::LISTED_AT);
    assert_eq!(listing::differences((&moved, here), theirs), [""; 0]);

    // Each kind of difference is found, once.
    type Row = hn_mcc::CatalogueRow;
    let changes: [fn(&mut Row); 6] = [
        |r| r.file.push('x'),
        |r| r.kind += 1,
        |r| r.title.push(' '),
        |r| r.description.clear(),
        |r| r.start[5] ^= 0x10,
        |r| r.start[47] ^= 1,
    ];
    for (n, change) in changes.iter().enumerate() {
        let mut bad = moved.clone();
        change(&mut bad[n]);
        assert_eq!(
            listing::differences((&bad, here), theirs).len(),
            1,
            "change {n}"
        );
    }
    assert!(!listing::differences((&moved[1..], here), theirs).is_empty());
}

#[test]
#[ignore = "needs the user's game files"]
fn every_choice_of_the_menu_gives_good_start_options() {
    let menu = Menu::read(&path("HN_MENU")).unwrap();
    let folder = path("HN_COLLECTION").join("halo3");
    assert!(
        MAPS.iter()
            .all(|m| folder.join("maps").join(m.file).is_file())
    );
    let (mut rules, mut layouts, mut places) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut choices = 0;
    for mode in &menu.modes {
        for rule in &mode.rules {
            for level in mode.maps.iter().filter(|level| rule.fits(level)) {
                let own = rule.takes_original(level).then_some(None);
                let files = level.layouts.iter().filter(|l| rule.takes(l)).map(Some);
                for layout in own.into_iter().chain(files) {
                    let o = mode.options(rule, level, layout, 2, 1).unwrap();
                    let teams = rule.team.then(Vec::new);
                    let table = Table {
                        teams,
                        ..Default::default()
                    };
                    options::check(&hn_h3::RULES, &o, &table).unwrap();
                    choices += 1;
                    places.insert(o.map);
                    rules.extend(o.variant);
                    layouts.extend(o.layout);
                }
            }
        }
    }
    // What docs/plan.md counts for the coverage run: 328 rule sets, 329 layouts, 27 maps and 9 missions.
    assert_eq!((rules.len(), layouts.len(), places.len()), (328, 329, 36));
    assert_eq!(places, MAPS.iter().map(|m| m.id).collect());
    assert!(
        rules
            .iter()
            .chain(&layouts)
            .all(|file| folder.join(file).is_file())
    );
    println!("{choices} choices of rules, map and layout");
    let slayer = menu.mode("slayer").unwrap();
    assert!(
        slayer
            .options(
                &slayer.rules[0],
                &slayer.maps[0],
                Some(&hn_h3::menu::Layout {
                    name: String::new(),
                    file: "x".into()
                }),
                2,
                1
            )
            .is_err()
    );
}

/// The referee's recordings hold the engine's writable memory, from this offset on, and in it the engine's own copy of
/// the start options that the original host gave it.
const RECORDED_FROM: usize = 0x8d_0000;
const COPY_AT: usize = 0xb1_8870;

#[test]
#[ignore = "needs a recording of the original"]
fn the_block_of_a_recorded_match_is_ours() {
    let memory = std::fs::read(path("HN_RECORDED_ENGINE")).unwrap();
    let recorded = &memory[COPY_AT - RECORDED_FROM..][..BLOCK_SIZE];
    let (o, t) = presets::guardian_2p();
    let ours = options::header(&hn_h3::RULES, &o, &t, o.seed.unwrap());
    if let Some(at) = (0..ours.len()).find(|&i| ours[i] != recorded[i]) {
        panic!(
            "byte {at:#x} is {:#x}, recorded was {:#x}",
            ours[at], recorded[at]
        );
    }

    // The rest is the engine's. Its first 48 bytes are in the list of 716 files, with the same class table.
    let text = std::fs::read_to_string(path("HN_LISTING")).unwrap();
    let rows = listing::read(&text).unwrap();
    let file = o.variant.unwrap();
    let row = rows.iter().find(|r| r.file == file).unwrap();
    let start = &recorded[ours.len()..][..48];
    assert!(start[..4] == row.start[..4] && start[12..] == row.start[12..]);
    let table = u64::from_le_bytes(start[4..12].try_into().unwrap());
    let rva = listing::CLASS_TABLES
        .iter()
        .find(|(kind, _)| *kind == row.kind)
        .unwrap()
        .1;
    assert_eq!(
        (table - u64::from(rva)) % 0x1_0000,
        0,
        "an image starts on a 64 KiB line"
    );
}

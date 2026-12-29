//! The player's real game list against the player's real files. Everything of theirs is only read.
mod common;
use common::*;
use hn_menu::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

/// Every rule and layout file the menu can choose, as `game/file`.
fn chosen_files(game: &Title) -> (BTreeSet<&str>, BTreeSet<&str>) {
    let rules = game.modes.iter().flat_map(|m| &m.rules);
    let layouts = game.modes.iter().flat_map(|m| &m.maps);
    let layouts = layouts.flat_map(|l| &l.layouts).map(|l| l.file.as_str());
    let wanted = rules.clone().map(|r| r.layout.as_str());
    (
        rules
            .map(|r| r.file.as_str())
            .filter(|f| !f.is_empty())
            .collect(),
        layouts.chain(wanted).filter(|f| !f.is_empty()).collect(),
    )
}
fn columns(name: &str) -> Vec<Vec<String>> {
    let bytes = fs::read(halo().join("work/catalog").join(name)).unwrap();
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect()
}

#[test]
fn all_seven_games_load_with_no_file_missing() {
    let data = data();
    let maps = columns("curation/maps.tsv");
    let mut table = BTreeMap::new();
    for game in &data.games {
        let folder = collection().join(&game.id);
        let (rules, layouts) = chosen_files(game);
        // What the engine itself read and accepted.
        let engine: BTreeSet<_> = columns(&format!("{}.tsv", game.id))
            .into_iter()
            .map(|row| row[0].clone())
            .collect();
        for file in rules.iter().chain(&layouts) {
            assert!(engine.contains(*file), "{} does not know {file}", game.id);
            let size = fs::metadata(folder.join(file)).map_or(0, |m| m.len());
            assert!(size > 0, "missing: {}/{file}", game.id);
        }
        assert!(folder.join(format!("{}.dll", game.id)).is_file());
        // Each map and starting point has its own large file.
        let mut fields = BTreeSet::new();
        let mut missions = BTreeSet::new();
        for mode in &game.modes {
            for level in &mode.maps {
                let row = maps.iter().find(|r| {
                    r[0] == game.id
                        && r[1] == level.id.to_string()
                        && r[2] == level.insertion.max(0).to_string()
                        && r[5] == "included"
                });
                let row = row.unwrap_or_else(|| panic!("{} {}", game.id, level.key));
                assert!(folder.join(&row[4]).is_file(), "missing: {}", row[4]);
                match mode.mode {
                    1 => missions.insert(&level.key),
                    3 => fields.insert(&level.key),
                    _ => false,
                };
            }
        }
        let versus = game.modes.iter().filter(|m| m.mode == 3).count();
        table.insert(
            game.id.as_str(),
            [
                versus,
                fields.len(),
                missions.len(),
                rules.len(),
                layouts.len(),
            ],
        );
    }
    println!("game: modes, maps, missions, rules, layouts\n{table:#?}");
    // Halo 3: 15 modes, 27 maps, 9 missions, 328 rules, 329 layouts (docs/plan.md, M5).
    assert_eq!(table["halo3"], [15, 27, 9, 328, 329]);
    assert_eq!(
        table,
        BTreeMap::from([
            ("groundhog", [14, 10, 0, 190, 51]),
            ("halo1", [7, 19, 10, 155, 0]),
            ("halo2", [7, 25, 13, 189, 0]),
            ("halo3", [15, 27, 9, 328, 329]),
            ("halo3odst", [0, 0, 9, 26, 0]),
            ("halo4", [12, 25, 8, 204, 388]),
            ("haloreach", [18, 20, 10, 418, 266]),
        ])
    );
}

/// Every choice in the menu makes a request that is accepted and survives JSON. One test for each number of players, so
/// that they run side by side. Returns how many there were, and how many of them were Halo 3's.
fn every_choice(seats: usize) -> [usize; 2] {
    let scratch = Scratch::new(&format!("every-{seats}"));
    let places = scratch.places();
    let mut p = plan();
    p.expanded(true);
    p.set_party_size(seats);
    let mut made = [0; 2];
    for game in 0..p.data.games.len() {
        p.change_title(game);
        let full = p.game().id == "halo3";
        for mode in 0..p.game().modes.len() {
            p.change_mode(mode);
            for rule in 0..p.rules.len() {
                p.change_rule(rule);
                // Reach's Firefight against each other is the one choice that is not there for one player.
                if seats == 1 && p.mode().id == "firefight" && p.rule().name == "Versus" {
                    assert!(launch(&p, 1, &places).is_err());
                    continue;
                }
                for map in 0..p.maps.len() {
                    p.change_map(map);
                    // All layouts of Halo 3. Elsewhere the first and last of each map; their files are all checked
                    // above.
                    let last = p.layouts.len() - 1;
                    let mut some: Vec<_> = if full {
                        (0..=last).collect()
                    } else {
                        vec![0, last]
                    };
                    some.dedup();
                    for layout in some {
                        p.change_layout(layout);
                        let r = launch(&p, seats, &places)
                            .unwrap_or_else(|e| panic!("{:?} {seats}: {e}", p.saved()));
                        let o = r.match_options().unwrap();
                        assert_eq!(
                            (o.mode, o.map, o.players as usize, o.insertion, o.mission),
                            (
                                p.mode().mode,
                                p.level().id,
                                seats,
                                p.level().insertion.max(0),
                                p.rule().mission.max(-1)
                            )
                        );
                        assert_eq!(o.variant.unwrap_or_default(), p.rule().file);
                        assert_eq!(o.layout.unwrap_or_default(), p.layout().file);
                        made[0] += 1;
                        made[1] += usize::from(full);
                    }
                }
                // Through JSON once for each rule set.
                let r = launch(&p, seats, &places).unwrap();
                let again = LaunchRequest::from_json(&r.to_json().unwrap()).unwrap();
                assert_eq!(again, r);
            }
        }
    }
    println!(
        "{seats} players: {} requests, {} of them Halo 3",
        made[0], made[1]
    );
    made
}
#[test]
fn every_choice_for_one_player() {
    // Halo Couch had 9 here, the missions. Forge and the versus maps are open to one player now.
    assert!(every_choice(1)[1] > 90_000);
}
#[test]
fn every_choice_for_two_players() {
    assert!(every_choice(2)[1] > 90_000);
}
#[test]
fn every_choice_for_three_players() {
    assert!(every_choice(3)[1] > 90_000);
}
#[test]
fn every_choice_for_four_players() {
    assert!(every_choice(4)[1] > 90_000);
}

/// The collection's own file has the same skulls, in the same order, for the same games.
#[test]
fn skulls_are_those_of_the_collection() {
    let bytes = fs::read(collection().join("Data/careerdb/careerdb.xml")).unwrap();
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    while let Some(from) = text.find("<!--") {
        let to = text[from..].find("-->").unwrap() + from + 3;
        text.replace_range(from..to, "");
    }
    let mut lists = Vec::new();
    for part in text.split("<Skulls>").skip(1) {
        let list = part.split("</Skulls>").next().unwrap();
        let ids = list.split("\"_skull_").skip(1);
        let ids: Vec<_> = ids.map(|s| s.split('"').next().unwrap()).collect();
        lists.push(ids);
    }
    let bits = |ids: &[&str]| {
        ids.iter()
            .map(|id| 1 << SKULLS.iter().position(|s| s.id == *id).unwrap())
            .fold(0u64, |all, bit| all | bit)
    };
    let games = [
        "halo1",
        "halo2",
        "",
        "halo3",
        "halo3odst",
        "haloreach",
        "halo4",
    ];
    assert_eq!(lists.len(), games.len() + 1);
    for (game, ids) in games.iter().zip(&lists) {
        // Halo 2 Anniversary's multiplayer has a list too, but no campaign.
        if !game.is_empty() {
            assert_eq!(bits(ids), skulls_of(game), "{game}");
        }
    }
    let all: Vec<_> = SKULLS.iter().map(|s| s.id).collect();
    assert_eq!(lists.last().unwrap(), &all, "names and order");
}

#[test]
fn damaged_requests_are_refused() {
    let scratch = Scratch::new("damaged");
    let places = scratch.places();
    let mut p = plan();
    let good = launch(&p, 2, &places).unwrap();
    type Damage = fn(&mut LaunchRequest);
    let damage: [(&str, Damage); 15] = [
        ("game", |r| r.game = "halo5".into()),
        ("nobody", |r| r.players.clear()),
        ("one controller twice", |r| r.players[1].controller = 0),
        ("half the teams", |r| r.players[1].team = Some(1)),
        ("split screen", |r| r.players[1].view = r.players[0].view),
        ("map", |r| r.map = Some(231)),
        ("no map", |r| r.map = None),
        ("mode", |r| r.mode = Some(4)),
        ("no rules", |r| r.variant = None),
        ("rules elsewhere", |r| {
            r.variant = Some("../halo4/x.bin".into())
        }),
        ("another map's layout", |r| {
            r.layout = Some("Creations/halo3-1-2-3.mvar".into())
        }),
        ("skulls in a match", |r| r.skulls = 1 << 18),
        ("volume", |r| r.volume = Some(0)),
        ("a saved game in a match", |r| {
            r.resume = Some(r.private.join("Saved games/halo3-81.save"))
        }),
        ("a film as well", |r| {
            r.film = Some(r.private.join("a.film"))
        }),
    ];
    for (what, change) in damage {
        let mut bad = good.clone();
        change(&mut bad);
        assert!(bad.check().is_err(), "{what}");
        assert!(LaunchRequest::from_json(&bad.to_json().unwrap()).is_err());
    }
    assert!(LaunchRequest::from_json("{}").is_err());
    let mut gone = good.clone();
    gone.variant = Some("game_variants/not_there.bin".into());
    assert!(gone.check().is_ok() && gone.check_files(&places).is_err());
    gone = good.clone();
    gone.private = "/tmp".into();
    assert!(gone.check_files(&places).is_err());
    // A film needs its place in the private folder.
    let film = |file: &str| Film {
        game: "halo3".into(),
        name: String::new(),
        file: file.into(),
    };
    p.options.fov = 90;
    for bad in ["/etc/hosts", "relative.film"] {
        assert!(LaunchRequest::for_film(&film(bad), &p.options, &[0], &places, SCREEN).is_err());
    }
}

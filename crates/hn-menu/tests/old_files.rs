//! What the app of 26 December 2026 (5f4b7ff) wrote is still read, with every value in it. `old_files/` has one made-up
//! example of each file. A new field without a default would throw away the players' settings, or hide the missions they
//! can go on with, and nobody would see it before an update. **Never change an example to make this pass**: whoever
//! changes the form of a file adds one more.
mod common;
use common::*;
use hn_menu::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;

const LOBBY: &str = include_str!("old_files/Lobby.json");
const SEATS: &str = include_str!("old_files/Seats.json");
const NOTE: &str = include_str!("old_files/halo3-70.json");
const MATCH: &str = include_str!("old_files/Match.json");

fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}
/// Every value of the old file is in what was read, under the same name. More may be there.
fn kept(old: &Value, read: &impl Serialize, at: &str) {
    let read = serde_json::to_value(read).unwrap();
    match old {
        Value::Object(fields) => {
            for (name, value) in fields {
                kept(value, &read[name], &format!("{at}/{name}"));
            }
        }
        Value::Array(items) => {
            assert_eq!(read.as_array().map(Vec::len), Some(items.len()), "{at}");
            for (i, value) in items.iter().enumerate() {
                kept(value, &read[i], &format!("{at}/{i}"));
            }
        }
        value => assert_eq!(&read, value, "{at}"),
    }
}
/// The settings in this file, and what is said about them.
fn recalled(scratch: &Scratch, text: &str) -> (Memory, Option<String>) {
    let places = scratch.places();
    fs::write(places.private().join("Lobby.json"), text).unwrap();
    places.recall()
}
fn all_kept(old: &Value, memory: &Memory) {
    kept(&old["options"], &memory.options, "options");
    kept(&old["selection"], &memory.selection, "selection");
    kept(&old["games"], &memory.games, "games");
    kept(&old["shelves"], &memory.shelves, "shelves");
    kept(&old["setUp"], &memory.set_up, "setUp");
}

#[test]
fn the_settings_of_an_older_app_are_kept() {
    let scratch = Scratch::new("old-settings");
    let (memory, trouble) = recalled(&scratch, LOBBY);
    assert_eq!(trouble, None);
    let old = value(LOBBY);
    let names: Vec<_> = old.as_object().unwrap().keys().collect();
    assert_eq!(
        names,
        ["games", "options", "selection", "setUp", "shelves"],
        "`all_kept` looks at these"
    );
    all_kept(&old, &memory);
    // The first ones had only these two.
    let first = json!({"options": old["options"], "selection": old["selection"]});
    let (memory, trouble) = recalled(&scratch, &first.to_string());
    assert_eq!(trouble, None);
    kept(&old["options"], &memory.options, "options");
    kept(&old["selection"], &memory.selection, "selection");
}

#[test]
fn a_mission_that_an_older_app_saved_can_be_gone_on_with() {
    let scratch = Scratch::new("old-note");
    let places = scratch.places();
    let save = places.saved_game("halo3-70");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(save.with_extension("json"), NOTE).unwrap();
    fs::write(&save, "a checkpoint").unwrap();
    let found = places.progress();
    assert_eq!(found.len(), 1, "Continue does not offer it");
    kept(&value(NOTE), &found[0], "note");
}

/// The other way round, after a step back to the app of 26 December: these are its fields, with its words for them.
#[test]
fn the_older_app_reads_what_this_one_notes() {
    #[derive(Debug, PartialEq, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Old {
        game: String,
        map: i32,
        insertion: i32,
        mission: i32,
        players: usize,
        difficulty: i32,
        skulls: u64,
        #[serde(default)]
        finished: bool,
    }
    let scratch = Scratch::new("new-note");
    let places = scratch.places();
    let note: Progress = serde_json::from_str(NOTE).unwrap();
    let mut run = Checkpoints::new(places.clone(), note.name(), Some(note), None);
    let time = std::time::Duration::from_secs(100);
    let save = run.keep(b"a checkpoint", time).unwrap();
    run.finish().unwrap();
    let new = fs::read_to_string(save.with_extension("json")).unwrap();
    assert_eq!(value(&new)["played"], 100);
    let read: Old = serde_json::from_str(&new).unwrap();
    assert!(read.finished);
    let old: Old = serde_json::from_str(NOTE).unwrap();
    let finished = true;
    assert_eq!(read, Old { finished, ..old });
}

#[test]
fn the_seats_of_an_older_match_are_kept() {
    let scratch = Scratch::new("old-seats");
    let places = scratch.places();
    fs::write(places.private().join("Seats.json"), SEATS).unwrap();
    kept(&value(SEATS), &places.take_left().unwrap(), "seats");
}

#[test]
fn a_request_without_the_newer_fields_is_read() {
    let mut old = value(MATCH);
    kept(&old, &LaunchRequest::from_json(MATCH).unwrap(), "request");
    old.as_object_mut().unwrap().remove("resume");
    for player in old["players"].as_array_mut().unwrap() {
        for name in ["name", "twin", "ids"] {
            player.as_object_mut().unwrap().remove(name);
        }
    }
    let read = LaunchRequest::from_json(&old.to_string()).unwrap();
    kept(&old, &read, "request");
}

/// Each value of the settings in turn is one that cannot be read. Only this one goes back to the default.
#[test]
fn one_wrong_value_costs_only_itself() {
    fn places_in(value: &Value, at: &str, found: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                for (name, value) in fields {
                    places_in(value, &format!("{at}/{name}"), found);
                }
            }
            Value::Array(items) => {
                for (i, value) in items.iter().enumerate() {
                    places_in(value, &format!("{at}/{i}"), found);
                }
            }
            _ => found.push(at.into()),
        }
    }
    let old = value(LOBBY);
    let mut found = vec![];
    places_in(&old, "", &mut found);
    assert!(found.len() > 40);
    for place in found {
        let scratch = Scratch::new("one-wrong");
        let mut wrong = old.clone();
        *wrong.pointer_mut(&place).unwrap() = json!([[]]);
        let (memory, trouble) = recalled(&scratch, &wrong.to_string());
        assert!(trouble.is_some(), "{place}");
        // A shelf and the choice of another game go as a whole.
        let parts: Vec<_> = place.split('/').collect();
        let whole = match parts[1] {
            "games" => 3,
            "shelves" => 4,
            _ => parts.len(),
        };
        let mut rest = old.clone();
        let above = parts[..whole - 1].join("/");
        let above = rest.pointer_mut(&above).unwrap().as_object_mut().unwrap();
        above.remove(parts[whole - 1]);
        if place == "/setUp" {
            rest["setUp"] = json!(false);
        }
        all_kept(&rest, &memory);
        // The damaged file is still there, and whoever looks next finds the good values without a word about it.
        let private = scratch.places().private().to_owned();
        assert_eq!(
            value(&fs::read_to_string(private.join("Lobby.json.bad")).unwrap()),
            wrong
        );
        assert_eq!(scratch.places().recall(), (memory, None), "{place}");
    }
}

/// The same for the note beside a checkpoint. Only the number of players cannot be done without: the engine has a place for
/// each of them in it.
#[test]
fn one_wrong_value_in_a_note_does_not_hide_the_mission() {
    let mut old = value(NOTE);
    let more = old.as_object_mut().unwrap();
    more.insert("played".into(), json!(900));
    more.insert("save".into(), json!({"size": 1, "time": 2}));
    more.insert("from".into(), json!("halo3-70-2026-12-24-201503"));
    let names: Vec<_> = more.keys().cloned().collect();
    assert_eq!(names.len(), 11);
    for name in names {
        let scratch = Scratch::new("one-wrong-note");
        let places = scratch.places();
        let save = places.saved_game("halo3-70");
        fs::create_dir_all(save.parent().unwrap()).unwrap();
        fs::write(&save, "a checkpoint").unwrap();
        let mut wrong = old.clone();
        wrong[&name] = json!([[]]);
        fs::write(save.with_extension("json"), wrong.to_string()).unwrap();
        let found = places.progress();
        if name == "players" {
            assert!(found.is_empty());
            continue;
        }
        assert_eq!(found.len(), 1, "{name}: Continue does not offer it");
        let mut good = old.clone();
        let good = good.as_object_mut().unwrap();
        good.remove("save");
        // It is about another saved game, so how long that was played does not count.
        good.remove("played");
        match &*name {
            // The file is named after them.
            "game" | "map" => {}
            // Normal.
            "difficulty" => good[&name] = json!(1),
            "mission" => good[&name] = json!(-1),
            _ => drop(good.remove(&name)),
        }
        kept(&json!(good), &found[0], &name);
        // The page says so before anybody goes on in Normal who had played on Legendary.
        let guessed = ["difficulty", "skulls"].contains(&&*name);
        assert_eq!(found[0].guessed, guessed, "{name}");
        // It starts, too.
        let request = LaunchRequest::from_json(MATCH).unwrap();
        let private = places.private().to_owned();
        let request = LaunchRequest {
            collection: places.game().into(),
            private,
            variant: None,
            layout: None,
            ..request
        };
        assert_eq!(request.players.len(), found[0].players);
        let on = request.going_on(&found[0], &places);
        assert!(on.is_ok(), "{name}: {on:?}");
    }
}

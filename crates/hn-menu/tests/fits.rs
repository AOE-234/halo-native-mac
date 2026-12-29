//! What the games refuse is not offered. The expected refusals were counted by a separate reader in another language and
//! compared with 252 matches that were really played; six more were then played to test it.
mod common;
use common::*;
use hn_menu::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, OnceLock},
};

const FREEZE_TAG: &str = "freezeTag";
const DEEPSCREAM: &str = "anchor9_deepscream9_031";

fn with_fits() -> Arc<CollectionData> {
    static CACHE: OnceLock<Arc<CollectionData>> = OnceLock::new();
    let make = || {
        let mut data = CollectionData::clone(&data());
        let fits = Fits::read(&collection(), &std::env::temp_dir(), ENGINES);
        data.fits = Some(Arc::new(fits));
        Arc::new(data)
    };
    CACHE.get_or_init(make).clone()
}
fn rule(p: &mut MatchPlan, name: &str) {
    let at = p.rules.iter().position(|r| r.file.contains(name));
    p.change_rule(at.unwrap_or_else(|| panic!("{name} is not offered")));
}
fn map(p: &mut MatchPlan, id: i32) {
    let at = p.maps.iter().position(|m| m.id == id);
    p.change_map(at.unwrap_or_else(|| panic!("map {id} is not offered")));
}
/// Halo: Reach, Freeze Tag, Anchor 9, in whichever mode has it.
fn freeze_tag(data: Arc<CollectionData>) -> MatchPlan {
    let more = Options {
        more: true,
        ..Options::default()
    };
    let mut p = MatchPlan::new(data, more, None, Creations::default());
    title(&mut p, "haloreach");
    let has = |m: &Mode| m.rules.iter().any(|r| r.file.contains(FREEZE_TAG));
    let mode = p.game().modes.iter().position(has).unwrap();
    p.change_mode(mode);
    rule(&mut p, FREEZE_TAG);
    map(&mut p, 198);
    p
}
fn files(p: &MatchPlan) -> Vec<&str> {
    p.layouts.iter().map(|l| &*l.file).collect()
}

/// Game, mode, rule, mission, map and layout.
fn pairs(data: &Arc<CollectionData>) -> BTreeSet<[String; 6]> {
    let each = |o: Offer| {
        let of = move |layout| {
            let mission = o.mission.to_string();
            [
                o.game.clone(),
                o.mode.clone(),
                o.rule.clone(),
                mission,
                o.map.clone(),
                layout,
            ]
        };
        o.layouts.clone().into_iter().map(of)
    };
    offers(data).into_iter().flat_map(each).collect()
}

#[test]
fn a_layout_that_the_rule_cannot_be_played_on_is_not_offered() {
    let before = freeze_tag(data());
    assert!(files(&before).iter().any(|f| f.contains(DEEPSCREAM)));
    let p = freeze_tag(with_fits());
    assert!(!files(&p).iter().any(|f| f.contains(DEEPSCREAM)));
    assert!(files(&p).contains(&""), "Anchor 9 itself plays it");
}

#[test]
fn only_what_the_games_refuse_is_gone() {
    let (before, after) = (pairs(&data()), pairs(&with_fits()));
    assert_eq!(after.difference(&before).next(), None, "nothing new");
    let count = |all: &BTreeSet<[String; 6]>| {
        let mut games = BTreeMap::new();
        for pair in all {
            *games.entry(pair[0].clone()).or_insert(0) += 1;
        }
        games
    };
    let expected = |reach, halo4| {
        let all = [
            ("groundhog", 8_373),
            ("halo1", 2_955),
            ("halo2", 4_738),
            ("halo3", 96_823),
            ("halo3odst", 269),
            ("halo4", halo4),
            ("haloreach", reach),
        ];
        BTreeMap::from(all.map(|(game, n)| (game.to_owned(), n)))
    };
    assert_eq!(count(&before), expected(70_470, 45_057));
    assert_eq!(count(&after), expected(70_469 - 300, 45_057 - 55));
}

#[test]
fn every_file_of_the_three_games_is_understood() {
    let fits = with_fits().fits.clone().unwrap();
    let (rules, layouts, maps) = fits.known();
    assert_eq!((rules, layouts), (417 + 155 + 260, 277 + 388 + 57));
    assert!(maps > 60, "{maps}");
    let began = std::time::Instant::now();
    Fits::read(&collection(), &std::env::temp_dir(), ENGINES);
    println!("read in {} ms", began.elapsed().as_millis());
}

#[test]
fn a_choice_from_before_keeps_all_but_the_refused_layout() {
    let mut old = freeze_tag(data());
    let at = old.layouts.iter().position(|l| l.file.contains(DEEPSCREAM));
    old.change_layout(at.unwrap());
    let saved = old.saved();
    // As the first choice, and as the last one of this game.
    let more = old.options.clone();
    let first = MatchPlan::new(with_fits(), more, Some(saved.clone()), Creations::default());
    let mut later = MatchPlan::new(with_fits(), old.options.clone(), None, Creations::default());
    later.recent.insert("haloreach".into(), saved.clone());
    title(&mut later, "haloreach");
    for p in [first, later] {
        let now = p.saved();
        assert_eq!((&now.game, &now.mode), (&saved.game, &saved.mode));
        assert_eq!((&now.rule, &now.map), (&saved.rule, &saved.map));
        assert_eq!(now.layout, "");
    }
}

/// A lobby that is ready, with two players, before anybody has read what the games refuse.
fn early_desk(places: &Places, plan: &MatchPlan) -> Desk {
    places.remember(plan, true).unwrap();
    let mut desk = Desk::new(data(), places.clone(), SCREEN, 0.);
    for report in [Report::WarmUp, Report::Ready] {
        desk.line(&report.to_line(), 0.).unwrap();
    }
    for (buttons, now) in [(0, 0.1), (Control::SOUTH, 0.2), (0, 0.3), (0, 2.)] {
        let pad = |place| {
            let mut d = Device {
                place,
                name: format!("Pad {place}"),
                ids: vec![format!("serial-{place}")],
                ..Default::default()
            };
            d.pad.buttons = buttons;
            d
        };
        desk.pads(&[pad(0), pad(1)], now);
    }
    desk
}
fn marked(desk: &Desk) -> String {
    let room = desk.front.room();
    let (Some(Zone::Choice(i)), ScreenPage::Chooser(field)) = (room.current(), room.page) else {
        panic!("{:?} on {:?}", room.current(), room.page)
    };
    room.plan.choices(field)[i].clone()
}

#[test]
fn what_is_read_late_leaves_the_mark_where_it_is() {
    let scratch = Scratch::new("late");
    let places = scratch.places();
    let fits = with_fits().fits.clone().unwrap();
    let before = freeze_tag(data());
    let gone = before
        .layouts
        .iter()
        .position(|l| l.file.contains(DEEPSCREAM));
    let (gone, last) = (gone.unwrap(), before.layouts.len() - 1);
    assert!(
        gone + 1 < last,
        "something is behind it, and more behind that"
    );
    for (at, name) in [
        (gone + 1, before.layouts[gone + 1].name.as_str()),
        (last, before.layouts[last].name.as_str()),
        // It is gone itself: the one that is chosen.
        (gone, "Original"),
    ] {
        let mut desk = early_desk(&places, &before);
        let room = desk.front.menu().unwrap();
        room.open(ScreenPage::Chooser(MatchField::Layout));
        room.cursor = at;
        assert!(desk.know(&fits));
        assert_eq!(marked(&desk), name);
        assert_eq!(desk.front.room().plan.layouts.len(), last);
        assert_eq!(desk.front.room().plan.saved(), before.saved());
    }
    // A page without such a list stays as it is.
    let mut desk = early_desk(&places, &before);
    desk.front.menu().unwrap().open(ScreenPage::Settings);
    desk.front.menu().unwrap().cursor = 3;
    assert!(desk.know(&fits));
    assert_eq!(desk.front.room().current(), Some(Zone::Row(3)));
}

#[test]
fn what_is_read_late_does_not_touch_a_match_that_starts() {
    let scratch = Scratch::new("late-start");
    let places = scratch.places();
    let fits = with_fits().fits.clone().unwrap();
    let mut plan = freeze_tag(data());
    let at = plan
        .layouts
        .iter()
        .position(|l| l.file.contains(DEEPSCREAM));
    plan.change_layout(at.unwrap());
    let mut desk = early_desk(&places, &plan);
    desk.press(Zone::Play);
    assert!(!desk.know(&fits), "it is on its way");
    assert_eq!(desk.take_outcomes().len(), 1);
    desk.front.menu().unwrap().in_game = true;
    assert!(!desk.know(&fits), "it runs");
    assert_eq!(desk.front.room().plan.saved(), plan.saved());
    desk.returned(0, 9.);
    assert!(desk.know(&fits));
    let now = desk.front.room().plan.saved();
    assert_eq!((now.rule, now.map), (plan.saved().rule, plan.saved().map));
    assert_eq!(now.layout, "");
    // Nobody chose that, so the file keeps what they did choose.
    desk.quit();
    assert_eq!(places.recall().0.selection, Some(plan.saved()));
}

#[test]
fn no_way_to_choose_leads_to_a_refused_match() {
    let data = with_fits();
    let fits = data.fits.clone().unwrap();
    for seats in 1..=4 {
        for game in ["haloreach", "halo4", "groundhog"] {
            let mut p =
                MatchPlan::new(data.clone(), Options::default(), None, Creations::default());
            p.set_party_size(seats);
            title(&mut p, game);
            for mode in 0..p.game().modes.len() {
                p.change_mode(mode);
                for turn in 0..60 {
                    match turn % 4 {
                        0 => p.step(MatchField::Rule, 7),
                        1 => p.step(MatchField::Layout, 1),
                        2 => p.expanded(turn % 8 == 2),
                        _ => p.shuffle(),
                    }
                    let (rule, level, layout) = (p.rule(), p.level(), p.layout());
                    assert!(
                        fits.plays(game, rule, level, &layout.file),
                        "{:?}",
                        p.saved()
                    );
                }
            }
        }
    }
}

#[test]
fn a_changed_collection_is_read_anew() {
    // A copy of only what one match needs, then the layout is taken away and another put in its place.
    let scratch = Scratch::new("fits");
    let (from, to) = (collection().join("haloreach"), scratch.0.join("haloreach"));
    let p = freeze_tag(data());
    let layout = p
        .layouts
        .iter()
        .find(|l| l.file.contains(DEEPSCREAM))
        .unwrap();
    let other = "hopper_map_variants/hr_forgeWorld_default.mvar";
    let copy = |a: &str, b: &str| {
        let b = to.join(b);
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        std::fs::copy(from.join(a), b).unwrap();
    };
    copy(&p.rule().file, &p.rule().file);
    copy(&layout.file, &layout.file);
    let read = || Fits::read(&scratch.0, &scratch.0, ["haloreach"]);
    assert!(!read().plays("haloreach", p.rule(), p.level(), &layout.file));
    let good = freeze_tag(with_fits());
    let good = good.layouts.iter().find(|l| !l.file.is_empty());
    let good = good.map_or(other, |l| &*l.file);
    copy(good, &layout.file);
    assert!(read().plays("haloreach", p.rule(), p.level(), &layout.file));
    // What nobody can read is offered.
    std::fs::write(to.join(&layout.file), "no layout").unwrap();
    assert!(read().plays("haloreach", p.rule(), p.level(), &layout.file));
}

#[test]
fn a_layout_of_our_own_is_asked_too() {
    let scratch = Scratch::new("own");
    let old = freeze_tag(data());
    let bad = old
        .layouts
        .iter()
        .find(|l| l.file.contains(DEEPSCREAM))
        .unwrap();
    let own = "Creations/haloreach-198-1-1.mvar";
    std::fs::create_dir_all(scratch.0.join("Creations")).unwrap();
    std::fs::copy(
        collection().join("haloreach").join(&bad.file),
        scratch.0.join(own),
    )
    .unwrap();
    let mut data = CollectionData::clone(&data());
    data.fits = Some(Arc::new(Fits::read(
        &collection(),
        &scratch.0,
        ["haloreach"],
    )));
    let mut p = freeze_tag(Arc::new(data));
    let copy = Layout {
        name: "Mine".into(),
        file: own.into(),
        extra: false,
    };
    p.reload_creations(
        Creations::from([("haloreach-198".into(), vec![copy])]),
        Some(own),
    );
    assert!(!files(&p).contains(&own));
    assert_eq!(p.layout().file, "");
    // Nor is it counted among those that are there to choose.
    let copies = |p: &MatchPlan| p.forge_copies(p.selected(MatchField::Map));
    assert_eq!(copies(&p), 0);
    // Slayer asks for nothing.
    mode(&mut p, "slayer");
    map(&mut p, 198);
    assert!(files(&p).contains(&own));
    assert_eq!(copies(&p), 1);
}

//! Halo Couch's own planner tests, asked of the launch request instead of a command line.
mod common;
use common::*;
use hn_menu::*;
use serde_json::json;

#[test]
fn saved_json_and_bounds() {
    let pad = json!({"invert":false,"sensitivity":100,"vibration":true,"swapSticks":false,"swapShoulders":false,"deadZone":0});
    let legacy = json!({"resolution":0,"quality":1,"fullScreen":true,"volume":75,"fov":78,"difficulty":1,
        "more":false,"showFPS":false,"pads":[pad,pad,pad,pad]});
    let opts: Options = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(opts, Options::default());
    // An old file still loads. Its two settings that never did anything, the window and the frame rate counter, are not
    // written again.
    let mut kept = legacy.clone();
    for gone in ["fullScreen", "showFPS"] {
        kept.as_object_mut().unwrap().remove(gone);
    }
    assert_eq!(serde_json::to_value(&opts).unwrap(), kept);
    assert_eq!(serde_json::from_value::<Options>(kept).unwrap(), opts);
    let mut bad: Options = serde_json::from_value(
        json!({"resolution":-1,"quality":42,"fps":42,"fullScreen":false,
        "difficulty":-12,"volume":200,"fov":122,"pads":[]}),
    )
    .unwrap();
    bad.normalize();
    assert_eq!(
        bad,
        Options {
            volume: 100,
            fov: 110,
            ..Default::default()
        }
    );
    bad.pads[0].sensitivity = -5;
    bad.pads[0].dead_zone = 100;
    bad.pads[1].sensitivity = 501;
    bad.pads[1].dead_zone = -7;
    bad.fps = Some(120);
    bad.volume = -100;
    bad.fov = 12;
    bad.normalize();
    assert_eq!(
        (
            bad.pads[0].sensitivity,
            bad.pads[0].dead_zone,
            bad.pads[1].sensitivity,
            bad.pads[1].dead_zone
        ),
        (50, 30, 200, 0)
    );
    assert_eq!((bad.fps, bad.volume, bad.fov), (Some(120), 0, 60));
    assert_eq!(
        serde_json::from_slice::<Options>(&serde_json::to_vec(&bad).unwrap()).unwrap(),
        bad
    );
    let selection = plan().saved();
    assert_eq!(
        serde_json::to_value(&selection).unwrap(),
        json!({"game":"halo3","mode":"slayer","rule":"game_variants/slayer-0_010.bin","map":"81","layout":""})
    );
    assert_eq!(
        serde_json::from_slice::<SavedChoice>(&serde_json::to_vec(&selection).unwrap()).unwrap(),
        selection
    );
}
#[test]
fn automatic_rate_and_forced_rate_on_every_mode() {
    let scratch = Scratch::new("rate");
    let places = scratch.places();
    let mut p = plan();
    let mut tested = 0;
    for (gi, game) in data().games.iter().enumerate() {
        p.change_title(gi);
        for mi in 0..game.modes.len() {
            p.change_mode(mi);
            for (setting, hz, expected) in [
                (None, 60, 60),
                (None, 109, 60),
                (None, 110, 120),
                (None, 120, 120),
                (Some(60), 120, 60),
                (Some(120), 60, 120),
            ] {
                p.options.fps = setting;
                let screen = Screen { hz, ..SCREEN };
                let r = LaunchRequest::for_match(&p, &[0, 1], &places, screen).unwrap();
                assert_eq!(r.picture.hz, expected);
                tested += 1;
            }
        }
    }
    assert_eq!(tested, 82 * 6);
}
#[test]
fn all_team_orders_and_controller_counts() {
    let scratch = Scratch::new("teams");
    let places = scratch.places();
    let teams = |p: &MatchPlan, n| {
        let r = launch(p, n, &places).unwrap();
        r.players.iter().map(|s| s.team).collect::<Vec<_>>()
    };
    let mut p = plan();
    // Halo Couch refused one player here. Alone in a versus mode is a look around the map, which the player asked for.
    assert_eq!(teams(&p, 1), [None]);
    for invalid in [0, 5] {
        assert_eq!(
            launch(&p, invalid, &places),
            Err(LaunchProblem::WrongCount.to_string())
        );
    }
    mode(&mut p, "ctf");
    // Two players are one against one whatever is chosen, so there is nothing to choose.
    for (players, choice) in [(1, false), (2, false), (3, true), (4, true)] {
        p.set_party_size(players);
        assert_eq!(p.fields().contains(&MatchField::Teams), choice, "{players}");
    }
    for (n, orders) in [
        (2, [[0, 1, 9, 9], [0, 1, 9, 9], [0, 1, 9, 9]]),
        (3, [[0, 1, 0, 9], [0, 0, 1, 9], [0, 1, 1, 9]]),
        (4, [[0, 1, 0, 1], [0, 0, 1, 1], [0, 1, 1, 1]]),
    ] {
        p.set_party_size(n);
        if n == 3 {
            assert_eq!(
                p.choices(MatchField::Teams),
                ["P1 & P3 vs P2", "P1 & P2 vs P3", "P1 vs P2 & P3"]
            );
        }
        if n == 4 {
            assert_eq!(
                p.choices(MatchField::Teams),
                [
                    "P1 & P3 vs P2 & P4",
                    "P1 & P2 vs P3 & P4",
                    "P1 vs P2, P3, P4"
                ]
            );
        }
        for (i, expected) in orders.iter().enumerate() {
            p.set(MatchField::Teams, i);
            let expected: Vec<_> = expected[..n].iter().map(|&t| Some(t)).collect();
            assert_eq!(teams(&p, n), expected);
        }
    }
    mode(&mut p, "slayer");
    assert_eq!(teams(&p, 3), [None; 3]);
    p.options.volume = 0;
    assert_eq!(launch(&p, 3, &places).unwrap().volume, None);
}
#[test]
fn resolution_and_screen_bounds() {
    let mut o = Options::default();
    for (screen, size) in [
        ((3840, 2160), (3840, 2160)),
        ((2560, 1440), (2560, 1440)),
        ((5120, 2880), (3840, 2160)),
        ((1920, 760), (1344, 756)),
        ((0, 0), (640, 360)),
    ] {
        assert_eq!(o.render_size(screen.0, screen.1), size);
    }
    o.resolution = 4;
    assert_eq!(o.render_size(2560, 1440), (2560, 1440));
    o.resolution = 5;
    assert_eq!(o.render_size(3840, 2160), (3840, 2160));
}
#[test]
fn navigation_shuffle_reload_and_restoration() {
    let mut p = plan();
    assert_eq!(p.key(), "map-81");
    p.step_game(-1);
    assert_eq!(p.game().id, "groundhog");
    p.step_game(8);
    assert_eq!(p.game().id, "halo3");
    let start = p.saved();
    p.step(MatchField::Map, -1);
    assert_eq!(p.map_id, p.maps.len() - 1);
    p.step(MatchField::Map, 1);
    assert_eq!(p.saved(), start);
    p.shuffle();
    assert_ne!(p.saved(), start);
    let prior = p.saved();
    p.step_game(-1);
    p.step_game(1);
    assert_eq!(prior, p.saved());
    mode(&mut p, "forge");
    let map = p.level().id;
    let path = "Creations/Saved-example.mvar";
    let mut copies = Creations::new();
    copies.insert(
        format!("halo3-{map}"),
        vec![Layout {
            name: "Saved example".into(),
            file: path.into(),
            extra: false,
        }],
    );
    p.reload_creations(copies, Some(path));
    assert!(p.layout().personal());
    mode(&mut p, "slayer");
    assert_eq!(p.layout().file, path);
    p.reload_creations(Creations::new(), None);
    assert!(!p.layout().personal());
    p.change_title(5);
    mode(&mut p, "spartan-ops");
    assert_eq!(p.field_name(MatchField::Rule), "Chapter");
    assert_eq!(p.key(), "mission-0");
    p.shuffle();
    assert_ne!(p.rule().mission, 0);
    p.set(MatchField::Rule, 49);
    assert_eq!(p.key(), "mission-49");
    p.step(MatchField::Rule, 1);
    assert_eq!(p.key(), "mission-0");
    let keep = p.saved();
    p.change_title(22);
    p.change_mode(400);
    p.change_rule(300);
    p.change_map(99);
    p.change_layout(44);
    assert_eq!(keep, p.saved());
    mode(&mut p, "campaign");
    assert_eq!(p.field_name(MatchField::Map), "Mission");
    for f in p.fields() {
        if f != MatchField::Skulls {
            assert_eq!(p.choices(f)[p.selected(f)], p.value(f));
        }
    }
}
#[test]
fn invalid_collections_are_rejected() {
    let mut c = (*data()).clone();
    c.games[0].modes[0].rules[0].maps = vec!["absent".into()];
    assert_eq!(
        c.validate(),
        Err(LaunchProblem::InvalidCollection.to_string())
    );
    c.games[0].modes[0].rules[0].maps.push("20".into());
    assert!(c.validate().is_ok());
    c.games.remove(0);
    assert!(c.validate().is_err());
    assert!(CollectionData::from_slice(b"{}").is_err());
}

#[test]
fn fourth_player_cannot_be_benched_by_classic_juggernaut() {
    let mut p = plan();
    title(&mut p, "halo2");
    mode(&mut p, "juggernaut");
    p.change_map(2);
    let old = p.saved();
    assert_eq!(p.rule().name, "2 on 1");
    let scratch = Scratch::new("bench");
    let places = scratch.places();
    let rules = |p: &MatchPlan, n| launch(p, n, &places).unwrap().variant.unwrap();
    assert!(rules(&p, 4).ends_with("25_3_on_1.bin"));
    for seats in [2, 3] {
        assert!(rules(&p, seats).ends_with("24_2_on_1.bin"));
    }
    assert!(p.set_party_size(4));
    assert_eq!(p.rule().name, "3 on 1");
    assert_eq!(p.saved().map, old.map);
    for expanded in [true, false] {
        p.expanded(expanded);
        assert_eq!(p.rules.len(), 4);
        for _ in 0..p.rules.len() {
            assert_ne!(p.rule().name, "2 on 1");
            assert_eq!(rules(&p, 4), p.rule().file);
            p.step(MatchField::Rule, 1);
        }
    }
    p.change_rule(2);
    let pick = p.saved();
    assert!(p.set_party_size(3));
    assert_eq!(p.saved(), pick);
    assert_eq!(p.rules.len(), 5);
    p.change_rule(0);
    p.step_game(1);
    p.set_party_size(4);
    p.step_game(-1);
    assert_eq!(p.rule().name, "3 on 1");
    assert_eq!(p.saved().map, old.map);
    let mut loaded = MatchPlan::new(data(), Options::default(), Some(old), Creations::new());
    loaded.set_party_size(4);
    assert_eq!(loaded.saved(), p.saved());
}

#[test]
fn anniversary_editor_opens_on_solid_ground_but_keeps_existing_canvas_choices() {
    let mut p = plan();
    title(&mut p, "groundhog");
    mode(&mut p, "forge");
    assert_eq!(p.level().id, 155);
    p.change_map(p.maps.iter().position(|m| m.id == 161).unwrap());
    p.set_party_size(4);
    let manual = p.saved();
    let loaded = MatchPlan::new(
        data(),
        Options::default(),
        Some(manual.clone()),
        Creations::new(),
    );
    assert_eq!(loaded.saved(), manual);
    assert_eq!(loaded.level().id, 161);
}

#[test]
fn impact_starts_on_the_hangar_instead_of_a_respawn_loop() {
    const BROKEN: &str = "hopper_map_variants/grif_asomatous_rigour.mvar";
    const HANGAR: &str = "hopper_map_variants/grif_hangar.mvar";
    let scratch = Scratch::new("impact");
    let places = scratch.places();
    for more in [false, true] {
        for seats in 2..=4 {
            let mut p = plan();
            p.expanded(more);
            title(&mut p, "halo4");
            p.set_party_size(seats);
            mode(&mut p, "grifball");
            assert_eq!(p.level().id, 126);
            assert_eq!(p.layout().file, "map_variants/grifballcourt.mvar");
            p.change_map(p.maps.iter().position(|m| m.id == 125).unwrap());
            assert_eq!(p.layout().file, HANGAR);
            assert_eq!(p.layouts.len(), 5);
            assert!(
                p.layouts
                    .iter()
                    .all(|l| !l.file.is_empty() && l.file != BROKEN)
            );
            let r = launch(&p, seats, &places).unwrap();
            assert_eq!(r.layout.as_deref(), Some(HANGAR));
            let mut prior = p.saved();
            prior.layout = BROKEN.into();
            let restored = MatchPlan::new(data(), p.options.clone(), Some(prior), Creations::new());
            assert_eq!(p.saved(), restored.saved());
            // Preserve explicit choices and all unaffected map/rule pairings.
            p.change_layout(
                p.layouts
                    .iter()
                    .position(|l| l.file.ends_with("grif_thin_ice.mvar"))
                    .unwrap(),
            );
            let chosen = p.saved();
            p.expanded(!more);
            assert_eq!(p.saved(), chosen);
            p.expanded(more);
            assert_eq!(p.saved(), chosen);
            p.expanded(true);
            let mut layouts = 0;
            for key in [124, 125, 126, 127] {
                p.change_map(p.maps.iter().position(|m| m.id == key).unwrap());
                layouts += p.layouts.len();
                assert!(
                    p.layouts
                        .iter()
                        .all(|l| !l.file.is_empty() && l.file != BROKEN)
                );
            }
            assert_eq!(layouts, 24);
        }
    }
}

#[test]
fn the_dropping_court_is_filtered_even_for_dash_and_restored_games() {
    const FILE: &str = "hopper_map_variants/grif_asomatous_rigour.mvar";
    const RULE: &str = "hopper_game_variants/H4_GRIFBALL_DASH_4v4_132.bin";
    const HANGAR: &str = "hopper_map_variants/grif_hangar.mvar";
    let scratch = Scratch::new("dash");
    let places = scratch.places();
    let mut checked_dash = false;
    let mut p = plan();
    p.expanded(true);
    title(&mut p, "halo4");
    for m in ["slayer", "regicide", "escalation", "grifball", "forge"] {
        mode(&mut p, m);
        for i in 0..p.rules.len() {
            p.change_rule(i);
            let Some(at) = p.maps.iter().position(|map| map.id == 125) else {
                continue;
            };
            p.change_map(at);
            let dash = p.rule().file == RULE;
            assert!(
                !p.layouts.iter().any(|l| l.file == FILE),
                "{}",
                p.rule().file
            );
            if dash {
                checked_dash = true;
                assert_eq!(p.layout().file, HANGAR);
                for seats in 2..=4 {
                    p.set_party_size(seats);
                    let r = launch(&p, seats, &places).unwrap();
                    assert_eq!(r.layout.as_deref(), Some(HANGAR));
                    assert_eq!(r.variant.as_deref(), Some(RULE));
                }
                let mut stale = p.saved();
                stale.layout = FILE.to_string();
                let again =
                    MatchPlan::new(data(), p.options.clone(), Some(stale), Creations::new());
                assert_eq!(p.saved(), again.saved());
                assert_eq!(again.rule().file, RULE);
                assert_eq!(again.layout().file, HANGAR);
                assert!(!again.layouts.iter().any(|l| l.file == FILE));
                p.expanded(false);
                assert_ne!(p.layout().file, FILE);
                assert_eq!(p.level().id, 125);
                p.expanded(true);
            }
        }
    }
    assert!(checked_dash);
}

#[test]
fn halo4_coop_opens_in_play_and_respects_a_saved_mission() {
    let scratch = Scratch::new("mission");
    let places = scratch.places();
    let mut p = plan();
    title(&mut p, "halo4");
    mode(&mut p, "campaign");
    assert_eq!(p.level().name, "Forerunner");
    for seats in 2..=4 {
        assert_eq!(launch(&p, seats, &places).unwrap().map, Some(106));
    }
    p.change_map(0);
    assert_eq!(p.level().name, "Dawn");
    let prior = p.saved();
    let restored = MatchPlan::new(
        data(),
        Options::default(),
        Some(prior.clone()),
        Creations::new(),
    );
    assert_eq!(restored.saved(), prior);
    for i in 0..p.maps.len() {
        p.change_map(i);
        assert_eq!(p.level().id, i as i32 + 104);
    }
}

#[test]
fn one_player_can_play_everything_that_does_not_need_an_opponent() {
    let scratch = Scratch::new("solo");
    let places = scratch.places();
    let mut p = plan();
    p.expanded(true);
    let mut modes = 0;
    let mut solo_modes = 0;
    let mut solo_rules = 0;
    let mut rules = 0;
    for (gi, g) in data().games.iter().enumerate() {
        p.change_title(gi);
        for (mi, m) in g.modes.iter().enumerate() {
            p.change_mode(mi);
            modes += 1;
            // Halo Couch let one player only into the modes with computer enemies. The player asked for Forge alone, and for a
            // way to look around a versus map alone. Computer enemies are still only where they were.
            let enemies = matches!(m.id.as_str(), "firefight" | "campaign" | "spartan-ops");
            assert_eq!(p.mode().is_coop(), enemies, "{} {}", g.id, m.id);
            solo_modes += 1;
            for ri in 0..p.rules.len() {
                p.change_rule(ri);
                // Reach's Firefight against each other: the engine wants somebody on both sides.
                let expected = !(m.id == "firefight" && p.rule().name == "Versus");
                assert_eq!(p.supports_ai(), enemies && expected);
                rules += 1;
                let alone = launch(&p, 1, &places);
                assert_eq!(
                    alone.is_ok(),
                    expected,
                    "{} {} {}",
                    g.id,
                    m.id,
                    p.rule().file
                );
                solo_rules += usize::from(alone.is_ok_and(|r| r.players.len() == 1));
                for n in 2..=4 {
                    assert_eq!(launch(&p, n, &places).unwrap().players.len(), n);
                }
            }
        }
    }
    assert_eq!((modes, solo_modes, rules, solo_rules), (82, 82, 1516, 1515));
}

#[test]
fn classic_scope_is_a_per_player_option_compatible_with_old_profiles() {
    let mut p = Options::default();
    p.pads[0].invert = true;
    p.pads[2].sensitivity = 160;
    p.pads[3].swap_shoulders = true;
    let old = serde_json::to_value(&p).unwrap();
    assert!(
        old["pads"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s.get("classicScope").is_none())
    );
    let mut o: Options = serde_json::from_value(old.clone()).unwrap();
    o.pads[1].classic_scope = true;
    let saved = serde_json::to_value(&o).unwrap();
    assert_eq!(saved["pads"][1]["classicScope"], true);
    let mut reloaded: Options = serde_json::from_value(saved).unwrap();
    assert_eq!(reloaded, o);
    reloaded.pads[1].classic_scope = false;
    assert_eq!(serde_json::to_value(reloaded).unwrap(), old);
}

#[test]
fn skulls_are_offered_in_campaigns_only_and_each_game_uses_its_own() {
    let scratch = Scratch::new("skulls");
    let places = scratch.places();
    let mut p = plan();
    assert!(!p.fields().contains(&MatchField::Skulls));
    mode(&mut p, "campaign");
    assert!(p.fields().contains(&MatchField::Skulls));
    assert_eq!(p.value(MatchField::Skulls), "Off");
    let names = p.choices(MatchField::Skulls);
    assert_eq!(names.len(), 30);
    let at = |p: &MatchPlan, name| {
        let names = p.choices(MatchField::Skulls);
        names.iter().position(|n| n == name)
    };
    // Envy is one that this game does not have.
    assert_eq!(at(&p, "Envy"), None);
    for name in ["Iron", "Tilt"] {
        p.set(MatchField::Skulls, at(&p, name).unwrap());
    }
    assert!(p.skull_is_on(at(&p, "Iron").unwrap()));
    assert_eq!(p.value(MatchField::Skulls), "2 on");
    let r = launch(&p, 4, &places).unwrap();
    assert_eq!(r.skulls, 1 << 18 | 1 << 35);
    assert!(r.match_options().is_err(), "never dropped in silence");
    // Halo 2 has no Tilt. It comes back with this game.
    title(&mut p, "halo2");
    mode(&mut p, "campaign");
    assert_eq!(p.value(MatchField::Skulls), "1 on");
    assert_eq!(launch(&p, 2, &places).unwrap().skulls, 1 << 18);
    title(&mut p, "halo3");
    assert_eq!(p.value(MatchField::Skulls), "2 on");
    mode(&mut p, "slayer");
    assert_eq!(launch(&p, 2, &places).unwrap().skulls, 0);
    mode(&mut p, "campaign");
    p.set(MatchField::Skulls, at(&p, "Tilt").unwrap());
    p.set(MatchField::Skulls, at(&p, "Iron").unwrap());
    assert!(launch(&p, 1, &places).unwrap().match_options().is_ok());
}

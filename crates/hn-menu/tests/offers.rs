//! What the checks are told that the lobby offers: neither more nor less than a player finds there.
mod common;
use common::*;
use hn_menu::*;
use std::sync::OnceLock;

fn all() -> &'static [Offer] {
    static CACHE: OnceLock<Vec<Offer>> = OnceLock::new();
    CACHE.get_or_init(|| offers(&data()))
}
fn of(game: &str, file: &str) -> Vec<&'static Offer> {
    let found: Vec<_> = all()
        .iter()
        .filter(|o| o.game == game && o.rule.contains(file))
        .collect();
    assert!(!found.is_empty(), "{file}");
    found
}

#[test]
fn a_rule_that_leaves_somebody_out_is_not_for_so_many() {
    for (game, file, players) in [
        ("halo2", "/24_2_on_1.bin", &[1, 2, 3][..]),
        ("halo2", "/25_3_on_1.bin", &[1, 2, 3, 4]),
        ("haloreach", "/hr_ff_versus_2turns.bin", &[2, 3, 4]),
    ] {
        for offer in of(game, file) {
            assert_eq!(offer.players, players, "{file} on {}", offer.map_name);
        }
    }
}

#[test]
fn a_map_that_a_rule_needs_a_layout_for_is_not_offered_as_it_comes() {
    // Halo 4's Ricochet: Haven as it comes ended at once, two of the other maps have the goals.
    let on = |map: i32| {
        let found = of("halo4", "H4_GOAL_132");
        let found = found.iter().find(|o| o.map_number == map);
        found.map(|o| o.layouts.clone()).unwrap_or_default()
    };
    assert!(!on(118).is_empty() && !on(118).contains(&String::new()));
    assert!(on(137).contains(&String::new()));
    assert!(!on(125).contains(&String::new()), "an empty map for Forge");
}

#[test]
fn the_court_that_players_fall_out_of_is_never_offered() {
    let bad = "hopper_map_variants/grif_asomatous_rigour.mvar";
    let there = |o: &&Offer| o.game == "halo4" && o.map_number == 125;
    assert!(all().iter().any(|o| there(&o)));
    assert!(
        all()
            .iter()
            .filter(there)
            .all(|o| !o.layouts.iter().any(|l| l == bad))
    );
}

#[test]
fn everything_that_can_be_chosen_without_more_is_among_it() {
    let mut p = plan();
    for game in 0..p.data.games.len() {
        p.change_title(game);
        for mode in 0..p.game().modes.len() {
            p.change_mode(mode);
            p.shuffle();
            let now = p.saved();
            let found = all().iter().any(|o| {
                (&o.game, &o.mode, &o.rule) == (&now.game, &now.mode, &now.rule)
                    && o.map == now.map
                    && o.layouts.contains(&now.layout)
            });
            assert!(found, "{now:?}");
        }
    }
}

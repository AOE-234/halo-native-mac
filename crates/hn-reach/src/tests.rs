use super::*;
use std::path::PathBuf;

fn content_path() -> PathBuf {
    let base = std::env::var_os("HALO_MCC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Desktop/Projects/Halo"));
    base.join("work/build/Content.json")
}

fn campaign(map: i32, players: u32) -> MatchOptions {
    MatchOptions {
        title: RULES.title,
        mode: 1,
        map,
        players,
        difficulty: 1,
        insertion: 0,
        mission: -1,
        variant: None,
        layout: None,
        seed: Some(1),
    }
}

#[test]
fn a_campaign_start_names_the_campaign() {
    let block = start_block(&campaign(179, 1), &Table::default(), 4660).unwrap();
    assert_eq!(block[0x10..0x14], 179i32.to_le_bytes());
    assert_eq!(block[0x24..0x2c], [1, 0, 0, 0, 1, 0, 0x11, 0x11]);
    assert_eq!(block[0x2f0..0x2f4], 1i32.to_le_bytes());
    assert!(
        start_block(&campaign(1, 1), &Table::default(), 1).is_err(),
        "no such map"
    );
    assert!(
        start_block(&campaign(179, 5), &Table::default(), 1).is_err(),
        "too many"
    );
}

/// Reads today's menu (never written): every choice in it gives start options.
#[test]
fn every_choice_of_the_menu_starts() {
    let menu = read_menu(&std::fs::read(content_path()).unwrap()).unwrap();
    let mut choices = 0;
    for mode in &menu.modes {
        for rule in &mode.rules {
            for level in mode.maps.iter().filter(|level| rule.fits(level)) {
                let layouts = level.layouts.iter().filter(|l| rule.takes(l)).map(Some);
                let original = rule.takes_original(level).then_some(None);
                for layout in original.into_iter().chain(layouts) {
                    let choice = mode.options(rule, level, layout, 2, 1).unwrap();
                    start_block(&choice, &Table::default(), 1)
                        .unwrap_or_else(|e| panic!("{} on {}: {e}", rule.name, level.name));
                    choices += 1;
                }
            }
        }
    }
    println!("{choices} choices");
    assert!(choices > 0);
}

#[test]
fn reach_has_its_own_second_colours() {
    let profile = hn_mcc::options::profile(&RULES, &Table::default().settings, 0);
    assert_eq!(profile[0x98..0x9c], (0xcau32 + 1).to_le_bytes());
}

#[test]
fn two_sided_firefight_needs_two() {
    let mut choice = campaign(210, 1);
    choice.mode = 5;
    choice.variant = Some("game_variants/HR_FF_versus_2turns.bin".into());
    assert!(start_block(&choice, &Table::default(), 1).is_err());
    choice.players = 2;
    assert!(start_block(&choice, &Table::default(), 1).is_ok());
}

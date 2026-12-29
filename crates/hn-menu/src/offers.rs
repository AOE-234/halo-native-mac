//! Everything the lobby offers, by its own [`MatchPlan`], for the checks: they play nothing that a player cannot choose.
use crate::{CollectionData, Creations, MatchPlan, Options};
use serde::Serialize;
use std::{collections::BTreeMap, sync::Arc};

/// One rule on one map, with every layout that it can be played with and every number of players.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub game: String,
    pub game_name: String,
    pub mode: String,
    pub mode_number: i32,
    pub rule: String,
    pub rule_name: String,
    pub mission: i32,
    pub map: String,
    pub map_name: String,
    pub map_number: i32,
    pub insertion: i32,
    pub layouts: Vec<String>,
    pub players: Vec<usize>,
}

/// With "more" switched on, which only adds to the lists.
pub fn offers(data: &Arc<CollectionData>) -> Vec<Offer> {
    let mut all: BTreeMap<_, Offer> = BTreeMap::new();
    let options = Options {
        more: true,
        ..Options::default()
    };
    let mut plan = MatchPlan::new(data.clone(), options, None, Creations::default());
    for seats in 1..=4 {
        plan.set_party_size(seats);
        for game in 0..data.games.len() {
            plan.change_title(game);
            for mode in 0..plan.game().modes.len() {
                plan.change_mode(mode);
                for rule in 0..plan.rules.len() {
                    plan.change_rule(rule);
                    let fits = plan.fitted(seats);
                    if !fits.is_ok_and(|p| p.rule().file == plan.rule().file) {
                        continue;
                    }
                    for map in 0..plan.maps.len() {
                        plan.change_map(map);
                        let (rule, level) = (plan.rule(), plan.level());
                        let place = (
                            game,
                            mode,
                            rule.file.clone(),
                            rule.mission,
                            level.key.clone(),
                        );
                        let offer = all.entry(place).or_insert_with(|| Offer {
                            game: plan.game().id.clone(),
                            game_name: plan.game().name.clone(),
                            mode: plan.mode().id.clone(),
                            mode_number: plan.mode().mode,
                            rule: rule.file.clone(),
                            rule_name: rule.name.clone(),
                            mission: rule.mission,
                            map: level.key.clone(),
                            map_name: level.name.clone(),
                            map_number: level.id,
                            insertion: level.insertion,
                            layouts: plan.layouts.iter().map(|l| l.file.clone()).collect(),
                            players: vec![],
                        });
                        if offer.players.last() != Some(&seats) {
                            offer.players.push(seats);
                        }
                    }
                }
            }
        }
    }
    all.into_values().collect()
}

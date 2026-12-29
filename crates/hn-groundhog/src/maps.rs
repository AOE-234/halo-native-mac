//! Every Halo 2 Anniversary multiplayer map the player can play, from Halo Couch's list (`HALO/work/catalog/curation/maps.tsv`). Films are left out.
pub use hn_h4::maps::{Kind, Map, map_of};

pub fn map(id: i32) -> Option<&'static Map> {
    MAPS.iter().find(|m| m.id == id)
}

pub const MAPS: [Map; 10] = [
    map_of(Kind::Multiplayer, 156, "ca_ascension.map", "Zenith"),
    map_of(Kind::Multiplayer, 158, "ca_coagulation.map", "Bloodline"),
    map_of(Kind::Multiplayer, 155, "ca_lockout.map", "Lockdown"),
    map_of(Kind::Multiplayer, 160, "ca_sanctuary.map", "Shrine"),
    map_of(Kind::Multiplayer, 159, "ca_warlock.map", "Warlord"),
    map_of(Kind::Multiplayer, 157, "ca_zanzibar.map", "Stonetown"),
    map_of(Kind::Multiplayer, 177, "ca_relic.map", "Remnant"),
    map_of(Kind::Multiplayer, 161, "ca_forge_skybox01.map", "Skyward"),
    map_of(Kind::Multiplayer, 162, "ca_forge_skybox02.map", "Nebula"),
    map_of(Kind::Multiplayer, 163, "ca_forge_skybox03.map", "Awash"),
];

//! Every Halo 4 map the player can play, from Halo Couch's list (`HALO/work/catalog/curation/maps.tsv`). Films are left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Campaign,
    Multiplayer,
    SpartanOps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Map {
    /// The engine's own number.
    pub id: i32,
    /// Below the engine's `maps` folder.
    pub file: &'static str,
    pub name: &'static str,
    pub kind: Kind,
}

pub const fn map_of(kind: Kind, id: i32, file: &'static str, name: &'static str) -> Map {
    Map {
        id,
        file,
        name,
        kind,
    }
}

pub fn map(id: i32) -> Option<&'static Map> {
    MAPS.iter().find(|m| m.id == id)
}

pub const MAPS: [Map; 48] = [
    map_of(Kind::Campaign, 104, "m10_crash.map", "Dawn"),
    map_of(Kind::Campaign, 105, "m020.map", "Requiem"),
    map_of(Kind::Campaign, 106, "m30_cryptum.map", "Forerunner"),
    map_of(Kind::Campaign, 107, "m60_rescue.map", "Infinity"),
    map_of(Kind::Campaign, 108, "m40_invasion.map", "Reclaimer"),
    map_of(Kind::Campaign, 109, "m70_liftoff.map", "Shutdown"),
    map_of(Kind::Campaign, 110, "m80_delta.map", "Composer"),
    map_of(Kind::Campaign, 111, "m90_sacrifice.map", "Midnight"),
    map_of(Kind::Multiplayer, 115, "ca_blood_cavern.map", "Abandon"),
    map_of(Kind::Multiplayer, 114, "ca_warhouse.map", "Adrift"),
    map_of(Kind::Multiplayer, 116, "z05_cliffside.map", "Complex"),
    map_of(Kind::Multiplayer, 126, "ca_forge_erosion.map", "Erosion"),
    map_of(Kind::Multiplayer, 117, "ca_blood_crash.map", "Exile"),
    map_of(Kind::Multiplayer, 118, "wraparound.map", "Haven"),
    map_of(Kind::Multiplayer, 125, "ca_forge_bonanza.map", "Impact"),
    map_of(Kind::Multiplayer, 119, "ca_gore_valley.map", "Longbow"),
    map_of(Kind::Multiplayer, 120, "ca_canyon.map", "Meltdown"),
    map_of(Kind::Multiplayer, 121, "z11_valhalla.map", "Ragnarok"),
    map_of(Kind::Multiplayer, 124, "ca_forge_ravine.map", "Ravine"),
    map_of(Kind::Multiplayer, 122, "ca_tower.map", "Solace"),
    map_of(Kind::Multiplayer, 123, "ca_redoubt.map", "Vortex"),
    map_of(Kind::Multiplayer, 129, "zd_02_grind.map", "Harvest"),
    map_of(Kind::Multiplayer, 130, "dlc_dejewel.map", "Shatter"),
    map_of(Kind::Multiplayer, 128, "dlc_dejunkyard.map", "Wreckage"),
    map_of(Kind::Multiplayer, 131, "ca_port.map", "Landfall"),
    map_of(Kind::Multiplayer, 132, "ca_deadlycrossing.map", "Monolith"),
    map_of(Kind::Multiplayer, 133, "ca_rattler.map", "Skyline"),
    map_of(Kind::Multiplayer, 134, "ca_spiderweb.map", "Daybreak"),
    map_of(Kind::Multiplayer, 135, "ca_basin.map", "Outcast"),
    map_of(Kind::Multiplayer, 136, "ca_highrise.map", "Perdition"),
    map_of(
        Kind::Multiplayer,
        127,
        "dlc_forge_island.map",
        "Forge Island",
    ),
    map_of(Kind::Multiplayer, 137, "ca_creeper.map", "Pitfall"),
    map_of(Kind::Multiplayer, 138, "ca_dropoff.map", "Vertigo"),
    map_of(Kind::SpartanOps, 140, "ff87_chopperbowl.map", "Quarry"),
    map_of(
        Kind::SpartanOps,
        141,
        "ff86_sniperalley.map",
        "Sniper Alley",
    ),
    map_of(Kind::SpartanOps, 142, "ff90_fortsw.map", "Fortress"),
    map_of(Kind::SpartanOps, 143, "ff84_temple.map", "The Refuge"),
    map_of(Kind::SpartanOps, 144, "ff82_scurve.map", "The Cauldron"),
    map_of(Kind::SpartanOps, 145, "ff81_courtyard.map", "The Gate"),
    map_of(Kind::SpartanOps, 146, "ff91_complex.map", "Galileo Base"),
    map_of(Kind::SpartanOps, 147, "ff92_valhalla.map", "Two Giants"),
    map_of(Kind::SpartanOps, 148, "dlc01_factory.map", "Lockup"),
    map_of(Kind::SpartanOps, 149, "ff151_mezzanine.map", "Control"),
    map_of(Kind::SpartanOps, 150, "ff153_caverns.map", "Warrens"),
    map_of(Kind::SpartanOps, 151, "ff152_vortex.map", "Cyclone"),
    map_of(Kind::SpartanOps, 152, "ff155_breach.map", "Harvester"),
    map_of(Kind::SpartanOps, 153, "ff154_hillside.map", "Apex"),
    map_of(Kind::SpartanOps, 154, "dlc01_engine.map", "Infinity"),
];

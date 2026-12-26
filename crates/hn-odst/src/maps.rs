//! Every map of this release that can be played, from Halo Couch's list (`HALO/work/catalog/curation/maps.tsv`).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Map {
    /// The engine's own number.
    pub id: i32,
    /// Below the engine's `maps` folder.
    pub file: &'static str,
    pub name: &'static str,
    pub campaign: bool,
}

pub fn map(id: i32) -> Option<&'static Map> {
    MAPS.iter().find(|m| m.id == id)
}

const fn map_of(id: i32, file: &'static str, name: &'static str, campaign: bool) -> Map {
    Map {
        id,
        file,
        name,
        campaign,
    }
}

pub const MAPS: [Map; 9] = [
    map_of(167, "h100.map", "Mombasa Streets", true),
    map_of(168, "sc100.map", "Tayari Plaza", true),
    map_of(169, "sc110.map", "Uplift Reserve", true),
    map_of(170, "sc120.map", "Kizingo Boulevard", true),
    map_of(171, "sc130.map", "ONI Alpha Site", true),
    map_of(172, "sc140.map", "NMPD HQ", true),
    map_of(173, "sc150.map", "Kikowani Station", true),
    map_of(174, "L200.map", "Data Hive", true),
    map_of(175, "l300.map", "Coastal Highway", true),
];

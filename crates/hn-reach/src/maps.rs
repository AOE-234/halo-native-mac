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

pub const MAPS: [Map; 40] = [
    map_of(179, "m10.map", "Winter Contingency", true),
    map_of(180, "m20.map", "ONI: Sword Base", true),
    map_of(181, "m30.map", "Nightfall", true),
    map_of(182, "m35.map", "Tip of the Spear", true),
    map_of(183, "m45.map", "Long Night of Solace", true),
    map_of(184, "m50.map", "Exodus", true),
    map_of(185, "m52.map", "New Alexandria", true),
    map_of(186, "m60.map", "The Package", true),
    map_of(187, "m70.map", "The Pillar of Autumn", true),
    map_of(189, "m70_bonus.map", "Lone Wolf", true),
    map_of(190, "50_panopticon.map", "Boardwalk", false),
    map_of(191, "70_boneyard.map", "Boneyard", false),
    map_of(192, "45_launch_station.map", "Countdown", false),
    map_of(193, "30_settlement.map", "Powerhouse", false),
    map_of(194, "52_ivory_tower.map", "Reflection", false),
    map_of(195, "35_island.map", "Spire", false),
    map_of(196, "20_sword_slayer.map", "Sword Base", false),
    map_of(197, "45_aftship.map", "Zealot", false),
    map_of(198, "dlc_slayer.map", "Anchor 9", false),
    map_of(199, "dlc_invasion.map", "Breakpoint", false),
    map_of(200, "dlc_medium.map", "Tempest", false),
    map_of(201, "condemned.map", "Condemned", false),
    map_of(202, "trainingpreserve.map", "Highlands", false),
    map_of(203, "cex_beaver_creek.map", "Battle Canyon", false),
    map_of(204, "cex_damnation.map", "Penance", false),
    map_of(205, "cex_timberland.map", "Ridgeline", false),
    map_of(206, "cex_prisoner.map", "Solitary", false),
    map_of(207, "cex_hangemhigh.map", "High Noon", false),
    map_of(208, "cex_headlong.map", "Breakneck", false),
    map_of(209, "forge_halo.map", "Forge World", false),
    map_of(210, "ff50_park.map", "Beachhead", false),
    map_of(211, "ff45_corvette.map", "Corvette", false),
    map_of(212, "ff20_courtyard.map", "Courtyard", false),
    map_of(213, "ff60_icecave.map", "Glacier", false),
    map_of(214, "ff70_holdout.map", "Holdout", false),
    map_of(215, "ff60_airview.map", "Outpost", false),
    map_of(216, "ff10_prototype.map", "Overlook", false),
    map_of(217, "ff30_waterfront.map", "Waterfront", false),
    map_of(218, "ff_unearthed.map", "Unearthed", false),
    map_of(219, "cex_ff_halo.map", "Installation 04", false),
];

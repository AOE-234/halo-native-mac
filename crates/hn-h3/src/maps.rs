//! Every map that is in this release, from Halo Couch's list (`HALO/work/catalog/curation/maps.tsv`).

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

const fn mission(id: i32, file: &'static str, name: &'static str) -> Map {
    Map {
        id,
        file,
        name,
        campaign: true,
    }
}
const fn arena(id: i32, file: &'static str, name: &'static str) -> Map {
    Map {
        id,
        file,
        name,
        campaign: false,
    }
}

/// 9 missions and 27 multiplayer maps. The two films before and after the campaign are not here.
pub const MAPS: [Map; 36] = [
    mission(70, "010_jungle.map", "Sierra 117"),
    mission(71, "020_base.map", "Crow's Nest"),
    mission(72, "030_outskirts.map", "Tsavo Highway"),
    mission(73, "040_voi.map", "The Storm"),
    mission(74, "050_floodvoi.map", "Floodgate"),
    mission(75, "070_waste.map", "The Ark"),
    mission(76, "100_citadel.map", "The Covenant"),
    mission(77, "110_hc.map", "Cortana"),
    mission(78, "120_halo.map", "Halo"),
    arena(79, "construct.map", "Construct"),
    arena(80, "salvation.map", "Epitaph"),
    arena(81, "guardian.map", "Guardian"),
    arena(82, "deadlock.map", "High Ground"),
    arena(83, "isolation.map", "Isolation"),
    arena(84, "zanzibar.map", "Last Resort"),
    arena(85, "chill.map", "Narrows"),
    arena(86, "shrine.map", "Sandtrap"),
    arena(87, "snowbound.map", "Snowbound"),
    arena(88, "cyberdyne.map", "The Pit"),
    arena(89, "riverworld.map", "Valhalla"),
    arena(90, "warehouse.map", "Foundry"),
    arena(91, "armory.map", "Rat’s Nest"),
    arena(92, "bunkerworld.map", "Standoff"),
    arena(93, "sidewinder.map", "Avalanche"),
    arena(94, "lockout.map", "Blackout"),
    arena(95, "ghosttown.map", "Ghost Town"),
    arena(96, "chillout.map", "Cold Storage"),
    arena(97, "descent.map", "Assembly"),
    arena(98, "spacecamp.map", "Orbital"),
    arena(99, "sandbox.map", "Sandbox"),
    arena(100, "fortress.map", "Citadel"),
    arena(101, "midship.map", "Heretic"),
    arena(102, "docks.map", "Longshore"),
    arena(220, "s3d_waterfall.map", "Waterfall"),
    arena(221, "s3d_edge.map", "Edge"),
    arena(222, "s3d_turf.map", "Icebox"),
];

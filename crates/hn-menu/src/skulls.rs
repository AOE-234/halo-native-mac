//! Campaign skulls. The collection numbers them the same way for all its games and passes them to an engine as one
//! 64-bit word. The order is that of `MCC-Win64-Shipping.exe` and of `Data/careerdb/careerdb.xml`; a test reads the
//! latter again. Halo Couch never offered them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Skull {
    /// The collection's own name.
    pub id: &'static str,
    pub name: &'static str,
    /// What it does, in one plain sentence.
    pub what: &'static str,
}

/// A skull's place here is its bit.
pub const SKULLS: [Skull; 38] = {
    const fn s(id: &'static str, name: &'static str, what: &'static str) -> Skull {
        Skull { id, name, what }
    }
    [
        s("anger", "Anger", "Enemies shoot faster and more often."),
        s("assassins", "Assassins", "Every enemy is almost invisible."),
        s("bandanna", "Bandana", "You never run out of ammo."),
        s(
            "black_eye",
            "Black Eye",
            "Your shield only refills when you hit an enemy up close.",
        ),
        s("blind", "Blind", "Your weapon and all displays are hidden."),
        s(
            "bonded_pair",
            "Bonded Pair",
            "When one player dies, the other hits harder for a while.",
        ),
        s("boom", "Boom", "Explosions reach twice as far."),
        s("catch", "Catch", "Enemies throw and drop more grenades."),
        s(
            "cowbell",
            "Cowbell",
            "Explosions throw things much further.",
        ),
        s(
            "envy",
            "Envy",
            "Your flashlight becomes a cloak that hides you.",
        ),
        s(
            "eye_patch",
            "Eye Patch",
            "The game no longer helps you aim.",
        ),
        s("famine", "Famine", "Dropped weapons hold half the ammo."),
        s(
            "feather",
            "Feather",
            "Hits up close send everyone flying further.",
        ),
        s("fog", "Fog", "Your motion tracker is off."),
        s("foreign", "Foreign", "You cannot pick up Covenant weapons."),
        s("ghost", "Ghost", "Enemies do not flinch when you hit them."),
        s(
            "grunt_birthday_party",
            "Grunt Birthday Party",
            "Grunts burst into confetti when shot in the head.",
        ),
        s(
            "grunt_funeral",
            "Grunt Funeral",
            "Grunts explode when they die.",
        ),
        s(
            "iron",
            "Iron",
            "A death sends everyone back. Alone, the mission restarts.",
        ),
        s(
            "iwhbyd",
            "IWHBYD",
            "Characters say their rare lines more often.",
        ),
        s(
            "jacked",
            "Jacked",
            "You can only get a vehicle by taking it from its driver.",
        ),
        s(
            "malfunction",
            "Malfunction",
            "Each time you come back, part of your display is broken.",
        ),
        s(
            "masterblaster",
            "Masterblaster",
            "For two: one has shields and fists, one has ammo. You swap.",
        ),
        s("mythic", "Mythic", "Enemies have more health."),
        s(
            "pinata",
            "Piñata",
            "Enemies drop grenades when you punch them.",
        ),
        s(
            "prophet_birthday_party",
            "Prophet Birthday Party",
            "Punching a Prophet plays a guitar.",
        ),
        s("recession", "Recession", "Every shot uses twice the ammo."),
        s(
            "scarab",
            "Scarab",
            "Every weapon you hold fires a Scarab’s beam.",
        ),
        s(
            "so_angry",
            "So Angry",
            "Angry Brutes explode if you leave them too long.",
        ),
        s(
            "sputnik",
            "Sputnik",
            "Everything is lighter and flies further.",
        ),
        s(
            "streaking",
            "Streaking",
            "Your shield slowly drains. Each kill refills some of it.",
        ),
        s("swarm", "Swarm", "Hunters are much stronger."),
        s(
            "thats_just_wrong",
            "That’s Just Wrong",
            "Enemies notice you sooner.",
        ),
        s(
            "they_come_back",
            "They Come Back",
            "Flood that rise from the dead are much more dangerous.",
        ),
        s(
            "thunderstorm",
            "Thunderstorm",
            "Most enemies are of a higher rank.",
        ),
        s(
            "tilt",
            "Tilt",
            "Enemies resist more, but their weak spots are weaker.",
        ),
        s(
            "tough_luck",
            "Tough Luck",
            "Enemies always dodge, charge in anger and never flee.",
        ),
        s(
            "boots_off_the_ground",
            "Acrophobia",
            "Press jump twice to fly.",
        ),
    ]
};

/// The skulls a game's campaign offers, as bits.
pub fn skulls_of(game: &str) -> u64 {
    match game {
        "halo1" => 0x35_25a7_ecdd,
        "halo2" => 0x27_ffff_beff,
        "halo3" => 0x3f_95fd_edfd,
        "halo3odst" => 0x3d_95fd_cdfd,
        "haloreach" | "halo4" => 0x3c_008d_299c,
        _ => 0,
    }
}

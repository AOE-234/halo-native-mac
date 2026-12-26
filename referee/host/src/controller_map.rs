//! Classic Halo 2 reads the analog axes from input(), but needs a separate
//! per-profile table to translate digital controls and triggers into actions.
//! Layout: s_gamepad_mapping in libmcc/input/input.h for the local 1.3528
//! collection. The lobby already converts the player's chosen layout into
//! standard buttons, so this table must stay independent of the LT/R3 swap.

const LT: u8 = 0;
const RT: u8 = 1;
const UP: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 5;
const VIEW: u8 = 7;
const LEFT_CLICK: u8 = 8;
const RIGHT_CLICK: u8 = 9;
const LB: u8 = 10;
const RB: u8 = 11;
const A: u8 = 12;
const B: u8 = 13;
const X: u8 = 14;
const Y: u8 = 15;
const UNBOUND: u8 = 0xff;

pub const fn halo2() -> [u8; 66] {
    // There are gaps for keyboard-only and editor actions. Zero means LT.
    let mut map = [UNBOUND; 66];
    map[0] = A; // Jump
    map[1] = RIGHT; // Switch grenades
    map[2] = RB; // Hold for action
    map[3] = RB; // Reload
    map[4] = Y; // Change weapons
    map[5] = B; // Melee
    map[6] = UP; // Flashlight or active camouflage
    map[7] = LT; // Grenade
    map[8] = RT; // Right weapon
    map[9] = LEFT_CLICK; // Crouch
    map[10] = RIGHT_CLICK; // Zoom
    map[13] = Y; // Pick up a second weapon
    map[15] = B; // Banshee bomb
    map[20] = VIEW; // Scoreboard / alternate view
    map[21] = A; // Vehicle tricks
    map[22] = A;
    map[24] = LT; // Vehicle secondary fire
    map[49] = LT; // Left weapon
    map[55] = RB; // Reload secondary
    map[56] = LEFT; // Previous grenade
    map[58] = Y; // Loadout menu
    map[62] = A; // Ascend
    map[63] = LB; // Descend
    map[64] = X; // Alternate flashlight
    map[65] = RIGHT; // Next grenade
    map
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classic_actions_and_unused_slots_do_not_share_the_grenade_button() {
        let m = halo2();
        assert_eq!(
            [m[0], m[2], m[3], m[4], m[5], m[7], m[8], m[9], m[10]],
            [12, 11, 11, 15, 13, 0, 1, 8, 9]
        );
        assert_eq!(
            m.iter()
                .enumerate()
                .filter_map(|(i, &b)| (b == 0).then_some(i))
                .collect::<Vec<_>>(),
            [7, 24, 49]
        );
        assert!(m.iter().all(|&b| b <= 15 || b == 255));
    }
}

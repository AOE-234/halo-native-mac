# On-foot controller labels

The columns name Xbox positions before player preferences. Halo 2 receives its own 66-byte table. The host profile in `hn-mcc/src/options.rs` supplies no other button preset. The captures below distinguish the game's base layout from MCC's Universal Default. Each JSON name refers to `Data/BuiltInData` in the local collection.

| Engine | LB | RB | X | B | Left click | D-pad left/right for grenades | Source |
|---|---|---|---|---|---|---|---|
| halo1 | Flashlight | Melee | Reload, pick up | Grenade type | crouch | no | Halo1Controller.json, base line 74. Blood Gulch, melee at step 808. |
| halo2 |  | Reload, pick up | Flashlight | Melee | crouch | yes | hn-h2/src/callbacks.rs mapping and referee/host/src/controller_map.rs. LB descends in vehicles. |
| groundhog | Equipment | Melee | Reload, pick up | Crouch | sprint if enabled | no | Halo2AController.json, base line 2. Lockdown, melee 808, reload 958, crouch 1120 and zoom 1717. |
| halo3 | Grenade type | Reload, pick up | Equipment | Melee | crouch | no | Halo3Controller.json, base line 136 and first preset agree on these controls. |
| halo3odst | Grenade type | Reload, pick up | VISR | Melee | crouch | no | Halo3ODSTController.json, base line 147 and first preset agree. X operates the visor. |
| halo4 | Armor ability | Melee | Reload, pick up | Crouch | sprint | yes | Halo4Controller.json, base line 120. Haven, melee 818, reload 971, crouch 1120 and sprint 1432. |
| haloreach | Armor ability | Melee | Reload, pick up | Grenade type | crouch | no | HaloReachController.json, base line 123. Countdown, melee 818, reload 971, ability 1278 and weapon change 1625. |

All seven use A to jump, Y to change weapons, RT to fire, LT to throw and right click to zoom when supported. `Seat::route` in `hn-menu/src/pads.rs` swaps LT with right click by default. Classic restores both. Swapped shoulders exchange each trigger and bumper before that swap. Southpaw exchanges the two stick axes only. Inversion affects look vertically. An alternate chord for a missing click uses the pad's own trigger or bumper label.

The evidence covers on-foot play. CE spawned with a plasma pistol, so X reload had no visible effect. Anniversary's shared table names equipment and sprint, but the Lockdown loadout demonstrated neither. Its file assigns RB to both melee and grenade selection. The page shows the observed melee and makes no claim that both arrows cycle grenades. Action availability depends on weapon, inventory and rules.

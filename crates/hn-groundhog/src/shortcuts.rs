//! The shaders of Halo 2 Anniversary's multiplayer that hn-d3d11 may do in a shorter way: see [`Shortcuts`]. Found by reading the converted
//! code of every shader of its kind (work/reports/10wh-gpu-hunt.md).
use hn_abi::pipeline::{ShaderId, Shortcuts};

pub static SHORTCUTS: Shortcuts = Shortcuts {
    stamps: &[(
        ShaderId::named(0x6f99e358_61348daa_a80472a0_4453c733),
        ShaderId::named(0x6dc04d86_da6fe9f0_27e61749_7a53aa5c),
    )],
    particles: &[
        (ShaderId::named(0x05b51862_cfeec869_6d457b0e_2958e312), 0),
        (ShaderId::named(0x9c6a37f1_ce02407d_e92a0446_89a03427), 0),
        (ShaderId::named(0x6e824c4e_b42c8baa_3503247f_1ac33e62), 1),
        (ShaderId::named(0xd7d0164e_c6204710_72ad0123_afb9b689), 1),
    ],
    blurs: &[
        (
            ShaderId::named(0xe3cb3cef_6e5c51b9_bdd5fd51_91a8abab),
            ShaderId::named(0xd6f8b904_cef8bbf0_edd4299e_02bcf23e),
        ),
        (
            ShaderId::named(0x8fad0965_0220b3dd_11f8bc8e_49c4f7a4),
            ShaderId::named(0xfda77c8a_cdbbe463_d6cfc304_b5d1bc22),
        ),
    ],
};

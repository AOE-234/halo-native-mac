//! The shaders of Halo 3, ODST and Reach that hn-d3d11 may do in a shorter way: see [`Shortcuts`]. Found by reading the converted
//! code of every shader of its kind (work/reports/10wh-gpu-hunt.md).
use hn_abi::pipeline::{ShaderId, Shortcuts};

pub static SHORTCUTS: Shortcuts = Shortcuts {
    stamps: &[(
        ShaderId::named(0x316ce447_8a4dae24_0a5336e0_615c90f8),
        ShaderId::named(0x537b7530_40d5c2fd_dfcd057d_e837462e),
    )],
    particles: &[
        (ShaderId::named(0x0ed5f448_847bb1a9_dca0b0a1_100eccdf), 3),
        (ShaderId::named(0x28e08422_cabc8b0e_38f2c54d_7777586c), 3),
        (ShaderId::named(0x5d2e5b63_b5cd83ba_6a54c1fd_081f1df5), 1),
        (ShaderId::named(0x38d9b5e4_233a0f4a_24609375_3f799b14), 1),
    ],
    blurs: &[],
};

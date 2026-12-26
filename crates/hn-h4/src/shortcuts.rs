//! The shaders of Halo 4 that hn-d3d11 may do in a shorter way: see [`Shortcuts`]. Found by reading the converted
//! code of every shader of its kind (work/reports/10wh-gpu-hunt.md).
use hn_abi::pipeline::{ShaderId, Shortcuts};

pub static SHORTCUTS: Shortcuts = Shortcuts {
    stamps: &[(
        ShaderId::named(0x20e32969_7fd145d2_846aa6d7_65ff0a01),
        ShaderId::named(0x8787cd96_d899d185_cc9530f7_96c25a6d),
    )],
    particles: &[
        (ShaderId::named(0x87f84c74_deabacf5_0b43b1a4_095f96cb), 0),
        (ShaderId::named(0xd981400e_f42e3d00_8fdb21f3_24b7770b), 0),
        (ShaderId::named(0x92c7f079_5efcb926_da260c85_17af9a33), 1),
        (ShaderId::named(0xabd64baa_93cf66db_76153fae_10a90f25), 1),
        (ShaderId::named(0xca3285a9_33316298_53f1cd64_4c24ecb2), 1),
        (ShaderId::named(0xd3879251_6045423f_da271891_4151b1d1), 1),
    ],
    blurs: &[
        (
            ShaderId::named(0x44b2ccaa_8bc3756a_7a2460fe_c2114ebd),
            ShaderId::named(0x67d45528_c2891925_6f9bfae5_c38b9c5c),
        ),
        (
            ShaderId::named(0xa9983b45_19779620_763366aa_b5baee36),
            ShaderId::named(0x65871f91_768b9bc3_e5f44a44_a83d8fe7),
        ),
    ],
};

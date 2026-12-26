//! The files of release 1.3528.0.0 that the native game is made from. Any other file is refused.
use hn_abi::HostResult;
pub use hn_h3::files::GameFile;
use std::path::{Path, PathBuf};

pub const ENGINE: GameFile = GameFile {
    path: "haloreach/haloreach.dll",
    sha256: "738dd2d24ea3aea12e1ee9aa4a61094bf116027d42004c35a19e5048608b0894",
};

/// Byte for byte the same as Halo 3's, so they are converted once (`build/shared-objs`).
pub const COMPANIONS: [GameFile; 5] = [
    GameFile {
        path: "MCC/Binaries/Win64/bink2w64.dll",
        sha256: "084540c578eaeccd38b319f641cfbdcfff34b7ec5ad90dd71f5a2cf6a61e3f40",
    },
    GameFile {
        path: "haloreach/waves/L360.dll",
        sha256: "ad18ff2df8f8821553a3edf4c1be617c89df4d55f4911b9fb9506dd65e887e5f",
    },
    GameFile {
        path: "haloreach/waves/Q10.dll",
        sha256: "f18308742b2f7509c37489cc0f47cd536593b2134c33f5025705f26fe66f19e7",
    },
    GameFile {
        path: "haloreach/waves/WaveShell-Xbox.dll",
        sha256: "5c5675e3ac91decbc4bb2a9918c618503e9551da737ed3e1e346754ae6c45485",
    },
    GameFile {
        path: "haloreach/waves/WavesLibDLL.dll",
        sha256: "e9d2352d87fc39a1396197d8b05c8223a0ffba2757fc73fb87bab2aa27ef7ab1",
    },
];

/// The fixed place of the engine's image. 1 to 5 are the companions, as for Halo 3; every engine that is linked into the
/// program needs its own, because converted functions are named by their place.
pub const ENGINE_SLOT: u32 = 7;

/// The engine, then its companions.
pub fn verify_all(collection: &Path) -> HostResult<Vec<PathBuf>> {
    std::iter::once(&ENGINE)
        .chain(&COMPANIONS)
        .map(|file| file.verify(collection))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_refused() {
        assert!(verify_all(Path::new("/nonexistent")).is_err());
    }

    #[test]
    fn the_companions_are_those_of_halo_3() {
        for (ours, theirs) in COMPANIONS.iter().zip(hn_h3::files::COMPANIONS) {
            assert_eq!(ours.sha256, theirs.sha256);
        }
    }
}

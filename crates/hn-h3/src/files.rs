//! The files of release 1.3528.0.0 that the native game is made from. Any other file is refused.
use hn_abi::{HostError, HostResult};
use hn_mcc::{hex, sha256_file};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameFile {
    /// Below the collection's folder.
    pub path: &'static str,
    pub sha256: &'static str,
}

pub const ENGINE: GameFile = GameFile {
    path: "halo3/halo3.dll",
    sha256: "b209d8454b12dc77e54ccd2c9924ec8d44b8619d21cf98e36ffaf601e67efb63",
};

/// Bink (films) and the four Waves files (sound effects). Converted like the engine. What else the engine asks for
/// (sound, shader compiler, Microsoft's C++ library) is written by us, so those files are not needed.
pub const COMPANIONS: [GameFile; 5] = [
    GameFile {
        path: "MCC/Binaries/Win64/bink2w64.dll",
        sha256: "084540c578eaeccd38b319f641cfbdcfff34b7ec5ad90dd71f5a2cf6a61e3f40",
    },
    GameFile {
        path: "halo3/waves/L360.dll",
        sha256: "ad18ff2df8f8821553a3edf4c1be617c89df4d55f4911b9fb9506dd65e887e5f",
    },
    GameFile {
        path: "halo3/waves/Q10.dll",
        sha256: "f18308742b2f7509c37489cc0f47cd536593b2134c33f5025705f26fe66f19e7",
    },
    GameFile {
        path: "halo3/waves/WaveShell-Xbox.dll",
        sha256: "5c5675e3ac91decbc4bb2a9918c618503e9551da737ed3e1e346754ae6c45485",
    },
    GameFile {
        path: "halo3/waves/WavesLibDLL.dll",
        sha256: "e9d2352d87fc39a1396197d8b05c8223a0ffba2757fc73fb87bab2aa27ef7ab1",
    },
];

impl GameFile {
    /// Where it is, if it is the right one.
    pub fn verify(&self, collection: &Path) -> HostResult<PathBuf> {
        let path = collection.join(self.path);
        let found = hex(&sha256_file(&path)?);
        if found != self.sha256 {
            return Err(HostError(format!(
                "{} is from another version of the game ({found})",
                path.display()
            )));
        }
        Ok(path)
    }
}

/// Below the game's folder: where the Waves companion makes a folder for its settings. It gives up without it.
pub const SOUND_SETTINGS: &str = r"halo3\waves\Plug-In Settings\";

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
    fn another_file_is_refused() {
        let folder = std::env::temp_dir().join(format!("hn-h3-files-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("halo3")).unwrap();
        assert!(verify_all(&folder).is_err(), "missing");
        std::fs::write(folder.join(ENGINE.path), "MZ").unwrap();
        let error = ENGINE.verify(&folder).unwrap_err().0;
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(error.contains("another version"), "{error}");
    }
}

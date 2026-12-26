//! The files of release 1.3528.0.0 that the native game is made from. Any other file is refused.
use hn_abi::{HostError, HostResult};
use hn_mcc::{hex, sha256_file};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameFile {
    /// Below the collection's folder.
    pub path: &'static str,
    pub sha256: &'static str,
    /// The image slot the code was converted for (`hn_abi::memory::image_base`).
    pub slot: u32,
}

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

pub const ENGINE: GameFile = GameFile {
    path: "halo4/halo4.dll",
    sha256: "7c53e7d5bc9848545a1b70e2768242479336fba1b7630d7ab955f7fd0c34fa84",
    slot: 0,
};

/// Bink, the films. One converted copy serves every game, so it has the slot Halo 3 gives it.
pub const BINK: GameFile = GameFile {
    path: "MCC/Binaries/Win64/bink2w64.dll",
    sha256: "084540c578eaeccd38b319f641cfbdcfff34b7ec5ad90dd71f5a2cf6a61e3f40",
    slot: 1,
};
pub const COMPANIONS: [GameFile; 1] = [BINK];

/// The engine, then its companions.
pub fn verify_all(collection: &Path) -> HostResult<Vec<PathBuf>> {
    std::iter::once(&ENGINE)
        .chain(&COMPANIONS)
        .map(|file| file.verify(collection))
        .collect()
}

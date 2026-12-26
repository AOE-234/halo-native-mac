//! The engine's file of release 1.3528.0.0. The companion is Halo 4's: `hn_h4::files::BINK`.
use hn_abi::HostResult;
use hn_h4::files::GameFile;
use std::path::{Path, PathBuf};

pub const ENGINE: GameFile = GameFile {
    path: "groundhog/groundhog.dll",
    sha256: "e51dda124799246a856af47d2888e057394424a0c9c8e92ae9099896164e6190",
    slot: 0,
};

/// The engine, then its companions.
pub fn verify_all(collection: &Path) -> HostResult<Vec<PathBuf>> {
    super::FILES
        .iter()
        .map(|file| file.verify(collection))
        .collect()
}

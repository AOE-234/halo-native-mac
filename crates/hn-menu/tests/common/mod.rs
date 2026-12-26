//! the user's own game files, only read, and a private folder that is gone after the test.
#![allow(dead_code)]
use hn_menu::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

/// Halo Couch's project folder. `HN_HALO_FOLDER` names another one.
pub fn halo() -> PathBuf {
    std::env::var_os("HN_HALO_FOLDER").map_or_else(
        || {
            Path::new(&std::env::var_os("HOME").unwrap())
                .join("Desktop/Projects/Halo")
        },
        PathBuf::from,
    )
}
pub fn collection() -> PathBuf {
    halo().join("Library/Halo The Master Chief Collection")
}
pub fn data() -> Arc<CollectionData> {
    static CACHE: OnceLock<Arc<CollectionData>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            Arc::new(CollectionData::load(halo().join("work/build/Content.json")).unwrap())
        })
        .clone()
}
pub fn plan() -> MatchPlan {
    MatchPlan::new(data(), Options::default(), None, Creations::default())
}
pub fn title(p: &mut MatchPlan, id: &str) {
    p.change_title(p.data.games.iter().position(|g| g.id == id).unwrap());
}
pub fn mode(p: &mut MatchPlan, id: &str) {
    p.change_mode(p.game().modes.iter().position(|m| m.id == id).unwrap());
}

pub const SCREEN: Screen = Screen {
    width: 3840,
    height: 2160,
    hz: 120,
};

pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("hn-menu-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    /// The real collection, read only, with a private folder of our own.
    pub fn places(&self) -> Places {
        Places::open(&self.0.join("private"), &collection()).unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn launch(p: &MatchPlan, seats: usize, places: &Places) -> Result<LaunchRequest, String> {
    LaunchRequest::for_match(p, &[0, 1, 2, 3, 4][..seats.min(5)], places, SCREEN)
}

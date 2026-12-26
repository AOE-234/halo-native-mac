//! Resolve the anniversary renderer's full shader keys before the menu. No
//! compiler is available during play. Even the two colliding zfill keys
//! have distinct spellings in the source directory.
use crate::particles::{HULL, PROJECTED, WORLD};
use hn_abi::{HostError, HostResult, loud_stop, pipeline::ShaderId};
use std::collections::HashMap;
pub struct Cache(HashMap<String, HashMap<Vec<u8>, ShaderId>>);
impl Cache {
    pub fn read(data: &[u8]) -> HostResult<Self> {
        let err = || HostError("bad Halo 2 shader permutation table".into());
        let doc: serde_json::Value =
            serde_json::from_slice(data).map_err(|e| HostError(e.to_string()))?;
        let mut families = HashMap::new();
        let mut count = 0;
        for (name, family) in doc.as_object().ok_or_else(err)? {
            let mut table = HashMap::new();
            for (key, id) in family["choices"].as_object().ok_or_else(err)? {
                if key.is_empty() || !key.len().is_multiple_of(2) || !key.is_ascii() {
                    return Err(err());
                }
                let key = (0..key.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&key[i..i + 2], 16).map_err(|_| err()))
                    .collect::<HostResult<Vec<_>>>()?;
                let id = ShaderId::try_from(id.as_str().ok_or_else(err)?.to_owned())
                    .map_err(HostError)?;
                if !matches!(key[0], 1 | 2 | 5 | 6) || table.insert(key, id).is_some() {
                    return Err(err());
                }
                count += 1;
            }
            families.insert(name.clone(), table);
        }
        if count != 38081 || families.len() != 36 {
            return Err(err());
        }
        Ok(Self(families))
    }
    /// The first byte is stage, followed by one-based define numbers.
    pub fn find(&self, family: &str, key: &[u8]) -> Option<ShaderId> {
        let id = *self.0.get(family)?.get(key)?;
        match key.first()? {
            1 | 2 => Some(id),
            5 if family == "common_pc_sm50_particles" && matches!(id, PROJECTED | WORLD) => {
                Some(id)
            }
            6 if family == "common_pc_sm50_particles" && id == HULL => Some(id),
            _ => None,
        }
    }
    pub fn require(&self, family: &str, key: &[u8]) -> ShaderId {
        self.find(family, key).unwrap_or_else(|| {
            loud_stop(&format!(
                "unsupported Halo 2 shader {family} key {key:02x?}"
            ))
        })
    }
}
#[test]
#[ignore = "needs HN_H2_OUTPUT, the folder with permutations.json"]
fn all_keys() {
    let dir = std::env::var_os("HN_H2_OUTPUT").expect("HN_H2_OUTPUT");
    let bytes = std::fs::read(std::path::Path::new(&dir).join("permutations.json")).unwrap();
    let cache = Cache::read(&bytes).unwrap();
    let p = "common_pc_sm50_particles";
    assert_eq!(cache.require(p, &[6, 1, 15]), HULL);
    assert_eq!(cache.require(p, &[5, 1, 2, 15]), WORLD);
    assert_eq!(cache.require(p, &[5, 1, 2, 15, 17]), PROJECTED);
    let mut stopped = std::collections::BTreeSet::new();
    for (name, entries) in &cache.0 {
        for (key, id) in entries {
            if cache.find(name, key).is_none() {
                assert!(matches!(key[0], 5 | 6));
                stopped.insert(*id);
            }
        }
    }
    assert_eq!(stopped.len(), 120);
    assert!(cache.find(p, &[1, 0]).is_none());
}

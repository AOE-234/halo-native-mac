//! What hn-build reads: the pipeline list, in its own form or as hn-pipelines writes it, and packs of Direct3D shaders.
use hn_abi::pipeline::{PipelineDesc, ShaderId};
use hn_shaders::{Res, dxbc::Dxbc};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path, sync::Arc};

/// The pipeline list, as JSON. `hn-build captures` writes this form from recordings.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineList {
    /// 1
    pub schema: u32,
    /// Where it came from, for people.
    pub source: String,
    pub pipelines: Vec<Named>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Named {
    /// What messages call it. No two are the same.
    pub name: String,
    pub desc: PipelineDesc,
}

/// hn-pipelines' form, from the map files. It has no names: each entry's first rule and its place in the list make one.
#[derive(Deserialize)]
struct MapList {
    schema: u32,
    maps: Vec<String>,
    pipelines: Vec<FromMaps>,
}

/// Either form. Only the map form names its maps, and one list cannot be read as the other.
#[derive(Deserialize)]
#[serde(untagged)]
enum Form {
    Maps(MapList),
    Named(PipelineList),
}

#[derive(Deserialize)]
struct FromMaps {
    #[serde(flatten)]
    desc: PipelineDesc,
    rules: Vec<String>,
}

impl From<MapList> for PipelineList {
    fn from(list: MapList) -> Self {
        let name = |(i, p): (usize, FromMaps)| Named {
            name: format!("{}-{i:04}", p.rules.first().map_or("no-rule", |r| r)),
            desc: p.desc,
        };
        Self {
            schema: list.schema,
            source: format!("{} maps", list.maps.len()),
            pipelines: list.pipelines.into_iter().enumerate().map(name).collect(),
        }
    }
}

pub fn read(path: &Path) -> Res<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write(path: &Path, bytes: &[u8]) -> Res<()> {
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Res<T> {
    serde_json::from_slice(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Res<()> {
    write(
        path,
        &serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
}

impl PipelineList {
    fn parse(json: &[u8]) -> Res<Self> {
        match serde_json::from_slice(json) {
            Ok(Form::Maps(list)) => Ok(list.into()),
            Ok(Form::Named(list)) => Ok(list),
            // "matches neither" helps nobody. Reading it as the one it looks like tells what is wrong, and where.
            Err(_) => {
                #[derive(Deserialize)]
                struct Look {
                    maps: Option<serde::de::IgnoredAny>,
                }
                let look: Look = serde_json::from_slice(json).map_err(|e| e.to_string())?;
                let why = match look.maps {
                    Some(_) => serde_json::from_slice::<MapList>(json).err(),
                    None => serde_json::from_slice::<Self>(json).err(),
                };
                Err(why.map_or("neither form of list".into(), |e| e.to_string()))
            }
        }
    }

    pub fn load(path: &Path) -> Res<Self> {
        let list = Self::parse(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
        if list.schema != 1 {
            return Err(format!(
                "{}: schema {} is not 1",
                path.display(),
                list.schema
            ));
        }
        Ok(list)
    }
}

/// Direct3D shaders by the checksum inside them. A pack is each shader's length (4 bytes) and bytes, one after another.
#[derive(Default)]
pub struct Shaders(pub HashMap<ShaderId, Arc<Vec<u8>>>);

impl Shaders {
    /// Refuses damaged shaders, and two different ones with the same checksum inside.
    pub fn add(&mut self, code: &[u8]) -> Res<ShaderId> {
        let id = Dxbc::parse(code)?.id;
        match self.0.get(&id) {
            Some(old) if old.as_slice() != code => {
                return Err(format!("two different shaders are called {id}"));
            }
            Some(_) => {}
            None => drop(self.0.insert(id, Arc::new(code.to_vec()))),
        }
        Ok(id)
    }

    pub fn add_pack(&mut self, path: &Path) -> Res<()> {
        let raw = read(path)?;
        let mut r = hn_shaders::bytes::Reader::new(&raw);
        while r.end().is_err() {
            let one = r.bytes().and_then(|code| self.add(code));
            one.map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }

    /// In the order of their names, so that the same shaders make the same file.
    pub fn sorted(&self) -> Vec<(ShaderId, Arc<Vec<u8>>)> {
        let mut all: Vec<_> = self
            .0
            .iter()
            .map(|(id, code)| (*id, code.clone()))
            .collect();
        all.sort();
        all
    }

    pub fn write_pack(&self, path: &Path) -> Res<()> {
        let mut w = hn_shaders::bytes::Writer::default();
        self.sorted().iter().for_each(|(_, code)| w.bytes(code));
        write(path, &w.0)
    }

    pub fn get(&self, id: ShaderId) -> Res<&Arc<Vec<u8>>> {
        self.0
            .get(&id)
            .ok_or_else(|| format!("shader {id} is in none of the packs"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_from_the_maps_gets_names_and_keeps_its_descriptions() {
        let id = "ab".repeat(16);
        let text = format!(
            r#"{{"schema":1,"maps":["a","b"],"rules":{{"compute":"why"}},"fixed":[],"pipelines":[
            {{"kind":"compute","cs":"{id}","rules":["compute"],"tags":["cmpu"],"fixed":[],"maps":2}}]}}"#
        );
        let list = PipelineList::parse(text.as_bytes()).unwrap();
        assert_eq!((list.schema, list.source.as_str()), (1, "2 maps"));
        assert_eq!(list.pipelines[0].name, "compute-0000");
        let PipelineDesc::Compute(c) = &list.pipelines[0].desc else {
            panic!("not a compute pipeline");
        };
        assert_eq!(c.cs.to_string(), id);

        // The other form keeps its names, and what is wrong with either is still told.
        let named = format!(
            r#"{{"schema":1,"source":"here","pipelines":[{{"name":"one","desc":{{"kind":"compute","cs":"{id}"}}}}]}}"#
        );
        let list = PipelineList::parse(named.as_bytes()).unwrap();
        assert_eq!((&*list.source, &*list.pipelines[0].name), ("here", "one"));
        let wrong = |text: &str| PipelineList::parse(text.as_bytes()).err().unwrap();
        assert!(wrong(&named.replace("source", "sauce")).contains("sauce"));
        assert!(wrong(&text.replace("\"rules\":[", "\"rule\":[")).contains("rules"));
    }
}

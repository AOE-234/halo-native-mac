//! Which compiled shaders of the maps no pipeline uses, and where each of them sits. A pass that was missed shows up here
//! as an entry point that many templates have shaders for and no rule asks for.
use crate::left_out::LeftOut;
use crate::map::Result;
use crate::shaders_of;
use crate::tags::{Codes, Reader};
use hn_abi::pipeline::{PipelineDesc, ShaderId};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Places a shader is found in, in words.
#[derive(Default)]
pub struct Sources(BTreeMap<ShaderId, BTreeSet<String>>);

impl Sources {
    pub fn add(&mut self, id: Option<ShaderId>, place: impl FnOnce() -> String) {
        if let Some(id) = id {
            self.0.entry(id).or_default().insert(place());
        }
    }
    pub fn merge(&mut self, other: Self) {
        for (id, places) in other.0 {
            self.0.entry(id).or_default().extend(places);
        }
    }
}

/// The shaders without a pipeline, by place.
pub struct Unused(BTreeMap<ShaderId, String>);

impl Unused {
    pub fn new<'a>(
        codes: &Codes,
        sources: &Sources,
        list: impl Iterator<Item = &'a PipelineDesc>,
    ) -> Self {
        let used: BTreeSet<ShaderId> = list.flat_map(shaders_of).collect();
        let place = |id| {
            sources.0.get(id).map_or("in no list".into(), |p| {
                p.iter().cloned().collect::<Vec<_>>().join("; ")
            })
        };
        Self(
            codes
                .keys()
                .filter(|id| !used.contains(id))
                .map(|id| (*id, place(id)))
                .collect(),
        )
    }
    pub fn count(&self) -> usize {
        self.0.len()
    }
    /// Everything that a list leaves out: these, and what its rules tried and could not list.
    pub fn and(&self, tried: &BTreeMap<String, u64>) -> LeftOut {
        let mut all = LeftOut::new();
        for (why, n) in tried {
            *all.entry(format!("tried: {why}")).or_default() += n;
        }
        for place in self.0.values() {
            *all.entry(format!("unused: {place}")).or_default() += 1;
        }
        all
    }
    pub fn report(&self) -> Value {
        let mut places: BTreeMap<&str, usize> = BTreeMap::new();
        for place in self.0.values() {
            *places.entry(place).or_default() += 1;
        }
        json!(places)
    }
}

fn last(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

/// Where Halo 3's tag kinds keep their shaders. The reader has read them all already and answers from memory.
pub fn odst_sources(reader: &mut Reader<'_>) -> Result<Sources> {
    let map = reader.map;
    let mut all = Sources::default();
    let own = |reader: &mut Reader<'_>, tag, place: &dyn Fn(u8) -> String, all: &mut Sources| {
        let entries = map.block(map.tag(tag)?.at + 4)?.count;
        let entries = u8::try_from(entries).map_err(|_| format!("{entries} entry points"))?;
        for entry in 0..entries {
            all.add(reader.pixel(tag, entry)?, || place(entry));
        }
        Result::Ok(())
    };
    for (_, tag) in map.of_kind(b"rmt2") {
        // "shaders\shader_templates\_0_1...": the folder names the family.
        let family = tag.name.split('\\').rev().nth(1).unwrap_or("?").to_owned();
        if let Some(ps) = map.reference(tag.at + 0x10)? {
            own(
                reader,
                ps,
                &|e| format!("{family} pixel, entry {e}"),
                &mut all,
            )?;
        }
    }
    for (_, tag) in map.of_kind(b"rmdf") {
        let family = last(&tag.name);
        if let Some(shared) = map.reference(tag.at + 0x44)? {
            let at = map.tag(shared)?.at;
            for (vertex, entries) in map.block(at)?.each(12).enumerate() {
                for (entry, choice) in map.block(entries)?.each(16).enumerate() {
                    if let Ok(index) = usize::try_from(map.i32(choice + 12)?) {
                        all.add(reader.shader(at + 0x10, index)?, || {
                            format!("{family} vertex, entry {entry}, type {vertex}")
                        });
                    }
                }
            }
        }
        if let Some(shared) = map.reference(tag.at + 0x34)? {
            let at = map.tag(shared)?.at;
            for (entry, choice) in map.block(at)?.each(16).enumerate() {
                let mut indices = vec![map.i32(choice + 12)?];
                for option in map.block(choice)?.each(12) {
                    for one in map.block(option + 4)?.each(4) {
                        indices.push(map.i32(one)?);
                    }
                }
                for index in indices.into_iter().filter_map(|i| usize::try_from(i).ok()) {
                    all.add(reader.shader(at + 0x10, index)?, || {
                        format!("{family} shared pixel, entry {entry}")
                    });
                }
            }
        }
    }
    for (_, tag) in map.of_kind(b"rasg") {
        for (i, at) in map.block(tag.at + 0x38)?.each(0x30).enumerate() {
            let name = |id| -> Result<String> { Ok(last(&map.tag(id)?.name).to_owned()) };
            if let Some(vs) = map.reference(at)? {
                let name = name(vs)?;
                for (entry, vertex) in reader.vertex_uses(vs)? {
                    all.add(reader.vertex(vs, entry, vertex)?, || {
                        format!("engine {i} {name} vertex, entry {entry}, type {vertex}")
                    });
                }
            }
            if let Some(ps) = map.reference(at + 0x10)? {
                let name = name(ps)?;
                own(
                    reader,
                    ps,
                    &|e| format!("engine {i} {name} pixel, entry {e}"),
                    &mut all,
                )?;
            }
        }
    }
    Ok(all)
}

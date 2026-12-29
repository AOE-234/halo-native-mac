//! Reach: the pipelines of every map, and which compiled shaders none of them uses.
use crate::coverage::{Sources, Unused};
use crate::layouts;
use crate::reach_map::{Map, Result};
use crate::reach_rules::{self, List, RULES, Uses};
use crate::reach_tags::Reader;
use crate::{
    REACH_TEXTS, each_map, left_out, maps, names, startup_shaders, tags, write, write_pack,
};
use hn_abi::pipeline::PipelineDesc;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

fn file(
    list: &List,
    maps: &[String],
    texts: &[Value],
    unused: &Unused,
    only: Option<usize>,
) -> Value {
    let entries: Vec<Value> = list
        .pipelines
        .iter()
        // Text pipelines belong to no map and to all of them.
        .filter(|(_, u)| only.is_none_or(|m| u.maps == 0 || u.maps >> m & 1 != 0))
        .map(|(desc, uses): (&PipelineDesc, &Uses)| {
            let mut entry = json!(desc);
            let kinds: Vec<_> = uses.kinds.iter().map(ToString::to_string).collect();
            entry["rules"] = json!(uses.rules);
            entry["tags"] = json!(kinds);
            entry["maps"] = json!(uses.maps.count_ones());
            entry
        })
        .collect();
    json!({
        "schema": 1,
        "engine": "haloreach",
        "startup_texts": texts,
        "maps": only.map_or(maps, |m| &maps[m..=m]),
        "rules": BTreeMap::from(RULES),
        "skipped": list.skipped,
        "unused_shaders": unused.report(),
        "pipelines": entries,
    })
}

fn last(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

/// Where a map keeps its shaders. The reader has read them all already and answers from memory.
fn sources(reader: &mut Reader<'_>) -> Result<Sources> {
    let map = reader.map;
    let mut all = Sources::default();
    for (_, tag) in map.of_kind(b"rmt2") {
        // "shaders\shader_templates\_0_1...": the folder names the family.
        let family = tag.name.split('\\').rev().nth(1).unwrap_or("?");
        if let Some(ps) = map.reference(tag.at + 0x10)? {
            for entry in 0..reader.entries(ps)? {
                all.add(reader.pixel(ps, entry)?, || {
                    format!("{family} pixel, entry {entry}")
                });
            }
        }
        if let Some(vs) = map.reference(tag.at)? {
            for (entry, vertex) in reader.vertex_uses(vs)? {
                all.add(reader.vertex(vs, entry, vertex)?, || {
                    format!("{family} own vertex, entry {entry}, type {vertex}")
                });
            }
        }
    }
    for (_, tag) in map.of_kind(b"rmdf") {
        let family = last(&tag.name);
        let mut shared = |entries, list, place: &dyn Fn(usize) -> String| -> Result<()> {
            for (entry, at) in map.block(entries)?.each(16).enumerate() {
                let mut indices = vec![map.i32(at + 12)?];
                for option in map.block(at)?.each(12) {
                    for one in map.block(option + 4)?.each(4) {
                        indices.push(map.i32(one)?);
                    }
                }
                for index in indices.into_iter().filter_map(|i| usize::try_from(i).ok()) {
                    all.add(reader.shader(list, index)?, || place(entry));
                }
            }
            Ok(())
        };
        if let Some(vs) = map.reference(tag.at + 0x44)? {
            let at = map.tag(vs)?.at;
            for (vertex, entries) in map.block(at)?.each(12).enumerate() {
                shared(entries, at + 0x10, &|entry| {
                    format!("{family} vertex, entry {entry}, type {vertex}")
                })?;
            }
        }
        if let Some(ps) = map.reference(tag.at + 0x34)? {
            let at = map.tag(ps)?.at;
            shared(at, at + 0x10, &|entry| {
                format!("{family} shared pixel, entry {entry}")
            })?;
        }
    }
    for (i, tags) in reader.numbered()?.into_iter().enumerate() {
        let [vs, ps, cs] = tags;
        if let Some(vs) = vs {
            for (entry, vertex) in reader.vertex_uses(vs)? {
                let name = last(&map.tag(vs)?.name);
                all.add(reader.vertex(vs, entry, vertex)?, || {
                    format!("engine {i:#x} {name} vertex, entry {entry}, type {vertex}")
                });
            }
        }
        for tag in [ps, cs].into_iter().flatten() {
            for entry in 0..reader.entries(tag)? {
                let name = last(&map.tag(tag)?.name);
                all.add(reader.pixel(tag, entry)?, || {
                    format!("engine {i:#x} {name}, entry {entry}")
                });
            }
        }
    }
    Ok(all)
}

pub fn build(folder: &Path, texts: &Path, compiled: &Path, out: &Path) -> Result<()> {
    let paths = maps(folder, 42)?;
    let results = each_map(&paths, |path| {
        let map = Map::open(path)?;
        let mut list = List::default();
        let done = reach_rules::map_pipelines(&map, &mut list).and_then(|mut reader| {
            let from = sources(&mut reader)?;
            Ok((reader.code, from))
        });
        let (codes, from) = done.map_err(|e| format!("{}: {e}", map.name))?;
        Ok((list, codes, from))
    })?;
    let names = names(&paths);
    let (mut all, mut codes) = (List::default(), tags::Codes::new());
    let mut from = Sources::default();
    for (i, (mut list, code, places)) in results.into_iter().enumerate() {
        list.stamp(i);
        println!("  {:<20} {:>6} pipelines", names[i], list.pipelines.len());
        all.merge(list);
        from.merge(places);
        for (id, code) in code {
            tags::keep(&mut codes, id, &code)?;
        }
    }
    let shaders = codes.len();
    let unused = Unused::new(&codes, &from, all.pipelines.keys());
    let (notes, vertex, pixel) = startup_shaders(&REACH_TEXTS, texts, compiled, &mut codes)?;
    let ([text, film], [copy, film_pixels, one_channel]) = (&vertex[..], &pixel[..]) else {
        return Err("the startup texts are not two vertex and three pixel shaders".into());
    };
    reach_rules::text(
        [*text, *copy, *one_channel],
        [*film, *film_pixels],
        &mut all,
    );
    all.add_left_overs();
    for (desc, uses) in std::mem::take(&mut all.pipelines) {
        let desc = layouts::as_asked(desc, &codes)?;
        all.pipelines.entry(desc).or_default().merge(uses);
    }
    let starter = names
        .iter()
        .position(|n| n == "m10")
        .ok_or("there is no m10, the first mission")?;
    let packed = write_pack(all.pipelines.keys(), &codes, &out.join("shaders.pack"))?;
    let whole = file(&all, &names, &notes, &unused, None);
    let first = file(&all, &names, &notes, &unused, Some(starter));
    let mut kinds = unused.and(&all.skipped);
    left_out::bare_shapes(left_out::bound(all.pipelines.keys()), &mut kinds);
    left_out::write(&out.join("left-out.tsv"), &kinds)?;
    write(&out.join("pipelines.json"), &whole)?;
    write(&out.join("starter.json"), &first)?;
    let count = |file: &Value, key| file[key].as_array().map_or(0, Vec::len);
    println!(
        "Reach: {} pipelines from {} maps, {} in m10; {} startup texts; {packed} shaders used, {} of {shaders} not",
        count(&whole, "pipelines"),
        names.len(),
        count(&first, "pipelines"),
        notes.len(),
        unused.count()
    );
    Ok(())
}

//! Partition in source order before invoking the capturing compiler. The
//! compute replacement counts against the same limit as a render pipeline.
use super::*;
use hn_shaders::{
    bytes::Writer,
    package::{Package, Recipe},
    sha256::file,
    state::canonical,
};
use serde_json::json;
const LIMIT: usize = 10_000;

fn subset(full: &List, chunk: &[Named]) -> List {
    List {
        schema: full.schema,
        source: full.source.clone(),
        pipelines: chunk.to_vec(),
    }
}

pub fn split(dir: &Path, source: &Path, full: List, shaders: &Blobs) -> Res<()> {
    if serde_json::to_vec(&full).map_err(|e| e.to_string())?
        != read(&source.join("pipelines.json"))?
    {
        return Err("draw rules changed since extraction".into());
    }
    for (i, chunk) in full.pipelines.chunks(LIMIT).enumerate() {
        let work = dir.join(format!("shard-{i:03}"));
        fs::create_dir(&work).map_err(|e| e.to_string())?;
        let mut list = subset(&full, chunk);
        json(&work.join("pipelines.json"), &list)?;
        let mut used = BTreeSet::new();
        list.pipelines.retain(|p| match &p.desc {
            PipelineDesc::Render(r) => {
                used.insert(r.vs);
                used.extend(r.ps);
                true
            }
            PipelineDesc::Compute(_) => false,
        });
        if list.pipelines.len() != chunk.len() {
            save(&work.join("include-particles"), b"h2_particles")?;
        }
        let mut pack = Writer::default();
        for key in used {
            pack.bytes(&shaders[&key]);
        }
        save(&work.join("render.pack"), &pack.0)?;
        json(&work.join("render.json"), &list)?;
    }
    Ok(())
}

// Reconstruct the manifest independently on every load, before opening
// any archive. The reference list, kernel and text table live outside it.
pub fn manifest(root: &Path, source: &Path, kernel: &Path, seal: bool) -> Res<()> {
    let bytes = read(&source.join("pipelines.json"))?;
    let full: List = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let texts = read(&source.join("texts.bin"))?;
    if full.schema != 1
        || full.pipelines.len() != 13030
        || bytes != read(&root.join("pipelines.json"))?
        || texts != read(&root.join("startup.texts"))?
    {
        return Err("wrong full list or startup text".into());
    }
    let mut seen = BTreeSet::new();
    let mut shards = vec![];
    let mut particles = 0;
    for (i, chunk) in full.pipelines.chunks(LIMIT).enumerate() {
        let name = format!("shard-{i:03}");
        let dir = root.join(&name);
        let list = read(&dir.join("pipelines.json"))?;
        if serde_json::to_vec(&subset(&full, chunk)).map_err(|e| e.to_string())? != list {
            return Err(format!("{name}: wrong list"));
        }
        let raw = read(&dir.join("halo2.package"))?;
        let package = Package::read(&raw)?;
        if package.entries.len() != chunk.len() || package.names() != chunk.len() {
            return Err(format!("{name}: wrong package size"));
        }
        let index = package.index();
        for p in chunk {
            let key = canonical(&p.desc);
            let n = index
                .get(&key)
                .ok_or_else(|| format!("missing {}", p.name))?;
            let e = &package.entries[*n];
            if !seen.insert(key) || e.names.as_slice() != std::slice::from_ref(&p.name) {
                return Err(format!("duplicate or renamed {}", p.name));
            }
            if let Recipe::Compute { function } = e.recipe {
                let f = &package.functions[function as usize];
                if f.name != "h2_particles" || f.library != read(kernel)? {
                    return Err("wrong particle kernel".into());
                }
                particles += 1;
            }
        }
        let archive = dir.join("archive");
        let paths = files(&archive, "mtl4archive")?;
        let [path] = paths.as_slice() else {
            return Err(format!("{name}: expected one archive"));
        };
        let hash = file(path)?.to_string();
        let filename = format!("pipelines-{hash}.mtl4archive");
        let stamp = fs::read_to_string(archive.join("stamp")).map_err(|e| e.to_string())?;
        if path != &archive.join(&filename)
            || ![
                format!("checksum {hash}"),
                format!("package {}", package.digest),
                format!("pipelines {}", chunk.len()),
                format!("archive {filename}"),
            ]
            .iter()
            .all(|s| stamp.lines().any(|l| l == s))
        {
            return Err(format!("{name}: archive stamp mismatch"));
        }
        shards.push(json!({"directory":name,"first":i*LIMIT,"pipelines":chunk.len(),
            "archive":format!("archive/{filename}"),"sha256":hash,"stamp_sha256":sha256(stamp.as_bytes()).to_string(),
            "package_sha256":sha256(&raw).to_string(),"list_sha256":sha256(&list).to_string()}));
    }
    if particles != 1 {
        return Err("expected exactly one particle kernel".into());
    }
    let value = json!({"schema":1,"pipelines":seen.len(),"pipelines_sha256":sha256(&bytes).to_string(),
        "startup_texts_sha256":sha256(&texts).to_string(),"shards":shards});
    let path = root.join("manifest.json");
    let expected = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    if seal && !path.exists() {
        save(&path, &expected)?;
    }
    if read(&path)? != expected {
        return Err("archive manifest mismatch".into());
    }
    println!(
        "{} distinct pipelines, {} shards, one particle kernel, startup text verified",
        seen.len(),
        shards.len()
    );
    Ok(())
}

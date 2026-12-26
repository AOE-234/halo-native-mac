//! Expose the original eight CE archives in hn-metal's common folder format.
//! Do not change the historical package, stamps, sums or Metal binaries.
use hn_h1_pipelines::{APP, COUNT, Result, master, verify};
use hn_metal::{
    folder,
    stamp::{Stamp, os_build},
};
use hn_shaders::sha256::sha256;
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn add(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.try_exists()? {
        if fs::read(path)? != bytes {
            return Err(format!("refusing to replace {}", path.display()).into());
        }
    } else {
        fs::File::create_new(path)?.write_all(bytes)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    hn_abi::install_fault_net();
    let root = PathBuf::from(std::env::args_os().nth(1).ok_or("missing archive root")?);
    let parts = verify(&root, &master(&root)?)?;
    let mut shards = vec![];
    for (i, (_, package)) in parts.iter().enumerate() {
        let name = format!("part-{i}");
        let dir = root.join(&name);
        let stamp = Stamp::read(&dir)?;
        let archive = dir.join("archive");
        fs::create_dir_all(&archive)?;
        let binary = stamp.archive_path(&archive);
        if !binary.try_exists()? {
            fs::hard_link(stamp.archive_path(&dir), &binary)?;
        }
        let label = fs::read(dir.join("stamp"))?;
        add(&archive.join("stamp"), &label)?;
        stamp.confirm(&archive)?;
        let data = package.write();
        add(&dir.join("ce.package"), &data)?;
        shards.push(json!({
            "directory": name, "pipelines": package.names(),
            "archive": format!("archive/{}", stamp.archive),
            "sha256": stamp.checksum.to_string(),
            "stamp_sha256": sha256(&label).to_string(),
            "package_sha256": sha256(&data).to_string()
        }));
    }
    let doc = json!({"schema": 1, "pipelines": COUNT, "shards": shards});
    add(
        &root.join("manifest.json"),
        &serde_json::to_vec_pretty(&doc)?,
    )?;
    let confirmed = folder::confirm(&root, &os_build()?, APP)?;
    println!(
        "{} CE shards confirmed, {COUNT} pipelines, app {APP}",
        confirmed.len()
    );
    Ok(())
}

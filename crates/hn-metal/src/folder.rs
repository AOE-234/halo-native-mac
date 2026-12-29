//! A folder of ready-built pipelines, in one of two forms. One archive: `<game>.package` and `archive/`. Several, because
//! one archive cannot hold a large game: `manifest.json`, and per shard a folder with the same two things. Everything is
//! confirmed here without touching Metal; [`Archive::open_all`](crate::archive::Archive::open_all) then takes it as one.
use crate::{Res, archive::Confirmed, sealed::Sealed, seen::Seen, stamp::Stamp};
use hn_shaders::sha256::{Digest, sha256};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

pub const MANIFEST: &str = "manifest.json";
const SCHEMA: u32 = 1;
/// In a bundle the package sum covers the body. The checked magic and
/// embedded digest account for every other byte. Legacy manifests hash the entire file.
const BUNDLE: u32 = 2;

type Built = Res<(Confirmed, Sealed)>;
type Shards = Vec<(Confirmed, Sealed)>;

#[derive(Deserialize)]
struct Manifest {
    schema: u32,
    /// In all shards together.
    pipelines: usize,
    shards: Vec<Shard>,
}

#[derive(Deserialize)]
struct Shard {
    #[serde(alias = "directory")]
    dir: String,
    pipelines: usize,
    sha256: Sums,
    /// Reach, Groundhog, Halo 4: the package's file name.
    package: Option<String>,
    /// Halo 2: the archive inside the shard's folder, and the other two sums.
    archive: Option<String>,
    stamp_sha256: Option<String>,
    package_sha256: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Sums {
    /// Reach, Groundhog, Halo 4: every file of the shard.
    Files(BTreeMap<String, String>),
    /// Halo 2: the archive's.
    Archive(String),
}

fn read(path: &Path) -> Res<Vec<u8>> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// A name that stays inside the folder it is read in.
fn inside(name: &str) -> Res<&str> {
    let plain = Path::new(name)
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    match plain && !name.is_empty() {
        true => Ok(name),
        false => Err(format!(
            "{MANIFEST}: {name:?} is not a name inside the folder"
        )),
    }
}

/// The name of the only `.package` file in `dir`.
fn only_package(dir: &Path) -> Res<String> {
    let named = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut found = vec![];
    for file in fs::read_dir(dir).map_err(named)? {
        let name = file.map_err(named)?.file_name();
        if let Some(name) = name.to_str().filter(|n| n.ends_with(".package")) {
            found.push(name.to_owned());
        }
    }
    match <[String; 1]>::try_from(found) {
        Ok([name]) => Ok(name),
        Err(found) => Err(format!(
            "{}: one .package file is wanted, found {}",
            dir.display(),
            found.len()
        )),
    }
}

fn shard(root: &Path, s: Shard, want: (&str, &str), schema: u32, seen: &Seen) -> Built {
    let (os, app) = want;
    let dir = root.join(inside(&s.dir)?);
    let (name, sums) = match (s.sha256, s.package) {
        (Sums::Files(sums), Some(name)) => (name, sums),
        (Sums::Archive(sum), None) => {
            let name = only_package(&dir)?;
            let (Some(archive), Some(stamp), Some(packed)) =
                (s.archive, s.stamp_sha256, s.package_sha256)
            else {
                return Err(format!("{MANIFEST}: {} lacks a checksum", s.dir));
            };
            let sums = [
                (archive, sum),
                ("archive/stamp".into(), stamp),
                (name.clone(), packed),
            ];
            (name, sums.into())
        }
        _ => return Err(format!("{MANIFEST}: {} is of no known form", s.dir)),
    };
    let stamp = Stamp::read(&dir.join("archive"))?;
    let archive = format!("archive/{}", stamp.archive);
    for needed in [&archive, "archive/stamp", &name] {
        if !sums.contains_key(needed) {
            return Err(format!("{MANIFEST}: no checksum for {}/{needed}", s.dir));
        }
    }
    let packed = dir.join(inside(&name)?);
    let package = Sealed::open(&packed, seen)?;
    for (file, sum) in &sums {
        let path = dir.join(inside(file)?);
        let sum = Digest::parse(sum)
            .ok_or_else(|| format!("{MANIFEST}: {sum:?} is not a SHA-256 sum"))?;
        if *file == name {
            let got = if schema == BUNDLE {
                package.digest
            } else {
                sha256(&package.file)
            };
            if got != sum {
                return Err(format!(
                    "{}: package does not match the manifest, not opened",
                    path.display()
                ));
            }
        } else if *file != archive {
            seen.confirm(&path, sum)?;
        } else if sum != stamp.checksum {
            // Its bytes are confirmed against the stamp's sum by `Confirmed::seen`, once.
            return Err(format!(
                "{}: the manifest and the stamp disagree, not opened",
                path.display()
            ));
        }
    }
    let names = package.count()?.1;
    if names != s.pipelines {
        return Err(format!(
            "{}: {} pipelines, the manifest says {}",
            dir.display(),
            names,
            s.pipelines
        ));
    }
    let confirmed = Confirmed::seen(&dir.join("archive"), package.digest, os, app, seen)?;
    Ok((confirmed, package))
}

fn parse(list: &Path, raw: &[u8]) -> Res<Manifest> {
    let manifest: Manifest =
        serde_json::from_slice(raw).map_err(|e| format!("{}: {e}", list.display()))?;
    let total: usize = manifest
        .shards
        .iter()
        .try_fold(0usize, |n, s| n.checked_add(s.pipelines))
        .ok_or("pipeline count overflow")?;
    if !matches!(manifest.schema, SCHEMA | BUNDLE)
        || manifest.shards.is_empty()
        || total != manifest.pipelines
    {
        return Err(format!(
            "{}: schema {}, {} shards with {total} of {} pipelines",
            list.display(),
            manifest.schema,
            manifest.shards.len(),
            manifest.pipelines
        ));
    }

    Ok(manifest)
}

/// The pieces of the folder, without looking into them: each one's own folder, which has `archive/`, and its package.
pub fn parts(dir: &Path) -> Res<Vec<(PathBuf, PathBuf)>> {
    let list = dir.join(MANIFEST);
    if !list.is_file() {
        return Ok(vec![(dir.to_owned(), dir.join(only_package(dir)?))]);
    }
    let manifest = parse(&list, &read(&list)?)?;
    let part = |s: Shard| {
        let own = dir.join(inside(&s.dir)?);
        let package = match &s.package {
            Some(name) => inside(name)?.to_owned(),
            None => only_package(&own)?,
        };
        Ok((own.clone(), own.join(package)))
    };
    manifest.shards.into_iter().map(part).collect()
}

/// Whether there is an archive here at all, whole or not.
pub fn holds_archives(dir: &Path) -> bool {
    let package = |f: std::fs::DirEntry| f.path().extension().is_some_and(|e| e == "package");
    dir.join(MANIFEST).is_file()
        || fs::read_dir(dir).is_ok_and(|mut all| all.any(|f| f.is_ok_and(package)))
}

/// Every archive of the folder with its package. Any file that is not what was built refuses the whole folder.
pub fn confirm(dir: &Path, os: &str, app: &str) -> Res<Vec<(Confirmed, Sealed)>> {
    confirm_seen(dir, os, app, &Seen::default())
}

/// The same, without summing up again what `seen` knows. It then also knows what was good now.
pub fn confirm_seen(dir: &Path, os: &str, app: &str, seen: &Seen) -> Res<Shards> {
    let list = dir.join(MANIFEST);
    if !list
        .try_exists()
        .map_err(|e| format!("{}: {e}", list.display()))?
    {
        let package = Sealed::open(&dir.join(only_package(dir)?), seen)?;
        let confirmed = Confirmed::seen(&dir.join("archive"), package.digest, os, app, seen)?;
        return Ok(vec![(confirmed, package)]);
    }
    let before = Seen::before(&list);
    let raw = read(&list)?;
    let all = shards(dir, parse(&list, &raw)?, os, app, seen)?;
    // Only a list that everything in the folder was compared with.
    seen.note(&list, before, sha256(&raw));
    Ok(all)
}

fn shards(dir: &Path, manifest: Manifest, os: &str, app: &str, seen: &Seen) -> Res<Shards> {
    let schema = manifest.schema;
    if manifest.shards.len() <= 1 {
        return manifest
            .shards
            .into_iter()
            .map(|s| shard(dir, s, (os, app), schema, seen))
            .collect();
    }
    let workers = manifest.shards.len().min(8);
    let queue = std::sync::Mutex::new(manifest.shards.into_iter().enumerate());
    let mut done: Vec<(usize, Built)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let next = queue
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .next();
                        let Some((i, s)) = next else { break };
                        mine.push((i, shard(dir, s, (os, app), schema, seen)));
                    }
                    mine
                })
            })
            .collect();
        let mut all = Vec::new();
        for h in handles {
            match h.join() {
                Ok(part) => all.extend(part),
                Err(_) => all.push((usize::MAX, Err("shard verification panicked".into()))),
            }
        }
        all
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stamp::Key;
    use hn_shaders::package::Package;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("hn-folder-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A package and a stamped stand-in for an archive. Confirming never gives it to Metal.
    fn built(dir: &Path, archive: &[u8]) -> [(String, String); 3] {
        let package = Package::new(vec![], vec![]).unwrap();
        fs::create_dir_all(dir.join("archive")).unwrap();
        fs::write(dir.join("game.package"), package.write()).unwrap();
        fs::write(dir.join("archive/a.mtl4archive"), archive).unwrap();
        let stamp = Stamp {
            key: Key {
                os: "26C91".into(),
                gpu: "applegpu_x".into(),
                package: package.digest,
                app: "1".into(),
            },
            archive: "a.mtl4archive".into(),
            checksum: sha256(archive),
            pipelines: 0,
        };
        stamp.write(&dir.join("archive")).unwrap();
        ["archive/a.mtl4archive", "archive/stamp", "game.package"].map(|file| {
            let sum = sha256(&fs::read(dir.join(file)).unwrap());
            (file.to_owned(), sum.to_string())
        })
    }

    fn manifest(shards: &[String]) -> String {
        format!(
            r#"{{"schema":1,"pipelines":0,"shards":[{}]}}"#,
            shards.join(",")
        )
    }

    fn refusal(dir: &Path) -> String {
        match confirm(dir, "26C91", "1") {
            Ok(_) => panic!("opened"),
            Err(why) => why,
        }
    }

    #[test]
    fn a_folder_with_one_archive() {
        let root = Folder::new("one");
        built(&root.0, b"archive");
        assert_eq!(confirm(&root.0, "26C91", "1").unwrap().len(), 1);
        fs::write(root.0.join("archive/a.mtl4archive"), b"archivf").unwrap();
        assert!(refusal(&root.0).contains("not opened"));
    }

    #[test]
    fn both_forms_of_manifest_and_a_changed_byte_in_any_file() {
        for (name, halo_2) in [("files", false), ("halo2", true)] {
            let root = Folder::new(name);
            let shards: Vec<String> = ["shard-00", "shard-01"]
                .map(|dir| {
                    let [a, s, p] = built(&root.0.join(dir), dir.as_bytes());
                    if halo_2 {
                        format!(
                            r#"{{"directory":"{dir}","pipelines":0,"archive":"{}","sha256":"{}","stamp_sha256":"{}","package_sha256":"{}"}}"#,
                            a.0, a.1, s.1, p.1
                        )
                    } else {
                        let sums: BTreeMap<_, _> = [a, s, p].into();
                        format!(
                            r#"{{"dir":"{dir}","pipelines":0,"package":"game.package","sha256":{}}}"#,
                            serde_json::to_string(&sums).unwrap()
                        )
                    }
                })
                .into();
            let list = root.0.join(MANIFEST);
            fs::write(&list, manifest(&shards)).unwrap();
            assert_eq!(confirm(&root.0, "26C91", "1").unwrap().len(), 2);
            let there = parts(&root.0).unwrap();
            assert_eq!(there.len(), 2);
            assert!(there[1].0.ends_with("shard-01") && there[1].1.ends_with("game.package"));
            assert!(
                confirm(&root.0, "26D1", "1")
                    .err()
                    .unwrap()
                    .contains("macOS")
            );
            for file in ["archive/a.mtl4archive", "archive/stamp", "game.package"] {
                let path = root.0.join("shard-01").join(file);
                let good = fs::read(&path).unwrap();
                let mut bad = good.clone();
                bad[0] ^= 1;
                fs::write(&path, bad).unwrap();
                refusal(&root.0);
                fs::write(&path, good).unwrap();
            }
            confirm(&root.0, "26C91", "1").unwrap();
            // A shard from outside the folder, and a count that does not add up.
            fs::write(&list, manifest(&shards).replace("shard-01", "../shard-01")).unwrap();
            assert!(refusal(&root.0).contains("inside"));
            let more =
                manifest(&shards).replace(r#""pipelines":0,"shards""#, r#""pipelines":1,"shards""#);
            fs::write(&list, more).unwrap();
            assert!(refusal(&root.0).contains("0 of 1"));
        }
    }

    #[test]
    fn a_bundle_checks_the_body_and_every_header_byte() {
        let root = Folder::new("bundle");
        let dir = root.0.join("part");
        let [a, s, mut p] = built(&dir, b"original");
        let path = dir.join("game.package");
        let original = fs::read(&path).unwrap();
        p.1 = sha256(&original[40..]).to_string();
        let sums: BTreeMap<_, _> = [a, s, p].into();
        let shard =
            serde_json::json!({"dir":"part","pipelines":0,"package":"game.package","sha256":sums});
        fs::write(
            root.0.join(MANIFEST),
            serde_json::json!({"schema":2,"pipelines":0,"shards":[shard]}).to_string(),
        )
        .unwrap();
        assert_eq!(confirm(&root.0, "26C91", "1").unwrap().len(), 1);
        for offset in [0, 8, 40] {
            let mut bad = original.clone();
            bad[offset] ^= 1;
            fs::write(&path, bad).unwrap();
            refusal(&root.0);
        }
    }

    #[test]
    fn parallel_confirm_preserves_order_and_refuses_tampered_shard() {
        let root = Folder::new("ten-shards");
        let shards: Vec<String> = (0..10)
            .map(|i| {
                let dir = format!("shard-{i:02}");
                let [a, s, p] = built(&root.0.join(&dir), format!("payload-{i:02}").as_bytes());
                let sums: BTreeMap<_, _> = [a, s, p].into();
                format!(
                    r#"{{"dir":"{dir}","pipelines":0,"package":"game.package","sha256":{}}}"#,
                    serde_json::to_string(&sums).unwrap()
                )
            })
            .collect();
        let list = root.0.join(MANIFEST);
        fs::write(&list, manifest(&shards)).unwrap();
        let confirmed = confirm(&root.0, "26C91", "1").unwrap();
        assert_eq!(confirmed.len(), 10);
        // Tamper one byte in shard-07 and confirm parallel verification refuses cleanly.
        let bad_path = root.0.join("shard-07/archive/a.mtl4archive");
        let good = fs::read(&bad_path).unwrap();
        let mut bad = good.clone();
        bad[0] ^= 1;
        fs::write(&bad_path, bad).unwrap();
        assert!(refusal(&root.0).contains("not opened"));
        fs::write(&bad_path, good).unwrap();
        assert_eq!(confirm(&root.0, "26C91", "1").unwrap().len(), 10);
    }

    /// The real folders, on this Mac's GPU: `HN_ARCHIVE_FOLDERS=a:b cargo test -p hn-metal real_folders`.
    #[test]
    fn real_folders_open_with_every_pipeline() {
        let Some(folders) = std::env::var_os("HN_ARCHIVE_FOLDERS") else {
            return;
        };
        let device = crate::device().unwrap();
        let os = crate::stamp::os_build().unwrap();
        for dir in std::env::split_paths(&folders) {
            let shards = confirm(&dir, &os, "0.1.0").unwrap();
            let count = shards.len();
            let entries: usize = shards.iter().map(|s| s.1.count().unwrap().0).sum();
            let archive = crate::archive::Archive::open_all(&device, shards).unwrap();
            assert_eq!(archive.missing().count(), 0, "{}", dir.display());
            assert_eq!(archive.entries().count(), entries);
            println!(
                "{}: {count} archives, {entries} pipelines, 0 missing, {:?}",
                dir.display(),
                archive.times().0
            );
        }
    }
}

//! Confirm every part before opening the first. No prepare path.
use hn_abi::ShaderArchive;
use hn_h1_pipelines::{COUNT, Result, master, verify};
use hn_metal::{
    archive::Confirmed,
    device,
    stamp::{Stamp, os_build},
};
use hn_shaders::package::Package;
use std::{fs, path::Path, process::ExitCode, time::Instant};

fn starter(dir: &Path) -> Result<(Confirmed, Package)> {
    let package = Package::read(&fs::read(dir.join("starter.package"))?)?;
    if (
        package.names(),
        package.entries.len(),
        package.functions.len(),
    ) != (379, 379, 373)
        || Stamp::read(dir)?.pipelines != 379
    {
        return Err("unexpected CE starter inventory".into());
    }
    Ok((
        Confirmed::new(dir, &package, &os_build()?, "h1-starter")?,
        package,
    ))
}

fn load() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [dir, mode] = args.as_slice() else {
        return Err("expected DIR starter|load|verify-only".into());
    };
    let dir = Path::new(dir);
    let start = Instant::now();
    let (parts, expected) = match mode.to_str() {
        Some("starter") => (vec![starter(dir)?], 379),
        Some("load") => (verify(dir, &master(dir)?)?, COUNT),
        Some("verify-only") => {
            verify(dir, &master(dir)?)?;
            println!("checksum confirmed");
            return Ok(());
        }
        _ => return Err("unknown load mode".into()),
    };
    println!("checksum confirmed");
    let device = device()?;
    // Retain all states together, then re-query each descriptor.
    let mut archives = Vec::new();
    for (i, (confirmed, package)) in parts.into_iter().enumerate() {
        let archive = confirmed.open(&device, package)?;
        archive.require_all();
        println!("part-{i} {} ready", archive.count());
        archives.push(archive);
    }
    let mut count = 0;
    let mut missing = 0;
    let mut seconds = 0.;
    for archive in &archives {
        for entry in archive.entries() {
            archive.require(&entry.desc);
        }
        count += archive.count();
        missing += archive.missing().count();
        seconds += archive.times().0.as_secs_f64();
    }
    println!(
        "loaded {count} of {expected} pipelines, {missing} missing, {:.1} ms total Metal lookups, {:.1} ms including verification and setup",
        seconds * 1000.,
        start.elapsed().as_secs_f64() * 1000.
    );
    if count != expected || missing != 0 {
        return Err("CE inventory incomplete".into());
    }
    Ok(())
}
fn main() -> ExitCode {
    match load() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("CE archive refused: {e}");
            ExitCode::FAILURE
        }
    }
}

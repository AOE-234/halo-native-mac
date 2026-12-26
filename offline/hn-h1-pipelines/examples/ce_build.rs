//! Offline preparation only, in a separate process from the blocked loader.
use hn_h1_pipelines::{APP, COUNT, Result, master, parts};
use hn_metal::{device, prepare};
use std::{fs, path::PathBuf, time::Instant};

fn main() -> Result<()> {
    let root = PathBuf::from(std::env::args_os().nth(1).ok_or("missing DIR")?);
    let packages = parts(&master(&root)?)?;
    let device = device()?;
    let start = Instant::now();
    let mut total = 0;
    for (i, package) in packages.iter().enumerate() {
        let dir = root.join(format!("part-{i}"));
        fs::create_dir(&dir)?;
        let entries = package.entries.iter().collect::<Vec<_>>();
        let stamp = prepare::build(&dir, &device, package, &entries, APP, &mut |_, _| ())?;
        stamp.confirm(&dir)?;
        total += stamp.pipelines;
        println!(
            "part-{i} {} pipelines, {} bytes",
            stamp.pipelines,
            stamp.archive_path(&dir).metadata()?.len()
        );
    }
    if total != COUNT {
        return Err("incomplete CE archive".into());
    }
    println!(
        "built {total} of {COUNT} pipelines in {:.1} s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

//! h3-load RESOLVED.json ARCHIVE REPORT.json [--api 4|3]
//!
//! The no-compile loader. It takes pipelines out of a ready-built archive and
//! has no way to make one: with Metal 4 it creates no compiler object and asks
//! the archive itself; with the older calls every request carries
//! failOnBinaryArchiveMiss. Any pipeline it cannot get is named and the exit
//! code is 1. Run it under `no-compile.sb` to take the compiler away as well.
use objc2_metal::*;
use std::{process::ExitCode, time::Instant};
use step0_shaders::{Res, metal::*, option, read_json, resolved::Resolved, sha256, write_json};

fn run() -> Res<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, archive, report, ..] = args.as_slice() else {
        return Err("usage: h3-load RESOLVED.json ARCHIVE REPORT.json [--api 4|3]".into());
    };
    let resolved: Resolved = read_json(path)?;
    let dir = path.rsplit_once('/').map_or(".", |(d, _)| d);
    let dev = device()?;
    let libs = Libraries::open(&dev, &resolved, dir)?;
    let api = option(&args, "--api").unwrap_or("4".into());
    sha256::confirm(archive)?;
    let url = file_url(archive)?;
    let mut missing = vec![];
    let mut millis = vec![];
    let mut took = |id: &str, start: Instant, got: Res<()>| match got {
        Ok(()) => millis.push(start.elapsed().as_secs_f64() * 1000.0),
        Err(e) => missing.push(format!("{id}: {e}")),
    };
    match api.as_str() {
        "4" => {
            let a = dev
                .newArchiveWithURL_error(&url)
                .map_err(|e| format!("{archive}: {}", say(&e)))?;
            for p in &resolved.pipelines {
                let d = describe4(p, &libs)?;
                let start = Instant::now();
                let got = match d {
                    Descriptor4::Compute(d) => a
                        .newComputePipelineStateWithDescriptor_error(&d)
                        .map(|_| ()),
                    Descriptor4::Render(d) => {
                        a.newRenderPipelineStateWithDescriptor_error(&d).map(|_| ())
                    }
                };
                took(p.id(), start, got.map_err(|e| say(&e)));
            }
        }
        "3" => {
            let ad = MTLBinaryArchiveDescriptor::new();
            ad.setUrl(Some(&url));
            let a = dev
                .newBinaryArchiveWithDescriptor_error(&ad)
                .map_err(|e| format!("{archive}: {}", say(&e)))?;
            let only = MTLPipelineOption::FailOnBinaryArchiveMiss;
            for p in &resolved.pipelines {
                let d = describe3(p, &libs, Some(&a))?;
                let start = Instant::now();
                let got = match d {
                    Descriptor3::Compute(d) => dev
                        .newComputePipelineStateWithDescriptor_options_reflection_error(
                            &d, only, None,
                        )
                        .map(|_| ()),
                    Descriptor3::Render(d) => dev
                        .newRenderPipelineStateWithDescriptor_options_reflection_error(
                            &d, only, None,
                        )
                        .map(|_| ()),
                };
                took(p.id(), start, got.map_err(|e| say(&e)));
            }
        }
        n => return Err(format!("--api {n}: 4 or 3")),
    }
    let (asked, loaded) = (resolved.pipelines.len(), millis.len());
    let longest = millis.iter().copied().fold(0.0, f64::max);
    let total: f64 = millis.iter().sum();
    write_json(
        report,
        &serde_json::json!({
            "source": resolved.source, "api": api, "asked": asked, "loaded": loaded,
            "missing": missing, "total_ms": total, "longest_ms": longest,
        }),
    )?;
    println!(
        "loaded {loaded} of {asked} ready-built pipelines (Metal {api} calls), {total:.1} ms in all, longest {longest:.2} ms"
    );
    for m in missing.iter().take(10) {
        println!("  MISSING {m}");
    }
    Ok(missing.is_empty() && asked > 0)
}

fn main() -> ExitCode {
    match objc2::rc::autoreleasepool(|_| run()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("STOPPED: {e}");
            ExitCode::from(2)
        }
    }
}

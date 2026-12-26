//! h3-build RESOLVED.json OUT_DIR [--api 4|3] [--leave-out ID,ID]
//!
//! Compiles every pipeline once, ahead of time, and saves the GPU code:
//! `pipelines.mtl4archive` plus `pipelines.mtl4-json` for Apple's metal-tt, or
//! `pipelines.binaryarchive` for the older calls. Pipelines named by
//! --leave-out are never compiled: they are the loader's planted misses.
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::NSProcessInfo;
use objc2_metal::*;
use std::{process::ExitCode, time::Instant};
use step0_shaders::{
    Res,
    metal::*,
    option, read_json,
    resolved::{Pipeline, Resolved},
    sha256, write_json,
};

type Saver = Retained<ProtocolObject<dyn MTL4PipelineDataSetSerializer>>;

/// Compile everything with one compiler whose results are captured as `what`.
fn capture4(
    dev: &Device,
    todo: &[&Pipeline],
    libs: &Libraries,
    what: MTL4PipelineDataSetSerializerConfiguration,
) -> Res<(Saver, Vec<String>)> {
    let sd = MTL4PipelineDataSetSerializerDescriptor::new();
    sd.setConfiguration(what);
    let saver = dev.newPipelineDataSetSerializerWithDescriptor(&sd);
    let cd = MTL4CompilerDescriptor::new();
    cd.setPipelineDataSetSerializer(Some(&saver));
    let compiler = dev
        .newCompilerWithDescriptor_error(&cd)
        .map_err(|e| say(&e))?;
    let mut failed = vec![];
    for p in todo {
        let made = match describe4(p, libs)? {
            Descriptor4::Compute(d) => compiler
                .newComputePipelineStateWithDescriptor_compilerTaskOptions_error(&d, None)
                .map(|_| ()),
            Descriptor4::Render(d) => compiler
                .newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(&d, None)
                .map(|_| ()),
        };
        if let Err(e) = made {
            failed.push(format!("{}: {}", p.id(), say(&e)));
        }
    }
    Ok((saver, failed))
}

/// The archive and the script are captured in two passes: on macOS 27.3.1 a
/// serializer asked for both writes the script, then fails to write the archive.
fn build4(dev: &Device, todo: &[&Pipeline], libs: &Libraries, out: &str) -> Res<Vec<String>> {
    type Capture = MTL4PipelineDataSetSerializerConfiguration;
    let (saver, failed) = capture4(dev, todo, libs, Capture::CaptureBinaries)?;
    if failed.len() == todo.len() {
        return Ok(failed);
    }
    let url = file_url(&format!("{out}/pipelines.mtl4archive"))?;
    saver
        .serializeAsArchiveAndFlushToURL_error(&url)
        .map_err(|e| format!("archive: {}", say(&e)))?;
    sha256::seal(&format!("{out}/pipelines.mtl4archive"))?;
    let (saver, _) = capture4(dev, todo, libs, Capture::CaptureDescriptors)?;
    let script = saver
        .serializeAsPipelinesScriptWithError()
        .map_err(|e| format!("script: {}", say(&e)))?;
    std::fs::write(format!("{out}/pipelines.mtl4-json"), script.to_vec())
        .map_err(|e| e.to_string())?;
    Ok(failed)
}

fn build3(dev: &Device, todo: &[&Pipeline], libs: &Libraries, out: &str) -> Res<Vec<String>> {
    let archive = dev
        .newBinaryArchiveWithDescriptor_error(&MTLBinaryArchiveDescriptor::new())
        .map_err(|e| say(&e))?;
    let mut failed = vec![];
    for p in todo {
        let added = match describe3(p, libs, None)? {
            Descriptor3::Compute(d) => archive.addComputePipelineFunctionsWithDescriptor_error(&d),
            Descriptor3::Render(d) => archive.addRenderPipelineFunctionsWithDescriptor_error(&d),
        };
        if let Err(e) = added {
            failed.push(format!("{}: {}", p.id(), say(&e)));
        }
    }
    if failed.len() < todo.len() {
        let url = file_url(&format!("{out}/pipelines.binaryarchive"))?;
        archive
            .serializeToURL_error(&url)
            .map_err(|e| format!("archive: {}", say(&e)))?;
        sha256::seal(&format!("{out}/pipelines.binaryarchive"))?;
    }
    Ok(failed)
}

fn run() -> Res<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, out, ..] = args.as_slice() else {
        return Err("usage: h3-build RESOLVED.json OUT_DIR [--api 4|3] [--leave-out ID,ID]".into());
    };
    let resolved: Resolved = read_json(path)?;
    let dir = path.rsplit_once('/').map_or(".", |(d, _)| d);
    let left = option(&args, "--leave-out").unwrap_or_default();
    let left: Vec<&str> = left.split(',').filter(|s| !s.is_empty()).collect();
    for id in &left {
        if !resolved.pipelines.iter().any(|p| p.id() == *id) {
            return Err(format!("--leave-out {id}: no such pipeline"));
        }
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    let dev = device()?;
    let libs = Libraries::open(&dev, &resolved, dir)?;
    let keep = |p: &&Pipeline| !left.contains(&p.id());
    let todo: Vec<_> = resolved.pipelines.iter().filter(keep).collect();
    let start = Instant::now();
    let api = option(&args, "--api").unwrap_or("4".into());
    let failed = match api.as_str() {
        "4" => build4(&dev, &todo, &libs, out)?,
        "3" => build3(&dev, &todo, &libs, out)?,
        n => return Err(format!("--api {n}: 4 or 3")),
    };
    let seconds = start.elapsed().as_secs_f64();
    let os = NSProcessInfo::processInfo().operatingSystemVersionString();
    let built = todo.len() - failed.len();
    write_json(
        &format!("{out}/build-{api}.json"),
        &serde_json::json!({
            "source": resolved.source, "api": api, "os": os.to_string(),
            "gpu": dev.architecture().name().to_string(), "asked": todo.len(),
            "built": built, "left_out": left, "failed": failed, "seconds": seconds,
        }),
    )?;
    println!(
        "built {built} of {} pipelines (Metal {api} calls) in {seconds:.2} s; left out on purpose: {}",
        todo.len(),
        left.len()
    );
    for f in failed.iter().take(10) {
        println!("  FAILED {f}");
    }
    Ok(failed.is_empty())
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

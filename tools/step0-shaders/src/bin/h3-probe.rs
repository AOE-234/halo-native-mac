//! h3-probe RESOLVED.json [--api 4|3]
//!
//! For check.sh's controls only. Asks Metal for every pipeline the plain way:
//! no archive, nothing captured. That is the path on which Metal's own on-disk
//! cache may answer, so in a sandbox it shows whether the cache is really out
//! of reach (h3-build cannot show that: capturing skips the cache).
//! Prints `got N of M`; exit code 0 for all, 1 for fewer, 2 if it could not ask.
use objc2_metal::*;
use std::process::ExitCode;
use step0_shaders::{Res, metal::*, option, read_json, resolved::Resolved};

fn run() -> Res<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args
        .first()
        .ok_or("usage: h3-probe RESOLVED.json [--api 4|3]")?;
    let resolved: Resolved = read_json(path)?;
    let dir = path.rsplit_once('/').map_or(".", |(d, _)| d);
    let dev = device()?;
    let libs = Libraries::open(&dev, &resolved, dir)?;
    let api = option(&args, "--api").unwrap_or("4".into());
    let mut refused = vec![];
    match api.as_str() {
        "4" => {
            let compiler = dev
                .newCompilerWithDescriptor_error(&MTL4CompilerDescriptor::new())
                .map_err(|e| say(&e))?;
            for p in &resolved.pipelines {
                let made = match describe4(p, &libs)? {
                    Descriptor4::Compute(d) => compiler
                        .newComputePipelineStateWithDescriptor_compilerTaskOptions_error(&d, None)
                        .map(|_| ()),
                    Descriptor4::Render(d) => compiler
                        .newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(&d, None)
                        .map(|_| ()),
                };
                refused.extend(made.err().map(|e| say(&e)));
            }
        }
        "3" => {
            let plain = MTLPipelineOption::None;
            for p in &resolved.pipelines {
                let made = match describe3(p, &libs, None)? {
                    Descriptor3::Compute(d) => dev
                        .newComputePipelineStateWithDescriptor_options_reflection_error(
                            &d, plain, None,
                        )
                        .map(|_| ()),
                    Descriptor3::Render(d) => dev
                        .newRenderPipelineStateWithDescriptor_options_reflection_error(
                            &d, plain, None,
                        )
                        .map(|_| ()),
                };
                refused.extend(made.err().map(|e| say(&e)));
            }
        }
        n => return Err(format!("--api {n}: 4 or 3")),
    }
    let asked = resolved.pipelines.len();
    println!("got {} of {asked}", asked - refused.len());
    if let Some(why) = refused.first() {
        println!("first refusal: {why}");
    }
    Ok(refused.is_empty() && asked > 0)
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

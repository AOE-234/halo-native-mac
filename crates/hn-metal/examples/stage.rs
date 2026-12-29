//! Plays the app's part for checks/P1.6.zsh: what hn-app does before its menu, one step at a time. No window.
//!
//! stage load PACKAGE DIR APP      opens the archive and takes every pipeline out; a missing one is exit 71
//! stage start PACKAGE DIR APP     has the archive rebuilt if it has to be, then loads, warms up
//! stage prepare PACKAGE DIR APP   what `start` runs in a process of its own
//! stage warm-up PACKAGE           the warm-up
//! stage passes PACKAGE            its render passes with sizes, levels, slices, colours and uses that it does not have
//! stage pass PACKAGE listed|unlisted
//! stage text TABLE FILE PROFILE   D3DCompile's stand-in; an unknown text is exit 70
//! stage tessellation              looks up a pipeline with a hull shader; exit 70
use hn_abi::{
    ShaderArchive,
    pipeline::{Blend, DepthOutput, PipelineDesc, RenderDesc, ShaderId},
};
use hn_metal::{
    Res,
    archive::Confirmed,
    device,
    gpu::Gpu,
    gpu_name, prepare,
    shapes::{Format, Load, Shape, ShapeList, Store},
    stamp::{Key, os_build},
    warmup::{self, Round},
};
use hn_shaders::{
    package::Package,
    state::canonical,
    texts::{Request, TextShaders},
};
use objc2_metal::{MTLPixelFormat, MTLTextureUsage};
use std::{
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn read(path: &str) -> Res<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

fn load(package: Package, dir: &str, app: &str) -> Res<()> {
    let names = package.names();
    let confirmed = Confirmed::new(Path::new(dir), &package, &os_build()?, app)?;
    println!("checksum confirmed");
    let archive = confirmed.open(&device()?, package)?;
    let missing: usize = archive.missing().map(|(e, _)| e.names.len()).sum();
    let (total, longest) = (
        archive.times().0.as_secs_f64() * 1e3,
        archive.times().1.as_secs_f64() * 1e3,
    );
    println!(
        "loaded {} of {names} pipelines, {total:.1} ms in all, longest {longest:.2} ms",
        names - missing
    );
    archive.require_all();
    for e in archive.entries() {
        archive.require(&e.desc);
    }
    Ok(())
}

/// The warm-up's render passes with textures that it does not use.
fn passes(gpu: &Gpu) -> Res<usize> {
    let round = |width, height, level, slice, clear| Round {
        width,
        height,
        level,
        slice,
        clear,
        ..Round::default()
    };
    let view = MTLTextureUsage::PixelFormatView | MTLTextureUsage::ShaderWrite;
    let all = [
        round(1512, 982, 0, 0, 0.5),
        round(256, 256, 0, 5, 0.0),
        round(128, 32, 1, 0, 0.7),
        round(8, 8, 3, 1, 1.0),
        Round {
            usage: view,
            ..round(320, 180, 1, 2, 0.1)
        },
    ];
    all.iter()
        .map(|r| r.run_only(gpu, |s| matches!(s, Shape::Render { .. })))
        .sum()
}

fn run(args: &[&str]) -> Res<()> {
    match args {
        ["load", package, dir, app] => load(Package::read(&read(package)?)?, dir, app),
        ["prepare", package, dir, app] => {
            let package = Package::read(&read(package)?)?;
            let all: Vec<_> = package.entries.iter().collect();
            prepare::build(
                Path::new(dir),
                &device()?,
                &package,
                &all,
                app,
                &mut |_, _| (),
            )?;
            println!("prepared {} pipelines", all.len());
            Ok(())
        }
        ["start", path, dir, app] => {
            let package = Package::read(&read(path)?)?;
            let key = Key {
                os: os_build()?,
                gpu: gpu_name(&device()?),
                package: package.digest,
                app: (*app).into(),
            };
            let me = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut again = Command::new(me);
            again.args(["prepare", path, dir, app]);
            let why = prepare::ensure(Path::new(dir), &key, &mut again, &mut |why| {
                println!("Preparing: {why}")
            })?;
            println!("rebuilds: {}", usize::from(why.is_some()));
            load(package, dir, app)
        }
        [which @ ("warm-up" | "passes"), package] => {
            let list = ShapeList::for_package(&Package::read(&read(package)?)?)?;
            let gpu = Gpu::new(device()?, list)?;
            let start = Instant::now();
            let n = if *which == "warm-up" {
                warmup::run(&gpu)?
            } else {
                passes(&gpu)?
            };
            println!(
                "{which}: {n} operations in {:.0} ms",
                start.elapsed().as_secs_f64() * 1e3
            );
            std::thread::sleep(Duration::from_millis(500)); // the app plays on; Metal is still storing the last program
            Ok(())
        }
        ["pass", package, which] => {
            // No Metal device is made: an unlisted shape has to stop before Metal is involved.
            let list = ShapeList::for_package(&Package::read(&read(package)?)?)?;
            let format = Format::from(match *which {
                "listed" => MTLPixelFormat::RGBA8Unorm,
                _ => MTLPixelFormat::RGB9E5Float, // no Direct3D view maps to it
            });
            let colors = vec![Some((format, (Load::Clear, Store::Keep)))];
            let allowed = list.allow(&Shape::Render {
                colors,
                depth: None,
                samples: 1,
            });
            println!("allowed: {:?}", allowed.shape());
            Ok(())
        }
        ["text", table, file, profile] => {
            let (table, text) = (TextShaders::read(&read(table)?)?, read(file)?);
            println!(
                "{} texts; this one: {} bytes",
                table.len(),
                table.require(&Request::plain(&text, profile)).len()
            );
            Ok(())
        }
        ["tessellation"] => {
            let id = Some(ShaderId([1; 16]));
            let blend = Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![],
            };
            canonical(&PipelineDesc::Render(Box::new(RenderDesc {
                vs: ShaderId([2; 16]),
                hs: id,
                ds: id,
                ps: None,
                input_layout: vec![],
                topology: 4,
                rtv_formats: vec![],
                dsv_format: 20,
                sample_count: 1,
                sample_mask: u32::MAX,
                blend,
                depth_output: DepthOutput::Metal,
            })));
            Ok(())
        }
        _ => Err("see examples/stage.rs".into()),
    }
}

fn main() {
    hn_abi::install_fault_net();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Err(e) = objc2::rc::autoreleasepool(|_| run(&args)) {
        eprintln!("REFUSED: {e}");
        std::process::exit(2);
    }
}

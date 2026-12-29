//! Offline only. Turns Direct3D shaders and a pipeline list into what the app ships and loads.
//!
//! hn-build captures CAPTURES_DIR LIST.json SHADERS.pack     recorded pipelines -> the list format and their shaders
//! hn-build texts HLSL_DIR DXBC_DIR OUT.texts NAME...        the table that stands in for D3DCompile
//! hn-build convert LIST.json SHADERS.pack OUT.package WORK_DIR
//!                                                           converts, has Apple's tools check every file, packs
//! hn-build archive PACKAGE DIR APP [--leave-out NAME,NAME]  compiles for this GPU, as the app's prepare step does
//! hn-build contains PACKAGE LIST.json                       every pipeline of the list is in the package
//! hn-build shorten | manifest | finds | same | asked        a game's folder without what no draw can be given: shorten.rs
//!
//! `convert` needs a build with the feature `airconv`; see build.rs.
//! Exit 0: everything asked for was made. 1: something failed and is named. 70: hull or domain shader.
#[cfg_attr(not(airconv), path = "no_airconv.rs")]
mod airconv;
mod captures;
mod convert;
mod list;
mod shorten;
mod workers;

use hn_metal::prepare;
use hn_shaders::{
    Res,
    package::{Entry, Package},
    state::canonical,
    texts::{Request, TextShaders},
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::ExitCode,
};

fn texts(args: &[String]) -> Res<()> {
    let [hlsl, dxbc, out, names @ ..] = args else {
        return Err("texts HLSL_DIR DXBC_DIR OUT NAME...".into());
    };
    let mut table = TextShaders::default();
    for name in names {
        let text = list::read(&Path::new(hlsl).join(format!("{name}.hlsl")))?;
        let code = list::read(&Path::new(dxbc).join(format!("{name}.dxbc")))?;
        let profile = name.split('-').next().unwrap_or_default();
        table
            .add(&Request::plain(&text, profile), code)
            .map_err(|e| format!("{name}: {e}"))?;
    }
    list::write(Path::new(out), &table.write())?;
    println!("{} texts", table.len());
    Ok(())
}

/// The package and those of its pipelines that are not left out on purpose.
fn chosen<'a>(package: &'a Package, args: &[String]) -> Res<Vec<&'a Entry>> {
    let at = args.iter().position(|a| a == "--leave-out");
    let mut left: HashSet<&str> = at
        .and_then(|i| args.get(i + 1))
        .map_or(HashSet::new(), |l| l.split(',').collect());
    let all = package
        .entries
        .iter()
        .filter(|e| !e.names.iter().any(|n| left.contains(n.as_str())))
        .collect();
    for name in package.entries.iter().flat_map(|e| &e.names) {
        left.remove(name.as_str());
    }
    if left.is_empty() {
        Ok(all)
    } else {
        Err(format!("no pipelines called {left:?}"))
    }
}

fn archive(args: &[String]) -> Res<()> {
    let [package, dir, app, ..] = args else {
        return Err("archive PACKAGE DIR APP [--leave-out NAME,NAME]".into());
    };
    let package = Package::read(&list::read(Path::new(package))?)?;
    let entries = chosen(&package, args)?;
    let (dir, device) = (PathBuf::from(dir), hn_metal::device()?);
    let start = std::time::Instant::now();
    let stamp = prepare::build(&dir, &device, &package, &entries, app, &mut |_, _| ())?;
    let names: usize = entries.iter().map(|e| e.names.len()).sum();
    println!(
        "built {names} of {} pipelines ({} different) in {:.1} s: {}",
        package.names(),
        stamp.pipelines,
        start.elapsed().as_secs_f64(),
        stamp.archive_path(&dir).display()
    );
    Ok(())
}

/// Compares descriptions as the app does when it looks a pipeline up.
fn contains(args: &[String]) -> Res<()> {
    let [package, list] = args else {
        return Err("contains PACKAGE LIST.json".into());
    };
    let package = Package::read(&list::read(Path::new(package))?)?;
    let list = list::PipelineList::load(Path::new(list))?;
    let has: HashSet<_> = package.entries.iter().map(|e| &e.desc).collect();
    let missing: Vec<&str> = list
        .pipelines
        .iter()
        .filter(|p| !has.contains(&canonical(&p.desc)))
        .map(|p| p.name.as_str())
        .collect();
    let all = list.pipelines.len();
    if !missing.is_empty() {
        return Err(format!("{} of {all} missing: {missing:?}", missing.len()));
    }
    println!(
        "{all} of {all} pipelines ({}) are in the package",
        list.source
    );
    Ok(())
}

fn main() -> ExitCode {
    hn_abi::install_fault_net();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = args
        .split_first()
        .map_or(("", &[][..]), |(c, r)| (c.as_str(), r));
    let done = match command {
        "worker" | "convert" if airconv::MISSING.is_some() => {
            Err(airconv::MISSING.unwrap_or_default().into())
        }
        "worker" => {
            workers::serve();
            Ok(())
        }
        "captures" => captures::run(rest),
        "texts" => texts(rest),
        "convert" => convert::run(rest),
        "archive" => archive(rest),
        "contains" => contains(rest),
        "shorten" => shorten::shorten(rest),
        "manifest" => shorten::manifest(rest),
        "finds" => shorten::finds(rest),
        "same" => shorten::same(rest),
        "asked" => shorten::asked(rest),
        _ => Err("captures, texts, convert, archive, contains, shorten, manifest, finds, same or asked: see src/main.rs".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("STOPPED: {e}");
            ExitCode::from(1)
        }
    }
}

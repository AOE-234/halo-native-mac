//! Runs inside a fresh .app that cannot compile. Opens no window.
//!
//! h3-replay ops REPORT.json [--only N,N]
//!   Clears, copies and resolves, each checked by reading the result back.
//! h3-replay draws RESOLVED.json ARCHIVE CAPTURES_DIR OUT_DIR [--only CAPTURE/N]
//!   Loads every pipeline from the archive (there is no other way to get one
//!   here), repeats every complete draw Job 3 captured, and saves what the
//!   targets then hold in OUT_DIR/blobs, listed in OUT_DIR/draws.json.
//!
//! Exit code 0 only if nothing was missing, skipped or refused by the GPU. How
//! well the pixels agree is for compare.py to say, not for this program.
use objc2_metal::*;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    process::ExitCode,
};
use step0_shaders::{
    Res,
    capture::{Pipelines, Sample, States},
    gpu::Gpu,
    metal::*,
    ops, option, read_json,
    replay::{self, Replayer, expected},
    resolved::{Function, Pipeline, Resolved},
    sha256, write_json,
};

#[derive(Serialize)]
struct Target {
    name: String,
    format: u32,
    width: u32,
    height: u32,
    /// Our bytes: OUT_DIR/blobs/<this>.bin, rows packed.
    ours: String,
    /// Same bytes as the capture's `after`.
    exact: bool,
}

#[derive(Serialize)]
struct Draw {
    /// capture/position in its samples.json
    draw: String,
    pipeline: String,
    state: u32,
    tick: u32,
    changed: bool,
    failed: Option<String>,
    unbound: Vec<String>,
    targets: Vec<Target>,
}

fn load(
    dev: &Device,
    resolved: &Resolved,
    libs: &Libraries,
    archive: &str,
) -> Res<(HashMap<String, replay::Pipeline>, usize, Vec<String>)> {
    sha256::confirm(archive)?;
    let a = dev
        .newArchiveWithURL_error(&*file_url(archive)?)
        .map_err(|e| format!("{archive}: {}", say(&e)))?;
    let (mut ready, mut compute, mut missing) = (HashMap::new(), 0, vec![]);
    for p in &resolved.pipelines {
        let got = match describe4(p, libs)? {
            Descriptor4::Compute(d) => a
                .newComputePipelineStateWithDescriptor_error(&d)
                .map(|_| compute += 1),
            Descriptor4::Render(d) => a
                .newRenderPipelineStateWithDescriptor_error(&d)
                .map(|s| drop(ready.insert(p.id().into(), s))),
        };
        if let Err(e) = got {
            missing.push(format!("{}: {}", p.id(), say(&e)));
        }
    }
    Ok((ready, compute, missing))
}

/// Everything a draw's (capture, state) leads to.
struct Known<'a> {
    pipelines: HashMap<(String, u32), String>,
    ready: HashMap<String, replay::Pipeline>,
    shaders: HashMap<&'a str, (&'a Function, Option<&'a Function>)>,
}

fn repeat(
    r: &mut Replayer,
    known: &Known,
    states: &States,
    s: &Sample,
    (capture, out): (&str, &str),
    record: &mut Draw,
) -> Res<()> {
    let state = states.states.iter().find(|t| t.id == s.state);
    let state = state.ok_or("its state is not in draw-states.json")?;
    let id = known.pipelines.get(&(record.draw.clone(), s.state));
    let id = id.ok_or("its state is in no captured pipeline")?;
    record.pipeline.clone_from(id);
    let ready = known.ready.get(id);
    let ready = ready.ok_or("its pipeline did not load")?;
    let (vertex, fragment) = known.shaders[id.as_str()];
    let drawn = r.draw(s, state, ready, vertex, fragment)?;
    record.unbound = drawn.unbound;
    for o in drawn.outputs {
        let slot = o.name.strip_prefix("color");
        let after = match slot.and_then(|n| n.parse::<usize>().ok()) {
            Some(n) => s.after.color[n].as_ref(),
            None => s.after.depth.as_ref(),
        };
        let after = after.ok_or_else(|| format!("{}: no captured result", o.name))?;
        let want = expected(after, &o.name, o.format, &format!("{capture}/blobs"))?;
        let ours = sha256::hex(&o.bytes);
        let path = format!("{out}/blobs/{ours}.bin");
        if !std::path::Path::new(&path).exists() {
            std::fs::write(&path, &o.bytes).map_err(|e| format!("{path}: {e}"))?;
        }
        record.targets.push(Target {
            exact: want == o.bytes,
            name: o.name,
            format: o.format,
            width: o.width,
            height: o.height,
            ours,
        });
    }
    Ok(())
}

fn draws(args: &[String]) -> Res<bool> {
    let [path, archive, captures, out, ..] = args else {
        return Err("usage: h3-replay draws RESOLVED.json ARCHIVE CAPTURES_DIR OUT_DIR".into());
    };
    let only = option(args, "--only");
    let resolved: Resolved = read_json(path)?;
    let list: Pipelines = read_json(&format!("{captures}/pipelines.json"))?;
    std::fs::create_dir_all(format!("{out}/blobs")).map_err(|e| format!("{out}: {e}"))?;
    let gpu = Gpu::new(device()?)?;
    let dir = path.rsplit_once('/').map_or(".", |(d, _)| d);
    let libs = Libraries::open(&gpu.dev, &resolved, dir)?;
    let (ready, compute, missing) = load(&gpu.dev, &resolved, &libs, archive)?;
    println!(
        "loaded {} draw and {compute} compute pipelines of {}; {} missing",
        ready.len(),
        resolved.pipelines.len(),
        missing.len()
    );
    missing.iter().for_each(|m| println!("  MISSING {m}"));

    let functions: HashMap<&str, &Function> = resolved
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    let shaders = resolved.pipelines.iter().filter_map(|p| match p {
        Pipeline::Render {
            id,
            vertex,
            fragment,
            ..
        } => Some((
            id.as_str(),
            (
                functions[vertex.as_str()],
                fragment.as_ref().map(|f| functions[f.as_str()]),
            ),
        )),
        Pipeline::Compute { .. } => None,
    });
    let mut names = BTreeSet::new();
    let mut by_state = HashMap::new();
    for (i, p) in list.pipelines.iter().enumerate() {
        for (capture, state) in &p.states {
            names.insert(capture.clone());
            by_state.insert((capture.clone(), *state), format!("p{i:03}"));
        }
    }
    let mut known = Known {
        pipelines: HashMap::new(),
        ready,
        shaders: shaders.collect(),
    };
    let mut records = vec![];
    for name in &names {
        let capture = format!("{captures}/{name}");
        let states: States = read_json(&format!("{capture}/draw-states.json"))?;
        let samples: Vec<Sample> = read_json(&format!("{capture}/samples.json"))?;
        let mut r = Replayer::new(&gpu, &capture)?;
        for (n, s) in samples.iter().enumerate() {
            let draw = format!("{name}/{n}");
            if only.as_ref().is_some_and(|o| *o != draw) {
                continue;
            }
            if let Some(id) = by_state.get(&(name.clone(), s.state)) {
                known.pipelines.insert((draw.clone(), s.state), id.clone());
            }
            let mut record = Draw {
                draw,
                pipeline: String::new(),
                state: s.state,
                tick: s.tick,
                changed: s.changed,
                failed: None,
                unbound: vec![],
                targets: vec![],
            };
            let at = (capture.as_str(), out.as_str());
            record.failed = objc2::rc::autoreleasepool(|_| {
                repeat(&mut r, &known, &states, s, at, &mut record).err()
            });
            records.push(record);
        }
    }
    let count = |f: &dyn Fn(&Draw) -> bool| records.iter().filter(|r| f(r)).count();
    let good = |r: &Draw| r.failed.is_none();
    let exact = |r: &Draw| good(r) && r.targets.iter().all(|t| t.exact);
    println!(
        "repeated {} of {} draws; {} of the {} that change a target; byte for byte the same: {} and {}",
        count(&good),
        records.len(),
        count(&|r| good(r) && r.changed),
        count(&|r| r.changed),
        count(&exact),
        count(&|r| exact(r) && r.changed),
    );
    let mut why: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &records {
        if let Some(e) = &r.failed {
            *why.entry(e).or_default() += 1;
        }
    }
    why.iter()
        .for_each(|(e, n)| println!("  NOT REPEATED {n}: {e}"));
    let whole = missing.is_empty() && why.is_empty() && !records.is_empty();
    write_json(
        &format!("{out}/draws.json"),
        &serde_json::json!({
            "asked": resolved.pipelines.len(), "loaded_draw": known.ready.len(),
            "loaded_compute": compute, "missing": missing, "draws": records,
        }),
    )?;
    Ok(whole)
}

fn operations(args: &[String]) -> Res<bool> {
    let [report, ..] = args else {
        return Err("usage: h3-replay ops REPORT.json [--only N,N]".into());
    };
    let only = option(args, "--only")
        .map(|o| {
            o.split(',')
                .map(str::parse)
                .collect::<Result<Vec<usize>, _>>()
        })
        .transpose()
        .map_err(|e| format!("--only: {e}"))?;
    let checks = ops::checks(&Gpu::new(device()?)?, only.as_deref())?;
    let mut groups: BTreeMap<(&str, &str), (usize, usize)> = BTreeMap::new();
    for c in &checks {
        let g = groups.entry((&c.api, &c.group)).or_default();
        g.0 += usize::from(c.wrong.is_none());
        g.1 += 1;
    }
    for ((api, group), (right, of)) in groups {
        println!("{api} {group}: {right} of {of} right");
    }
    for c in &checks {
        if let Some(e) = &c.wrong {
            println!("  WRONG {} {}, {}: {e}", c.api, c.group, c.what);
        }
    }
    write_json(report, &checks)?;
    Ok(checks.iter().all(|c| c.wrong.is_none()))
}

fn run() -> Res<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((m, rest)) if m == "ops" => operations(rest),
        Some((m, rest)) if m == "draws" => draws(rest),
        _ => Err("usage: h3-replay ops|draws ...".into()),
    }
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

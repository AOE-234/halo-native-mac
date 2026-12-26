//! h3-convert PIPELINES.json DXBC_DIR[:DXBC_DIR] OUT_DIR [--limit SECONDS]
//!
//! Works out which variants of each shader the pipelines need, converts each
//! with DXMT v0.80's airconv into its own .metallib, and writes
//! OUT_DIR/resolved.json for h3-build and h3-load. Every shader is converted in
//! a process of its own: airconv stops the process on things it does not
//! support, and that must count as one named failure, not end the run. One that
//! takes longer than the limit (20 s; real shaders take well under 1) is stopped
//! and named too. Settings are checked before any shader is opened, and a
//! damaged shader file is refused before airconv sees it.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::{CString, c_char, c_void},
    io::Read,
    process::{Command, ExitCode, Stdio},
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use step0_shaders::{
    Res,
    d3d11::{self, Manifest},
    dxbc::{Dxbc, Stage},
    option, read_json,
    resolved::{Argument, Element, Function, Pipeline, Resolved},
    write_json,
};

/// Everything besides the DXBC that changes the converted code.
#[derive(Serialize, Deserialize, Clone)]
enum Variant {
    Compute,
    Vertex(Vec<Element>),
    Pixel {
        sample_mask: u32,
        dual_source: bool,
        no_depth: bool,
        unorm8: u32,
    },
}

#[derive(Serialize, Deserialize, Clone)]
struct Job {
    name: String,
    dxbc: String,
    file: String,
    out: String,
    variant: Variant,
}

// --- airconv_public.h at DXMT v0.80 (589adb7) ---

#[repr(C)]
struct Common {
    next: *const c_void,
    kind: u32,
    metal_version: u32,
    flags: u32,
}
#[repr(C)]
struct PixelArgs {
    next: *const c_void,
    kind: u32,
    sample_mask: u32,
    dual_source: bool,
    no_depth: bool,
    unorm8: u32,
}
#[repr(C)]
struct RawElement {
    register: u32,
    slot: u32,
    offset: u32,
    format: u32,
    /// bit 0: per instance, the rest: step rate
    step: u32,
}
#[repr(C)]
struct LayoutArgs {
    next: *const c_void,
    kind: u32,
    index_format: u32,
    slot_mask: u32,
    count: u32,
    elements: *const RawElement,
}
#[repr(C)]
#[derive(Default)]
struct Reflection {
    constant_table_index: u32,
    argument_table_index: u32,
    constant_buffers: u32,
    arguments: u32,
    /// Threadgroup size, or the targets a pixel shader writes.
    per_stage: [u32; 3],
    constant_mask: u16,
    sampler_mask: u16,
    uav_mask: u64,
    srv_hi: u64,
    srv_lo: u64,
    output_elements: u32,
    threads_per_patch: u32,
    argument_qwords: u32,
}
#[repr(C)]
#[derive(Default, Clone)]
struct RawArgument {
    kind: u32,
    slot: u32,
    flags: u32,
    offset: u32,
}
#[repr(C)]
struct Code {
    data: *const u8,
    size: u64,
}

unsafe extern "C" {
    fn SM50Initialize(
        code: *const c_void,
        size: usize,
        shader: *mut *mut c_void,
        refl: *mut Reflection,
        error: *mut *mut c_void,
    ) -> i32;
    fn SM50Compile(
        shader: *mut c_void,
        args: *const c_void,
        name: *const c_char,
        out: *mut *mut c_void,
        error: *mut *mut c_void,
    ) -> i32;
    fn SM50GetCompiledBitcode(code: *mut c_void, out: *mut Code);
    fn SM50GetErrorMessage(error: *mut c_void, text: *mut u8, size: usize) -> usize;
    fn SM50GetArgumentsInfo(shader: *mut c_void, cbs: *mut RawArgument, args: *mut RawArgument);
}

fn message(error: *mut c_void) -> String {
    if error.is_null() {
        return "airconv gave no reason".into();
    }
    let mut text = vec![0u8; 1024];
    // SAFETY: `error` came from airconv; it writes at most `text.len()` bytes.
    let n = unsafe { SM50GetErrorMessage(error, text.as_mut_ptr(), text.len()) };
    String::from_utf8_lossy(&text[..n.min(text.len())]).into_owned()
}

/// The vertex buffer slots a vertex shader variant reads, one bit each.
fn slots(v: &Variant) -> u32 {
    match v {
        Variant::Vertex(elements) => elements.iter().fold(0, |m, e| m | 1 << e.slot),
        Variant::Compute | Variant::Pixel { .. } => 0,
    }
}

/// Convert one shader in this process.
fn one(job: &Job) -> Res<Function> {
    let code = std::fs::read(&job.file).map_err(|e| format!("{}: {e}", job.file))?;
    // Checked here again, on the very bytes airconv gets.
    let checked = Dxbc::parse(&code).map_err(|e| format!("{}: {e}", job.file))?;
    if checked.id != job.dxbc {
        return Err(format!("{}: holds shader {}", job.file, checked.id));
    }
    let name = CString::new(job.name.as_str()).map_err(|e| e.to_string())?;
    let (mut shader, mut error, mut made) = (null_mut(), null_mut(), null_mut());
    let mut refl = Reflection::default();
    // SAFETY: the pointers outlive the call and the layouts match the header.
    if unsafe {
        SM50Initialize(
            code.as_ptr().cast(),
            code.len(),
            &mut shader,
            &mut refl,
            &mut error,
        )
    } != 0
    {
        return Err(format!("reading the shader: {}", message(error)));
    }
    let common = Common {
        next: null(),
        kind: 2,
        metal_version: 320,
        flags: 0,
    };
    let common_ptr: *const c_void = (&raw const common).cast();
    let raw: Vec<RawElement>;
    let (pixel, layout);
    let args: *const c_void = match &job.variant {
        Variant::Compute => common_ptr,
        Variant::Pixel {
            sample_mask,
            dual_source,
            no_depth,
            unorm8,
        } => {
            pixel = PixelArgs {
                next: common_ptr,
                kind: 3,
                sample_mask: *sample_mask,
                dual_source: *dual_source,
                no_depth: *no_depth,
                unorm8: *unorm8,
            };
            (&raw const pixel).cast()
        }
        Variant::Vertex(elements) => {
            raw = elements
                .iter()
                .map(|e| RawElement {
                    register: e.register,
                    slot: e.slot,
                    offset: e.offset,
                    format: e.format,
                    step: u32::from(e.per_instance) | e.step_rate << 1,
                })
                .collect();
            layout = LayoutArgs {
                next: common_ptr,
                kind: 4,
                index_format: 0,
                slot_mask: slots(&job.variant),
                count: raw.len() as u32,
                elements: raw.as_ptr(),
            };
            (&raw const layout).cast()
        }
    };
    // SAFETY: as above; `args` points at values that live to the end of this function.
    if unsafe { SM50Compile(shader, args, name.as_ptr(), &mut made, &mut error) } != 0 {
        return Err(format!("converting: {}", message(error)));
    }
    let mut lib = Code {
        data: null(),
        size: 0,
    };
    let mut cbs = vec![RawArgument::default(); refl.constant_buffers as usize];
    let mut arguments = vec![RawArgument::default(); refl.arguments as usize];
    // SAFETY: the two arrays have the lengths airconv reported.
    let bytes = unsafe {
        SM50GetCompiledBitcode(made, &mut lib);
        SM50GetArgumentsInfo(shader, cbs.as_mut_ptr(), arguments.as_mut_ptr());
        std::slice::from_raw_parts(lib.data, lib.size as usize)
    };
    std::fs::write(&job.out, bytes).map_err(|e| format!("{}: {e}", job.out))?;
    let pixel_shader = matches!(job.variant, Variant::Pixel { .. });
    let compute = matches!(job.variant, Variant::Compute);
    Ok(Function {
        name: job.name.clone(),
        dxbc: job.dxbc.clone(),
        path: format!("lib/{}.metallib", job.name),
        bytes: lib.size,
        constant_table_index: refl.constant_table_index,
        argument_table_index: refl.argument_table_index,
        argument_table_qwords: refl.argument_qwords,
        threadgroup: if compute { refl.per_stage } else { [0; 3] },
        targets_written: if pixel_shader { refl.per_stage[0] } else { 0 },
        vertex_slots: slots(&job.variant),
        arguments: cbs
            .into_iter()
            .chain(arguments)
            .map(|a| Argument {
                kind: a.kind,
                slot: a.slot,
                flags: a.flags,
                offset: a.offset,
            })
            .collect(),
    })
}

/// Run a command to its end, or stop it once `limit` has passed.
fn run_within(command: &mut Command, limit: Duration) -> Res<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    // Read both while it runs, or a long message would block it for ever.
    let (status, out, err) = std::thread::scope(|s| {
        let read = |from: Option<&mut dyn Read>| {
            let mut all = vec![];
            from.map_or(Ok(0), |f| f.read_to_end(&mut all)).map(|_| all)
        };
        let out = s.spawn(move || read(out.as_mut().map(|o| o as &mut dyn Read)));
        let err = s.spawn(move || read(err.as_mut().map(|e| e as &mut dyn Read)));
        let end = Instant::now() + limit;
        let status = loop {
            match child.try_wait() {
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(2)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!("stopped: not finished after {limit:?}"));
                }
                Ok(Some(status)) => break Ok(status),
                Err(e) => break Err(e.to_string()),
            }
        };
        (status, out.join(), err.join())
    });
    let status = status?;
    let text = |r: std::thread::Result<std::io::Result<Vec<u8>>>| {
        r.map_err(|_| "reader stopped".to_string())?
            .map_err(|e| e.to_string())
    };
    let (out, err) = (text(out)?, text(err)?);
    if status.success() {
        return Ok(out);
    }
    let why = String::from_utf8_lossy(&err);
    Err(format!("{status}: {}", why.trim()))
}

/// Convert one shader in a process of its own.
fn apart(job: &Job, limit: Duration) -> Res<Function> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let text = serde_json::to_string(job).map_err(|e| e.to_string())?;
    let out = run_within(Command::new(me).args(["--one", &text]), limit)?;
    serde_json::from_slice(&out).map_err(|e| e.to_string())
}

/// Stable 64-bit FNV-1a, so a variant keeps its name from one build to the next.
fn hash(v: &Variant) -> Res<u64> {
    let text = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    Ok(text.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    }))
}

struct Planner {
    dirs: Vec<String>,
    out: String,
    jobs: BTreeMap<String, Job>,
}

impl Planner {
    fn load(&self, id: &str) -> Res<(Dxbc, String)> {
        let found = self
            .dirs
            .iter()
            .find(|d| std::path::Path::new(&format!("{d}/{id}.dxbc")).exists())
            .ok_or_else(|| format!("shader {id} is in none of the folders"))?;
        Ok((Dxbc::load(found, id)?.0, format!("{found}/{id}.dxbc")))
    }

    fn want(&mut self, id: &str, stage: Stage, v: impl Fn(&Dxbc) -> Res<Variant>) -> Res<String> {
        let (shader, file) = self.load(id)?;
        if shader.stage != stage {
            return Err(format!(
                "{id} is a {:?} shader, not {stage:?}",
                shader.stage
            ));
        }
        let variant = v(&shader)?;
        let short = match stage {
            Stage::Pixel => "ps",
            Stage::Vertex => "vs",
            Stage::Compute => "cs",
        };
        let name = format!("{short}_{id}_{:016x}", hash(&variant)?);
        self.jobs.entry(name.clone()).or_insert_with(|| Job {
            out: format!("{}/lib/{name}.metallib", self.out),
            name: name.clone(),
            dxbc: id.into(),
            file,
            variant,
        });
        Ok(name)
    }
}

fn run() -> Res<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, job] = args.as_slice()
        && flag == "--one"
    {
        let job: Job = serde_json::from_str(job).map_err(|e| e.to_string())?;
        let made = one(&job)?;
        println!(
            "{}",
            serde_json::to_string(&made).map_err(|e| e.to_string())?
        );
        return Ok(true);
    }
    let [path, dirs, out, ..] = args.as_slice() else {
        return Err(
            "usage: h3-convert PIPELINES.json DXBC_DIR[:DXBC_DIR] OUT_DIR [--limit SECONDS]".into(),
        );
    };
    let limit = option(&args, "--limit").unwrap_or("20".into());
    let limit = limit
        .parse()
        .map(Duration::from_secs)
        .map_err(|e| format!("--limit {limit}: {e}"))?;
    let manifest: Manifest = read_json(path)?;
    if manifest.schema != 1 {
        return Err(format!("{path}: schema {} is not 1", manifest.schema));
    }
    let renders = || {
        manifest.pipelines.iter().filter_map(|p| match p {
            d3d11::Pipeline::Render(r) => Some(r),
            d3d11::Pipeline::Compute { .. } => None,
        })
    };
    for r in renders() {
        r.check()?;
    }
    let widened = renders()
        .filter(|r| d3d11::depth_is_widened(r.dsv_format))
        .count();
    println!(
        "NOTE {widened} pipelines ask for D24S8 depth and get 32-bit float: Apple chips have no 24-bit depth"
    );
    std::fs::create_dir_all(format!("{out}/lib")).map_err(|e| format!("{out}: {e}"))?;
    let mut plan = Planner {
        dirs: dirs.split(':').map(String::from).collect(),
        out: out.clone(),
        jobs: BTreeMap::new(),
    };
    let mut ids = std::collections::HashSet::new();
    let mut names = vec![];
    for p in &manifest.pipelines {
        if !ids.insert(p.id()) {
            return Err(format!("two pipelines are called {}", p.id()));
        }
        names.push(match p {
            d3d11::Pipeline::Compute { cs, .. } => (
                plan.want(cs, Stage::Compute, |_| Ok(Variant::Compute))?,
                None,
            ),
            d3d11::Pipeline::Render(r) => {
                let vs = plan.want(&r.vs, Stage::Vertex, |s| r.elements(s).map(Variant::Vertex))?;
                let pixel = |_: &Dxbc| {
                    Ok(Variant::Pixel {
                        sample_mask: r.sample_mask,
                        dual_source: r.dual_source(),
                        no_depth: r.dsv_format == 0,
                        unorm8: r.unorm8_mask(),
                    })
                };
                let ps = r.ps.as_ref().map(|id| plan.want(id, Stage::Pixel, pixel));
                (vs, ps.transpose()?)
            }
        });
    }
    let mut unwritten = vec![];
    for r in renders() {
        if let Some(ps) = &r.ps {
            let missing = plan.load(ps)?.0.reads_unwritten(&plan.load(&r.vs)?.0);
            if !missing.is_empty() {
                unwritten.push(format!("{} registers {missing:?}", r.id));
            }
        }
    }
    println!(
        "NOTE {} pipelines read a register their vertex shader does not write (Metal refuses those) {}",
        unwritten.len(),
        unwritten.join(", ")
    );
    let jobs: Vec<Job> = plan.jobs.into_values().collect();
    let next = AtomicUsize::new(0);
    let done = Mutex::new((BTreeMap::new(), vec![]));
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let made = apart(job, limit);
                    let mut d = done.lock().expect("a worker stopped");
                    match made {
                        Ok(f) => drop(d.0.insert(f.name.clone(), f)),
                        Err(e) => d.1.push(format!("{}: {e}", job.name)),
                    }
                }
            });
        }
    });
    let (functions, mut failed) = done.into_inner().map_err(|e| e.to_string())?;
    failed.sort();
    let mut pipelines = vec![];
    for (p, (first, second)) in manifest.pipelines.iter().zip(&names) {
        let ready = |n: &String| functions.contains_key(n);
        if !ready(first) || !second.as_ref().is_none_or(ready) {
            continue; // its shader is in `failed`; the count below tells
        }
        pipelines.push(match p {
            d3d11::Pipeline::Compute { id, .. } => Pipeline::Compute {
                id: id.clone(),
                function: first.clone(),
            },
            d3d11::Pipeline::Render(r) => {
                let written = second.as_ref().map_or(0, |n| functions[n].targets_written);
                let (depth, stencil) = d3d11::depth_format(r.dsv_format)?;
                Pipeline::Render {
                    id: r.id.clone(),
                    vertex: first.clone(),
                    fragment: second.clone(),
                    colors: r.colors(written)?,
                    depth_format: depth.0 as u64,
                    stencil_format: stencil.0 as u64,
                    topology: d3d11::topology(r.topology)?.0 as u64,
                    samples: r.sample_count,
                    alpha_to_coverage: r.blend.alpha_to_coverage,
                }
            }
        });
    }
    let dropped = manifest.pipelines.len() - pipelines.len();
    println!(
        "converted {} of {} shader variants; {} of {} pipelines ready to build",
        functions.len(),
        jobs.len(),
        pipelines.len(),
        manifest.pipelines.len()
    );
    for f in failed.iter().take(10) {
        println!("  FAILED {f}");
    }
    write_json(&format!("{out}/convert-failures.json"), &failed)?;
    write_json(
        &format!("{out}/resolved.json"),
        &Resolved {
            source: manifest.source,
            functions: functions.into_values().collect(),
            pipelines,
        },
    )?;
    Ok(failed.is_empty() && dropped == 0)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("STOPPED: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hang_is_stopped_and_named() {
        let start = Instant::now();
        let got = run_within(
            Command::new("/bin/sleep").arg("30"),
            Duration::from_millis(100),
        );
        assert!(got.expect_err("stopped").contains("not finished after"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn output_and_failures_come_through() {
        let run = |script: &str| {
            run_within(
                Command::new("/bin/sh").args(["-c", script]),
                Duration::from_secs(20),
            )
        };
        // more than a pipe holds
        assert_eq!(
            run("head -c 300000 /dev/zero").expect("fine").len(),
            300_000
        );
        let why = run("echo no such luck >&2; exit 3").expect_err("failed");
        assert!(why.contains("3") && why.contains("no such luck"), "{why}");
    }
}

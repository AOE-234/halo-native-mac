//! The pipeline list to a shader package: which variants of each shader the pipelines need, each converted once, each
//! file checked by Apple's `metal-validate` and disassembler.
use crate::{
    list::{Named, PipelineList, Shaders, write},
    workers::{Job, convert_all},
};
use hn_abi::pipeline::{PipelineDesc, RenderDesc, ShaderId};
use hn_shaders::{
    Res,
    bytes::Writer,
    dxbc::Dxbc,
    formats,
    lit_particles::is_captured,
    package::{Entry, Function, Package, Recipe},
    state::{self, Variant, canonical},
};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};

/// Stable 64-bit FNV-1a, so that a variant keeps its name from one build to the next.
fn name(prefix: &str, id: ShaderId, variant: &Variant) -> String {
    let mut w = Writer::default();
    variant.write(&mut w);
    let hash = w.0.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{prefix}_{id}_{hash:016x}")
}

/// The layout as the hardware feeds it to a vertex shader that calls its position `SV_Position`.
///
/// Halo 3 has one: entry 0 of the HUD's turbulence shader. Direct3D goes by name and makes no layout for it from the
/// engine's `POSITION`. The engine does not look at that answer (2f1939) and draws with the layout that was bound
/// before, made of the same elements for another HUD shader. By then only registers count, and position is in the same
/// one. The description in the package stays as the draw has it.
fn by_register(r: &RenderDesc, vs: &Dxbc) -> RenderDesc {
    let mut r = r.clone();
    let named = |semantic: &str, index: u32| {
        let mut inputs = vs.inputs.iter();
        inputs.any(|p| p.index == index && p.semantic.eq_ignore_ascii_case(semantic))
    };
    for e in &mut r.input_layout {
        if e.semantic.eq_ignore_ascii_case("POSITION")
            && !named("POSITION", e.index)
            && named("SV_POSITION", e.index)
        {
            e.semantic = "SV_POSITION".into();
        }
    }
    r
}

struct Plan<'a> {
    shaders: &'a Shaders,
    jobs: BTreeMap<String, Job>,
}

impl Plan<'_> {
    fn want(&mut self, prefix: &str, id: ShaderId, variant: Variant) -> Res<String> {
        let name = name(prefix, id, &variant);
        let code = self.shaders.get(id)?.clone();
        self.jobs.entry(name.clone()).or_insert_with(|| Job {
            name: name.clone(),
            code,
            variant,
        });
        Ok(name)
    }

    fn render(&mut self, r: &RenderDesc) -> Res<(String, Option<String>)> {
        let vs = Dxbc::parse(self.shaders.get(r.vs)?)?;
        let ps = r.ps.map(|ps| Dxbc::parse(self.shaders.get(ps)?));
        let ps = ps.transpose()?;
        let mut asked = r.input_layout.clone();
        state::as_asked(&mut asked, &vs)?;
        if asked.len() != r.input_layout.len() {
            return Err(format!(
                "its layout has {} elements that vertex shader {} does not read: the graphics layer asks without them \
                 and would never find this entry",
                r.input_layout.len() - asked.len(),
                r.vs
            ));
        }
        let elements = state::elements_drawn(&by_register(r, &vs), &vs, ps.as_ref())?;
        if is_captured(r) {
            return Ok((
                self.want("capture", r.vs, Variant::Capture(elements))?,
                None,
            ));
        }
        if let Some(ps) = &ps {
            let missing = ps.reads_unwritten(&vs);
            if !missing.is_empty() {
                return Err(format!(
                    "the pixel shader reads registers {missing:?}, which the vertex shader does not write: Metal refuses that"
                ));
            }
        }
        let fragment =
            r.ps.map(|ps| self.want("ps", ps, Variant::Pixel(state::pixel_variant(r))))
                .transpose()?;
        Ok((self.want("vs", r.vs, Variant::Vertex(elements))?, fragment))
    }
}

/// The names of the one or two converted functions that a pipeline needs.
type Functions = (String, Option<String>);
/// Names, description and functions.
type OneKind = (Vec<String>, PipelineDesc, Functions);

/// The pipelines of a list, each kind once, with what they need.
#[derive(Default)]
struct Wanted {
    kinds: Vec<OneKind>,
    seen: HashMap<PipelineDesc, usize>,
    failed: Vec<String>,
}

impl Wanted {
    fn add(&mut self, plan: &mut Plan, p: &Named) {
        // The settings as the game made them are checked first, for every entry; only then are harmless differences
        // removed. Otherwise a wrong entry would pass as another name of a right one.
        let legal = match &p.desc {
            PipelineDesc::Render(r) => state::check(r),
            PipelineDesc::Compute(_) => Ok(()),
        };
        if let Err(e) = legal {
            self.failed.push(format!("{}: {e}", p.name));
            return;
        }
        let desc = canonical(&p.desc);
        if let Some(i) = self.seen.get(&desc) {
            self.kinds[*i].0.push(p.name.clone());
            return;
        }
        let functions = match &desc {
            PipelineDesc::Compute(c) => plan.want("cs", c.cs, Variant::Compute).map(|n| (n, None)),
            PipelineDesc::Render(r) => plan.render(r),
        };
        match functions {
            Ok(f) => {
                self.seen.insert(desc.clone(), self.kinds.len());
                self.kinds.push((vec![p.name.clone()], desc, f));
            }
            Err(e) => self.failed.push(format!("{}: {e}", p.name)),
        }
    }
}

/// Apple's own two readers. `metal-validate` checks the container, the disassembler reads the code. Neither ever gets a
/// damaged file: these are the bytes airconv just made.
struct Apple<'a> {
    tools: PathBuf,
    work: &'a Path,
    /// Functions whose container is accepted and whose code still has to be read.
    waiting: Mutex<Vec<String>>,
    refused: Mutex<Vec<String>>,
}

/// So many files are disassembled by one start of `metal-objdump`. `metal-validate` takes one file only.
const AT_ONCE: usize = 32;

impl Apple<'_> {
    fn file(&self, name: &str) -> PathBuf {
        self.work.join(format!("{name}.metallib"))
    }

    fn run(&self, tool: &str, args: &[&str], names: &[String]) -> Res<()> {
        let done = Command::new(self.tools.join(tool))
            .args(args)
            .args(names.iter().map(|n| self.file(n)))
            .stdout(Stdio::null())
            .output();
        let done = done.map_err(|e| format!("{tool}: {e}"))?;
        if done.status.success() {
            return Ok(());
        }
        let why = String::from_utf8_lossy(&done.stderr);
        Err(format!("{tool} refuses it: {}", why.trim()))
    }

    /// Reads the code of these. When it refuses a group, each file is read on its own to name the wrong ones. Files that
    /// are accepted are removed, a refused one stays to be looked at.
    fn read(&self, names: &[String]) -> Res<()> {
        let read = |names: &[String]| self.run("metal-objdump", &["--disassemble-all"], names);
        let mut refused = vec![];
        if let Err(all) = read(names) {
            for n in names {
                if let Err(e) = read(std::slice::from_ref(n)) {
                    refused.push(format!("{n}: {e}"));
                }
            }
            if refused.is_empty() {
                return Err(format!("only {} files together: {all}", names.len()));
            }
        }
        for n in names {
            if !refused.iter().any(|r| r.starts_with(&format!("{n}: "))) {
                let file = self.file(n);
                std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            }
        }
        let mut all = self.refused.lock().map_err(|_| "a thread stopped")?;
        all.append(&mut refused);
        Ok(())
    }

    fn check(&self, f: &Function) -> Res<()> {
        write(&self.file(&f.name), &f.library)?;
        self.run("metal-validate", &[], std::slice::from_ref(&f.name))?;
        let group = {
            let mut waiting = self.waiting.lock().map_err(|_| "a thread stopped")?;
            waiting.push(f.name.clone());
            if waiting.len() < AT_ONCE {
                return Ok(());
            }
            std::mem::take(&mut *waiting)
        };
        self.read(&group)
    }

    /// Reads the last, smaller group and returns every refusal.
    fn finish(self) -> Res<Vec<String>> {
        let last = std::mem::take(&mut *self.waiting.lock().map_err(|_| "a thread stopped")?);
        if !last.is_empty() {
            self.read(&last)?;
        }
        let refused = self.refused.into_inner();
        refused.map_err(|_| "a thread stopped".into())
    }
}

fn tools() -> Res<PathBuf> {
    let found = Command::new("xcrun")
        .args(["-f", "metal-validate"])
        .output()
        .map_err(|e| format!("xcrun: {e}"))?;
    let path = String::from_utf8_lossy(&found.stdout).trim().to_string();
    Path::new(&path)
        .parent()
        .filter(|_| found.status.success())
        .map(Path::to_path_buf)
        .ok_or("no metal-validate".into())
}

pub fn run(args: &[String]) -> Res<()> {
    let [list, pack, out, work] = args else {
        return Err("convert LIST.json SHADERS.pack OUT.package WORK_DIR".into());
    };
    let list = PipelineList::load(Path::new(list))?;
    let mut shaders = Shaders::default();
    shaders.add_pack(Path::new(pack))?;
    let (tools, work) = (tools()?, Path::new(work));
    std::fs::create_dir_all(work).map_err(|e| format!("{}: {e}", work.display()))?;

    let mut plan = Plan {
        shaders: &shaders,
        jobs: BTreeMap::new(),
    };
    let mut wanted = Wanted::default();
    list.pipelines.iter().for_each(|p| wanted.add(&mut plan, p));
    let Wanted {
        kinds, mut failed, ..
    } = wanted;
    let jobs: Vec<Job> = plan.jobs.into_values().collect();
    let done = Mutex::new(vec![]);
    let apple = Apple {
        tools,
        work,
        waiting: Mutex::default(),
        refused: Mutex::default(),
    };
    failed.extend(convert_all(&jobs, &|f: Function| {
        apple.check(&f)?;
        done.lock().map_err(|_| "a thread stopped")?.push(f);
        Ok(())
    })?);
    failed.extend(apple.finish()?);
    if !failed.is_empty() {
        return Err(format!(
            "{} failures:\n  {}",
            failed.len(),
            failed.join("\n  ")
        ));
    }
    let mut functions = done.into_inner().map_err(|_| "a thread stopped")?;
    functions.sort_by(|a, b| a.name.cmp(&b.name));
    let at: HashMap<&str, u32> = functions
        .iter()
        .zip(0..)
        .map(|(f, i)| (f.name.as_str(), i))
        .collect();
    let entry = |(names, desc, (first, second)): OneKind| {
        let recipe = match &desc {
            PipelineDesc::Compute(_) => Recipe::Compute {
                function: at[first.as_str()],
            },
            PipelineDesc::Render(r) => {
                let fragment = second.map(|n| at[n.as_str()]);
                let written = fragment.map_or(0, |i| functions[i as usize].targets_written);
                Recipe::Render {
                    vertex: at[first.as_str()],
                    fragment,
                    colors: state::colors(r, written)?,
                    topology: formats::topology(r.topology)?.0 as u32,
                    samples: r.sample_count,
                    alpha_to_coverage: r.blend.alpha_to_coverage,
                }
            }
        };
        Ok(Entry {
            names,
            desc,
            recipe,
        })
    };
    let entries = kinds.into_iter().map(entry).collect::<Res<Vec<_>>>()?;
    let package = Package::new(functions, entries)?;
    write(Path::new(out), &package.write())?;
    println!(
        "{} of {} pipelines ({} different), {} converted shaders, all accepted by metal-validate and metal-objdump; package {}",
        package.names(),
        list.pipelines.len(),
        package.entries.len(),
        package.functions.len(),
        package.digest
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::pipeline::{Blend, DepthOutput, InputElement};
    use hn_shaders::dxbc::{Param, Stage, container};

    /// A vertex shader with these inputs from its buffers, or, without any, one that works from the number of the vertex.
    fn code(inputs: &[&str]) -> Vec<u8> {
        let all: Vec<_> = match inputs {
            [] => vec![("SV_VertexID", 6u32)],
            some => some.iter().map(|n| (*n, 0)).collect(),
        };
        let mut names = vec![];
        let mut signature = [all.len() as u32, 8].map(u32::to_le_bytes).concat();
        for (register, (name, system)) in (0u32..).zip(&all) {
            let at = (8 + 24 * all.len() + names.len()) as u32;
            let line = [at, 0, *system, 3, register, 0xf0f];
            signature.extend(line.map(u32::to_le_bytes).concat());
            names.extend(name.bytes().chain([0]));
        }
        signature.extend(names);
        let shex = [0x1_0050u32, 2].map(u32::to_le_bytes).concat();
        container(&[(*b"ISGN", &signature), (*b"SHEX", &shex)])
    }

    fn vertex_shader(position: &str) -> Dxbc<'static> {
        let input = |(semantic, register): (&str, u32)| Param {
            semantic: semantic.into(),
            index: 0,
            system_value: 0,
            component: 3,
            register,
            mask: 15,
            used: 15,
        };
        Dxbc {
            id: ShaderId([1; 16]),
            stage: Stage::Vertex,
            version: 0x10050,
            inputs: [(position, 0), ("TEXCOORD", 1)].map(input).to_vec(),
            outputs: vec![],
            chunks: vec![],
        }
    }

    #[test]
    fn a_position_with_the_systems_name_gets_the_same_register() {
        let element = |semantic: &str, offset| InputElement {
            semantic: semantic.into(),
            index: 0,
            format: 16,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        };
        let r = RenderDesc {
            vs: ShaderId([1; 16]),
            hs: None,
            ds: None,
            ps: None,
            input_layout: vec![element("POSITION", 0), element("TEXCOORD", 8)],
            topology: 4,
            rtv_formats: vec![],
            dsv_format: 40,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: true,
                targets: vec![],
            },
            depth_output: DepthOutput::Metal,
        };
        let elements = |name| {
            let vs = vertex_shader(name);
            state::elements(&by_register(&r, &vs), &vs)
        };
        let usual = elements("POSITION").unwrap();
        assert_eq!(usual.iter().map(|e| e.register).collect::<Vec<_>>(), [0, 1]);
        assert_eq!(elements("SV_Position").unwrap(), usual);
        assert!(elements("NORMAL").unwrap_err().contains("NORMAL0"));
    }

    /// Such an entry would be built, and no draw would ever find it: the graphics layer leaves the element out.
    #[test]
    fn an_entry_with_an_element_that_its_shader_does_not_read_is_refused() {
        let mut shaders = Shaders::default();
        let element = |semantic: &str, offset| InputElement {
            semantic: semantic.into(),
            index: 0,
            format: 16,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        };
        let whole = vec![element("POSITION", 0), element("TEXCOORD", 8)];
        let mut made = |inputs: &[&str], input_layout: &[InputElement]| {
            let r = RenderDesc {
                vs: shaders.add(&code(inputs)).unwrap(),
                hs: None,
                ds: None,
                ps: None,
                input_layout: input_layout.to_vec(),
                topology: 4,
                rtv_formats: vec![],
                dsv_format: 40,
                sample_count: 1,
                sample_mask: u32::MAX,
                blend: Blend {
                    alpha_to_coverage: false,
                    independent: true,
                    targets: vec![],
                },
                depth_output: DepthOutput::Metal,
            };
            let mut plan = Plan {
                shaders: &shaders,
                jobs: BTreeMap::new(),
            };
            plan.render(&r).map(drop)
        };
        made(&["POSITION", "TEXCOORD"], &whole).unwrap();
        made(&["SV_Position", "TEXCOORD"], &whole).unwrap();
        made(&[], &[]).unwrap();
        for (inputs, extra) in [
            (&["TEXCOORD"][..], "has 1 elements"),
            (&[], "has 2 elements"),
        ] {
            let why = made(inputs, &whole).unwrap_err();
            assert!(why.contains(extra), "{why}");
        }
    }

    /// Two entries that are the same once harmless differences are gone. The second says something no Direct3D would
    /// take: it has to be refused by name, whether or not the first was already accepted.
    #[test]
    fn a_wrong_entry_is_refused_even_next_to_a_right_one_of_the_same_kind() {
        let id = ShaderId([1; 16]);
        let good = RenderDesc {
            vs: id,
            hs: None,
            ds: None,
            ps: None,
            input_layout: vec![InputElement {
                semantic: "POSITION".into(),
                index: 0,
                format: 16,
                slot: 0,
                offset: 0,
                per_instance: false,
                step_rate: 0,
            }],
            topology: 4,
            rtv_formats: vec![],
            dsv_format: 40,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: true,
                targets: vec![],
            },
            depth_output: DepthOutput::Metal,
        };
        let mut wrong = good.clone();
        // Direct3D refuses a step rate on data that goes on with every vertex.
        wrong.input_layout[0].step_rate = 3;
        let [good, wrong] = [good, wrong].map(|r| PipelineDesc::Render(Box::new(r)));
        assert_eq!(canonical(&good), canonical(&wrong));
        let PipelineDesc::Render(r) = &wrong else {
            unreachable!()
        };
        assert!(state::check(r).is_err());

        let shaders = Shaders::default();
        let mut plan = Plan {
            shaders: &shaders,
            jobs: BTreeMap::new(),
        };
        // The right one is already there; its shader is not needed for this.
        let mut wanted = Wanted::default();
        wanted.seen.insert(canonical(&good), 0);
        wanted
            .kinds
            .push((vec!["right".into()], canonical(&good), ("f".into(), None)));
        for (name, desc) in [("also right", good), ("wrong", wrong)] {
            let name = name.into();
            wanted.add(&mut plan, &Named { name, desc });
        }
        assert_eq!(wanted.kinds[0].0, ["right", "also right"]);
        assert_eq!(wanted.failed.len(), 1);
        assert!(wanted.failed[0].starts_with("wrong: "));
    }
}

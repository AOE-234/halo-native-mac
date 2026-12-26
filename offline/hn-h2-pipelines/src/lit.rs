//! The pipelines of Halo 2's lit smoke (`hn_shaders::lit_particles`): an archive folder of its own beside the rules.
//!
//! airconv converts the game's shaders, but the middle and the last step begin with a shader of ours. So `lit` asks
//! hn-build for the captures and for each draw with the game's vertex shader, and `lit-package` then puts ours in.
use super::*;
use hn_abi::pipeline::ComputeDesc;
use hn_shaders::{
    bytes::{Reader, Writer},
    lit_particles::{self as lit, CAPTURE, DRAW, EXPAND, HULL, PAIRS, SHAPE, WORLD},
    package::{Argument, Entry, Function, Package, Recipe},
    state::canonical,
};
use std::process::Command;

/// One particle per instance, as the engine lays it out. Real play recorded it with the unlit twin of these draws.
const LAYOUT: [(&str, u32, u32, u32); 7] = [
    ("NORMAL", 0, 6, 0),
    ("COLOR", 0, 28, 12),
    ("COLOR", 1, 28, 16),
    ("COLOR", 2, 28, 20),
    ("TEXCOORD", 0, 2, 24),
    ("TEXCOORD", 1, 2, 40),
    ("TEXCOORD", 2, 2, 56),
];

/// The lit draws as the game makes them. Targets and blending are those real play recorded with the unlit twins: color
/// and light, a picture of the particles alone, or color alone for the pass that cuts out by alpha, which does not
/// blend. Any of them with both passes, and with and without alpha written.
///
/// None was ever recorded with the lit shaders themselves, so there are also the states that `anniversary::passes` gives
/// the other particles: into the picture that bends the scene, and with an alpha that is written as it is or only added.
fn draws() -> Vec<RenderDesc> {
    let layout = LAYOUT.map(|(semantic, index, format, offset)| InputElement {
        semantic: semantic.into(),
        index,
        format,
        slot: 0,
        offset,
        per_instance: true,
        step_rate: 1,
    });
    let target = |enable, (src_alpha, dst_alpha), write_mask| BlendTarget {
        enable,
        src: 2,
        dst: 6,
        op: 1,
        src_alpha,
        dst_alpha,
        op_alpha: 1,
        write_mask,
    };
    const SCENE: [&[u32]; 3] = [&[26, 49], &[10], &[26]];
    const BENDS: &[u32] = &[87];
    const SAME: (u32, u32) = (2, 6);
    const BLACK: (u32, u32) = (1, 1);
    let mut states = vec![];
    for mask in [7, 15] {
        for formats in SCENE {
            states.push((formats, target(true, SAME, mask)));
            states.push((formats, target(false, SAME, mask)));
        }
        for formats in SCENE.into_iter().chain([BENDS]) {
            states.push((formats, target(true, BLACK, mask)));
        }
    }
    let mut all = vec![];
    for (vs, ps) in PAIRS {
        for (formats, state) in &states {
            all.push(RenderDesc {
                vs,
                hs: Some(HULL),
                ds: Some(WORLD),
                ps: Some(ps),
                input_layout: layout.to_vec(),
                topology: 35,
                rtv_formats: formats.to_vec(),
                dsv_format: 20,
                sample_count: 1,
                sample_mask: u32::MAX,
                blend: Blend {
                    alpha_to_coverage: false,
                    independent: false,
                    targets: vec![state.clone()],
                },
                depth_output: DepthOutput::Metal,
            });
        }
    }
    all
}

/// The draw with the game's own vertex shader in front of its pixel shader: only for the converter.
fn stand_in(r: &RenderDesc) -> PipelineDesc {
    canonical(&PipelineDesc::Render(Box::new(RenderDesc {
        hs: None,
        ds: None,
        topology: 4,
        ..r.clone()
    })))
}

/// What the converter gets, and beside it what the archive has in the end.
fn lists() -> [List; 2] {
    let list = |source: &str| List {
        schema: 1,
        source: source.into(),
        pipelines: vec![],
    };
    let mut asked = list("Lit smoke, with the game's vertex shaders");
    let mut made = list("Lit smoke: capture, expand, draw");
    let mut add = |name: String, asks: PipelineDesc, desc: PipelineDesc| {
        if !made.pipelines.iter().any(|p| p.desc == desc) {
            asked.pipelines.push(Named {
                name: name.clone(),
                desc: asks,
            });
            made.pipelines.push(Named { name, desc });
        }
    };
    for (i, r) in draws().iter().enumerate() {
        add(
            format!("lit-capture-{}", r.vs),
            canonical(&lit::captured(r)),
            lit::capture(r),
        );
        add(
            format!("lit-draw-{i}"),
            stand_in(r),
            canonical(&lit::draw(r)),
        );
    }
    made.pipelines.push(Named {
        name: EXPAND.into(),
        desc: lit::expand(),
    });
    [asked, made]
}

/// H2 (the extracted shaders), DIR: writes DIR/convert.json, shaders.pack and draw.json.
pub fn build(out: &Path, dir: &Path) -> Res<()> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut wanted: BTreeSet<_> = PAIRS.iter().flat_map(|p| [p.0, p.1]).collect();
    let all = read(&out.join("shaders.pack"))?;
    let (mut r, mut pack) = (Reader::new(&all), Writer::default());
    while r.end().is_err() {
        let code = r.bytes()?;
        if wanted.remove(&Dxbc::parse(code)?.id) {
            pack.bytes(code);
        }
    }
    if !wanted.is_empty() {
        return Err(format!("no code for {wanted:?}"));
    }
    save(&dir.join("shaders.pack"), &pack.0)?;
    let [asked, made] = lists();
    json(&dir.join("convert.json"), &asked)?;
    json(&dir.join("draw.json"), &made)
}

/// The groups that `hn-d3d11` starts the two kernels in (`h2_particles.rs`): no shader has them built in. These numbers
/// only say so to whoever reads the package.
const CAPTURE_GROUP: [u32; 3] = [SHAPE as u32, 4, 1];
const EXPAND_GROUP: [u32; 3] = [64, 1, 1];

fn ours(name: &str, shader: ShaderId, arguments: Vec<Argument>, library: &[u8]) -> Function {
    let kernel = !arguments.is_empty();
    Function {
        name: name.into(),
        shader,
        constant_table_index: 29,
        argument_table_index: 30,
        argument_table_words: if kernel { 7 } else { 0 },
        threadgroup: if kernel { EXPAND_GROUP } else { [0; 3] },
        targets_written: 0,
        vertex_slots: 0,
        arguments,
        library: library.to_vec(),
    }
}

fn xcrun(args: &[&str]) -> Res<Vec<u8>> {
    let done = Command::new("xcrun")
        .args(args)
        .output()
        .map_err(|e| format!("xcrun: {e}"))?;
    match done.status.success() {
        true => Ok(done.stdout),
        false => Err(format!(
            "xcrun {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&done.stderr)
        )),
    }
}

/// Our shaders as a library, checked by Apple's reader. `more`: what else goes to the compiler.
fn compile(source: &str, out: &str, more: &[&str]) -> Res<Vec<u8>> {
    let fixed = [
        "metal",
        "-std=metal4.0",
        "-fno-fast-math",
        "-Werror",
        "-o",
        out,
        source,
    ];
    xcrun(&[&fixed[..], more].concat())?;
    xcrun(&["metal-validate", out])?;
    read(Path::new(out))
}

/// The parameters of `game_vertex` as `lit_particles.metal` declares them, in the words of LLVM 15: vertex buffers, base
/// vertex, vertex, where to write, copy, first copy, and the table with the constants.
const PARAMETERS: [&str; 7] = [
    "i32 addrspace(2)*",
    "i32",
    "i32",
    "i32 addrspace(1)*",
    "i32",
    "i32",
    "%argument_buffer_struct addrspace(2)*",
];
/// The table is handed on as it is. It has the address of each constant buffer, and nothing else.
const TABLE: &str = "%argument_buffer_struct = type { ";
const CONSTANTS: &str = "<4 x i32> addrspace(2)*";

/// Linking goes by name alone. A converter that hands over other values would give a kernel that reads anything, so its
/// function has to be exactly the one that is declared.
fn has_our_signature(listing: &str, name: &str) -> Res<()> {
    let start = format!("define void @{name}(");
    let mut found = listing.lines().filter_map(|l| l.strip_prefix(&start));
    let (Some(rest), None) = (found.next(), found.next()) else {
        return Err(format!("{name}: not one function without a result"));
    };
    let (list, _) = rest.split_once(") ").ok_or("a function without an end")?;
    let same = list.split(", ").zip(0..).all(|(p, i)| {
        let wanted = PARAMETERS.get(i).copied();
        wanted.is_some() && p.strip_suffix(&format!(" %{i}")) == wanted
    });
    if !same || list.split(", ").count() != PARAMETERS.len() {
        return Err(format!(
            "{name}: other parameters than lit_particles.metal has: {list}"
        ));
    }
    let table = listing.lines().find_map(|l| l.strip_prefix(TABLE));
    let members = table.and_then(|t| t.strip_suffix(" }"));
    if !members.is_some_and(|m| m.split(", ").all(|one| one == CONSTANTS)) {
        return Err(format!(
            "{name}: another table than lit_particles.metal has"
        ));
    }
    Ok(())
}

/// The converted vertex shader `f` as the kernel `name`: its code is taken out of its library as text, loses the mark
/// that makes it a vertex shader, and is linked to a kernel that calls it.
fn kernel(dir: &Path, source: &str, f: &Function, name: &str) -> Res<Vec<u8>> {
    let file = |end: &str| dir.join(format!("{name}{end}")).display().to_string();
    let (converted, text) = (file(".vertex.metallib"), file(".ll"));
    let (code, out) = (file(".air"), file(".metallib"));
    save(Path::new(&converted), &f.library)?;
    let listing = xcrun(&["metal-objdump", "--disassemble-all", &converted])?;
    let listing = String::from_utf8(listing).map_err(|e| e.to_string())?;
    let title = format!(" -- {}:", f.name);
    let mut lines = listing
        .lines()
        .skip_while(|l| !(l.starts_with("0x") && l.ends_with(&title)));
    lines.next().ok_or("no code in the converted shader")?;
    let (mark, plain): (Vec<_>, Vec<_>) = lines.partition(|l| l.starts_with("!air.vertex = "));
    if mark.len() != 1 {
        return Err(format!("{}: {} vertex shaders", f.name, mark.len()));
    }
    let plain = plain.join("\n") + "\n";
    has_our_signature(&plain, &f.name)?;
    let plain = plain.replace(&f.name, "game_vertex");
    save(Path::new(&text), plain.as_bytes())?;
    xcrun(&["metal-as", &text, "-o", &code])?;
    let made = compile(source, &out, &[&format!("-DCAPTURE={name}"), &code])?;
    // After a failure they stay, to be looked at.
    for file in [converted, text, code, out] {
        fs::remove_file(&file).map_err(|e| format!("{file}: {e}"))?;
    }
    Ok(made)
}

/// DIR, SOURCE.metal: DIR/convert.package with our own shaders in it as DIR/draw.package.
pub fn package(dir: &Path, source: &Path) -> Res<()> {
    let source = source.to_str().ok_or("a name that is no text")?;
    let file = dir.join(format!("{EXPAND}.metallib")).display().to_string();
    let library = compile(source, &file, &[])?;
    fs::remove_file(&file).map_err(|e| format!("{file}: {e}"))?;
    let converted = Package::read(&read(&dir.join("convert.package"))?)?;
    let draws = draws();
    let one = |r| {
        [
            (stand_in(r), canonical(&lit::draw(r))),
            (canonical(&lit::captured(r)), lit::capture(r)),
        ]
    };
    let ours_for: BTreeMap<_, _> = draws.iter().flat_map(one).collect();
    let (mut functions, mut entries) = (converted.functions, vec![]);
    let vertex = functions.len() as u32;
    functions.push(ours(DRAW, lit::draw_id(), vec![], &library));
    // `Constants` and `Resources` in lit_particles.metal: buffers 0 and 1, textures 126 and 1, sampler 2.
    let argument = |(kind, slot, flags, offset)| Argument {
        kind,
        slot,
        flags,
        offset,
    };
    let arguments = [
        (0, 0, 0, 0),
        (0, 1, 0, 1),
        (2, 126, 2, 0),
        (2, 1, 2, 2),
        (1, 2, 0, 4),
    ];
    let arguments = arguments.map(argument).to_vec();
    functions.push(ours(EXPAND, lit::expand_id(), arguments, &library));
    for mut e in converted.entries {
        let desc = ours_for.get(&e.desc).ok_or("a pipeline nobody asked for")?;
        let Recipe::Render { vertex: v, .. } = &mut e.recipe else {
            return Err("a draw that is none".into());
        };
        match desc {
            PipelineDesc::Render(_) => *v = vertex,
            PipelineDesc::Compute(c) => {
                let (function, f) = (*v, &mut functions[*v as usize]);
                // The kernel hands on constants and vertex buffers, and there must be nothing else to hand on.
                if f.argument_table_words != 0 || f.arguments.iter().any(|a| a.kind != 0) {
                    return Err(format!("{} reads more than constants", f.shader));
                }
                let name = format!("{CAPTURE}_{}", f.shader);
                f.library = kernel(dir, source, f, &name)?;
                f.threadgroup = CAPTURE_GROUP;
                (f.name, f.shader) = (name, c.cs);
                e.recipe = Recipe::Compute { function };
            }
        }
        e.desc = desc.clone();
        entries.push(e);
    }
    entries.push(Entry {
        names: vec![EXPAND.into()],
        desc: PipelineDesc::Compute(ComputeDesc {
            cs: lit::expand_id(),
        }),
        recipe: Recipe::Compute {
            function: vertex + 1,
        },
    });
    // The stand-ins' vertex shaders have done their part.
    let used: BTreeSet<u32> = entries
        .iter()
        .flat_map(|e| match &e.recipe {
            Recipe::Compute { function } => vec![*function],
            Recipe::Render {
                vertex, fragment, ..
            } => [Some(*vertex), *fragment].into_iter().flatten().collect(),
        })
        .collect();
    let place = |old: u32| used.range(..old).count() as u32;
    for e in &mut entries {
        match &mut e.recipe {
            Recipe::Compute { function } => *function = place(*function),
            Recipe::Render {
                vertex, fragment, ..
            } => {
                *vertex = place(*vertex);
                *fragment = fragment.map(place);
            }
        }
    }
    let kept = functions
        .into_iter()
        .zip(0..)
        .filter(|(_, i)| used.contains(i))
        .map(|(f, _)| f)
        .collect();
    let package = Package::new(kept, entries)?;
    println!(
        "lit smoke: {} pipelines, {} shaders",
        package.entries.len(),
        package.functions.len()
    );
    save(&dir.join("draw.package"), &package.write())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archive_has_what_the_layer_asks_for() {
        let [asked, made] = lists();
        // Two captures and one kernel; two shader pairs with three sets of targets in six states and one in two.
        assert_eq!((asked.pipelines.len(), made.pipelines.len()), (42, 43));
        let has = |d: PipelineDesc| made.pipelines.iter().any(|p| p.desc == canonical(&d));
        for r in draws() {
            assert_eq!(lit::projects(&r), Ok(true));
            assert!(has(lit::capture(&r)) && has(lit::draw(&r)) && has(lit::expand()));
        }
        for p in &asked.pipelines {
            let PipelineDesc::Render(r) = &p.desc else {
                panic!("the converter has no kernel to convert")
            };
            assert!(hn_shaders::state::check(r).is_ok());
        }
    }

    #[test]
    fn only_the_declared_function_is_linked() {
        let list: Vec<_> = PARAMETERS
            .iter()
            .enumerate()
            .map(|(i, p)| format!("{p} %{i}"))
            .collect();
        let of = |list: &[String]| {
            format!(
                "{TABLE}{CONSTANTS}, {CONSTANTS} }}\ndefine void @vs_1({}) local_unnamed_addr {{\n}}\n",
                list.join(", ")
            )
        };
        assert_eq!(has_our_signature(&of(&list), "vs_1"), Ok(()));
        assert!(has_our_signature(&of(&list), "vs_2").is_err());
        assert!(has_our_signature(&of(&list[..6]), "vs_1").is_err());
        let more = [&list[..], &["i32 %7".into()]].concat();
        assert!(has_our_signature(&of(&more), "vs_1").is_err());
        let mut swapped = list.clone();
        swapped[2] = "float %2".into();
        assert!(has_our_signature(&of(&swapped), "vs_1").is_err());
        let table = of(&list).replace("<4 x i32>", "float");
        assert!(has_our_signature(&table, "vs_1").is_err());
    }
}

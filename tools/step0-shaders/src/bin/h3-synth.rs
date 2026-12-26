//! h3-synth SHADERS.json DXBC_DIR VERTEX_DIR OUT.json
//!
//! Made-up draw settings, so the converter, builder and loader can be tried
//! before job 3 delivers the real ones. NOT what Halo 3 draws with: it only
//! makes legal pairs. Every chosen shader is in at least one pipeline.
use serde::Deserialize;
use std::process::ExitCode;
use step0_shaders::{
    Res,
    d3d11::{Blend, BlendTarget, InputElement, Manifest, Pipeline, Render},
    dxbc::{Dxbc, Param, Stage},
    read_json, write_json,
};

#[derive(Deserialize)]
struct Row {
    id: String,
}

fn feeds(vs: &Dxbc, ps: &Dxbc) -> bool {
    // D3D names 0 = ordinary value, 2 and 3 = clip and cull distance; the
    // others (position, front face, ...) come from the hardware.
    let needed = |p: &&Param| matches!(p.system_value, 0 | 2 | 3);
    ps.inputs.iter().filter(needed).all(|i| {
        vs.outputs.iter().any(|o| {
            // D3D11 links by register and component; the names must agree too
            o.register == i.register
                && o.mask.trailing_zeros() == i.mask.trailing_zeros()
                && i.mask & !o.mask == 0
                && o.index == i.index
                && o.semantic.eq_ignore_ascii_case(&i.semantic)
                && o.component == i.component
        })
    })
}

fn layout(vs: &Dxbc) -> Vec<InputElement> {
    let own = vs.inputs.iter().filter(|p| p.system_value == 0);
    own.map(|p| InputElement {
        semantic: p.semantic.clone(),
        index: p.index,
        format: match p.component {
            1 => 30, // R8G8B8A8_UINT
            2 => 14, // R16G16B16A16_SINT
            _ => 2,  // R32G32B32A32_FLOAT
        },
        slot: 0,
        offset: u32::MAX,
        per_instance: false,
        step_rate: 0,
    })
    .collect()
}

fn blend(n: usize) -> BlendTarget {
    // opaque, alpha, additive, multiply, colour only
    let (enable, src, dst, write_mask) = [
        (false, 2, 1, 15),
        (true, 5, 6, 15),
        (true, 2, 2, 15),
        (true, 9, 1, 15),
        (false, 2, 1, 7),
    ][n % 5];
    BlendTarget {
        enable,
        src,
        dst,
        op: 1,
        src_alpha: 2,
        dst_alpha: 1,
        op_alpha: 1,
        write_mask,
    }
}

fn render(n: usize, id: String, vs: &Dxbc, ps: Option<&Dxbc>) -> Render {
    let mut rtv_formats = vec![];
    let outs = ps.map(|p| p.outputs.as_slice()).unwrap_or_default();
    let is_target = |o: &&Param| o.semantic.eq_ignore_ascii_case("SV_Target");
    let mut integer = false;
    for o in outs.iter().filter(is_target) {
        let slot = o.index as usize;
        rtv_formats.resize(rtv_formats.len().max(slot + 1), 0);
        rtv_formats[slot] = match o.component {
            1 => 30,
            2 => 14,
            _ => [28, 10, 24, 26, 87, 29][(n + slot) % 6],
        };
        integer |= o.component != 3;
    }
    let writes_depth = outs.len() > outs.iter().filter(is_target).count();
    let color_only = n % 5 == 4 && !writes_depth && ps.is_some();
    Render {
        id,
        vs: vs.id.clone(),
        ps: ps.map(|p| p.id.clone()),
        input_layout: layout(vs),
        topology: 4,
        rtv_formats,
        dsv_format: if color_only { 0 } else { 45 },
        sample_count: if n % 8 == 7 { 4 } else { 1 },
        sample_mask: u32::MAX,
        blend: Blend {
            alpha_to_coverage: false,
            independent: false,
            targets: vec![blend(if integer { 0 } else { n })],
        },
    }
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rows, dir, partners, out] = args.as_slice() else {
        return Err("usage: h3-synth SHADERS.json DXBC_DIR VERTEX_DIR OUT.json".into());
    };
    let rows: Vec<Row> = read_json(rows)?;
    let load = |id: &str| Dxbc::load(dir, id).map(|s| s.0);
    let chosen: Vec<Dxbc> = rows.iter().map(|r| load(&r.id)).collect::<Res<_>>()?;
    let mut names: Vec<String> = std::fs::read_dir(partners)
        .map_err(|e| format!("{partners}: {e}"))?
        .filter_map(|f| f.ok()?.file_name().into_string().ok())
        .filter_map(|f| f.strip_suffix(".dxbc").map(String::from))
        .collect();
    names.sort();
    let mut vertex: Vec<Dxbc> = names
        .iter()
        .map(|id| Dxbc::load(partners, id).map(|s| s.0))
        .collect::<Res<_>>()?;
    // the chosen 220 first, so as few outside shaders as possible are used
    vertex.sort_by_key(|v| !chosen.iter().any(|c| c.id == v.id));
    let (mut pipelines, mut outside, mut alone) = (vec![], std::collections::BTreeSet::new(), 0);
    for (n, s) in chosen.iter().enumerate() {
        pipelines.push(match s.stage {
            Stage::Compute => Pipeline::Compute {
                id: format!("cs-{}", s.id),
                cs: s.id.clone(),
            },
            Stage::Pixel => {
                let vs = vertex
                    .iter()
                    .find(|v| feeds(v, s))
                    .ok_or_else(|| format!("no vertex shader feeds pixel shader {}", s.id))?;
                if !chosen.iter().any(|c| c.id == vs.id) {
                    outside.insert(vs.id.clone());
                }
                Pipeline::Render(Box::new(render(n, format!("ps-{}", s.id), vs, Some(s))))
            }
            Stage::Vertex => {
                let ps = chosen
                    .iter()
                    .find(|p| p.stage == Stage::Pixel && feeds(s, p));
                alone += usize::from(ps.is_none());
                Pipeline::Render(Box::new(render(n, format!("vs-{}", s.id), s, ps)))
            }
        });
    }
    // Same two shaders as an earlier pipeline, other target format: the loader
    // must not take the earlier one for it.
    let twin = pipelines.iter().find_map(|p| match p {
        Pipeline::Render(r) if r.rtv_formats.first() == Some(&28) => Some(r.clone()),
        _ => None,
    });
    let mut r = twin.ok_or("no pipeline to make a format twin of")?;
    {
        r.id = format!("format-twin-of-{}", r.id);
        r.rtv_formats[0] = 61; // R8_UNORM: also 8-bit unorm, so the same converted shader
        pipelines.push(Pipeline::Render(r));
    }
    println!(
        "{} made-up pipelines over {} chosen shaders; {} vertex shaders from outside the choice; {alone} vertex shaders tried without a pixel shader",
        pipelines.len(),
        chosen.len(),
        outside.len()
    );
    write_json(
        out,
        &Manifest {
            schema: 1,
            source: "synthetic".into(),
            pipelines,
        },
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("STOPPED: {e}");
            ExitCode::from(2)
        }
    }
}

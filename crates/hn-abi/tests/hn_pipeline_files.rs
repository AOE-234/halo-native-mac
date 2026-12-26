//! Pipeline descriptions as files, and as keys. The offline tools write them and the app looks pipelines up by them.
use hn_abi::pipeline::*;
use std::collections::HashSet;

fn render() -> RenderDesc {
    RenderDesc {
        vs: ShaderId([1; 16]),
        hs: None,
        ds: None,
        ps: Some(ShaderId([2; 16])),
        input_layout: vec![InputElement {
            semantic: "POSITION".into(),
            index: 0,
            format: 6,
            slot: 0,
            offset: u32::MAX,
            per_instance: false,
            step_rate: 0,
        }],
        topology: 4,
        rtv_formats: vec![28, 0, 10],
        dsv_format: 45,
        sample_count: 1,
        sample_mask: u32::MAX,
        blend: Blend {
            alpha_to_coverage: false,
            independent: false,
            targets: vec![BlendTarget {
                enable: true,
                src: 2,
                dst: 1,
                op: 1,
                src_alpha: 2,
                dst_alpha: 1,
                op_alpha: 1,
                write_mask: 15,
            }],
        },
        depth_output: DepthOutput::Shader,
    }
}

#[test]
fn every_shader_is_part_of_the_key_and_survives_a_file() {
    let shader = Some(ShaderId([3; 16]));
    let all = [
        render(),
        RenderDesc {
            hs: shader,
            ..render()
        },
        RenderDesc {
            ds: shader,
            ..render()
        },
        RenderDesc {
            hs: shader,
            ds: shader,
            ..render()
        },
        RenderDesc {
            ps: None,
            ..render()
        },
    ]
    .map(|r| PipelineDesc::Render(Box::new(r)));
    for desc in &all {
        let text = serde_json::to_string(desc).unwrap();
        assert_eq!(
            &serde_json::from_str::<PipelineDesc>(&text).unwrap(),
            desc,
            "{text}"
        );
    }
    assert_eq!(HashSet::from(all).len(), 5);
}

#[test]
fn a_file_without_hull_and_domain_shaders_has_none() {
    let mut file = serde_json::to_value(render()).unwrap();
    let fields = file.as_object_mut().unwrap();
    assert!(fields.remove("hs").is_some() && fields.remove("ds").is_some());
    assert_eq!(
        serde_json::from_value::<RenderDesc>(file).unwrap(),
        render()
    );
}

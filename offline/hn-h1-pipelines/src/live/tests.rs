use super::*;
#[test]
fn alpha_takes_the_alpha_form() {
    let t = target(Some((9, 3, 1)), 15);
    assert_eq!((t.src_alpha, t.dst_alpha, t.op_alpha), (7, 5, 1));
    assert!(t.enable && !target(None, 7).enable);
}
#[test]
fn a_new_kind_of_piece_has_no_rule() {
    assert!(has_a_rule((*b"sgla", 0, false)) && has_a_rule((*b"spla", 4, false)));
    // Plasma in the level, a model's piece without bones, a light map on a model, a class of its own.
    for piece in [
        (*b"spla", 0, false),
        (*b"soso", 0, false),
        (*b"sgla", 4, true),
        (*b"sgla", 2, true),
        (*b"sxxx", 0, false),
    ] {
        assert!(!has_a_rule(piece), "{piece:?}");
    }
}
/// The draw that stopped Two Betrayals and Assault on the Control Room.
#[test]
#[ignore = "needs HN_CE_COLLECTION, the game's own files"]
fn glass_without_a_light_map_is_listed() -> Result<()> {
    let root = std::env::var_os("HN_CE_COLLECTION").ok_or("HN_CE_COLLECTION is not set")?;
    let root = Path::new(&root).join("halo1");
    let there = pieces(&root.join("maps"))?;
    assert_eq!(there[&(*b"sgla", 0, false)], 117);
    let rules = Rules::read(&root)?;
    let mut pack = Pack::new();
    let fx = fs::read(root.join("shaders/fx.bin"))?;
    generic::fx(&fx, &mut pack, &mut BTreeSet::new())?;
    let vsh = fs::read(root.join("shaders/vsh.bin"))?;
    let mut r = Reader::new(&vsh);
    for _ in 0..65 {
        add(&mut pack, r.bytes()?)?;
    }
    let mut live = Live {
        rules: &rules,
        code: pack
            .iter()
            .map(|(id, b)| Ok((*id, Dxbc::parse(b)?)))
            .collect::<Result<_>>()?,
        list: BTreeMap::new(),
        glass: BTreeMap::new(),
    };
    let glass = rules.effects.iter().find(|e| e.name == GLASS.0);
    let glass = glass.ok_or("no such effect")?;
    let [passes] = &glass.techniques[..] else {
        return Err("not one technique".into());
    };
    let [without, with] = passes[..] else {
        return Err("not two passes".into());
    };
    // The one for a light map reads the place in it.
    live.effect(&glass.name, glass.vertex, with)?;
    assert!(live.glass.is_empty());
    live.effect(&glass.name, glass.vertex, without)?;
    assert!(live.glass.keys().any(|d| match d {
        PipelineDesc::Render(r) => {
            r.vs == rules.vertices[48]
                && r.input_layout.len() == 5
                && (&r.rtv_formats[..], r.dsv_format) == (&[87][..], 20)
                && r.blend.targets == [target(Some((5, 6, 1)), 7)]
        }
        PipelineDesc::Compute(_) => false,
    }));
    Ok(())
}
#[test]
fn many_recorded_draws_go_into_more_archives() {
    let named = |n: u32| -> Vec<_> {
        let one = |i: u32| Named {
            name: i.to_string(),
            desc: PipelineDesc::Compute(ComputeDesc {
                cs: ShaderId([i as u8; 16]),
            }),
        };
        (0..n).map(one).collect()
    };
    let folders = |rest, rules| -> Vec<_> {
        parts(&named(rest), &[&named(rules), &named(1)], 3)
            .map(|(folder, source, part)| (folder, source == "Recorded draws", part.len()))
            .collect()
    };
    let part = |folder: &str, recorded, n| (folder.to_owned(), recorded, n);
    assert_eq!(
        folders(4, 5),
        [
            part("recorded", true, 3),
            part("rules-000", true, 1),
            part("rules-001", false, 3),
            part("rules-002", false, 2),
            part("rules-003", false, 1),
        ]
    );
    // With a rule for every draw there is still a first folder.
    assert_eq!(
        folders(0, 4),
        [
            part("recorded", false, 3),
            part("rules-000", false, 1),
            part("rules-001", false, 1)
        ]
    );
}
#[test]
fn the_motion_sensor_has_no_depth() -> Result<()> {
    for name in ["screen_clr_const", "hud_meters", "widget_sprite"] {
        assert_eq!(kind(name)?.surfaces, [FRAME, SMALL]);
    }
    Ok(())
}
#[test]
fn kinds_by_the_longest_name() -> Result<()> {
    assert_eq!(kind("env_spec_light_flat")?.vertices, [20, 21]);
    assert!(kind("env_spec_lm_flat")?.vertices.is_empty());
    assert!(kind("model_shadow")?.surfaces.contains(&SMALL));
    assert!(!kind("model_mask_none")?.surfaces.contains(&SMALL));
    assert!(
        kind("transparent_water_bumpmap_convolution")?
            .surfaces
            .contains(&SMALL)
    );
    assert!(kind("something").is_err());
    Ok(())
}

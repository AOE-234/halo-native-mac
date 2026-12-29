
// Added to Halo 3's rules by `build.rs`. Offsets are in halo3odst.dll.

/// What ODST draws that Halo 3 does not.
const ODST_RULES: [(Rule, &str); 3] = [
    (
        Rule::Fading,
        "Entry 18: the depth of a mesh that fades in or out, just before the mesh itself, in the albedo, lit and \
         shadow passes, with colour off (2dea5c, from 2a9758, 2dcccc, 2dcf58 and 2dd038)",
    ),
    (
        Rule::HudCamera,
        "The night-vision and map camera over the finished picture, blend mode 5 (2b0ca4), and the depth of the things \
         it outlines (2de464)",
    ),
    (
        Rule::ScreenEffect,
        "`rmss` materials over the whole finished picture, entries 0 and 1 (2cd100)",
    ),
];

impl Builder<'_, '_> {
    fn fading(
        &mut self,
        kind: Kind,
        m: &Material,
        mesh: Mesh,
        stencils: &[Option<Stencil>],
    ) -> Result<()> {
        use DepthMode::{ShadowBias, Test, Write};
        // The albedo and lit targets have the same formats, so this is both. Motion blur leaves its own blend on.
        let depth_only = Pass {
            rule: Rule::Fading,
            targets: LIT,
            depth: DEPTH32,
            masks: NO_COLOUR,
            depth_modes: &[Write, Test],
            stencils,
        };
        for mode in [OPAQUE, MOTION_BLUR] {
            self.material(kind, m, mesh, &[ODST_DEPTH_ONLY], mode, false, &depth_only)?;
        }
        // With the visor on, the depth of what it outlines goes in beside the finished picture (2de464).
        let outlined = Pass {
            rule: Rule::HudCamera,
            targets: SCREEN,
            ..depth_only
        };
        self.material(kind, m, mesh, &[entry::SHADOW_GENERATE], OPAQUE, false, &outlined)?;
        let shadow = Pass {
            targets: &[],
            depth: DEPTH24,
            depth_modes: &[ShadowBias],
            ..depth_only
        };
        self.material(kind, m, mesh, &[ODST_DEPTH_ONLY], OPAQUE, false, &shadow)
    }

    fn odst(&mut self) -> Result<()> {
        let map = self.reader.map;
        let mesh = Mesh {
            vertex: vertex::SCREEN,
            topology: STRIP,
            transfer: 0,
            vertex_colors: false,
        };
        for (_, tag) in map.of_kind(b"rmss") {
            let m = self
                .reader
                .material(tag.at)
                .map_err(|e| format!("{}: {e}", tag.name))?;
            for depth in [DEPTH32, 0] {
                // It sets no write mask, like every full-screen step.
                for masks in LEFT_OVER {
                    let pass = Pass {
                        rule: Rule::ScreenEffect,
                        targets: SCREEN,
                        depth,
                        masks,
                        depth_modes: &[DepthMode::Off],
                        stencils: &[None],
                    };
                    let entries = &[entry::DEFAULT, entry::ALBEDO];
                    self.material(tag.kind, &m, mesh, entries, m.blend, false, &pass)?;
                }
            }
        }
        Ok(())
    }
}

const ODST_DEPTH_ONLY: u8 = 18;

/// Engine shaders that ODST has of its own (`odst::OWN` plus their place), or uses in another way than Halo 3.
fn odst_engine_rules(index: usize, entry: u8) -> Option<Vec<Screen>> {
    use DepthMode::{Off, Test, Write};
    const OWN: usize = crate::odst::OWN;
    const OFF: &[u8] = &[OPAQUE];
    const RG16: &[u32] = &[35];
    const ANY: &[u32] = &[STRIP, LIST];
    let one = |rule, targets, masks, modes, topologies, depth_modes| Screen {
        ps: Ps::Own,
        topologies,
        modes,
        pass: Pass {
            depth_modes,
            ..screen(rule, targets, DEPTH32, masks, modes).pass
        },
    };
    Some(match index - if index >= OWN { OWN } else { 0 } {
        // copy_rgbe_to_rgb: the G-buffer's colours into the lit target, and that into the picture (2a6484, 2c5ad8).
        // The second target of the scene can still be bound (2a657f).
        7 if index < OWN => [full_size(SCREEN, OFF), full_size(LIT, OFF)].concat(),
        // The mesh of an outlined thing beside the finished picture: only its depth.
        17 if index < OWN => vec![
            one(Rule::SceneHelper, &[], NO_ALPHA, OFF, &[STRIP], &[Test]),
            one(Rule::SceneHelper, &[], ALL, OFF, &[STRIP], &[Test]),
            // The pixel shader is taken away again before the draw (2de5d0).
            Screen {
                ps: Ps::None,
                ..one(Rule::HudCamera, SCREEN, NO_COLOUR, OFF, ANY, &[Write])
            },
        ],
        // Depth of field and fog over the lit scene, with both targets bound (2ad7ec).
        54 | 59 if index < OWN => vec![
            one(Rule::PostProcess, LIT, ALL, &[OPAQUE, 5], &[STRIP], &[Off]),
            one(Rule::PostProcess, LIT, NO_ALPHA, &[OPAQUE, 5], &[STRIP], &[Off]),
            one(Rule::PostProcess, SCREEN, ALL, &[OPAQUE, 5], &[STRIP], &[Off]),
        ],
        // The two ripple buffers, surfaces 51 and 52 (2aaf38, 2ae13c). Entry 11 is as in Halo 3.
        58 if index < OWN && entry != 11 => {
            let (target, modes): (&'static [u32], &'static [u8]) = match entry {
                9 => (&[RGBA8], OFF),
                entry::ALBEDO => (&[RG16_FLOAT], &[ADD]),
                _ => (&[RG16_FLOAT], OFF),
            };
            vec![Screen {
                topologies: ANY,
                ..screen(Rule::WaterRipple, target, 0, ALL, modes)
            }]
        }
        // Also the scene, shrunk to the middle of a small picture for the Firefight camera (2debb0, 2c42f4).
        60 if index < OWN => {
            let mut all = full_size(SCREEN, &[OPAQUE, ADD, ALPHA]);
            all.push(screen(Rule::PostProcess, RG16, 0, ALL, OFF));
            all
        }
        // The shield's own depth, before the shield.
        61 if index < OWN && entry == ODST_DEPTH_ONLY => {
            vec![one(Rule::Fading, LIT, NO_COLOUR, &[OPAQUE, ADD], ANY, &[Test])]
        }
        93 if index >= OWN => LEFT_OVER
            .map(|masks| one(Rule::ShieldImpact, LIT, masks, &[ADD], ANY, &[Test]))
            .into(),
        // clear_letterbox: only the first target (1bb910), or both of the scene, seen in L200.
        99 if index < OWN => [(SCREEN, ALL), (SCREEN, NO_ALPHA), (LIT, ALL), (LIT, NO_ALPHA)]
            .map(|(t, masks)| one(Rule::SceneHelper, t, masks, OFF, &[STRIP], &[Write]))
            .into(),
        90 | 91 | 94 | 95 if index >= OWN => {
            vec![one(Rule::HudCamera, SCREEN, ALL, &[5], &[STRIP], &[Off])]
        }
        // stencil_depth_fail: marks what is behind the level, after the level's own depth (2a87d4).
        106 if index >= OWN => vec![one(Rule::SceneHelper, &[], ALL, OFF, &[STRIP], &[Test])],
        _ => return None,
    })
}

#[cfg(test)]
mod odst_tests {
    use super::*;

    #[test]
    fn the_copy_of_the_colours_goes_to_one_target_and_to_both() {
        let steps = engine_rules(7, 0);
        for targets in [SCREEN, LIT] {
            assert!(steps.iter().any(|s| s.pass.targets == targets));
        }
    }
}

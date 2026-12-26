//! The classic pipelines that play asks for, by rule instead of by recording, as `hn-h2-pipelines/src/live.rs` does it
//! for Halo 2.
//!
//! Shaders are paired in code: a pixel shader with the vertex shader its table names, or with one of the same kind
//! ([`Kind`]). The state around a pair is the engine's own: its eight framebuffer functions, the factors that single effects set, four
//! write masks, and depth format 20. All of it was read off recorded draws, and every recorded classic draw has to
//! follow from these rules, or [`build`] fails. The Anniversary draws have rules of their own (`scene.rs`).
//!
//! `rules.rs` keeps the older list, which is sealed: it had the depth formats of Direct3D 9.
use super::*;
use hn_abi::pipeline::*;
use hn_shaders::{dxbc::Stage, state, texts::TextShaders};
use list::{List, Named};
use rules::Rules;

/// The MDB file behind one archive fills up beyond this (docs/tried.md).
const LIMIT: usize = 6_000;
type Surface = (u32, u32);
const FRAME: Surface = (87, 20);
/// Without depth: what is drawn into small pictures, for the sun, shadows and water.
const SMALL: Surface = (87, 0);
/// The engine's last copy to the screen.
const SCREEN: Surface = (28, 0);

/// Color factors that single effects set by themselves, beside the engine's eight functions.
const OWN: [(u32, u32, u32); 9] = [
    (7, 2, 1),   // reflections and highlights, by what is already in the picture's alpha
    (7, 1, 1),   // the same, as a mask
    (8, 2, 1),   // by what is missing from it
    (5, 2, 1),   // glass, plasma, sprites
    (1, 3, 1),   // tinted glass, water
    (1, 4, 1),   // shadows
    (2, 5, 1),   // meters
    (1, 5, 1),   // the motion sensor's fading
    (10, 15, 5), // flashes
];

#[derive(Clone, Copy, PartialEq)]
enum Factors {
    /// The engine's eight functions.
    Engine,
    /// And [`OWN`].
    Own,
    /// And any that these effects could make of theirs: flashes and filters over the whole view set the factors and the
    /// operation one by one, so what was there before stays.
    Any,
}
struct Kind {
    /// Which effects, by the start of their names.
    names: &'static [&'static str],
    /// Vertex shaders beside the one in the table. Those whose signature does not match are left out.
    vertices: &'static [usize],
    /// Write masks of draws that blend.
    masks: &'static [u32],
    factors: Factors,
    surfaces: &'static [Surface],
}
/// `psh.bin` and the last three of `fx.bin`, which have no names.
const PLAIN: &str = "plain";
/// The shaders of transparent surfaces. The maps' tags give most of their pairs, but recorded draws have the same shaders
/// with other functions.
const SURFACE: &str = "surface";
const PARTICLE: &str = "particle";
/// The nameless ones again, with every vertex shader that fits.
const WITH_ANY: &str = "nameless";
const EVERY: [usize; 65] = {
    let mut all = [0; 65];
    let mut i = 0;
    while i < all.len() {
        all[i] = i;
        i += 1;
    }
    all
};
const KINDS: [Kind; 14] = [
    Kind {
        names: &[WITH_ANY],
        vertices: &EVERY,
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &[PARTICLE],
        vertices: &[2, 3, 4],
        masks: &[7, 15],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &[SURFACE],
        vertices: &[37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47],
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["env_spec_light"],
        vertices: &[20, 21],
        masks: &[7, 8, 15],
        factors: Factors::Own,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["env_"],
        vertices: &[],
        masks: &[7, 8, 15],
        factors: Factors::Own,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["model_shadow"],
        vertices: &[33],
        masks: &[7],
        factors: Factors::Own,
        surfaces: &[FRAME, SMALL],
    },
    Kind {
        names: &["model_", "active_camouflage"],
        vertices: &[25, 26, 27, 28, 29, 30, 31],
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["eff_"],
        vertices: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 24, 35, 36],
        masks: &[7],
        factors: Factors::Engine,
        surfaces: &[FRAME],
    },
    Kind {
        names: &[
            "transparent_water_bumpmap",
            "shadow_convolve",
            "sun_glow_convolve",
        ],
        vertices: &[0, 24, 35, 36],
        masks: &[7, 15],
        factors: Factors::Own,
        surfaces: &[FRAME, SMALL],
    },
    Kind {
        names: &["transparent_"],
        vertices: &[
            34, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
        ],
        masks: &[7],
        factors: Factors::Own,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["screen_flash"],
        vertices: &[35, 36],
        masks: &[7],
        factors: Factors::Any,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["screen_effect"],
        vertices: &[0],
        masks: &[7],
        factors: Factors::Any,
        surfaces: &[FRAME],
    },
    Kind {
        names: &["screen_", "hud_", "sun_glow_draw", "widget_"],
        vertices: &[24, 35, 36, 64],
        masks: &[7, 15],
        factors: Factors::Own,
        // The motion sensor is drawn into a small picture (b51670).
        surfaces: &[FRAME, SMALL],
    },
    Kind {
        names: &[PLAIN],
        vertices: &[
            0, 2, 12, 24, 32, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 60, 64,
        ],
        masks: &[7, 8, 15],
        factors: Factors::Own,
        surfaces: &[FRAME, SMALL, SCREEN],
    },
];
fn kind(name: &str) -> Result<&'static Kind> {
    KINDS
        .iter()
        .find(|k| k.names.iter().any(|n| name.starts_with(n)))
        .ok_or_else(|| format!("{name}: an effect of no known kind").into())
}

/// Direct3D 9 had one set of factors. For alpha the engine takes the alpha form of each.
fn target(factors: Option<(u32, u32, u32)>, write_mask: u32) -> BlendTarget {
    let (src, dst, op) = factors.unwrap_or((2, 1, 1));
    let alpha = |n| match n {
        3 => 5,
        4 => 6,
        9 => 7,
        10 => 8,
        _ => n,
    };
    BlendTarget {
        enable: factors.is_some(),
        src,
        dst,
        op,
        src_alpha: alpha(src),
        dst_alpha: alpha(dst),
        op_alpha: op,
        write_mask,
    }
}

struct Live<'a> {
    rules: &'a Rules,
    code: BTreeMap<ShaderId, Dxbc<'a>>,
    list: BTreeMap<PipelineDesc, String>,
}
impl Live<'_> {
    fn add(
        &mut self,
        name: &str,
        vertex: usize,
        pixel: ShaderId,
        t: BlendTarget,
        on: Surface,
    ) -> Result<()> {
        let vs = self.rules.vertices[vertex];
        let desc = RenderDesc {
            vs,
            hs: None,
            ds: None,
            ps: Some(pixel),
            // Vertex shader 2 gets its coordinates packed, which its signature does not say.
            input_layout: match vertex {
                2 => self.rules.layouts[&10].clone(),
                _ => self.rules.layout(&self.code[&vs])?,
            },
            topology: 4,
            rtv_formats: vec![on.0],
            dsv_format: on.1,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![t],
            },
            depth_output: DepthOutput::Metal,
        };
        state::check(&desc)?;
        state::elements(&desc, &self.code[&vs])?;
        let n = self.list.len();
        self.list
            .entry(state::canonical(&PipelineDesc::Render(Box::new(desc))))
            .or_insert_with(|| format!("{name}/{n}"));
        Ok(())
    }

    /// One pixel shader of an effect, in every state its kind has.
    fn effect(&mut self, name: &str, own: Option<usize>, pixel: ShaderId) -> Result<()> {
        let kind = kind(name)?;
        let any = [1, 3, 4, 5].into_iter().flat_map(|op| {
            [1, 2, 5, 6, 7, 8, 9, 10].into_iter().flat_map(move |src| {
                [1, 2, 3, 4, 5, 6, 7, 8, 14, 15].map(move |dst| (src, dst, op))
            })
        });
        let functions: Vec<_> = (0..8)
            .map(|i| {
                (
                    self.rules.blend_src[i],
                    self.rules.blend_dst[i],
                    self.rules.blend_op[i],
                )
            })
            .chain(OWN.into_iter().filter(|_| kind.factors != Factors::Engine))
            .chain(any.filter(|_| kind.factors == Factors::Any))
            .collect();
        let vertices: BTreeSet<_> = own
            .into_iter()
            .chain(kind.vertices.iter().copied())
            .collect();
        let mut fits = 0;
        for v in vertices {
            if !list::feeds(&self.code[&self.rules.vertices[v]], &self.code[&pixel]) {
                continue;
            }
            fits += 1;
            for &on in kind.surfaces {
                // The small pictures and the screen are only filled with rectangles.
                if on != FRAME && !matches!(v, 0 | 24 | 33 | 35 | 36) {
                    continue;
                }
                for mask in [0, 7, 8, 15] {
                    self.add(name, v, pixel, target(None, mask), on)?;
                }
                for &mask in kind.masks {
                    for &f in &functions {
                        self.add(name, v, pixel, target(Some(f), mask), on)?;
                    }
                }
            }
        }
        // Not every surface shader can be a particle's too.
        if fits == 0 && name != PARTICLE {
            return Err(format!("{name}: no vertex shader for {pixel}").into());
        }
        Ok(())
    }
}

/// Everything recorded so far, by its canonical form, and its shaders.
fn recorded(dir: &Path, pack: &mut Pack) -> Result<BTreeMap<PipelineDesc, String>> {
    let mut all = BTreeMap::new();
    // In a fixed order: the last name for a pipeline stays.
    let mut dirs = fs::read_dir(dir)?
        .map(|e| Ok(e?.path()))
        .collect::<Result<Vec<_>>>()?;
    dirs.sort();
    for dir in dirs {
        let list: List = serde_json::from_slice(&fs::read(dir.join("draw.json"))?)?;
        for p in list.pipelines {
            all.insert(state::canonical(&p.desc), p.name);
        }
        let bytes = fs::read(dir.join("shaders.pack"))?;
        let mut r = Reader::new(&bytes);
        while r.end().is_err() {
            add(pack, r.bytes()?)?;
        }
    }
    Ok(all)
}

fn write(dir: &Path, source: &str, part: &[Named], pack: &Pack) -> Result<()> {
    fs::create_dir_all(dir)?;
    let mut used = BTreeSet::new();
    for p in part {
        match &p.desc {
            PipelineDesc::Render(r) => {
                used.insert(r.vs);
                used.extend(r.ps);
            }
            PipelineDesc::Compute(c) => {
                used.insert(c.cs);
            }
        }
    }
    let mut bytes = Writer::default();
    for id in used {
        bytes.bytes(pack.get(&id).ok_or_else(|| format!("no code for {id}"))?);
    }
    fs::write(dir.join("shaders.pack"), bytes.0)?;
    write_json(
        &dir.join("draw.json"),
        &List {
            schema: 1,
            source: source.into(),
            pipelines: part.to_vec(),
        },
    )
}

/// The archives to make: folder, what is in it, its pipelines. The recorded draws that no rule gives come first. Whoever
/// packs them expects a folder `recorded` and any number of `rules-NNN`, none of them empty.
fn parts<'a>(
    rest: &'a [Named],
    rules: &'a [Named],
    limit: usize,
) -> impl Iterator<Item = (String, &'static str, &'a [Named])> {
    let rest = rest.chunks(limit).map(|part| ("Recorded draws", part));
    let rules = rules.chunks(limit).map(|part| {
        let source = "Map tags, effect table, shader switches and the engine's states";
        (source, part)
    });
    rest.chain(rules).enumerate().map(|(i, (source, part))| {
        let folder = match i {
            0 => "recorded".into(),
            _ => format!("rules-{:03}", i - 1),
        };
        (folder, source, part)
    })
}

/// HALO1, BOOT (with the recorded draws/h1 and texts/h1), PROBES (the archive's `texts.bin`), WORK: writes WORK/recorded
/// and WORK/rules-NNN, of at most 6,000 pipelines each, and WORK/startup.texts, every text the engine compiles.
pub fn build(root: &Path, boot: &Path, probes: &Path, work: &Path) -> Result<()> {
    let mut texts = TextShaders::read(&fs::read(probes)?)?;
    let asked = asked::read(&boot.join("texts/h1"), &mut texts)?;
    println!(
        "{} compiled shader variants in the startup table",
        asked.len()
    );
    let rules = Rules::read(root)?;
    let mut classic = Pack::new();
    let mut ids = BTreeSet::new();
    let fx = fs::read(root.join("shaders/fx.bin"))?;
    let variants = generic::fx(&fx, &mut classic, &mut ids)?;
    for (name, n) in [("vsh.bin", 65), ("psh.bin", 8)] {
        let bytes = fs::read(root.join("shaders").join(name))?;
        let mut r = Reader::new(&bytes);
        for _ in 0..n {
            add(&mut classic, r.bytes()?)?;
        }
        r.end()?;
    }
    let mut maps = generic::Surfaces::new();
    generic::maps(&root.join("maps"), &variants, &mut maps)?;
    let mut live = Live {
        rules: &rules,
        code: classic
            .iter()
            .map(|(id, b)| Ok((*id, Dxbc::parse(b)?)))
            .collect::<Result<_>>()?,
        list: BTreeMap::new(),
    };
    for s in maps.values().flatten().copied().collect::<BTreeSet<_>>() {
        // Each tag asks for a stream that the kind has.
        for slot in [0, 4] {
            let v = usize::from(rules.generic_vs[slot][s.selector]);
            if v != usize::from(u16::MAX) && !kind(SURFACE)?.vertices.contains(&v) {
                return Err(format!("a surface with vertex shader {v}").into());
            }
        }
    }
    for id in variants.values().collect::<BTreeSet<_>>() {
        live.effect(SURFACE, None, *id)?;
        live.effect(PARTICLE, None, *id)?;
    }
    // The three without a name are those of `fx.bin` that the table does not have.
    let named: BTreeSet<_> = rules
        .effects
        .iter()
        .flat_map(|e| e.techniques.iter().flatten())
        .collect();
    let plain: BTreeSet<_> = ids
        .iter()
        .filter(|id| !named.contains(id))
        .chain(&rules.pixels)
        .copied()
        .collect();
    for id in &plain {
        if live.code[id].stage == Stage::Pixel {
            live.effect(PLAIN, None, *id)?;
            live.effect(WITH_ANY, None, *id)?;
        }
    }
    for e in &rules.effects {
        for &p in e.techniques.iter().flatten() {
            live.effect(&e.name, e.vertex, p)?;
        }
    }

    let mut pack = Pack::new();
    let families = families(root, &mut pack)?;
    println!("Anniversary, {} families:", families.len());
    for a in &asked {
        add(&mut pack, &a.code)?;
    }
    let scene = scene::build(&rules, &families, &asked, &pack)?;

    let seen = recorded(&boot.join("draws/h1"), &mut pack)?;
    let (mut follow, mut wrong, mut rest) = (0, vec![], vec![]);
    for (desc, name) in &seen {
        let ours = match desc {
            PipelineDesc::Render(r) => {
                classic.contains_key(&r.vs) && r.ps.is_none_or(|p| classic.contains_key(&p))
            }
            PipelineDesc::Compute(_) => false,
        };
        if live.list.contains_key(desc) || scene.list.contains_key(desc) {
            follow += 1;
        } else if ours || scene.answers_for(desc) {
            wrong.push(desc);
        } else {
            rest.push(Named {
                name: name.clone(),
                desc: desc.clone(),
            });
        }
    }
    println!(
        "{} shaders without a name, {} classic and {} Anniversary pipelines by rule; {follow} recorded draws follow, {} do not; {} others",
        plain.len(),
        live.list.len(),
        scene.list.len(),
        wrong.len(),
        rest.len()
    );
    if !wrong.is_empty() {
        for d in wrong {
            let PipelineDesc::Render(r) = d else { continue };
            if let Some(why) = scene.nearest(d, &families) {
                println!("{why}");
                continue;
            }
            println!(
                "vs {:?} ps {:?} on {:?} {}: {:?}",
                rules.vertices.iter().position(|v| *v == r.vs),
                r.ps.map(|p| rules
                    .effects
                    .iter()
                    .filter(|e| e.techniques.iter().flatten().any(|q| *q == p))
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>()),
                r.rtv_formats,
                r.dsv_format,
                r.blend.targets.first()
            );
        }
        return Err("no rule gives these recorded draws".into());
    }
    for (id, code) in &classic {
        pack.insert(*id, code.clone());
    }
    let mut all = live.list;
    all.extend(scene.list);
    let all: Vec<_> = all
        .into_iter()
        .map(|(desc, name)| Named { name, desc })
        .collect();
    for (folder, source, part) in parts(&rest, &all, LIMIT) {
        write(&work.join(folder), source, part, &pack)?;
    }
    fs::write(work.join("startup.texts"), texts.write())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alpha_takes_the_alpha_form() {
        let t = target(Some((9, 3, 1)), 15);
        assert_eq!((t.src_alpha, t.dst_alpha, t.op_alpha), (7, 5, 1));
        assert!(t.enable && !target(None, 7).enable);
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
            parts(&named(rest), &named(rules), 3)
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
            ]
        );
        // With a rule for every draw there is still a first folder.
        assert_eq!(
            folders(0, 4),
            [part("recorded", false, 3), part("rules-000", false, 1)]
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
}

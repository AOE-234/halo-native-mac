//! The Anniversary pipelines, by rule instead of by recording.
//!
//! The game ships the scripts that set up each shader family (`*_sdr_setup.sd`
//! in cache.pck), and its shader caches name every shader by the switches it
//! was compiled with. Together they say nearly everything:
//!   - pairs: a vertex and a pixel shader of a family go together exactly when
//!     they agree on the switches both stages know;
//!   - blending and write mask follow from the pixel shader's switches (`passes` holds them as copied from the scripts
//!     by hand; nothing reads the scripts to compare);
//!   - streams: a mesh's position, bones and the rest have a slot each, in a
//!     fixed order. The `glt` shaders name every kind of mesh there is; other
//!     shaders leave out what they do not read, but not its room.
//!
//! What the scripts leave to the engine, the targets, was read off the
//! recorded draws. Nothing with `_DEBUG` is in: the engine sets it with an
//! option that nobody can reach.
use super::*;
use cache::Family;
use left_out::LeftOut;
use std::cell::RefCell;

type Keys<'a> = BTreeSet<&'a str>;
/// Color formats, depth format, blending.
type Pass = (&'static [u32], u32, BlendTarget);

const FLOAT: u32 = 26;
const DEPTH: u32 = 20;
const SHADOW: u32 = 55;
/// Color with the picture's second target, and without.
const BOTH: &[u32] = &[FLOAT, 49];
const ONE: &[u32] = &[FLOAT];
const NORMALS: &[u32] = &[87];
const LAST: &[u32] = &[91];
const PARTICLES: &[u32] = &[10];
const PICTURE: &[u32] = &[28];
/// Four whole numbers.
const LAMPS: &[u32] = &[30];
/// Depth as a color, to be read later.
const DISTANCE: &[u32] = &[54];
const NONE: &[u32] = &[];

/// The engine's names for blend functions, as source and destination.
const OPAQUE: [u32; 2] = [2, 1];
const BLEND: [u32; 2] = [5, 6];
const ADD: [u32; 2] = [5, 2];
const ADD_NO_ALPHA: [u32; 2] = [2, 2];
const PREMULTIPLIED: [u32; 2] = [2, 6];
const MULTIPLY: [u32; 2] = [1, 3];
const SECOND_COLOR: [u32; 2] = [2, 16];
/// The picture's color, where it is written, the other way round.
const INVERT: [u32; 2] = [10, 1];
/// For alpha: leaves what is there, or makes it zero.
const KEEP: [u32; 2] = [1, 2];
const BLACK: [u32; 2] = [1, 1];

fn state(rgb: [u32; 2], alpha: [u32; 2], write_mask: u32) -> BlendTarget {
    by(1, rgb, alpha, write_mask)
}
/// `op`: 1 adds, 3 subtracts, 4 and 5 keep the darker and the lighter.
fn by(
    op: u32,
    [src, dst]: [u32; 2],
    [src_alpha, dst_alpha]: [u32; 2],
    write_mask: u32,
) -> BlendTarget {
    BlendTarget {
        enable: [src, dst] != OPAQUE || [src_alpha, dst_alpha] != OPAQUE,
        src,
        dst,
        op,
        src_alpha,
        dst_alpha,
        op_alpha: 1,
        write_mask,
    }
}

/// Families whose every draw has to follow from the rules.
const MESHES: [&str; 9] = [
    "glt",
    "sfx",
    "zfill",
    "tree",
    "distort",
    "hologram",
    "item_burnout",
    "item_highlight",
    "rain",
];
/// The same, but their streams are made in code, so one has to have been seen.
const OWN_STREAMS: [&str; 26] = [
    "grass",
    "decal",
    "water",
    "trail",
    "sparks",
    "particles",
    "fog",
    "flares",
    "caustics",
    "sm_mask",
    "visibility",
    "radial_blur",
    "hdr",
    "dof",
    "edge_aa",
    "scope_effects",
    "lightshafts",
    "ssao",
    "motion_blur",
    "base",
    "fill",
    "stencil_fill",
    "reflections",
    "distort_postproc",
    "sm_mask_blur",
    "ui",
];
/// Families in the cache that no rule is for, and why none is needed. Any other stops the build.
const NO_RULE: [(&str, &str); 1] = [(
    "skin",
    "two vertex shaders and not one pixel shader to go with them",
)];
/// Switches of the pixel shaders that change the picture but, by the scripts, not how it goes on the target: either
/// nothing in `renderstate` asks for them, or they belong to a step that is opaque like most. `*` stands for any end.
/// One that is neither here nor asked for in [`passes`] stops the build: that is how the splinters of glass, which
/// blend with a second color, were missed.
const NO_STATE: [(&str, &[&str]); 30] = [
    (
        "glt",
        &[
            "GLT_CHAMELEON",
            "GLT_EMISSIVE_*",
            "GLT_FINAL_COMBINER_CARPAINT",
            "GLT_FINAL_COMBINER_DEFAULT",
            "GLT_FINAL_COMBINER_EYES",
            "GLT_IS_DECAL",
            "GLT_LAYER*",
            // How its layers of paint mix, inside the shader.
            "GLT_LAYER0_BLEND_*",
            "GLT_LAYER1_BLEND_*",
            "GLT_LAYER2_BLEND_*",
            "GLT_LM_SOURCE_*",
            "GLT_MASK_MP",
            "GLT_NO_SSAO",
            "GLT_PARALLAX_BASIC",
            "GLT_REFLECTION*",
            "GLT_TANGENT*",
            "GLT_TRANSLUCENCY",
            "GLT_USE_*",
            "GLT_UVSET*",
        ],
    ),
    (
        "sfx",
        &[
            "COMMON_ALPHA_KILL",
            "SFX_ADD_BLOOM",
            // The other of its two ways to blend.
            "SFX_ALPHA_BLEND",
            "SFX_BLEND_FRAMES",
            "SFX_EDGE_FRESNEL",
            "SFX_GRADIENT_*",
            "SFX_SECOND_LAYER*",
            "SFX_SMOOTH_AKILL",
            "SFX_SOFT_*",
            "SFX_USE_DISTORT",
        ],
    ),
    ("zfill", &["ZFILL_*"]),
    ("tree", &["COMMON_ALPHA_KILL", "TREE_*"]),
    ("grass", &["COMMON_ALPHA_KILL", "GRASS_APPLY_SSAO"]),
    (
        "water",
        &[
            "WATER_AUTOGEN_PATCHES",
            "WATER_LM_SOURCE_*",
            "WATER_SIMULATE_*",
            "WATER_USE_CUBEMAP_REFLECTION",
        ],
    ),
    (
        "hologram",
        &[
            "COMMON_ALPHA_KILL",
            "HOLOGRAM_LAYER*",
            // Both its ways to blend are listed for each.
            "HOLOGRAM_LAYER1_BLEND_ADD",
            "HOLOGRAM_LAYER2_BLEND_ADD",
        ],
    ),
    ("item_burnout", &["BURNOUT_TYPE_BLEND", "LOCAL_ANIMATION"]),
    ("rain", &["RAIN_APPLY_LIGHTING"]),
    ("decal", &["PTE_DECAL_*"]),
    // All its ways to blend are listed for each.
    (
        "trail",
        &["TRAIL_*", "TRAIL_ALPHA_BLEND", "TRAIL_BLEND_ADD_NO_ALPHA"],
    ),
    (
        "sparks",
        &["COMMON_ALPHA_KILL", "SPARKS_ALPHA_BLEND", "SPARKS_SOFT_Z"],
    ),
    (
        "particles",
        &[
            "BLUR_PARTICLES_EDGES",
            "PASS_MERGE",
            "PASS_PARTICLE_DEFAULT",
            "PATICLES_*",
        ],
    ),
    (
        "fog",
        &[
            "FOG_PASS_APPLY",
            "FOG_PASS_SKY",
            "FOG_SKY_*",
            "FOG_USE_FOG_VOLUMES",
            "FOG_VOLUME_ATMOSPHERE_COLOR",
        ],
    ),
    ("flares", &["SOFT_FLARES"]),
    (
        "sm_mask",
        &[
            "SMMASK_LTYPE_*",
            "SMMASK_SHADOW_MASKING",
            "SMMASK_SMOOTH_SHADOW",
            "SMMASK_USE_PENUMBRA",
        ],
    ),
    ("visibility", &["DATA_TYPE_*", "PRECISION_FETCH_*", "USE_*"]),
    (
        "radial_blur",
        &[
            "RADIAL_BLUR_8_SAMPLES",
            "RADIAL_BLUR_16_SAMPLES",
            "RADIAL_BLUR_CONSTANT_LENGTH",
            "RADIAL_BLUR_TINT",
        ],
    ),
    ("hdr", &["HDR_*"]),
    // Merged both ways, blending and not.
    ("dof", &["DOF_*", "DOF_MERGE_BY_BLEND"]),
    ("edge_aa", &["EDGE_AA_*"]),
    (
        "lightshafts",
        &["DOUBLESIDED_SOFT_Z", "LIGHTSHAFTS_DONT_USE_FRAMEBUFFER"],
    ),
    ("ssao", &["SSAO_*"]),
    ("motion_blur", &["MOTION_BLUR_PASS_LOWRES_PREPARE"]),
    ("distort_postproc", &["DISTORTION_*"]),
    ("sm_mask_blur", &["SMMASKBLUR_*"]),
    (
        "ui",
        &[
            "ALPHA_MOD_*",
            "APPLY_CXFORM",
            "CONVERT_YUV_TO_RGB",
            "CONVERT_YUV_TO_RGB_NEW",
            "RENDER_BITMAPS",
            "SOURCE_*",
        ],
    ),
    (
        "fill",
        &[
            "DEPTH_DOWNSAMPLE",
            "DEPTH_DOWNSAMPLE_CONVERT_Z",
            "DEPTH_DOWNSAMPLE_MIN_DEPTH",
            "DEPTH_DOWNSAMPLE_NORMALS",
            "DEPTH_DOWNSAMPLE_USE_LOD",
            "FILL",
            "FILL_CONV_Z",
            "FILL_DOWNSAMPLE_MIN",
            "FILL_MAX_Z",
            "FILL_VIS_OCCLUDER",
            "FILL_W",
            "FILL_WITH_EXPLICIT_TEXCOORD",
            "FILL_Z",
            "GAMMA",
            "GAMMA_BICUBIC0",
            "RESTORE_HIGH_Z",
        ],
    ),
    (
        "reflections",
        &[
            "REFLECTIONS_DRAW_FRAMEBUFFER",
            "REFLECTIONS_GLUE_*",
            "REFLECTIONS_PASS_BILLBOARD",
            // Three steps that nothing in halo2.dll asks for.
            "REFLECTIONS_PASS_BLUR",
            "REFLECTIONS_PASS_CALC_BLUR_ANGLE",
            "REFLECTIONS_PASS_UPSCALE",
            "REFLECTIONS_PASS_CUBEMAP",
            "REFLECTIONS_PASS_FLARE",
            "REFLECTIONS_PASS_IMAGE",
            "REFLECTIONS_PASS_LOCAL_CUBEMAP",
        ],
    ),
    (
        "scope_effects",
        &[
            "SCOPE_HALO_DAMAGE_PREPARE",
            "SCOPE_REFLECTION_*",
            "SCOPE_REFL_DIST_PREPARE",
            "SCOPE_RGB_SEPARATION_MASK",
        ],
    ),
];

/// What a family's draw with these switches of its pixel shader can look like.
/// `still`: the mesh is part of the map.
fn passes(family: &str, on: &dyn Fn(&str) -> bool, still: bool) -> Vec<Pass> {
    let all = |surfaces: &[(&'static [u32], u32)], states: &[BlendTarget]| -> Vec<Pass> {
        surfaces
            .iter()
            .flat_map(|&(c, d)| states.iter().map(move |s| (c, d, s.clone())))
            .collect()
    };
    let scene = [(BOTH, DEPTH), (ONE, DEPTH)];
    // Whatever is drawn in a mirror has no second target.
    let mirror = on("GLT_MIRROR") || on("FOG_CAM_MIRROR");
    let surfaces: &[_] = if mirror { &scene[1..] } else { &scene };
    let opaque = |mask| state(OPAQUE, OPAQUE, mask);
    if on("COMMON_RENDERBLOCK_SM") {
        return all(&[(NONE, SHADOW)], &[opaque(0)]);
    }
    if on("COMMON_RENDERBLOCK_DEPTH") {
        return all(&[(NORMALS, DEPTH)], &[opaque(7)]);
    }
    let dudv = [(NORMALS, DEPTH), (ONE, DEPTH)];
    match family {
        "glt" => {
            if on("GLT_FINAL_COMBINER_GLASS") {
                all(&scene[1..], &[state(SECOND_COLOR, OPAQUE, 15)])
            } else if on("GLT_BLEND_ADD") {
                all(surfaces, &[state(ADD, OPAQUE, 15)])
            } else if on("GLT_ALPHA_BLEND") && on("COMMON_ALPHA_KILL") {
                all(surfaces, &[state(ADD_NO_ALPHA, OPAQUE, 15)])
            } else if on("GLT_ALPHA_BLEND") {
                let states = [BLEND, ADD_NO_ALPHA].map(|rgb| state(rgb, OPAQUE, 15));
                all(surfaces, &states)
            } else if still && !mirror {
                all(&scene[..1], &[opaque(15)])
            } else {
                all(surfaces, &[opaque(15)])
            }
        }
        "sfx" => {
            if on("COMMON_RENDERBLOCK_DUDV") {
                all(&dudv, &[state(BLEND, BLACK, 15)])
            } else if on("SFX_PARTICLE_BUF") {
                let surfaces = [&[(PARTICLES, DEPTH)], surfaces].concat();
                all(&surfaces, &[state(PREMULTIPLIED, PREMULTIPLIED, 15)])
            } else if on("SFX_BLEND_ADD_NO_ALPHA") {
                all(surfaces, &[state(ADD_NO_ALPHA, KEEP, 15)])
            } else {
                all(surfaces, &[state(BLEND, KEEP, 15)])
            }
        }
        "zfill" => all(&[(NORMALS, DEPTH), (NONE, DEPTH)], &[opaque(15)]),
        "tree" | "grass" => all(&scene, &[opaque(7)]),
        "water" => {
            let mut found = all(&scene, &[opaque(7)]);
            // The step for its caustics leaves out these five, and has no switch of its own.
            let color = [
                "FOAM",
                "GLOBAL_MASK",
                "TINT_MASK",
                "WAVES_MAX_DISTANCE",
                "WIND",
            ];
            if !color.map(|d| on(&format!("WATER_USE_{d}"))).contains(&true) {
                found.extend(all(&scene, &[state(ADD_NO_ALPHA, OPAQUE, 7)]));
            }
            found
        }
        "distort" => {
            let states = [
                state(BLEND, BLACK, 15),
                state(BLEND, OPAQUE, 15),
                state(OPAQUE, BLACK, 15),
                opaque(15),
            ];
            all(&dudv, &states)
        }
        "hologram" => {
            // The step before it, for depth alone, keeps the blending.
            let states = [0, 15].map(|mask| {
                [
                    state(BLEND, KEEP, mask),
                    state(ADD_NO_ALPHA, ADD_NO_ALPHA, mask),
                ]
            });
            let states = states.concat();
            all(&scene, &states)
        }
        "item_burnout" if on("BURNOUT_TYPE_ADD") => all(&scene, &[state(ADD_NO_ALPHA, ADD, 15)]),
        "item_burnout" => all(&scene, &[state(PREMULTIPLIED, KEEP, 15)]),
        "item_highlight" if on("USE_SOLID_MODE") => all(&scene, &[state(ADD_NO_ALPHA, OPAQUE, 15)]),
        "item_highlight" => all(&scene, &[opaque(15)]),
        "rain" if on("COMMON_RENDERBLOCK_DUDV") => all(&dudv, &[state(BLEND, BLACK, 15)]),
        "rain" => all(&scene, &[state(BLEND, BLACK, 15)]),
        "decal" => {
            let (rgb, alpha) = if on("DECAL_ALPHA_BLEND") {
                (BLEND, KEEP)
            } else if on("DECAL_BLEND_ADD") {
                (ADD, KEEP)
            } else if on("DECAL_BLEND_MULTIPLY") {
                (MULTIPLY, KEEP)
            } else {
                (OPAQUE, BLACK)
            };
            all(&scene[1..], &[state(rgb, alpha, 7)])
        }
        "trail" => {
            let mut found = all(
                &scene,
                &[
                    state(BLEND, KEEP, 15),
                    state(ADD_NO_ALPHA, KEEP, 15),
                    state(PREMULTIPLIED, PREMULTIPLIED, 15),
                ],
            );
            let buffer = state(PREMULTIPLIED, PREMULTIPLIED, 15);
            found.extend(all(&[(PARTICLES, DEPTH)], &[buffer]));
            found.extend(all(&dudv, &[state(BLEND, BLACK, 15)]));
            found
        }
        "sparks" if on("SPARKS_BLEND_ADD_NO_ALPHA") => {
            all(&scene, &[state(ADD_NO_ALPHA, ADD_NO_ALPHA, 15)])
        }
        "sparks" => all(&scene, &[state(BLEND, KEEP, 15), state(OPAQUE, KEEP, 15)]),
        "particles" => {
            if on("PASS_COMPRESS_FP16") || on("PASS_DETECT_EDGES") {
                all(&[(NORMALS, 0)], &[opaque(15)])
            } else if on("PASS_PARTICLE_DISTORTION") {
                all(&dudv, &[state(PREMULTIPLIED, BLACK, 15)])
            } else if on("PASS_PARTICLE_AKILL")
                || on("PASS_PARTICLE_GEOM") && !on("PASS_PARTICLE_GEOM_TRANSP")
            {
                all(&scene, &[opaque(7), opaque(15)])
            } else if on("PASS_PARTICLE_GEOM_TRANSP_GLASS") {
                // Splinters of glass: the shader gives a second color, which leaves room for one target only (15d332).
                let states = [7, 15].map(|mask| state(SECOND_COLOR, PREMULTIPLIED, mask));
                all(&[(PARTICLES, DEPTH), scene[1]], &states)
            } else {
                let states = [7, 15].map(|mask| state(PREMULTIPLIED, PREMULTIPLIED, mask));
                all(&[(PARTICLES, DEPTH), scene[0], scene[1]], &states)
            }
        }
        "fog" => {
            if on("FOG_PASS_H3_FOG") || on("FOG_PASS_PORTAL") {
                return all(&[(ONE, DEPTH), (ONE, 0)], &[state(SECOND_COLOR, OPAQUE, 7)]);
            }
            let blends = ["DISTANT_FOG", "VOLUME_MASK", "VOLUME_INSIDE_MASK"];
            let rgb = match blends.iter().any(|p| on(&format!("FOG_PASS_{p}"))) {
                true => BLEND,
                false => OPAQUE,
            };
            all(&[scene[0], scene[1], (ONE, 0)], &[state(rgb, OPAQUE, 7)])
        }
        "flares" => all(
            &[scene[0], scene[1], (LAST, 0)],
            &[state(ADD_NO_ALPHA, OPAQUE, 7)],
        ),
        "caustics" if on("CAUSTICS_SHOW_VOLUMES") => {
            let states = [OPAQUE, ADD_NO_ALPHA].map(|rgb| state(rgb, KEEP, 15));
            all(&scene, &states)
        }
        "caustics" => all(&scene, &[state(MULTIPLY, KEEP, 15)]),
        // One channel for each lamp (21c33f). Between two splits of its shadow the engine blends them, by itself: the
        // script does not say so (21c41e, only with `bBlendSplits`).
        "sm_mask" => {
            let lamps = [1, 2, 4, 8];
            let mut states = lamps.map(opaque).to_vec();
            if on("SMMASK_BLEND_SPLITS") {
                states.extend(lamps.map(|mask| state(BLEND, OPAQUE, mask)));
            }
            all(&[(NORMALS, DEPTH)], &states)
        }
        "visibility" => all(&[(&[41], 0)], &[opaque(15)]),
        "radial_blur" => {
            let rgb = match on("RADIAL_BLUR_BLEND") {
                true => BLEND,
                false => OPAQUE,
            };
            all(&[(ONE, 0), (LAST, 0)], &[state(rgb, OPAQUE, 7)])
        }
        "hdr" => {
            let rgb = match on("HDR_ADD_BLOOMS_BLEND") {
                true => ADD,
                false => OPAQUE,
            };
            let surfaces = [(PARTICLES, 0), (ONE, 0), (LAST, 0)];
            all(&surfaces, &[state(rgb, OPAQUE, 15)])
        }
        "dof" if on("DOF_PASS_MERGE") => all(
            &[(LAST, 0), (ONE, 0)],
            &[state(PREMULTIPLIED, KEEP, 15), opaque(15)],
        ),
        "dof" => all(&[(NORMALS, 0)], &[opaque(15)]),
        "lightshafts" => all(&[(ONE, 0), (LAST, 0)], &[opaque(7)]),
        "ssao" => all(&[(&[49], 0)], &[opaque(3)]),
        "motion_blur" => all(&[(NORMALS, 0), (ONE, 0), (LAST, 0)], &[opaque(15)]),
        "edge_aa" => all(&[(NORMALS, 0)], &[opaque(15)]),
        "scope_effects" => {
            let (rgb, alpha) = if on("SCOPE_HALO_DAMAGE_APPLY") {
                (PREMULTIPLIED, KEEP)
            } else if on("SCOPE_FILM_GRAIN") || on("SCOPE_DISTORT_BLUR") {
                (BLEND, KEEP)
            } else if on("SCOPE_DISTORT_MASK") {
                (BLEND, BLACK)
            } else if on("SCOPE_STRIPES") {
                (MULTIPLY, KEEP)
            } else if on("SCOPE_RGB_SEPARATION") {
                (ADD, KEEP)
            } else if on("SCOPE_SNIPER_SCREEN_EDGES")
                || on("SCOPE_SNIPER_SCREEN_COMPOSE")
                || on("SCOPE_CHROMATIC_ABERRATION")
            {
                (OPAQUE, KEEP)
            } else {
                (OPAQUE, OPAQUE)
            };
            all(&[(NORMALS, 0), (LAST, 0)], &[state(rgb, alpha, 15)])
        }
        // Seven places draw it, each with its switches as fixed numbers: 1d2377 (a color over the picture), 1d8db8 and
        // 1d8f2e (pictures in a corner), 23a6ac, 2e1715, 2e6fdf (letters) and 40e39f. 128f18 and 1290c5 say what the
        // numbers mean.
        "base" => {
            let never = [
                "COMMON_ALPHA_KILL",
                "BBL_ALPHA_ADD_VERTEX",
                "BBL_TEX_COLOR",
                "BASE_HSV_TEX",
                "BASE_SNORM_TEX",
                "BASE_RGBDIV_TEX",
            ];
            let never = never.map(on).contains(&true);
            let color = [on("BBL_RGB_MUL_VERTEX"), on("BBL_ALPHA_MUL_VERTEX")];
            let corner = [on("BASE_TEX_SWIZZLE"), on("BASE_UINT4_TEX")];
            let states: &[_] = match (never, color, corner) {
                (false, [false, false], [false, false]) => {
                    &[(BLEND, BLACK), (ADD, BLACK), (OPAQUE, BLACK), (ADD, ADD)]
                }
                (false, [false, false], [true, _]) => &[(OPAQUE, BLACK)],
                (false, [true, true], [false, false]) => &[(BLEND, ADD)],
                _ => &[],
            };
            // Which target each has is not known, so any that a picture is finished in.
            let surfaces = [
                (ONE, 0),
                (ONE, DEPTH),
                (PICTURE, 0),
                (NORMALS, 0),
                (LAST, 0),
            ];
            let states: Vec<_> = states.iter().map(|&(c, a)| state(c, a, 15)).collect();
            all(&surfaces, &states)
        }
        "fill" => {
            let (depth, color) = (on("WRITE_DEPTH"), on("WRITE_COLOR"));
            if on("FILL_LIGHTMASK") {
                // Whole numbers, one channel for each lamp.
                return all(&[(LAMPS, 0)], &[1, 2, 4, 8].map(opaque));
            }
            let rgb = match on("FILL_DIFF") {
                true => PREMULTIPLIED,
                false => OPAQUE,
            };
            let with = |mask| state(rgb, OPAQUE, mask);
            if on("WRITE_COLOR_1") {
                return all(&[(BOTH, 0), (BOTH, DEPTH)], &[with(15)]);
            }
            match (color, depth) {
                (false, _) => all(
                    &[
                        (NONE, DEPTH),
                        (NONE, SHADOW),
                        (NORMALS, DEPTH),
                        (BOTH, DEPTH),
                    ],
                    &[with(0)],
                ),
                (true, true) => all(
                    &[(NORMALS, DEPTH), (ONE, DEPTH), (BOTH, DEPTH)],
                    &[with(15)],
                ),
                (true, false) => {
                    let surfaces = [
                        (ONE, 0),
                        (PICTURE, 0),
                        (DISTANCE, 0),
                        (NORMALS, 0),
                        (PARTICLES, 0),
                        (LAST, 0),
                        (BOTH, DEPTH),
                    ];
                    let mut found = all(&surfaces, &[with(15)]);
                    // `disableWriteColorRGB` and `disableWriteColorA`.
                    found.extend(all(&[(ONE, 0), (BOTH, DEPTH)], &[0, 7, 8].map(with)));
                    // Recorded: a glow added to the picture.
                    found.extend(all(&[(ONE, 0)], &[state(ADD_NO_ALPHA, OPAQUE, 7)]));
                    found
                }
            }
        }
        "stencil_fill" => {
            let masks: &[u32] = if on("STENCIL_FILL_BUILD_DISSOLVE_ALL_BLOCKS") {
                &[0, 1, 2, 4, 8, 15]
            } else if ["128", "64", "32", "16"]
                .iter()
                .any(|n| on(&format!("STENCIL_FILL_BUILD_DISSOLVE_{n}")))
            {
                &[0]
            } else {
                &[0, 1, 2, 4, 8]
            };
            let states: Vec<_> = masks.iter().map(|&m| opaque(m)).collect();
            // The one that makes all sizes at once gives whole numbers, so its target holds those.
            let to = match on("STENCIL_FILL_BUILD_DISSOLVE_ALL_BLOCKS") {
                true => LAMPS,
                false => NORMALS,
            };
            all(&[(NONE, DEPTH), (to, DEPTH)], &states)
        }
        "reflections" => {
            if on("REFLECTIONS_PASS_REFLECTION_CUBEMAP") {
                // Prepared for the first channel too (1d7486), for a target with only one. Its target always has two.
                all(&[(&[49], DEPTH)], &[opaque(2)])
            } else if on("REFLECTIONS_PASS_REFLECTION") {
                let to: &[u32] = if on("REFLECTIONS_OUT_DEPTH") {
                    &[FLOAT, 61]
                } else {
                    ONE
                };
                all(&[(to, 0)], &[opaque(15)])
            } else if on("REFLECTIONS_PASS_BLUR_CUBEMAP") || on("REFLECTIONS_PASS_SPHERICAL_MAP") {
                // 23ccf9 and 23f7d9, for pictures of the surroundings. Their targets are not known.
                all(&[(ONE, 0), (PARTICLES, 0), (PICTURE, 0)], &[opaque(15)])
            } else {
                vec![]
            }
        }
        "distort_postproc" => all(&[(ONE, 0)], &[opaque(15)]),
        "sm_mask_blur" => all(&[(NORMALS, DEPTH), (NORMALS, 0)], &[opaque(15)]),
        // The engine's numbers for it are those of Halo CE (1290e0-129140 here, 202e69 in halo1.dll).
        "ui" => {
            let mut states = vec![
                state(PREMULTIPLIED, PREMULTIPLIED, 15),
                by(5, ADD, KEEP, 15),
                by(4, ADD, KEEP, 15),
                by(3, ADD, KEEP, 15),
            ];
            states.extend([OPAQUE, ADD, MULTIPLY, INVERT].map(|rgb| state(rgb, KEEP, 15)));
            // A mask is drawn without color, before the picture it is for.
            states.push(state(PREMULTIPLIED, PREMULTIPLIED, 0));
            states.push(state(OPAQUE, KEEP, 0));
            all(&[(PICTURE, 0)], &states)
        }
        _ => vec![],
    }
}

/// The switches of these pixel shaders that nobody has said anything about.
fn unnamed(family: &str, pixel: &[Shader]) -> Vec<String> {
    let asked = RefCell::new(BTreeSet::new());
    for s in pixel {
        for still in [false, true] {
            passes(
                family,
                &|d| {
                    asked.borrow_mut().insert(d.to_owned());
                    s.on.contains(d)
                },
                still,
            );
        }
    }
    let asked = asked.into_inner();
    let mut quiet = NO_STATE.iter().filter(|(f, _)| *f == family);
    let quiet = quiet.next().map_or(&[][..], |(_, names)| *names);
    let known = |d: &str| {
        // What a mesh has and what it is built for.
        d.starts_with('_')
            || asked.contains(d)
            || quiet.iter().any(|q| match q.strip_suffix('*') {
                // A star that does not speak of blending says nothing about a switch that does: one hid the shadow masks'.
                Some(start) => {
                    d.starts_with(start) && (start.contains("BLEND") || !d.contains("BLEND"))
                }
                None => d == *q,
            })
    };
    let all: BTreeSet<_> = pixel.iter().flat_map(|s| &s.on).collect();
    let all = all.into_iter().filter(|d| !known(d));
    all.map(|d| (*d).to_owned()).collect()
}

/// Two shaders that agree on the shared switches can still never meet: an
/// effect reads the mesh's normals only for its Fresnel edge.
///
/// And steps over the whole picture are drawn on the screen, or as corners somewhere in the world, never with a mesh.
fn meet(family: &str, vs: &Keys, ps: &Keys) -> bool {
    let space = |names: &[&str]| {
        names
            .iter()
            .any(|n| vs.contains(&*format!("COMMON_VP_{n}_SPACE")))
    };
    match family {
        "sfx" => {
            ps.contains("COMMON_RENDERBLOCK_DUDV")
                || vs.contains("_NORM_IN_VERT4")
                    == (ps.contains("SFX_SOFT_FRESNEL") || ps.contains("SFX_EDGE_FRESNEL"))
        }
        "base" | "fill" | "stencil_fill" => space(&["PROJ", "SCREEN", "WORLD"]),
        "ui" => space(&["PROJ", "SCREEN"]),
        _ => true,
    }
}

/// Draws with a vertex shader alone.
fn depth_only(family: &str) -> Vec<Pass> {
    let nothing = || state(OPAQUE, OPAQUE, 0);
    match family {
        "zfill" => vec![
            (NORMALS, DEPTH, nothing()),
            (NONE, DEPTH, nothing()),
            (NONE, SHADOW, nothing()),
        ],
        "water" => vec![(NORMALS, DEPTH, nothing())],
        "fill" => vec![(NORMALS, DEPTH, nothing()), (NONE, DEPTH, nothing())],
        "stencil_fill" => vec![
            (NORMALS, DEPTH, nothing()),
            (&[49], DEPTH, nothing()),
            (NONE, DEPTH, nothing()),
            (NONE, SHADOW, nothing()),
        ],
        _ => vec![],
    }
}

/// Tangents, colors, whether texture places are packed, and for each of those
/// whether it is four numbers instead of two.
type Load = (u32, u32, bool, Vec<bool>);

/// A kind of mesh: how many of each it has and how they are packed.
struct Mesh {
    packed_position: bool,
    weights: bool,
    bones: bool,
    packed_uv: bool,
    tangents: u32,
    colors: u32,
    /// Four numbers instead of two.
    uv: Vec<bool>,
}

impl Mesh {
    /// None if the switches name no whole mesh. Unpacked tangents and normals
    /// of their own are test shapes; no draw has ever had one.
    fn new(on: &Keys) -> Option<Self> {
        let count = |name: &str| {
            (0..6)
                .filter(|i| on.contains(&*format!("_{name}{i}")))
                .count()
        };
        // A light map in a texture has a tangent of its own, so there is one for
        // each texture place. The shaders count to four, the mesh does not.
        let fifth = on.contains("_TEX4") && on.contains("GLT_LM_SOURCE_TEX");
        let whole = on.contains("_COMPRESSED_TANG") && on.contains("_TANG0");
        (whole && !on.contains("_NORM")).then(|| Self {
            packed_position: on.contains("_COMPRESSED_VERT"),

            weights: on.contains("_WEIGHT4"),
            bones: on.contains("_INDEX"),
            packed_uv: on.contains("_COMPRESSED_TEX_0"),
            tangents: count("TANG") as u32 + u32::from(fifth),
            colors: count("COL") as u32,
            uv: (0..count("TEX"))
                .map(|i| on.contains(&*format!("_TEX{i}_4D")))
                .collect(),
        })
    }

    /// The mesh with this load that a shader with these switches is for.
    fn with(on: &Keys, (tangents, colors, packed_uv, uv): &Load) -> Option<Self> {
        let fits = !on.contains("_NORM")
            && (!on.contains("_TEX0") || *packed_uv == on.contains("_COMPRESSED_TEX_0"))
            && (!on.contains("_TANG0") || on.contains("_COMPRESSED_TANG"));
        fits.then(|| Self {
            packed_position: on.contains("_COMPRESSED_VERT"),
            weights: on.contains("_WEIGHT4"),
            bones: on.contains("_INDEX"),
            packed_uv: *packed_uv,
            tangents: *tangents,
            colors: *colors,
            uv: uv.clone(),
        })
    }

    fn streams(&self) -> Vec<InputElement> {
        let element = |semantic: &str, index, format, slot, offset| InputElement {
            semantic: semantic.into(),
            index,
            format,
            slot,
            offset,
            per_instance: false,
            step_rate: 0,
        };
        let position = if self.packed_position { 14 } else { 2 };
        let mut all = vec![element("POSITION", 0, position, 0, 0)];
        let mut slot = 1;
        if self.weights {
            all.push(element("BLENDWEIGHT", 0, 28, 0, 8));
            all.push(element("BLENDINDICES", 0, 30, 0, 12));
        } else if self.bones {
            all.push(element("BLENDINDICES", 0, 30, 1, 0));
            slot = 2;
        }
        let mut at = 0;
        for (name, count) in [("TANGENT", self.tangents), ("COLOR", self.colors)] {
            for i in 0..count {
                all.push(element(name, i, 28, slot, at));
                at += 4;
            }
        }
        for (i, &four) in (0..).zip(&self.uv) {
            let (format, bytes) = match (self.packed_uv, four) {
                (true, false) => (37, 4),
                (true, true) => (13, 8),
                (false, false) => (16, 8),
                (false, true) => (2, 16),
            };
            all.push(element("TEXCOORD", i, format, slot, at));
            at += bytes;
        }
        all
    }
}

/// What the shader reads of a stream, as the host makes it. None if something
/// is missing or is a whole number on one side only.
fn read_by(vs: &Dxbc, streams: &[InputElement]) -> Option<Vec<InputElement>> {
    let wanted: Vec<_> = vs.inputs.iter().filter(|p| p.system_value == 0).collect();
    let mut found = vec![];
    for e in streams {
        let kind = match e.format {
            3 | 7 | 12 | 17 | 30 | 36 | 42 => 1,
            4 | 8 | 14 | 18 | 32 | 38 | 43 => 2,
            _ => 3,
        };
        if let Some(p) = wanted
            .iter()
            .find(|p| p.index == e.index && p.semantic.eq_ignore_ascii_case(&e.semantic))
        {
            if p.component != kind {
                return None;
            }
            found.push(e.clone());
        }
    }
    (found.len() == wanted.len()).then_some(found)
}

struct Shader<'a> {
    id: ShaderId,
    on: Keys<'a>,
}

/// The vertex and pixel shaders of a family, without the debug ones.
fn shaders(family: &Family) -> Res<[Vec<Shader<'_>>; 2]> {
    let mut all = [vec![], vec![]];
    for (key, &id) in &family.choices {
        let bytes = (0..key.len())
            .step_by(2)
            .map(|i| {
                key.get(i..i + 2)
                    .and_then(|b| usize::from_str_radix(b, 16).ok())
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("bad permutation key")?;
        let (&stage, names) = bytes.split_first().ok_or("empty permutation key")?;
        let on = names
            .iter()
            .map(|n| Some(family.defines.get(n.checked_sub(1)?)?.as_str()))
            .collect::<Option<Keys>>()
            .ok_or("unknown switch")?;
        // 5 and 6 are hull and domain shaders (`lit.rs`).
        if let (1 | 2, false) = (stage, on.contains("_DEBUG")) {
            all[stage - 1].push(Shader { id, on });
        }
    }
    Ok(all)
}

/// A variant that the shader cache lacks and the engine compiles from its
/// source. `compile_texts.zsh` has made them ahead of play.
#[derive(Deserialize)]
struct Ask {
    entry: String,
    profile: String,
    macros: Vec<String>,
}

fn asked(texts: &Path) -> Res<Vec<(Ask, Vec<u8>)>> {
    let mut all = vec![];
    for dir in live::folders(texts)? {
        let ask = serde_json::from_slice(&read(&dir.join("ask.json"))?);
        all.push((
            ask.map_err(|e| e.to_string())?,
            read(&dir.join("code.dxbc"))?,
        ));
    }
    Ok(all)
}

fn short(name: &str) -> &str {
    let name = name.strip_prefix("common_").unwrap_or(name);
    name.strip_prefix("pc_sm50_").unwrap_or(name)
}

fn describe(
    vs: ShaderId,
    ps: Option<ShaderId>,
    layout: &[InputElement],
    pass: &Pass,
) -> PipelineDesc {
    live::render(vs, ps, layout, &pass.2, (pass.0, pass.1))
}

/// The interface is flat: small whole numbers or plain ones, up to two colors, and a place in its picture.
fn flat(on: &Keys) -> Vec<InputElement> {
    let mut all = vec![];
    let mut offset = 0;
    let mut add = |semantic: &str, index, format, bytes| {
        all.push(InputElement {
            semantic: semantic.into(),
            index,
            format,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        });
        offset += bytes;
    };
    match on.contains("_COMPRESSED_VERT") {
        true => add("POSITION", 0, 38, 4),
        false => add("POSITION", 0, 16, 8),
    }
    for i in (0..2).filter(|i| on.contains(&*format!("_COL{i}"))) {
        add("COLOR", i, 28, 4);
    }
    if on.contains("_TEX0") {
        add("TEXCOORD", 0, 16, 8);
    }
    all
}

/// The four corners of a step over the whole picture, 24 bytes each (23a6dc).
fn corners() -> Vec<InputElement> {
    [("POSITION", 6, 0), ("COLOR", 28, 12), ("TEXCOORD", 16, 16)]
        .map(|(semantic, format, offset)| InputElement {
            semantic: semantic.into(),
            index: 0,
            format,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        })
        .into()
}

/// The families without a rule have to be exactly those that somebody has looked at.
fn all_ruled<'a>(families: impl Iterator<Item = &'a str>) -> Res<()> {
    let without: BTreeSet<_> = families
        .filter(|f| !MESHES.contains(f) && !OWN_STREAMS.contains(f))
        .collect();
    let known: BTreeSet<_> = NO_RULE.iter().map(|(f, _)| *f).collect();
    if without != known {
        return Err(format!(
            "no rule for the Anniversary families {without:?}, known are {known:?}"
        ));
    }
    Ok(())
}

pub struct Rules {
    pub list: BTreeMap<PipelineDesc, String>,
    pub left_out: LeftOut,
    pub shaders: Blobs,
    /// Shaders by family, to know which draws the rules must give.
    families: BTreeMap<ShaderId, BTreeSet<String>>,
}

impl Rules {
    /// A recorded draw of a family with rules that they do not give means that
    /// a rule is wrong. Play would stop on the next one like it.
    fn covers(&self, desc: &PipelineDesc) -> Res<bool> {
        if self.list.contains_key(desc) {
            return Ok(true);
        }
        let PipelineDesc::Render(r) = desc else {
            return Ok(false);
        };
        // Recorded once: a clearing step with no colours and no streams bound, so all its corners are in one place. It leaves
        // nothing and follows from nothing; the recorded draw itself is packed.
        if r.input_layout.is_empty() && r.rtv_formats.is_empty() {
            return Ok(false);
        }
        let none = BTreeSet::new();
        let of = |id: &ShaderId| self.families.get(id).unwrap_or(&none);
        let mut names: BTreeSet<_> = of(&r.vs).iter().collect();
        if let Some(ps) = &r.ps {
            names.retain(|n| of(ps).contains(*n));
        }
        let ruled = |n: &str| MESHES.contains(&n) || OWN_STREAMS.contains(&n);
        if !names.is_empty() && names.iter().all(|n| ruled(n)) {
            return Err(format!(
                "no Anniversary rule gives this recorded draw of {names:?}: {desc:?}"
            ));
        }
        Ok(false)
    }
}

pub fn build(
    out: &Path,
    texts: &Path,
    families: &BTreeMap<String, Family>,
    seen: &BTreeMap<PipelineDesc, String>,
) -> Res<Rules> {
    all_ruled(families.keys().map(|n| short(n)))?;
    let mut rules = Rules {
        list: BTreeMap::new(),
        left_out: LeftOut::new(),
        shaders: Blobs::new(),
        families: BTreeMap::new(),
    };
    for (name, f) in families {
        for id in f.choices.values() {
            let names = rules.families.entry(*id).or_default();
            names.insert(short(name).to_owned());
        }
    }
    let pack = read(&out.join("shaders.pack"))?;
    let mut code = BTreeMap::new();
    let mut r = hn_shaders::bytes::Reader::new(&pack);
    while r.end().is_err() {
        let d = r.bytes()?;
        let id = ShaderId(d.get(4..20).ok_or("short DXBC")?.try_into().unwrap());
        code.insert(id, d);
    }

    let asked = asked(texts)?;
    for (ask, blob) in &asked {
        let id = Dxbc::parse(blob)?.id;
        code.insert(id, blob);
        let names = rules.families.entry(id).or_default();
        names.insert(ask.entry.clone());
    }

    // What meshes carry, whatever moves them.
    let mut loads = BTreeSet::new();
    let mut odd = 0;
    for (name, f) in families.iter().filter(|(n, _)| short(n) == "glt") {
        for s in &shaders(f).map_err(|e| format!("{name}: {e}"))?[0] {
            match Mesh::new(&s.on) {
                Some(m) => _ = loads.insert((m.tangents, m.colors, m.packed_uv, m.uv)),
                None => odd += 1,
            }
        }
    }
    println!(
        "{} different loads of a mesh; {odd} glt shaders for test shapes left out",
        loads.len()
    );
    let nothing = BTreeSet::new();
    // Effects are on simple ones, met with one or two tangents and up to one color.
    let simple: BTreeSet<_> = [(1, 0), (1, 1), (2, 0), (2, 1)]
        .into_iter()
        .map(|(tangents, colors)| (tangents, colors, true, vec![false]))
        .collect();

    for (name, f) in families {
        let family = short(name);
        let meshed = MESHES.contains(&family);
        let [mut vertex, mut pixel] = shaders(f)?;
        let keys = f.choices.len() - vertex.len() - pixel.len();
        let mut left_out = |kind: &str, n: usize| {
            *rules
                .left_out
                .entry(format!("{family}: {kind}"))
                .or_default() += n as u64;
        };
        if let Some((_, why)) = NO_RULE.iter().find(|(n, _)| *n == family) {
            println!("  {family}: no rule, {why}");
            left_out(
                "shaders of a family without a rule",
                vertex.len() + pixel.len(),
            );
            continue;
        }
        for (ask, blob) in asked.iter().filter(|(a, _)| a.entry == family) {
            let made = Shader {
                id: Dxbc::parse(blob)?.id,
                on: ask.macros.iter().map(String::as_str).collect(),
            };
            match ask.profile.as_str() {
                "vs_5_0" => vertex.push(made),
                "ps_5_0" => pixel.push(made),
                other => return Err(format!("{family}: {other}")),
            }
        }
        left_out("keys for debugging, or for hull and domain shaders", keys);
        let new = unnamed(family, &pixel);
        if !new.is_empty() {
            return Err(format!(
                "{family}: nobody has said what these switches do to a draw: {new:?}"
            ));
        }
        let known = |all: &[Shader<'_>]| -> BTreeSet<String> {
            all.iter()
                .flat_map(|s| s.on.iter().map(|d| (*d).to_owned()))
                .collect()
        };
        let both: BTreeSet<String> = known(&vertex)
            .intersection(&known(&pixel))
            .cloned()
            .collect();
        let shared = |s: &Shader| -> Vec<String> {
            let on = s.on.iter().filter(|d| both.contains(**d));
            on.map(|d| (*d).to_owned()).collect()
        };
        let templates: BTreeSet<_> = seen
            .keys()
            .filter_map(|d| match d {
                PipelineDesc::Render(r)
                    if rules
                        .families
                        .get(&r.vs)
                        .is_some_and(|n| n.contains(family)) =>
                {
                    Some(r.input_layout.clone())
                }
                _ => None,
            })
            .collect();
        let parse = |id: &ShaderId| -> Res<Dxbc> {
            Dxbc::parse(code.get(id).ok_or_else(|| format!("no code for {id}"))?)
        };

        let mut partners = BTreeMap::<Vec<String>, Vec<_>>::new();
        let before = rules.list.len();
        let mut unused = 0;
        for s in &vertex {
            let vs = parse(&s.id)?;
            let mut forms = BTreeSet::new();
            let engine = ["PROJ_SPACE", "SCREEN_SPACE", "USE_SHAPES", "USE_SKIN_QUAT"];
            let engine = engine
                .iter()
                .any(|d| s.on.contains(&*format!("COMMON_VP_{d}")));
            if meshed && engine {
                unused += 1;
                continue;
            }
            if family == "glt" {
                // It reads the whole mesh, so there is only the one it names.
                let mesh = Mesh::new(&s.on).map(|m| m.streams());
                forms.extend(mesh.and_then(|m| read_by(&vs, &m)));
            } else if meshed || family == "water" {
                let loads = match family {
                    "sfx" => &simple,
                    // They name the normals that every mesh has.
                    "zfill" | "item_burnout" | "hologram" if !s.on.contains("_NORM_IN_VERT4") => {
                        &nothing
                    }
                    _ => &loads,
                };
                let fitting = loads.iter().filter_map(|l| Mesh::with(&s.on, l));
                forms.extend(fitting.filter_map(|m| read_by(&vs, &m.streams())));
            }
            if family == "zfill" {
                // Shapes of the engine's own.
                forms.extend(templates.iter().filter_map(|t| {
                    let plain = t.iter().any(|e| e.semantic == "POSITION" && e.format == 6);
                    plain.then(|| read_by(&vs, t)).flatten()
                }));
            }
            if !meshed {
                forms.extend(templates.iter().filter_map(|t| read_by(&vs, t)));
            }
            match family {
                "ui" => forms.extend(read_by(&vs, &flat(&s.on))),
                "base" | "fill" => forms.extend(read_by(&vs, &corners())),
                _ => {}
            }
            if forms.is_empty() {
                unused += 1;
                continue;
            }
            for layout in &forms {
                for pass in depth_only(family) {
                    let n = rules.list.len();
                    let desc = describe(s.id, None, layout, &pass);
                    rules
                        .list
                        .entry(desc)
                        .or_insert_with(|| format!("anniversary/{family}/{n}"));
                }
            }
            let still = s.on.contains("COMMON_VP_WORLD_SPACE");
            partners
                .entry(shared(s))
                .or_default()
                .push((vs, forms, still, &s.on));
        }
        // By shader, not by its names: several name the same one.
        let mut drawn = BTreeMap::<ShaderId, bool>::new();
        for s in &pixel {
            let drawn = drawn.entry(s.id).or_default();
            let Some(vertex) = partners.get(&shared(s)) else {
                continue;
            };
            let ps = parse(&s.id)?;
            for still in [false, true] {
                let passes = passes(family, &|d| s.on.contains(d), still);
                for (vs, forms, ..) in vertex
                    .iter()
                    .filter(|v| v.2 == still && meet(family, v.3, &s.on))
                {
                    if !ps.reads_unwritten(vs).is_empty() {
                        return Err(format!("{family}: {} does not fit {}", ps.id, vs.id));
                    }
                    for (layout, pass) in forms
                        .iter()
                        .flat_map(|f| passes.iter().map(move |p| (f, p)))
                    {
                        let n = rules.list.len();
                        let desc = describe(vs.id, Some(ps.id), layout, pass);
                        rules
                            .list
                            .entry(desc)
                            .or_insert_with(|| format!("anniversary/{family}/{n}"));
                        *drawn = true;
                    }
                }
            }
        }
        let without = drawn.values().filter(|yes| !**yes).count();
        left_out("vertex keys that fit no stream", unused);
        left_out("pixel shaders in no pipeline", without);
        println!(
            "  {family}: {} pipelines; {unused} of {} vertex keys fit no stream, {without} of {} pixel shaders are in no \
             pipeline",
            rules.list.len() - before,
            vertex.len(),
            drawn.len()
        );
    }
    for desc in rules.list.keys() {
        let PipelineDesc::Render(r) = desc else {
            return Err("render required".into());
        };
        hn_shaders::state::check(r)?;
        for id in [Some(r.vs), r.ps].into_iter().flatten() {
            if !rules.shaders.contains_key(&id) {
                add(&mut rules.shaders, code[&id])?;
            }
        }
    }
    let mut given = 0;
    let mut total = 0;
    let mut wrong = vec![];
    for desc in seen.keys() {
        let PipelineDesc::Render(r) = desc else {
            continue;
        };
        if rules.families.contains_key(&r.vs) {
            total += 1;
            match rules.covers(desc) {
                Ok(yes) => given += usize::from(yes),
                Err(e) => wrong.push(e),
            }
        }
    }
    println!("{given} of {total} recorded Anniversary draws follow from the rules");
    if !wrong.is_empty() {
        return Err(format!("{} wrong\n{}", wrong.len(), wrong.join("\n")));
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESH: [&str; 7] = [
        "_VERT",
        "_COMPRESSED_VERT",
        "_NORM_IN_VERT4",
        "_TANG0",
        "_COMPRESSED_TANG",
        "_TEX0",
        "_COMPRESSED_TEX_0",
    ];

    fn places(m: &Mesh) -> Vec<(String, u32, u32, u32)> {
        let streams = m.streams().into_iter();
        streams
            .map(|e| {
                (
                    format!("{}{}", e.semantic, e.index),
                    e.format,
                    e.slot,
                    e.offset,
                )
            })
            .collect()
    }

    fn mesh(more: &[&'static str]) -> Mesh {
        Mesh::new(&MESH.iter().chain(more).copied().collect()).unwrap()
    }

    #[test]
    fn meshes_keep_the_engines_order() {
        let all = places(&mesh(&["_INDEX", "_TANG1", "_COL0", "_TEX1"]));
        let all: Vec<_> = all
            .iter()
            .map(|(n, f, s, o)| (n.as_str(), *f, *s, *o))
            .collect();
        assert_eq!(
            all,
            [
                ("POSITION0", 14, 0, 0),
                ("BLENDINDICES0", 30, 1, 0),
                ("TANGENT0", 28, 2, 0),
                ("TANGENT1", 28, 2, 4),
                ("COLOR0", 28, 2, 8),
                ("TEXCOORD0", 37, 2, 12),
                ("TEXCOORD1", 37, 2, 16),
            ]
        );
        // With weights the bones are beside the position.
        let skin = places(&mesh(&["_INDEX", "_WEIGHT4"]));
        assert_eq!(skin[2], ("BLENDINDICES0".into(), 30, 0, 12));
        assert_eq!(skin[3].2, 1);
    }

    #[test]
    fn a_fifth_tangent_comes_with_a_light_map_in_a_texture() {
        let more = [
            "_TANG1", "_TANG2", "_TANG3", "_COL0", "_TEX1", "_TEX2", "_TEX3", "_TEX4",
        ];
        let ends = |light| {
            let all = places(&mesh(&[&more[..], &[light]].concat()));
            let color = all.iter().find(|e| e.0 == "COLOR0").unwrap().3;
            (color, all.last().unwrap().3)
        };
        // As recorded on Outskirts and Regret.
        assert_eq!(ends("GLT_LM_SOURCE_TEX"), (20, 40));
        assert_eq!(ends("GLT_LM_SOURCE_VERTEX"), (16, 36));
    }

    #[test]
    fn test_shapes_are_no_meshes() {
        assert!(Mesh::new(&["_VERT", "_TANG0", "_TEX0"].into()).is_none());
        let normals = MESH.iter().chain(&["_NORM"]).copied().collect();
        assert!(Mesh::new(&normals).is_none());
    }

    #[test]
    fn unread_streams_leave_their_room() {
        let input = |semantic: &str, component| hn_shaders::dxbc::Param {
            semantic: semantic.into(),
            index: 0,
            system_value: 0,
            component,
            register: 0,
            mask: 15,
            used: 15,
        };
        let mut vs = Dxbc {
            id: ShaderId([0; 16]),
            stage: Stage::Vertex,
            version: 0,
            inputs: vec![input("POSITION", 2), input("TEXCOORD", 3)],
            outputs: vec![],
            chunks: vec![],
        };
        let streams = mesh(&["_TANG1", "_COL0"]).streams();
        let read = read_by(&vs, &streams).unwrap();
        assert_eq!((read.len(), read[1].slot, read[1].offset), (2, 1, 12));
        // A shader for unpacked places, and one that wants what is not there.
        vs.inputs[0].component = 3;
        assert!(read_by(&vs, &streams).is_none());
        vs.inputs[0] = input("COLOR1", 3);
        assert!(read_by(&vs, &streams).is_none());
    }

    fn with(family: &str, on: &[&str], still: bool) -> Vec<Pass> {
        passes(family, &|d| on.contains(&d), still)
    }

    #[test]
    fn materials_blend_as_their_script_says() {
        // Part of the map: always with the second target. Moving: both ways.
        assert_eq!(
            with("glt", &[], true),
            [(BOTH, DEPTH, state(OPAQUE, OPAQUE, 15))]
        );
        assert_eq!(with("glt", &[], false).len(), 2);
        let mirror = with("glt", &["GLT_MIRROR"], true);
        assert_eq!(mirror, [(ONE, DEPTH, state(OPAQUE, OPAQUE, 15))]);
        let glass = with(
            "glt",
            &["GLT_ALPHA_BLEND", "GLT_FINAL_COMBINER_GLASS"],
            true,
        );
        assert_eq!(glass, [(ONE, DEPTH, state(SECOND_COLOR, OPAQUE, 15))]);
        let add = with("glt", &["GLT_ALPHA_BLEND", "GLT_BLEND_ADD"], true);
        assert!(add.iter().all(|p| (p.2.src, p.2.dst) == (5, 2)));
        let smoke = with(
            "sfx",
            &["SFX_PARTICLE_BUF", "SFX_BLEND_ADD_NO_ALPHA"],
            false,
        );
        assert!(smoke.iter().any(|p| p.0 == PARTICLES));
        assert!(smoke.iter().all(|p| (p.2.dst, p.2.dst_alpha) == (6, 6)));
        assert!(with("xyz", &[], false).is_empty());
    }

    #[test]
    fn two_colors_never_blend_into_two_targets() {
        for family in MESHES.iter().chain(&OWN_STREAMS) {
            for on in [
                "GLT_FINAL_COMBINER_GLASS",
                "FOG_PASS_H3_FOG",
                "PASS_PARTICLE_GEOM_TRANSP_GLASS",
                "none",
            ] {
                for (targets, _, s) in with(family, &[on], false) {
                    assert!(s.dst != 16 || targets.len() == 1);
                }
            }
        }
    }

    /// particles_sdr_setup.sd: `blend_mul_src1` if `glassCombiner` is set, after the ordinary rule.
    #[test]
    fn splinters_of_glass_blend_with_their_second_color() {
        let on = [
            "PASS_PARTICLE_GEOM_TRANSP",
            "PASS_PARTICLE_GEOM_TRANSP_GLASS",
        ];
        let glass = with("particles", &on, false);
        assert!(!glass.is_empty());
        for (targets, depth, s) in glass {
            assert_eq!((targets.len(), depth), (1, 20));
            assert_eq!((s.src, s.dst, s.src_alpha, s.dst_alpha), (2, 16, 2, 6));
        }
    }

    /// Mission 31 stopped on it, 0.12 seconds into play, on the highest quality: the first lamp's shadow between two
    /// splits. The engine sets the blending by itself (21c41e in halo2.dll), so the script is silent.
    #[test]
    fn shadow_masks_blend_between_two_splits() {
        let states = |on: &[&'static str]| -> Vec<_> {
            let all = with("sm_mask", on, false).into_iter();
            all.map(|(targets, depth, s)| {
                assert_eq!((targets, depth), (NORMALS, DEPTH));
                s
            })
            .collect()
        };
        let blended = states(&["SMMASK_LTYPE_DIR", "SMMASK_BLEND_SPLITS"]);
        for mask in [1, 2, 4, 8] {
            let plain = state(OPAQUE, OPAQUE, mask);
            assert!(blended.contains(&state(BLEND, OPAQUE, mask)) && blended.contains(&plain));
            assert!(states(&["SMMASK_LTYPE_DIR"]).contains(&plain));
        }
        assert_eq!(states(&["SMMASK_LTYPE_DIR"]).len(), 4);
    }

    /// scope_effects_sdr_setup.sd, `blend_rgb` and `blend_a`.
    #[test]
    fn a_scope_blends_as_its_script_says() {
        for (step, rgb, alpha) in [
            ("FILM_GRAIN", BLEND, KEEP),
            ("DISTORT_MASK", BLEND, BLACK),
            ("DISTORT_BLUR", BLEND, KEEP),
            ("STRIPES", MULTIPLY, KEEP),
            ("RGB_SEPARATION", ADD, KEEP),
            ("HALO_DAMAGE_APPLY", PREMULTIPLIED, KEEP),
            ("HALO_DAMAGE_PREPARE", OPAQUE, OPAQUE),
            ("REFLECTION_COPY", OPAQUE, OPAQUE),
            ("SNIPER_SCREEN_EDGES", OPAQUE, KEEP),
            ("SNIPER_SCREEN_COMPOSE", OPAQUE, KEEP),
            ("CHROMATIC_ABERRATION", OPAQUE, KEEP),
        ] {
            for (.., s) in with("scope_effects", &[format!("SCOPE_{step}").as_str()], false) {
                assert_eq!(s, state(rgb, alpha, 15), "{step}");
            }
        }
    }

    #[test]
    fn a_family_without_a_rule_stops_the_build() {
        let all = || MESHES.into_iter().chain(OWN_STREAMS).chain(["skin"]);
        assert_eq!(all_ruled(all()), Ok(()));
        assert!(all_ruled(all().chain(["xyz"])).is_err());
        // And one that is gone: then this list is of another game.
        assert!(all_ruled(all().filter(|f| *f != "skin")).is_err());
        for (family, _) in NO_STATE {
            assert!(MESHES.contains(&family) || OWN_STREAMS.contains(&family));
        }
    }

    #[test]
    fn a_switch_that_nobody_named_stops_the_build() {
        let shader = |on: &[&'static str]| Shader {
            id: ShaderId([0; 16]),
            on: on.iter().copied().collect(),
        };
        let known = [
            "PASS_PARTICLE_GEOM_TRANSP",
            "PASS_PARTICLE_GEOM_TRANSP_GLASS",
            "PASS_MERGE",
            "PATICLES_PIXELLIGHTING",
            "_API_DX11",
        ];
        let other = ["PASS_PARTICLE_GEOM"];
        assert!(unnamed("particles", &[shader(&known), shader(&other)]).is_empty());
        // Asked for in a branch that only another shader gets to.
        let two = [
            shader(&["PASS_PARTICLE_AKILL"]),
            shader(&["PASS_PARTICLE_GEOM_NEW"]),
        ];
        assert_eq!(unnamed("particles", &two), ["PASS_PARTICLE_GEOM_NEW"]);
        assert_eq!(unnamed("item_highlight", &[shader(&["NEW"])]), ["NEW"]);
        // A star speaks for no switch about blending.
        let star = [shader(&["TREE_NEW", "TREE_NEW_BLEND"])];
        assert_eq!(unnamed("tree", &star), ["TREE_NEW_BLEND"]);
    }

    /// Metal makes no pipeline of a shader that gives whole numbers and a target that cannot hold them.
    #[test]
    fn whole_numbers_go_where_whole_numbers_are() {
        let targets = |on: &[&'static str]| -> BTreeSet<_> {
            let all = with("stencil_fill", on, false).into_iter();
            all.flat_map(|p| p.0.iter().copied()).collect()
        };
        assert_eq!(
            targets(&["STENCIL_FILL_BUILD_DISSOLVE_ALL_BLOCKS"]),
            [30].into()
        );
        assert_eq!(targets(&["STENCIL_FILL_BUILD_DISSOLVE_64"]), [87].into());
    }

    #[test]
    fn a_picture_of_the_interface_blends_in_eight_ways() {
        let all = with("ui", &["RENDER_BITMAPS", "SOURCE_TEXTURE"], false);
        assert!(all.iter().all(|p| p.0 == PICTURE && p.1 == 0));
        let color: BTreeSet<_> = all
            .iter()
            .filter(|p| p.2.write_mask == 15)
            .map(|p| (p.2.src, p.2.dst, p.2.op))
            .collect();
        assert_eq!(color.len(), 8);
        // Lighten, darken, subtract, invert.
        for one in [(5, 2, 5), (5, 2, 4), (5, 2, 3), (10, 1, 1)] {
            assert!(color.contains(&one));
        }
        assert!(all.iter().any(|p| p.2.write_mask == 0));
        let places = |on: &[&'static str]| -> Vec<_> {
            let on = on.iter().copied().collect();
            let all = flat(&on).into_iter();
            all.map(|e| (e.format, e.offset)).collect()
        };
        // As recorded, a film.
        assert_eq!(places(&["_VERT", "_VERT_2D", "_TEX0"]), [(16, 0), (16, 8)]);
        let shape = ["_VERT", "_VERT_2D", "_COMPRESSED_VERT", "_COL0", "_COL1"];
        assert_eq!(places(&shape), [(38, 0), (28, 4), (28, 8)]);
    }

    #[test]
    fn only_the_forms_of_base_that_the_engine_asks_for() {
        let first = |on: &[&str]| -> BTreeSet<_> {
            let all = with("base", on, false).into_iter();
            all.map(|(.., s)| (s.src, s.dst, s.src_alpha, s.dst_alpha))
                .collect()
        };
        assert_eq!(first(&[]).len(), 4);
        assert_eq!(
            first(&["BASE_TEX_SWIZZLE", "BASE_UINT4_TEX"]),
            [(2, 1, 1, 1)].into()
        );
        let letters = ["BBL_RGB_MUL_VERTEX", "BBL_ALPHA_MUL_VERTEX"];
        assert_eq!(first(&letters), [(5, 6, 5, 2)].into());
        assert!(first(&["BASE_HSV_TEX"]).is_empty() && first(&letters[..1]).is_empty());
    }

    #[test]
    fn whole_numbers_go_only_where_whole_numbers_are() {
        for on in [
            &["FILL_LIGHTMASK", "WRITE_COLOR"][..],
            &["WRITE_COLOR"],
            &["FILL_DIFF"],
            &[],
        ] {
            for (targets, depth, s) in with("fill", on, false) {
                assert_eq!(targets.contains(&30), on.contains(&"FILL_LIGHTMASK"));
                assert!(!targets.is_empty() || depth != 0);
                assert!(s.write_mask == 0 || on.contains(&"WRITE_COLOR"));
            }
        }
        let depth = with("fill", &["WRITE_COLOR", "WRITE_DEPTH"], false);
        assert!(depth.iter().all(|p| p.1 != 0));
    }

    #[test]
    fn steps_over_the_picture_are_drawn_with_no_mesh() {
        let (none, skin) = (Keys::new(), Keys::from(["COMMON_VP_USE_SKIN"]));
        let world = Keys::from(["COMMON_VP_WORLD_SPACE"]);
        for family in ["base", "fill", "stencil_fill"] {
            assert!(meet(family, &world, &none) && !meet(family, &skin, &none));
        }
        assert!(!meet("ui", &world, &none));
    }

    #[test]
    fn effects_read_normals_only_for_the_edge() {
        let (plain, normals) = (Keys::new(), Keys::from(["_NORM_IN_VERT4"]));
        let edge = Keys::from(["SFX_EDGE_FRESNEL"]);
        assert!(meet("sfx", &plain, &plain) && meet("sfx", &normals, &edge));
        assert!(!meet("sfx", &normals, &plain) && !meet("sfx", &plain, &edge));
        assert!(meet("glt", &normals, &plain));
    }

    #[test]
    fn debug_shaders_are_left_out() {
        let id = |n| ShaderId([n; 16]);
        let family = Family {
            defines: vec!["_VERT".into(), "_DEBUG".into()],
            choices: [("0101", 1), ("0201", 2), ("020102", 3), ("05", 5)]
                .map(|(k, n)| (k.to_owned(), id(n)))
                .into(),
        };
        let [vertex, pixel] = shaders(&family).unwrap();
        assert_eq!((vertex.len(), pixel.len(), pixel[0].id), (1, 1, id(2)));
    }

    #[test]
    fn a_draw_against_the_rules_stops_the_build() {
        let (vs, ps) = (ShaderId([1; 16]), ShaderId([2; 16]));
        let rules = |family: &str| Rules {
            list: BTreeMap::new(),
            left_out: LeftOut::new(),
            shaders: Blobs::new(),
            families: [vs, ps].map(|s| (s, [family.to_owned()].into())).into(),
        };
        let pass = (ONE, DEPTH, state(ADD, OPAQUE, 15));
        let draw = describe(vs, Some(ps), &[], &pass);
        assert!(rules("glt").covers(&draw).is_err());
        assert!(rules("fill").covers(&draw).is_err());
        assert_eq!(rules("skin").covers(&draw), Ok(false));
        let mut good = rules("glt");
        good.list.insert(draw.clone(), String::new());
        assert_eq!(good.covers(&draw), Ok(true));
    }
}

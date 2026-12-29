//! Makes ODST's readers from Halo 3's (`hn-pipelines`, not changed): the same rules, with the records that ODST lays out
//! differently. Each difference was found in ODST's own map files. A place that is not there exactly once stops the
//! build, so a change to Halo 3's source cannot silently lose one.
use std::{env, fs, path::Path};

const SOURCE: &str = "../hn-pipelines/src";

/// (Halo 3, ODST)
const TAGS: [(&str, &str); 4] = [
    // The coverage report reads single shaders too.
    ("    fn shader(&mut self", "    pub fn shader(&mut self"),
    // A shared shader is chosen by a record of 16 bytes with one index, not 20 bytes with two variants.
    (
        "self.element(entries, entry, 20)?",
        "self.element(entries, entry, 16)?",
    ),
    (
        "self.map.i32(at + 12 + 4 * m.variant)?",
        "self.map.i32(at + 12)?",
    ),
    (
        "self.element(shared, entry, 20)?",
        "self.element(shared, entry, 16)?",
    ),
];

/// (Halo 3, ODST). Read from ODST's own tables: blend modes at 2a515c, vertex layouts beside them. The other 13 blend
/// modes and the other 197 of 199 layouts are the same.
const TABLES: [(&str, &str); 3] = [
    ("    0x3c98_44c5,\n];", "    0x3cbd_c5ee,\n];"),
    // Decorator.
    (
        "i(\"TEXCOORD\", 2, 28, 1, 8)",
        "i(\"TEXCOORD\", 2, 31, 1, 8)",
    ),
    // Tiny position.
    (
        "&[v(\"POSITION\", 0, 13, 0, 0)]",
        "&[v(\"POSITION\", 0, 11, 0, 0)]",
    ),
];

/// (Halo 3, ODST)
const RULES: [(&str, &str); 30] = [
    // Level meshes and their materials sit 12 bytes earlier in `sbsp`.
    ("tag.at + 0xd0", "tag.at + 0xc4"),
    ("tag.at + 0x2f4", "tag.at + 0x2e8"),
    // Contrails, light volumes and beams have shorter records.
    ("0x26c, 0x130", "0x258, 0x130"),
    ("0x17c, 4,", "0x168, 4,"),
    ("0x208, 4,", "0x1f4, 4,"),
    // `rasg` lists 107 engine shaders, not 102. The rules keep Halo 3's numbers; `place` (odst.rs) finds
    // each one in ODST's list, matched by tag name.
    (
        "count != ENGINE_SHADERS",
        "count != crate::odst::ENGINE_SHADERS",
    ),
    (
        "for index in 0..count {",
        "for index in crate::odst::numbers() {",
    ),
    (
        "if index >= shaders.count {",
        "let Some(index) = crate::odst::place(index) else {\n            return Ok(None);\n        };\n        if index >= shaders.count {",
    ),
    // The second lit target (surface 13) has 10 bits a colour; Halo 3's has 8 (2a260c).
    (
        "const LIT: &[u32] = &[RGBA8_SRGB, RGBA8_SRGB];",
        "const LIT: &[u32] = &[RGBA8_SRGB, R10G10B10A2];",
    ),
    // Particles always draw at full size. Blend mode 13 is something else here (2ae13c).
    (
        "if kind == b\"prt3\" {",
        "if kind == b\"prt3\" && crate::odst::HALF_SIZE_PARTICLES {",
    ),
    // Bit 5 of a particle's flags chooses entry 2 (2bed20).
    (
        "let entries = &[entry::DEFAULT];\n                        self",
        "let entries = &[if kind == b\"prt3\" && map.u32(at)? & 0x20 != 0 { 2 } else { entry::DEFAULT }];\n                        self",
    ),
    (
        "for targets in [SCREEN, LIT] {\n                let half = &[5];",
        "for targets in [SCREEN, LIT].into_iter().filter(|_| crate::odst::HALF_SIZE_PARTICLES) {\n                let half = &[5];",
    ),
    // A decal that writes alpha turns the separate alpha blend on, and the next ones of the same pass keep it although
    // they do not write alpha (1f62be to 1f6312). The first target's write mask can be left over too. Both seen in h100.
    // Halo 3's own code keeps the blend the same way (1c2499), but not the mask: it sets the first mask at every decal.
    (
        "if writes_alpha && !separate {\n                        continue;\n                    }\n                    self.material(tag.kind, m, mesh, entries, m.blend, separate, &pass)?;",
        "for colour in [7, 15] {\n                        let mut left = pass;\n                        left.masks[0] = colour;\n                        self.material(tag.kind, m, mesh, entries, m.blend, separate, &left)?;\n                    }",
    ),
    ("let colour = if writes_alpha { 15 } else { 7 };", ""),
    (
        "let (writes_alpha, two_step) = (flags & 1 != 0, flags & 2 != 0);",
        "let two_step = flags & 2 != 0;",
    ),
    ("masks: [colour, if two_step", "masks: [15, if two_step"),
    // No ODST map has a texture camera. Its two lit targets have the formats of the albedo ones, so the rule for one could
    // not tell them apart: a map that has one stops the list.
    (
        "b.list.texture_camera = map.mentions(\"texture_camera\");",
        "if map.mentions(\"texture_camera\") {\n        return Err(\"a texture camera, which has no rule for ODST\".into());\n    }",
    ),
    (
        "(_, LIT | SCREEN) => Some(&[RGBA8]),",
        "(_, SCREEN) => Some(&[RGBA8]),",
    ),
    (
        "        assert_eq!(see(Rule::Particle, LIT), Some(&[RGBA8][..]));\n",
        "",
    ),
    // The passes and shaders that Halo 3 does not have: `src/odst_rules.rs`.
    ("    b.compute()?;", "    b.compute()?;\n    b.odst()?;"),
    (
        "        let lights = [entry::DYNAMIC_LIGHT,",
        "        self.fading(kind, m, mesh, stencils)?;\n        let lights = [entry::DYNAMIC_LIGHT,",
    ),
    (
        "    Compute,\n}",
        "    Compute,\n    Fading,\n    HudCamera,\n    ScreenEffect,\n}",
    ),
    (
        "    pub const ALL: [(Self, &str); 28] = [",
        "    pub const ALL: [(Self, &str); 31] = [\n        ODST_RULES[0], ODST_RULES[1], ODST_RULES[2],",
    ),
    (
        "fn own_rules(index: usize, entry: u8) -> Vec<Screen> {",
        "fn own_rules(index: usize, entry: u8) -> Vec<Screen> {\n    if let Some(own) = odst_engine_rules(index, entry) {\n        return own;\n    }",
    ),
    ("struct Screen {", "#[derive(Clone, Copy)]\nstruct Screen {"),
    // Full-screen steps set no write mask: on a split screen they can follow the other player's HUD (seen in SC100).
    (
        "        all.extend(any_surface(Rule::PostProcess));\n    }\n",
        "        all.extend(any_surface(Rule::PostProcess));\n    }\n    for n in 0..all.len() {\n        let mut left = all[n];\n        if left.pass.targets.len() == 1 && left.pass.masks == ALL {\n            left.pass.masks = NO_ALPHA;\n            all.push(left);\n        }\n    }\n",
    ),
    (
        "(b\"rmss\", \"mesh passes (in no map)\")",
        "(b\"rmss\", \"screen effects\")",
    ),
    (
        "(b\"rmbk\", \"mesh passes (in no map)\")",
        "(b\"rmbk\", \"mesh passes\")",
    ),
    (
        "for index in (0..ENGINE_SHADERS).filter(|&i| i != 64) {",
        "for index in crate::odst::numbers().filter(|&i| i != 64) {",
    ),
    // Tag kinds that Halo 3 does not have. None is a shader or an effect.
    (
        "const NOT_DRAWING: &str = \"",
        "const NOT_DRAWING: &str = \"achi aigl argd form fwtg gpdt mdl3 pecp sdzg siin smdt spda sqtm vmdx wave ",
    ),
];

/// Reach's maps are Halo 3's format, but its tags' pointers count from a different address.
const REACH_MAP: [(&str, &str); 5] = [
    (
        "self.address(u64::from(pointer) << 2)",
        "self.address((u64::from(pointer) << 2) + 0x5000_0000)",
    ),
    (
        "not a Halo 3 map of version 13",
        "not a Reach map of version 13",
    ),
    // The small map of its tests.
    (
        "const BASE: u64 = 0x4000_0000;",
        "const BASE: u64 = 0x5000_0000;",
    ),
    ("(BASE + 0x40) >> 2", "0x40u64 >> 2"),
    ("(BASE + 0x50) >> 2", "0x50u64 >> 2"),
];

/// Rules of ODST's own, added to Halo 3's, before the tests.
const OWN_RULES: &str = "src/odst_rules.rs";
const TESTS: &str = "#[cfg(test)]\n";

fn patch(file: &str, changes: &[(&str, &str)], out: &Path, name: &str) {
    let path = format!("{SOURCE}/{file}");
    println!("cargo::rerun-if-changed={path}");
    let mut text = fs::read_to_string(&path).expect("hn-pipelines' source is beside this crate");
    // Inner comments cannot be part of an included file.
    text = text
        .lines()
        .filter(|line| !line.starts_with("//!"))
        .map(|line| format!("{line}\n"))
        .collect();
    for (from, to) in changes {
        assert_eq!(
            text.matches(from).count(),
            1,
            "{file}: {from:?} is not there exactly once"
        );
        text = text.replace(from, to);
    }
    if file == "rules.rs" {
        println!("cargo::rerun-if-changed={OWN_RULES}");
        let own = fs::read_to_string(OWN_RULES).expect("ODST's rules are in this crate");
        let (rules, tests) = text.split_once(TESTS).expect("the rules have tests");
        text = format!("{rules}{own}\n{TESTS}{tests}");
    }
    fs::write(out.join(name), text).expect("the build folder can be written");
}

fn main() {
    let out = env::var("OUT_DIR").expect("set by cargo");
    let out = Path::new(&out);
    patch("tags.rs", &TAGS, out, "tags.rs");
    patch("tables.rs", &TABLES, out, "tables.rs");
    patch("rules.rs", &RULES, out, "rules.rs");
    patch("map.rs", &REACH_MAP, out, "reach_map.rs");
}

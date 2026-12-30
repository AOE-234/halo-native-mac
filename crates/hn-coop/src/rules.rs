//! `rules.txt` for Rust. The converter reads the same file, so there is one list.
use std::sync::LazyLock;

/// One place in an engine where a match with a large group runs other code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub image: &'static str,
    /// Of the whole DLL.
    pub sha256: &'static str,
    /// Offset in the image.
    pub rva: u32,
    /// What the file has there.
    pub stock: Vec<u8>,
    /// What runs for a large group instead.
    pub large: Vec<u8>,
    pub what: &'static str,
    /// Not for a large group: for several players who go on from a saved game.
    pub goes_on: bool,
}

const FILE: &str = include_str!("../rules.txt");
/// Halo 3's crate alone may hold Halo 3's numbers; `rules.txt` points there.
const HALO3: (&str, &str) = (
    include_str!("../../hn-h3/src/group.rs"),
    include_str!("../../hn-h3/src/files.rs"),
);

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(read);

/// All of them, in the order of the file.
pub fn rules() -> &'static [Rule] {
    &RULES
}

fn between(text: &'static str, before: &str, after: &str) -> &'static str {
    let (_, rest) = text.split_once(before).expect(before);
    rest.split_once(after).expect(after).0
}

/// How `group.rs` begins the line of `@NAME`.
fn constant(name: &str) -> String {
    format!("pub const {}: ", &name[1..])
}

fn bytes(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2), "{hex}");
    (0..hex.len())
        .step_by(2)
        .map(|k| u8::from_str_radix(&hex[k..k + 2], 16).expect(hex))
        .collect()
}

fn read() -> Vec<Rule> {
    let (mut image, mut sha256) = ("", "");
    let mut out = Vec::new();
    for line in FILE.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (goes_on, mut rest) = match line.strip_prefix("goes-on ") {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let mut next = || {
            let word = rest.split_whitespace().next().expect(line);
            rest = rest[word.len()..].trim_start();
            word
        };
        if line.starts_with('[') {
            image = next().trim_start_matches('[');
            sha256 = next().trim_end_matches(']');
            if sha256.starts_with('@') {
                sha256 = between(between(HALO3.1, "ENGINE:", "};"), "sha256: \"", "\"");
            }
            continue;
        }
        let (rva, stock, large) = (next(), next(), next());
        let rva = match rva {
            here if here.starts_with('@') => &between(HALO3.0, &constant(here), ";")
                .split_once("0x")
                .expect(here)
                .1
                .replace('_', ""),
            here => here,
        };
        let stock = match stock {
            here if here.starts_with('@') => {
                between(between(HALO3.0, &constant(here), ";\n"), "= [", "]")
                    .split(", ")
                    .map(|b| b.trim_start_matches("0x"))
                    .collect()
            }
            here => here.to_owned(),
        };
        out.push(Rule {
            image,
            sha256,
            rva: u32::from_str_radix(rva, 16).expect(line),
            stock: bytes(&stock),
            large: bytes(large),
            what: rest.trim_start(),
            goes_on,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_campaigns_have_their_rules() {
        let games = [
            "halo1.dll",
            "halo2.dll",
            "halo3.dll",
            "halo3odst.dll",
            "haloreach.dll",
            "halo4.dll",
        ];
        let count = |goes_on| {
            games.map(|image| {
                let here = |r: &&Rule| r.image == image && r.goes_on == goes_on;
                rules().iter().filter(here).count()
            })
        };
        assert_eq!(count(false), [1, 4, 1, 1, 2, 3], "large groups");
        // Halo CE loads a saved game for everybody as it is. Halo 2 does not, and has no rule: `rules.txt`.
        assert_eq!(count(true), [0, 0, 1, 1, 1, 1], "going on together");
        assert_eq!(rules().len(), 16);
        for r in rules() {
            assert_eq!(r.stock.len(), r.large.len(), "{r:?}");
            assert_ne!(r.stock, r.large, "{r:?}");
            assert_eq!(bytes(r.sha256).len(), 32, "{r:?}");
            assert!(!r.what.is_empty(), "{r:?}");
        }
    }

    #[test]
    fn what_halo_3s_crate_says_is_found() {
        let r = rules().iter().find(|r| r.image == "halo3.dll").unwrap();
        assert!(HALO3.0.contains(&format!("PLACE: u32 = {:#x};", r.rva)));
        assert_eq!(r.stock, [0x33, 0xd2, 0xf6, 0x81]);
        assert_eq!(r.large, [0x31, 0xc0, 0xc3, 0x90]);
        let on = rules().iter().filter(|r| r.image == "halo3.dll").nth(1);
        let on = on.unwrap();
        assert!(on.goes_on);
        assert_eq!(on.stock, [0x75, 0x31], "a jump");
        assert_eq!(on.large, [0x90, 0x90], "none");
    }
}

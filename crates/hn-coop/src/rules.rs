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
        let mut rest = line;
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
            "@PLACE" => between(HALO3.0, "PLACE: u32 = 0x", ";"),
            here => here,
        };
        let stock = match stock {
            "@STARTS_WITH" => between(between(HALO3.0, "STARTS_WITH", ";\n"), "= [", "]")
                .split(", ")
                .map(|b| b.trim_start_matches("0x"))
                .collect(),
            here => here.to_owned(),
        };
        out.push(Rule {
            image,
            sha256,
            rva: u32::from_str_radix(rva, 16).expect(line),
            stock: bytes(&stock),
            large: bytes(large),
            what: rest,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_campaigns_have_their_rules() {
        let count = |image| rules().iter().filter(|r| r.image == image).count();
        assert_eq!(
            [
                "halo1.dll",
                "halo2.dll",
                "halo3.dll",
                "halo3odst.dll",
                "haloreach.dll",
                "halo4.dll"
            ]
            .map(count),
            [1, 4, 1, 1, 2, 3]
        );
        assert_eq!(rules().len(), 12);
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
    }
}

//! `D3DCompile` without a compiler: the fixed shader texts an engine compiles while it starts, ready-made.
//!
//! Halo 3 hands over 4 texts, once per start: copy to screen, YUV video, one-channel copy and their vertex shader
//! (work/reports/02a). Their compiled form is the one today's app makes, so that a frame can be compared with it. The
//! table is built offline and is no part of this source: it holds what belongs to the game.
//!
//! Anything that is not in the table stops the program with its name. No answer is made up.
use crate::{
    Res,
    bytes::{Reader, Writer},
    dxbc::Dxbc,
    package::{seal, unseal},
    sha256::{Digest, Hasher},
};
use hn_abi::loud_stop;
use std::collections::HashMap;

const MAGIC: [u8; 8] = *b"HNTEXTS1";

/// The arguments of `D3DCompile` that change its answer. The source's name does not: it only appears in messages.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub text: &'a [u8],
    /// Macros or an include handler were given. Never so in the fixed texts, so such a request is unknown.
    pub has_defines: bool,
    pub has_include: bool,
    pub entry: &'a str,
    pub profile: &'a str,
    pub flags1: u32,
    pub flags2: u32,
}

impl<'a> Request<'a> {
    /// As Halo 3 asks: no macros, no includes, entry "main", no flags.
    pub fn plain(text: &'a [u8], profile: &'a str) -> Self {
        Self {
            text,
            has_defines: false,
            has_include: false,
            entry: "main",
            profile,
            flags1: 0,
            flags2: 0,
        }
    }

    /// The name of the request in the table.
    pub fn key(&self) -> Digest {
        let mut w = Writer::default();
        w.text(self.entry);
        w.text(self.profile);
        w.u32(self.flags1);
        w.u32(self.flags2);
        w.flag(self.has_defines);
        w.flag(self.has_include);
        w.bytes(self.text);
        let mut h = Hasher::default();
        h.update(&w.0);
        h.finish()
    }

    /// Which text it was, for one that is not in the table.
    pub fn unknown(&self) -> String {
        let start = String::from_utf8_lossy(&self.text[..self.text.len().min(200)]);
        format!(
            "D3DCompile of an unknown text: {} bytes, {} {}, flags {:#x} {:#x}, macros {}, includes {}, key {}, starts {start:?}",
            self.text.len(),
            self.profile,
            self.entry,
            self.flags1,
            self.flags2,
            self.has_defines,
            self.has_include,
            self.key(),
        )
    }
}

/// How a text with macros is listed: the text, a zero, and a line per macro in the engine's order. What it includes is
/// not listed: those files are the engine's own and are checked when the table is built.
pub fn with_macros(source: &[u8], macros: &[String]) -> Vec<u8> {
    [source, b"\0", macros.join("\n").as_bytes()].concat()
}

/// Writes down an unknown text and its macros for the next offline build, and gives a shader to go on with. `None`: the
/// engine hears that it did not compile.
pub type Record = fn(&Request, &[u8], &[String]) -> Option<Vec<u8>>;

/// One macro as it is listed: its name alone if it is only switched on.
pub fn listed(name: String, value: &str) -> String {
    match value {
        "" | "1" => name,
        _ => format!("{name}={value}"),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct TextShaders(HashMap<Digest, Vec<u8>>);

impl TextShaders {
    /// Offline only: adds a text and its compiled form, which has to be a whole shader of the right kind.
    pub fn add(&mut self, request: &Request, code: Vec<u8>) -> Res<()> {
        let version = Dxbc::parse(&code)?.version;
        let kind = ["ps", "vs", "gs", "hs", "ds", "cs"]
            .get((version >> 16) as usize)
            .unwrap_or(&"?");
        let made = format!("{kind}_{}_{}", version >> 4 & 15, version & 15);
        if made != request.profile {
            return Err(format!("a {made} shader for a {} text", request.profile));
        }
        match self.0.insert(request.key(), code) {
            None => Ok(()),
            Some(_) => Err("the same text twice".into()),
        }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Every compiled text, for the pipeline list.
    pub fn shaders(&self) -> impl Iterator<Item = &[u8]> {
        self.0.values().map(Vec::as_slice)
    }

    pub fn write(&self) -> Vec<u8> {
        let mut all: Vec<_> = self.0.iter().collect();
        all.sort_by_key(|(k, _)| k.0);
        let mut w = Writer::default();
        w.len(all.len());
        for (key, code) in all {
            w.raw(&key.0);
            w.bytes(code);
        }
        seal(MAGIC, &w.0)
    }

    /// Reads a table. A changed byte anywhere is refused by its checksum.
    pub fn read(file: &[u8]) -> Res<Self> {
        let mut r = Reader::new(unseal(MAGIC, file)?.1);
        let all = r.list(|r| Ok((r.digest()?, r.bytes()?.to_vec())))?;
        r.end()?;
        for (_, code) in &all {
            Dxbc::parse(code)?;
        }
        Ok(Self(all.into_iter().collect()))
    }

    pub fn find(&self, request: &Request) -> Option<&[u8]> {
        self.0.get(&request.key()).map(Vec::as_slice)
    }

    /// The compiled text, or a stop with exit code 70 that says which text it was.
    pub fn require(&self, request: &Request) -> &[u8] {
        self.find(request)
            .unwrap_or_else(|| loud_stop(&request.unknown()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxbc::container;

    fn compiled(version: u32) -> Vec<u8> {
        container(&[(
            *b"SHEX",
            &[version.to_le_bytes(), 2u32.to_le_bytes()].concat(),
        )])
    }

    #[test]
    fn only_the_exact_request_is_found() {
        let text = b"float4 main() : SV_Target { return 1; }";
        let known = Request::plain(text, "ps_5_0");
        let mut t = TextShaders::default();
        t.add(&known, compiled(0x50)).unwrap();
        assert!(t.add(&known, compiled(0x50)).is_err(), "twice");
        assert!(
            t.add(&Request::plain(b"other", "vs_5_0"), compiled(0x50))
                .is_err(),
            "wrong kind"
        );
        let t = TextShaders::read(&t.write()).unwrap();
        assert_eq!(t.find(&known), Some(&compiled(0x50)[..]));
        for other in [
            Request {
                text: &text[1..],
                ..known
            },
            Request {
                profile: "ps_4_0",
                ..known
            },
            Request {
                entry: "Main",
                ..known
            },
            Request { flags1: 1, ..known },
            Request { flags2: 1, ..known },
            Request {
                has_defines: true,
                ..known
            },
            Request {
                has_include: true,
                ..known
            },
        ] {
            assert_eq!(t.find(&other), None, "{other:?}");
        }
    }

    #[test]
    fn a_changed_table_is_refused() {
        let mut t = TextShaders::default();
        t.add(&Request::plain(b"x", "ps_5_0"), compiled(0x50))
            .unwrap();
        let file = t.write();
        for at in 0..file.len() {
            let mut bad = file.clone();
            bad[at] ^= 1;
            assert!(TextShaders::read(&bad).is_err(), "byte {at}");
        }
    }
}

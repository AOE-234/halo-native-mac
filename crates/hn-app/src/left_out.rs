//! What a match leaves out of its pictures because it was not built ahead, so that it can go on. `--strict` ends the match
//! there instead: every check, script and test that plays a game says so.
//!
//! The match writes each missing piece into its own log, once, with all that the list builders need. When it is over the
//! lobby copies them to a list beside the log. The log is gone with the next match, the list stays until the gaps are
//! repaired.
use crate::{note, options::Options, shader_compiler};
use hn_abi::loud_stop;
use hn_shaders::texts::Request;
use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

/// Begins each line about a missing piece in a match's log.
const MARK: &str = "left out: ";
/// The list, in the private folder.
const LIST: &str = "Missing pieces.txt";
/// The shader texts, in the private folder: one folder for each game, as `build/boot-h1-h2/texts` has them.
const TEXTS: &str = "Missing shader texts";
const HEAD: &str = "Halo Native skipped these graphics because they weren’t prebuilt. Include them in the next build.\n";

struct Place {
    /// The game and the map, before each line.
    name: String,
    texts: PathBuf,
}
static PLACE: OnceLock<Place> = OnceLock::new();

/// Once, before the engine starts, for a match that goes on.
pub fn begin(o: &Options) {
    let texts = match o.engine.as_str() {
        "halo1" => "h1",
        "halo2" => "h2",
        engine => engine,
    };
    PLACE.get_or_init(|| Place {
        name: format!("{}, map {}", o.engine, o.start.map),
        texts: o.folders.private.join(TEXTS).join(texts),
    });
    // Only these two compile while they play, and both go on without a shader that did not compile.
    match o.engine.as_str() {
        "halo1" => drop(hn_h1::imports::shaders::OTHERWISE.set(text)),
        "halo2" => drop(shader_compiler::OTHERWISE.set(text)),
        _ => {}
    }
}

/// Writes a line down. In one piece, so that nothing else in the log comes between.
pub fn write(what: &str) {
    let name = PLACE.get().map_or("", |p| &p.name);
    let line = format!("{MARK}{name}: {what}\n");
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// A shader text that was not compiled ahead: kept for the next build. The engine hears that it did not compile.
fn text(request: &Request, source: &[u8], macros: &[String]) -> Option<Vec<u8>> {
    static KEPT: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    // Without these it is one of the few that an engine compiles while it starts, and cannot do without.
    if !request.has_defines && !request.has_include {
        loud_stop(&request.unknown());
    }
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if !kept
        .get_or_insert_default()
        .insert(request.key().to_string())
    {
        return None;
    }
    write(&format!(
        "{}, macros: {}",
        request.unknown(),
        macros.join(" ")
    ));
    // The log has its name. The next match that asks for it keeps it.
    if hn_mcc::ahead::is_shut() {
        return None;
    }
    if let Some(p) = PLACE.get()
        && let Err(e) = shader_compiler::write_down(&p.texts, request, source, macros)
    {
        note(&format!(
            "this shader text is not kept: {}: {e}",
            p.texts.display()
        ));
    }
    None
}

/// Copies what the match with this log left out to the list, where it is not there yet. Says how many pieces the log has.
pub fn collect(log: &Path, private: &Path) -> usize {
    let Ok(text) = std::fs::read(log) else {
        return 0;
    };
    let text = String::from_utf8_lossy(&text);
    // The lobby writes into the same log, so a line of the match may have begun in the middle of another one.
    let lines = text.lines().filter_map(|l| Some(l.split_once(MARK)?.1));
    let list = private.join(LIST);
    let mut known = std::fs::read_to_string(&list).unwrap_or_default();
    let before = known.len();
    if before == 0 {
        known += HEAD;
    }
    let mut count = 0;
    for line in lines {
        count += 1;
        // The same piece on another map is no other gap.
        let piece = line.split_once(": ").map_or(line, |(_, piece)| piece);
        if !known.contains(piece) {
            known += line;
            known.push('\n');
        }
    }
    if count > 0 && known.len() > before {
        let file = OpenOptions::new().create(true).append(true).open(&list);
        let added = file.and_then(|mut f| f.write_all(&known.as_bytes()[before..]));
        if let Err(e) = added {
            eprintln!("lobby: {}: {e}", list.display());
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_gap_is_on_the_list_once_and_stays_there() {
        let dir = std::env::temp_dir().join(format!("hn-left-out-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Last match.log");
        let list = || std::fs::read_to_string(dir.join("Missing pieces.txt")).unwrap_or_default();
        let after = |text: &str| {
            std::fs::write(&log, text).unwrap();
            collect(&log, &dir)
        };
        assert_eq!(collect(&log, &dir), 0, "no match yet");
        // What every match says in the end is not about these.
        assert_eq!(after("left out unseen: 3 stamps, 4 waits, 5 blurs\n"), 0);
        assert_eq!(list(), "");
        let flare = "pipeline not built ahead: Render(RenderDesc { vs: be6ee3a8 })";
        let smoke = "pipeline not built ahead: Render(RenderDesc { vs: 02337bf9 })";
        let first = format!(
            "[app] playing, 9 msleft out: haloreach, map 192: {flare}\n\nleft out unseen: 0 stamps\nstop 0: over\n"
        );
        assert_eq!(after(&first), 1);
        // The next match has a new log, and meets the first gap again on another map.
        let second =
            format!("left out: haloreach, map 178: {flare}\nleft out: halo2, map 31: {smoke}\n");
        assert_eq!(after(&second), 2);
        assert_eq!(after(&second), 2);
        let list = list();
        let gaps: Vec<&str> = list.lines().skip(1).collect();
        let wanted = [
            format!("haloreach, map 192: {flare}"),
            format!("halo2, map 31: {smoke}"),
        ];
        assert_eq!(gaps, wanted);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Halo 2's way, with a made-up text: the answer is "failed", and the next build finds the text where
    /// `compile_texts.zsh` looks for it.
    #[test]
    fn a_text_that_was_not_compiled_ahead_is_kept() {
        let dir = std::env::temp_dir().join(format!("hn-text-{}", std::process::id()));
        let place = PLACE.get_or_init(|| Place {
            name: "halo2, map 31".into(),
            texts: dir.join("h2"),
        });
        let request = Request {
            has_defines: true,
            has_include: true,
            ..Request::plain(b"float4 fill;\0GLT_FOG", "vs_5_0")
        };
        for _ in 0..2 {
            assert_eq!(text(&request, b"float4 fill;", &["GLT_FOG".into()]), None);
        }
        let own = place.texts.join(request.key().to_string());
        assert_eq!(
            std::fs::read(own.join("source.hlsl")).unwrap(),
            b"float4 fill;"
        );
        let ask: serde_json::Value =
            serde_json::from_slice(&std::fs::read(own.join("ask.json")).unwrap()).unwrap();
        let wanted = serde_json::json!({"entry": "main", "profile": "vs_5_0", "flags1": 0,
            "flags2": 0, "include": true, "macros": ["GLT_FOG"]});
        assert_eq!(ask, wanted);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

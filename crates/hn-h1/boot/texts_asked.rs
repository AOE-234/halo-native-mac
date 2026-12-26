//! The Anniversary renderers of both games compile the variants of their shaders
//! that their own cache lacks. A real run answers those from the table built offline, or
//! stops. The `discover` action writes each one down and goes on with the
//! shipped variant that shares most macros. It ends with exit code 71.
use hn_abi::loud_stop;
use hn_shaders::{dxbc::Dxbc, texts::Request};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

pub static COUNT: AtomicUsize = AtomicUsize::new(0);
/// The build folder, where to write what is asked, and where the shipped shaders are.
static BUILD: OnceLock<(PathBuf, &str, &str)> = OnceLock::new();
pub fn install(build: PathBuf, ce: bool) {
    let (game, shipped) = if ce {
        ("h1", "h1-anniversary")
    } else {
        ("h2", "h2")
    };
    if BUILD.set((build, game, shipped)).is_ok() {
        if ce {
            hn_h1::imports::shaders::OTHERWISE.get_or_init(|| record);
        } else {
            super::shader_compiler::OTHERWISE.get_or_init(|| record);
        }
    }
}

type Shaders = HashMap<String, Vec<u8>>;
fn shaders(pack: &[u8]) -> Result<Shaders, String> {
    let mut found = HashMap::new();
    let mut r = hn_shaders::bytes::Reader::new(pack);
    while r.end().is_err() {
        let code = r.bytes()?;
        found.insert(Dxbc::parse(code)?.id.to_string(), code.to_vec());
    }
    Ok(found)
}

fn record(request: &Request, source: &[u8], macros: &[String]) -> Vec<u8> {
    write(request, source, macros).unwrap_or_else(|e| {
        loud_stop(&format!(
            "cannot record shader {} {} {macros:?}: {e}",
            request.entry, request.profile
        ))
    })
}

fn write(
    request: &Request,
    source: &[u8],
    macros: &[String],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    static ALL: OnceLock<(serde_json::Value, Shaders)> = OnceLock::new();
    let (build, game, shipped) = BUILD.get().ok_or("no build folder")?;
    let key = request.key().to_string();
    let dir = build.join("boot-h1-h2/texts").join(game).join(&key);
    if !dir.join("ask.json").try_exists()? {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("source.hlsl"), source)?;
        let ask = serde_json::json!({"entry":request.entry,"profile":request.profile,
            "flags1":request.flags1,"flags2":request.flags2,"include":request.has_include,"macros":macros});
        std::fs::write(dir.join("ask.json"), serde_json::to_vec(&ask)?)?;
    }
    COUNT.fetch_add(1, Relaxed);
    eprintln!(
        "offline text {key} {} {} {}",
        request.entry,
        request.profile,
        macros.join(" ")
    );
    if ALL.get().is_none() {
        let list = serde_json::from_slice(&std::fs::read(build.join(shipped).join("permutations.json"))?)?;
        ALL.get_or_init(|| {
            (
                list,
                shaders(&std::fs::read(build.join(shipped).join("shaders.pack")).unwrap_or_default())
                    .unwrap_or_default(),
            )
        });
    }
    let (list, codes) = ALL.get().ok_or("no shipped shaders")?;
    let stage = match request.profile.get(..2) {
        Some("vs") => 1,
        Some("ps") => 2,
        _ => return Err("unknown stage".into()),
    };
    let names = ["common_pc_sm50_", "pc_sm50_"].map(|p| format!("{p}{}", request.entry));
    let family = names
        .iter()
        .find_map(|n| list.get(n))
        .ok_or("unknown family")?;
    let defines: Vec<&str> = family["defines"]
        .as_array()
        .ok_or("defines")?
        .iter()
        .filter_map(|d| d.as_str())
        .collect();
    let mut best: Option<(i32, &Vec<u8>)> = None;
    for (key, id) in family["choices"].as_object().ok_or("choices")? {
        let bytes = (0..key.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&key[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(code) = id.as_str().and_then(|id| codes.get(id)) else {
            continue;
        };
        if bytes[0] != stage {
            continue;
        }
        let has = |i: &u8| {
            defines
                .get(usize::from(*i) - 1)
                .is_some_and(|d| macros.iter().any(|m| m == d))
        };
        let shared = bytes[1..].iter().filter(|i| has(i)).count() as i32;
        let score = 3 * shared - bytes.len() as i32;
        if best.is_none_or(|b| score > b.0) {
            best = Some((score, code));
        }
    }
    Ok(best.ok_or("no shipped variant")?.1.clone())
}

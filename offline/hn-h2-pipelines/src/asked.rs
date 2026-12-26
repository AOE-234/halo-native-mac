//! The shader variants that an engine compiles in play because its own cache lacks them: written down by the `discover`
//! action, compiled once by `compile_texts.zsh`. For both games.
use hn_shaders::texts::{Request, TextShaders, with_macros};
use std::{fs, path::Path};

pub struct Asked {
    /// Also the name of the shader's family.
    pub entry: String,
    pub profile: String,
    pub macros: Vec<String>,
    pub code: Vec<u8>,
}

/// Every variant in a folder, which goes into the table under the key the engine will ask with. No folder, none.
pub fn read(dir: &Path, table: &mut TextShaders) -> Result<Vec<Asked>, Box<dyn std::error::Error>> {
    let mut found = vec![];
    if !dir.try_exists()? {
        return Ok(found);
    }
    let mut all = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    all.sort();
    for dir in all {
        let ask: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("ask.json"))?)?;
        let macros: Vec<String> = serde_json::from_value(ask["macros"].clone())?;
        let whole = with_macros(&fs::read(dir.join("source.hlsl"))?, &macros);
        let number = |name: &str| ask[name].as_u64().and_then(|v| u32::try_from(v).ok());
        let word = |name: &str| ask[name].as_str().map(str::to_owned);
        let (entry, profile) = (
            word("entry").ok_or("entry")?,
            word("profile").ok_or("profile")?,
        );
        let request = Request {
            text: &whole,
            has_defines: true,
            has_include: ask["include"] == true,
            entry: &entry,
            profile: &profile,
            flags1: number("flags1").ok_or("flags")?,
            flags2: number("flags2").ok_or("flags")?,
        };
        if dir.file_name().and_then(|n| n.to_str()) != Some(&request.key().to_string()) {
            return Err(format!("{}: recorded under another key", dir.display()).into());
        }
        let code = fs::read(dir.join("code.dxbc"))?;
        table.add(&request, code.clone())?;
        found.push(Asked {
            entry,
            profile,
            macros,
            code,
        });
    }
    Ok(found)
}

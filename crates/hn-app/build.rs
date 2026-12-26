//! Decides which hook library is linked (plan 3) and whether the converted game is.
//!
//! * Hooks. Exactly one library may define them: normally `hn-hooks-default`;
//!   `HN_HOOKS_LIB=/full/path/to/lib.a cargo build --no-default-features -p hn-app` links that one instead.
//! * The game. `HN_GAME_LIBS=/full/path/a.a:/full/path/b.a` names the converted engine and its companions
//!   (`crates/hn-app/objects.zsh` makes them). They hold game code and are never in git, so without the variable the
//!   program is built without a game and says so when asked to play. With only some engines it offers only those games.
use std::{env, path::Path};

/// `libhalo3.a` and so on: which engines a program has. The rest of HN_GAME_LIBS are their companions.
const ENGINES: [&str; 7] = [
    "halo1",
    "halo2",
    "groundhog",
    "halo3",
    "halo3odst",
    "haloreach",
    "halo4",
];

fn archive(what: &str, library: &str) -> Result<(), String> {
    if !Path::new(library).is_absolute() || !Path::new(library).is_file() {
        return Err(format!("{what} is not the full path of a file: {library}"));
    }
    println!("cargo:rerun-if-changed={library}");
    println!("cargo:rustc-link-arg-bins={library}");
    Ok(())
}

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=HN_HOOKS_LIB");
    println!("cargo:rerun-if-env-changed=HN_GAME_LIBS");
    println!("cargo:rustc-check-cfg=cfg(hn_game)");
    println!(
        r#"cargo:rustc-check-cfg=cfg(hn_has, values("{}"))"#,
        ENGINES.join(r#"", ""#)
    );
    if let Ok(libraries) = env::var("HN_GAME_LIBS") {
        println!("cargo:rustc-cfg=hn_game");
        for library in libraries.split(':') {
            archive("HN_GAME_LIBS", library)?;
            let name = Path::new(library).file_stem().unwrap_or_default();
            if let Some(engine) = ENGINES.iter().find(|e| name == format!("lib{e}").as_str()) {
                println!(r#"cargo:rustc-cfg=hn_has="{engine}""#);
            }
        }
    }
    let default = env::var_os("CARGO_FEATURE_DEFAULT_HOOKS").is_some();
    match (default, env::var("HN_HOOKS_LIB").ok()) {
        (true, None) => Ok(()),
        (true, Some(_)) => Err(
            "HN_HOOKS_LIB needs --no-default-features: only one library may define the hooks"
                .into(),
        ),
        (false, None) => Err(
            "without default-hooks, HN_HOOKS_LIB must name the library that defines them".into(),
        ),
        (false, Some(library)) => archive("HN_HOOKS_LIB", &library),
    }
}

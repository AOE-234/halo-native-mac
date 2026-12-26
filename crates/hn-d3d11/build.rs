//! Turns `stamps.metal` into Apple's format while building, so that no shader text is ever compiled in play.
use std::{env, path::PathBuf, process::Command};

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/stamps.metal");
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("no OUT_DIR")?);
    let status = Command::new("/usr/bin/xcrun")
        .args([
            "-sdk",
            "macosx",
            "metal",
            "-std=metal3.2",
            "-Wall",
            "-Werror",
        ])
        .arg(format!(
            "-fmodules-cache-path={}",
            out.join("modules").display()
        ))
        .args(["src/stamps.metal", "-o"])
        .arg(out.join("stamps.metallib"))
        .status()
        .map_err(|e| format!("xcrun: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Apple's shader compiler: {status}"))
    }
}

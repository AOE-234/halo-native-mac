//! Turns `convert.metal` into Apple's format while building, so that the app never compiles shader text.
use std::{env, path::PathBuf, process::Command};

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/convert.metal");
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
        .args(["src/convert.metal", "-o"])
        .arg(out.join("convert.metallib"))
        .status()
        .map_err(|e| format!("xcrun: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Apple's shader compiler: {status}"))
    }
}

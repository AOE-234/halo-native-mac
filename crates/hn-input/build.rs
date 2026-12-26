//! Builds `c/guard.m`, eight lines of Objective-C, with Apple's compiler.
use std::{env, error::Error, path::PathBuf, process::Command};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let object = out.join("guard.o");
    let library = out.join("libhn_input_guard.a");
    let built = Command::new("xcrun")
        .args(["clang", "-arch", "arm64", "-O2", "-c", "-Wall", "-Wextra"])
        .args(["-Werror", "-fexceptions", "-fobjc-exceptions"])
        .arg("c/guard.m")
        .arg("-o")
        .arg(&object)
        .status()?;
    // An archive is made anew, never added to.
    let _ = std::fs::remove_file(&library);
    let packed = Command::new("xcrun")
        .args(["ar", "-rcs"])
        .args([&library, &object])
        .status()?;
    if !built.success() || !packed.success() {
        return Err("c/guard.m was not built".into());
    }
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=hn_input_guard");
    println!("cargo:rustc-link-lib=objc");
    Ok(())
}

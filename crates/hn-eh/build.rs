//! Builds `src/native.cc`: only C++ can throw, and only C++ can say what ends the program instead of `std::terminate`.
use std::{env, error::Error, path::PathBuf, process::Command};

fn main() -> Result<(), Box<dyn Error>> {
    for file in [
        "src/native.cc",
        "include/hn_eh.h",
        "../hn-abi/include/hn_abi.h",
        "build.rs",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let (object, library) = (out.join("native.o"), out.join("libhn_eh_native.a"));
    let _ = std::fs::remove_file(&library);
    let mut compile = Command::new("xcrun");
    compile
        .args([
            "clang++",
            "-arch",
            "arm64",
            "-std=gnu++20",
            "-mcpu=apple-m5",
            "-O2",
            "-g1",
        ])
        .args(["-fexceptions", "-Wall", "-Wextra", "-Werror", "-Iinclude"])
        .args(["-I../hn-abi/include", "-c", "src/native.cc", "-o"])
        .arg(&object);
    let mut pack = Command::new("xcrun");
    pack.args(["libtool", "-static", "-o"])
        .args([&library, &object]);
    for mut command in [compile, pack] {
        if !command.status()?.success() {
            return Err(format!("{command:?} failed").into());
        }
    }
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=hn_eh_native");
    println!("cargo:rustc-link-lib=c++");
    Ok(())
}

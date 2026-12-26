//! Links DXMT's airconv and LLVM 15, for h3-convert only.
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-env-changed=AIRCONV_BUILD");
    println!("cargo:rerun-if-env-changed=LLVM15");
    if env::var_os("CARGO_FEATURE_AIRCONV").is_none() {
        return;
    }
    let airconv = env::var("AIRCONV_BUILD").expect("AIRCONV_BUILD: DXMT's meson build folder");
    let llvm = env::var("LLVM15").expect("LLVM15: the LLVM 15 install folder");
    let mut args = vec![
        format!("{airconv}/src/airconv/darwin/libairconv.a"),
        format!("{airconv}/libs/DXBCParser/libDXBCParserNative.a"),
    ];
    let mut libs: Vec<String> = fs::read_dir(format!("{llvm}/lib"))
        .expect("LLVM15/lib")
        .map(|e| e.expect("LLVM15/lib entry").path().display().to_string())
        .filter(|p| p.ends_with(".a"))
        .collect();
    libs.sort();
    args.extend(libs);
    args.push("-lc++".into());
    for a in args {
        println!("cargo:rustc-link-arg-bin=h3-convert={a}");
    }
}

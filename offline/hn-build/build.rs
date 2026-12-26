//! Links DXMT v0.80's airconv and LLVM 15 into hn-build's own programs and nothing else.
//! `AIRCONV_BUILD` is the folder `airconv-build` that `airconv/build.zsh` makes, `LLVM15` the LLVM that
//! `tools/step0-shaders/setup.sh` made. The converter is built in when both are named or the feature `airconv` is on.
//! Without it hn-build does everything except `convert`.
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=AIRCONV_BUILD");
    println!("cargo:rerun-if-env-changed=LLVM15");
    println!("cargo:rustc-check-cfg=cfg(airconv)");
    let wanted = env::var_os("CARGO_FEATURE_AIRCONV").is_some();
    let (airconv, llvm) = match (env::var("AIRCONV_BUILD"), env::var("LLVM15")) {
        (Ok(airconv), Ok(llvm)) => (airconv, llvm),
        (Err(_), Err(_)) if wanted => {
            // Enough for clippy. Linking then fails and names the missing SM50 functions.
            println!(
                "cargo:warning=airconv cannot be linked: AIRCONV_BUILD (DXMT's meson build folder) and LLVM15 (the LLVM 15 install folder) are not set"
            );
            println!("cargo:rustc-cfg=airconv");
            return;
        }
        (Err(_), Err(_)) => return,
        _ => panic!("AIRCONV_BUILD and LLVM15 go together: only one is set"),
    };
    println!("cargo:rustc-cfg=airconv");
    let mut libraries: Vec<String> = fs::read_dir(format!("{llvm}/lib"))
        .expect("LLVM15/lib")
        .map(|e| e.expect("LLVM15/lib entry").path().display().to_string())
        .filter(|p| p.ends_with(".a"))
        .collect();
    libraries.sort();
    let mut args = vec![
        format!("{airconv}/src/airconv/darwin/libairconv.a"),
        format!("{airconv}/libs/DXBCParser/libDXBCParserNative.a"),
    ];
    // Cargo does not look into what it only hands to the linker: without this, hn-build would keep an old converter.
    for a in &args {
        println!("cargo:rerun-if-changed={a}");
    }
    let converter = fs::read(&args[0]).expect("libairconv.a");
    let ours = b"Apple's compiler does not take";
    if !converter.windows(ours.len()).any(|w| w == ours) {
        println!(
            "cargo:warning=this airconv is without airconv/ahead-of-time.patch: the shaders will be right, but longer"
        );
    }
    args.extend(libraries);
    args.push("-lc++".into());
    for a in args {
        println!("cargo:rustc-link-arg-bins={a}");
    }
}

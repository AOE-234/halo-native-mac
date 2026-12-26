// Keep the converter out of the game and link only the offline tool.
fn main() {
    println!("cargo:rustc-check-cfg=cfg(airconv)");
    println!("cargo:rerun-if-changed=build.rs");
    for key in ["AIRCONV_BUILD", "LLVM15"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let (Ok(a), Ok(l)) = (std::env::var("AIRCONV_BUILD"), std::env::var("LLVM15")) else {
        return;
    };
    println!("cargo:rustc-cfg=airconv");
    let mut libs: Vec<_> = std::fs::read_dir(format!("{l}/lib"))
        .expect("LLVM15/lib")
        .map(|p| p.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "a"))
        .collect();
    libs.sort();
    for lib in [
        "src/airconv/darwin/libairconv.a",
        "libs/DXBCParser/libDXBCParserNative.a",
    ] {
        println!("cargo:rustc-link-arg={a}/{lib}");
        // Without this the tool would keep an old converter.
        println!("cargo:rerun-if-changed={a}/{lib}");
    }
    for lib in libs {
        println!("cargo:rustc-link-arg={}", lib.display())
    }
    println!("cargo:rustc-link-arg=-lc++");
}

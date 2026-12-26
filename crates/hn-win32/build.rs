//! Builds the borrowed C in `c/` (see `c/README.md`) with Apple's compiler, as finished machine code.
use std::{env, error::Error, path::PathBuf, process::Command, thread};

const FILES: [&str; 9] = [
    "advapi", "crt", "gdi", "glue", "k32_file", "k32_nls", "k32_obj", "kernel32", "ole",
];

fn run(command: &mut Command) -> Result<(), Box<dyn Error + Send + Sync>> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?} failed").into())
    }
}

fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../hn-abi/include/hn_abi.h");
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let target = env::var("CARGO_CFG_TARGET_ARCH")? + &env::var("CARGO_CFG_TARGET_OS")?;
    if target != "aarch64macos" {
        return Err("only for macOS on arm64".into());
    }
    // ThreadSanitizer has to see the C too.
    let sanitize = env::var_os("CARGO_CFG_HN_TSAN").map(|_| "-fsanitize=thread");
    // `-fexceptions`: a game exception passes through functions that call back into the game.
    thread::scope(|scope| {
        let builds = FILES.map(|file| {
            let object = out.join(file).with_extension("o");
            scope.spawn(move || {
                run(Command::new("xcrun")
                    .args([
                        "clang",
                        "-arch",
                        "arm64",
                        "-std=gnu11",
                        "-mcpu=apple-m5",
                        "-O2",
                        "-g1",
                        "-c",
                    ])
                    .args(["-fexceptions", "-ffp-contract=off", "-D_DARWIN_C_SOURCE"])
                    .args(["-Wall", "-Wextra", "-Werror", "-Wno-unused-parameter"])
                    .args(["-Wno-sign-compare", "-I../hn-abi/include"])
                    .args(sanitize)
                    .arg(format!("c/{file}.c"))
                    .arg("-o")
                    .arg(object))
            })
        });
        builds
            .into_iter()
            .try_for_each(|build| build.join().unwrap_or(Err("a build thread stopped".into())))
    })?;
    let library = out.join("libhn_win32_c.a");
    let _ = std::fs::remove_file(&library);
    run(Command::new("xcrun")
        .args(["libtool", "-static", "-o"])
        .arg(&library)
        .args(FILES.map(|file| out.join(file).with_extension("o"))))?;
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=hn_win32_c");
    for framework in ["CoreFoundation", "CoreGraphics", "CoreText", "Security"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    Ok(())
}

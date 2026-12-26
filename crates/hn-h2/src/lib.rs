//! Halo 2 classic and the campaign anniversary renderer. Load companions
//! first so hn-image binds Miles and Bink by real converted exports.
pub mod callbacks;
mod crt;
mod devices;
mod digest;
mod graphics;
mod host;
pub mod imports;
mod keys;
mod loading;
pub mod mcc_host;
pub mod miles;
pub use mcc_host::launch_spec;
pub mod particles;
mod registry;
pub mod shaders;
pub mod start;
mod sync;
mod system;
mod texture;
mod window;
use hn_abi::{
    HostError, HostResult,
    image::ConvertedImage,
    memory::{MemoryRange, image_base},
    services::{AudioOutput, MatchOptions, Title},
};
use hn_mcc::{EngineRules, ModeRules, Table};
use std::path::{Path, PathBuf};

pub static RULES: EngineRules = EngineRules {
    title: Title::Halo2,
    folder: "halo2",
    classic: true,
    editor_kind: -1,
    second_colours: None,
    campaign_group: 2,
    modes: &[
        ModeRules {
            mode: 1,
            fewest: 1,
            most: 4,
            names_campaign: false,
            needs_variant: false,
            leave_ms: 3500,
        },
        ModeRules {
            mode: 3,
            fewest: 1,
            most: 4,
            names_campaign: false,
            needs_variant: true,
            leave_ms: 850,
        },
    ],
    before_start: hn_coop::before_start,
};
pub fn header(opts: &MatchOptions, table: &Table, seed: u64) -> HostResult<[u8; 0x300]> {
    hn_mcc::options::check(&RULES, opts, table)?;
    if seed == 0 || opts.layout.is_some() {
        return Err(HostError(
            "Halo 2 needs a nonzero seed and no Forge layout".into(),
        ));
    }
    Ok(hn_mcc::options::header(&RULES, opts, table, seed))
}
pub struct File {
    pub path: &'static str,
    pub sha256: &'static str,
    pub base: u64,
}
pub const FILES: [File; 5] = [
    File {
        path: "halo2/halo2.dll",
        sha256: "de65b4f4fdbf3f0a5eab7431fe530da17dd815599182dfd6ae9b7e21cf171946",
        base: image_base(10),
    },
    File {
        path: "MCC/Binaries/Win64/bink2w64.dll",
        sha256: "084540c578eaeccd38b319f641cfbdcfff34b7ec5ad90dd71f5a2cf6a61e3f40",
        base: image_base(1),
    },
    File {
        path: "halo2/MOPP.dll",
        sha256: "0d30c5f09bff2a204da07b05ee2132b03dd4f456d92a79a589d5e133806f7608",
        base: image_base(14),
    },
    File {
        path: "halo2/mss64.dll",
        sha256: "a36874ddecdd6f0eefb74e20745f929882487169f52a5252e3e508a901775534",
        base: image_base(15),
    },
    File {
        path: "halo2/mss64dsp.flt",
        sha256: "dfdd04a78ad740ef9bd7a074144285b70db63fb2edadc2b120e763c6132b2a81",
        base: image_base(16),
    },
];
pub fn verify(root: &Path) -> HostResult<Vec<PathBuf>> {
    FILES
        .iter()
        .map(|file| {
            let p = root.join(file.path);
            if hn_mcc::hex(&hn_mcc::sha256_file(&p)?) != file.sha256 {
                return Err(HostError(format!("wrong release of {}", file.path)));
            }
            Ok(p)
        })
        .collect()
}
/// The app supplies linked images in FILES order. Prove the whole set before
/// binding any imports. Initialization on the game thread is a separate step.
pub fn load(
    root: &Path,
    services: hn_audio::AudioServices,
    output: AudioOutput,
    images: [&'static ConvertedImage; 5],
) -> HostResult<MemoryRange> {
    let paths = verify(root)?;
    for (file, img) in FILES.iter().zip(images) {
        if file.base != img.base || hn_mcc::hex(&img.file_sha256) != file.sha256 {
            return Err(HostError(format!(
                "wrong slot or conversion for {}",
                file.path
            )));
        }
    }
    let (loader, windows) = (services.images, services.windows);
    // Import addresses are permanent once bound. Install the Miles output
    // device before either mss64 image sees the shared no-device fallback.
    miles::install(services, output)?;
    imports::provide();
    loader.load(images[1], &paths[1], windows)?;
    let windows = &host::Host(windows);
    for i in [2, 3, 4] {
        loader.load(images[i], &paths[i], windows)?;
    }
    loader.load(images[0], &paths[0], windows)
}
/// # Safety
/// The images were loaded with hn-image. The caller holds a game turn and
/// owns the active guest registers and stack. MOPP and DSP attach on demand.
pub unsafe fn attach(ctx: *mut hn_abi::GuestCtx) -> HostResult<()> {
    for i in [1, 3, 0] {
        unsafe { hn_win32::start_image(ctx, FILES[i].base)? };
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release() {
        if let Some(p) = std::env::var_os("HN_COLLECTION") {
            assert_eq!(verify(Path::new(&p)).unwrap().len(), 5)
        }
        assert!(verify(Path::new("/dev/null")).is_err());
    }
    #[test]
    fn classic_header() {
        let mut m = MatchOptions {
            title: Title::Halo2,
            mode: 1,
            map: 1,
            players: 2,
            difficulty: 2,
            insertion: 0,
            mission: 0,
            variant: None,
            layout: None,
            seed: Some(9),
        };
        let b = header(&m, &Table::default(), 9).unwrap();
        assert_eq!(b[10], 60);
        assert_eq!(&b[0x24..0x34], &[0; 16]);
        assert_eq!(b[0x50], 9);
        m.players = 4;
        assert_eq!(header(&m, &Table::default(), 9).unwrap()[9..11], b[9..11]);
        m.players = 5;
        assert!(header(&m, &Table::default(), 9).is_err());
    }
}

#[cfg(test)]
mod gpu;

#[test]
#[ignore = "needs HN_COLLECTION, the folder with halo2"]
fn original_imports() -> HostResult<()> {
    use hn_abi::Win32Host;
    use hn_image::pe::{Bytes, Export, Headers};
    let root = std::env::var_os("HN_COLLECTION").expect("HN_COLLECTION");
    let paths = verify(Path::new(&root))?;
    let mut all = Vec::new();
    for path in paths {
        let data = std::fs::read(path).map_err(|e| HostError(e.to_string()))?;
        let h = Headers::read(Bytes(&data))?;
        let mut memory = vec![0; h.size as usize];
        h.lay_out(Bytes(&data), &mut memory)?;
        all.push((h, memory));
    }
    imports::provide();
    hn_win32::provide(miles::FUNCTIONS);
    for (image, name) in [(2, "moppCreate"), (4, "RIB_Main")] {
        let (h, b) = &all[image];
        assert!(matches!(h.export(Bytes(b), name)?, Some(Export::At(_))));
    }
    imports::audit(&all[0].0, &all[0].1)?;
    assert!(all[0].1.windows(11).any(|w| w == b"moppCreate\0"));
    let mut original = std::collections::BTreeSet::new();
    for (i, (h, b)) in all.iter().enumerate() {
        let symbols = h.imports(Bytes(b))?;
        if i == 0 {
            assert_eq!(symbols.len(), 533);
        }
        for symbol in symbols {
            let dll = symbol.dll.to_ascii_lowercase();
            if let Some(j) = FILES.iter().position(|f| {
                f.path
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .eq_ignore_ascii_case(&dll)
            }) {
                let (target, bytes) = &all[j];
                assert!(
                    matches!(
                        target.export(Bytes(bytes), &symbol.name)?,
                        Some(Export::At(_))
                    ),
                    "{}!{}",
                    dll,
                    symbol.name
                );
                if i == 0 {
                    original.insert((dll, symbol.name));
                }
            } else {
                assert!(
                    hn_win32::Windows.function(&dll, &symbol.name).is_some(),
                    "{}: {}!{}",
                    FILES[i].path,
                    dll,
                    symbol.name
                );
            }
        }
    }
    for &(dll, name) in imports::EXPORTS {
        assert!(
            original.contains(&(dll.into(), name.into())),
            "{dll}!{name}"
        );
    }
    Ok(())
}

// H2.zsh checks the two stop paths in separate processes. Both must end by
// exit(70) with the original key or import. No trap or signal is involved.
#[test]
fn refusal() {
    use hn_abi::Win32Host;
    use hn_abi::pipeline::ShaderId;
    match std::env::var("HN_H2_REFUSE").as_deref() {
        Ok("network") => {
            imports::provide();
            let f = hn_win32::Windows
                .function("ws2_32.dll", "WSAConnect")
                .unwrap();
            assert!(!f.finished);
            // SAFETY: the unfinished entry reads no registers or arguments.
            let mut registers = hn_abi::GuestCtx::new();
            unsafe { (f.call)(&raw mut registers) };
        }
        Ok("tessellation") => {
            particles::select(ShaderId([0; 16]), particles::WORLD);
        }
        _ => assert_eq!(hn_abi::EXIT_UNKNOWN, 70),
    }
}

// The unmodified reference host imports these at its crate root.
#[cfg(test)]
extern crate self as sha2;
#[cfg(test)]
extern crate self as windows;
#[cfg(test)]
mod classic_tests;
#[cfg(test)]
use classic_tests::{Digest, LOCAL, MCH, Ptr, Sha256, Win32, core, exported, game, options};

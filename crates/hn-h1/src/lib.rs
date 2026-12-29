//! Halo CE for MCC interface 70. The app must install the classic callbacks and
//! use the classic start sequence before enabling this title in the shared host.
pub mod audio;
mod crt;
pub mod imports;
pub mod loaded;
pub mod local;
pub mod mcc_host;
pub use mcc_host::launch_spec;
pub mod threads;
use hn_abi::{
    HostError, HostResult,
    memory::image_base,
    services::{GraphicsObjects, MatchOptions, Title},
};
use hn_mcc::{EngineRules, ModeRules, Table};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub struct Image {
    pub path: &'static str,
    pub sha256: &'static str,
    pub base: u64,
    pub size: u32,
}
pub const IMAGES: [Image; 4] = [
    Image {
        path: "halo1/halo1.dll",
        sha256: "0a12dc561780f449d3f4d0df10bb8d3bc7be7840a5beb2b236f672eb6cd42e6c",
        base: image_base(11),
        size: 64495616,
    },
    Image {
        path: "MCC/Binaries/Win64/bink2w64.dll",
        sha256: "084540c578eaeccd38b319f641cfbdcfff34b7ec5ad90dd71f5a2cf6a61e3f40",
        base: image_base(1),
        size: 503808,
    },
    Image {
        path: "halo1/fmodex64.dll",
        sha256: "48bb32dddfb951361c9ace6f7a7f4386083d70acecba7a629cc6ecfef94d9c11",
        base: image_base(12),
        size: 1748992,
    },
    Image {
        path: "halo1/fmod_event_net64.dll",
        sha256: "bf63adab8a2be0151a085ec8c85d925dcd66965cf270bf6cab227c273fe8208c",
        base: image_base(13),
        size: 1110016,
    },
];
pub fn verify_all(root: &Path) -> HostResult<Vec<PathBuf>> {
    IMAGES
        .iter()
        .map(|image| {
            let path = root.join(image.path);
            if hn_mcc::hex(&hn_mcc::sha256_file(&path)?) != image.sha256 {
                return Err(HostError(format!(
                    "wrong Halo CE release: {}",
                    path.display()
                )));
            }
            Ok(path)
        })
        .collect()
}

pub static RULES: EngineRules = EngineRules {
    title: Title::Halo1,
    folder: "halo1",
    classic: true,
    editor_kind: -1,
    second_colours: None,
    campaign_group: 2,
    modes: &[
        ModeRules {
            mode: 1,
            fewest: 1,
            most: 4,
            names_campaign: true,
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
    before_start: |options| {
        local::clear();
        hn_coop::before_start(options);
    },
};
/// Call the engine's own variant writer first, then restore the classic mode and map.
pub fn start_block(
    opts: &MatchOptions,
    table: &Table,
    seed: u64,
    write_variant: impl FnOnce(&mut [u8]) -> HostResult<()>,
) -> HostResult<Vec<u8>> {
    hn_mcc::options::check(&RULES, opts, table)?;
    if opts.layout.is_some() {
        return Err(HostError("CE does not use map variants".into()));
    }
    let header = hn_mcc::options::header(&RULES, opts, table, seed);
    let mut block = vec![0; hn_mcc::BLOCK_SIZE];
    block[..header.len()].copy_from_slice(&header);
    if opts.variant.is_some() {
        write_variant(&mut block)?;
        block[12..36].copy_from_slice(&header[12..36]);
    }
    Ok(block)
}
/// Call through the application's converted IGameEngine object, with 'this' supplied by the caller.
/// Matches referee/host/src/engine.rs and the extra CE message in main.rs.
pub fn launch(
    g: GraphicsObjects,
    host: u64,
    block: u64,
    mut method: impl FnMut(u64, &[u64]) -> HostResult<u64>,
) -> HostResult<u64> {
    if [g.device, g.context, g.swap_chain, host, block].contains(&0) {
        return Err(HostError("missing CE match object".into()));
    }
    method(1, &[g.device, g.context, g.swap_chain, g.swap_chain])?;
    method(4, &[g.device])?;
    method(5, &[u32::MAX as u64])?;
    let thread = method(2, &[host, block])?;
    if thread == 0 || thread == u64::MAX {
        return Err(HostError("CE engine thread failed".into()));
    }
    method(3, &[14, 0])?;
    Ok(thread)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn images() {
        for (slot, i) in [11, 1, 12, 13].into_iter().zip(IMAGES) {
            assert_eq!(i.base, image_base(slot));
            assert!(u64::from(i.size) < hn_abi::memory::IMAGE_SLOT);
        }
        if let Some(root) = std::env::var_os("HN_CE_COLLECTION") {
            assert_eq!(verify_all(Path::new(&root)).unwrap().len(), 4);
        }
    }
    #[test]
    fn classic_start() {
        let mut calls = vec![];
        let g = GraphicsObjects {
            device: 1,
            context: 2,
            swap_chain: 3,
        };
        assert_eq!(
            launch(g, 4, 5, |slot, args| {
                calls.push((slot, args.to_vec()));
                Ok(6)
            })
            .unwrap(),
            6
        );
        assert_eq!(
            calls,
            [
                (1, vec![1, 2, 3, 3]),
                (4, vec![1]),
                (5, vec![4294967295]),
                (2, vec![4, 5]),
                (3, vec![14, 0])
            ]
        );
    }
    #[test]
    fn rule_overwrites_map() {
        let o = MatchOptions {
            title: Title::Halo1,
            mode: 3,
            map: 41,
            players: 2,
            difficulty: 1,
            insertion: 0,
            mission: 0,
            variant: Some("slayer".into()),
            layout: None,
            seed: Some(1),
        };
        let b = start_block(&o, &Table::default(), 1, |b| {
            b[12..40].fill(99);
            Ok(())
        })
        .unwrap();
        assert_eq!(&b[12..20], &[3, 0, 0, 0, 41, 0, 0, 0]);
        assert_eq!(b[36], 99);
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

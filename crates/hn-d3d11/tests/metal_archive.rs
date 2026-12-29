//! The bridge to hn-metal's archive, on the 38-map Halo 3 archive that `checks/P2.7.zsh` leaves in `build/`. Nothing is
//! compiled and nothing drawn: every pipeline has to answer with its bindings, in the shape the layer expects.
use hn_abi::{ShaderArchive, pipeline::PipelineDesc};
use hn_d3d11::archive::{Bindings, Prebuilt, ShaderBinding};
use hn_metal::{archive::Archive, folder, stamp::os_build};
use std::path::PathBuf;

/// `HN_BUILD_DIR`, or this Mac's build folder.
fn build() -> PathBuf {
    let usual = concat!(env!("HOME"), "/Desktop/Projects/halo-native/build");
    std::env::var_os("HN_BUILD_DIR").map_or(usual.into(), PathBuf::from)
}

fn open() -> Archive {
    let dir = build().join("halo3-archive");
    let os = os_build().expect("macOS build");
    let shards = folder::confirm(&dir, &os, env!("CARGO_PKG_VERSION"))
        .expect("checks/P2.7.zsh makes it, for this macOS");
    Archive::open_all(&hn_metal::device().expect("a GPU"), shards).expect("opens")
}

type Shape = (u32, [u32; 3], u32, Vec<[u32; 4]>);

fn shape(b: &ShaderBinding) -> Shape {
    let all = b.arguments.iter();
    (
        b.argument_table_qwords,
        b.threadgroup,
        b.vertex_slots,
        all.map(|a| [a.kind, a.slot, a.flags, a.offset]).collect(),
    )
}

#[test]
fn every_ready_pipeline_says_how_to_bind() {
    let archive = open();
    assert_eq!(archive.missing().count(), 0);
    // The layer puts constants at 29 and everything else at 30 without asking.
    for f in archive.packages().iter().flat_map(|p| &p.functions) {
        assert_eq!(f.library.capacity(), 0, "Metal now owns the library");
        if f.arguments.iter().any(|a| a.kind == 0) {
            assert_eq!(f.constant_table_index, 29, "{}", f.name);
        }
        if f.argument_table_words != 0 {
            assert_eq!(f.argument_table_index, 30, "{}", f.name);
        }
    }
    let mut all = 0;
    for e in archive.packages().iter().flat_map(|p| &p.entries) {
        all += 1;
        let binding = archive.bindings(&e.desc).expect("bindings");
        assert!(archive.find(&e.desc).is_some());
        assert_eq!(
            binding.pixel.is_some(),
            matches!(&e.desc, PipelineDesc::Render(r) if r.ps.is_some())
        );
    }
    assert!(all > 0);

    // Against Step 0's own record of the same captured draws.
    let dir = build().join("step0-shaders-2b");
    let step0 = Prebuilt::open(
        &dir.join("pipelines.json"),
        &dir.join("out/real/resolved.json"),
        &dir.join("out/real/all/pipelines.mtl4archive"),
    )
    .expect("Step 0's archive");
    let mut same = 0;
    for desc in step0.descriptions() {
        let (old, new) = (
            step0.bindings(desc).expect("its own"),
            archive.bindings(desc).expect("in the full archive"),
        );
        assert_eq!(shape(&old.first), shape(&new.first), "{desc:?}");
        assert_eq!(
            old.pixel.as_deref().map(shape),
            new.pixel.as_deref().map(shape),
            "{desc:?}"
        );
        same += 1;
    }
    println!("{all} pipelines bound, {same} as in Step 0");
}

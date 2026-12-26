//! The user's own game files, read only: the right versions, and every function their imports name is answered.
use hn_abi::Win32Host;
use hn_h4::{files, maps, menu::Menu};
use std::path::PathBuf;

fn halo_dir() -> PathBuf {
    std::env::var_os("HALO_MCC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Desktop/Projects/Halo"))
}

fn collection_path() -> PathBuf {
    halo_dir().join("Library/Halo The Master Chief Collection")
}

fn content_path() -> PathBuf {
    halo_dir().join("work/build/Content.json")
}

/// Imports that are answered only by stopping, and why that is right for now.
const STOPS: [&str; 2] = ["__intrinsic_setjmp", "longjmp"];

#[test]
fn every_import_is_answered() {
    hn_h4::shims::install();
    hn_win32::provide(hn_math::windows::CRT_MATH);
    let file = std::fs::read(collection_path().join(files::ENGINE.path)).unwrap();
    let headers = hn_image::pe::Headers::read(hn_image::pe::Bytes(&file)).unwrap();
    // Sound, graphics, controllers, exceptions and shader tools come from other parts of the app, which stop by name in
    // `hn-win32` until those are handed in; `bink2w64.dll` is converted.
    let mut image = vec![0; headers.size as usize];
    headers
        .lay_out(hn_image::pe::Bytes(&file), &mut image)
        .unwrap();
    let imports = headers.imports(hn_image::pe::Bytes(&image)).unwrap();
    let mut missing = Vec::new();
    for import in &imports {
        let dll = import.dll.to_ascii_lowercase();
        if dll == "bink2w64.dll" || STOPS.contains(&import.name.as_str()) {
            continue;
        }
        if hn_win32::Windows
            .function(&import.dll, &import.name)
            .is_none()
        {
            missing.push(format!("{dll}!{}", import.name));
        }
    }
    assert!(imports.len() > 300, "{}", imports.len());
    assert_eq!(missing, Vec::<String>::new());
}

#[test]
fn the_files_the_maps_and_the_menu() {
    let collection = collection_path();
    assert_eq!(files::verify_all(&collection).unwrap().len(), 2);
    for map in &maps::MAPS {
        assert!(
            collection.join("halo4/maps").join(map.file).is_file(),
            "{}",
            map.file
        );
    }
    let menu = Menu::read(&content_path(), &hn_h4::RULES, &maps::MAPS).unwrap();
    let mut choices = 0;
    for mode in &menu.modes {
        for rule in &mode.rules {
            if !rule.file.is_empty() {
                assert!(
                    collection.join("halo4").join(&rule.file).is_file(),
                    "{}",
                    rule.file
                );
            }
            for level in mode
                .maps
                .iter()
                .filter(|l| rule.fits(l) && rule.takes_original(l))
            {
                let options = menu.options(mode, rule, level, None, 2, 1).unwrap();
                let table = hn_mcc::Table::default();
                hn_mcc::options::check(&hn_h4::RULES, &options, &table).unwrap();
                choices += 1;
            }
        }
    }
    assert!(choices > 500, "{choices}");
}

#[test]
fn the_start_block_is_as_todays_host_writes_it() {
    let table = hn_mcc::Table::default();
    for (mode, campaign) in [(1, true), (2, true), (3, false)] {
        let mut options = hn_h4::presets::dawn_2p();
        options.mode = mode;
        let block = hn_mcc::options::header(&hn_h4::RULES, &options, &table, 1);
        // `HALO/work/rust/host/src/engine.rs`: the campaign as a whole is named in campaign and Spartan Ops.
        assert_eq!(block[0x24..0x2c] != [0; 8], campaign, "mode {mode}");
        assert_eq!(block[0x0c..0x10], mode.to_le_bytes());
        assert_eq!(block[0x10..0x14], 104i32.to_le_bytes());
        assert_eq!(block[..5], [0x08, 0x03, 0x18, 16, 3]);
    }
}

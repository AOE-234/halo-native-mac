//! The player's own files, read only.
use hn_abi::Win32Host;
use hn_groundhog::{files, maps};
use std::path::Path;

const COLLECTION: &str = concat!(
    env!("HOME"),
    "/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
);
const CONTENT: &str = concat!(
    env!("HOME"),
    "/Desktop/Projects/Halo/work/build/Content.json"
);

#[test]
fn every_import_is_answered() {
    hn_groundhog::install();
    hn_win32::provide(hn_math::windows::CRT_MATH);
    let file = std::fs::read(Path::new(COLLECTION).join(files::ENGINE.path)).unwrap();
    let headers = hn_image::pe::Headers::read(hn_image::pe::Bytes(&file)).unwrap();
    let mut image = vec![0; headers.size as usize];
    headers
        .lay_out(hn_image::pe::Bytes(&file), &mut image)
        .unwrap();
    let imports = headers.imports(hn_image::pe::Bytes(&image)).unwrap();
    let missing: Vec<String> = imports
        .iter()
        .filter(|i| !i.dll.eq_ignore_ascii_case("bink2w64.dll"))
        .filter(|i| !["__intrinsic_setjmp", "longjmp"].contains(&i.name.as_str()))
        .filter(|i| hn_win32::Windows.function(&i.dll, &i.name).is_none())
        .map(|i| format!("{}!{}", i.dll, i.name))
        .collect();
    assert!(imports.len() > 300);
    assert_eq!(missing, Vec::<String>::new());
}

#[test]
fn the_files_the_maps_and_the_menu() {
    let collection = Path::new(COLLECTION);
    assert_eq!(files::verify_all(collection).unwrap().len(), 2);
    for map in &maps::MAPS {
        assert!(
            collection.join("groundhog/maps").join(map.file).is_file(),
            "{}",
            map.file
        );
    }
    let menu = hn_groundhog::menu(Path::new(CONTENT)).unwrap();
    let mut choices = 0;
    for mode in &menu.modes {
        for rule in &mode.rules {
            assert!(
                collection.join("groundhog").join(&rule.file).is_file(),
                "{}",
                rule.file
            );
            for level in mode
                .maps
                .iter()
                .filter(|l| rule.fits(l) && rule.takes_original(l))
            {
                let options = menu.options(mode, rule, level, None, 2, 1).unwrap();
                let table = hn_mcc::Table::default();
                hn_mcc::options::check(&hn_groundhog::RULES, &options, &table).unwrap();
                choices += 1;
            }
        }
    }
    assert!(choices > 100, "{choices}");
}

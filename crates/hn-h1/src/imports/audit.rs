//! Direct references are evidence of use, never proof of dead code. The DLLs
//! can also take addresses, dispatch through tables and load exports by name.
use super::*;
use hn_image::pe::{Bytes, Headers};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
#[test]
#[ignore = "needs HN_CE_COLLECTION, the folder with halo1"]
fn shipped_imports() {
    let root = std::env::var_os("HN_CE_COLLECTION").expect("HN_CE_COLLECTION");
    let hosts = functions(&[]);
    let mut unresolved = BTreeSet::new();
    for image in crate::IMAGES {
        let file = std::fs::read(Path::new(&root).join(image.path)).unwrap();
        let h = Headers::read(Bytes(&file)).unwrap();
        let mut raw = vec![0; h.size as usize];
        h.lay_out(Bytes(&file), &mut raw).unwrap();
        let imports = h.imports(Bytes(&raw)).unwrap();
        let mut refs: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for s in h.sections.iter().filter(|s| s.code) {
            let code = Bytes(&raw).slice(s.rva as usize, s.size as usize).unwrap();
            for (i, w) in code.windows(6).enumerate() {
                if w[0] == 0xff && matches!(w[1], 0x15 | 0x25) {
                    let rva = s.rva + i as u32;
                    let slot =
                        (rva + 6).wrapping_add(u32::from_le_bytes(w[2..].try_into().unwrap()));
                    refs.entry(slot).or_default().push(rva);
                }
            }
        }
        let mut missing = 0;
        for i in &imports {
            let dll = i.dll.to_ascii_lowercase();
            if let Some(other) = crate::IMAGES.iter().find(|m| m.path.ends_with(&dll)) {
                assert_ne!(other.path, image.path);
                continue;
            }
            let f = hosts
                .iter()
                .find(|f| f.dll.eq_ignore_ascii_case(&dll) && f.name == i.name)
                .copied()
                .or_else(|| Windows.function(&dll, &i.name));
            let calls = refs.get(&i.slot).map_or(&[][..], Vec::as_slice);
            let state = if f.is_some_and(|f| f.finished) {
                "bound"
            } else {
                missing += 1;
                unresolved.insert((dll.clone(), i.name.clone()));
                "stop"
            };
            println!(
                "audit {} {state} {dll}!{} IAT={:#x} calls={} first={:x?}",
                image.path,
                i.name,
                i.slot,
                calls.len(),
                calls.first()
            );
        }
        println!(
            "audit {} {} imports, {missing} unresolved",
            image.path,
            imports.len()
        );
    }
    println!(
        "audit {} distinct unresolved Windows imports across all images",
        unresolved.len()
    );
}

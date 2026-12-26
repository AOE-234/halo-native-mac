//! Link and register the real service tables in a separate process. Do not
//! start the game, create a Metal device or call a game entry point.
use hn_abi::Win32Host;
use hn_h1::{IMAGES, imports};
use hn_image::pe::{Bytes, Export, Headers};
use hn_win32::Windows;
use std::{collections::BTreeMap, fs, path::PathBuf};

fn network(dll: &str) -> bool {
    matches!(dll, "wsock32.dll" | "ws2_32.dll" | "wininet.dll")
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut extra = hn_eh::functions();
    extra.extend_from_slice(hn_d3d11::dxgi::D3D11_DLL);
    extra.extend_from_slice(hn_d3d11::dxgi::DXGI_DLL);
    imports::install(&extra)?;
    let mut stops = 0;
    let mut net = 0;
    for wanted in imports::DELTA {
        let f = Windows
            .function(wanted.dll, wanted.name)
            .ok_or(wanted.name)?;
        if network(wanted.dll) {
            if f.finished {
                return Err("CE network stop replaced".into());
            }
            net += 1;
        }
        if !f.finished {
            stops += 1;
            println!("registered stop {}!{}", wanted.dll, wanted.name)
        }
    }
    println!("{stops} CE delta stops after service registration incl {net} network");
    if net != 31 || stops > 59 {
        return Err("CE import regression".into());
    }
    for (d, f) in [
        ("kernel32", "RtlCaptureContext"),
        ("vcruntime140", "__intrinsic_setjmp"),
        ("vcruntime140", "longjmp"),
        ("msvcp140", "?_Xout_of_range@std@@YAXPEBD@Z"),
        ("d3d11", "D3D11CreateDevice"),
        ("dxgi", "CreateDXGIFactory1"),
    ] {
        if !Windows.function(d, f).is_some_and(|x| x.finished) {
            return Err(f.into());
        }
    }
    let mut modules = BTreeMap::new();
    let root = PathBuf::from(std::env::var_os("HN_CE_COLLECTION").ok_or("no CE collection")?);
    for image in IMAGES {
        let file = fs::read(root.join(image.path))?;
        let h = Headers::read(Bytes(&file))?;
        let mut raw = vec![0; h.size as usize];
        h.lay_out(Bytes(&file), &mut raw)?;
        modules.insert(image.path.rsplit('/').next().ok_or("path")?, (h, raw));
    }
    for (module, (h, raw)) in &modules {
        let imports = h.imports(Bytes(raw))?;
        let (mut own, mut denied, mut open) = (0, 0, 0);
        for i in &imports {
            let dll = i.dll.to_ascii_lowercase();
            if let Some((other, data)) = modules.get(dll.as_str()) {
                if !matches!(other.export(Bytes(data), &i.name)?, Some(Export::At(_))) {
                    return Err(format!("missing export {dll}!{}", i.name).into());
                }
                own += 1;
            } else {
                let f = Windows
                    .function(&dll, &i.name)
                    .ok_or_else(|| format!("absent binding {dll}!{}", i.name))?;
                if !f.finished {
                    if network(&dll) {
                        denied += 1
                    } else {
                        open += 1;
                        println!("pending {module} {dll}!{}", i.name)
                    }
                }
            }
        }
        println!(
            "{module}: {} imports, {own} real companion exports, {denied} network stops, {open} other stops",
            imports.len()
        );
        if module.starts_with("fmod") && open != 0 {
            return Err("FMOD import gap".into());
        }
    }
    Ok(())
}

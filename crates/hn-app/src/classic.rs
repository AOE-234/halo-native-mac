//! Halo CE and Halo 2: how their images are bound and started, and what they want from Direct3D. The parts beside the
//! boot runner (`crates/hn-h1/boot`) are shared with it.
use crate::{games::Bind, metal, options::Options, read};
use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, ImageLoader, Win32Host, memory::MemoryRange,
};
use hn_d3d11::Direct3D;
use hn_image::Loader;
use hn_metal::archive::Archive;
use hn_win32::{MappedFolder, Windows, start_image};
use std::path::Path;

#[path = "../../hn-h1/boot/deferred.rs"]
mod deferred;
#[path = "../../hn-h1/boot/depth.rs"]
mod depth;
#[path = "../../hn-h1/boot/output.rs"]
mod output;
#[path = "../../hn-h1/boot/shared.rs"]
mod shared;
#[path = "../../hn-h1/boot/timestamps.rs"]
mod timestamps;

/// Halo 2 names its files on a drive of their own (`hn-h2`'s callbacks). Only files that are there, only for reading.
pub fn game_drive(root: &Path, private: &Path) -> MappedFolder {
    let library = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()));
    MappedFolder {
        windows: r"G:\halo2\".into(),
        // hn-win32 adds this folder to those it may write in. So it is ours, and never the collection.
        root: private.into(),
        on_this_mac: Box::new(move |path| {
            let library = library.as_ref().map_err(|e| HostError(e.clone()))?;
            let below = path
                .strip_prefix(r"G:\")
                .ok_or_else(|| HostError("not on the game's drive".into()))?;
            let file = library
                .join(below.replace('\\', "/"))
                .canonicalize()
                .map_err(|e| HostError(format!("{path}: {e}")))?;
            match file.starts_with(library) {
                true => Ok(file),
                false => Err(HostError(format!("{path} is outside the collection"))),
            }
        }),
    }
}

pub fn bind_ce(b: Bind) -> HostResult<MemoryRange> {
    hn_h1::audio::configure(b.services.turns, b.output)?;
    hn_h1::imports::install(&hn_eh::functions())?;
    for (image, wanted) in b.images.iter().zip(hn_h1::IMAGES) {
        if image.base != wanted.base
            || image.size != wanted.size
            || hn_mcc::hex(&image.file_sha256) != wanted.sha256
        {
            return Err(HostError(format!("wrong conversion of {}", wanted.path)));
        }
    }
    let own = hn_h1::imports::host::Host(&Windows);
    let load = |i: usize, windows: &dyn Win32Host| Loader.load(b.images[i], &b.paths[i], windows);
    load(1, &Windows)?;
    load(2, &own)?;
    load(3, &own)?;
    load(0, &own)
}
pub fn bind_h2(b: Bind) -> HostResult<MemoryRange> {
    shared::offline()?;
    let images = b
        .images
        .try_into()
        .map_err(|_| HostError("Halo 2 has five images".into()))?;
    hn_h2::load(b.root, b.services, b.output, images)
}

/// The process block names the program's image: slot 0 for the others, their own engine for these two.
fn name_engine(base: u64) -> HostResult<()> {
    let teb = hn_abi::thread_environment();
    if teb.is_null() {
        return Err(HostError("no thread environment".into()));
    }
    // SAFETY: hn-image made both blocks (environment.rs), and this thread has the turn. The old value is compared first.
    unsafe {
        let peb = teb.add(0x60).cast::<*mut u8>().read();
        if peb.is_null() || peb.add(0x10).cast::<u64>().read() != hn_abi::memory::image_base(0) {
            return Err(HostError("unexpected process block".into()));
        }
        peb.add(0x10).cast::<u64>().write(base);
    }
    Ok(())
}
pub fn attach_ce(ctx: *mut GuestCtx) -> HostResult<()> {
    name_engine(hn_h1::IMAGES[0].base)?;
    for i in [1, 2, 3, 0] {
        // SAFETY: the registers of this new game thread, which holds the turn.
        unsafe { start_image(ctx, hn_h1::IMAGES[i].base) }?;
    }
    Ok(())
}
pub fn attach_h2(ctx: *mut GuestCtx) -> HostResult<()> {
    name_engine(hn_h2::FILES[0].base)?;
    // SAFETY: as above.
    unsafe { hn_h2::attach(ctx) }
}

pub fn warm(archive: &Archive, folder: &Path, ce: bool) -> HostResult<usize> {
    let device = hn_metal::device().map_err(metal)?;
    let file = folder.join("played/uploads.json");
    let copies: Vec<hn_d3d11::uploads::Upload> = serde_json::from_slice(&read(&file)?)
        .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
    objc2::rc::autoreleasepool(|_| {
        Ok(depth::run(&device, archive, ce)? + hn_d3d11::uploads::replay(&device, &copies)?)
    })
    .map_err(metal)
}

/// A method of a Direct3D object, as these two get it.
pub fn method(function: &HostFunction) -> u64 {
    Loader.address_of(&timestamps::bind(&shared::method(function)))
}
/// Before Direct3D's objects are made. `texts`: the file with the shaders CE asks for by their text.
pub fn before_graphics(o: &Options, texts: &[u8], ce: bool) -> HostResult<()> {
    if ce {
        hn_h1::imports::shaders::configure(texts).map_err(HostError)?;
    }
    output::install(o.table.settings.width, o.table.settings.height)
}
pub fn clock(direct3d: &'static Direct3D) -> HostResult<()> {
    timestamps::install(direct3d)
}

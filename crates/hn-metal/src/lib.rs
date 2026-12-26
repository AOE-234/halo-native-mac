//! Metal 4 for the app.
//!
//! * [`archive`]: takes ready-built pipelines out of an archive. It has no way to make one: a missing pipeline is a
//!   stop with exit code 71.
//! * [`drawn`]: which pipelines a map draws with, so that a match takes out those and not all of a large game's.
//! * [`folder`]: confirms a folder with one archive, or with several and a `manifest.json`.
//! * [`shapes`]: the fixed list of render passes, clears, copies and resolves. Nothing else can be encoded.
//! * [`warmup`]: runs that whole list once before the menu, because Apple's driver compiles small programs of its own the
//!   first time it sees each of them.
//! * [`every_copy`]: copies of every size for which the driver has a program of its own.
//! * [`prepare`]: the only code that can compile. It runs in a process of its own that ends before play begins, when
//!   macOS, the GPU, the pipeline list or the app has changed.
//! * [`stamp`]: how the app knows that.
//! * [`gpu`]: the queue, textures and encoders everything goes through.
pub mod archive;
mod describe;
pub mod drawn;
pub mod every_copy;
pub mod folder;
pub mod gpu;
pub mod prepare;
pub mod shapes;
pub mod stamp;
pub mod warmup;

pub use hn_shaders::Res;
use objc2::{AnyThread, rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSError, NSString, NSURL};
use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};
use std::path::Path;

pub type Device = Retained<ProtocolObject<dyn MTLDevice>>;

pub fn device() -> Res<Device> {
    MTLCreateSystemDefaultDevice().ok_or_else(|| "this Mac has no Metal device".into())
}

/// The GPU's name as compilers know it, such as `applegpu_g17s`.
pub fn gpu_name(device: &Device) -> String {
    device.architecture().name().to_string()
}

pub(crate) fn say(e: &NSError) -> String {
    format!("{} {}: {}", e.domain(), e.code(), e.localizedDescription())
}

pub(crate) fn file_url(path: &Path) -> Res<Retained<NSURL>> {
    let named = |e: std::io::Error| format!("{}: {e}", path.display());
    let full = std::path::absolute(path).map_err(named)?;
    let text = full.to_str().ok_or("a path that is not text")?;
    Ok(NSURL::initFileURLWithPath(
        NSURL::alloc(),
        &NSString::from_str(text),
    ))
}

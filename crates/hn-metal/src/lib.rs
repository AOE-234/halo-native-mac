//! Metal 4 for the app.
//!
//! * [`archive`]: takes ready-built pipelines out of an archive. It has no way to make one: a missing pipeline is a
//!   stop with exit code 71.
//! * [`drawn`]: which pipelines a map draws with, so that a match takes out those and not all of a large game's.
//! * [`index`]: where each pipeline of a game is, so that a match looks at a few and not at all.
//! * [`lists`]: the same look-up without archives, for the tools that make the lists short and compare them.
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
pub mod index;
pub mod lists;
pub mod prepare;
mod sealed;
pub mod seen;
pub mod shapes;
pub mod stamp;
pub mod warmup;

pub use hn_shaders::Res;
use objc2::{AnyThread, rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSError, NSString, NSURL};
use objc2_metal::MTLLibrary;
use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};
pub use sealed::Sealed;
use std::{
    path::Path,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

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

/// A converted shader, opened. That compiles nothing. Its package was confirmed, so Metal gets the bytes that hn-build made.
pub(crate) fn open_library(
    device: &Device,
    name: &str,
    bytes: &[u8],
) -> Res<Retained<ProtocolObject<dyn MTLLibrary>>> {
    device
        .newLibraryWithData_error(&dispatch2::DispatchData::from_bytes(bytes))
        .map_err(|e| format!("{name}: {}", say(&e)))
}

/// Does `n` things on so many threads at most, and gives what came out in their order.
pub(crate) fn side_by_side<T: Send>(
    threads: usize,
    n: usize,
    one: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let threads = threads.min(cores).min(n);
    if threads <= 1 {
        return (0..n).map(one).collect();
    }
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::with_capacity(n)));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let job = next.fetch_add(1, Relaxed);
                    if job >= n {
                        break;
                    }
                    let out = one(job);
                    let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
                    done.push((job, out));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_unstable_by_key(|(job, _)| *job);
    done.into_iter().map(|(_, out)| out).collect()
}

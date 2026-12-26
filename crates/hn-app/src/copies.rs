//! The kinds of texture that matches were seen to copy into. Apple's driver makes a small program for each, so the app
//! copies into them once before the menu.
#![allow(dead_code)] // Each program here has games that need only one of the two.
use hn_abi::{HostError, HostResult};
use hn_metal::warmup::Upload;
use std::path::Path;

/// One line per texture size: `MTLPixelFormat`, width, height, how many levels, and the levels copied into as bits.
pub fn read_uploads(text: &str) -> HostResult<Vec<Upload>> {
    let mut all = Vec::new();
    for line in text.lines() {
        let numbers: Vec<u32> = line.split(' ').filter_map(|w| w.parse().ok()).collect();
        let &[format, width, height, levels, copied] = &numbers[..] else {
            return Err(HostError(format!("texture size {line:?}")));
        };
        let size =
            |n| u16::try_from(n).map_err(|e| HostError(format!("texture size {line:?}: {e}")));
        let (width, height) = (size(width)?, size(height)?);
        let levels = levels.min(32) as u8;
        let copied = (0..levels).filter(|level| copied >> level & 1 != 0);
        all.extend(copied.map(|level| (format, width, height, levels, level)));
    }
    Ok(all)
}

/// `copies.json` beside the archive: every kind of copy that matches were seen to make, down to its size and its rows
/// (`hn_d3d11::uploads`). `uploads.list` knows neither tables of colors nor parts of textures.
pub fn exact_copies(file: &Path) -> HostResult<Vec<hn_d3d11::uploads::Upload>> {
    if !file.exists() {
        return Ok(vec![]);
    }
    let failed = |e: String| HostError(format!("{}: {e}", file.display()));
    let text = std::fs::read(file).map_err(|e| failed(e.to_string()))?;
    serde_json::from_slice(&text).map_err(|e| failed(e.to_string()))
}

/// `uploads.list` beside the archive: a line for each kind of texture that a match was seen to make, "Metal's format,
/// width, height, levels". The driver has a small program for copies into each, so the app copies into them once before
/// the menu. Without the file only the general warm-up runs.
pub fn known_uploads(file: &Path) -> HostResult<Vec<Upload>> {
    if !file.exists() {
        return Ok(vec![]);
    }
    let text = String::from_utf8_lossy(
        &std::fs::read(file).map_err(|e| HostError(format!("{}: {e}", file.display())))?,
    )
    .into_owned();
    let mut all = vec![];
    for line in text.lines() {
        let numbers: Vec<u32> = line
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect();
        let bad = || HostError(format!("{}: {line:?} is not four numbers", file.display()));
        let [format, width, height, levels] = numbers[..] else {
            return Err(bad());
        };
        let small = |n: u32| u16::try_from(n).map_err(|_| bad());
        let levels = u8::try_from(levels).map_err(|_| bad())?;
        let (width, height) = (small(width)?, small(height)?);
        all.extend((0..levels).map(|level| (format, width, height, levels, level)));
    }
    Ok(all)
}

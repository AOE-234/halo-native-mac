//! Strong ownership of just the pictures in reach. NSImage's file-backed
//! representations and NSCache can both discard pixels under memory pressure.
use super::{
    Rect,
    bitmap::{Image, raster},
    native::draw_image,
};
use crate::Room;
use objc2::{AnyThread, rc::Retained};
use objc2_app_kit::{NSImage, NSImageCacheMode};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSSize, NSURL};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// Draw into owned bitmap storage. Merely retaining a CGImage returned by a
/// file representation can still defer decompression to each destination.
pub(super) fn decode(path: &Path) -> Option<Image> {
    let url = NSURL::from_file_path(path)?;
    let photo = NSImage::initWithContentsOfURL(NSImage::alloc(), &url)?;
    let rep = photo
        .representations()
        .iter()
        .max_by_key(|r| r.pixelsWide() * r.pixelsHigh())?;
    let area = Rect::new(0., 0., rep.pixelsWide() as f64, rep.pixelsHigh() as f64);
    raster(area, 1., || draw_image(&photo, area, true, 1., 0.5, None))
}

struct Source {
    // This image is initialized exclusively from the owned bitmap, not a URL.
    image: Retained<NSImage>,
    bytes: usize,
    used: u64,
}
#[derive(Default)]
pub(super) struct Sources {
    entries: HashMap<String, Source>,
    wanted: HashSet<String>,
    clock: u64,
    bytes: usize,
}
const BUDGET: usize = 192 * 1024 * 1024;
impl Sources {
    pub(super) fn plan(&mut self, room: &Room, files: &HashMap<String, String>) -> Vec<String> {
        let p = &room.plan;
        let map = p.key();
        let mut keys = vec![
            "logo".to_string(),
            "backdrop".to_string(),
            format!("mode-{}", p.mode().id),
            format!("wide-{map}"),
            map.clone(),
            format!("loading-{map}"),
        ];
        keys.extend(p.data.games.iter().map(|g| format!("cover-{}", g.id)));
        keys.extend(p.game().modes.iter().map(|m| format!("mode-{}", m.id)));
        keys.extend(
            files
                .iter()
                .filter(|(_, file)| file.starts_with("../Controllers/"))
                .map(|(key, _)| key.clone()),
        );
        // Keep the grid and its neighbours, including a wrapping last page.
        // The all-maps shelf starts with the random choice.
        let maps = room.shown_maps();
        let offset = usize::from(room.shelf == crate::Shelf::All && maps.len() > 1);
        let count = (maps.len() + offset).div_ceil(12).max(1);
        let cursor = if matches!(room.page,crate::ScreenPage::Chooser(f) if room.is_grid(f)) {
            room.cursor
        } else {
            maps.iter()
                .position(|&i| i == p.selected(p.map_field()))
                .unwrap_or(0)
                + offset
        };
        let page = cursor / 12;
        for n in [page, (page + 1) % count, (page + count - 1) % count]
            .into_iter()
            .take(count)
        {
            for i in n * 12..(n + 1) * 12 {
                if let Some(&index) = i.checked_sub(offset).and_then(|i| maps.get(i))
                    && let Some(key) = p.key_of(index)
                {
                    keys.push(key);
                }
            }
        }
        self.wanted.clear();
        keys.retain(|key| {
            files.contains_key(key)
                && self.wanted.insert(key.clone())
                && !self.entries.contains_key(key)
        });
        self.trim(BUDGET);
        keys
    }
    pub(super) fn get(&mut self, key: &str) -> Option<Retained<NSImage>> {
        let source = self.entries.get_mut(key)?;
        self.clock += 1;
        source.used = self.clock;
        Some(source.image.clone())
    }
    pub(super) fn accept(&mut self, key: &str, pixels: Image) {
        if self.wanted.contains(key) && !self.entries.contains_key(key) {
            self.keep(key, pixels);
        }
    }
    pub(super) fn keep(&mut self, key: &str, pixels: Image) -> Retained<NSImage> {
        let cg = Some(&*pixels.0);
        let size = NSSize::new(CGImage::width(cg) as f64, CGImage::height(cg) as f64);
        let bytes = CGImage::bytes_per_row(cg) * CGImage::height(cg);
        let image = NSImage::initWithCGImage_size(NSImage::alloc(), &pixels.0, size);
        image.setCacheMode(NSImageCacheMode::Never);
        self.clock += 1;
        self.bytes += bytes;
        if let Some(old) = self.entries.insert(
            key.to_owned(),
            Source {
                image: image.clone(),
                bytes,
                used: self.clock,
            },
        ) {
            self.bytes -= old.bytes;
        }
        self.trim(BUDGET);
        image
    }
    fn trim(&mut self, budget: usize) {
        while self.bytes > budget {
            let Some((key, _)) = self
                .entries
                .iter()
                .filter(|(k, _)| !self.wanted.contains(*k))
                .min_by_key(|(_, entry)| entry.used)
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&key.clone()) {
                self.bytes -= removed.bytes;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shedding_every_spare_pixel_keeps_the_active_and_next_image() {
        objc2::rc::autoreleasepool(|_| {
            let mut sources = Sources::default();
            sources.wanted.extend(["logo".into(), "mode-slayer".into()]);
            let make = || raster(Rect::new(0., 0., 128., 64.), 1., || {}).unwrap();
            let active = sources.keep("logo", make());
            let next = sources.keep("mode-slayer", make());
            sources.keep("map-old", make());
            // A late worker response cannot replace a resident image.
            sources.accept("logo", make());
            sources.trim(0);
            assert!(sources.get("map-old").is_none());
            assert!(std::ptr::eq(&*sources.get("logo").unwrap(), &*active));
            assert!(std::ptr::eq(&*sources.get("mode-slayer").unwrap(), &*next));
            sources.wanted.clear();
            sources.trim(0);
            assert_eq!(sources.bytes, 0);
        });
    }
}

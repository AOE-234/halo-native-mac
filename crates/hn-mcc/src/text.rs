//! The letters of the heads-up display. The engine leaves drawing them to its host: we draw each one once, in pages of
//! 1024 × 1024, and hand out where it is. Ported from today's host (`referee/host/src/fonts.rs`), with the same crate
//! that draws the shapes, so that the letters are the same.
use crate::{
    engine::{Engine, Object},
    session::lock,
};
use ab_glyph::{Font, FontVec};
use hn_abi::{HostError, HostResult, loud_stop, services::GraphicsObjects};
use std::{
    collections::HashMap,
    ffi::{CStr, c_char},
    path::Path,
    sync::Mutex,
};

const SIDE: usize = 1024;
const MOST_PAGES: usize = 24;
/// In the order [`face`] numbers them.
const FONTS: [&str; 4] = ["Eurostile", "TVNord", "TVNordBold", "Mono"];

/// Where a letter is, as the engine reads it: 26 bytes.
#[derive(Default, Copy, Clone, Debug, PartialEq)]
#[repr(C, packed)]
struct Glyph {
    letter: u16,
    unused: u16,
    scale: f32,
    x: i16,
    y: i16,
    w: i16,
    h: i16,
    top: i16,
    left: i16,
    advance: i16,
    padding: i16,
    page: u8,
    valid: u8,
}
const _: () = assert!(size_of::<Glyph>() == 26 && std::mem::offset_of!(Glyph, page) == 24);

struct Page {
    pixels: Vec<u32>,
    x: usize,
    y: usize,
    line: usize,
    /// Rows that the graphics layer does not have yet.
    start: usize,
    end: usize,
    /// Its texture and the view of it, by game address.
    texture: Option<(u64, u64)>,
}

impl Page {
    fn new() -> Self {
        Self {
            pixels: vec![0; SIDE * SIDE],
            x: 1,
            y: 1,
            line: 0,
            start: SIDE,
            end: 0,
            texture: None,
        }
    }

    fn fit(&mut self, g: &mut Glyph) -> bool {
        let (w, h) = (g.w as usize, g.h as usize);
        if self.x + w + 1 > SIDE {
            self.x = 1;
            self.y += self.line + 2;
            self.line = 0;
        }
        if self.y + h + 1 > SIDE {
            return false;
        }
        g.x = self.x as i16;
        g.y = self.y as i16;
        self.line = self.line.max(h);
        self.x += w + 2;
        self.start = self.start.min(self.y);
        self.end = self.end.max(self.y + h);
        true
    }
}

pub(crate) struct Text {
    faces: [FontVec; 4],
    pages: Vec<Page>,
    glyphs: HashMap<u64, Glyph>,
}

/// A coloured picture that the engine wants to use as a letter.
pub(crate) struct Icon {
    pub width: i32,
    pub height: i32,
    pub ascent: i32,
    pub pixels: *const u8,
    pub pitch: i32,
}

impl Text {
    /// `folder` holds `Eurostile.ttf` and the three others.
    pub fn open(folder: &Path) -> HostResult<Self> {
        let mut faces = Vec::new();
        for name in FONTS {
            let path = folder.join(name).with_extension("ttf");
            let bytes = std::fs::read(&path)
                .map_err(|e| HostError(format!("font {}: {e}", path.display())))?;
            let font = FontVec::try_from_vec(bytes)
                .map_err(|_| HostError(format!("{} is not a font", path.display())))?;
            faces.push(font);
        }
        let faces = faces.try_into().unwrap_or_else(|_| unreachable!());
        Ok(Self {
            faces,
            pages: Vec::new(),
            glyphs: HashMap::new(),
        })
    }

    /// Finds room for a letter, on a new page if needed.
    fn place(&mut self, g: &mut Glyph) -> Option<&mut Page> {
        if !self.pages.last_mut().is_some_and(|last| last.fit(g)) {
            if self.pages.len() >= MOST_PAGES {
                return None;
            }
            let mut page = Page::new();
            if !page.fit(g) {
                return None;
            }
            self.pages.push(page);
            note!("page {} of letters", self.pages.len());
        }
        g.page = (self.pages.len() - 1) as u8;
        self.pages.last_mut()
    }

    fn draw(&mut self, letter: u16, size: i32, scale: f32, face: usize) -> Option<Glyph> {
        let key = key(letter, size, scale, face);
        if let Some(g) = self.glyphs.get(&key) {
            return Some(*g);
        }
        // The engine brings its own pictures for these, see `icon`.
        if (0xe000..=0xf8ff).contains(&letter) {
            return None;
        }
        let c = char::from_u32(letter.into()).unwrap_or(char::REPLACEMENT_CHARACTER);
        let mut font = &self.faces[face];
        let mut id = font.glyph_id(c);
        if id.0 == 0 {
            font = &self.faces[0];
            id = font.glyph_id(c);
        }
        let unit = pixels(size, scale) / font.units_per_em().unwrap_or(1000.0);
        let mut g = Glyph {
            letter,
            advance: (font.h_advance_unscaled(id) * unit).round() as i16,
            scale,
            valid: 1,
            ..Default::default()
        };
        let shape = font.outline_glyph(id.with_scale(unit * font.height_unscaled()));
        if let Some(outline) = &shape {
            let edges = outline.px_bounds();
            g.w = edges.width() as i16;
            g.h = edges.height() as i16;
            g.left = edges.min.x as i16;
            g.top = (-edges.min.y) as i16;
        }
        if !(0..=900).contains(&{ g.w }) || !(0..=900).contains(&{ g.h }) {
            return None;
        }
        let page = self.place(&mut g)?;
        let (x0, y0, w, h) = (g.x as usize, g.y as usize, g.w as u32, g.h as u32);
        if let Some(outline) = shape.filter(|_| w != 0 && h != 0) {
            outline.draw(|x, y, coverage| {
                if x < w && y < h {
                    let alpha = (coverage.clamp(0.0, 1.0) * 255.0).round() as u32;
                    let at = (y0 + y as usize) * SIDE + x0 + x as usize;
                    page.pixels[at] = 0x00ff_ffff | (alpha << 24);
                }
            });
        }
        self.glyphs.insert(key, g);
        Some(g)
    }
}

/// Which font a name means. Small numbers are not names.
///
/// # Safety
/// `name` is below 65,536 or the address of a C string.
unsafe fn face(name: u64) -> usize {
    if name < 0x1_0000 {
        return 0;
    }
    // SAFETY: the caller's promise.
    let name = unsafe { CStr::from_ptr(name as *const c_char) }.to_bytes();
    if name.starts_with(b"TVNord") {
        1 + usize::from(name.windows(4).any(|part| part == b"Bold"))
    } else if name.starts_with(b"Fixed") {
        3
    } else {
        0
    }
}

fn pixels(size: i32, scale: f32) -> f32 {
    let scale = if scale.is_finite() {
        scale.clamp(0.25, 8.0)
    } else {
        1.0
    };
    (size as f32 * scale).clamp(5.0, 250.0)
}

fn key(letter: u16, size: i32, scale: f32, face: usize) -> u64 {
    u64::from(letter)
        | u64::from(size as u16) << 16
        | (face as u64) << 32
        | ((pixels(size, scale) * 32.0) as u64) << 36
}

/// # Safety
/// `out` is null or has room for a [`Glyph`]; `font` as for [`face`].
pub(crate) unsafe fn letter(
    text: &Mutex<Text>,
    letter: u16,
    out: *mut u8,
    size: i32,
    scale: f32,
    font: u64,
) -> bool {
    // SAFETY: the caller's promise.
    let face = unsafe { face(font) };
    let Some(glyph) = lock(text).draw(letter, size, scale, face) else {
        return false;
    };
    if !out.is_null() {
        // SAFETY: the caller's promise.
        unsafe { out.cast::<Glyph>().write_unaligned(glyph) };
    }
    true
}

/// # Safety
/// `font` as for [`face`].
pub(crate) unsafe fn has(
    text: &Mutex<Text>,
    letter: u16,
    size: i32,
    scale: f32,
    font: u64,
) -> bool {
    // SAFETY: the caller's promise.
    let key = key(letter, size, scale, unsafe { face(font) });
    lock(text).glyphs.contains_key(&key)
}

/// # Safety
/// `font` as for [`face`]; `icon.pixels` is null or has `height` rows, `pitch` bytes apart.
pub(crate) unsafe fn icon(
    text: &Mutex<Text>,
    letter: u16,
    size: i32,
    scale: f32,
    font: u64,
    icon: Icon,
) -> bool {
    let (w, h) = (icon.width, icon.height);
    if icon.pixels.is_null()
        || !(1..=1020).contains(&w)
        || !(1..=1020).contains(&h)
        || !(w * 4..=65536).contains(&icon.pitch)
    {
        return false;
    }
    // SAFETY: the caller's promise.
    let key = key(letter, size, scale, unsafe { face(font) });
    let mut text = lock(text);
    if text.glyphs.contains_key(&key) {
        return true;
    }
    let mut g = Glyph {
        letter,
        w: w as i16,
        h: h as i16,
        top: icon.ascent as i16,
        advance: w as i16,
        scale,
        valid: 1,
        ..Default::default()
    };
    let Some(page) = text.place(&mut g) else {
        return false;
    };
    for row in 0..h as usize {
        let at = (g.y as usize + row) * SIDE + g.x as usize;
        let to = &mut page.pixels[at..at + w as usize];
        // SAFETY: the caller's promise, and `to` has `w` pixels of four bytes.
        unsafe {
            icon.pixels
                .add(row * icon.pitch as usize)
                .copy_to_nonoverlapping(to.as_mut_ptr().cast(), 4 * w as usize);
        }
    }
    text.glyphs.insert(key, g);
    true
}

/// Above and below the line.
///
/// # Safety
/// `font` as for [`face`].
pub(crate) unsafe fn heights(text: &Mutex<Text>, size: i32, scale: f32, font: u64) -> (u16, u16) {
    // SAFETY: the caller's promise.
    let face = unsafe { face(font) };
    let text = lock(text);
    let font = &text.faces[face];
    let unit = pixels(size, scale) / font.units_per_em().unwrap_or(1000.0);
    let whole = |v: f32| (v * unit).round().max(1.0) as u16;
    (
        whole(font.ascent_unscaled()),
        whole(-font.descent_unscaled()),
    )
}

// Entries of the Direct3D 11 tables (d3d11.h).
const CREATE_TEXTURE_2D: u64 = 5;
const CREATE_SHADER_RESOURCE_VIEW: u64 = 7;
const UPDATE_SUBRESOURCE: u64 = 48;
const R8G8B8A8_UNORM: u32 = 28;
const BIND_SHADER_RESOURCE: u32 = 8;

/// The view of a page, with every letter drawn so far. 0 if there is no such page.
///
/// The graphics layer may give up the turn, and another thread may then ask for a letter. So the lock is not held
/// while it works.
pub(crate) fn texture(
    text: &Mutex<Text>,
    page: i32,
    engine: Engine<'_>,
    graphics: GraphicsObjects,
) -> u64 {
    let (rows, first, known) = {
        let mut text = lock(text);
        let Some(page) = usize::try_from(page)
            .ok()
            .and_then(|i| text.pages.get_mut(i))
        else {
            return 0;
        };
        // A new texture gets the whole page.
        let (start, end) = match page.texture {
            Some((_, view)) if page.end <= page.start => return view,
            Some(_) => (page.start, page.end),
            None => (0, SIDE),
        };
        (page.start, page.end) = (SIDE, 0);
        let rows = page.pixels[start * SIDE..end * SIDE].to_vec();
        (rows, start as u32, page.texture)
    };
    let side = SIDE as u32;
    if let Some((texture, view)) = known {
        // left, top, front, right, bottom, back
        let area = [0, first, 0, side, first + (rows.len() / SIDE) as u32, 1];
        let context = engine.object(graphics.context);
        let args = [
            texture,
            0,
            area.as_ptr() as u64,
            rows.as_ptr() as u64,
            4 * u64::from(side),
            0,
        ];
        context.method(UPDATE_SUBRESOURCE, &args);
        return view;
    }
    let device = engine.object(graphics.device);
    // Width, height, mip levels, array size, format, samples, sample quality, usage, bind, processor access, other.
    let desc = [
        side,
        side,
        1,
        1,
        R8G8B8A8_UNORM,
        1,
        0,
        0,
        BIND_SHADER_RESOURCE,
        0,
        0,
    ];
    // Address of the pixels, then bytes per row and per slice.
    let data = [rows.as_ptr() as u64, 4 * u64::from(side)];
    let args = [desc.as_ptr() as u64, data.as_ptr() as u64];
    let texture = create(device, CREATE_TEXTURE_2D, &args);
    let view = create(device, CREATE_SHADER_RESOURCE_VIEW, &[texture, 0]);
    publish(text, page as usize, texture, view, |object| {
        // IUnknown::Release is slot 2 on both Direct3D objects.
        engine.object(object).method(2, &[]);
    })
}

fn publish(
    text: &Mutex<Text>,
    page: usize,
    texture: u64,
    view: u64,
    mut release: impl FnMut(u64),
) -> u64 {
    let mut text = lock(text);
    let entry = &mut text.pages[page];
    if let Some((_, existing)) = entry.texture {
        // Another upload won while graphics had the turn. Its snapshot may
        // predate ours. Refresh on the next request without losing dirty rows.
        entry.start = 0;
        entry.end = SIDE;
        drop(text);
        release(view);
        release(texture);
        return existing;
    }
    entry.texture = Some((texture, view));
    view
}

/// Calls one of the device's `Create` functions, whose last argument is the place for the new object.
fn create(device: Object<'_>, slot: u64, args: &[u64; 2]) -> u64 {
    let mut made = 0u64;
    let result = device.method(slot, &[args[0], args[1], &raw mut made as u64]) as i32;
    if result < 0 || made == 0 {
        loud_stop(&format!(
            "no texture for the letters: ID3D11Device entry {slot} answered {result:#x}"
        ));
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of macOS's own fonts, four times.
    fn text() -> Mutex<Text> {
        let folder = std::env::temp_dir().join(format!(
            "hn-mcc-fonts-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(Text::open(&folder).is_err(), "no fonts there");
        for name in FONTS {
            let to = folder.join(name).with_extension("ttf");
            std::fs::copy("/System/Library/Fonts/Supplemental/Arial.ttf", to).unwrap();
        }
        let text = Text::open(&folder);
        std::fs::remove_dir_all(&folder).unwrap();
        Mutex::new(text.unwrap())
    }

    #[test]
    fn raced_page_releases_only_the_duplicate_pair_outside_the_lock() {
        let text = text();
        lock(&text).pages.push(Page::new());
        let mut released = Vec::new();
        let mut release = |object| {
            assert!(text.try_lock().is_ok());
            released.push(object);
        };
        assert_eq!(publish(&text, 0, 10, 11, &mut release), 11);
        assert_eq!(publish(&text, 0, 12, 13, &mut release), 11);
        assert_eq!(released, [13, 12]);
        assert_eq!(lock(&text).pages[0].texture, Some((10, 11)));
    }

    #[test]
    fn letters_are_drawn_once_and_do_not_touch() {
        let text = text();
        let mut seen: Vec<Glyph> = Vec::new();
        for c in 'A'..='Z' {
            let mut out = [0u8; 26];
            // SAFETY: room for one letter; 0 is not a name.
            unsafe {
                assert!(!has(&text, c as u16, 24, 1.0, 0));
                assert!(letter(&text, c as u16, out.as_mut_ptr(), 24, 1.0, 0));
                assert!(has(&text, c as u16, 24, 1.0, 0));
                assert!(letter(&text, c as u16, std::ptr::null_mut(), 24, 1.0, 0));
                seen.push(out.as_ptr().cast::<Glyph>().read_unaligned());
            }
        }
        let text = lock(&text);
        assert_eq!((text.glyphs.len(), text.pages.len()), (26, 1));
        for (i, a) in seen.iter().enumerate() {
            let (ax, ay, aw, ah) = ({ a.x }, { a.y }, { a.w }, { a.h });
            assert!(aw > 0 && ah > 10 && { a.advance } > 0 && a.valid == 1);
            let ink = (0..ah as usize).any(|row| {
                let at = (ay as usize + row) * SIDE + ax as usize;
                text.pages[0].pixels[at..at + aw as usize]
                    .iter()
                    .any(|p| p >> 24 == 255)
            });
            assert!(ink, "letter {i} is empty");
            for b in &seen[..i] {
                let apart = ax + aw < b.x || b.x + b.w < ax || ay + ah < b.y || b.y + b.h < ay;
                assert!(apart, "two letters touch");
            }
        }
    }

    #[test]
    fn icons_keep_their_pixels_and_odd_sizes_are_refused() {
        let text = text();
        let pixels: Vec<u32> = (0..12).map(|n| 0x0101_0101 * n).collect();
        let picture = |width, pitch| Icon {
            width,
            height: 3,
            ascent: 2,
            pixels: pixels.as_ptr().cast(),
            pitch,
        };
        // SAFETY: three rows of four pixels; 0 is not a name.
        unsafe {
            assert!(!letter(&text, 0xe001, std::ptr::null_mut(), 24, 1.0, 0));
            assert!(!icon(&text, 0xe001, 24, 1.0, 0, picture(0, 16)));
            assert!(!icon(&text, 0xe001, 24, 1.0, 0, picture(4, 12)));
            assert!(icon(&text, 0xe001, 24, 1.0, 0, picture(3, 16)));
            assert!(letter(&text, 0xe001, std::ptr::null_mut(), 24, 1.0, 0));
        }
        let page = &lock(&text).pages[0];
        assert_eq!(page.pixels[2 * SIDE + 1..][..3], pixels[4..7]);
    }

    #[test]
    fn names_of_fonts() {
        for (name, want) in [
            (c"TVNord-Black", 1),
            (c"TVNord-CondensedBold", 2),
            (c"FixedSys", 3),
            (c"Other", 0),
        ] {
            // SAFETY: C strings.
            assert_eq!(unsafe { face(name.as_ptr() as u64) }, want);
        }
        // SAFETY: not a name.
        assert_eq!(unsafe { face(7) }, 0);
    }
}

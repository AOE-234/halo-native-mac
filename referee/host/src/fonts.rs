//! HUD text is rasterized from the provided fonts. Icons come from each
//! game as colored pixel rows. The atlas uploads only the changed scan lines.
use crate::{Ptr, game, options::read_asset};
use ab_glyph::{Font, FontVec};
use std::{
    collections::HashMap,
    ffi::{CStr, c_char},
    ptr::null_mut,
    sync::{Mutex, OnceLock},
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::Interface,
};
const SIDE: usize = 1024;
#[derive(Default, Copy, Clone)]
#[repr(C, packed)]
pub struct Glyph {
    ch: u16,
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
    index: u8,
    valid: u8,
}
const _: () = assert!(size_of::<Glyph>() == 26 && std::mem::offset_of!(Glyph, index) == 24);
struct Page {
    pixels: Vec<u32>,
    x: usize,
    y: usize,
    line: usize,
    start: usize,
    end: usize,
    gpu: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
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
            gpu: None,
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
    fn view(&mut self) -> windows::core::Result<Ptr> {
        let display = &game().screen;
        let width = SIDE as u32;
        unsafe {
            if let Some((tex, _)) = &self.gpu {
                if self.end > self.start {
                    let area = D3D11_BOX {
                        left: 0,
                        top: self.start as u32,
                        front: 0,
                        right: width,
                        bottom: self.end as u32,
                        back: 1,
                    };
                    display.ctx.UpdateSubresource(
                        tex,
                        0,
                        Some(&area),
                        self.pixels.as_ptr().add(SIDE * self.start).cast(),
                        width * 4,
                        0,
                    );
                }
            } else {
                let d = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: width,
                    MipLevels: 1,
                    ArraySize: 1,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                };
                let init = D3D11_SUBRESOURCE_DATA {
                    pSysMem: self.pixels.as_ptr().cast(),
                    SysMemPitch: width * 4,
                    SysMemSlicePitch: 0,
                };
                let mut tex = None;
                display
                    .dev
                    .CreateTexture2D(&d, Some(&init), Some(&mut tex))?;
                let mut srv = None;
                let tex = tex.unwrap();
                display
                    .dev
                    .CreateShaderResourceView(&tex, None, Some(&mut srv))?;
                self.gpu = Some((tex, srv.unwrap()));
            }
        }
        self.start = SIDE;
        self.end = 0;
        Ok(self.gpu.as_ref().unwrap().1.as_raw())
    }
}
#[derive(Default)]
struct Atlas {
    pages: Vec<Page>,
    glyphs: HashMap<u64, Glyph>,
}
impl Atlas {
    fn page(&mut self, g: &mut Glyph) -> Option<&mut Page> {
        if !self.pages.last_mut().is_some_and(|last| last.fit(g)) {
            if self.pages.len() >= 24 {
                return None;
            }
            let mut page = Page::new();
            if !page.fit(g) {
                return None;
            }
            self.pages.push(page);
            note!("HUD texture {}", self.pages.len());
        }
        g.index = (self.pages.len() - 1) as u8;
        self.pages.last_mut()
    }
}
static FACES: OnceLock<[FontVec; 4]> = OnceLock::new();
static ATLAS: OnceLock<Mutex<Atlas>> = OnceLock::new();
pub fn init() {
    FACES.get_or_init(|| {
        ["Eurostile", "TVNord", "TVNordBold", "Mono"].map(|name| {
            FontVec::try_from_vec(read_asset(&format!(r"C:\Couch\Fonts\{name}.ttf")))
                .unwrap_or_else(|_| fail!(40, "Invalid font {name}"))
        })
    });
    ATLAS.get_or_init(Mutex::default);
}
fn face(name: *const c_char) -> usize {
    if (name as usize) < 65536 {
        return 0;
    }
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
    if bytes.starts_with(b"TVNord") {
        if bytes.windows(4).any(|s| s == b"Bold") {
            2
        } else {
            1
        }
    } else if bytes.starts_with(b"Fixed") {
        3
    } else {
        0
    }
}
fn pixels(n: i32, scale: f32) -> f32 {
    let scale = if scale.is_finite() {
        scale.clamp(0.25, 8.0)
    } else {
        1.0
    };
    (n as f32 * scale).clamp(5.0, 250.0)
}
fn key(ch: u16, n: i32, scale: f32, face: usize) -> u64 {
    u64::from(ch)
        | u64::from(n as u16) << 16
        | (face as u64) << 32
        | ((pixels(n, scale) * 32.0) as u64) << 36
}
pub extern "system" fn letter(
    _: Ptr,
    ch: u16,
    out: *mut Glyph,
    n: i32,
    scale: f32,
    name: *const c_char,
) -> u8 {
    let mut atlas = ATLAS.get().unwrap().lock().unwrap();
    let f = face(name);
    let k = key(ch, n, scale, f);
    let glyph = if let Some(g) = atlas.glyphs.get(&k) {
        *g
    } else {
        if (0xe000..=0xf8ff).contains(&ch) {
            return 0;
        }
        let c = char::from_u32(u32::from(ch)).unwrap_or(char::REPLACEMENT_CHARACTER);
        let faces = FACES.get().unwrap();
        let mut font = &faces[f];
        let mut id = font.glyph_id(c);
        if id.0 == 0 {
            font = &faces[0];
            id = font.glyph_id(c);
        }
        let unit = pixels(n, scale) / font.units_per_em().unwrap_or(1000.0);
        let mut g = Glyph {
            ch,
            advance: (font.h_advance_unscaled(id) * unit).round() as i16,
            scale,
            valid: 1,
            ..Default::default()
        };
        let shape = font.outline_glyph(id.with_scale(unit * font.height_unscaled()));
        if let Some(ref outline) = shape {
            let rect = outline.px_bounds();
            g.w = rect.width() as i16;
            g.h = rect.height() as i16;
            g.left = rect.min.x as i16;
            g.top = (-rect.min.y) as i16;
        }
        if g.w < 0 || g.w > 900 || g.h < 0 || g.h > 900 {
            return 0;
        }
        let Some(p) = atlas.page(&mut g) else {
            return 0;
        };
        let (x0, y0, w, h) = (g.x as usize, g.y as usize, g.w as u32, g.h as u32);
        if let Some(outline) = shape.filter(|_| w != 0 && h != 0) {
            outline.draw(|x, y, coverage| {
                if x < w && y < h {
                    let alpha = (coverage.clamp(0.0, 1.0) * 255.0).round() as u32;
                    p.pixels[(y0 + y as usize) * SIDE + x0 + x as usize] = 0xffffff | (alpha << 24);
                }
            });
        }
        atlas.glyphs.insert(k, g);
        g
    };
    if !out.is_null() {
        unsafe {
            out.write_unaligned(glyph);
        }
    }
    1
}
pub extern "system" fn has(_: Ptr, ch: u16, n: i32, scale: f32, name: *const c_char) -> u8 {
    ATLAS
        .get()
        .unwrap()
        .lock()
        .unwrap()
        .glyphs
        .contains_key(&key(ch, n, scale, face(name))) as u8
}
pub extern "system" fn icon(
    _: Ptr,
    ch: u16,
    n: i32,
    scale: f32,
    name: *const c_char,
    w: i32,
    h: i32,
    ascent: i32,
    data: *const u8,
    pitch: i32,
) -> u8 {
    if data.is_null()
        || !(1..=1020).contains(&w)
        || !(1..=1020).contains(&h)
        || !(w * 4..=65536).contains(&pitch)
    {
        return 0;
    }
    let mut atlas = ATLAS.get().unwrap().lock().unwrap();
    let k = key(ch, n, scale, face(name));
    if atlas.glyphs.contains_key(&k) {
        return 1;
    }
    let mut g = Glyph {
        ch,
        w: w as i16,
        h: h as i16,
        top: ascent as i16,
        advance: w as i16,
        scale,
        valid: 1,
        ..Default::default()
    };
    let Some(p) = atlas.page(&mut g) else {
        return 0;
    };
    for row in 0..h as usize {
        let target = (g.y as usize + row) * SIDE + g.x as usize;
        unsafe {
            data.add(row * pitch as usize)
                .copy_to_nonoverlapping(p.pixels.as_mut_ptr().add(target).cast(), w as usize * 4)
        }
    }
    atlas.glyphs.insert(k, g);
    1
}
pub extern "system" fn metrics(
    _: Ptr,
    n: i32,
    scale: f32,
    name: *const c_char,
    asc: *mut u16,
    desc: *mut u16,
) {
    let font = &FACES.get().unwrap()[face(name)];
    let unit = pixels(n, scale) / font.units_per_em().unwrap_or(1000.0);
    unsafe {
        if !asc.is_null() {
            asc.write_unaligned((font.ascent_unscaled() * unit).round().max(1.0) as u16);
        }
        if !desc.is_null() {
            desc.write_unaligned((-font.descent_unscaled() * unit).round().max(1.0) as u16);
        }
    }
}
pub extern "system" fn texture(_: Ptr, index: i32) -> Ptr {
    let mut atlas = ATLAS.get().unwrap().lock().unwrap();
    let Some(page) = atlas.pages.get_mut(index as usize) else {
        return null_mut();
    };
    page.view()
        .unwrap_or_else(|e| fail!(22, "HUD texture unavailable ({e})"))
}

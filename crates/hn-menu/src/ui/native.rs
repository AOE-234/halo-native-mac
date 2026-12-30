//! All native graphics calls live here. No view/window globals or event loop
//! are needed. The caller supplies a flipped AppKit graphics context.
use super::{Board, BoardScale, Rect, draw::Canvas};
use crate::{Desk, Room};
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_app_kit::*;
use objc2_core_foundation::{CFRetained, CGAffineTransform, CGPoint, CGSize};
use objc2_core_graphics::{CGAffineTransformInvert, CGContext, CGLayer};
use objc2_core_text::{CTFontManagerRegisterFontsForURL, CTFontManagerScope};
use objc2_foundation::{
    NSAffineTransform, NSArray, NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
};

pub struct Artwork {
    pub directory: PathBuf,
    pub names: HashMap<String, String>,
    images: RefCell<super::sources::Sources>,
    interpolation: Retained<NSDictionary<NSImageHintKey, AnyObject>>,
    backdrop: RefCell<Vec<Backdrop>>,
    pub(super) layered: bool,
    pub(super) loading_bar: bool,
    prepared: Option<super::prepare::Prepared>,
    sheets: Option<super::sheets::Sheets>,
}
/// The finished background of a page for one view size, in the window's own pixels.
struct Backdrop {
    name: String,
    area: Rect,
    transform: CGAffineTransform,
    layer: CFRetained<CGLayer>,
}

impl Artwork {
    /// Load the dispatch table once. Images are loaded and retained on demand,
    /// so browsing all maps doesn't retain the whole collection of 1080p art.
    pub fn new(resources: &Path) -> Result<Self, String> {
        let directory = resources.join("Assets");
        let index = directory.join("art.json");
        let bytes = std::fs::read(&index).map_err(|e| format!("{}: {e}", index.display()))?;
        let mut names: HashMap<String, String> =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", index.display()))?;
        // The original menu fixture used by the page tests predates the controller photos.
        let pads = resources.join("Controllers");
        if pads.is_dir() {
            for file in std::fs::read_dir(&pads).map_err(|e| e.to_string())? {
                let path = file.map_err(|e| e.to_string())?.path();
                if path.extension().is_some_and(|e| e == "png")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                {
                    names.insert(stem.to_string(), format!("../Controllers/{stem}.png"));
                }
            }
        }
        for name in ["BlenderThick", "Eurostile"] {
            let path = resources.join("Fonts").join(format!("{name}.ttf"));
            if let Some(url) = NSURL::from_file_path(path) {
                // Scope is private to this process. On a duplicate registration
                // we can still use the fonts registered by the first instance.
                // SAFETY: NSURL is toll-free bridged to CFURL; error is optional.
                unsafe {
                    CTFontManagerRegisterFontsForURL(
                        (*url).as_ref(),
                        CTFontManagerScope::Process,
                        std::ptr::null_mut(),
                    )
                };
            }
        }
        let high = NSNumber::numberWithInteger(NSImageInterpolation::High.0 as isize);
        // SAFETY: the AppKit key is a constant NSString. Its value is NSNumber.
        let interpolation = NSDictionary::<NSImageHintKey, AnyObject>::from_slices(
            &[unsafe { NSImageHintInterpolation }],
            &[&high],
        );
        Ok(Self {
            directory,
            names,
            images: RefCell::default(),
            interpolation,
            backdrop: RefCell::default(),
            layered: false,
            loading_bar: false,
            prepared: None,
            sheets: None,
        })
    }

    pub fn prefetch(&mut self, room: &Room, w: usize, h: usize) -> bool {
        if let Some(resources) = self.directory.parent() {
            let sheets = self
                .sheets
                .get_or_insert_with(|| super::sheets::Sheets::new(resources.to_owned()));
            sheets.refresh(room, w, h);
        }
        let pool = self.prepared.get_or_insert_with(|| {
            super::prepare::Prepared::new(self.directory.clone(), self.names.clone())
        });
        pool.refresh(room, w, h, self.images.get_mut(), &self.names)
    }
    pub(super) fn sheet(&self, room: &Room, scale: BoardScale, grid: bool) -> Option<Board> {
        self.sheets.as_ref()?.paint(room, scale, grid)
    }
    pub(super) fn still_room(&self, room: &Room, scale: BoardScale) -> bool {
        self.sheets
            .as_ref()
            .is_some_and(|s| s.still_room(room, scale))
    }
    pub fn prepared_for_map(&self, room: &Room) -> bool {
        if !self.sheets.as_ref().is_some_and(|s| s.ready(room)) {
            return false;
        }
        self.prepared.as_ref().is_some_and(|p| {
            p.get("").is_some()
                && p.get("couch").is_some()
                && room
                    .shown_maps()
                    .iter()
                    .take(12)
                    .filter_map(|&i| room.plan.key_of(i))
                    .all(|id| p.get(&format!("tile {id}")).is_some())
        })
    }
    pub(super) fn release(&mut self) {
        self.backdrop.borrow_mut().clear();
        self.prepared = None;
        self.sheets = None;
        *self.images.get_mut() = Default::default();
    }
    pub(super) fn map_tile(&self, key: &str, rect: Rect) {
        if let Some(image) = self
            .prepared
            .as_ref()
            .and_then(|p| p.get(&format!("tile {key}")))
        {
            let _save = clip(rect, 0.);
            let width = rect.width.max(rect.height * 864. / 390.);
            let height = width * 390. / 864.;
            image.paint(Rect::new(
                rect.mid_x() - width * 0.5,
                rect.mid_y() - height * 0.5,
                width,
                height,
            ));
        } else {
            self.paint_image(key, rect, false, 1., 0.5)
        }
    }
    pub fn image(&self, key: &str) -> Option<Retained<NSImage>> {
        if let Some(image) = self.images.borrow_mut().get(key) {
            return Some(image);
        }
        let file = self.names.get(key)?;
        let pixels = super::sources::decode(&self.directory.join(file))?;
        Some(self.images.borrow_mut().keep(key, pixels))
    }

    /// Paint in view points and return the accessibility and hit targets in
    /// the same coordinate space, including any horizontal or vertical inset.
    pub fn draw(&mut self, room: &Room, width: f64, height: f64) -> Board {
        self.frame(width, height, |art, scale| {
            Canvas::new(room, art, scale).paint()
        })
    }

    pub(super) fn frame(
        &self,
        width: f64,
        height: f64,
        paint: impl FnOnce(&Self, BoardScale) -> Board,
    ) -> Board {
        if width <= 0. || height <= 0. || !width.is_finite() || !height.is_finite() {
            return Board::default();
        }
        let Some(context) = NSGraphicsContext::currentContext() else {
            return Board::default();
        };
        autoreleasepool(|_| {
            let _saved = Saved::new();
            let scale = BoardScale::new(width, height);
            let transform = NSAffineTransform::transform();
            transform.translateXBy_yBy(scale.left, scale.top);
            transform.scaleBy(scale.factor);
            transform.concat();
            context.setImageInterpolation(NSImageInterpolation::High);
            WRITTEN.set(Written::default());
            let mut board = paint(self, scale);
            let written = WRITTEN.take();
            board.cut.extend(written.cut);
            if let Some(s) = written.smallest {
                board.smallest = if board.smallest > 0. {
                    s.min(board.smallest)
                } else {
                    s
                };
            }
            board
        })
    }

    /// The same for the screen before the menu.
    pub(super) fn draw_prepare(&mut self, desk: &Desk, width: f64, height: f64) -> Board {
        self.frame(width, height, |art, scale| {
            Canvas::new(desk.front.room(), art, scale).preparing(&super::setup::Early::new(desk))
        })
    }

    /// Scaling the backdrop takes most of a redraw and gives the same picture
    /// every time. Paint it once per page and view size, then copy it unscaled.
    pub(super) fn paint_backdrop(&self, name: &str, area: Rect, paint: impl Fn()) {
        if let Some(pool) = &self.prepared {
            let key = if name == "controls" { "couch" } else { name };
            if let Some(image) = pool.get(key) {
                image.paint(area);
                return;
            }
            // On a return or a restart the worker may still be catching up.
            // Use the ordinary full-quality backdrop until its replacement arrives.
        }
        let Some(window) = NSGraphicsContext::currentContext() else {
            return;
        };
        let context = window.CGContext();
        let transform = CGContext::user_space_to_device_space_transform(Some(&context));
        let pixels = CGContext::convert_rect_to_device_space(Some(&context), area.ns());
        let origin = CGPoint::new(pixels.origin.x.round(), pixels.origin.y.round());
        let saved = {
            let mut all = self.backdrop.borrow_mut();
            all.iter()
                .position(|b| b.name == name && b.area == area && b.transform == transform)
                .map(|at| all.remove(at))
        };
        let Some(backdrop) = saved.or_else(|| {
            let size = CGSize::new(pixels.size.width.round(), pixels.size.height.round());
            // SAFETY: no auxiliary information is supplied.
            let layer = unsafe { CGLayer::with_context(Some(&context), size, None) }?;
            let target = CGLayer::context(Some(&layer))?;
            CGContext::translate_ctm(Some(&target), -origin.x, -origin.y);
            CGContext::concat_ctm(Some(&target), transform);
            NSGraphicsContext::setCurrentContext(Some(
                &NSGraphicsContext::graphicsContextWithCGContext_flipped(&target, true),
            ));
            paint();
            NSGraphicsContext::setCurrentContext(Some(&window));
            Some(Backdrop {
                name: name.into(),
                area,
                transform,
                layer,
            })
        }) else {
            return paint();
        };
        let _saved = Saved::new();
        CGContext::concat_ctm(Some(&context), CGAffineTransformInvert(transform));
        CGContext::draw_layer_at_point(Some(&context), origin, Some(&backdrop.layer));
        let mut all = self.backdrop.borrow_mut();
        if all.len() >= 4 {
            all.remove(0);
        }
        all.push(backdrop);
    }

    pub(super) fn paint_image(&self, key: &str, rect: Rect, fit: bool, alpha: f64, anchor: f64) {
        if let Some(source) = self.image(key) {
            let _clip = clip(rect, 0.);
            draw_image(&source, rect, fit, alpha, anchor, Some(&self.interpolation));
        }
    }
}

impl Rect {
    pub(super) fn ns(self) -> NSRect {
        NSRect::new(
            NSPoint::new(self.x, self.y),
            NSSize::new(self.width, self.height),
        )
    }
}

#[derive(Clone, Copy)]
pub(super) struct Color(u32, f64);
pub(super) const fn rgb(code: u32) -> Color {
    Color(code, 1.)
}
pub(super) const TEXT: Color = rgb(0xf3f9ff);
pub(super) const BLUE: Color = rgb(0x9fdcfb);
pub(super) const SECONDARY: Color = rgb(0xb2cade);
pub(super) const MUTED: Color = rgb(0x86a7bf);
pub(super) const AQUA: Color = rgb(0x74deff);
pub(super) const GOLD: Color = rgb(0xffd37a);
pub(super) const INK: Color = rgb(0x03111e);
pub(super) const GREEN: Color = rgb(0x9de2a6);
pub(super) const LINE: Color = Color(0xc2eaff, 0.23);
pub(super) const TILE: Color = Color(0x0b2134, 0.87);
pub(super) const ALERT: Color = rgb(0xff9277);
/// The colours of the lights on the players' controllers.
pub(super) const SEATS: [Color; 4] = {
    const fn seat(player: usize) -> Color {
        let [r, g, b] = hn_input::PLAYER_COLORS[player];
        rgb((r as u32) << 16 | (g as u32) << 8 | b as u32)
    }
    [seat(0), seat(1), seat(2), seat(3)]
};

impl Color {
    pub(super) fn alpha(self, a: f64) -> Self {
        Self(self.0, a)
    }
    /// Lighter, for writing in it on a dark ground.
    pub(super) fn light(self) -> Self {
        let chan = |n: u32| {
            let v = (self.0 >> n) & 255;
            (v + (255 - v) * 2 / 5) << n
        };
        Self(chan(16) | chan(8) | chan(0), self.1)
    }
    pub(super) fn native(self) -> Retained<NSColor> {
        let chan = |n: u32| ((self.0 >> n) & 255) as f64 / 255.;
        NSColor::colorWithSRGBRed_green_blue_alpha(chan(16), chan(8), chan(0), self.1)
    }
}

/// Scope the clipping path and transform even when an asset is unavailable.
pub(super) struct Saved;
impl Saved {
    pub(super) fn new() -> Self {
        NSGraphicsContext::saveGraphicsState_class();
        Self
    }
}
impl Drop for Saved {
    fn drop(&mut self) {
        NSGraphicsContext::restoreGraphicsState_class()
    }
}
fn path(r: Rect, cut: f64) -> Retained<NSBezierPath> {
    if cut == 0. {
        return NSBezierPath::bezierPathWithRect(r.ns());
    }
    let p = NSBezierPath::bezierPath();
    let c = cut.min(r.height.min(r.width) / 2.);
    p.moveToPoint(NSPoint::new(r.x, r.y));
    p.lineToPoint(NSPoint::new(r.max_x() - c, r.y));
    p.lineToPoint(NSPoint::new(r.max_x(), r.y + c));
    p.lineToPoint(NSPoint::new(r.max_x(), r.max_y()));
    p.lineToPoint(NSPoint::new(r.x + c, r.max_y()));
    p.lineToPoint(NSPoint::new(r.x, r.max_y() - c));
    p.closePath();
    p
}
pub(super) fn fill(r: Rect, color: Color, cut: f64) {
    color.native().setFill();
    if cut == 0.
        && let Some(ctx) = NSGraphicsContext::currentContext()
    {
        CGContext::fill_rect(Some(&ctx.CGContext()), r.ns());
        return;
    }
    path(r, cut).fill()
}
pub(super) fn stroke(r: Rect, color: Color, cut: f64, width: f64) {
    let p = path(r.inset(width * 0.5), cut);
    color.native().setStroke();
    p.setLineWidth(width);
    p.stroke();
}
/// The gold frame on its way to another button, in the view's own points.
pub(super) fn frame(r: Rect) {
    let _saved = Saved::new();
    stroke(r, GOLD, 12., 3.);
}
pub(super) fn line(x: f64, y: f64, length: f64) {
    fill(Rect::new(x, y, length, 1.), LINE, 0.)
}
pub(super) fn dot(x: f64, y: f64, size: f64, color: Color) {
    color.native().setFill();
    NSBezierPath::bezierPathWithOvalInRect(
        Rect::new(x - size / 2., y - size / 2., size, size).ns(),
    )
    .fill();
}
pub(super) fn circle(rect: Rect, color: Color, width: f64) {
    let p = NSBezierPath::bezierPathWithOvalInRect(rect.ns());
    color.native().setStroke();
    p.setLineWidth(width);
    p.stroke()
}
pub(super) fn clip(r: Rect, cut: f64) -> Saved {
    let saved = Saved::new();
    if cut == 0.
        && let Some(ctx) = NSGraphicsContext::currentContext()
    {
        CGContext::clip_to_rect(Some(&ctx.CGContext()), r.ns());
    } else {
        path(r, cut).addClip();
    }
    saved
}
/// From top to bottom.
pub(super) fn gradient(r: Rect, from: Color, to: Color) {
    shade(r, from, to, NSPoint::new(r.x, r.max_y()))
}
/// From left to right.
#[cfg(feature = "lobby-pictures")]
pub(super) fn gradient_across(r: Rect, from: Color, to: Color) {
    shade(r, from, to, NSPoint::new(r.max_x(), r.y))
}
fn shade(r: Rect, from: Color, to: Color, end: NSPoint) {
    let _clip = clip(r, 0.);
    if let Some(g) = NSGradient::initWithStartingColor_endingColor(
        NSGradient::alloc(),
        &from.native(),
        &to.native(),
    ) {
        g.drawFromPoint_toPoint_options(
            NSPoint::new(r.x, r.y),
            end,
            NSGradientDrawingOptions::empty(),
        );
    }
}
pub(super) fn draw_image(
    source: &NSImage,
    r: Rect,
    fit: bool,
    alpha: f64,
    anchor: f64,
    hints: Option<&NSDictionary<NSImageHintKey, AnyObject>>,
) {
    let size = source.size();
    if size.width <= 0. || size.height <= 0. {
        return;
    }
    let x = r.width / size.width;
    let y = r.height / size.height;
    let scale = if fit { x.min(y) } else { x.max(y) };
    let (w, h) = (size.width * scale, size.height * scale);
    let dest = Rect::new(r.mid_x() - w / 2., r.y + (r.height - h) * anchor, w, h);
    // SAFETY: hints contains only an NSNumber interpolation setting, if any.
    unsafe {
        source.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
            dest.ns(),
            Rect::default().ns(),
            NSCompositingOperation::SourceOver,
            alpha,
            true,
            hints,
        )
    }
}

pub(super) fn mac_click(area: Rect) {
    symbol("laptopcomputer", r_mac(area, 0., 0., 0.94, 0.92), BLUE);
    symbol("cursorarrow", r_mac(area, 0.54, 0.26, 0.44, 0.72), TEXT);
}
fn r_mac(area: Rect, x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(
        area.x + x * area.width,
        area.y + y * area.height,
        area.width * w,
        area.height * h,
    )
}
pub(super) fn symbol(name: &str, r: Rect, color: Color) {
    let Some(raw) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        None,
    ) else {
        return;
    };
    // SAFETY: these are immutable AppKit font weight constants.
    let weight = unsafe {
        if name == "checkmark" {
            NSFontWeightBold
        } else {
            NSFontWeightMedium
        }
    };
    let size =
        NSImageSymbolConfiguration::configurationWithPointSize_weight(r.height * 0.83, weight);
    let colors = NSArray::<NSColor>::from_slice(&[&color.native()]);
    let palette = NSImageSymbolConfiguration::configurationWithPaletteColors(&colors);
    let config = size.configurationByApplyingConfiguration(&palette);
    if let Some(icon) = raw.imageWithSymbolConfiguration(&config) {
        draw_image(&icon, r, true, 1., 0.5, None)
    }
}
pub(super) fn chevron(side: isize, r: Rect, color: Color) {
    let p = NSBezierPath::bezierPath();
    let (x, y, d) = (r.mid_x(), r.mid_y(), side as f64);
    p.moveToPoint(NSPoint::new(x - 3. * d, y - 6.));
    p.lineToPoint(NSPoint::new(x + 3. * d, y));
    p.lineToPoint(NSPoint::new(x - 3. * d, y + 6.));
    p.setLineJoinStyle(NSLineJoinStyle::Round);
    p.setLineWidth(2.);
    color.native().setStroke();
    p.stroke();
}

/// The smallest writing on the board. Smaller cannot be read from a couch, so nothing here writes smaller.
pub(super) const SMALLEST: f64 = 22.;

/// What was written since the page was begun.
#[derive(Default)]
struct Written {
    smallest: Option<f64>,
    cut: Vec<String>,
}
thread_local! {
    static WRITTEN: std::cell::Cell<Written> = std::cell::Cell::default();
    /// Making a font takes longer than writing a word with it.
    static FONTS: RefCell<HashMap<(Face, u64), Retained<NSFont>>> = RefCell::default();
}
fn note(size: f64, cut: Option<&str>) {
    let mut w = WRITTEN.take();
    w.smallest = Some(w.smallest.map_or(size, |s| s.min(size)));
    w.cut.extend(cut.map(str::to_owned));
    WRITTEN.set(w);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Bright,
    Heading,
    Small,
    Bold,
}
#[derive(Clone, Copy)]
pub(super) struct Style {
    face: Face,
    size: f64,
    align: NSTextAlignment,
    tracking: f64,
    multi: bool,
    min: Option<f64>,
}
impl Style {
    fn new(face: Face, size: u16) -> Self {
        Self {
            face,
            size: f64::from(size).max(SMALLEST),
            align: NSTextAlignment::Left,
            tracking: 0.,
            multi: false,
            min: None,
        }
    }
    pub(super) fn center(self) -> Self {
        Self {
            align: NSTextAlignment::Center,
            ..self
        }
    }
    pub(super) fn right(self) -> Self {
        Self {
            align: NSTextAlignment::Right,
            ..self
        }
    }
    pub(super) fn spaced(self, tracking: f64) -> Self {
        Self { tracking, ..self }
    }
    pub(super) fn multi(self) -> Self {
        Self {
            multi: true,
            ..self
        }
    }
    pub(super) fn min(self, min: u16) -> Self {
        Self {
            min: Some(f64::from(min).max(SMALLEST)),
            ..self
        }
    }
    fn font(self) -> Retained<NSFont> {
        let key = (self.face, self.size.to_bits());
        let kept = FONTS.with_borrow(|fonts| fonts.get(&key).cloned());
        kept.unwrap_or_else(|| {
            let font = self.new_font();
            FONTS.with_borrow_mut(|fonts| fonts.insert(key, font.clone()));
            font
        })
    }
    fn new_font(self) -> Retained<NSFont> {
        // SAFETY: weights are immutable AppKit constants.
        let medium = unsafe { NSFontWeightMedium };
        let name = match self.face {
            Face::Heading => "BlenderHaloThick-Bold",
            Face::Bright => "EurostileLTPro-Demi",
            Face::Small => return NSFont::systemFontOfSize_weight(self.size, medium),
            Face::Bold => {
                return NSFont::systemFontOfSize_weight(self.size, unsafe { NSFontWeightSemibold });
            }
        };
        NSFont::fontWithName_size(&NSString::from_str(name), self.size)
            .unwrap_or_else(|| NSFont::systemFontOfSize_weight(self.size, medium))
    }
    fn attributes(self, color: Color) -> Retained<NSDictionary<NSString, AnyObject>> {
        let paragraph = NSMutableParagraphStyle::new();
        paragraph.setAlignment(self.align);
        paragraph.setLineBreakMode(if self.multi {
            NSLineBreakMode::ByWordWrapping
        } else {
            NSLineBreakMode::ByTruncatingTail
        });
        if self.multi {
            paragraph.setLineSpacing(2.)
        }
        let font = self.font();
        let ink = color.native();
        let kern = NSNumber::numberWithDouble(self.tracking);
        // SAFETY: these are AppKit's static NSString keys. Each object uses
        // the class required by the corresponding attribute.
        let keys = unsafe {
            [
                NSFontAttributeName,
                NSForegroundColorAttributeName,
                NSKernAttributeName,
                NSParagraphStyleAttributeName,
            ]
        };
        NSDictionary::<NSString, AnyObject>::from_slices(&keys, &[&font, &ink, &kern, &paragraph])
    }
}
pub(super) fn heading(size: u16) -> Style {
    Style::new(Face::Heading, size)
}
pub(super) fn bright(size: u16) -> Style {
    Style::new(Face::Bright, size)
}
pub(super) fn small(size: u16) -> Style {
    Style::new(Face::Small, size)
}
pub(super) fn bold(size: u16) -> Style {
    Style::new(Face::Bold, size)
}
pub(super) fn text_width(text: &str, style: Style) -> f64 {
    let font = style.font();
    let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
        &[unsafe { NSFontAttributeName }],
        &[&font],
    );
    // SAFETY: the font attribute holds an NSFont.
    unsafe { NSString::from_str(text).sizeWithAttributes(Some(&attrs)) }.width
}

pub(super) fn label(text: impl AsRef<str>, rect: Rect, style: Style, color: Color) -> f64 {
    let words = text.as_ref();
    let text = words;
    if text.is_empty() || rect.width <= 0. || rect.height <= 0. {
        return 0.;
    }
    let text = NSString::from_str(text);
    let mut attrs = style.attributes(color);
    let mut size = style.size;
    // SAFETY: the dictionary's types are established by Style::attributes.
    let mut measured = unsafe { text.sizeWithAttributes(Some(&attrs)) };
    if !style.multi
        && let Some(minimum) = style.min
        && measured.width > rect.width
    {
        size = (style.size * rect.width / (measured.width + 2.))
            .floor()
            .max(minimum);
        attrs = Style { size, ..style }.attributes(color);
        measured = unsafe { text.sizeWithAttributes(Some(&attrs)) };
    }
    let bounds = if style.multi {
        rect
    } else {
        let height = measured.height.ceil();
        Rect::new(rect.x, rect.mid_y() - height * 0.5, rect.width, height + 2.)
    };
    let options = NSStringDrawingOptions::UsesLineFragmentOrigin
        | NSStringDrawingOptions::TruncatesLastVisibleLine
        | NSStringDrawingOptions::UsesFontLeading;
    let fits = if style.multi {
        let room = NSSize::new(rect.width, 10_000.);
        // SAFETY: as above.
        let needed = unsafe {
            text.boundingRectWithSize_options_attributes_context(room, options, Some(&attrs), None)
        };
        needed.size.height <= rect.height + 3.
    } else {
        measured.width <= rect.width + 0.5
    };
    note(size, (!fits).then_some(words));
    unsafe {
        text.drawWithRect_options_attributes_context(bounds.ns(), options, Some(&attrs), None)
    };
    measured.width
}
/// A button as it looks on a controller, or a key: `face` is the colour of the four round ones. Gives its width.
/// How wide [`button_sign`] is: round for a letter, longer for a word such as "Bottom".
pub(super) fn sign_width(name: &str) -> f64 {
    (text_width(name, bold(22)).ceil() + 20.).max(38.)
}
pub(super) fn button_sign(name: &str, x: f64, mid: f64, face: Option<Color>) -> f64 {
    let style = bold(22).center();
    let width = sign_width(name);
    let r = Rect::new(x, mid - 19., width, 38.);
    let radius = if width > 40. { 7. } else { 19. };
    let shape = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r.ns(), radius, radius);
    let ground = face.unwrap_or(rgb(0x24415c));
    ground.native().setFill();
    shape.fill();
    ground.light().native().setStroke();
    shape.setLineWidth(1.5);
    shape.stroke();
    // Dark letters on the light colours.
    let bright = face.is_some_and(|c| (c.0 >> 8 & 255) > 150);
    label(name, r, style, if bright { INK } else { TEXT });
    width
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_can_be_written_too_small_for_a_couch() {
        for style in [small(9), bold(14).min(3), heading(30).min(12), bright(1)] {
            assert!(style.size >= SMALLEST && style.min.is_none_or(|m| m >= SMALLEST));
        }
        assert_eq!(heading(84).size, 84.);
    }
    #[test]
    fn a_seat_has_the_colour_of_its_controllers_light() {
        for (seat, [r, g, b]) in SEATS.iter().zip(hn_input::PLAYER_COLORS) {
            assert_eq!(seat.0.to_be_bytes(), [0, r, g, b]);
        }
    }
}

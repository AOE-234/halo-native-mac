//! Bitmap contexts are local to their thread. Only finished, immutable pixels cross threads.
use super::Rect;
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext,
    NSImageInterpolation,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_io_surface::{
    IOSurfaceLockOptions, IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceColorSpace,
    kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth,
};
#[derive(Clone)]
pub(super) struct Image(pub Retained<CGImage>);
// SAFETY: immutable Core Graphics snapshot of an owned pixel buffer. No NSImage, graphics
// context, window or mutation of the pixel storage accompanies it.
unsafe impl Send for Image {}
impl Image {
    /// One immutable, already decoded surface. The caller's context is flipped.
    pub(super) fn paint(&self, r: Rect) {
        let Some(current) = NSGraphicsContext::currentContext() else {
            return;
        };
        let cg = current.CGContext();
        let _saved = super::native::Saved::new();
        CGContext::translate_ctm(Some(&cg), 0., r.y + r.max_y());
        CGContext::scale_ctm(Some(&cg), 1., -1.);
        CGContext::draw_image(Some(&cg), r.ns(), Some(&self.0));
    }
}
struct Restore(Option<Retained<NSGraphicsContext>>);
impl Drop for Restore {
    fn drop(&mut self) {
        NSGraphicsContext::setCurrentContext(self.0.as_deref());
    }
}
fn dimensions(area: Rect, scale: f64) -> Option<(usize, usize)> {
    let w = (area.width * scale).ceil() as isize;
    let h = (area.height * scale).ceil() as isize;
    if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
        return None;
    }
    Some((w as usize, h as usize))
}
pub(super) fn raster(area: Rect, scale: f64, paint: impl FnOnce()) -> Option<Image> {
    let (w, h) = dimensions(area, scale)?;
    let (w, h) = (w as isize, h as isize);
    // SAFETY: AppKit allocates this tightly packed RGBA buffer. Its dimensions are bounded above.
    let bits = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
        NSBitmapImageRep::alloc(),std::ptr::null_mut(),w,h,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::empty(),w*4,32)
    }?;
    let cg = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bits)?.CGContext();
    draw(&cg, area, w as usize, h as usize, paint);
    bits.CGImage().map(Image)
}
fn draw(cg: &CGContext, area: Rect, w: usize, h: usize, paint: impl FnOnce()) {
    let _restore = Restore(NSGraphicsContext::currentContext());
    let context = NSGraphicsContext::graphicsContextWithCGContext_flipped(cg, true);
    NSGraphicsContext::setCurrentContext(Some(&context));
    context.setImageInterpolation(NSImageInterpolation::High);
    CGContext::translate_ctm(Some(cg), 0., h as f64);
    CGContext::scale_ctm(Some(cg), w as f64 / area.width, -(h as f64) / area.height);
    CGContext::translate_ctm(Some(cg), -area.x, -area.y);
    CGContext::clear_rect(Some(cg), area.ns());
    paint();
    CGContext::flush(Some(cg));
}

// Only the painter can construct a shared texture. There is no mutable
// access to a published surface, nor a pool that might reuse it too soon.
#[derive(Clone)]
pub(super) struct Texture(Storage);
#[derive(Clone)]
enum Storage {
    Shared(CFRetained<IOSurfaceRef>),
    Snapshot(Image),
}
// SAFETY: the write lock and drawing context are gone before publication.
// CALayer and each copy of the frame retain their own reference.
unsafe impl Send for Texture {}

impl Texture {
    pub(super) fn contents(&self) -> &AnyObject {
        // SAFETY: Both IOSurface and CGImage bridge to objects accepted
        // by CALayer.contents and are retained for this borrow.
        unsafe {
            match &self.0 {
                Storage::Shared(s) => &*std::ptr::from_ref(&**s).cast::<AnyObject>(),
                Storage::Snapshot(i) => &*std::ptr::from_ref(&*i.0).cast::<AnyObject>(),
            }
        }
    }

    pub(super) fn photo(image: &Image) -> Self {
        let w = CGImage::width(Some(&image.0));
        let h = CGImage::height(Some(&image.0));
        let area = Rect::new(0., 0., w as f64, h as f64);
        shared(area, w, h, || image.paint(area))
            .unwrap_or_else(|| Self(Storage::Snapshot(image.clone())))
    }
}
pub(super) fn layer_raster(area: Rect, scale: f64, mut paint: impl FnMut()) -> Option<Texture> {
    let (w, h) = dimensions(area, scale)?;
    shared(area, w, h, &mut paint)
        .or_else(|| raster(area, scale, paint).map(|image| Texture(Storage::Snapshot(image))))
}

struct WriteLock<'a>(&'a IOSurfaceRef, &'a mut bool);
impl Drop for WriteLock<'_> {
    fn drop(&mut self) {
        // SAFETY: only constructed for a successful exclusive lock.
        *self.1 = unsafe {
            self.0
                .unlock(IOSurfaceLockOptions::empty(), std::ptr::null_mut())
                == 0
        };
    }
}

fn shared(area: Rect, w: usize, h: usize, paint: impl FnOnce()) -> Option<Texture> {
    if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
        return None;
    }
    // SAFETY: immutable framework constants. Core Animation expects a
    // color space property list and a four-character pixel format code.
    let (space, keys) = unsafe {
        (
            CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?,
            [
                kIOSurfaceWidth,
                kIOSurfaceHeight,
                kIOSurfaceBytesPerElement,
                kIOSurfacePixelFormat,
            ],
        )
    };
    let color = space.property_list()?;
    let values = [w as i32, h as i32, 4, i32::from_be_bytes(*b"BGRA")].map(CFNumber::new_i32);
    let properties = CFDictionary::from_slices(&keys, &values.each_ref().map(|v| &**v));
    // SAFETY: all four entries are CFString to CFNumber, with no global sharing.
    let surface = unsafe { IOSurfaceRef::new(properties.as_opaque()) }?;
    let pitch = surface.bytes_per_row();
    if pitch < w * 4 || pitch.checked_mul(h)? > surface.alloc_size() {
        return None;
    }
    // SAFETY: a fresh private allocation with one writer. No seed requested.
    unsafe {
        surface.set_value(kIOSurfaceColorSpace, &color);
        if surface.lock(IOSurfaceLockOptions::empty(), std::ptr::null_mut()) != 0 {
            return None;
        }
    }
    let mut unlocked = false;
    let guard = WriteLock(&surface, &mut unlocked);
    // Drain AppKit's temporary references to the context before unlocking.
    autoreleasepool(|_| {
        // SAFETY: pitch and extent checked above. Paint in the same RGBA8
        // layout as the old bitmap so blending rounds the same way.
        let cg = unsafe {
            CGBitmapContextCreate(
                surface.base_address().as_ptr(),
                w,
                h,
                8,
                pitch,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
            )
        }?;
        draw(&cg, area, w, h, paint);
        Some(())
    })?;
    // Core Animation expects little-endian BGRA. Exchange red and blue
    // in place on the worker, without a second allocation.
    // SAFETY: the surface is still locked and the context has been released.
    let base = surface.base_address().as_ptr().cast::<u8>();
    for y in 0..h {
        let row = unsafe { std::slice::from_raw_parts_mut(base.add(y * pitch), w * 4) };
        for pixel in row.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2)
        }
    }
    drop(guard);
    unlocked.then_some(Texture(Storage::Shared(surface)))
}

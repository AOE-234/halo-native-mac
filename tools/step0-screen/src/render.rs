//! Drawing one frame, handing it over, and writing down what macOS says happened to it.
use crate::analyze::COLUMNS;
use block2::RcBlock;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSProcessInfo, NSString, ns_string};
use objc2_metal::*;
use objc2_quartz_core::{CAMetalDrawable, CATransaction};
use std::{
    fmt::Write as _,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

pub const WIDTH: usize = 3840;
pub const HEIGHT: usize = 2160;
pub const FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;

pub type Tex = ProtocolObject<dyn MTLTexture>;
pub type Drawable = ProtocolObject<dyn CAMetalDrawable>;

/// Seconds since start-up, the clock `presentedTime` and the graphics times use.
pub fn now() -> f64 {
    objc2_quartz_core::CACurrentMediaTime()
}

/// A time that callbacks on other threads fill in later. Starts as "no answer" (NaN).
pub struct Time(AtomicU64);
impl Default for Time {
    fn default() -> Self {
        Self(AtomicU64::new(f64::NAN.to_bits()))
    }
}
impl Time {
    pub fn set(&self, v: f64) {
        self.0.store(v.to_bits(), Relaxed);
    }
    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Relaxed))
    }
}

#[derive(Default)]
pub struct Slot {
    pub wake: Time,
    pub target: Time,
    pub target_present: Time,
    pub wait_ms: Time,
    pub committed: Time,
    pub gpu_start: Time,
    pub gpu_end: Time,
    pub presented: Time,
    pub drawable: AtomicU64,
}

/// Everything the drawing thread and the callbacks share. All memory is made before the first frame.
pub struct Log {
    pub slots: Vec<Slot>,
    pub next: AtomicU64,
    pub stop: AtomicBool,
    pub gpu_errors: AtomicU64,
    pub wrong_size: AtomicU64,
    pub no_drawable: AtomicU64,
}

impl Log {
    pub fn new(frames: usize) -> Arc<Self> {
        Arc::new(Self {
            slots: (0..frames).map(|_| Slot::default()).collect(),
            next: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            gpu_errors: AtomicU64::new(0),
            wrong_size: AtomicU64::new(0),
            no_drawable: AtomicU64::new(0),
        })
    }
    pub fn drawn(&self) -> usize {
        (self.next.load(Relaxed) as usize).min(self.slots.len())
    }
    pub fn csv(&self, meta: &[(String, String)]) -> String {
        let mut s = String::new();
        for (k, v) in meta {
            let _ = writeln!(s, "# {k}={}", v.replace('\n', " "));
        }
        let _ = writeln!(s, "{COLUMNS}");
        for (i, f) in self.slots[..self.drawn()].iter().enumerate() {
            let _ = writeln!(
                s,
                "{i},{:.9},{:.9},{:.9},{:.4},{:.9},{:.9},{:.9},{:.9},{}",
                f.wake.get(),
                f.target.get(),
                f.target_present.get(),
                f.wait_ms.get(),
                f.committed.get(),
                f.gpu_start.get(),
                f.gpu_end.get(),
                f.presented.get(),
                f.drawable.load(Relaxed)
            );
        }
        s
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Present {
    /// `presentDrawable:` — on screen at the next refresh it can make.
    Plain,
    /// `presentDrawable:afterMinimumDuration:` with one refresh.
    Minimum(f64),
    /// `presentsWithTransaction`: hand over inside a Core Animation transaction.
    Transaction,
}

pub struct Renderer {
    pub device: Retained<ProtocolObject<dyn MTLDevice>>,
    pub queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    pub log: Arc<Log>,
}

// SAFETY: Metal devices, queues and pipelines may be used from any thread, and only one thread draws.
unsafe impl Send for Renderer {}

impl Renderer {
    pub fn new(log: Arc<Log>) -> Result<Self, String> {
        let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        let queue = device.newCommandQueue().ok_or("no command queue")?;
        let library = device
            .newLibraryWithSource_options_error(
                &NSString::from_str(include_str!("shader.metal")),
                None,
            )
            .map_err(|e| format!("shader: {e}"))?;
        let d = MTLRenderPipelineDescriptor::new();
        d.setVertexFunction(library.newFunctionWithName(ns_string!("vs")).as_deref());
        d.setFragmentFunction(library.newFunctionWithName(ns_string!("fs")).as_deref());
        // SAFETY: index 0 always exists.
        unsafe { d.colorAttachments().objectAtIndexedSubscript(0) }.setPixelFormat(FORMAT);
        let pipeline = device
            .newRenderPipelineStateWithDescriptor_error(&d)
            .map_err(|e| format!("pipeline: {e}"))?;
        Ok(Self {
            device,
            queue,
            pipeline,
            log,
        })
    }

    fn encode(
        &self,
        target: &Tex,
        frame: u32,
    ) -> Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        let cb = self.queue.commandBuffer()?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 always exists.
        let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        color.setTexture(Some(target));
        color.setLoadAction(MTLLoadAction::DontCare);
        color.setStoreAction(MTLStoreAction::Store);
        let enc = cb.renderCommandEncoderWithDescriptor(&pass)?;
        enc.setRenderPipelineState(&self.pipeline);
        // SAFETY: the pointer covers the four bytes the shader reads, and Metal copies them now.
        unsafe {
            enc.setFragmentBytes_length_atIndex(NonNull::from(&frame).cast(), 4, 0);
            enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        enc.endEncoding();
        Some(cb)
    }

    /// Draws the next frame into `drawable` and hands it over. False when the log is full.
    pub fn frame(
        &self,
        drawable: &Drawable,
        how: Present,
        wake: f64,
        targets: Option<(f64, f64)>,
        wait_ms: f64,
    ) -> bool {
        let n = self.log.next.load(Relaxed) as usize;
        let Some(slot) = self.log.slots.get(n) else {
            return false;
        };
        let tex = drawable.texture();
        if (tex.width(), tex.height()) != (WIDTH, HEIGHT) {
            self.log.wrong_size.fetch_add(1, Relaxed);
        }
        slot.wake.set(wake);
        slot.wait_ms.set(wait_ms);
        if let Some((a, b)) = targets {
            slot.target.set(a);
            slot.target_present.set(b);
        }
        slot.drawable.store(drawable.drawableID() as u64, Relaxed);
        let Some(cb) = self.encode(&tex, n as u32) else {
            self.log.gpu_errors.fetch_add(1, Relaxed);
            return true;
        };
        let log = self.log.clone();
        let shown = RcBlock::new(move |d: NonNull<ProtocolObject<dyn MTLDrawable>>| {
            // SAFETY: Metal passes a live drawable.
            log.slots[n]
                .presented
                .set(unsafe { d.as_ref() }.presentedTime());
        });
        let log = self.log.clone();
        let done = RcBlock::new(move |cb: NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
            // SAFETY: Metal passes a live command buffer.
            let cb = unsafe { cb.as_ref() };
            if cb.status() != MTLCommandBufferStatus::Completed {
                log.gpu_errors.fetch_add(1, Relaxed);
            }
            log.slots[n].gpu_start.set(cb.GPUStartTime());
            log.slots[n].gpu_end.set(cb.GPUEndTime());
        });
        // SAFETY: both blocks are valid, and Metal copies them.
        unsafe {
            drawable.addPresentedHandler(RcBlock::as_ptr(&shown));
            cb.addCompletedHandler(RcBlock::as_ptr(&done));
        }
        match how {
            Present::Plain => cb.presentDrawable(drawable.as_ref()),
            Present::Minimum(s) => cb.presentDrawable_afterMinimumDuration(drawable.as_ref(), s),
            Present::Transaction => CATransaction::begin(),
        }
        slot.committed.set(now());
        cb.commit();
        if how == Present::Transaction {
            cb.waitUntilScheduled();
            drawable.present();
            CATransaction::commit();
        }
        self.log.next.store(n as u64 + 1, Relaxed);
        true
    }

    /// Draws `count` frames into an ordinary texture and reads each one's number back out of the picture.
    pub fn offscreen(&self, count: u32) -> Result<(), String> {
        // SAFETY: a plain 2D size.
        let d = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                FORMAT, WIDTH, HEIGHT, false,
            )
        };
        d.setUsage(MTLTextureUsage::RenderTarget);
        d.setStorageMode(MTLStorageMode::Shared);
        let tex = self
            .device
            .newTextureWithDescriptor(&d)
            .ok_or("no texture")?;
        let mut pixels = vec![0u8; WIDTH * HEIGHT * 4];
        let mut before = Vec::new();
        for i in 0..count {
            // Also high bits, which a short run would never reach.
            let number = i | (i.wrapping_mul(0x9E37_79B9) & 0xFFFF_0000);
            let cb = self.encode(&tex, number).ok_or("no command buffer")?;
            cb.commit();
            cb.waitUntilCompleted();
            if let Some(e) = cb.error() {
                return Err(format!("frame {i}: {e}"));
            }
            let region = MTLRegion {
                origin: MTLOrigin { x: 0, y: 0, z: 0 },
                size: MTLSize {
                    width: WIDTH,
                    height: HEIGHT,
                    depth: 1,
                },
            };
            // SAFETY: the buffer holds the whole picture.
            unsafe {
                tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                    NonNull::new(pixels.as_mut_ptr()).unwrap().cast(),
                    WIDTH * 4,
                    region,
                    0,
                );
            }
            let read = (0..32).fold(0u32, |v, bit| {
                v | (u32::from(pixels[(32 * WIDTH + bit * 64 + 32) * 4] > 127) << bit)
            });
            if read != number {
                return Err(format!("frame {number:#x} reads back as {read:#x}"));
            }
            if pixels == before {
                return Err(format!("frame {i} is the same picture as the one before"));
            }
            before.clone_from(&pixels);
        }
        Ok(())
    }

    /// One picture as a PPM file, to look at.
    pub fn picture(&self, number: u32, path: &str) -> Result<(), String> {
        // SAFETY: a plain 2D size.
        let d = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                FORMAT, WIDTH, HEIGHT, false,
            )
        };
        d.setUsage(MTLTextureUsage::RenderTarget);
        d.setStorageMode(MTLStorageMode::Shared);
        let tex = self
            .device
            .newTextureWithDescriptor(&d)
            .ok_or("no texture")?;
        let cb = self.encode(&tex, number).ok_or("no command buffer")?;
        cb.commit();
        cb.waitUntilCompleted();
        let mut px = vec![0u8; WIDTH * HEIGHT * 4];
        let region = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width: WIDTH,
                height: HEIGHT,
                depth: 1,
            },
        };
        // SAFETY: the buffer holds the whole picture.
        unsafe {
            tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new(px.as_mut_ptr()).unwrap().cast(),
                WIDTH * 4,
                region,
                0,
            )
        };
        let mut out = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
        out.extend(
            px.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[2], p[1], p[0]]),
        );
        std::fs::write(path, out).map_err(|e| e.to_string())
    }
}

pub fn system() -> String {
    NSProcessInfo::processInfo()
        .operatingSystemVersionString()
        .to_string()
}

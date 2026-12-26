//! One Metal 4 queue, and the only two ways to record work for it: a render pass and a list of copies. Both ask the
//! [`ShapeList`] first, with what our own objects remember about themselves, before any Metal call.
use crate::{
    Device, Res, say,
    shapes::{Allowed, CopyShape, Depth, Format, Load, Shape, ShapeList, Store, Use},
};
use block2::RcBlock;
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_foundation::NSRange;
use objc2_metal::*;
use std::{
    ptr::NonNull,
    sync::mpsc::{Receiver, Sender, channel},
    time::Duration,
};

pub type Encoder = Obj<dyn MTL4RenderCommandEncoder>;

pub fn size(width: usize, height: usize, depth: usize) -> MTLSize {
    MTLSize {
        width,
        height,
        depth,
    }
}

/// A buffer the processor and the GPU both see.
pub struct Buffer {
    pub raw: Retained<Obj<dyn MTLBuffer>>,
    pub len: usize,
}

impl Buffer {
    /// Filled with `bytes`, then zeros up to `at_least`.
    pub fn new(device: &Device, bytes: &[u8], at_least: usize) -> Res<Self> {
        let len = bytes.len().max(at_least).max(16);
        let raw = device
            .newBufferWithLength_options(len, MTLResourceOptions::StorageModeShared)
            .ok_or_else(|| format!("no buffer of {len} bytes"))?;
        // SAFETY: the buffer holds at least `bytes.len()` bytes and nothing else uses it yet. A new one is all zeros.
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                raw.contents().as_ptr().cast(),
                bytes.len(),
            );
        }
        Ok(Self { raw, len })
    }

    /// Call it after [`Gpu::run`] has returned: until then the GPU may be writing.
    pub fn read(&self) -> Vec<u8> {
        // SAFETY: `len` bytes were asked for, and `run` waits for the GPU.
        unsafe { std::slice::from_raw_parts(self.raw.contents().as_ptr().cast::<u8>(), self.len) }
            .to_vec()
    }
}

/// How to make a texture. [`plain`](Self::plain) is one level of one slice.
#[derive(Clone, Copy, Debug)]
pub struct TextureShape {
    pub format: Format,
    pub width: usize,
    pub height: usize,
    pub levels: usize,
    pub slices: usize,
    pub samples: u32,
    pub usage: MTLTextureUsage,
}

impl TextureShape {
    pub fn plain(format: Format, width: usize, height: usize) -> Self {
        let usage = MTLTextureUsage::ShaderRead;
        Self {
            format,
            width,
            height,
            levels: 1,
            slices: 1,
            samples: 1,
            usage,
        }
    }
    pub fn target(self) -> Self {
        Self {
            usage: self.usage | MTLTextureUsage::RenderTarget,
            ..self
        }
    }
}

/// A texture that remembers what the shape list wants to know.
pub struct Texture {
    pub raw: Retained<Obj<dyn MTLTexture>>,
    pub shape: TextureShape,
}

impl Texture {
    pub fn new(device: &Device, s: TextureShape) -> Res<Self> {
        let d = MTLTextureDescriptor::new();
        d.setTextureType(match (s.samples, s.slices) {
            (1, 1) => MTLTextureType::Type2D,
            (1, _) => MTLTextureType::Type2DArray,
            (_, 1) => MTLTextureType::Type2DMultisample,
            _ => return Err("an array of textures with several samples".into()),
        });
        d.setPixelFormat(s.format.into());
        d.setStorageMode(MTLStorageMode::Private);
        d.setUsage(s.usage);
        if !device.supportsTextureSampleCount(s.samples as usize) {
            return Err(format!(
                "this GPU has no textures with {} samples",
                s.samples
            ));
        }
        // SAFETY: a size Metal cannot make comes back as no texture; the sample count was asked about.
        unsafe {
            d.setWidth(s.width);
            d.setHeight(s.height);
            d.setMipmapLevelCount(s.levels);
            d.setArrayLength(s.slices);
            d.setSampleCount(s.samples as usize);
        }
        let raw = device
            .newTextureWithDescriptor(&d)
            .ok_or_else(|| format!("no texture for {s:?}"))?;
        Ok(Self { raw, shape: s })
    }
}

/// One level of one slice of a texture.
#[derive(Clone, Copy)]
pub struct Part<'a> {
    pub texture: &'a Texture,
    pub level: usize,
    pub slice: usize,
}

impl<'a> From<&'a Texture> for Part<'a> {
    fn from(texture: &'a Texture) -> Self {
        Self {
            texture,
            level: 0,
            slice: 0,
        }
    }
}

/// A render pass. The values to clear to only count where the use says [`Load::Clear`].
#[derive(Default)]
pub struct Pass<'a> {
    pub colors: Vec<Option<(Part<'a>, Use, [f64; 4])>>,
    /// The use has a stencil exactly if the texture's format has one.
    pub depth: Option<(Part<'a>, Depth, f64, u32)>,
    /// Resolves the only colour target into this one.
    pub resolve: Option<Part<'a>>,
}

impl Pass<'_> {
    /// What the list is asked for. Taken from our own notes, not from Metal.
    pub fn shape(&self) -> Res<Shape> {
        let parts = self.colors.iter().flatten().map(|c| c.0);
        let mut samples = parts
            .chain(self.depth.map(|d| d.0))
            .map(|p| p.texture.shape.samples);
        let first = samples.next().ok_or("a pass without targets")?;
        if samples.any(|s| s != first) {
            return Err("a pass whose targets have different sample counts".into());
        }
        if let Some(to) = self.resolve {
            let [Some((from, (Load::Keep, Store::Keep), _))] = self.colors[..] else {
                return Err("a resolve of something other than one kept colour target".into());
            };
            let format = from.texture.shape.format;
            if self.depth.is_some()
                || to.texture.shape.format != format
                || to.texture.shape.samples != 1
            {
                return Err("a resolve with depth, or into another format".into());
            }
            return Ok(Shape::Resolve {
                format,
                samples: first,
            });
        }
        if self
            .depth
            .is_some_and(|d| d.0.texture.shape.format != d.1.format())
        {
            return Err("a depth target of another format".into());
        }
        let used = self
            .colors
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i + 1);
        Ok(Shape::Render {
            colors: self.colors[..used]
                .iter()
                .map(|c| c.map(|(p, u, _)| (p.texture.shape.format, u)))
                .collect(),
            depth: self.depth.map(|d| d.1),
            samples: first,
        })
    }

    fn descriptor(&self) -> Retained<MTL4RenderPassDescriptor> {
        let d = MTL4RenderPassDescriptor::new();
        let attach = |a: &MTLRenderPassAttachmentDescriptor, p: Part, (l, s): Use| {
            a.setTexture(Some(&p.texture.raw));
            a.setLevel(p.level);
            a.setSlice(p.slice);
            a.setLoadAction(match l {
                Load::Keep => MTLLoadAction::Load,
                Load::Clear => MTLLoadAction::Clear,
                Load::DontCare => MTLLoadAction::DontCare,
            });
            a.setStoreAction(match s {
                Store::Keep => MTLStoreAction::Store,
                Store::DontCare => MTLStoreAction::DontCare,
            });
        };
        let all = d.colorAttachments();
        for (i, (part, how, [red, green, blue, alpha])) in self
            .colors
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.map(|c| (i, c)))
        {
            // SAFETY: Direct3D has 8 targets, and the list has no shape with more.
            let a = unsafe { all.objectAtIndexedSubscript(i) };
            attach(&a, part, how);
            a.setClearColor(MTLClearColor {
                red,
                green,
                blue,
                alpha,
            });
            if let Some(to) = self.resolve {
                a.setResolveTexture(Some(&to.texture.raw));
                a.setResolveLevel(to.level);
                a.setResolveSlice(to.slice);
                a.setStoreAction(MTLStoreAction::StoreAndMultisampleResolve);
            }
        }
        if let Some((part, how, clear, clear_stencil)) = self.depth {
            let a = d.depthAttachment();
            let (Depth::WithStencil(depth, _) | Depth::Alone(depth)) = how;
            attach(&a, part, depth);
            a.setClearDepth(clear);
            if let Depth::WithStencil(_, stencil) = how {
                let a = d.stencilAttachment();
                attach(&a, part, stencil);
                a.setClearStencil(clear_stencil);
            }
        }
        d
    }
}

/// How a level lies in a buffer.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
    pub row: usize,
    pub image: usize,
    pub size: MTLSize,
    /// Which plane of a depth texture; `None` for all others.
    pub plane: MTLBlitOption,
}

pub enum Copy<'a> {
    Fill(&'a Buffer, u8),
    Buffers {
        from: &'a Buffer,
        to: &'a Buffer,
        /// Where the bytes are in `from`, and where they go in `to`.
        at: (usize, usize),
        len: usize,
    },
    ToTexture {
        from: &'a Buffer,
        offset: usize,
        to: Part<'a>,
        rows: Rows,
    },
    ToBuffer {
        from: Part<'a>,
        to: &'a Buffer,
        offset: usize,
        rows: Rows,
    },
    Textures {
        from: Part<'a>,
        to: Part<'a>,
        size: MTLSize,
    },
    Mipmaps(&'a Texture),
}

impl Copy<'_> {
    pub fn shape(&self) -> Shape {
        Shape::Copy(match self {
            Self::Fill(..) => CopyShape::FillBuffer,
            Self::Buffers { .. } => CopyShape::BufferToBuffer,
            Self::ToTexture { to, .. } => CopyShape::BufferToTexture(to.texture.shape.format),
            Self::ToBuffer { from, .. } => CopyShape::TextureToBuffer(from.texture.shape.format),
            Self::Textures { from, .. } => CopyShape::TextureToTexture(from.texture.shape.format),
            Self::Mipmaps(t) => CopyShape::Mipmaps(t.shape.format),
        })
    }

    /// # Safety
    /// Every range lies inside its resource.
    unsafe fn encode(&self, e: &Obj<dyn MTL4ComputeCommandEncoder>) {
        let zero = MTLOrigin { x: 0, y: 0, z: 0 };
        // SAFETY: the caller's promise.
        unsafe {
            match self {
                Self::Fill(b, value) => e.fillBuffer_range_value(&b.raw, NSRange::new(0, b.len), *value),
                Self::Buffers { from, to, at, len } => {
                    e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(&from.raw, at.0, &to.raw, at.1, *len);
                }
                Self::ToTexture { from, offset, to, rows } => e
                    .copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
                        &from.raw, *offset, rows.row, rows.image, rows.size, &to.texture.raw, to.slice, to.level, zero, rows.plane,
                    ),
                Self::ToBuffer { from, to, offset, rows } => e
                    .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage_options(
                        &from.texture.raw, from.slice, from.level, zero, rows.size, &to.raw, *offset, rows.row, rows.image, rows.plane,
                    ),
                Self::Textures { from, to, size } => e
                    .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        &from.texture.raw, from.slice, from.level, zero, *size, &to.texture.raw, to.slice, to.level, zero,
                    ),
                Self::Mipmaps(t) => e.generateMipmapsForTexture(&t.raw),
            }
        }
    }
}

/// A command buffer that is being recorded. Everything in it waits for what came before it.
pub struct Commands<'a> {
    raw: Retained<Obj<dyn MTL4CommandBuffer>>,
    list: &'a ShapeList,
}

impl Commands<'_> {
    /// Stops with exit code 71 if the pass is not on the list, before Metal hears of it.
    pub fn render(&self, pass: &Pass, draw: impl FnOnce(&Encoder)) -> Res<()> {
        let allowed = self.list.allow(&pass.shape()?);
        self.render_allowed(allowed, pass, draw)
    }

    fn render_allowed(&self, _: Allowed, pass: &Pass, draw: impl FnOnce(&Encoder)) -> Res<()> {
        let e = self
            .raw
            .renderCommandEncoderWithDescriptor(&pass.descriptor())
            .ok_or("no render encoder")?;
        e.barrierAfterQueueStages_beforeStages_visibilityOptions(
            MTLStages::All,
            MTLStages::Vertex | MTLStages::Fragment,
            MTL4VisibilityOptions::Device,
        );
        draw(&e);
        e.endEncoding();
        Ok(())
    }

    /// Stops with exit code 71 if one of the copies is not on the list, before Metal hears of any.
    ///
    /// # Safety
    /// Every range lies inside its resource, and the copies do not depend on each other.
    pub unsafe fn copy(&self, copies: &[Copy]) -> Res<()> {
        let allowed: Vec<Allowed> = copies.iter().map(|c| self.list.allow(&c.shape())).collect();
        if allowed.is_empty() {
            return Ok(());
        }
        let e = self.raw.computeCommandEncoder().ok_or("no copy encoder")?;
        e.barrierAfterQueueStages_beforeStages_visibilityOptions(
            MTLStages::All,
            MTLStages::Blit,
            MTL4VisibilityOptions::Device,
        );
        // SAFETY: the caller's promise.
        copies.iter().for_each(|c| unsafe { c.encode(&e) });
        e.endEncoding();
        Ok(())
    }
}

pub struct Gpu {
    pub device: Device,
    pub list: ShapeList,
    // During a batch individual passes drop their local handles before submission.
    held: std::cell::RefCell<Vec<Retained<Obj<dyn MTLAllocation>>>>,
    queue: Retained<Obj<dyn MTL4CommandQueue>>,
    allocator: Retained<Obj<dyn MTL4CommandAllocator>>,
    residency: Retained<Obj<dyn MTLResidencySet>>,
    sender: Sender<Option<String>>,
    receiver: Receiver<Option<String>>,
}

impl Gpu {
    pub fn new(device: Device, list: ShapeList) -> Res<Self> {
        let queue = device.newMTL4CommandQueue().ok_or("no Metal 4 queue")?;
        let allocator = device.newCommandAllocator().ok_or("no command allocator")?;
        let residency = device
            .newResidencySetWithDescriptor_error(&MTLResidencySetDescriptor::new())
            .map_err(|e| say(&e))?;
        queue.addResidencySet(&residency);
        let (sender, receiver) = channel();
        Ok(Self {
            device,
            list,
            queue,
            allocator,
            residency,
            held: Default::default(),
            sender,
            receiver,
        })
    }

    /// Metal 4 has to be told about everything the GPU will touch.
    pub fn keep(&self, b: &Buffer) {
        let allocation = Obj::from_ref(&*b.raw);
        self.residency.addAllocation(allocation);
        self.held
            .borrow_mut()
            .push(objc2::Message::retain(allocation));
    }
    pub fn keep_texture(&self, t: &Texture) {
        let allocation = Obj::from_ref(&*t.raw);
        self.residency.addAllocation(allocation);
        self.held
            .borrow_mut()
            .push(objc2::Message::retain(allocation));
    }
    pub fn forget_all(&self) {
        self.residency.removeAllAllocations();
        self.residency.commit();
        self.held.borrow_mut().clear();
    }

    /// Record, run and wait. A GPU error is an error here.
    pub fn run(&self, record: impl FnOnce(&Commands) -> Res<()>) -> Res<()> {
        let raw = self.device.newCommandBuffer().ok_or("no command buffer")?;
        self.allocator.reset();
        raw.beginCommandBufferWithAllocator(&self.allocator);
        let commands = Commands {
            raw,
            list: &self.list,
        };
        let recorded = record(&commands);
        commands.raw.endCommandBuffer();
        recorded?;
        // The recorder can allocate more attachments while encoding a batch.
        self.residency.commit();
        let sender = self.sender.clone();
        let handler = RcBlock::new(move |f: NonNull<Obj<dyn MTL4CommitFeedback>>| {
            // SAFETY: Metal passes a live object for the length of this call.
            let error = unsafe { f.as_ref() }.error().map(|e| say(&e));
            // The receiver is gone only when the program is already stopping.
            let _ = sender.send(error);
        });
        let options = MTL4CommitOptions::new();
        let mut one = [NonNull::from(&*commands.raw)];
        // SAFETY: the block and the list live to the end of this function, and it waits for the GPU.
        unsafe {
            options.addFeedbackHandler(RcBlock::as_ptr(&handler));
            self.queue
                .commit_count_options(NonNull::from(&mut one[0]), 1, &options);
        }
        match self.receiver.recv_timeout(Duration::from_secs(20)) {
            Ok(None) => Ok(()),
            Ok(Some(e)) => Err(format!("GPU: {e}")),
            // What it was given may still be in use, so nothing may be freed: the program ends here.
            Err(_) => hn_abi::stop(hn_abi::EXIT_UNKNOWN, "the GPU gave no answer in 20 s"),
        }
    }
}

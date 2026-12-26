//! Work on the GPU without a window: one Metal 4 queue, one command buffer at a
//! time, and the copy calls that Metal 4 and the older encoders have in common.
use crate::{
    Res,
    metal::{Device, say},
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

pub type Buffer = Retained<Obj<dyn MTLBuffer>>;
pub type Texture = Retained<Obj<dyn MTLTexture>>;

pub fn origin(z: usize) -> MTLOrigin {
    MTLOrigin { x: 0, y: 0, z }
}

pub fn size(width: usize, height: usize, depth: usize) -> MTLSize {
    MTLSize {
        width,
        height,
        depth,
    }
}

/// A buffer the processor and the GPU both see, filled with `bytes` and then zeros.
pub fn buffer(dev: &Device, bytes: &[u8], at_least: usize) -> Res<Buffer> {
    let len = bytes.len().max(at_least).max(16);
    let b = dev
        .newBufferWithLength_options(len, MTLResourceOptions::StorageModeShared)
        .ok_or_else(|| format!("no buffer of {len} bytes"))?;
    // SAFETY: the buffer holds at least `bytes.len()` bytes and nothing else uses it yet.
    // A new buffer from Metal is all zeros.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), b.contents().as_ptr().cast(), bytes.len());
    }
    Ok(b)
}

pub fn read(b: &Buffer) -> Vec<u8> {
    // SAFETY: callers read only after the GPU has finished with the buffer.
    unsafe { std::slice::from_raw_parts(b.contents().as_ptr().cast::<u8>(), b.length()) }.to_vec()
}

/// One place in a texture and the shape of its bytes in a buffer.
#[derive(Clone, Copy)]
pub struct Region {
    pub slice: usize,
    pub level: usize,
    pub row: usize,
    pub image: usize,
    pub size: MTLSize,
    /// Which plane, for textures with depth and stencil.
    pub plane: MTLBlitOption,
}

/// The copy calls, spelled the same way in both generations of Metal.
pub trait Copies {
    fn fill(&self, b: &Buffer, value: u8);
    fn buffer_to_buffer(&self, from: &Buffer, to: &Buffer, len: usize);
    fn buffer_to_texture(&self, from: &Buffer, to: &Texture, at: Region);
    fn texture_to_buffer(&self, from: &Texture, to: &Buffer, at: Region);
    fn texture_to_texture(&self, from: &Texture, to: &Texture, at: Region);
    fn mipmaps(&self, t: &Texture);
}

macro_rules! copies {
    ($encoder:ty) => {
        // SAFETY, for all of them: the callers here keep every range inside its resource.
        #[allow(unused_unsafe)] // the older encoder's fill and mipmaps are safe calls
        impl Copies for $encoder {
            fn fill(&self, b: &Buffer, value: u8) {
                unsafe { self.fillBuffer_range_value(b, NSRange::new(0, b.length()), value) }
            }
            fn buffer_to_buffer(&self, from: &Buffer, to: &Buffer, len: usize) {
                unsafe {
                    self.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                        from, 0, to, 0, len,
                    )
                }
            }
            fn buffer_to_texture(&self, from: &Buffer, to: &Texture, at: Region) {
                unsafe {
                    self.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
                        from, 0, at.row, at.image, at.size, to, at.slice, at.level, origin(0), at.plane,
                    )
                }
            }
            fn texture_to_buffer(&self, from: &Texture, to: &Buffer, at: Region) {
                unsafe {
                    self.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage_options(
                        from, at.slice, at.level, origin(0), at.size, to, 0, at.row, at.image, at.plane,
                    )
                }
            }
            fn texture_to_texture(&self, from: &Texture, to: &Texture, at: Region) {
                unsafe {
                    self.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        from, at.slice, at.level, origin(0), at.size, to, at.slice, at.level, origin(0),
                    )
                }
            }
            fn mipmaps(&self, t: &Texture) {
                unsafe { self.generateMipmapsForTexture(t) }
            }
        }
    };
}
copies!(Obj<dyn MTL4ComputeCommandEncoder>);
copies!(Obj<dyn MTLBlitCommandEncoder>);

struct Done(Option<String>);

pub struct Gpu {
    pub dev: Device,
    queue: Retained<Obj<dyn MTL4CommandQueue>>,
    allocator: Retained<Obj<dyn MTL4CommandAllocator>>,
    residency: Retained<Obj<dyn MTLResidencySet>>,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
}

pub type Command4 = Obj<dyn MTL4CommandBuffer>;

impl Gpu {
    pub fn new(dev: Device) -> Res<Self> {
        let queue = dev.newMTL4CommandQueue().ok_or("no Metal 4 queue")?;
        let allocator = dev.newCommandAllocator().ok_or("no command allocator")?;
        let residency = dev
            .newResidencySetWithDescriptor_error(&MTLResidencySetDescriptor::new())
            .map_err(|e| say(&e))?;
        queue.addResidencySet(&residency);
        let (sender, receiver) = channel();
        Ok(Self {
            dev,
            queue,
            allocator,
            residency,
            sender,
            receiver,
        })
    }

    /// Metal 4 needs to be told about everything the GPU will touch.
    pub fn keep_buffer(&self, b: &Buffer) {
        self.residency.addAllocation(Obj::from_ref(&**b));
    }

    pub fn keep_texture(&self, t: &Texture) {
        self.residency.addAllocation(Obj::from_ref(&**t));
    }

    pub fn forget_all(&self) {
        self.residency.removeAllAllocations();
        self.residency.commit();
    }

    pub fn drop_buffer(&self, b: &Buffer) {
        self.residency.removeAllocation(Obj::from_ref(&**b));
    }

    pub fn drop_texture(&self, t: &Texture) {
        self.residency.removeAllocation(Obj::from_ref(&**t));
    }

    /// Record, run and wait. A GPU error, or no answer in 20 s, is an error here.
    pub fn run(&self, record: impl FnOnce(&Command4) -> Res<()>) -> Res<()> {
        self.residency.commit();
        let cmd = self.dev.newCommandBuffer().ok_or("no command buffer")?;
        self.allocator.reset();
        cmd.beginCommandBufferWithAllocator(&self.allocator);
        let recorded = record(&cmd);
        cmd.endCommandBuffer();
        recorded?;
        let sender = self.sender.clone();
        let handler = RcBlock::new(move |f: NonNull<Obj<dyn MTL4CommitFeedback>>| {
            // SAFETY: Metal passes a live object for the length of this call.
            let error = unsafe { f.as_ref() }.error().map(|e| say(&e));
            // The receiver is gone only when the program is already stopping.
            let _ = sender.send(Done(error));
        });
        let options = MTL4CommitOptions::new();
        let mut list = [NonNull::from(&*cmd)];
        // SAFETY: the block and the list live to the end of this function, and it waits for the GPU.
        unsafe {
            options.addFeedbackHandler(RcBlock::as_ptr(&handler));
            let first = NonNull::new_unchecked(list.as_mut_ptr());
            self.queue.commit_count_options(first, 1, &options);
        }
        match self.receiver.recv_timeout(Duration::from_secs(20)) {
            Ok(Done(None)) => Ok(()),
            Ok(Done(Some(e))) => Err(format!("GPU: {e}")),
            // What it was given may still be in use, so nothing may be freed: stop here.
            Err(_) => {
                eprintln!("STOPPED: the GPU gave no answer in 20 s");
                std::process::exit(2)
            }
        }
    }

    /// One encoder of copies that waits for all earlier work in the queue.
    pub fn copy(cmd: &Command4, f: impl FnOnce(&Obj<dyn MTL4ComputeCommandEncoder>)) -> Res<()> {
        let e = cmd.computeCommandEncoder().ok_or("no copy encoder")?;
        e.barrierAfterQueueStages_beforeStages_visibilityOptions(
            MTLStages::All,
            MTLStages::Blit,
            MTL4VisibilityOptions::Device,
        );
        f(&e);
        e.endEncoding();
        Ok(())
    }

    /// One render pass that waits for all earlier work in the queue.
    pub fn pass(
        cmd: &Command4,
        d: &MTL4RenderPassDescriptor,
        f: impl FnOnce(&Obj<dyn MTL4RenderCommandEncoder>),
    ) -> Res<()> {
        let e = cmd
            .renderCommandEncoderWithDescriptor(d)
            .ok_or("no render encoder")?;
        e.barrierAfterQueueStages_beforeStages_visibilityOptions(
            MTLStages::All,
            MTLStages::Vertex | MTLStages::Fragment,
            MTL4VisibilityOptions::Device,
        );
        f(&e);
        e.endEncoding();
        Ok(())
    }
}

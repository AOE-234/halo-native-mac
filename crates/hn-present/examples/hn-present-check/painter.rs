//! Stands in for the game: draws Step 0's numbered test picture into textures of the game's kind.
use hn_present::{CommandBuffer, Picture, Queue, Texture};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSString, ns_string};
use objc2_metal::*;
use std::ptr::NonNull;

pub const WIDTH: u32 = 3840;
pub const HEIGHT: u32 = 2160;

pub struct Painter {
    queue: Retained<Queue>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// Taken in turn, like the game's back buffers.
    buffers: Vec<Retained<Texture>>,
}
// SAFETY: Metal's queues, pipelines and textures may be used from any thread, and one thread draws.
unsafe impl Send for Painter {}

pub fn queue() -> Result<Retained<Queue>, String> {
    MTLCreateSystemDefaultDevice()
        .ok_or("no Metal device")?
        .newCommandQueue()
        .ok_or_else(|| "no command queue".into())
}

impl Painter {
    /// Compiles its shader text on the spot, which only a test program may do.
    pub fn new(
        queue: Retained<Queue>,
        format: MTLPixelFormat,
        (width, height): (u32, u32),
    ) -> Result<Self, String> {
        let device = queue.device();
        let library = device
            .newLibraryWithSource_options_error(
                &NSString::from_str(include_str!("picture.metal")),
                None,
            )
            .map_err(|e| format!("shader: {e}"))?;
        let d = MTLRenderPipelineDescriptor::new();
        d.setVertexFunction(library.newFunctionWithName(ns_string!("vs")).as_deref());
        d.setFragmentFunction(library.newFunctionWithName(ns_string!("fs")).as_deref());
        // SAFETY: index 0 always exists.
        unsafe { d.colorAttachments().objectAtIndexedSubscript(0) }.setPixelFormat(format);
        let pipeline = device
            .newRenderPipelineStateWithDescriptor_error(&d)
            .map_err(|e| format!("pipeline: {e}"))?;
        // SAFETY: a plain 2D size.
        let t = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                format,
                width as usize,
                height as usize,
                false,
            )
        };
        t.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        t.setStorageMode(MTLStorageMode::Private);
        let buffers = (0..3)
            .map(|_| {
                device
                    .newTextureWithDescriptor(&t)
                    .ok_or("no memory for a texture")
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            queue,
            pipeline,
            buffers,
        })
    }

    /// Draws picture `number` into `target`. The caller commits.
    pub fn encode(&self, target: &Texture, number: u32) -> Result<Retained<CommandBuffer>, String> {
        let cb = self.queue.commandBuffer().ok_or("no command buffer")?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 always exists.
        let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        color.setTexture(Some(target));
        color.setLoadAction(MTLLoadAction::DontCare);
        color.setStoreAction(MTLStoreAction::Store);
        let enc = cb
            .renderCommandEncoderWithDescriptor(&pass)
            .ok_or("no encoder")?;
        enc.setRenderPipelineState(&self.pipeline);
        // SAFETY: the pointer covers the four bytes the shader reads, and Metal copies them now.
        unsafe {
            enc.setFragmentBytes_length_atIndex(NonNull::from(&number).cast(), 4, 0);
            enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        enc.endEncoding();
        Ok(cb)
    }

    /// Draws picture `number` into the next back buffer, without waiting for the graphics chip, as the game does.
    pub fn paint(&self, number: u32) -> Result<&Texture, String> {
        let target = &self.buffers[number as usize % self.buffers.len()];
        self.encode(target, number)?.commit();
        Ok(target)
    }
}

/// Reads the number back out of the picture, and checks that red, green and blue are not mixed up.
pub fn read_number(picture: &Picture) -> Result<u32, String> {
    let number = (0..32).fold(0u32, |v, bit| {
        v | (u32::from(picture.rgb(bit * 64 + 32, 32)[0] > 127) << bit)
    });
    // The sliding bar is orange: 0.8, 0.64, 0.24 (picture.metal).
    let bar = (number.wrapping_mul(16) % WIDTH + 48) % WIDTH;
    let seen = picture.rgb(bar, 1000);
    if seen
        .iter()
        .zip([204u8, 163, 61])
        .any(|(a, b)| a.abs_diff(b) > 1)
    {
        return Err(format!(
            "picture {number:#x}: the bar is {seen:?}, not orange"
        ));
    }
    if picture.bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 255) {
        return Err(format!("picture {number:#x}: alpha is not 1 everywhere"));
    }
    Ok(number)
}

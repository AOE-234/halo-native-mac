//! Resolved pipelines -> Metal descriptors, for both generations of the calls.
use crate::{
    Res,
    resolved::{Color, Pipeline, Resolved},
};
use objc2::{AnyThread, rc::Retained, runtime::ProtocolObject as Obj};
use objc2_foundation::{NSArray, NSError, NSString, NSURL};
use objc2_metal::*;
use std::collections::HashMap;

pub type Device = Retained<Obj<dyn MTLDevice>>;
pub type Library = Retained<Obj<dyn MTLLibrary>>;

pub fn device() -> Res<Device> {
    MTLCreateSystemDefaultDevice().ok_or_else(|| "no Metal device".into())
}

pub fn file_url(path: &str) -> Res<Retained<NSURL>> {
    let full = std::path::absolute(path).map_err(|e| format!("{path}: {e}"))?;
    let text = NSString::from_str(&full.display().to_string());
    Ok(NSURL::initFileURLWithPath(NSURL::alloc(), &text))
}

pub fn say(e: &NSError) -> String {
    format!("{} {}: {}", e.domain(), e.code(), e.localizedDescription())
}

/// The converted shaders, opened. Opening one compiles nothing.
pub struct Libraries(HashMap<String, Library>);

impl Libraries {
    pub fn open(dev: &Obj<dyn MTLDevice>, resolved: &Resolved, dir: &str) -> Res<Self> {
        let mut all = HashMap::new();
        for f in &resolved.functions {
            let url = file_url(&format!("{dir}/{}", f.path))?;
            let lib = dev
                .newLibraryWithURL_error(&url)
                .map_err(|e| format!("{}: {}", f.path, say(&e)))?;
            all.insert(f.name.clone(), lib);
        }
        Ok(Self(all))
    }

    fn library(&self, name: &str) -> Res<&Library> {
        self.0
            .get(name)
            .ok_or_else(|| format!("no converted shader named {name}"))
    }

    fn describe(&self, name: &str) -> Res<Retained<MTL4FunctionDescriptor>> {
        let d = MTL4LibraryFunctionDescriptor::new();
        d.setName(Some(&NSString::from_str(name)));
        d.setLibrary(Some(self.library(name)?));
        Ok(Retained::into_super(d))
    }

    fn function(&self, name: &str) -> Res<Retained<Obj<dyn MTLFunction>>> {
        self.library(name)?
            .newFunctionWithName(&NSString::from_str(name))
            .ok_or_else(|| format!("{name}: its library has no such function"))
    }
}

pub enum Descriptor4 {
    Compute(Retained<MTL4ComputePipelineDescriptor>),
    Render(Retained<MTL4RenderPipelineDescriptor>),
}

pub enum Descriptor3 {
    Compute(Retained<MTLComputePipelineDescriptor>),
    Render(Retained<MTLRenderPipelineDescriptor>),
}

fn blend(c: &Color) -> [MTLBlendFactor; 4] {
    [c.src, c.dst, c.src_alpha, c.dst_alpha].map(|v| MTLBlendFactor(v as usize))
}

pub fn describe4(p: &Pipeline, libs: &Libraries) -> Res<Descriptor4> {
    match p {
        Pipeline::Compute { function, .. } => {
            let d = MTL4ComputePipelineDescriptor::new();
            d.setComputeFunctionDescriptor(Some(&*libs.describe(function)?));
            Ok(Descriptor4::Compute(d))
        }
        Pipeline::Render {
            vertex,
            fragment,
            colors,
            topology,
            samples,
            alpha_to_coverage,
            ..
        } => {
            let d = MTL4RenderPipelineDescriptor::new();
            d.setVertexFunctionDescriptor(Some(&*libs.describe(vertex)?));
            if let Some(f) = fragment {
                d.setFragmentFunctionDescriptor(Some(&*libs.describe(f)?));
            }
            d.setInputPrimitiveTopology(MTLPrimitiveTopologyClass(*topology as usize));
            // SAFETY: Metal checks the count and reports a bad one as an error.
            unsafe { d.setRasterSampleCount(*samples as usize) };
            d.setAlphaToCoverageState(if *alpha_to_coverage {
                MTL4AlphaToCoverageState::Enabled
            } else {
                MTL4AlphaToCoverageState::Disabled
            });
            for (i, c) in colors.iter().enumerate() {
                // SAFETY: h3-convert allows at most 8 targets.
                let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(i) };
                a.setPixelFormat(MTLPixelFormat(c.format as usize));
                a.setWriteMask(MTLColorWriteMask(c.write_mask as usize));
                if c.blend {
                    let [src, dst, src_alpha, dst_alpha] = blend(c);
                    a.setBlendingState(MTL4BlendState::Enabled);
                    a.setSourceRGBBlendFactor(src);
                    a.setDestinationRGBBlendFactor(dst);
                    a.setRgbBlendOperation(MTLBlendOperation(c.op as usize));
                    a.setSourceAlphaBlendFactor(src_alpha);
                    a.setDestinationAlphaBlendFactor(dst_alpha);
                    a.setAlphaBlendOperation(MTLBlendOperation(c.op_alpha as usize));
                }
            }
            Ok(Descriptor4::Render(d))
        }
    }
}

pub fn describe3(
    p: &Pipeline,
    libs: &Libraries,
    archive: Option<&Obj<dyn MTLBinaryArchive>>,
) -> Res<Descriptor3> {
    let archives = archive.map(|a| NSArray::from_slice(&[a]));
    match p {
        Pipeline::Compute { function, .. } => {
            let d = MTLComputePipelineDescriptor::new();
            d.setComputeFunction(Some(&*libs.function(function)?));
            d.setBinaryArchives(archives.as_deref());
            Ok(Descriptor3::Compute(d))
        }
        Pipeline::Render {
            vertex,
            fragment,
            colors,
            depth_format,
            stencil_format,
            topology,
            samples,
            alpha_to_coverage,
            ..
        } => {
            let d = MTLRenderPipelineDescriptor::new();
            d.setVertexFunction(Some(&*libs.function(vertex)?));
            if let Some(f) = fragment {
                d.setFragmentFunction(Some(&*libs.function(f)?));
            }
            // SAFETY: Metal checks these values and reports a bad one as an error.
            unsafe {
                d.setInputPrimitiveTopology(MTLPrimitiveTopologyClass(*topology as usize));
                d.setRasterSampleCount(*samples as usize);
            }
            d.setAlphaToCoverageEnabled(*alpha_to_coverage);
            d.setDepthAttachmentPixelFormat(MTLPixelFormat(*depth_format as usize));
            d.setStencilAttachmentPixelFormat(MTLPixelFormat(*stencil_format as usize));
            for (i, c) in colors.iter().enumerate() {
                // SAFETY: h3-convert allows at most 8 targets.
                let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(i) };
                a.setPixelFormat(MTLPixelFormat(c.format as usize));
                a.setWriteMask(MTLColorWriteMask(c.write_mask as usize));
                if c.blend {
                    let [src, dst, src_alpha, dst_alpha] = blend(c);
                    a.setBlendingEnabled(true);
                    a.setSourceRGBBlendFactor(src);
                    a.setDestinationRGBBlendFactor(dst);
                    a.setRgbBlendOperation(MTLBlendOperation(c.op as usize));
                    a.setSourceAlphaBlendFactor(src_alpha);
                    a.setDestinationAlphaBlendFactor(dst_alpha);
                    a.setAlphaBlendOperation(MTLBlendOperation(c.op_alpha as usize));
                }
            }
            d.setBinaryArchives(archives.as_deref());
            Ok(Descriptor3::Render(d))
        }
    }
}

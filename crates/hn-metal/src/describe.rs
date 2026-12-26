//! A package's recipes as Metal 4 descriptors. The loader and the prepare step use the same ones, or the archive would
//! not recognise them. Every format and blend state is filled in: Metal can also take pipelines with those left open,
//! but aborts on them without its compiler (work/reports/05), so [`describe`] has no way to say so.
use crate::{Device, Res, say};
use dispatch2::DispatchData;
use hn_shaders::package::{Entry, Package, Recipe};
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_foundation::NSString;
use objc2_metal::*;

pub(crate) enum Descriptor {
    Compute(Retained<MTL4ComputePipelineDescriptor>),
    Render(Retained<MTL4RenderPipelineDescriptor>),
}

/// The converted shaders, opened. That compiles nothing.
pub(crate) struct Libraries(Vec<Retained<MTL4LibraryFunctionDescriptor>>);

impl Libraries {
    /// The package's own checksum was confirmed when it was read, so Metal gets the bytes that hn-build made.
    pub fn open(device: &Device, package: &Package) -> Res<Self> {
        let one = |f: &hn_shaders::package::Function| {
            let named = |e: String| format!("{}: {e}", f.name);
            let library: Retained<Obj<dyn MTLLibrary>> = device
                .newLibraryWithData_error(&DispatchData::from_bytes(&f.library))
                .map_err(|e| named(say(&e)))?;
            let d = MTL4LibraryFunctionDescriptor::new();
            d.setName(Some(&NSString::from_str(&f.name)));
            d.setLibrary(Some(&library));
            Ok(d)
        };
        package
            .functions
            .iter()
            .map(one)
            .collect::<Res<_>>()
            .map(Self)
    }

    fn get(&self, index: u32) -> &MTL4FunctionDescriptor {
        // `Package` accepts no entry that points past its functions.
        &self.0[index as usize]
    }
}

/// Neither Metal's extra checks nor its list of arguments: the package says where everything is bound.
///
/// Compute pipelines get no threadgroup size here. It is in the converted shader already, saying it again changes no
/// instruction, and an archive made without it would no longer give out its compute pipelines.
fn plain() -> Retained<MTL4PipelineOptions> {
    let o = MTL4PipelineOptions::new();
    o.setShaderValidation(MTLShaderValidation::Disabled);
    o.setShaderReflection(MTL4ShaderReflection::None);
    o
}

pub(crate) fn describe(entry: &Entry, libraries: &Libraries) -> Descriptor {
    let Recipe::Render {
        vertex,
        fragment,
        colors,
        topology,
        samples,
        alpha_to_coverage,
    } = &entry.recipe
    else {
        let Recipe::Compute { function } = entry.recipe else {
            unreachable!()
        };
        let d = MTL4ComputePipelineDescriptor::new();
        d.setComputeFunctionDescriptor(Some(libraries.get(function)));
        d.setOptions(Some(&plain()));
        return Descriptor::Compute(d);
    };
    let d = MTL4RenderPipelineDescriptor::new();
    d.setOptions(Some(&plain()));
    d.setVertexFunctionDescriptor(Some(libraries.get(*vertex)));
    if let Some(f) = fragment {
        d.setFragmentFunctionDescriptor(Some(libraries.get(*f)));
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
        // SAFETY: `Package` accepts at most 8 targets.
        let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(i) };
        a.setPixelFormat(MTLPixelFormat(c.format as usize));
        a.setWriteMask(MTLColorWriteMask(c.write_mask as usize));
        if c.blend {
            let factor = |v: u32| MTLBlendFactor(v as usize);
            a.setBlendingState(MTL4BlendState::Enabled);
            a.setSourceRGBBlendFactor(factor(c.src));
            a.setDestinationRGBBlendFactor(factor(c.dst));
            a.setRgbBlendOperation(MTLBlendOperation(c.op as usize));
            a.setSourceAlphaBlendFactor(factor(c.src_alpha));
            a.setDestinationAlphaBlendFactor(factor(c.dst_alpha));
            a.setAlphaBlendOperation(MTLBlendOperation(c.op_alpha as usize));
        } else {
            a.setBlendingState(MTL4BlendState::Disabled);
        }
    }
    Descriptor::Render(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipelines_are_built_without_checks_and_reflection() {
        let o = plain();
        assert_eq!(o.shaderValidation(), MTLShaderValidation::Disabled);
        assert_eq!(o.shaderReflection(), MTL4ShaderReflection::None);
    }
}

//! Layouts as the graphics layer asks for them: without what the vertex shader does not read. The engines bind one layout
//! for a kind of vertex, whatever the shader reads, and so do the rules here.
use crate::map::Result;
use crate::tags::Codes;
use hn_abi::pipeline::PipelineDesc;
use hn_shaders::{dxbc::Dxbc, state};

pub fn as_asked(mut desc: PipelineDesc, codes: &Codes) -> Result<PipelineDesc> {
    if let PipelineDesc::Render(r) = &mut desc {
        let code = codes.get(&r.vs);
        let code = code.ok_or_else(|| format!("shader {}: its bytes were not read", r.vs))?;
        state::as_asked(&mut r.input_layout, &Dxbc::parse(code)?)?;
    }
    Ok(desc)
}

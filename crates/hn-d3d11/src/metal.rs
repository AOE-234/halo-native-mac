//! The app's archive: hn-metal's, opened from the package and the Metal 4 archive that hn-build made. It already answers
//! [`ShaderArchive`](hn_abi::ShaderArchive); this says how to bind for its shaders, so one `&'static Archive` goes to both
//! [`Direct3D::new`](crate::Direct3D::new) and `create`.
use crate::archive::{Argument, Bindings, PipelineBinding, ShaderBinding};
use hn_abi::pipeline::PipelineDesc;
use hn_metal::archive::Archive;
use hn_shaders::package::{Function, Recipe};
use std::sync::Arc;

fn binding(f: &Function) -> Arc<ShaderBinding> {
    Arc::new(ShaderBinding {
        argument_table_qwords: f.argument_table_words,
        threadgroup: f.threadgroup,
        vertex_slots: f.vertex_slots,
        arguments: f
            .arguments
            .iter()
            .map(|a| Argument {
                kind: a.kind,
                slot: a.slot,
                flags: a.flags,
                offset: a.offset,
            })
            .collect(),
    })
}

impl Bindings for Archive {
    fn lit_indirect(&self) -> bool {
        self.lit_indirect
    }

    fn bindings(&self, desc: &PipelineDesc) -> Option<PipelineBinding> {
        let listed = self.entry(desc)?;
        let function = |i: u32| listed.function(i).ok().map(|f| binding(&f));
        Some(match &listed.entry.recipe {
            Recipe::Compute { function: f } => PipelineBinding {
                first: function(*f)?,
                pixel: None,
            },
            Recipe::Render {
                vertex, fragment, ..
            } => PipelineBinding {
                first: function(*vertex)?,
                pixel: match fragment {
                    Some(f) => Some(function(*f)?),
                    None => None,
                },
            },
        })
    }
}

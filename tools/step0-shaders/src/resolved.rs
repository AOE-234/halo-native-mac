//! What h3-convert writes and h3-build and h3-load read: Metal's own numbers,
//! nothing left to decide while loading.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Resolved {
    pub source: String,
    pub functions: Vec<Function>,
    pub pipelines: Vec<Pipeline>,
}

/// One converted shader variant: its own .metallib with one function.
#[derive(Serialize, Deserialize, Clone)]
pub struct Function {
    /// Also the function's name inside the library.
    pub name: String,
    pub dxbc: String,
    /// Relative to the resolved file.
    pub path: String,
    pub bytes: u64,
    /// Where Part 2b has to bind things.
    pub constant_table_index: u32,
    pub argument_table_index: u32,
    pub argument_table_qwords: u32,
    pub threadgroup: [u32; 3],
    pub targets_written: u32,
    /// Vertex shaders: the buffer slots its layout reads. The table at index 16
    /// has one entry per bit set here, in slot order.
    pub vertex_slots: u32,
    pub arguments: Vec<Argument>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Argument {
    /// 0 constant buffer, 1 sampler, 2 texture or buffer, 3 UAV
    pub kind: u32,
    pub slot: u32,
    pub flags: u32,
    /// In 8-byte words from the start of the table.
    pub offset: u32,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Color {
    pub format: u64,
    pub blend: bool,
    pub src: u64,
    pub dst: u64,
    pub op: u64,
    pub src_alpha: u64,
    pub dst_alpha: u64,
    pub op_alpha: u64,
    pub write_mask: u64,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Hash)]
pub struct Element {
    pub register: u32,
    pub slot: u32,
    pub offset: u32,
    pub format: u32,
    pub per_instance: bool,
    pub step_rate: u32,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Pipeline {
    Compute {
        id: String,
        function: String,
    },
    Render {
        id: String,
        vertex: String,
        fragment: Option<String>,
        colors: Vec<Color>,
        depth_format: u64,
        stencil_format: u64,
        topology: u64,
        samples: u32,
        alpha_to_coverage: bool,
    },
}

impl Pipeline {
    pub fn id(&self) -> &str {
        match self {
            Self::Compute { id, .. } | Self::Render { id, .. } => id,
        }
    }
}

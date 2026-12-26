//! Job 3's captures, as `referee/draw-states.schema.md` describes them.
//! Read only. All numbers are Direct3D 11's own.
use crate::d3d11::{Blend, InputElement};
use serde::{Deserialize, de::IgnoredAny};

/// pipelines.json: every different pipeline over all captures.
#[derive(Deserialize)]
pub struct Pipelines {
    pub schema: u32,
    pub pipelines: Vec<Pipeline>,
}

#[derive(Deserialize)]
pub struct Pipeline {
    pub compute: Option<String>,
    pub vertex: Option<String>,
    pub pixel: Option<String>,
    pub geometry: Option<String>,
    pub hull: Option<String>,
    pub domain: Option<String>,
    pub topology_class: Option<String>,
    #[serde(default)]
    pub layout: Vec<InputElement>,
    pub blend: Option<Blend>,
    pub sample_mask: Option<u32>,
    #[serde(default)]
    pub targets: Vec<Option<(u32, u32)>>,
    pub depth_target: Option<(u32, u32)>,
    /// (capture, state id)
    pub states: Vec<(String, u32)>,
}

/// draw-states.json, the parts a draw needs that are not in the pipeline.
#[derive(Deserialize)]
pub struct States {
    pub states: Vec<State>,
}

#[derive(Deserialize)]
pub struct State {
    pub id: u32,
    pub topology: Option<u32>,
    pub rasterizer: Option<Rasterizer>,
    pub depth_stencil: Option<DepthStencil>,
    #[serde(default)]
    pub targets: Vec<Option<Target>>,
    pub depth_target: Option<Target>,
}

#[derive(Deserialize)]
pub struct Target {
    pub view_format: u32,
}

#[derive(Deserialize)]
pub struct Rasterizer {
    pub fill: u32,
    pub cull: u32,
    pub front_ccw: bool,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_bias: f32,
    pub depth_clip: bool,
    pub scissor: bool,
}

#[derive(Deserialize)]
pub struct DepthStencil {
    pub depth_enable: bool,
    pub depth_write: bool,
    pub depth_func: u32,
    pub stencil_enable: bool,
    pub read_mask: u32,
    pub write_mask: u32,
    pub front: Face,
    pub back: Face,
}

#[derive(Deserialize)]
pub struct Face {
    pub fail: u32,
    pub depth_fail: u32,
    pub pass: u32,
    pub func: u32,
}

/// One entry of samples.json: a complete draw.
#[derive(Deserialize)]
pub struct Sample {
    pub state: u32,
    pub tick: u32,
    pub call: u32,
    pub arguments: Vec<u64>,
    pub vertex_buffers: Vec<VertexBuffer>,
    pub index_buffer: Option<IndexBuffer>,
    pub viewports: Vec<[f64; 6]>,
    pub scissors: Vec<[i64; 4]>,
    pub blend_factor: [f32; 4],
    pub stencil_ref: u32,
    pub vertex_stage: Stage,
    pub pixel_stage: Stage,
    pub before: Targets,
    pub after: Targets,
    pub changed: bool,
}

#[derive(Deserialize)]
pub struct VertexBuffer {
    pub slot: u32,
    pub stride: u32,
    pub offset: u64,
    pub data: Resource,
}

#[derive(Deserialize)]
pub struct IndexBuffer {
    pub format: u32,
    pub offset: u64,
    pub data: Resource,
}

#[derive(Deserialize)]
pub struct Stage {
    pub constants: Vec<Constants>,
    pub textures: Vec<View>,
    pub samplers: Vec<Sampler>,
}

#[derive(Deserialize)]
pub struct Constants {
    pub slot: u32,
    pub first_constant: u64,
    pub data: Resource,
}

#[derive(Deserialize)]
pub struct View {
    pub slot: u32,
    pub view_format: u32,
    /// D3D11_SRV_DIMENSION
    pub dimension: u32,
    /// The view description's union, as four numbers.
    pub range: [u32; 4],
    pub data: Resource,
}

#[derive(Deserialize)]
pub struct Sampler {
    pub slot: u32,
    pub filter: u32,
    pub address: [u32; 3],
    pub lod_bias: f32,
    pub anisotropy: u32,
    pub compare: u32,
    pub border: [f32; 4],
    pub min_lod: f64,
    pub max_lod: f64,
}

#[derive(Deserialize)]
pub struct Targets {
    pub color: Vec<Option<Resource>>,
    pub depth: Option<Resource>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Resource {
    Buffer {
        bytes: u64,
        structure_stride: u32,
        misc: u32,
        blob: String,
    },
    Texture {
        kind: String,
        width: u32,
        height: u32,
        #[serde(default = "one")]
        depth: u32,
        mips: u32,
        #[serde(default = "one")]
        array: u32,
        format: u32,
        #[serde(default)]
        misc: u32,
        parts: Vec<Part>,
    },
    /// The recorder could not copy it.
    Missing { error: String },
    /// Anything the schema does not know: named, never guessed.
    Unknown(IgnoredAny),
}

fn one() -> u32 {
    1
}

#[derive(Deserialize)]
pub struct Part {
    pub row_pitch: u64,
    pub depth_pitch: u64,
    pub blob: String,
}

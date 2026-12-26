//! Everything about Halo's shaders and pipelines that needs no GPU. Nothing here can compile a shader.
//!
//! * [`dxbc`], [`reflect`]: readers for compiled Direct3D shaders. They stand in for `D3DReflect` and
//!   `D3DGetInputSignatureBlob`.
//! * [`texts`]: the shader texts the engines compile while starting, ready-made. It stands in for `D3DCompile`.
//! * [`formats`], [`state`]: Direct3D's numbers to Metal's, and the one spelling of a pipeline that two equal draws share.
//! * [`depth`]: depth bias, with 24-bit depth kept as a 32-bit float.
//! * [`package`]: the file with every converted shader and the pipeline list.
//! * [`sha256`]: nothing Metal would open is opened before its checksum is confirmed.
pub mod bytes;
pub mod depth;
pub mod dxbc;
pub mod formats;
pub mod lit_particles;
pub mod package;
pub mod reflect;
pub mod sha256;
pub mod state;
pub mod texts;

/// Why something was refused, in a sentence a person can read.
pub type Res<T> = Result<T, String>;

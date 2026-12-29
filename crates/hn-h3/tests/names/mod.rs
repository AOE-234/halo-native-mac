//! Names of Halo 3's shaders that tests of shared crates take from the archive. They stand here, as shared code holds none.
use hn_abi::pipeline::ShaderId;

/// A pixel shader that reads a picture at t0, and the vertex shader that goes with it.
pub const COPY: ShaderId = ShaderId::named(0x91a99a58_c5f066a5_6d06c483_862d2328);
pub const COPY_VERTEX: ShaderId = ShaderId::named(0xc5a5f844_c7deb2c5_2c2d8fa6_549510fb);

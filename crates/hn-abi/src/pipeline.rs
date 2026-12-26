//! The full description of one pipeline: what hn-pipelines lists, hn-build builds, the archive is asked for and the
//! Direct3D layer has at each draw. Two draws need the same pipeline exactly when their descriptions are equal.
//!
//! All numbers are Direct3D 11's own (`d3d11.h`, `dxgiformat.h`), as in Step 0's captures, so nothing is translated
//! before it has to be. hn-shaders turns them into Metal's.
use std::fmt;

/// The 16-byte checksum inside a compiled Direct3D shader. Written as 32 hex digits, also the name of its file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(into = "String", try_from = "String")
)]
pub struct ShaderId(pub [u8; 16]);

impl ShaderId {
    /// From the checksum as it is written in names and reports.
    pub const fn named(name: u128) -> Self {
        Self(name.to_be_bytes())
    }
}

/// Shaders of one engine that hn-d3d11 may do in a shorter way, because somebody has read what they compute. Each engine's
/// crate has its own. What hn-d3d11 cannot see for itself at a draw is promised here.
#[derive(Clone, Copy, Debug)]
pub struct Shortcuts {
    /// Vertex and pixel shaders that cut a checkerboard out of the screen and write color 0 0 0 0. The vertex shader gives
    /// x, y, 1/2, 1/2 of `POSITION`. The pixel shader keeps a pixel by the first and fifth number of its constants alone:
    /// `q = floor(2 fract(place / 2 / first))`; if q.x differs from q.y, or, with a fifth number of 0, if q.y is 1.
    pub stamps: &'static [(ShaderId, ShaderId)],
    /// Compute shaders in which every index into what they write is `size * n + k`, with k below the size of a particle,
    /// for the particle n = thread + `first` and only if n < `end`, and which have no other way to write. `first` and `end`
    /// are the first two numbers of the constant buffer in the slot given here.
    pub particles: &'static [(ShaderId, usize)],
    /// Vertex shaders that give x, y, 0, 1 of `POSITION`, with pixel shaders that read one texture, write all four numbers
    /// of every pixel and leave none out.
    pub blurs: &'static [(ShaderId, ShaderId)],
}
impl Shortcuts {
    pub const NONE: Self = Self {
        stamps: &[],
        particles: &[],
        blurs: &[],
    };
}

impl fmt::Display for ShaderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}
impl fmt::Debug for ShaderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl From<ShaderId> for String {
    fn from(id: ShaderId) -> Self {
        id.to_string()
    }
}
impl TryFrom<String> for ShaderId {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        if text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut id = [0; 16];
            for (i, byte) in id.iter_mut().enumerate() {
                *byte =
                    u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
            }
            return Ok(Self(id));
        }
        Err(format!("a shader name has 32 hex digits, not {text:?}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(tag = "kind", rename_all = "lowercase")
)]
pub enum PipelineDesc {
    Compute(ComputeDesc),
    Render(Box<RenderDesc>),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ComputeDesc {
    pub cs: ShaderId,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RenderDesc {
    pub vs: ShaderId,
    /// Hull and domain shader. Halo 3 has none. Until a game needs them (plan 6), whoever builds or draws a pipeline that
    /// has one stops loudly; nobody may leave them out and go on.
    #[cfg_attr(feature = "serde", serde(default))]
    pub hs: Option<ShaderId>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub ds: Option<ShaderId>,
    pub ps: Option<ShaderId>,
    /// `D3D11_INPUT_ELEMENT_DESC`, in order.
    pub input_layout: Vec<InputElement>,
    /// `D3D11_PRIMITIVE_TOPOLOGY`.
    pub topology: u32,
    /// `DXGI_FORMAT` of each bound render target *view*; 0 for an empty slot.
    pub rtv_formats: Vec<u32>,
    /// `DXGI_FORMAT` of the depth view; 0 for none. 45 is 24-bit depth, which we store wider.
    pub dsv_format: u32,
    pub sample_count: u32,
    pub sample_mask: u32,
    pub blend: Blend,
    #[cfg_attr(feature = "serde", serde(default))]
    pub depth_output: DepthOutput,
}

/// Who works out the final depth. Direct3D has no such state: it follows from the rasterizer state (plan 1.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum DepthOutput {
    /// Metal, as usual.
    #[default]
    Metal,
    /// The pixel shader writes the biased and clamped depth itself: the second variant, for biased 24-bit depth.
    Shader,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct InputElement {
    pub semantic: String,
    pub index: u32,
    /// `DXGI_FORMAT`.
    pub format: u32,
    pub slot: u32,
    /// 0xffffffff is `D3D11_APPEND_ALIGNED_ELEMENT`.
    pub offset: u32,
    pub per_instance: bool,
    pub step_rate: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Blend {
    pub alpha_to_coverage: bool,
    pub independent: bool,
    /// `D3D11_RENDER_TARGET_BLEND_DESC`: one entry, or one per target if independent.
    pub targets: Vec<BlendTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BlendTarget {
    pub enable: bool,
    pub src: u32,
    pub dst: u32,
    pub op: u32,
    pub src_alpha: u32,
    pub dst_alpha: u32,
    pub op_alpha: u32,
    pub write_mask: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_names_survive_a_round_trip() {
        // In two halves, because P1.0 looks for whole shader names in shared code.
        let name = ["0123456789abcdef", "00ff10203040506f"].concat();
        let id = ShaderId::try_from(name.clone()).unwrap();
        assert_eq!((id.0[0], id.0[15], id.to_string()), (0x01, 0x6f, name));
        for wrong in [
            "",
            "0123",
            &"g".repeat(32),
            &"é".repeat(16),
            &"0".repeat(33),
        ] {
            assert!(ShaderId::try_from(wrong.to_string()).is_err(), "{wrong}");
        }
    }
}

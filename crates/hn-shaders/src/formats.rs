//! Direct3D 11's numbers (`d3d11.h`, `dxgiformat.h`) to Metal's. An unknown number is an error, never a guess.
//! Render target, vertex and blend tables follow DXMT v0.80, whose converter makes the shaders. Moved from Step 0.
use crate::Res;
use objc2_metal::{
    MTLAttributeFormat as A, MTLBlendFactor as F, MTLBlendOperation as O, MTLPixelFormat as P,
    MTLPrimitiveTopologyClass as T,
};

/// DXGI_FORMAT of a render target view -> Metal, as DXMT v0.80 maps it.
pub fn color_format(dxgi: u32) -> Res<P> {
    Ok(match dxgi {
        0 => P::Invalid,
        2 => P::RGBA32Float,
        3 => P::RGBA32Uint,
        4 => P::RGBA32Sint,
        10 => P::RGBA16Float,
        11 => P::RGBA16Unorm,
        12 => P::RGBA16Uint,
        13 => P::RGBA16Snorm,
        14 => P::RGBA16Sint,
        16 => P::RG32Float,
        17 => P::RG32Uint,
        18 => P::RG32Sint,
        24 => P::RGB10A2Unorm,
        25 => P::RGB10A2Uint,
        26 => P::RG11B10Float,
        28 => P::RGBA8Unorm,
        29 => P::RGBA8Unorm_sRGB,
        30 => P::RGBA8Uint,
        31 => P::RGBA8Snorm,
        32 => P::RGBA8Sint,
        34 => P::RG16Float,
        35 => P::RG16Unorm,
        36 => P::RG16Uint,
        37 => P::RG16Snorm,
        38 => P::RG16Sint,
        41 => P::R32Float,
        42 => P::R32Uint,
        43 => P::R32Sint,
        49 => P::RG8Unorm,
        50 => P::RG8Uint,
        51 => P::RG8Snorm,
        52 => P::RG8Sint,
        54 => P::R16Float,
        56 => P::R16Unorm,
        57 => P::R16Uint,
        58 => P::R16Snorm,
        59 => P::R16Sint,
        61 => P::R8Unorm,
        62 => P::R8Uint,
        63 => P::R8Snorm,
        64 => P::R8Sint,
        65 => P::A8Unorm,
        85 => P::B5G6R5Unorm,
        86 => P::BGR5A1Unorm,
        87 | 88 => P::BGRA8Unorm,
        91 => P::BGRA8Unorm_sRGB,
        // B8G8R8X8_UNORM_SRGB, Reach's menu backdrop. Metal keeps an alpha there; `state::colors` never reads it.
        93 => P::BGRA8Unorm_sRGB,
        n => return Err(format!("DXGI_FORMAT {n} has no render-target mapping")),
    })
}

/// DXGI_FORMAT of a depth view -> Metal. D24S8 does not exist on Apple chips.
pub fn depth_format(dxgi: u32) -> Res<(P, P)> {
    Ok(match dxgi {
        0 => (P::Invalid, P::Invalid),
        20 | 45 => (P::Depth32Float_Stencil8, P::Depth32Float_Stencil8),
        40 => (P::Depth32Float, P::Invalid),
        55 => (P::Depth16Unorm, P::Invalid),
        n => return Err(format!("DXGI_FORMAT {n} has no depth mapping")),
    })
}

/// A texture format as it lies in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureFormat {
    pub metal: P,
    /// Bytes in one block, and its side in pixels: 1, or 4 for the compressed formats.
    pub bytes: usize,
    pub side: usize,
    /// Metal copies its depth and stencil apart, and Direct3D's bytes have to be split for that.
    pub depth: bool,
}

/// DXGI_FORMAT of a texture a shader reads or a copy touches -> Metal.
pub fn texture_format(dxgi: u32) -> Res<TextureFormat> {
    let (metal, bytes, side) = match dxgi {
        2..=4 => (color_format(dxgi)?, 16, 1),
        10..=14 | 16..=18 => (color_format(dxgi)?, 8, 1),
        24..=26 | 28..=32 | 34..=38 | 41..=43 | 87 | 88 | 91 | 93 => (color_format(dxgi)?, 4, 1),
        49..=52 | 54 | 56..=59 | 85 | 86 => (color_format(dxgi)?, 2, 1),
        61..=65 => (color_format(dxgi)?, 1, 1),
        20 | 21 => (P::Depth32Float_Stencil8, 8, 1),
        45 | 46 => (P::Depth32Float_Stencil8, 4, 1),
        71 => (P::BC1_RGBA, 8, 4),
        72 => (P::BC1_RGBA_sRGB, 8, 4),
        74 => (P::BC2_RGBA, 16, 4),
        75 => (P::BC2_RGBA_sRGB, 16, 4),
        77 => (P::BC3_RGBA, 16, 4),
        78 => (P::BC3_RGBA_sRGB, 16, 4),
        80 => (P::BC4_RUnorm, 8, 4),
        81 => (P::BC4_RSnorm, 8, 4),
        83 => (P::BC5_RGUnorm, 16, 4),
        84 => (P::BC5_RGSnorm, 16, 4),
        95 => (P::BC6H_RGBUfloat, 16, 4),
        96 => (P::BC6H_RGBFloat, 16, 4),
        98 => (P::BC7_RGBAUnorm, 16, 4),
        99 => (P::BC7_RGBAUnorm_sRGB, 16, 4),
        n => return Err(format!("DXGI_FORMAT {n} has no texture mapping")),
    };
    let depth = metal == P::Depth32Float_Stencil8;
    Ok(TextureFormat {
        metal,
        bytes,
        side,
        depth,
    })
}

/// DXGI_FORMAT of a vertex element -> (Metal, bytes).
pub fn attribute_format(dxgi: u32) -> Res<(A, u32)> {
    Ok(match dxgi {
        2 => (A::Float4, 16),
        3 => (A::UInt4, 16),
        4 => (A::Int4, 16),
        6 => (A::Float3, 12),
        7 => (A::UInt3, 12),
        8 => (A::Int3, 12),
        10 => (A::Half4, 8),
        11 => (A::UShort4Normalized, 8),
        12 => (A::UShort4, 8),
        13 => (A::Short4Normalized, 8),
        14 => (A::Short4, 8),
        16 => (A::Float2, 8),
        17 => (A::UInt2, 8),
        18 => (A::Int2, 8),
        24 => (A::UInt1010102Normalized, 4),
        // R10G10B10A2_UINT: Metal has no vertex format for it, so it has a size only. A shader that reads it is refused
        // (`state::elements`). Reach's camouflage has it in its layout and reads none of it.
        25 => (A::Invalid, 4),
        26 => (A::FloatRG11B10, 4),
        28 => (A::UChar4Normalized, 4),
        30 => (A::UChar4, 4),
        31 => (A::Char4Normalized, 4),
        32 => (A::Char4, 4),
        34 => (A::Half2, 4),
        35 => (A::UShort2Normalized, 4),
        36 => (A::UShort2, 4),
        37 => (A::Short2Normalized, 4),
        38 => (A::Short2, 4),
        41 => (A::Float, 4),
        42 => (A::UInt, 4),
        43 => (A::Int, 4),
        49 => (A::UChar2Normalized, 2),
        50 => (A::UChar2, 2),
        51 => (A::Char2Normalized, 2),
        52 => (A::Char2, 2),
        54 => (A::Half, 2),
        56 => (A::UShortNormalized, 2),
        57 => (A::UShort, 2),
        58 => (A::ShortNormalized, 2),
        59 => (A::Short, 2),
        61 => (A::UCharNormalized, 1),
        62 => (A::UChar, 1),
        63 => (A::CharNormalized, 1),
        64 => (A::Char, 1),
        87 => (A::UChar4Normalized_BGRA, 4),
        n => return Err(format!("DXGI_FORMAT {n} has no vertex mapping")),
    })
}

/// D3D11_PRIMITIVE_TOPOLOGY -> topology class.
pub fn topology(d3d: u32) -> Res<T> {
    Ok(match d3d {
        1 => T::Point,
        2 | 3 => T::Line,
        4 | 5 => T::Triangle,
        n => return Err(format!("D3D11_PRIMITIVE_TOPOLOGY {n} is not supported")),
    })
}

pub fn blend_factor(d3d: u32, alpha: bool) -> Res<F> {
    if alpha && matches!(d3d, 3 | 4 | 9 | 10 | 16 | 17) {
        return Err(format!(
            "D3D11_BLEND {d3d} is a colour factor, which D3D11 forbids for alpha"
        ));
    }
    Ok(match d3d {
        1 => F::Zero,
        2 => F::One,
        3 => F::SourceColor,
        4 => F::OneMinusSourceColor,
        5 => F::SourceAlpha,
        6 => F::OneMinusSourceAlpha,
        7 => F::DestinationAlpha,
        8 => F::OneMinusDestinationAlpha,
        9 => F::DestinationColor,
        10 => F::OneMinusDestinationColor,
        11 => F::SourceAlphaSaturated,
        14 if alpha => F::BlendAlpha,
        15 if alpha => F::OneMinusBlendAlpha,
        14 => F::BlendColor,
        15 => F::OneMinusBlendColor,
        16 => F::Source1Color,
        17 => F::OneMinusSource1Color,
        18 => F::Source1Alpha,
        19 => F::OneMinusSource1Alpha,
        n => return Err(format!("D3D11_BLEND {n} does not exist")),
    })
}

pub fn blend_op(d3d: u32) -> Res<O> {
    Ok(match d3d {
        1 => O::Add,
        2 => O::Subtract,
        3 => O::ReverseSubtract,
        4 => O::Min,
        5 => O::Max,
        n => return Err(format!("D3D11_BLEND_OP {n} does not exist")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_numbers_are_refused() {
        assert_eq!(color_format(88), Ok(P::BGRA8Unorm));
        assert!(color_format(89).is_err() && depth_format(46).is_err());
        assert!(topology(0).is_err() && topology(35).is_err());
        assert!(texture_format(19).is_err() && attribute_format(88).is_err());
        assert!(
            [0, 12, 13, 20]
                .iter()
                .all(|f| blend_factor(*f, false).is_err())
        );
        assert!(
            [3, 4, 9, 10, 16, 17]
                .iter()
                .all(|f| blend_factor(*f, true).is_err() && blend_factor(*f, false).is_ok())
        );
        assert!([0, 6].iter().all(|o| blend_op(*o).is_err()));
    }

    #[test]
    fn depth_24_becomes_a_32_bit_float() {
        let d32 = P::Depth32Float_Stencil8;
        assert_eq!(depth_format(45), Ok((d32, d32)));
        assert_eq!(
            texture_format(45).map(|f| (f.metal, f.bytes, f.depth)),
            Ok((d32, 4, true))
        );
    }

    #[test]
    fn the_two_formats_reach_asks_for_last() {
        assert_eq!(color_format(93), Ok(P::BGRA8Unorm_sRGB));
        assert_eq!(
            texture_format(93).map(|f| (f.metal, f.bytes)),
            Ok((P::BGRA8Unorm_sRGB, 4))
        );
        assert_eq!(attribute_format(25), Ok((A::Invalid, 4)));
    }

    #[test]
    fn every_render_target_format_is_a_texture_format() {
        for dxgi in 1..=132 {
            if let Ok(p) = color_format(dxgi) {
                assert_eq!(texture_format(dxgi).map(|t| t.metal), Ok(p), "{dxgi}");
            }
        }
    }
}

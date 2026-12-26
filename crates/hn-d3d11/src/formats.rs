//! Direct3D's numbers to Metal's. The tables come from Step 0 (`tools/step0-shaders`), where they were checked against
//! the original's pixels. A number that is not here is refused by name.
use crate::Res;
use objc2_metal::{
    MTLBlendFactor, MTLCompareFunction as C, MTLPixelFormat as P, MTLPrimitiveType as T,
    MTLSamplerAddressMode as A, MTLStencilOperation as S, MTLTextureSwizzle,
};

/// How a pixel lies in the game's memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    Plain,
    /// 32-bit float depth, a stencil byte and 3 unused bytes.
    Depth32Stencil,
    /// A 24-bit whole number and a stencil byte. We store it as [`Layout::Depth32Stencil`] does.
    Depth24Stencil,
    /// One 32-bit float.
    Depth32,
    /// One 16-bit whole number.
    Depth16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub dxgi: u32,
    pub metal: P,
    /// Bytes in one block, and its side in pixels.
    pub bytes: usize,
    pub side: usize,
    pub layout: Layout,
    /// The game sees 1.0 as alpha, whatever is stored.
    pub opaque: bool,
}

impl Format {
    pub fn is_depth(&self) -> bool {
        self.layout != Layout::Plain
    }
    pub fn has_stencil(&self) -> bool {
        matches!(self.layout, Layout::Depth32Stencil | Layout::Depth24Stencil)
    }
    /// Bytes in a row and number of rows for a width and height in pixels.
    pub fn rows(&self, width: usize, height: usize) -> (usize, usize) {
        (
            width.div_ceil(self.side) * self.bytes,
            height.div_ceil(self.side),
        )
    }
}

/// A format as a shader view, a target view or a typed texture has it.
pub fn view_format(dxgi: u32) -> Res<Format> {
    let (metal, bytes) = match dxgi {
        2 => (P::RGBA32Float, 16),
        3 => (P::RGBA32Uint, 16),
        4 => (P::RGBA32Sint, 16),
        10 => (P::RGBA16Float, 8),
        11 => (P::RGBA16Unorm, 8),
        12 => (P::RGBA16Uint, 8),
        13 => (P::RGBA16Snorm, 8),
        14 => (P::RGBA16Sint, 8),
        16 => (P::RG32Float, 8),
        17 => (P::RG32Uint, 8),
        18 => (P::RG32Sint, 8),
        20 | 21 => {
            return Ok(depth(
                dxgi,
                P::Depth32Float_Stencil8,
                8,
                Layout::Depth32Stencil,
            ));
        }
        // Only the stencil bytes of a depth texture.
        22 => return Ok(depth(dxgi, P::X32_Stencil8, 8, Layout::Depth32Stencil)),
        47 => return Ok(depth(dxgi, P::X32_Stencil8, 4, Layout::Depth24Stencil)),
        24 => (P::RGB10A2Unorm, 4),
        25 => (P::RGB10A2Uint, 4),
        26 => (P::RG11B10Float, 4),
        28 => (P::RGBA8Unorm, 4),
        29 => (P::RGBA8Unorm_sRGB, 4),
        30 => (P::RGBA8Uint, 4),
        31 => (P::RGBA8Snorm, 4),
        32 => (P::RGBA8Sint, 4),
        34 => (P::RG16Float, 4),
        35 => (P::RG16Unorm, 4),
        36 => (P::RG16Uint, 4),
        37 => (P::RG16Snorm, 4),
        38 => (P::RG16Sint, 4),
        40 => return Ok(depth(dxgi, P::Depth32Float, 4, Layout::Depth32)),
        41 => (P::R32Float, 4),
        42 => (P::R32Uint, 4),
        43 => (P::R32Sint, 4),
        45 | 46 => {
            return Ok(depth(
                dxgi,
                P::Depth32Float_Stencil8,
                4,
                Layout::Depth24Stencil,
            ));
        }
        49 => (P::RG8Unorm, 2),
        50 => (P::RG8Uint, 2),
        51 => (P::RG8Snorm, 2),
        52 => (P::RG8Sint, 2),
        54 => (P::R16Float, 2),
        55 => return Ok(depth(dxgi, P::Depth16Unorm, 2, Layout::Depth16)),
        56 => (P::R16Unorm, 2),
        57 => (P::R16Uint, 2),
        58 => (P::R16Snorm, 2),
        59 => (P::R16Sint, 2),
        61 => (P::R8Unorm, 1),
        62 => (P::R8Uint, 1),
        63 => (P::R8Snorm, 1),
        64 => (P::R8Sint, 1),
        65 => (P::A8Unorm, 1),
        67 => (P::RGB9E5Float, 4),
        71 => (P::BC1_RGBA, 8),
        72 => (P::BC1_RGBA_sRGB, 8),
        74 => (P::BC2_RGBA, 16),
        75 => (P::BC2_RGBA_sRGB, 16),
        77 => (P::BC3_RGBA, 16),
        78 => (P::BC3_RGBA_sRGB, 16),
        80 => (P::BC4_RUnorm, 8),
        81 => (P::BC4_RSnorm, 8),
        83 => (P::BC5_RGUnorm, 16),
        84 => (P::BC5_RGSnorm, 16),
        85 => (P::B5G6R5Unorm, 2),
        86 => (P::BGR5A1Unorm, 2),
        87 | 88 => (P::BGRA8Unorm, 4),
        91 | 93 => (P::BGRA8Unorm_sRGB, 4),
        95 => (P::BC6H_RGBUfloat, 16),
        96 => (P::BC6H_RGBFloat, 16),
        98 => (P::BC7_RGBAUnorm, 16),
        99 => (P::BC7_RGBAUnorm_sRGB, 16),
        // Metal has the same bits under other names: every shader view of it goes through [`BGRA4`].
        115 => (P::ABGR4Unorm, 2),
        n => return Err(format!("DXGI_FORMAT {n} has no mapping")),
    };
    Ok(Format {
        dxgi,
        metal,
        bytes,
        side: if matches!(dxgi, 70..=84 | 94..=99) {
            4
        } else {
            1
        },
        layout: Layout::Plain,
        opaque: matches!(dxgi, 88 | 93),
    })
}

fn depth(dxgi: u32, metal: P, bytes: usize, layout: Layout) -> Format {
    Format {
        dxgi,
        metal,
        bytes,
        side: 1,
        layout,
        opaque: false,
    }
}

/// Where red, green, blue and alpha of B4G4R4A4 are when Metal reads the same 16 bits as ABGR4.
pub const BGRA4: [MTLTextureSwizzle; 4] = [
    MTLTextureSwizzle::Green,
    MTLTextureSwizzle::Blue,
    MTLTextureSwizzle::Alpha,
    MTLTextureSwizzle::Red,
];

/// A view that reads a depth texture without a stencil as plain numbers.
pub fn depth_read_as_red(view: u32, texture: Layout) -> bool {
    matches!(
        (view, texture),
        (41, Layout::Depth32) | (56, Layout::Depth16)
    )
}

pub fn is_typeless(dxgi: u32) -> bool {
    matches!(
        dxgi,
        1 | 5
            | 9
            | 15
            | 19
            | 23
            | 27
            | 33
            | 39
            | 44
            | 48
            | 53
            | 60
            | 70
            | 73
            | 76
            | 79
            | 82
            | 90
            | 92
            | 94
            | 97
    )
}

/// The format a texture is stored in. A typeless one takes the first member of its family.
pub fn texture_format(dxgi: u32, depth_target: bool) -> Res<Format> {
    let typed = match dxgi {
        1 => 2,
        9 => 10,
        15 => 16,
        19 => 20,
        23 => 24,
        27 => 28,
        33 => 34,
        39 if depth_target => 40,
        39 => 41,
        44 => 45,
        48 => 49,
        53 if depth_target => 55,
        53 => 56,
        60 => 61,
        70 => 71,
        73 => 74,
        76 => 77,
        79 => 80,
        82 => 83,
        90 => 87,
        92 => 88,
        94 => 95,
        97 => 98,
        n => n,
    };
    let mut f = view_format(typed)?;
    f.dxgi = dxgi;
    Ok(f)
}

/// The same bits read with and without the sRGB curve: Metal needs no notice for a view that differs only in that.
pub fn without_srgb(f: P) -> P {
    match f {
        P::RGBA8Unorm_sRGB => P::RGBA8Unorm,
        P::BGRA8Unorm_sRGB => P::BGRA8Unorm,
        P::BC1_RGBA_sRGB => P::BC1_RGBA,
        P::BC2_RGBA_sRGB => P::BC2_RGBA,
        P::BC3_RGBA_sRGB => P::BC3_RGBA,
        P::BC7_RGBAUnorm_sRGB => P::BC7_RGBAUnorm,
        f => f,
    }
}

/// `D3D11_FORMAT_SUPPORT` for what this layer can do with a format; 0 for a format it does not know.
pub fn support(dxgi: u32) -> u32 {
    // Halo CE makes textures of it without asking. The other engines ask, and go on hearing what they always heard.
    if dxgi == 115 {
        return 0;
    }
    const TEXTURE: u32 = 0x10 | 0x20 | 0x40 | 0x80;
    let mut bits = match attribute_format(dxgi) {
        Ok(_) => 0x2,
        Err(_) => 0,
    };
    if matches!(dxgi, 42 | 57) {
        bits |= 0x4; // index buffer
    }
    if is_typeless(dxgi) && texture_format(dxgi, false).is_ok() {
        return bits | (TEXTURE & !0x10) | 0x10_0000;
    }
    let Ok(f) = view_format(dxgi) else {
        return bits;
    };
    let whole = matches!(
        dxgi,
        3 | 4 | 12 | 14 | 17 | 18 | 25 | 30 | 32 | 36 | 38 | 42 | 43 | 50 | 52 | 57 | 59 | 62 | 64
    );
    let sampled_only = matches!(dxgi, 21 | 46);
    bits |= 0x20 | 0x80 | 0x1000; // 2D, cube, mipmaps
    if matches!(dxgi, 20 | 40 | 45 | 55) {
        return bits | 0x1_0000;
    }
    bits |= 0x100 | if whole { 0 } else { 0x200 };
    if sampled_only {
        return bits | 0x400;
    }
    bits |= 0x40 | 0x2_0000;
    if f.side == 1 && dxgi != 67 {
        bits |= 0x4000 | if whole { 0 } else { 0x8000 };
    }
    if matches!(dxgi, 28 | 87) {
        bits |= 0x8_0000;
    }
    bits
}

/// `DXGI_FORMAT` of a vertex element: its size in bytes.
pub fn attribute_format(dxgi: u32) -> Res<u32> {
    Ok(match dxgi {
        2..=4 => 16,
        6..=8 => 12,
        10..=14 | 16..=18 => 8,
        24..=26 | 28 | 30..=32 | 34..=38 | 41..=43 | 87 => 4,
        49..=52 | 54 | 56..=59 => 2,
        61..=64 => 1,
        n => return Err(format!("DXGI_FORMAT {n} has no vertex mapping")),
    })
}

pub fn compare(d3d: u32) -> Res<C> {
    Ok(match d3d {
        1 => C::Never,
        2 => C::Less,
        3 => C::Equal,
        4 => C::LessEqual,
        5 => C::Greater,
        6 => C::NotEqual,
        7 => C::GreaterEqual,
        8 => C::Always,
        n => return Err(format!("D3D11_COMPARISON {n} does not exist")),
    })
}

pub fn stencil_op(d3d: u32) -> Res<S> {
    Ok(match d3d {
        1 => S::Keep,
        2 => S::Zero,
        3 => S::Replace,
        4 => S::IncrementClamp,
        5 => S::DecrementClamp,
        6 => S::Invert,
        7 => S::IncrementWrap,
        8 => S::DecrementWrap,
        n => return Err(format!("D3D11_STENCIL_OP {n} does not exist")),
    })
}

pub fn address(d3d: u32) -> Res<A> {
    Ok(match d3d {
        1 => A::Repeat,
        2 => A::MirrorRepeat,
        3 => A::ClampToEdge,
        4 => A::ClampToBorderColor,
        5 => A::MirrorClampToEdge,
        n => return Err(format!("D3D11_TEXTURE_ADDRESS {n} does not exist")),
    })
}

/// The primitive, and the topology its pipeline is listed under: list or strip makes no difference there.
pub fn primitive(d3d: u32) -> Res<(T, u32)> {
    Ok(match d3d {
        1 => (T::Point, 1),
        2 => (T::Line, 2),
        3 => (T::LineStrip, 2),
        4 => (T::Triangle, 4),
        5 => (T::TriangleStrip, 4),
        n => return Err(format!("D3D11_PRIMITIVE_TOPOLOGY {n} is not supported")),
    })
}

/// `D3D11_BLEND`, checked when the state is made. A colour factor is not allowed for alpha.
pub fn blend_factor(d3d: u32, alpha: bool) -> Res<MTLBlendFactor> {
    use MTLBlendFactor as F;
    if alpha && matches!(d3d, 3 | 4 | 9 | 10 | 16 | 17) {
        return Err(format!(
            "D3D11_BLEND {d3d} is a colour factor, which Direct3D forbids for alpha"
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

/// 24-bit depth to the float we store, and back as the original's converter does it: the fraction is cut off.
pub fn depth_from_24(v: u32) -> f32 {
    (v & 0xff_ffff) as f32 / 16_777_215.0
}
pub fn depth_to_24(d: f32) -> u32 {
    (f64::from(d.clamp(0.0, 1.0)) * 16_777_215.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_bits_a_channel_are_read_in_the_right_order() {
        use objc2_foundation::{NSRange, ns_string};
        use objc2_metal::*;
        const READ: &str = "kernel void read(metal::texture2d<float> t [[texture(0)]], device metal::float4 &o [[buffer(0)]]) { o = t.read(metal::uint2(0)); }";
        let device = MTLCreateSystemDefaultDevice().unwrap();
        let d = MTLTextureDescriptor::new();
        d.setPixelFormat(view_format(115).unwrap().metal);
        d.setStorageMode(MTLStorageMode::Shared);
        let texture = device.newTextureWithDescriptor(&d).unwrap();
        // Direct3D: alpha 1, red 2, green 3, blue 4, from the highest bits down.
        let mut pixel = 0x1234u16;
        let one = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width: 1,
                height: 1,
                depth: 1,
            },
        };
        let [red, green, blue, alpha] = BGRA4;
        // SAFETY: one pixel of two bytes, one level, and a buffer as large as what the kernel writes.
        let read = unsafe {
            texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                one,
                0,
                std::ptr::NonNull::from(&mut pixel).cast(),
                2,
            );
            let view = texture
                .newTextureViewWithPixelFormat_textureType_levels_slices_swizzle(
                    MTLPixelFormat::ABGR4Unorm,
                    MTLTextureType::Type2D,
                    NSRange::new(0, 1),
                    NSRange::new(0, 1),
                    MTLTextureSwizzleChannels {
                        red,
                        green,
                        blue,
                        alpha,
                    },
                )
                .unwrap();
            let text =
                objc2_foundation::NSString::from_str(&format!("#include <metal_stdlib>\n{READ}"));
            let library = device
                .newLibraryWithSource_options_error(&text, None)
                .unwrap();
            let f = library.newFunctionWithName(ns_string!("read")).unwrap();
            let state = device
                .newComputePipelineStateWithFunction_error(&f)
                .unwrap();
            let out = device
                .newBufferWithLength_options(16, MTLResourceOptions::StorageModeShared)
                .unwrap();
            let commands = device.newCommandQueue().unwrap().commandBuffer().unwrap();
            let e = commands.computeCommandEncoder().unwrap();
            e.setComputePipelineState(&state);
            e.setTexture_atIndex(Some(&view), 0);
            e.setBuffer_offset_atIndex(Some(&out), 0, 0);
            e.dispatchThreadgroups_threadsPerThreadgroup(one.size, one.size);
            e.endEncoding();
            commands.commit();
            commands.waitUntilCompleted();
            out.contents().cast::<[f32; 4]>().read()
        };
        assert_eq!(read.map(|v| (v * 15.0).round() as u32), [2, 3, 4, 1]);
    }

    #[test]
    fn unknown_numbers_are_refused() {
        assert!(view_format(0).is_err() && view_format(116).is_err());
        assert!(compare(0).is_err() && compare(9).is_err());
        assert!(stencil_op(0).is_err() && address(6).is_err() && primitive(33).is_err());
        assert!(blend_factor(12, false).is_err() && blend_factor(3, true).is_err());
        assert!(depth_read_as_red(
            56,
            texture_format(53, true).unwrap().layout
        ));
        assert!(depth_read_as_red(
            41,
            texture_format(39, true).unwrap().layout
        ));
        assert!(!depth_read_as_red(
            56,
            texture_format(53, false).unwrap().layout
        ));
        assert!(!depth_read_as_red(
            41,
            texture_format(44, true).unwrap().layout
        ));
        assert!(attribute_format(71).is_err());
    }

    #[test]
    fn the_two_formats_reach_asks_for_last() {
        assert_eq!(attribute_format(25), Ok(4));
        let f = view_format(93).map(|f| (f.metal, f.opaque));
        assert_eq!(f, Ok((P::BGRA8Unorm_sRGB, true)));
    }

    #[test]
    fn support_bits_say_what_halo_3_asks() {
        // It asks for all of 0 to 255 and looks at bits 4 to 7 (a texture) and 14 (a render target).
        let texture = |f| support(f) & 0xf0 != 0;
        assert!([10, 24, 28, 45, 71, 77, 84, 87].into_iter().all(texture));
        assert!(!texture(0) && !texture(115) && !texture(255));
        assert!(
            support(28) & 0x4000 != 0 && support(71) & 0x4000 == 0 && support(45) & 0x4000 == 0
        );
    }
}

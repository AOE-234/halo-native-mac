//! The sole ATI conversion at 5d39b6..5d3a3c supplies two 32-byte
//! textures, ARGB8888 and DXT5, one mip and slice at a time. It ignores
//! the conversion result, so never return to it with an unwritten block.
use hn_abi::{HostFunction, host_fn, host_table, loud_stop};

#[repr(C)]
#[derive(Clone, Copy)]
struct Texture {
    size: u32,
    w: u32,
    h: u32,
    pitch: u32,
    format: u32,
    bytes: u32,
    data: *mut u8,
}
const ARGB: u32 = 1;
const DXT5: u32 = 17;
impl Texture {
    fn length(self) -> Option<u32> {
        if self.size != 32 || self.w == 0 || self.h == 0 || self.w > 16384 || self.h > 16384 {
            return None;
        }
        match self.format {
            ARGB if self.pitch >= self.w * 4 => self.pitch.checked_mul(self.h),
            DXT5 => Some(self.w.div_ceil(4) * self.h.div_ceil(4) * 16),
            _ => None,
        }
    }
}

// Little-endian ARGB8888 is stored blue first. Use the two most distant
// colours in the block, then choose the nearest reconstructed palette entry.
fn rgb565([b, g, r, _]: [u8; 4]) -> u16 {
    (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3)
}
fn unpack(c: u16) -> [u8; 3] {
    let (b, g, r) = ((c & 31) as u8, ((c >> 5) & 63) as u8, (c >> 11) as u8);
    [
        (b << 3) | (b >> 2),
        (g << 2) | (g >> 4),
        (r << 3) | (r >> 2),
    ]
}
fn distance(a: &[u8], b: &[u8]) -> i32 {
    (0..3)
        .map(|i| (i32::from(a[i]) - i32::from(b[i])).pow(2))
        .sum()
}
fn block(pixels: &[[u8; 4]; 16]) -> [u8; 16] {
    let mut lo = 255;
    let mut hi = 0;
    let mut pair = (0, 0);
    let mut span = -1;
    for (i, p) in pixels.iter().enumerate() {
        hi = hi.max(p[3]);
        lo = lo.min(p[3]);
        for q in &pixels[..=i] {
            let d = distance(p, q);
            if d > span {
                span = d;
                pair = (rgb565(*p), rgb565(*q));
            }
        }
    }
    let mut alpha = [hi, lo, 0, 0, 0, 0, 0, 0];
    for i in 1..=6 {
        alpha[i + 1] = (((7 - i) * hi as usize + i * lo as usize) / 7) as u8;
    }
    let (c0, c1) = (pair.0.max(pair.1), pair.0.min(pair.1));
    let (a, b) = (unpack(c0), unpack(c1));
    let mix = |x: [u8; 3], y: [u8; 3]| {
        std::array::from_fn(|i| ((2 * u16::from(x[i]) + u16::from(y[i])) / 3) as u8)
    };
    let palette = [a, b, mix(a, b), mix(b, a)];
    let mut bits =
        u128::from(hi) | u128::from(lo) << 8 | u128::from(c0) << 64 | u128::from(c1) << 80;
    for (i, p) in pixels.iter().enumerate() {
        let ai = (0..8).min_by_key(|&j| p[3].abs_diff(alpha[j])).unwrap();
        let ci = (0..4).min_by_key(|&j| distance(p, &palette[j])).unwrap();
        bits |= (ai as u128) << (16 + 3 * i) | (ci as u128) << (96 + 2 * i);
    }
    bits.to_le_bytes()
}
fn convert(src: Texture, dst: Texture) -> bool {
    if src.format != ARGB
        || dst.format != DXT5
        || (src.w, src.h) != (dst.w, dst.h)
        || src.data.is_null()
        || dst.data.is_null()
        || src.length().is_none_or(|n| n > src.bytes)
        || dst.length().is_none_or(|n| n > dst.bytes)
    {
        return false;
    }
    for by in 0..src.h.div_ceil(4) {
        for bx in 0..src.w.div_ceil(4) {
            let pixels = std::array::from_fn(|i| {
                let x = (bx * 4 + i as u32 % 4).min(src.w - 1);
                let y = (by * 4 + i as u32 / 4).min(src.h - 1);
                // SAFETY: the caller owns two disjoint guest mip slices.
                // The checked pitches and lengths cover every sampled texel.
                unsafe {
                    src.data
                        .add((y * src.pitch + x * 4) as usize)
                        .cast::<[u8; 4]>()
                        .read()
                }
            });
            let offset = 16 * (by * src.w.div_ceil(4) + bx);
            unsafe {
                dst.data
                    .add(offset as usize)
                    .cast::<[u8; 16]>()
                    .write(block(&pixels))
            };
        }
    }
    true
}
host_fn! {
    fn ATI_TC_DLL_CalculateBufferSize(p:*const Texture)->u32 {
        if p.is_null(){return 0}
        unsafe {p.read_unaligned()}.length().unwrap_or_else(||loud_stop("ATI_TC_DLL_CalculateBufferSize: unsupported mip"))
    }
}
host_fn! {
    fn ATI_TC_DLL_ConvertTexture(src:*const Texture,dst:*const Texture,opt:*const u32,feedback:u64)->u32 {
        if src.is_null() || dst.is_null() || opt.is_null() || feedback!=0
            || unsafe{opt.read_unaligned()}!=56
            || !convert(unsafe{src.read_unaligned()},unsafe{dst.read_unaligned()}) {
            loud_stop("ATI_TC_DLL_ConvertTexture: expected ARGB8888 to DXT5")
        }
        0
    }
}
pub const SCOPED: &[HostFunction] =
    host_table! {"aticompressdll.dll":ATI_TC_DLL_CalculateBufferSize,ATI_TC_DLL_ConvertTexture};

#[test]
fn padded_mip_and_edges() {
    let mut pixels = [[0u8, 0, 255, 255]; 6];
    pixels[4] = [255, 0, 0, 0];
    let mut out = [0xabu8; 33];
    let src = Texture {
        size: 32,
        w: 5,
        h: 1,
        pitch: 24,
        format: ARGB,
        bytes: 24,
        data: pixels.as_mut_ptr().cast(),
    };
    let dst = Texture {
        format: DXT5,
        bytes: 32,
        data: out.as_mut_ptr(),
        ..src
    };
    assert_eq!(dst.length(), Some(32));
    assert!(!convert(src, Texture { bytes: 31, ..dst }));
    assert!(convert(src, dst));
    assert_eq!(&out[..2], &[255, 255]);
    assert_eq!(&out[8..12], &[0, 248, 0, 248]);
    assert_eq!(&out[16..18], &[0, 0]);
    assert_eq!(&out[24..28], &[31, 0, 31, 0]);
    assert_eq!(out[32], 0xab);
}
#[test]
fn colour_and_alpha_indices() {
    let p = std::array::from_fn(|i| {
        if i % 2 == 0 {
            [0, 255, 0, 255]
        } else {
            [0, 0, 0, 0]
        }
    });
    let bytes = block(&p);
    assert_eq!(&bytes[..2], &[255, 0]);
    assert_eq!(&bytes[2..8], &[8, 130, 32, 8, 130, 32]);
    assert_eq!(&bytes[8..], &[224, 7, 0, 0, 68, 68, 68, 68]);
}

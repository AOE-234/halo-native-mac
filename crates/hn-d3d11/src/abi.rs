//! What Direct3D 11 and DXGI look like in memory: the structures and numbers of `d3d11.h`, `dxgi.h` and
//! `dxgiformat.h` that the games use. Every size is checked below.

pub const S_OK: u32 = 0;
pub const S_FALSE: u32 = 1;
pub const E_NOINTERFACE: u32 = 0x8000_4002;
pub const E_FAIL: u32 = 0x8000_4005;
pub const E_INVALIDARG: u32 = 0x8007_0057;
pub const DXGI_ERROR_INVALID_CALL: u32 = 0x887A_0001;
pub const DXGI_ERROR_NOT_FOUND: u32 = 0x887A_0002;
pub const DXGI_ERROR_MORE_DATA: u32 = 0x887A_0003;
pub const DXGI_ERROR_WAS_STILL_DRAWING: u32 = 0x887A_000A;

pub const FEATURE_LEVEL_11_0: u32 = 0xB000;

// D3D11_USAGE
pub const DEFAULT: u32 = 0;
pub const IMMUTABLE: u32 = 1;
pub const DYNAMIC: u32 = 2;
pub const STAGING: u32 = 3;

// D3D11_BIND_FLAG
pub const BIND_CONSTANT: u32 = 0x4;
pub const BIND_SHADER: u32 = 0x8;
pub const BIND_TARGET: u32 = 0x20;
pub const BIND_DEPTH: u32 = 0x40;
pub const BIND_UNORDERED: u32 = 0x80;

// D3D11_RESOURCE_MISC_FLAG
pub const MISC_MIPS: u32 = 0x1;
pub const MISC_CUBE: u32 = 0x4;
pub const MISC_INDIRECT: u32 = 0x10;
pub const MISC_RAW: u32 = 0x20;
pub const MISC_STRUCTURED: u32 = 0x40;
/// `SetResourceMinLOD` may be used on the texture.
pub const MISC_CLAMP: u32 = 0x80;

// D3D11_MAP
pub const MAP_READ: u32 = 1;
pub const MAP_WRITE: u32 = 2;
pub const MAP_READ_WRITE: u32 = 3;
pub const MAP_WRITE_DISCARD: u32 = 4;
pub const MAP_WRITE_NO_OVERWRITE: u32 = 5;
pub const MAP_FLAG_DO_NOT_WAIT: u32 = 0x10_0000;

pub const CLEAR_DEPTH: u32 = 1;
pub const CLEAR_STENCIL: u32 = 2;

// D3D11_QUERY
pub const QUERY_EVENT: u32 = 0;
pub const QUERY_OCCLUSION: u32 = 1;
pub const QUERY_OCCLUSION_PREDICATE: u32 = 5;
pub const GETDATA_DONOTFLUSH: u32 = 1;

pub const APPEND_ALIGNED: u32 = u32::MAX;

/// A structure the game hands over or gets back: any bit pattern is a value of it.
///
/// # Safety
/// `#[repr(C)]`, whole numbers and floats only.
pub unsafe trait Plain: Copy {}

macro_rules! plain {
    ($($(#[$meta:meta])* $name:ident($size:literal) { $($field:ident: $type:ty),* $(,)? })*) => {$(
        $(#[$meta])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name { $(pub $field: $type),* }
        // SAFETY: repr(C), and only plain numbers below.
        unsafe impl Plain for $name {}
        const _: () = assert!(size_of::<$name>() == $size);
    )*};
}
plain! {
    BufferDesc(24) { bytes: u32, usage: u32, bind: u32, cpu: u32, misc: u32, stride: u32 }
    Texture1DDesc(32) {
        width: u32, mips: u32, array: u32, format: u32, usage: u32, bind: u32, cpu: u32, misc: u32,
    }
    Texture2DDesc(44) {
        width: u32, height: u32, mips: u32, array: u32, format: u32, samples: u32, quality: u32, usage: u32, bind: u32,
        cpu: u32, misc: u32,
    }
    Texture3DDesc(36) {
        width: u32, height: u32, depth: u32, mips: u32, format: u32, usage: u32, bind: u32, cpu: u32, misc: u32,
    }
    SubresourceData(16) { data: u64, row: u32, slice: u32 }
    Mapped(16) { data: u64, row: u32, slice: u32 }
    /// `D3D11_BOX`
    Bounds(24) { left: u32, top: u32, front: u32, right: u32, bottom: u32, back: u32 }
    SrvDesc(24) { format: u32, dimension: u32, union: [u32; 4] }
    /// Also `D3D11_UNORDERED_ACCESS_VIEW_DESC`: the same fields in the same places.
    RtvDesc(20) { format: u32, dimension: u32, union: [u32; 3] }
    DsvDesc(24) { format: u32, dimension: u32, flags: u32, union: [u32; 3] }
    ElementDesc(32) {
        semantic: u64, index: u32, format: u32, slot: u32, offset: u32, per_instance: u32, step_rate: u32,
    }
    TargetBlendDesc(32) {
        enable: u32, src: u32, dst: u32, op: u32, src_alpha: u32, dst_alpha: u32, op_alpha: u32, write_mask: u8,
        unused: [u8; 3],
    }
    BlendDesc(264) { alpha_to_coverage: u32, independent: u32, targets: [TargetBlendDesc; 8] }
    FaceDesc(16) { fail: u32, depth_fail: u32, pass: u32, func: u32 }
    DepthStencilDesc(52) {
        depth_enable: u32, depth_write: u32, depth_func: u32, stencil_enable: u32, read_mask: u8, write_mask: u8,
        unused: [u8; 2], front: FaceDesc, back: FaceDesc,
    }
    RasterizerDesc(40) {
        fill: u32, cull: u32, front_ccw: u32, depth_bias: i32, depth_bias_clamp: f32, slope_bias: f32, depth_clip: u32,
        scissor: u32, multisample: u32, line_aa: u32,
    }
    SamplerDesc(52) {
        filter: u32, address: [u32; 3], lod_bias: f32, anisotropy: u32, compare: u32, border: [f32; 4], min_lod: f32,
        max_lod: f32,
    }
    QueryDesc(8) { kind: u32, misc: u32 }
    Viewport(24) { x: f32, y: f32, width: f32, height: f32, min_depth: f32, max_depth: f32 }
    Rect(16) { left: i32, top: i32, right: i32, bottom: i32 }
    ModeDesc(28) {
        width: u32, height: u32, refresh: u32, refresh_per: u32, format: u32, scan_order: u32, scaling: u32,
    }
    SwapChainDesc(72) {
        mode: ModeDesc, samples: u32, quality: u32, usage: u32, buffers: u32, unused: u32, window: u64, windowed: u32,
        swap_effect: u32, flags: u32, unused2: u32,
    }
    AdapterDesc1(312) {
        description: [u16; 128], vendor: u32, device: u32, subsystem: u32, revision: u32, video_memory: u64,
        system_memory: u64, shared_memory: u64, luid: u64, flags: u32, unused: u32,
    }
    Guid(16) { a: u32, b: u16, c: u16, d: [u8; 8] }
}

impl Default for BlendDesc {
    /// Direct3D's own default state.
    fn default() -> Self {
        Self {
            alpha_to_coverage: 0,
            independent: 0,
            targets: [TargetBlendDesc {
                enable: 0,
                src: 2,
                dst: 1,
                op: 1,
                src_alpha: 2,
                dst_alpha: 1,
                op_alpha: 1,
                write_mask: 15,
                unused: [0; 3],
            }; 8],
        }
    }
}
impl Default for DepthStencilDesc {
    fn default() -> Self {
        let face = FaceDesc {
            fail: 1,
            depth_fail: 1,
            pass: 1,
            func: 8,
        };
        Self {
            depth_enable: 1,
            depth_write: 1,
            depth_func: 2,
            stencil_enable: 0,
            read_mask: 0xff,
            write_mask: 0xff,
            unused: [0; 2],
            front: face,
            back: face,
        }
    }
}
impl Default for RasterizerDesc {
    fn default() -> Self {
        Self {
            fill: 3,
            cull: 3,
            front_ccw: 0,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_bias: 0.0,
            depth_clip: 1,
            scissor: 0,
            multisample: 0,
            line_aa: 0,
        }
    }
}

/// Copies a structure out of game memory.
///
/// # Safety
/// `address` is null or holds a `T`.
pub unsafe fn load<T: Plain>(address: u64) -> Option<T> {
    // SAFETY: the caller's promise.
    (address != 0).then(|| unsafe { (address as *const T).read_unaligned() })
}

/// Writes a structure or a pointer to game memory, unless the address is null.
///
/// # Safety
/// `address` is null or has room for a `T`.
pub unsafe fn store<T: Copy>(address: u64, value: T) {
    if address != 0 {
        // SAFETY: the caller's promise.
        unsafe { (address as *mut T).write_unaligned(value) }
    }
}

/// Entry `i` of an array in game memory, or `None` if there is no array.
///
/// # Safety
/// `array` is null or has more than `i` entries.
pub unsafe fn entry<T: Copy>(array: u64, i: u32) -> Option<T> {
    // SAFETY: the caller's promise.
    (array != 0).then(|| unsafe { (array as *const T).add(i as usize).read_unaligned() })
}

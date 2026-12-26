//! What a flat texture is made of, as Direct3D describes it.
//!
//! Depth without a stencil needs nothing here any more: `hn-d3d11` makes D32_FLOAT as it is, 4 bytes a pixel, the archive
//! finds its pipelines (`hn_metal::archive`) and the warm-up has its passes (`hn_metal::shapes::DEPTH_ALONE`).
use hn_abi::{GuestCtx, GuestFn, call_guest};

/// `D3D11_TEXTURE2D_DESC`: width, height, levels, slices, format, two for the samples, usage, bind, CPU, the rest.
pub type Texture = [u32; 11];
pub const FORMAT: usize = 4;
pub const BIND: usize = 8;
/// Of `ID3D11Texture2D`.
const GET_DESC: usize = 10;

/// # Safety
/// `texture` is a living flat texture, with the turn. `function_at` answers for `hn-d3d11`'s methods.
pub unsafe fn description(
    ctx: *mut GuestCtx,
    function_at: impl Fn(u64) -> GuestFn,
    texture: u64,
) -> Texture {
    let mut found = Texture::default();
    // SAFETY: the caller's promise.
    unsafe {
        let methods = *(texture as *const u64) as *const u64;
        let get_desc = function_at(*methods.add(GET_DESC));
        call_guest(ctx, get_desc, &[texture, &raw mut found as u64]);
    }
    found
}

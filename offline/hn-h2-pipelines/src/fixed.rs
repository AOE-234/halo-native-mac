//! The one fixed text has no inputs or resources. Assemble its ps_5_0
//! constant output directly, with the normal DXBC container checksum.
use hn_shaders::{
    Res,
    dxbc::container,
    sha256::sha256,
    texts::{Request, TextShaders},
};
fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|n| n.to_le_bytes()).collect()
}
pub fn build(src: &[u8]) -> Res<(Vec<u8>, Vec<u8>)> {
    if sha256(src).to_string() != "bb86723d06cd6231ff893b3a49dff80e287e695d0a8931973816467e7921f9a4"
    {
        return Err("unrecognized startup pixel shader".into());
    }
    let input = words(&[0, 8]);
    let mut output = words(&[1, 8, 32, 0, 0, 3, 0, 15]);
    output.extend_from_slice(b"SV_Target\0\0\0");
    let one = 1f32.to_bits();
    // dcl_output o0.xyzw; mov o0.xyzw, l(1,1,0,1); ret
    let code = words(&[
        0x50, 14, 0x03000065, 0x001020f2, 0, 0x08000036, 0x001020f2, 0, 0x4002, one, one, 0, one,
        0x0100003e,
    ]);
    let blob = container(&[(*b"ISGN", &input), (*b"OSGN", &output), (*b"SHEX", &code)]);
    let mut table = TextShaders::default();
    table.add(&Request::plain(src, "ps_5_0"), blob.clone())?;
    Ok((blob, table.write()))
}
#[test]
fn reject_unknown() {
    assert!(build(b"other").is_err())
}

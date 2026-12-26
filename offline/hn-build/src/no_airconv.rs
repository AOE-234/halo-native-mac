//! Stands in for `airconv.rs` when hn-build is built without the converter. It never makes a shader up.
use hn_shaders::{Res, package::Function, state::Variant};

/// Why `convert` cannot run.
pub const MISSING: Option<&str> = Some(
    "this hn-build has no shader converter: build it with `--features airconv`, AIRCONV_BUILD and LLVM15 (see build.rs)",
);

pub fn convert(name: &str, _code: &[u8], _variant: &Variant) -> Res<Function> {
    Err(format!("{name}: {}", MISSING.unwrap_or_default()))
}

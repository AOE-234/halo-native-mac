//! Shared parts of the Step 0 shader tools.
pub mod capture;
pub mod d3d11;
pub mod dxbc;
pub mod gpu;
pub mod metal;
pub mod ops;
pub mod replay;
pub mod resolved;
pub mod sha256;

/// Every tool stops loudly with a sentence.
pub type Res<T> = Result<T, String>;

pub fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Res<T> {
    let raw = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_slice(&raw).map_err(|e| format!("{path}: {e}"))
}

pub fn write_json<T: serde::Serialize>(path: &str, value: &T) -> Res<()> {
    let raw = serde_json::to_vec_pretty(value).map_err(|e| format!("{path}: {e}"))?;
    std::fs::write(path, raw).map_err(|e| format!("{path}: {e}"))
}

/// The value after `name` on the command line.
pub fn option(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

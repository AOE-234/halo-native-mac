//! The maths functions that only the sound companions import, for their filters. Nothing in the game itself depends on
//! their last digit, so macOS' own are used. The engine's functions are in hn-math, digit for digit as in today's app.
use hn_abi::{HostFunction, host_fn, host_table};

host_fn! { fn atan(x: f64) -> f64 { x.atan() } }
host_fn! { fn atan2(y: f64, x: f64) -> f64 { y.atan2(x) } }
host_fn! { fn ceil(x: f64) -> f64 { x.ceil() } }
host_fn! { fn cos(x: f64) -> f64 { x.cos() } }
host_fn! { fn log10(x: f64) -> f64 { x.log10() } }
host_fn! { fn round(x: f64) -> f64 { x.round() } }
host_fn! { fn tan(x: f64) -> f64 { x.tan() } }

pub static CRT_MATH: &[HostFunction] = host_table! {
    "api-ms-win-crt-math-l1-1-0.dll": atan, atan2, ceil, cos, log10, round, tan
};

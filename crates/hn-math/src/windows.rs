//! What the games' imports from `api-ms-win-crt-math-l1-1-0.dll` lead to. The list is Halo 3's, all 23 of it; the other
//! games use the same table.
//!
//! Windows also sets `errno` for a result that is out of range or undefined. These do not.
use crate::{double, single};
use hn_abi::{HostFunction, host_fn, host_table};

macro_rules! crt {
    ($($module:ident::$name:ident($($arg:ident: $type:ty),*) -> $ret:ty;)*) => {$(
        host_fn! { pub fn $name($($arg: $type),*) -> $ret { $module::$name($($arg),*) } }
    )*};
}
crt! {
    single::acosf(x: f32) -> f32;
    single::asinf(x: f32) -> f32;
    single::atan2f(y: f32, x: f32) -> f32;
    single::atanf(x: f32) -> f32;
    single::ceilf(x: f32) -> f32;
    single::cosf(x: f32) -> f32;
    single::expf(x: f32) -> f32;
    double::floor(x: f64) -> f64;
    single::floorf(x: f32) -> f32;
    double::fmod(x: f64, y: f64) -> f64;
    single::fmodf(x: f32, y: f32) -> f32;
    double::ldexp(x: f64, n: i32) -> f64;
    double::log(x: f64) -> f64;
    single::log10f(x: f32) -> f32;
    single::logf(x: f32) -> f32;
    double::pow(x: f64, y: f64) -> f64;
    single::powf(x: f32, y: f32) -> f32;
    double::sin(x: f64) -> f64;
    single::sinf(x: f32) -> f32;
    double::sqrt(x: f64) -> f64;
    single::sqrtf(x: f32) -> f32;
    single::tanf(x: f32) -> f32;
}

host_fn! {
    /// Chooses between Microsoft's own versions. Today's app has one version, does nothing and says 0; so does this.
    pub fn _set_FMA3_enable(_on: i32) -> i32 {
        0
    }
}

pub static CRT_MATH: &[HostFunction] = host_table! {
    "api-ms-win-crt-math-l1-1-0.dll":
    acosf, asinf, atan2f, atanf, ceilf, cosf, expf, floor, floorf, fmod, fmodf, ldexp, log, log10f, logf, pow, powf,
    sin, sinf, sqrt, sqrtf, tanf, _set_FMA3_enable
};

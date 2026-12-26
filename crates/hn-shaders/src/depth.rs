//! Depth bias, with 24-bit depth kept as a 32-bit float (plan 1.4). Step 0's fix, which repeated Halo 3's two biased
//! shadow draws within 2 of 16.7 million depth steps (work/reports/02b).
//!
//! Apple chips have no 24-bit depth. For a float, Metal, like Direct3D, makes the step of the constant bias smaller the
//! nearer the surface is, so a bias meant for 24 bits comes out up to 8 times too small. So the constant part becomes a
//! shift of the viewport's depth range, the same at every depth, and only the slope part is left to Metal.
//!
//! **Not covered:** a biased surface that leaves 0 to 1. Real 24-bit depth stops there, a float does not. Halo 3's
//! captured draws never do that.
use crate::Res;

/// One step of 24-bit depth, as Step 0 measured with it. Direct3D's own words make it 1 / (2^24 - 1); at Halo 3's bias
/// that differs by less than a hundredth of a step.
pub const STEP_24: f64 = 1.0 / 16_777_216.0;

/// `DXGI_FORMAT_D24_UNORM_S8_UINT`: the game asks for 24-bit depth and gets a 32-bit float.
pub fn is_widened(dsv_format: u32) -> bool {
    dsv_format == 45
}

/// The depth fields of `D3D11_RASTERIZER_DESC`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raster {
    /// `DepthBias`, in steps of the depth format.
    pub bias: i32,
    /// `SlopeScaledDepthBias`.
    pub slope: f32,
    /// `DepthBiasClamp`: the most the two together may be, or the least if negative. 0 is no limit.
    pub clamp: f32,
    /// `DepthClipEnable`.
    pub depth_clip: bool,
}

/// What `setDepthBias:slopeScale:clamp:` gets, and how far the viewport's `znear` and `zfar` move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MetalBias {
    pub constant: f32,
    pub slope: f32,
    pub clamp: f32,
    pub shift: f64,
}

/// The bias as Metal's own state. What Metal cannot express is an error, before any call: a bias on 24-bit depth without
/// depth clipping, and a slope that leads back from a limit the constant part is already past.
pub fn metal_bias(dsv_format: u32, r: &Raster) -> Res<MetalBias> {
    if r.slope.is_nan() || r.clamp.is_nan() || r.slope.is_infinite() {
        return Err(format!("depth bias {r:?} is not a number"));
    }
    // Without a constant part nothing has to move, and Metal's slope and limit are Direct3D's.
    if !is_widened(dsv_format) || r.bias == 0 {
        return Ok(MetalBias {
            constant: r.bias as f32,
            slope: r.slope,
            clamp: r.clamp,
            shift: 0.0,
        });
    }
    if !r.depth_clip {
        // Metal would stop the depth at the shifted range instead of the real one.
        return Err(format!(
            "depth bias {r:?} on 24-bit depth without depth clipping is not written yet"
        ));
    }
    let constant = f64::from(r.bias) * STEP_24;
    let limit = f64::from(r.clamp);
    if limit == 0.0 {
        return Ok(MetalBias {
            constant: 0.0,
            slope: r.slope,
            clamp: 0.0,
            shift: constant,
        });
    }
    // min(b + s, c) = b + min(s, c - b), and the same with max for a negative limit.
    let room = limit - constant;
    if room * limit > 0.0 {
        return Ok(MetalBias {
            constant: 0.0,
            slope: r.slope,
            clamp: room as f32,
            shift: constant,
        });
    }
    // The constant part alone is at or past the limit. A slope that pushes further changes nothing.
    if f64::from(r.slope) * limit >= 0.0 {
        return Ok(MetalBias {
            constant: 0.0,
            slope: 0.0,
            clamp: 0.0,
            shift: limit,
        });
    }
    // At the limit exactly, and the slope only leads away from it: nothing is left to limit.
    if room == 0.0 {
        return Ok(MetalBias {
            constant: 0.0,
            slope: r.slope,
            clamp: 0.0,
            shift: constant,
        });
    }
    Err(format!(
        "depth bias {r:?}: Metal cannot limit a slope that leads back from the limit"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const D24: u32 = 45;
    const D32: u32 = 20;

    fn raster(bias: i32, slope: f32, clamp: f32) -> Raster {
        Raster {
            bias,
            slope,
            clamp,
            depth_clip: true,
        }
    }

    /// Direct3D 11.3 functional specification 15.10, worked out exactly.
    fn direct3d(r: &Raster, z: f64, m: f64) -> f64 {
        let bias = f64::from(r.bias) * STEP_24 + f64::from(r.slope) * m;
        let c = f64::from(r.clamp);
        z + if c > 0.0 {
            bias.min(c)
        } else if c < 0.0 {
            bias.max(c)
        } else {
            bias
        }
    }

    /// The same with what `metal_bias` hands to Metal, whose rule for the slope part and clamp is Direct3D's.
    fn metal(b: &MetalBias, z: f64, m: f64) -> f64 {
        assert_eq!(
            b.constant, 0.0,
            "a constant part would be scaled by the depth"
        );
        let (s, c) = (f64::from(b.slope) * m, f64::from(b.clamp));
        let s = if c > 0.0 {
            s.min(c)
        } else if c < 0.0 {
            s.max(c)
        } else {
            s
        };
        z + b.shift + s
    }

    #[test]
    fn halo_3s_two_shadow_draws() {
        let r = raster(50331, 1.414, f32::MAX);
        let b = metal_bias(D24, &r).unwrap();
        assert_eq!((b.constant, b.slope, b.clamp), (0.0, 1.414, f32::MAX));
        assert_eq!(b.shift, 50331.0 / 16_777_216.0);
        // 2^24 or 2^24 - 1 moves this bias by less than a hundredth of a step.
        assert!((b.shift - 50331.0 / 16_777_215.0).abs() < STEP_24 / 100.0);
    }

    #[test]
    fn every_clamp_gives_direct3ds_answer_or_an_error() {
        // Edge 1, limits of 1.0 and more included. Everything it accepts has to be right.
        let (mut right, mut refused) = (0, 0);
        for bias in [-20_000_000, -50331, -1, 0, 1, 50331, 20_000_000] {
            for slope in [-2.0f32, -0.5, 0.0, 0.5, 1.414] {
                for clamp in [
                    -1.5f32,
                    -1.0,
                    -0.001,
                    0.0,
                    0.0001,
                    0.003,
                    0.5,
                    1.0,
                    1.5,
                    f32::MAX,
                ] {
                    let r = raster(bias, slope, clamp);
                    let Ok(b) = metal_bias(D24, &r) else {
                        // Only where the constant part is past the limit and the slope leads back.
                        let (b, c) = (f64::from(bias) * STEP_24, f64::from(clamp));
                        assert!((c - b) * c < 0.0 && f64::from(slope) * c < 0.0, "{r:?}");
                        refused += 1;
                        continue;
                    };
                    // Metal takes the limit as a 32-bit float, so that is how exact it can be.
                    let rounding = f64::from(b.clamp.abs().min(4.0)) * f64::from(f32::EPSILON);
                    for m in [0.0, 1e-6, 0.002, 0.7, 3.0] {
                        let (got, want) = (metal(&b, 0.5, m), direct3d(&r, 0.5, m));
                        let off = (got - want).abs();
                        assert!(
                            off <= STEP_24 / 100.0 + rounding,
                            "{r:?} at slope {m}: {got}, not {want}"
                        );
                    }
                    right += 1;
                }
            }
        }
        // By hand: 5 pairs of constant past a positive limit and 3 past a negative one, 2 slopes that lead back each.
        assert_eq!((right, refused), (334, 16));
    }

    #[test]
    fn without_depth_clipping_metals_way_is_refused() {
        let r = Raster {
            depth_clip: false,
            ..raster(5, 0.0, 0.0)
        };
        assert!(metal_bias(D24, &r).unwrap_err().contains("not written yet"));
        // Nothing to shift, nothing to refuse.
        let r = Raster {
            depth_clip: false,
            ..raster(0, 0.0, 0.5)
        };
        assert_eq!(metal_bias(D24, &r).unwrap().shift, 0.0);
    }

    #[test]
    fn other_depth_formats_keep_metals_own_bias() {
        for clip in [true, false] {
            let r = Raster {
                depth_clip: clip,
                ..raster(2, 1.0, 0.25)
            };
            let want = MetalBias {
                constant: 2.0,
                slope: 1.0,
                clamp: 0.25,
                shift: 0.0,
            };
            assert_eq!(metal_bias(D32, &r), Ok(want));
        }
    }

    #[test]
    fn nonsense_is_refused() {
        assert!(metal_bias(D24, &raster(1, f32::NAN, 0.0)).is_err());
        assert!(metal_bias(D24, &raster(1, 0.0, f32::NAN)).is_err());
        assert!(metal_bias(D32, &raster(1, f32::INFINITY, 0.0)).is_err());
    }
}

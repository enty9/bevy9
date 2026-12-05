//! Curve and color-gradient sampling and 64-entry GPU LUT baking.

use bevy_color::{Color, ColorToComponents, LinearRgba};
use bevy_math::Vec4;
use engine_protocol::{ColorGradient, FloatCurve};

/// Number of LUT samples baked for each lifetime curve uploaded to GPU uniform memory.
pub const CURVE_LUT_SAMPLES: usize = 64;

/// Number of `vec4<f32>` elements packing [`CURVE_LUT_SAMPLES`] scalar samples (`64 / 4 = 16`).
pub const CURVE_LUT_VEC4S: usize = CURVE_LUT_SAMPLES / 4;

/// Evaluates a piecewise-linear [`FloatCurve`] at normalized age `t` (`0.0..=1.0`).
#[must_use]
pub fn sample_float_curve(curve: &FloatCurve, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if curve.keys.is_empty() {
        return 1.0;
    }
    if curve.keys.len() == 1 {
        return curve.keys[0].value;
    }

    let mut sorted: Vec<(f32, f32)> = curve
        .keys
        .iter()
        .map(|k| (k.time.clamp(0.0, 1.0), k.value))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    if t <= sorted[0].0 {
        return sorted[0].1;
    }
    if let Some(last) = sorted.last()
        && t >= last.0
    {
        return last.1;
    }

    for pair in sorted.windows(2) {
        let (t0, v0) = pair[0];
        let (t1, v1) = pair[1];
        if t <= t1 {
            let span = (t1 - t0).max(1e-6);
            let alpha = ((t - t0) / span).clamp(0.0, 1.0);
            return v0 + (v1 - v0) * alpha;
        }
    }

    sorted.last().map_or(1.0, |k| k.1)
}

/// Evaluates a piecewise-linear [`ColorGradient`] at normalized age `t` (`0.0..=1.0`) in sRGB space.
#[must_use]
pub fn sample_color_gradient_srgb(gradient: &ColorGradient, t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    if gradient.stops.is_empty() {
        return [1.0, 1.0, 1.0, 1.0];
    }
    if gradient.stops.len() == 1 {
        return gradient.stops[0].color;
    }

    let mut sorted: Vec<(f32, [f32; 4])> = gradient
        .stops
        .iter()
        .map(|s| (s.time.clamp(0.0, 1.0), s.color))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    if t <= sorted[0].0 {
        return sorted[0].1;
    }
    if let Some(last) = sorted.last()
        && t >= last.0
    {
        return last.1;
    }

    for pair in sorted.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let span = (t1 - t0).max(1e-6);
            let a = ((t - t0) / span).clamp(0.0, 1.0);
            return [
                c0[0] + (c1[0] - c0[0]) * a,
                c0[1] + (c1[1] - c0[1]) * a,
                c0[2] + (c1[2] - c0[2]) * a,
                c0[3] + (c1[3] - c0[3]) * a,
            ];
        }
    }

    sorted.last().map_or([1.0; 4], |s| s.1)
}

/// Evaluates a [`ColorGradient`] at `t` and converts to linear RGBA for GPU shaders.
#[must_use]
pub fn sample_color_gradient_linear(gradient: &ColorGradient, t: f32) -> Vec4 {
    let s = sample_color_gradient_srgb(gradient, t);
    let linear: LinearRgba = Color::srgba(s[0], s[1], s[2], s[3]).into();
    Vec4::from_array(linear.to_f32_array())
}

/// Bakes a [`FloatCurve`] into 64 evenly-spaced samples packed as `[Vec4; 16]` for WGSL uniforms.
#[must_use]
pub fn bake_float_curve_lut(curve: &FloatCurve) -> [Vec4; CURVE_LUT_VEC4S] {
    let mut flat = [1.0f32; CURVE_LUT_SAMPLES];
    for (i, slot) in flat.iter_mut().enumerate() {
        let t = i as f32 / (CURVE_LUT_SAMPLES - 1) as f32;
        *slot = sample_float_curve(curve, t);
    }
    pack_curve_lut(&flat)
}

/// Packs 64 scalar samples into `[Vec4; 16]` matching `sample_curve64` in `particle_compute.wgsl`.
#[must_use]
pub fn pack_curve_lut(flat: &[f32; CURVE_LUT_SAMPLES]) -> [Vec4; CURVE_LUT_VEC4S] {
    let mut out = [Vec4::ONE; CURVE_LUT_VEC4S];
    for (i, chunk) in flat.chunks_exact(4).enumerate() {
        out[i] = Vec4::new(chunk[0], chunk[1], chunk[2], chunk[3]);
    }
    out
}

/// Samples a packed `[Vec4; 16]` LUT with linear interpolation identically to WGSL `sample_curve64`.
#[must_use]
pub fn sample_packed_curve_lut(lut: &[Vec4; CURVE_LUT_VEC4S], t: f32) -> f32 {
    let scaled = t.clamp(0.0, 1.0) * (CURVE_LUT_SAMPLES - 1) as f32;
    let i0 = (scaled.floor() as usize).min(CURVE_LUT_SAMPLES - 1);
    let i1 = (i0 + 1).min(CURVE_LUT_SAMPLES - 1);
    let frac = scaled - i0 as f32;
    let v0 = lut[i0 / 4][i0 % 4];
    let v1 = lut[i1 / 4][i1 % 4];
    v0 + (v1 - v0) * frac
}

/// Bakes a [`ColorGradient`] into 64 linear RGBA samples for WGSL uniforms.
#[must_use]
pub fn bake_color_gradient_lut(gradient: &ColorGradient) -> [Vec4; CURVE_LUT_SAMPLES] {
    let mut out = [Vec4::ONE; CURVE_LUT_SAMPLES];
    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / (CURVE_LUT_SAMPLES - 1) as f32;
        *slot = sample_color_gradient_linear(gradient, t);
    }
    out
}

/// Samples a 64-entry linear RGBA LUT with linear interpolation identically to WGSL `sample_gradient64`.
#[must_use]
pub fn sample_baked_gradient_lut(lut: &[Vec4; CURVE_LUT_SAMPLES], t: f32) -> Vec4 {
    let scaled = t.clamp(0.0, 1.0) * (CURVE_LUT_SAMPLES - 1) as f32;
    let i0 = (scaled.floor() as usize).min(CURVE_LUT_SAMPLES - 1);
    let i1 = (i0 + 1).min(CURVE_LUT_SAMPLES - 1);
    let frac = scaled - i0 as f32;
    lut[i0].lerp(lut[i1], frac)
}

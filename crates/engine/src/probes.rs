//! T3 measurement kernels: compute passes that read this frame's buffers (final image, radiance,
//! depth, normals, motion, last frame's radiance, the supersampled reference) and reduce them to
//! numbers. Each kernel is `shaders/probes/<name>.comp` and hot reloads like every other shader;
//! a new file is a new probe with no Rust changes (the generic summary returns its raw partials
//! and histogram). The known probes below get named results and a pass/fail against the
//! thresholds in docs/decisions/0003-frame-probes.md.
//!
//! A run is a number of consecutive frames. Kernels never change the world or the rendered image,
//! so runs are not part of the session log; their only side effect is the kernel output image.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::engine::Reply;
use crate::gfx::renderer::{KERNEL_BINS, KernelResult};

/// Provisional thresholds for the PG1 entry probes.
pub const SHIMMER_P95_MAX: f64 = 0.02;
pub const GRAIN_RMS_MAX: f64 = 0.02;
pub const DELTA_E_MEAN_MAX: f64 = 2.0;
pub const LUMINANCE_RATIO_TOL: f64 = 0.05;

pub struct KernelRun {
    pub id: u64,
    pub name: String,
    pub params: [f32; 8],
    pub frames: u32,
    /// Frames to render first so last frame's radiance (history) is valid.
    pub warmup: u32,
    pub issued: u32,
    pub results: Vec<KernelResult>,
    pub reply: Option<Reply>,
    pub extent: [u32; 2],
    pub context: Value,
}

impl KernelRun {
    pub fn needs_history(&self) -> bool {
        self.name == "shimmer" || self.name == "pop"
    }
}

/// Defaults per known probe; `eye_adapted` (cd/m²) and `sun_lux` describe the current frame.
pub fn default_params(name: &str, eye_adapted: f32, sun_lux: f32) -> ([f32; 8], u32) {
    let mut p = [0.0f32; 8];
    let frames = match name {
        "shimmer" => {
            // Pixels 100x darker than the adaptation level are near black on screen.
            p[0] = (eye_adapted * 0.01).max(1e-6);
            p[1] = SHIMMER_P95_MAX as f32;
            30
        }
        "grain" => {
            // Shadow: lit by the sky (and lamps) but not the sun.
            p[0] = if sun_lux > 0.0 { sun_lux * 0.25 } else { 0.0 };
            8
        }
        "darkness" => {
            p[0] = 1e-3;
            1
        }
        "pop" => {
            p[0] = (eye_adapted * 0.01).max(1e-6);
            1
        }
        _ => 1,
    };
    (p, frames)
}

/// Apply user parameters: an array of up to eight numbers, or {"p0": x, ...}.
pub fn apply_params(p: &mut [f32; 8], v: &Value) -> Result<()> {
    match v {
        Value::Null => {}
        Value::Array(a) => {
            if a.len() > 8 {
                bail!("at most 8 kernel parameters");
            }
            for (i, x) in a.iter().enumerate() {
                p[i] = x.as_f64().ok_or_else(|| anyhow::anyhow!("parameter {i} is not a number"))? as f32;
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                let i: usize = k
                    .strip_prefix('p')
                    .and_then(|n| n.parse().ok())
                    .filter(|&i| i < 8)
                    .ok_or_else(|| anyhow::anyhow!("parameter names are p0..p7, got {k}"))?;
                p[i] = x.as_f64().ok_or_else(|| anyhow::anyhow!("{k} is not a number"))? as f32;
            }
        }
        _ => bail!("params must be an array or an object"),
    }
    Ok(())
}

/// Bins summed over the run (bin 4095 is the kernel's own; it is combined by maximum).
fn sum_bins(results: &[KernelResult]) -> Vec<u64> {
    let mut bins = vec![0u64; KERNEL_BINS];
    for r in results {
        for (i, &b) in r.bins.iter().enumerate() {
            if i == KERNEL_BINS - 1 {
                bins[i] = bins[i].max(b as u64);
            } else {
                bins[i] += b as u64;
            }
        }
    }
    bins
}

fn sum_partials(results: &[KernelResult]) -> [f64; 8] {
    let mut p = [0.0; 8];
    for r in results {
        for (a, b) in p.iter_mut().zip(r.partial) {
            *a += b;
        }
    }
    p
}

/// Value at quantile `q` of a histogram whose bin i covers [i, i+1) * step.
pub fn quantile(bins: &[u64], q: f64, step: f64) -> Option<f64> {
    let n: u64 = bins[..KERNEL_BINS - 1].iter().sum();
    if n == 0 {
        return None;
    }
    let target = (q * n as f64).ceil().max(1.0) as u64;
    let mut acc = 0;
    for (i, &b) in bins[..KERNEL_BINS - 1].iter().enumerate() {
        acc += b;
        if acc >= target {
            return Some((i as f64 + 0.5) * step);
        }
    }
    Some((KERNEL_BINS - 1) as f64 * step)
}

/// Median absolute deviation about the median, for a histogram of `value + offset` in `step` bins.
pub fn mad(bins: &[u64], offset: f64, step: f64) -> Option<f64> {
    let m = quantile(bins, 0.5, step)? - offset;
    let mut d: Vec<(f64, u64)> = bins[..KERNEL_BINS - 1]
        .iter()
        .enumerate()
        .filter(|(_, b)| **b > 0)
        .map(|(i, &b)| (((i as f64 + 0.5) * step - offset - m).abs(), b))
        .collect();
    d.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n: u64 = d.iter().map(|x| x.1).sum();
    let mut acc = 0;
    for (x, b) in d {
        acc += b;
        if 2 * acc >= n {
            return Some(x);
        }
    }
    None
}

fn r4(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

fn opt(x: Option<f64>) -> Value {
    x.map(|v| json!(r4(v))).unwrap_or(Value::Null)
}

pub fn summarize(run: &KernelRun) -> Value {
    let bins = sum_bins(&run.results);
    let p = sum_partials(&run.results);
    let frames = run.results.len() as f64;
    let pixels = run.extent[0] as f64 * run.extent[1] as f64 * frames;
    let mut v = match run.name.as_str() {
        "shimmer" => {
            let n = p[2].max(1.0);
            let p95 = quantile(&bins, 0.95, 1e-3);
            json!({
                "metric": "frame-to-frame change in log luminance after reprojection",
                "mean": r4(p[0] / n), "rms": r4((p[1] / n).sqrt()),
                "p50": opt(quantile(&bins, 0.5, 1e-3)), "p95": opt(p95), "p99": opt(quantile(&bins, 0.99, 1e-3)),
                "fraction_over_threshold": r4(p[3] / n), "valid_fraction": r4(p[2] / pixels.max(1.0)),
                "threshold_p95": SHIMMER_P95_MAX,
                "pass": p95.is_some_and(|x| x <= SHIMMER_P95_MAX),
            })
        }
        "grain" => {
            // Spread about the mean: a uniform offset (the sun moved during the reference) is not grain.
            let n = p[4];
            let mean = if n > 0.0 { p[3] / n } else { 0.0 };
            let band = |k: usize| {
                if p[4 + k] > 0.0 { Some(((p[k] / p[4 + k]) - mean * mean).max(0.0).sqrt()) } else { None }
            };
            let rms: Vec<Value> = (0..3).map(|k| band(k).map_or(Value::Null, |x| json!(r4(x)))).collect();
            // Grain is judged by a robust spread (1.4826 x the median absolute deviation, which is
            // sigma for Gaussian noise): the rms is dominated by a few tenths of a percent of pixels
            // on sub-pixel shadow edges, where two finite sample sets disagree about coverage. That
            // is edge sampling, not grain, and the rms bands still report it (docs/decisions/0009).
            // The reference's own noise is left in, so this errs high: build a long reference
            // (verify uses 256 frames). Subtracting its mean variance, as the rms bands do, over-
            // corrects here because that mean is dominated by the same few edge pixels.
            // Of the deviation less its local mean (grain.comp) and about the median, so light that
            // drifts during the reference build (dusk) is not counted.
            let sigma = mad(&bins, 2.0, 1e-3).map(|m| 1.4826 * m);
            json!({
                "metric": "spread of log radiance against the supersampled reference, shaded surface interiors",
                "sigma": opt(sigma.map(r4)),
                "bands_px": [1, 2, 4], "rms": rms, "mean_log_ratio": r4(mean),
                "samples": [p[4], p[5], p[6]],
                "shadow_ceiling_lux": run.params[0],
                "threshold_sigma": GRAIN_RMS_MAX,
                "pass": sigma.is_some_and(|x| x <= GRAIN_RMS_MAX),
            })
        }
        "delta_e" => {
            // p[4] counts the pixels inside the distance range when one is given.
            let pixels = if p[4] > 0.0 { p[4] } else { pixels };
            let mean = p[0] / pixels.max(1.0);
            let ratio = if p[3] > 0.0 { p[2] / p[3] } else { f64::NAN };
            json!({
                "metric": "CIEDE2000 against the supersampled reference, same display mapping",
                "mean": r4(mean), "p50": opt(quantile(&bins, 0.5, 0.01)), "p95": opt(quantile(&bins, 0.95, 0.01)),
                "fraction_over_2": r4(p[1] / pixels.max(1.0)),
                "luminance_ratio": if ratio.is_finite() { json!(r4(ratio)) } else { Value::Null },
                "threshold": {"mean_delta_e": DELTA_E_MEAN_MAX, "luminance_ratio_tol": LUMINANCE_RATIO_TOL},
                "pass": mean <= DELTA_E_MEAN_MAX && (ratio - 1.0).abs() <= LUMINANCE_RATIO_TOL,
            })
        }
        "seam" => {
            // Profiles in 0.5 m rings, and the step at each near-field radius: the mean over the
            // metre just outside against the metre just inside, as a fraction of their mean.
            let ring = |lo: f64, hi: f64| {
                let (mut n, mut c, mut l) = (0u64, 0u64, 0u64);
                for b in ((lo * 10.0) as usize)..((hi * 10.0) as usize).min(480) {
                    n += bins[b];
                    c += bins[1000 + b];
                    l += bins[2000 + b];
                }
                if n < 200 { None } else { Some((c as f64 / n as f64 / 100.0, l as f64 / n as f64 / 100.0 - 10.0)) }
            };
            let profile: Vec<Value> = (0..96)
                .filter_map(|k| {
                    ring(k as f64 * 0.5, k as f64 * 0.5 + 0.5).map(|(c, l)| json!([k as f64 * 0.5, r4(c), r4(l)]))
                })
                .collect();
            let steps: Vec<Value> = crate::nearfield::LEVELS
                .iter()
                .map(|lv| {
                    let r = lv.radius;
                    match (ring(r - 1.0, r), ring(r, r + 1.0)) {
                        (Some(a), Some(b)) => json!({"radius": r,
                            "contrast_step": r4((b.0 - a.0) / (0.5 * (a.0 + b.0)).max(1e-6)),
                            "log_luminance_step": r4(b.1 - a.1)}),
                        _ => json!({"radius": r, "contrast_step": null, "log_luminance_step": null}),
                    }
                })
                .collect();
            json!({
                "metric": "displayed fine contrast and log luminance of the ground by distance (0.5 m rings: [m, contrast, log L])",
                "steps": steps, "profile": profile,
            })
        }
        "pop" => {
            // The first frame compares against a history copied before the run: left out.
            let bins = sum_bins(run.results.get(1..).unwrap_or(&[]));
            let max = bins[..KERNEL_BINS - 1].iter().rposition(|&b| b > 0).map(|i| (i as f64 + 0.5) * 1e-3);
            json!({
                "metric": "mean change in log luminance over 8x8 blocks from the last frame, after reprojection",
                "blocks": bins[..KERNEL_BINS - 1].iter().sum::<u64>(),
                "p50": opt(quantile(&bins, 0.5, 1e-3)), "p99": opt(quantile(&bins, 0.99, 1e-3)),
                "p999": opt(quantile(&bins, 0.999, 1e-3)), "max": opt(max),
            })
        }
        "nan" => json!({
            "metric": "pixels whose radiance is not finite (NaN or infinity), summed over the frames",
            "radiance": p[0], "history": p[1], "pixels": p[2], "pass": p[0] == 0.0 && p[1] == 0.0,
        }),
        "darkness" => {
            let max_ratio = f32::from_bits(bins[KERNEL_BINS - 1] as u32) as f64;
            json!({
                "metric": "pixels brighter than their registered emitters allow",
                "violations": p[0], "checked": p[1],
                "mean_excess": if p[0] > 0.0 { json!(r4(p[2] / p[0])) } else { json!(0.0) },
                "max_ratio_over_bound": if p[0] > 0.0 { json!(r4(max_ratio)) } else { Value::Null },
                "p99_ratio_to_bound": opt(quantile(&bins, 0.99, 1e-3)),
                "tolerance": run.params[0],
                "pass": p[0] == 0.0,
            })
        }
        _ => {
            let nonzero: Vec<Value> =
                bins.iter().enumerate().filter(|(_, b)| **b > 0).take(256).map(|(i, b)| json!([i, b])).collect();
            json!({"partials": p, "bins_nonzero": nonzero})
        }
    };
    v["probe"] = json!(run.name);
    v["frames"] = json!(run.results.len());
    v["first_frame"] = json!(run.results.first().map(|r| r.frame));
    v["params"] = json!(run.params);
    v["context"] = run.context.clone();
    v
}

/// Sub-pixel jitter for reference sample `i`: Halton(2, 3), centred on the pixel.
pub fn jitter(i: u32) -> [f32; 2] {
    fn halton(mut i: u32, b: u32) -> f32 {
        let (mut f, mut r) = (1.0f32, 0.0f32);
        i += 1;
        while i > 0 {
            f /= b as f32;
            r += f * (i % b) as f32;
            i /= b;
        }
        r
    }
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mad_ignores_offset_and_tails() {
        let mut bins = vec![0u64; KERNEL_BINS];
        // Values -0.1 +- 0.01 around an offset of 2, plus a few far outliers.
        bins[1890] = 25;
        bins[1900] = 50;
        bins[1910] = 25;
        bins[10] = 3;
        bins[4000] = 3;
        let m = mad(&bins, 2.0, 1e-3).unwrap();
        assert!((m - 0.01).abs() < 1e-9, "{m}");
    }

    #[test]
    fn quantile_finds_bin_centre() {
        let mut bins = vec![0u64; KERNEL_BINS];
        bins[10] = 90;
        bins[20] = 10;
        assert_eq!(quantile(&bins, 0.5, 1.0), Some(10.5));
        assert_eq!(quantile(&bins, 0.95, 1.0), Some(20.5));
        bins[KERNEL_BINS - 1] = 1_000_000; // the kernel's own bin is not part of the histogram
        assert_eq!(quantile(&bins, 0.95, 1.0), Some(20.5));
    }

    #[test]
    fn jitter_stays_inside_the_pixel() {
        for i in 0..256 {
            let j = jitter(i);
            assert!(j.iter().all(|x| (-0.5..0.5).contains(x)));
        }
        assert_eq!(jitter(0), [0.0, 1.0 / 3.0 - 0.5]);
    }

    #[test]
    fn params_parse() {
        let mut p = [0.0; 8];
        apply_params(&mut p, &json!([1, 2.5])).unwrap();
        apply_params(&mut p, &json!({"p7": 3})).unwrap();
        assert_eq!(p, [1.0, 2.5, 0.0, 0.0, 0.0, 0.0, 0.0, 3.0]);
        assert!(apply_params(&mut p, &json!({"x": 1})).is_err());
    }
}

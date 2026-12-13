//! Survey the terrain around the site: height range, slopes, the horizon elevation angle by
//! bearing, and a hillshade. A dev tool, not generation, so libm is fine here.
#![allow(clippy::disallowed_methods)]
fn main() {
    let seed = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let n: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(401);
    let spacing: f64 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(150.0);
    let t = std::time::Instant::now();
    let p = linger_planet::Planet::generate(seed);
    let patch = p.patch(n, spacing);
    let h = &patch.heights;
    let (mn, mx) = h.iter().fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
    println!("level {} min {mn:.0} max {mx:.0}  {:.0} ms", patch.level, t.elapsed().as_secs_f64() * 1e3);
    let eye = patch.height(0.0, 0.0) + 1.7;
    let half = patch.half_extent();
    for b in 0..16 {
        let a = b as f64 / 16.0 * std::f64::consts::TAU;
        let (mut best, mut at) = (-90.0f64, 0.0);
        let mut d = 200.0;
        while d < half * 0.98 {
            let (x, z) = (a.sin() * d, -a.cos() * d);
            let e = (patch.height(x, z) - eye).atan2(d).to_degrees();
            if e > best {
                best = e;
                at = d;
            }
            d *= 1.02;
        }
        println!("bearing {:5.1}  horizon {best:6.2} deg at {:6.1} km", b as f64 * 22.5, at / 1000.0);
    }
    // Slope distribution and a hillshade (sun from the north-west, 45 degrees up).
    let at = |i: usize, j: usize| h[j.min(n - 1) * n + i.min(n - 1)];
    let mut slopes = Vec::new();
    let mut img = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let a = (at(i + 1, j) - at(i.saturating_sub(1), j)) / (2.0 * spacing);
            let b = (at(i, j + 1) - at(i, j.saturating_sub(1))) / (2.0 * spacing);
            slopes.push((a * a + b * b).sqrt());
            let (nx, ny) = (-a, -b);
            let l = (nx * nx + ny * ny + 1.0).sqrt();
            let d = (nx * -0.5 + ny * -0.5 + std::f64::consts::FRAC_1_SQRT_2) / l;
            img.push((d.clamp(0.0, 1.0) * 255.0) as u8);
        }
    }
    slopes.sort_by(f64::total_cmp);
    let q = |f: f64| slopes[((slopes.len() - 1) as f64 * f) as usize];
    println!("slope p50 {:.3} p90 {:.3} p99 {:.3} max {:.3}", q(0.5), q(0.9), q(0.99), q(1.0));
    let path = std::env::args().nth(4).unwrap_or("far.pgm".into());
    let mut out = format!("P5\n{n} {n}\n255\n").into_bytes();
    out.extend(img);
    std::fs::write(path, out).unwrap();
}

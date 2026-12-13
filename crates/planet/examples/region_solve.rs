//! Solve band B for a region file and write a hillshade with the rock layers tinted, plus numbers.
//! cargo run --release -p linger-planet --example region_solve -- regions/mojave-block.json 512 out.ppm
use linger_planet::band_b::Region;
use linger_planet::region::RegionInput;
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = RegionInput::from_json(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    let n: usize = a.get(2).map(|s| s.parse().unwrap()).unwrap_or(256);
    let t = std::time::Instant::now();
    let r = Region::solve(&input, 1, n);
    let secs = t.elapsed().as_secs_f64();
    let (lo, hi) = r.z.iter().fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
    // Slopes (steepest descent to the receiver) and their spread.
    let mut slopes: Vec<f64> = (0..n * n)
        .filter(|&k| r.receiver[k] as usize != k)
        .map(|k| {
            let rr = r.receiver[k] as usize;
            let d = if k % n != rr % n && k / n != rr / n { r.cell * std::f64::consts::SQRT_2 } else { r.cell };
            (r.z[k] - r.z[rr]) / d
        })
        .collect();
    slopes.sort_by(|a, b| a.total_cmp(b));
    let q = |p: f64| slopes[((slopes.len() - 1) as f64 * p) as usize];
    let lakes = r.playa.iter().filter(|&&l| l).count();
    println!(
        "{{\"n\": {n}, \"cell_m\": {:.1}, \"secs\": {secs:.2}, \"z_lo\": {lo:.1}, \"z_hi\": {hi:.1}, \"lake_frac\": {:.3}, \"slope_p50\": {:.3}, \"slope_p90\": {:.3}, \"slope_p99\": {:.3}, \"hash\": \"{:016x}\"}}",
        r.cell,
        lakes as f64 / (n * n) as f64,
        q(0.5),
        q(0.9),
        q(0.99),
        r.hash()
    );
    if let Ok(raw) = std::env::var("RAW") {
        let bytes: Vec<u8> = r.z.iter().flat_map(|&v| (v as f32).to_le_bytes()).collect();
        std::fs::write(raw, bytes).unwrap();
    }
    if let Ok(spec) = std::env::var("PATCH") {
        // PATCH="x,z,size,out.ppm": band C's ground at 2 m around region point (x, z), hillshaded.
        let p: Vec<&str> = spec.split(',').collect();
        let (cx, cz, size): (f64, f64, f64) = (p[0].parse().unwrap(), p[1].parse().unwrap(), p[2].parse().unwrap());
        let field = linger_planet::band_c::RegionField::new(input.clone(), Region::from_bytes(&r.to_bytes()).unwrap());
        let m = (size / 2.0) as usize;
        let coarse = std::env::var("COARSE").is_ok();
        let t = std::time::Instant::now();
        let h: Vec<f64> = (0..m * m)
            .map(|k| {
                let (x, z) = (cx - size / 2.0 + (k % m) as f64 * 2.0, cz - size / 2.0 + (k / m) as f64 * 2.0);
                if coarse { field.coarse_height(x, z) } else { field.height(x, z) }
            })
            .collect();
        // Heights beside the picture, little-endian f32, for scripts/terrain_stats.py.
        let raw: Vec<u8> = h.iter().flat_map(|v| (*v as f32).to_le_bytes()).collect();
        std::fs::write(format!("{}.f32", p[3]), raw).unwrap();
        eprintln!("patch {m}x{m} in {:.2} s", t.elapsed().as_secs_f64());
        let mut f = std::io::BufWriter::new(std::fs::File::create(p[3]).unwrap());
        writeln!(f, "P6 {m} {m} 255").unwrap();
        for j in 0..m {
            for i in 0..m {
                let hh = |a: usize, b: usize| h[b.min(m - 1) * m + a.min(m - 1)];
                let dx = (hh(i + 1, j) - hh(i.saturating_sub(1), j)) / 4.0;
                let dz = (hh(i, j + 1) - hh(i, j.saturating_sub(1))) / 4.0;
                let len = (dx * dx + dz * dz + 1.0).sqrt();
                let sh = ((dx * 0.58 + 0.57 + dz * 0.58) / len).max(0.0);
                let v = ((0.15 + 0.85 * sh).clamp(0.0, 1.0) * 255.0) as u8;
                f.write_all(&[v, v, v]).unwrap();
            }
        }
    }
    if std::env::var("PROFILE").is_ok() {
        let j = n / 2;
        let row: Vec<String> = (0..n).step_by((n / 32).max(1)).map(|i| format!("{:.0}", r.z[j * n + i])).collect();
        println!("row {j}: {}", row.join(" "));
    }
    if let Some(out) = a.get(3) {
        let mut f = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
        writeln!(f, "P6 {n} {n} 255").unwrap();
        for j in 0..n {
            for i in 0..n {
                let k = j * n + i;
                let zz = |a: usize, b: usize| r.z[b.min(n - 1) * n + a.min(n - 1)];
                let dx = (zz(i + 1, j) - zz(i.saturating_sub(1), j)) / (2.0 * r.cell);
                let dz = (zz(i, j + 1) - zz(i, j.saturating_sub(1))) / (2.0 * r.cell);
                // Light from the north-west, 35 degrees up.
                let (lx, ly, lz) = (-0.58, 0.57, -0.58);
                let len = (dx * dx + dz * dz + 1.0).sqrt();
                let sh = ((-dx * lx + ly - dz * lz) / len).max(0.0);
                let tint = if r.playa[k] {
                    [0.8, 0.78, 0.7]
                } else if r.loose[k] > 2.0 {
                    [0.78, 0.7, 0.55]
                } else {
                    input.layer(r.layer[k] as usize).tint
                };
                let ch = r.area[k] > 1e6;
                let px: Vec<u8> = (0..3)
                    .map(|c| {
                        let v = if ch { [0.2, 0.35, 0.7][c] } else { tint[c] * (0.25 + 1.1 * sh) };
                        (v.clamp(0.0, 1.0) * 255.0) as u8
                    })
                    .collect();
                f.write_all(&px).unwrap();
            }
        }
    }
}

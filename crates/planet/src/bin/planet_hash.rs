//! Prints the generator's pinned digests for a seed, for cross-machine comparison (W1, S13).
//! Usage: planet-hash [seed]
fn main() {
    let seed = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let t = std::time::Instant::now();
    let p = linger_planet::Planet::generate(seed);
    let gen_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = std::time::Instant::now();
    let hashes = p.hashes();
    let hash_ms = t.elapsed().as_secs_f64() * 1e3;
    let out = serde_json::json!({
        "seed": seed,
        "arch": std::env::consts::ARCH,
        "os": std::env::consts::OS,
        "hashes": hashes,
        "site": p.site,
        "summary": p.global.summary(),
        "astronomy": p.astro,
        "ms": {"generate": gen_ms.round(), "hashes": hash_ms.round()},
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    // --map FILE: an equirectangular 720x360 RGB map (raw bytes) of biomes shaded by elevation.
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--map") {
        let path = &args[i + 1];
        let (w, h) = (720usize, 360usize);
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            // sin(latitude) is linear in y here (equal-area rows), so no trigonometry is needed.
            let s = 1.0 - (y as f64 + 0.5) / h as f64 * 2.0;
            let c = (1.0 - s * s).sqrt();
            for x in 0..w {
                let t = (x as f64 + 0.5) / w as f64 * 2.0 - 1.0; // longitude / pi
                // Longitude by a rational approximation of cos/sin is fine for a picture.
                let a = t * std::f64::consts::PI;
                let d = [c * approx_cos(a), s, c * approx_sin(a)];
                let k = p.global.index_of(d);
                let e = p.global.elevation[k];
                use linger_planet::Biome::*;
                let col: [f64; 3] = match p.global.biome[k] {
                    Ocean => [20.0, 50.0, 110.0],
                    Ice => [235.0, 240.0, 245.0],
                    Tundra => [150.0, 150.0, 120.0],
                    BorealForest => [40.0, 90.0, 60.0],
                    TemperateForest => [50.0, 120.0, 50.0],
                    Grassland => [130.0, 160.0, 70.0],
                    Shrubland => [160.0, 150.0, 90.0],
                    ColdDesert => [190.0, 175.0, 140.0],
                    HotDesert => [225.0, 190.0, 120.0],
                    Savanna => [180.0, 170.0, 80.0],
                    TropicalForest => [20.0, 100.0, 30.0],
                };
                let shade =
                    if e < 0.0 { 0.6 + 0.4 * (1.0 + e / 6000.0).max(0.0) } else { 0.75 + 0.25 * (e / 4000.0).min(1.0) };
                let site = p.global.index_of(p.site.dir) == k;
                for ch in col {
                    px.push(if site { 255 } else { (ch * shade).min(255.0) as u8 });
                }
            }
        }
        std::fs::write(path, px).unwrap();
    }
}

#[allow(clippy::disallowed_methods, reason = "only draws a picture; never generated content")]
fn approx_cos(a: f64) -> f64 {
    a.cos()
}

#[allow(clippy::disallowed_methods, reason = "only draws a picture; never generated content")]
fn approx_sin(a: f64) -> f64 {
    a.sin()
}

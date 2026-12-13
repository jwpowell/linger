//! Clast cover and size distribution of a surface over a 1 m square (dev tool).
use linger_planet::micro::Micro;
use linger_planet::wash::Surface;
use std::collections::HashMap;
fn main() {
    let m = Micro { seed: 1, toward: [0.94, 0.34], max_grain_m: 0.37 };
    let mut area: HashMap<u64, usize> = HashMap::new();
    let n = 1000;
    let mut cover = 0;
    for j in 0..n {
        for i in 0..n {
            let s = m.sample(Surface::Pavement, 10.0 + i as f64 * 0.001, 10.0 + j as f64 * 0.001);
            if s.clast {
                cover += 1;
                *area.entry(s.clast_id).or_default() += 1;
            }
        }
    }
    println!("cover {:.2}", cover as f64 / (n * n) as f64);
    let mut sizes: Vec<f64> = area.values().map(|&a| 2.0 * (a as f64 / std::f64::consts::PI).sqrt()).collect();
    sizes.sort_by(f64::total_cmp);
    let q = |f: f64| sizes[((sizes.len() - 1) as f64 * f) as usize];
    println!(
        "{} clasts; equivalent diameter mm p50 {:.0} p90 {:.0} p99 {:.0} max {:.0}",
        sizes.len(),
        q(0.5),
        q(0.9),
        q(0.99),
        q(1.0)
    );
    let big: usize = area.values().filter(|&&a| a > 1200).sum();
    println!("area share of clasts over 4 cm: {:.2}", big as f64 / (n * n) as f64);
}

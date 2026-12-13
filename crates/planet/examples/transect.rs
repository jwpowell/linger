//! Band C along a short line, finely sampled, for diagnosing small-scale shape:
//! `transect REGION.json X Z DX DZ LEN STEP` prints distance, height, band B height.
use linger_planet::band_b::Region;
use linger_planet::band_c::RegionField;
use linger_planet::region::RegionInput;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = RegionInput::from_json(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    let p: Vec<f64> = a[2..8].iter().map(|s| s.parse().unwrap()).collect();
    let cache = format!("cache/region-{:016x}-1-512.bin", input.hash());
    let r =
        Region::from_bytes(&std::fs::read(&cache).expect("run the game once to solve and cache the region")).unwrap();
    let f = RegionField::new(input, r);
    let mut t = 0.0;
    while t <= p[4] {
        let (x, z) = (p[0] + p[2] * t, p[1] + p[3] * t);
        let s = f.surface(x, z);
        println!(
            "{t:.2} {:.3} {:.3} wash {:.2} thread {:.2} slope {:.3}",
            f.height(x, z),
            f.coarse_height(x, z),
            s.wash,
            s.thread,
            s.slope
        );
        t += p[5];
    }
}

//! Print the wash dressing for a seed: flow, strata and placement counts.
fn main() {
    let seed = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let t = std::time::Instant::now();
    let p = linger_planet::Planet::generate(seed);
    let (_, w) = p.wash(513, 0.5);
    println!("{:#?}", w.flow);
    for l in &w.strata {
        println!("{:6.2} {:5.2} {:?}", l.top, l.thickness, l.deposit);
    }
    let mut counts = std::collections::BTreeMap::new();
    for pl in &w.placements {
        *counts.entry(format!("{:?}", pl.item)).or_insert(0) += 1;
    }
    println!("{counts:?}");
    let mut surf = std::collections::BTreeMap::new();
    for s in &w.surface {
        *surf.entry(format!("{s:?}")).or_insert(0) += 1;
    }
    println!("{surf:?}  {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
}

//! Places worth standing in a region, found by rules on its fields (no coordinates, I18): the
//! playtest's suggested stops and the sites W6's scatter check surveys. Each rule names a kind of
//! place by what the solve made there, so a second region file gets its own.

use crate::band_c::RegionField;

/// A suggested stop: where to stand (region metres) and which way to look (a unit vector in x, z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub name: &'static str,
    pub x: f64,
    pub z: f64,
    pub look: [f64; 2],
}

/// A fan found by its rules: band B cells from its head down to its toe, and where it ends.
#[derive(Clone, Debug)]
pub struct Fan {
    pub path: Vec<usize>,
    /// The cell the toe drains into: a playa cell, or the flat or edge the fan runs out on.
    pub end: usize,
}

/// The longest fan: of the loose cells a bare-rock cell drains into (where a channel leaves the
/// rock), the one whose water runs farthest over loose, sloping ground (over 0.2%) before it
/// reaches a playa, a flat or rock again; ties to the one with more water. None if the region has
/// no rock or no loose ground.
pub fn largest_fan(f: &RegionField) -> Option<Fan> {
    let r = &f.region;
    let n = r.n;
    let mut fed_from_rock = vec![false; n * n];
    for m in 0..n * n {
        let k = r.receiver[m] as usize;
        if k != m && r.loose[m] < 0.5 {
            fed_from_rock[k] = true;
        }
    }
    let follow = |head: usize| {
        let mut path = vec![head];
        let end = loop {
            let k = *path.last().unwrap();
            let next = r.receiver[k] as usize;
            if next == k {
                break k;
            }
            let (dx, dz) = ((k % n) as f64 - (next % n) as f64, (k / n) as f64 - (next / n) as f64);
            let slope = (r.z[k] - r.z[next]) / ((dx * dx + dz * dz).sqrt() * r.cell);
            if r.playa[next] || r.loose[next] < 0.5 || slope < 0.002 {
                break next;
            }
            path.push(next);
        };
        Fan { path, end }
    };
    (0..n * n).filter(|&k| fed_from_rock[k] && r.loose[k] > 2.0 && !r.playa[k]).map(follow).max_by(|a, b| {
        let (ha, hb) = (a.path[0], b.path[0]);
        a.path.len().cmp(&b.path.len()).then(r.area[ha].total_cmp(&r.area[hb])).then(hb.cmp(&ha))
    })
}

/// The five suggested stops: crest, canyon floor, fan head, mid-fan wash, and the fan's end (the
/// playa's edge where it has one).
pub fn stops(f: &RegionField) -> Vec<Stop> {
    let r = &f.region;
    let n = r.n;
    let centre = |k: usize| (((k % n) as f64 + 0.5) * r.cell, ((k / n) as f64 + 0.5) * r.cell);
    let toward = |a: usize, b: usize| {
        let ((ax, az), (bx, bz)) = (centre(a), centre(b));
        let (dx, dz) = (bx - ax, bz - az);
        let l = (dx * dx + dz * dz).sqrt();
        if l > 0.0 { [dx / l, dz / l] } else { [0.0, -1.0] }
    };
    let downstream = |k: usize| {
        // A few cells on, so the view follows the valley rather than one step's direction.
        let mut m = k;
        for _ in 0..4 {
            m = r.receiver[m] as usize;
        }
        toward(k, m)
    };
    let inner = |k: usize| {
        let (i, j) = (k % n, k / n);
        i > 2 && j > 2 && i < n - 3 && j < n - 3
    };
    let mut out = Vec::new();
    let fan = largest_fan(f);
    // Crest: the highest ground, looking toward the fan (out over the range to the basin).
    if let Some(top) = (0..n * n).filter(|&k| inner(k)).max_by(|&a, &b| r.z[a].total_cmp(&r.z[b]).then(b.cmp(&a))) {
        let look = fan.as_ref().map(|f| toward(top, f.path[0])).unwrap_or([0.0, -1.0]);
        let (x, z) = centre(top);
        out.push(Stop { name: "Crest", x, z, look });
    }
    // Canyon floor: the bare-rock cell carrying the most water, away from the region's edge.
    if let Some(c) = (0..n * n)
        .filter(|&k| inner(k) && r.loose[k] < 0.5 && r.receiver[k] as usize != k)
        .max_by(|&a, &b| r.area[a].total_cmp(&r.area[b]).then(b.cmp(&a)))
    {
        let (x, z) = centre(c);
        out.push(Stop { name: "Canyon floor", x, z, look: downstream(c) });
    }
    if let Some(fan) = fan {
        let head = fan.path[0];
        let (x, z) = centre(head);
        out.push(Stop { name: "Fan head", x, z, look: downstream(head) });
        let mid = fan.path[fan.path.len() / 2];
        let (x, z) = centre(mid);
        out.push(Stop { name: "Mid-fan wash", x, z, look: downstream(mid) });
        let toe = *fan.path.last().unwrap();
        let (x, z) = centre(toe);
        let name = if r.playa[fan.end] { "Playa edge" } else { "Fan toe" };
        out.push(Stop { name, x, z, look: toward(toe, fan.end) });
    }
    out
}

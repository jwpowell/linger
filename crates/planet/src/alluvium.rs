//! Alluvium against the foot of a range: the fill that decides where rock ends and floor begins.
//!
//! The solve makes rock that rises from a basin's floor along a line of the block field, a smooth
//! curve, so every spur of a range ended on that curve and the range looked cut out and pasted on
//! its basin. A real front is ragged because its foot is buried: sediment stands against it as
//! deep as it could be heaped from the basin, far up the canyons, whose floors are low and gentle,
//! and a little way up the spurs, which are steep. The line between rock and floor is where the
//! two surfaces meet, and it is drawn by the range's own relief.
//!
//! So a slope is given for every cell, the steepest that sediment lies at there (`slope`: steep
//! under a front, gentler out on the floor, nothing high in the range), and the ground is raised
//! to the lowest surface that is nowhere below the solved ground and falls no faster than that
//! slope toward any neighbour: sediment heaped from the low ground upward. Where the solved ground
//! is steeper it stands out of the fill as rock. The fill is a flood whose surface rises as it
//! goes (a priority flood from the lowest ground up, by Dijkstra's order), so it has no pits and
//! no cliffs, and it reaches round a spur only as far as the sediment could.
//!
//! The flood measures distance along the lattice's eight directions, so its surface is made of
//! flat panels that face eight ways, and from above they show. In a window the surface is then
//! let down onto the true one (`settle`: the eikonal equation with the solved ground as an
//! obstacle, by fast sweeping), which the flood's surface is nowhere below.
//!
//! No part of the solve: the next level starts from the ground without it and fills its own.

use crate::erode::Level;

/// Width of a bucket of the flood's queue (m): the most a cell can be raised out of turn.
const STEP: f32 = 1.0 / 64.0;
/// The most rounds of four sweeps the surface is settled by, and the move of a cell (m) under
/// which it counts as settled.
const ROUNDS: usize = 12;
const SETTLED: f32 = 0.02;
/// The fill covers a cell where it lies this deep (m).
const COVERS: f32 = 0.05;

/// Raises ground `h` to the fill (module comment). `slope` is the slope sediment lies at by cell;
/// where it is 0 the ground stays as it is. Returns the cells the fill covers.
pub(crate) fn fill(lv: &Level, h: &mut [f32], slope: &[f32]) -> Vec<bool> {
    let lat = &lv.lat;
    let open = |c: usize| lv.land[c] && slope[c] > 0.0;
    let mut done: Vec<bool> = (0..lat.n).map(|c| !open(c)).collect();
    let ground = h.to_vec();
    let (mut low, mut top) = (f32::MAX, f32::MIN);
    for c in (0..lat.n).filter(|&c| !done[c]) {
        low = low.min(h[c]);
        top = top.max(h[c]);
    }
    if low > top {
        return vec![false; lat.n];
    }
    // The ground beside the open cells may lie lower than any of them.
    let mut best = vec![f32::MAX; lat.n];
    let mut seeds: Vec<(f32, u32)> = Vec::new();
    for k in (0..lat.n).filter(|&k| !done[k]) {
        for (d, &c) in lat.nbr8(k).iter().enumerate() {
            if done[c] {
                let v = h[c] + slope[k] * lat.len(k, d) as f32;
                if v < best[k] {
                    best[k] = v;
                }
            }
        }
        if best[k] < f32::MAX {
            seeds.push((best[k], k as u32));
            low = low.min(best[k]);
        }
    }
    let nb = ((top - low) / STEP) as usize + 2;
    let slot = |v: f32| (((v - low) / STEP).max(0.0) as usize).min(nb - 1);
    let mut buckets: Vec<Vec<(f32, u32)>> = vec![Vec::new(); nb];
    for s in seeds {
        buckets[slot(s.0)].push(s);
    }
    for b in 0..nb {
        // Cells join this bucket while it empties.
        let mut i = 0;
        while i < buckets[b].len() {
            let (v, k) = buckets[b][i];
            let k = k as usize;
            i += 1;
            if done[k] {
                continue;
            }
            done[k] = true;
            let g = v.max(h[k]);
            h[k] = g;
            for (d, &m) in lat.nbr8(k).iter().enumerate() {
                if done[m] {
                    continue;
                }
                let v = g + slope[m] * lat.len(k, d) as f32;
                if v < best[m] {
                    best[m] = v;
                    buckets[slot(v).max(b)].push((v, m as u32));
                }
            }
        }
        buckets[b] = Vec::new();
    }
    drop((buckets, best, done));
    if lat.n == lat.nf {
        settle(lv, &ground, h, slope);
    }
    (0..lat.n).map(|c| h[c] > ground[c] + COVERS).collect()
}

/// Lets the flood's surface `h` down onto the surface that rises by `slope` whichever way the
/// lower ground lies, and is nowhere below `ground`. For a window: its land lies inside its rim,
/// so every neighbour of a land cell is in it.
fn settle(lv: &Level, ground: &[f32], h: &mut [f32], slope: &[f32]) {
    let lat = &lv.lat;
    let n = lat.ne;
    // The rise across a cell (m); 0 where the ground stays.
    let rise: Vec<f32> =
        (0..lat.n)
            .map(|c| {
                if lv.land[c] && slope[c] > 0.0 { slope[c] * 0.5 * (lat.len(c, 0) + lat.len(c, 2)) as f32 } else { 0.0 }
            })
            .collect();
    for _ in 0..ROUNDS {
        let mut moved = 0f32;
        for sweep in 0..4 {
            for jj in 1..n - 1 {
                let j = if sweep & 2 == 0 { jj } else { n - 1 - jj };
                for ii in 1..n - 1 {
                    let c = j * n + if sweep & 1 == 0 { ii } else { n - 1 - ii };
                    let s = rise[c];
                    if s <= 0.0 {
                        continue;
                    }
                    let (a, b) = (h[c - 1].min(h[c + 1]), h[c - n].min(h[c + n]));
                    let (lo, hi) = (a.min(b), a.max(b));
                    let v = if hi - lo >= s {
                        lo + s
                    } else {
                        0.5 * (lo + hi + (2.0 * s * s - (hi - lo) * (hi - lo)).sqrt())
                    };
                    let v = v.max(ground[c]);
                    if v < h[c] {
                        moved = moved.max(h[c] - v);
                        h[c] = v;
                    }
                }
            }
        }
        if moved < SETTLED {
            break;
        }
    }
}

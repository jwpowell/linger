//! Relief statistics: the numbers that compare a heightfield with real elevation data (M1:
//! "Mountain fronts are as steep as real ones (50 to 70% slopes where ranges are young), and slope
//! and drainage statistics of a generated region sit within the range of real elevation data for
//! the same kind of terrain"). The same code measures generated windows and the reference DEMs
//! (scripts/dem_fetch.py, docs/references/dem.md), so the two are compared like for like.
//!
//! Measures, all over a grid of heights with spacings dx, dy in metres (about 30 m):
//! - slope: gradient magnitude by central differences, as percentiles and the share over 50%;
//! - front gradient: the steepest of four directions over a 1 km baseline, which is what "a
//!   mountain front at 50 to 70%" means on a map (a single 30 m pixel can be a cliff);
//! - local relief: height range in 5 km windows;
//! - pits: closed depressions, as the share of area that filling raises by more than 2 m;
//! - drainage: D8 flow on the filled surface, then the slope-area exponent (concavity θ in
//!   S = k A^-θ, 0.3 to 0.7 in real channels: Whipple and Tucker 1999) and Hack's exponent
//!   (L = c A^h, about 0.5 to 0.6: Hack 1957, Rigon et al. 1996).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    pub dx_m: f64,
    pub dy_m: f64,
    /// Slope gradient (rise over run) percentiles at the grid spacing.
    pub slope_p50: f64,
    pub slope_p90: f64,
    pub slope_p99: f64,
    /// Share of cells steeper than 50%.
    pub slope_over_50: f64,
    /// Steepest-direction gradient over a 1 km baseline.
    pub front_p90: f64,
    pub front_p99: f64,
    /// Height range in 5 km windows (m), median and 90th percentile.
    pub relief5_p50: f64,
    pub relief5_p90: f64,
    /// Share of cells that filling closed depressions raises by more than 2 m.
    pub pit_share: f64,
    /// Concavity θ: S = k A^-θ fitted over channel cells (A from 1 km² up).
    pub concavity: f64,
    /// Hack's exponent h: L = c A^h fitted over cells from 0.1 km² up.
    pub hack: f64,
    /// Share of the steeper half of cells whose downslope direction lies within 10° of a grid
    /// axis, over the share isotropic ground gives (2/9): about 1 on real ground, above it where
    /// a lattice shows.
    pub axis_bias: f64,
    /// Lattice seams: for block sizes 2 to 64 cells, the mean height step across block
    /// boundaries over the mean step across other lines; the largest. About 1 on real ground.
    pub seam: f64,
}

/// Percentile (0..1) of a slice, by sorting a copy.
fn pct(v: &[f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() - 1) as f64 * q).round() as usize]
}

/// Least-squares slope of y on x.
fn fit(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len() as f64;
    if x.len() < 3 {
        return f64::NAN;
    }
    let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (a, b) in x.iter().zip(y) {
        sxy += (a - mx) * (b - my);
        sxx += (a - mx) * (a - mx);
    }
    sxy / sxx
}

/// Fit log y against log x on medians of logarithmic bins of x (a quarter decade wide), so the
/// many small values do not outweigh the few large ones. Bins with fewer than 20 points are
/// dropped.
fn binned_loglog(x: &[f64], y: &[f64], x_min: f64, x_max: f64) -> f64 {
    let mut bins: std::collections::BTreeMap<i64, Vec<f64>> = Default::default();
    for (&a, &b) in x.iter().zip(y) {
        if a >= x_min && a <= x_max && b > 0.0 {
            bins.entry((a.log10() * 4.0).floor() as i64).or_default().push(b.log10());
        }
    }
    let (mut bx, mut by) = (Vec::new(), Vec::new());
    for (k, v) in bins {
        if v.len() >= 20 {
            bx.push((k as f64 + 0.5) / 4.0);
            by.push(pct(&v, 0.5));
        }
    }
    fit(&bx, &by)
}

/// Priority flood fill (Barnes et al. 2014) from the grid's edge: every cell drains off the
/// grid. Returns the filled heights (raised by a tiny epsilon per step so flats drain) and each
/// cell's D8 receiver (usize::MAX at the edge), and the order cells were reached.
fn fill_and_route(h: &[f64], w: usize, ht: usize) -> (Vec<f64>, Vec<usize>, Vec<usize>) {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let key = |e: f64| {
        let b = e.to_bits();
        if b >> 63 == 1 { !b } else { b | (1 << 63) }
    };
    let n = w * ht;
    let mut filled = h.to_vec();
    let mut recv = vec![usize::MAX; n];
    let mut done = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut heap = BinaryHeap::new();
    for j in 0..ht {
        for i in 0..w {
            if i == 0 || j == 0 || i == w - 1 || j == ht - 1 {
                let k = j * w + i;
                done[k] = true;
                heap.push(Reverse((key(filled[k]), k)));
            }
        }
    }
    while let Some(Reverse((_, c))) = heap.pop() {
        order.push(c);
        let (ci, cj) = ((c % w) as i64, (c / w) as i64);
        for (di, dj) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let (ni, nj) = (ci + di, cj + dj);
            if ni < 0 || nj < 0 || ni >= w as i64 || nj >= ht as i64 {
                continue;
            }
            let k = nj as usize * w + ni as usize;
            if done[k] {
                continue;
            }
            done[k] = true;
            filled[k] = filled[k].max(filled[c] + 1e-4);
            heap.push(Reverse((key(filled[k]), k)));
        }
    }
    // D8 receivers on the filled surface: steepest descent among the eight neighbours.
    for c in 0..n {
        let (ci, cj) = ((c % w) as i64, (c / w) as i64);
        if ci == 0 || cj == 0 || ci == w as i64 - 1 || cj == ht as i64 - 1 {
            continue;
        }
        let mut best = (0.0, usize::MAX);
        for (di, dj) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let k = (cj + dj) as usize * w + (ci + di) as usize;
            let d = if di != 0 && dj != 0 { std::f64::consts::SQRT_2 } else { 1.0 };
            let s = (filled[c] - filled[k]) / d;
            if s > best.0 {
                best = (s, k);
            }
        }
        recv[c] = best.1;
    }
    (filled, recv, order)
}

/// Cells in closed hollows: where filling to drain off the grid raises the ground by more than
/// `depth` metres (the `pits` statistic counts these with depth 2).
pub fn hollows(h: &[f64], w: usize, ht: usize, depth: f64) -> Vec<bool> {
    let (filled, _, _) = fill_and_route(h, w, ht);
    filled.iter().zip(h).map(|(f, e)| f - e > depth).collect()
}

/// M2.5 rung 2, "Valleys join and lead downhill to the sea, and there are no fields of closed
/// hollows", as numbers over a w x ht grid of heights. Water leaves at the grid's edge and at
/// `outlet` cells (the sea). Land is every cell that is not an outlet.
#[derive(Clone, Copy, Debug, Default)]
pub struct Drain {
    /// Share of land that filling to the nearest outlet raises by more than `depth`.
    pub hollow: f64,
    /// Share of land whose steepest-descent path on the ground as it is (unfilled) ends in a
    /// closed hollow deeper than `depth`, instead of at an outlet or the edge: land whose water
    /// does not get out.
    pub stranded: f64,
    /// The largest single hollow (8-connected cells raised by more than `depth`), as a share of land.
    pub largest: f64,
    /// Closed hollows deeper than `depth` per 1,000 land cells (each counted once, at its lowest cell).
    pub per_k: f64,
}

pub fn drain_measure(h: &[f64], outlet: &[bool], w: usize, ht: usize, depth: f64) -> Drain {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let key = |e: f64| {
        let b = e.to_bits();
        if b >> 63 == 1 { !b } else { b | (1 << 63) }
    };
    const N8: [(i64, i64); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
    let n = w * ht;
    let edge = |c: usize| {
        let (i, j) = (c % w, c / w);
        i == 0 || j == 0 || i == w - 1 || j == ht - 1
    };
    let mut filled = h.to_vec();
    let mut done = vec![false; n];
    let mut heap = BinaryHeap::new();
    for c in 0..n {
        if edge(c) || outlet[c] {
            done[c] = true;
            heap.push(Reverse((key(filled[c]), c)));
        }
    }
    while let Some(Reverse((_, c))) = heap.pop() {
        let (ci, cj) = ((c % w) as i64, (c / w) as i64);
        for (di, dj) in N8 {
            let (ni, nj) = (ci + di, cj + dj);
            if ni < 0 || nj < 0 || ni >= w as i64 || nj >= ht as i64 {
                continue;
            }
            let k = nj as usize * w + ni as usize;
            if !done[k] {
                done[k] = true;
                filled[k] = filled[k].max(filled[c]);
                heap.push(Reverse((key(filled[k]), k)));
            }
        }
    }
    let land = (0..n).filter(|&c| !outlet[c]).count().max(1) as f64;
    let deep: Vec<bool> = (0..n).map(|c| !outlet[c] && filled[c] - h[c] > depth).collect();
    // Steepest descent on the ground as it is; a cell with no lower neighbour is a pit.
    let mut recv = vec![usize::MAX; n];
    for c in 0..n {
        if edge(c) || outlet[c] {
            continue;
        }
        let (ci, cj) = ((c % w) as i64, (c / w) as i64);
        let mut best = (0.0, usize::MAX);
        for (di, dj) in N8 {
            let k = (cj + dj) as usize * w + (ci + di) as usize;
            let d = if di != 0 && dj != 0 { std::f64::consts::SQRT_2 } else { 1.0 };
            let s = (h[c] - h[k]) / d;
            if s > best.0 {
                best = (s, k);
            }
        }
        recv[c] = best.1;
    }
    // Where each path ends, lowest cells first so a receiver is always settled before its donors.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| h[a].total_cmp(&h[b]).then(a.cmp(&b)));
    let mut stuck = vec![false; n];
    let mut pits = 0usize;
    for &c in &order {
        if edge(c) || outlet[c] {
            continue;
        }
        stuck[c] = match recv[c] {
            usize::MAX => {
                let s = filled[c] - h[c] > depth;
                pits += s as usize;
                s
            }
            r => stuck[r],
        };
    }
    let stranded = stuck.iter().filter(|&&s| s).count() as f64 / land;
    // Largest connected hollow.
    let mut seen = vec![false; n];
    let mut largest = 0usize;
    for s in 0..n {
        if !deep[s] || seen[s] {
            continue;
        }
        seen[s] = true;
        let (mut stack, mut size) = (vec![s], 0usize);
        while let Some(c) = stack.pop() {
            size += 1;
            let (ci, cj) = ((c % w) as i64, (c / w) as i64);
            for (di, dj) in N8 {
                let (ni, nj) = (ci + di, cj + dj);
                if ni < 0 || nj < 0 || ni >= w as i64 || nj >= ht as i64 {
                    continue;
                }
                let k = nj as usize * w + ni as usize;
                if deep[k] && !seen[k] {
                    seen[k] = true;
                    stack.push(k);
                }
            }
        }
        largest = largest.max(size);
    }
    Drain {
        hollow: deep.iter().filter(|&&d| d).count() as f64 / land,
        stranded,
        largest: largest as f64 / land,
        per_k: pits as f64 * 1000.0 / land,
    }
}

/// The grid measures alone (seam, axis bias) of a w x ht grid of heights, as `measure` has them;
/// cells with no slope at all (sea set flat) are left out of the axis share. Also the seam ratio
/// at each block size 2, 4, ... (the seam is their maximum).
/// Axis bias of walls straight over several cells (M2.5 rung 3): the share of steep ground facing
/// within 10 degrees of a lattice axis, over the share with no bias (2/9), read on the heights
/// smoothed over `scales` cells ([1 2 1] passes, 2 s^2 of them per axis, a Gaussian of s cells).
/// `grid_measure`'s axis reads single cells, where cell-scale roughness hides a wall that runs
/// straight for kilometres; this reads the wall. Only the window's inside, past the blur's reach.
pub fn wall_axis(h: &[f64], w: usize, ht: usize, dx: f64, dy: f64, scales: &[usize]) -> Vec<f64> {
    let mut out = Vec::new();
    for &s in scales {
        let passes = 2 * s * s;
        let mut a = h.to_vec();
        let mut b = a.clone();
        for _ in 0..passes {
            for j in 0..ht {
                for i in 0..w {
                    let (l, r) = (i.saturating_sub(1), (i + 1).min(w - 1));
                    b[j * w + i] = 0.25 * (a[j * w + l] + 2.0 * a[j * w + i] + a[j * w + r]);
                }
            }
            for j in 0..ht {
                for i in 0..w {
                    let (u, d) = (j.saturating_sub(1), (j + 1).min(ht - 1));
                    a[j * w + i] = 0.25 * (b[u * w + i] + 2.0 * b[j * w + i] + b[d * w + i]);
                }
            }
        }
        let m = (3 * s).min(w / 4).max(1);
        let at = |i: usize, j: usize| a[j * w + i];
        let mut g = Vec::new();
        for j in m..ht - m {
            for i in m..w - m {
                let gx = (at(i + 1, j) - at(i - 1, j)) / (2.0 * dx);
                let gy = (at(i, j + 1) - at(i, j - 1)) / (2.0 * dy);
                g.push((gx, gy, (gx * gx + gy * gy).sqrt()));
            }
        }
        let mags: Vec<f64> = g.iter().map(|x| x.2).collect();
        let med = pct(&mags, 0.5);
        let (mut steep, mut on_axis) = (0usize, 0usize);
        for &(gx, gy, mg) in &g {
            if mg > med && mg > 0.0 {
                steep += 1;
                let (p, q) = (gx.abs(), gy.abs());
                if p.min(q) < 0.176_326_980_708_464_97 * p.max(q) {
                    on_axis += 1;
                }
            }
        }
        out.push(on_axis as f64 / steep.max(1) as f64 / (2.0 / 9.0));
    }
    out
}

pub fn grid_measure(h: &[f64], w: usize, ht: usize, dx: f64, dy: f64) -> (f64, f64, Vec<f64>) {
    let at = |i: usize, j: usize| h[j * w + i];
    let mut g = Vec::new();
    for j in 1..ht - 1 {
        for i in 1..w - 1 {
            let gx = (at(i + 1, j) - at(i - 1, j)) / (2.0 * dx);
            let gy = (at(i, j + 1) - at(i, j - 1)) / (2.0 * dy);
            if gx != 0.0 || gy != 0.0 {
                g.push((gx, gy));
            }
        }
    }
    let mags: Vec<f64> = g.iter().map(|(a, b)| (a * a + b * b).sqrt()).collect();
    let med = pct(&mags, 0.5);
    let (mut steep, mut on_axis) = (0usize, 0usize);
    for (&(gx, gy), &m) in g.iter().zip(&mags) {
        if m > med {
            steep += 1;
            let (a, b) = (gx.abs(), gy.abs());
            if a.min(b) < 0.176_326_980_708_464_97 * a.max(b) {
                on_axis += 1;
            }
        }
    }
    let axis = on_axis as f64 / steep.max(1) as f64 / (2.0 / 9.0);
    let mut seam: f64 = 0.0;
    let mut per = Vec::new();
    let mut p = 2;
    while p <= 64 && p * 4 < w.min(ht) {
        let (mut on, mut non, mut off, mut noff) = (0.0, 0usize, 0.0, 0usize);
        for j in 1..ht {
            for i in 1..w {
                let sx = (at(i, j) - at(i - 1, j)).abs();
                let sy = (at(i, j) - at(i, j - 1)).abs();
                if i % p == 0 {
                    (on, non) = (on + sx, non + 1)
                } else {
                    (off, noff) = (off + sx, noff + 1)
                }
                if j % p == 0 { (on, non) = (on + sy, non + 1) } else { (off, noff) = (off + sy, noff + 1) }
            }
        }
        if off > 0.0 {
            let ratio = (on / non as f64) / (off / noff as f64);
            if std::env::var_os("RELIEF_SEAMS").is_some() {
                eprintln!("  seam p={p}: {ratio:.3}");
            }
            seam = seam.max(ratio);
            per.push(ratio);
        } else {
            per.push(f64::NAN);
        }
        p *= 2;
    }
    (seam, axis, per)
}

/// Statistics of a w x ht grid of heights (row-major), spacings dx (along a row) and dy in metres.
pub fn measure(h: &[f64], w: usize, ht: usize, dx: f64, dy: f64) -> Stats {
    assert_eq!(h.len(), w * ht);
    let at = |i: usize, j: usize| h[j * w + i];
    let mut s = Stats { dx_m: dx, dy_m: dy, ..Default::default() };

    // Slope at the grid spacing.
    let mut slope = Vec::with_capacity(w * ht);
    for j in 1..ht - 1 {
        for i in 1..w - 1 {
            let gx = (at(i + 1, j) - at(i - 1, j)) / (2.0 * dx);
            let gy = (at(i, j + 1) - at(i, j - 1)) / (2.0 * dy);
            slope.push((gx * gx + gy * gy).sqrt());
        }
    }
    s.slope_p50 = pct(&slope, 0.5);
    s.slope_p90 = pct(&slope, 0.9);
    s.slope_p99 = pct(&slope, 0.99);
    // Aspect against the grid axes, over the steeper half.
    let med = pct(&slope, 0.5);
    let (mut steep, mut on_axis) = (0usize, 0usize);
    for j in 1..ht - 1 {
        for i in 1..w - 1 {
            let gx = (at(i + 1, j) - at(i - 1, j)) / (2.0 * dx);
            let gy = (at(i, j + 1) - at(i, j - 1)) / (2.0 * dy);
            if (gx * gx + gy * gy).sqrt() > med {
                steep += 1;
                let (a, b) = (gx.abs(), gy.abs());
                // Within 10° of an axis: the smaller component under tan(10°) of the larger.
                if a.min(b) < 0.176_326_980_708_464_97 * a.max(b) {
                    on_axis += 1;
                }
            }
        }
    }
    s.axis_bias = on_axis as f64 / steep.max(1) as f64 / (2.0 / 9.0);
    // Seams: steps across lines i = multiple of p (between columns i - 1 and i) and rows alike.
    let mut seam: f64 = 0.0;
    let mut p = 2;
    while p <= 64 && p * 4 < w.min(ht) {
        let (mut on, mut non, mut off, mut noff) = (0.0, 0usize, 0.0, 0usize);
        for j in 1..ht {
            for i in 1..w {
                let sx = (at(i, j) - at(i - 1, j)).abs();
                let sy = (at(i, j) - at(i, j - 1)).abs();
                if i % p == 0 {
                    (on, non) = (on + sx, non + 1)
                } else {
                    (off, noff) = (off + sx, noff + 1)
                }
                if j % p == 0 { (on, non) = (on + sy, non + 1) } else { (off, noff) = (off + sy, noff + 1) }
            }
        }
        let ratio = (on / non as f64) / (off / noff as f64);
        if std::env::var_os("RELIEF_SEAMS").is_some() {
            eprintln!("  seam p={p}: {ratio:.3}");
        }
        seam = seam.max(ratio);
        p *= 2;
    }
    s.seam = seam;
    s.slope_over_50 = slope.iter().filter(|&&g| g > 0.5).count() as f64 / slope.len() as f64;

    // Front gradient: the steepest of the two axes and two diagonals over about 1 km.
    let (ri, rj) = ((500.0 / dx).round().max(1.0) as usize, (500.0 / dy).round().max(1.0) as usize);
    let mut front = Vec::new();
    for j in (rj..ht - rj).step_by(2) {
        for i in (ri..w - ri).step_by(2) {
            let ax = (at(i + ri, j) - at(i - ri, j)).abs() / (2.0 * ri as f64 * dx);
            let ay = (at(i, j + rj) - at(i, j - rj)).abs() / (2.0 * rj as f64 * dy);
            let dl = 2.0 * ((ri as f64 * dx).powi(2) + (rj as f64 * dy).powi(2)).sqrt();
            let d1 = (at(i + ri, j + rj) - at(i - ri, j - rj)).abs() / dl;
            let d2 = (at(i + ri, j - rj) - at(i - ri, j + rj)).abs() / dl;
            front.push(ax.max(ay).max(d1).max(d2));
        }
    }
    s.front_p90 = pct(&front, 0.9);
    s.front_p99 = pct(&front, 0.99);

    // Local relief in 5 km windows, on a coarse stride.
    let (wi, wj) = ((2500.0 / dx).round() as usize, (2500.0 / dy).round() as usize);
    let mut rel = Vec::new();
    if w > 2 * wi && ht > 2 * wj {
        let step_i = (wi / 2).max(1);
        let step_j = (wj / 2).max(1);
        for j in (wj..ht - wj).step_by(step_j) {
            for i in (wi..w - wi).step_by(step_i) {
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for jj in (j - wj..=j + wj).step_by(2) {
                    for ii in (i - wi..=i + wi).step_by(2) {
                        lo = lo.min(at(ii, jj));
                        hi = hi.max(at(ii, jj));
                    }
                }
                rel.push(hi - lo);
            }
        }
    }
    s.relief5_p50 = pct(&rel, 0.5);
    s.relief5_p90 = pct(&rel, 0.9);

    // Drainage.
    let (filled, recv, order) = fill_and_route(h, w, ht);
    let n = w * ht;
    s.pit_share = (0..n).filter(|&k| filled[k] - h[k] > 2.0).count() as f64 / n as f64;
    let cell_area = dx * dy;
    let mut area = vec![cell_area; n];
    let mut length = vec![0.0f64; n];
    // Highest first: every donor is done before its receiver.
    for &c in order.iter().rev() {
        let r = recv[c];
        if r == usize::MAX {
            continue;
        }
        area[r] += area[c];
        let (ci, cj, ri2, rj2) = (c % w, c / w, r % w, r / w);
        let d = (((ci as f64 - ri2 as f64) * dx).powi(2) + ((cj as f64 - rj2 as f64) * dy).powi(2)).sqrt();
        length[r] = length[r].max(length[c] + d);
    }
    // Channel slope on the unfilled heights (the filled surface is flat in pits), from the cell
    // to its receiver; only cells that fall.
    let (mut sa, mut ss, mut ha, mut hl) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for c in 0..n {
        let r = recv[c];
        if r == usize::MAX {
            continue;
        }
        let (ci, cj, ri2, rj2) = (c % w, c / w, r % w, r / w);
        let d = (((ci as f64 - ri2 as f64) * dx).powi(2) + ((cj as f64 - rj2 as f64) * dy).powi(2)).sqrt();
        let drop = h[c] - h[r];
        if drop > 0.0 {
            sa.push(area[c]);
            ss.push(drop / d);
        }
        ha.push(area[c]);
        hl.push(length[c] + d);
    }
    let a_max = area.iter().copied().fold(0.0, f64::max);
    s.concavity = -binned_loglog(&sa, &ss, 1e6, a_max / 10.0);
    s.hack = binned_loglog(&ha, &hl, 1e5, a_max / 10.0);
    s
}

/// Hack's exponent of a given drainage network (decision 0025): `recv[k]` is the cell k drains
/// to, `usize::MAX` where it leaves the grid. Area and longest flow path accumulate from the heads
/// down in topological order; the fit is `binned_loglog` over cells from 0.1 km² up to a tenth of
/// the largest area, as `measure` does on D8 flow. Returns (h, largest area in m²).
pub fn network_hack(recv: &[usize], w: usize, dx: f64, dy: f64) -> (f64, f64) {
    let n = recv.len();
    let mut indeg = vec![0u32; n];
    for &r in recv {
        if r != usize::MAX {
            indeg[r] += 1;
        }
    }
    let mut stack: Vec<usize> = (0..n).filter(|&k| indeg[k] == 0).collect();
    let mut area = vec![dx * dy; n];
    let mut length = vec![0.0f64; n];
    let (mut ha, mut hl) = (Vec::new(), Vec::new());
    while let Some(c) = stack.pop() {
        let r = recv[c];
        if r == usize::MAX {
            continue;
        }
        let (ci, cj, ri, rj) = (c % w, c / w, r % w, r / w);
        let d = (((ci as f64 - ri as f64) * dx).powi(2) + ((cj as f64 - rj as f64) * dy).powi(2)).sqrt();
        ha.push(area[c]);
        hl.push(length[c] + d);
        area[r] += area[c];
        length[r] = length[r].max(length[c] + d);
        indeg[r] -= 1;
        if indeg[r] == 0 {
            stack.push(r);
        }
    }
    let a_max = area.iter().copied().fold(0.0, f64::max);
    (binned_loglog(&ha, &hl, 1e5, a_max / 10.0), a_max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plane_has_its_slope_and_no_pits() {
        let (w, h) = (200, 200);
        let z: Vec<f64> = (0..w * h).map(|k| 0.3 * 30.0 * (k % w) as f64).collect();
        let s = measure(&z, w, h, 30.0, 30.0);
        assert!((s.slope_p50 - 0.3).abs() < 1e-9 && (s.front_p99 - 0.3).abs() < 1e-9, "{s:?}");
        assert_eq!(s.pit_share, 0.0);
    }

    #[test]
    fn a_bowl_is_a_pit() {
        let (w, h) = (100, 100);
        let z: Vec<f64> = (0..w * h)
            .map(|k| {
                let (x, y) = ((k % w) as f64 - 50.0, (k / w) as f64 - 50.0);
                (x * x + y * y).sqrt().min(40.0)
            })
            .collect();
        let s = measure(&z, w, h, 30.0, 30.0);
        assert!(s.pit_share > 0.4, "{s:?}");
    }
}

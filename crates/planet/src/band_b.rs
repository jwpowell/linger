//! Band B (W6): the region from about 10 km down to tens of metres, made by rivers cutting against
//! uplift through layered rock. One solve over the whole region on a square grid, run once and kept.
//!
//! Each step: rock rises; water is routed to the region's open edges by a priority flood (Barnes et
//! al. 2014), which gives every closed hollow its spill level and every cell a place in a stack where
//! receivers come before donors; each cell drains down its steepest descent over the filled surface;
//! channels cut by the stream-power law with m = 0.5 and n = 1, solved implicitly in stack order
//! (Braun and Willett 2013), so the only non-arithmetic operation is the exactly rounded square root
//! (P4); the load carried down is laid where the flow can no longer hold it, and fills hollows from
//! where it enters (a delta building out toward the spill), so a basin that cannot be filled keeps a
//! flat floor below its spill; hillslopes creep by diffusion; no slope stands steeper than its
//! material allows. Erodibility and the steepest slope come from the bed the surface cuts at each
//! cell, so resistant beds stand as benches and cliffs by themselves. Nothing here knows a landform
//! or a coordinate (I18): all of it follows from `RegionInput`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::det::{self, Hasher};
use crate::region::RegionInput;

/// How far a neighbour's drop may fall short of the steepest and still take the water.
const JITTER: f64 = 0.3;

/// Passes of the erosion-deposition solve per step.
const PASSES: usize = 6;

/// D8 neighbour offsets and their distances in cells.
const N8: [(i32, i32, f64); 8] = [
    (1, 0, 1.0),
    (-1, 0, 1.0),
    (0, 1, 1.0),
    (0, -1, 1.0),
    (1, 1, std::f64::consts::SQRT_2),
    (-1, 1, std::f64::consts::SQRT_2),
    (1, -1, std::f64::consts::SQRT_2),
    (-1, -1, std::f64::consts::SQRT_2),
];

/// The solved region: fields on an n by n grid of cells `cell` metres wide, cell (i, j) centred at
/// ((i + 0.5) cell, (j + 0.5) cell).
pub struct Region {
    pub n: usize,
    pub cell: f64,
    /// Surface elevation (m).
    pub z: Vec<f64>,
    /// Where each cell drains (itself at an open edge).
    pub receiver: Vec<u32>,
    /// Cells in drainage order: every receiver comes before its donors.
    pub stack: Vec<u32>,
    /// Contributing area (m²).
    pub area: Vec<f64>,
    /// How far the rock has risen here over the run (m).
    pub risen: Vec<f64>,
    /// Loose sediment over the rock (m).
    pub loose: Vec<f64>,
    /// Sediment passing through the cell in the last step (m³/yr).
    pub flux: Vec<f64>,
    /// Bed exposed under the loose cover (index into the rock column).
    pub layer: Vec<u8>,
    /// Depth of the hollow over the cell below its spill (m): the dry-lake floor and other
    /// closed lows. Zero almost everywhere.
    pub ponded: Vec<f64>,
    /// The floor of an arid basin, flat with what its catchment sent it.
    pub playa: Vec<bool>,
}

/// A closed hollow in one step: its cells, lowest cell, whether it holds its water, and the load
/// it received.
struct Hollow {
    cells: Vec<usize>,
    low: usize,
    arid: bool,
    sediment: f64,
}

impl Region {
    pub fn idx(&self, i: usize, j: usize) -> usize {
        j * self.n + i
    }

    /// Hash of the solved fields, for pins and the repeat check.
    pub fn hash(&self) -> u64 {
        let mut h = Hasher::default();
        h.u64(self.n as u64);
        h.f64s(&self.z);
        h.f64s(&self.loose);
        for &r in &self.receiver {
            h.u64(r as u64);
        }
        h.finish()
    }

    /// The solved fields as bytes (little-endian), for the on-disk cache; bit-exact both ways.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend_from_slice(&(self.n as u64).to_le_bytes());
        o.extend_from_slice(&self.cell.to_le_bytes());
        for v in [&self.z, &self.area, &self.risen, &self.loose, &self.flux, &self.ponded] {
            v.iter().for_each(|x| o.extend_from_slice(&x.to_le_bytes()));
        }
        for v in [&self.receiver, &self.stack] {
            v.iter().for_each(|x| o.extend_from_slice(&x.to_le_bytes()));
        }
        o.extend_from_slice(&self.layer);
        o.extend(self.playa.iter().map(|&p| p as u8));
        o
    }

    pub fn from_bytes(b: &[u8]) -> Option<Region> {
        let mut at = 0usize;
        let mut take = |len: usize| -> Option<&[u8]> {
            let s = b.get(at..at + len)?;
            at += len;
            Some(s)
        };
        let n = u64::from_le_bytes(take(8)?.try_into().ok()?) as usize;
        let cell = f64::from_le_bytes(take(8)?.try_into().ok()?);
        let nn = n * n;
        let mut f = || -> Option<Vec<f64>> {
            take(nn * 8).map(|s| s.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect())
        };
        let (z, area, risen, loose, flux, ponded) = (f()?, f()?, f()?, f()?, f()?, f()?);
        let mut u = || -> Option<Vec<u32>> {
            take(nn * 4).map(|s| s.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
        };
        let (receiver, stack) = (u()?, u()?);
        let layer = take(nn)?.to_vec();
        let playa = take(nn)?.iter().map(|&p| p != 0).collect();
        Some(Region { n, cell, z, receiver, stack, area, risen, loose, flux, layer, ponded, playa })
    }

    /// Solve `input` on an n by n grid.
    pub fn solve(input: &RegionInput, seed: u64, n: usize) -> Region {
        let cell = input.size_m / n as f64;
        let ca = cell * cell;
        let nn = n * n;
        let centre = |k: usize| (((k % n) as f64 + 0.5) * cell, ((k / n) as f64 + 0.5) * cell);
        let base = input.base_level_m;
        let neighbours = |k: usize| {
            let (i, j) = ((k % n) as i32, (k / n) as i32);
            N8.iter().filter_map(move |&(di, dj, w)| {
                let (a, b) = (i + di, j + dj);
                // Lazily: off the grid, the index would overflow (a debug build checks).
                (a >= 0 && b >= 0 && a < n as i32 && b < n as i32).then(|| (b as usize * n + a as usize, w * cell))
            })
        };
        let outlet: Vec<bool> = (0..nn)
            .map(|k| {
                let (i, j) = (k % n, k / n);
                input.open_edges.iter().any(|e| match e.as_str() {
                    "west" => i == 0,
                    "east" => i == n - 1,
                    "north" => j == 0,
                    "south" => j == n - 1,
                    _ => false,
                })
            })
            .collect();
        let mut z: Vec<f64> = (0..nn)
            .map(|k| {
                let (x, y) = centre(k);
                base + 2.0 + input.initial_roughness(seed, x, y)
            })
            .collect();
        let uplift: Vec<f64> = (0..nn).map(centre).map(|(x, y)| input.uplift(x, y)).collect();
        let mut risen = vec![0.0; nn];
        let mut loose = vec![0.0; nn];
        let mut receiver = vec![0u32; nn];
        let mut dist = vec![cell; nn];
        let mut stack: Vec<u32> = Vec::with_capacity(nn);
        let mut order = vec![0u32; nn];
        let mut fill = vec![0.0f64; nn];
        let mut area = vec![ca; nn];
        let mut flux = vec![0.0; nn];
        let mut vol = vec![0.0f64; nn];
        let mut zd = vec![0.0f64; nn];
        // Keys for the flood: a level's bits after an offset that keeps every level positive (so the
        // bits order as the floats do), the index breaking ties: the same order on every machine.
        let key = |v: f64| (v - base + 1e5).to_bits();
        let mut seen = vec![false; nn];
        let mut comp = vec![u32::MAX; nn];
        let mut hollows: Vec<Hollow> = Vec::new();
        let mut sinks: Vec<usize> = Vec::new();
        let mut playa_level = vec![f64::NEG_INFINITY; nn];
        // A priority flood from the open edges and `sinks`: filled level, flood path, stack order.
        let flood = |z: &[f64],
                     sinks: &[usize],
                     fill: &mut [f64],
                     receiver: &mut [u32],
                     dist: &mut [f64],
                     stack: &mut Vec<u32>,
                     order: &mut [u32],
                     seen: &mut [bool]| {
            stack.clear();
            seen.iter_mut().for_each(|s| *s = false);
            let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
            for k in (0..nn).filter(|&k| outlet[k]).chain(sinks.iter().copied()) {
                if !seen[k] {
                    heap.push(Reverse((key(z[k]), k as u32)));
                    seen[k] = true;
                    fill[k] = z[k];
                    receiver[k] = k as u32;
                }
            }
            while let Some(Reverse((_, k))) = heap.pop() {
                let k = k as usize;
                order[k] = stack.len() as u32;
                stack.push(k as u32);
                for (m, d) in neighbours(k) {
                    if !seen[m] {
                        seen[m] = true;
                        fill[m] = z[m].max(fill[k]);
                        receiver[m] = k as u32;
                        dist[m] = d;
                        heap.push(Reverse((key(fill[m]), m as u32)));
                    }
                }
            }
        };
        let rain = input.rain_factor();
        let max_uplift = uplift.iter().cloned().fold(0.0, f64::max);
        let dt = input.step_yr;
        let steps = (input.duration_yr / dt) as usize;
        let sed = &input.sediment;
        // The material's erodibility and steepest stable slope at the surface: loose cover over a
        // metre deep, else the bed under it.
        let props = |k: usize, z: &[f64], risen: &[f64], loose: &[f64]| -> (f64, f64) {
            if loose[k] > 1.0 {
                return (sed.erodibility, sed.critical_slope);
            }
            let (x, y) = centre(k);
            let l = input.layer(input.layer_at(x, y, z[k] - loose[k], risen[k]));
            (l.erodibility, l.critical_slope)
        };
        for step in 0..steps {
            // Rock rises (or sinks); an open edge stays at base level, a river beyond the region.
            for k in 0..nn {
                if outlet[k] {
                    z[k] = z[k].min(base);
                } else {
                    z[k] += uplift[k] * dt;
                    risen[k] += uplift[k] * dt;
                }
            }
            // Water: a flood from the open edges gives every closed hollow its spill level. A hollow
            // whose floor would evaporate more than its catchment sends it (an arid basin) holds its
            // water and never spills: its lowest cell is a sink. A second flood from the edges and
            // those sinks then gives the levels, the stack and the paths the rest of the step uses.
            flood(&z, &[], &mut fill, &mut receiver, &mut dist, &mut stack, &mut order, &mut seen);
            area.iter_mut().for_each(|a| *a = ca);
            for &k in stack.iter().rev() {
                let r = receiver[k as usize] as usize;
                if r != k as usize {
                    area[r] += area[k as usize];
                }
            }
            hollows.clear();
            comp.iter_mut().for_each(|c| *c = u32::MAX);
            for k0 in 0..nn {
                if fill[k0] <= z[k0] || comp[k0] != u32::MAX {
                    continue;
                }
                let c = hollows.len() as u32;
                let mut cells = vec![k0];
                comp[k0] = c;
                let (mut low, mut catchment, mut volume) = (k0, 0.0f64, 0.0f64);
                let mut q = 0;
                while q < cells.len() {
                    let k = cells[q];
                    q += 1;
                    if z[k] < z[low] || (z[k] == z[low] && k < low) {
                        low = k;
                    }
                    catchment = catchment.max(area[k]);
                    volume += (fill[k] - z[k]) * ca;
                    for (m, _) in neighbours(k) {
                        if comp[m] == u32::MAX && fill[m] > z[m] {
                            comp[m] = c;
                            cells.push(m);
                        }
                    }
                }
                let floor = cells.len() as f64 * ca;
                // A hollow its catchment would fill with sediment within a step (at the fastest
                // uplift) is a pit in a channel, not a basin.
                let arid = floor * input.climate.evaporation_mm_yr
                    > catchment * input.climate.runoff_ratio * input.climate.rain_mm_yr
                    && volume > catchment * max_uplift * dt;
                hollows.push(Hollow { cells, low, arid, sediment: 0.0 });
            }
            sinks.clear();
            sinks.extend(hollows.iter().filter(|h| h.arid).map(|h| h.low));
            flood(&z, &sinks, &mut fill, &mut receiver, &mut dist, &mut stack, &mut order, &mut seen);
            // Steepest descent over the filled surface among cells already in the stack; on a flat
            // (a filled hollow) the flood's own path to the spill. Drops within JITTER of each other
            // go to a hashed choice that changes each step, so a smooth slope does not draw D8's
            // straight lines; an incised channel is steeper than that and keeps its course.
            for &k in stack.iter() {
                let k = k as usize;
                if receiver[k] as usize == k {
                    continue;
                }
                let mut best = 0.0;
                let mut pick = None;
                for (m, d) in neighbours(k) {
                    if order[m] >= order[k] {
                        continue;
                    }
                    let s = (fill[k] - fill[m]) / d;
                    let jitter = 1.0 + JITTER * det::unit(det::hash(seed, 0x4438, k as i64, m as i64, step as i64, 0));
                    if s * jitter > best {
                        best = s * jitter;
                        pick = Some((m, d));
                    }
                }
                if let Some((m, d)) = pick {
                    receiver[k] = m as u32;
                    dist[k] = d;
                }
            }
            // Contributing area, donors first. On loose ground water is unconfined and spreads to
            // every lower neighbour by the square of its drop (so a fan carries sheets and
            // shifting threads, not parallel D8 channels); on rock it follows the receiver.
            area.iter_mut().for_each(|a| *a = ca);
            for &k in stack.iter().rev() {
                let k = k as usize;
                let r = receiver[k] as usize;
                if r == k {
                    continue;
                }
                if loose[k] > 1.0 {
                    let mut share = [(0usize, 0.0f64); 8];
                    let (mut cnt, mut sum) = (0, 0.0);
                    for (m, d) in neighbours(k) {
                        let s = (fill[k] - fill[m]) / d;
                        if order[m] < order[k] && s > 0.0 {
                            share[cnt] = (m, s * s);
                            sum += s * s;
                            cnt += 1;
                        }
                    }
                    if cnt > 1 {
                        for &(m, w) in &share[..cnt] {
                            area[m] += area[k] * (w / sum);
                        }
                        continue;
                    }
                }
                area[r] += area[k];
            }
            // Erosion and deposition together, implicit for n = 1 (Yuan et al. 2019):
            //   dz/dt = U - K sqrt(A) S + (G / A) Qs,
            // where Qs is the load arriving from upstream. Each pass solves z in stack order with
            // the load from the last pass, then carries the load down with the new z; a fixed
            // number of passes keeps it deterministic. A channel leaving the range slows and drops
            // its load until it has built the slope that carries the rest: a fan.
            zd.copy_from_slice(&z);
            for _pass in 0..PASSES {
                // The load each cell receives (m³ this step), donors first.
                vol.iter_mut().for_each(|v| *v = 0.0);
                for &k in stack.iter().rev() {
                    let k = k as usize;
                    let r = receiver[k] as usize;
                    let out = (vol[k] + (zd[k] - z[k]) * ca).max(0.0);
                    flux[k] = out / dt;
                    if r != k {
                        vol[r] += out;
                    }
                }
                for &k in &stack {
                    let k = k as usize;
                    let r = receiver[k] as usize;
                    if r == k {
                        continue;
                    }
                    let dep = sed.deposition * vol[k] / area[k];
                    if zd[k] <= z[r] {
                        // A hollow or a flat: it fills with what arrives, up to its spill or a
                        // gentle slope over its receiver, so a fan can build out over a playa.
                        z[k] = (zd[k] + dep).min(fill[k].max(z[r] + 0.01 * dist[k]).max(zd[k]));
                        continue;
                    }
                    let kk = if loose[k] > 1.0 { sed.erodibility } else { props(k, &zd, &risen, &loose).0 };
                    let f = kk * rain * dt * area[k].sqrt() / dist[k];
                    z[k] = (zd[k] + f * z[r] + dep) / (1.0 + f);
                }
            }
            for k in 0..nn {
                let d = z[k] - zd[k];
                loose[k] = (loose[k] + d).max(0.0);
            }
            for h in hollows.iter_mut() {
                h.sediment = 0.0;
            }
            for &k in &sinks {
                let c = comp[k] as usize;
                hollows[c].sediment += vol[k];
            }
            // An arid basin's load spreads over its floor from the lowest ground up (the playa).
            for h in hollows.iter().filter(|h| h.arid && h.sediment > 0.0) {
                let mut zs: Vec<f64> = h.cells.iter().map(|&k| z[k]).collect();
                zs.sort_by(|a, b| a.total_cmp(b));
                // Find the level L with sum over cells of max(0, L - z) * ca = sediment.
                let mut v = h.sediment / ca;
                let mut level = zs[0];
                for (i, w) in zs.windows(2).enumerate() {
                    let room = (w[1] - w[0]) * (i + 1) as f64;
                    if room >= v {
                        level = w[0] + v / (i + 1) as f64;
                        v = 0.0;
                        break;
                    }
                    v -= room;
                    level = w[1];
                }
                if v > 0.0 {
                    level += v / zs.len() as f64;
                }
                for &k in &h.cells {
                    if z[k] <= level {
                        loose[k] += level - z[k];
                        z[k] = level;
                        playa_level[k] = level;
                    }
                }
            }
            // Hillslope creep: explicit diffusion, closed at the region's edge.
            let kd = input.diffusivity_m2_yr * dt / ca;
            zd.copy_from_slice(&z);
            for j in 0..n {
                for i in 0..n {
                    let k = j * n + i;
                    if outlet[k] {
                        continue;
                    }
                    let c = zd[k];
                    let l = if i > 0 { zd[k - 1] } else { c };
                    let rr = if i + 1 < n { zd[k + 1] } else { c };
                    let u = if j > 0 { zd[k - n] } else { c };
                    let d = if j + 1 < n { zd[k + n] } else { c };
                    let dz = kd * (l + rr + u + d - 4.0 * c);
                    z[k] += dz;
                    loose[k] = (loose[k] + dz).max(0.0);
                }
            }
            // No slope steeper than its material stands: receivers first, so failure runs uphill.
            for &k in &stack {
                let k = k as usize;
                let r = receiver[k] as usize;
                if r == k {
                    continue;
                }
                let (_, sc) = props(k, &z, &risen, &loose);
                let top = z[r] + sc * dist[k];
                if z[k] > top {
                    loose[k] = (loose[k] - (z[k] - top)).max(0.0);
                    z[k] = top;
                }
            }
        }
        let layer = (0..nn)
            .map(|k| {
                let (x, y) = centre(k);
                input.layer_at(x, y, z[k] - loose[k], risen[k]) as u8
            })
            .collect();
        let ponded = (0..nn).map(|k| (fill[k] - z[k]).max(0.0)).collect();
        // The playa: ground still at the flat level its basin last rose to.
        let playa = (0..nn).map(|k| z[k] <= playa_level[k] + 0.05).collect();
        Region { n, cell, z, receiver, stack, area, risen, loose, flux, layer, ponded, playa }
    }
}

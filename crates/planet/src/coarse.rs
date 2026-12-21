//! The coarse levels held whole (decision 0034): level 3 from the erosion solve, levels 0 to 2 its
//! averages. The cascade roots at level 3 and refines from there; a window at level 3 or coarser
//! is a copy of these arrays.
//!
//! Levels 0 to 2 are summaries of level 3: elevation and the smooth layers are 2x2 means, so
//! every level averages exactly to its parent (I3); a plate is the plurality of its children. The
//! drainage of a coarse cell is the largest stream leaving it: its way out is the edge that
//! stream crosses (or, if the largest ends at a mouth inside the cell, the cell is an outlet and
//! drains to a neighbouring sea cell, if it has one). The outflow grows strictly along a coarse
//! chain, so the coarse tree has no cycles.

use crate::cascade;
use crate::channel::{self, Crossing};
use crate::cube;
use crate::erode::{self, Eroded, par_fill};
use crate::global::{self, Global, Plates};
use crate::river;

/// The level the cascade roots at.
pub const ROOT: u8 = erode::LEVEL;
/// Passes of the 4-neighbour blur (half the cell, an eighth to each neighbour) that make the
/// root's roughness the carve's relief budget: about 40 km (decision 0035).
const BUDGET_BLUR: usize = 16;
/// The solved heights' scale under the root's lift (decision 0035, section 6).
const THALWEG_SCALE: f64 = 0.4;
/// Passes that smooth the root's lift, so the cells of a range front do not step.
const LIFT_BLUR: usize = 2;

/// A smooth layer: f32 at level 3, where it is large; f64 above it, where each value is the
/// exact mean of its four children (the sum of four f32 values in f64 is exact).
pub enum Field {
    F32(Vec<f32>),
    F64(Vec<f64>),
}

impl Field {
    pub fn get(&self, k: usize) -> f64 {
        match self {
            Field::F32(v) => v[k] as f64,
            Field::F64(v) => v[k],
        }
    }

    fn mean(&self, kids: [usize; 4]) -> f64 {
        kids.iter().map(|&c| self.get(c)).sum::<f64>() * 0.25
    }
}

/// One whole level, dense by `cube::index`.
pub struct Flat {
    pub elev: Vec<f64>,
    pub rough: Field,
    pub uplift: Field,
    /// Mean annual temperature reduced to sea level (°C).
    pub tsl: Field,
    /// Mean annual precipitation (mm/yr).
    pub rain: Field,
    pub plate: Vec<u16>,
    /// Drainage flags (`river::DRAIN`), 0 at sea.
    pub drain: Vec<u8>,
    /// River flags (`river::RIVER`), 0 off the rivers.
    pub river: Vec<u8>,
    /// Discharge each draining cell carries out (m³/yr), 0 at sea.
    pub q: Vec<f64>,
    /// River beds at the root (m): the solved ground before the lift (decision 0035), which falls
    /// along every river. Empty above the root.
    pub bed: Vec<f32>,
    /// Canonical out crossing at levels 0 to 2 (the largest stream's, read on the coarse edge);
    /// empty at level 3, where `crossing` computes it as the cascade does.
    pub cross: Vec<Crossing>,
}

pub struct Coarse {
    /// Levels 0 to ROOT.
    pub levels: Vec<Flat>,
}

/// Roughness at level 3 (m): 40 m plus twice the mean step to the four edge neighbours, blurred
/// twice, so detail below follows the solved relief.
fn roughness(h: &[f64], nbr: &[[u32; 4]], threads: usize) -> Vec<f64> {
    let land = |k: usize| h[k].max(0.0);
    let mut r = vec![0.0; h.len()];
    par_fill(&mut r, threads, |c| {
        let s: f64 = nbr[c].iter().map(|&k| (land(c) - land(k as usize)).abs()).sum();
        40.0 + 2.0 * s * 0.25
    });
    for _ in 0..2 {
        let prev = r.clone();
        par_fill(&mut r, threads, |c| 0.5 * prev[c] + 0.125 * nbr[c].iter().map(|&k| prev[k as usize]).sum::<f64>());
    }
    r
}

/// The four children of a cell of a level with `ne` cells per face edge (dense indices at the
/// next level).
fn children(k: usize, ne: usize) -> [usize; 4] {
    let (f, r) = (k / (ne * ne), k % (ne * ne));
    let (i, j) = (r % ne, r / ne);
    let nf = 2 * ne;
    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| f * nf * nf + (2 * j + b) * nf + 2 * i + a)
}

pub fn build(g: &Global, e: &Eroded, threads: usize) -> Coarse {
    let lv = erode::lattice(g.radius_m, threads);
    let nbr4 = lv.nbr4();
    let n = lv.n;
    // --- Level 3 ---
    let hs = root_ground(e, &lv.nbr, threads);
    let rough = roughness(&hs, &nbr4, threads);
    // Decision 0035: the relief budget is the roughness smoothed over about 40 km, and the root's
    // ground is the solved (thalweg) height plus the mean of the relief the levels below cut under
    // their ridges, so a cell's height is the mean of the ground it will hold.
    let blur = |v: &mut Vec<f64>, passes: usize| {
        for _ in 0..passes {
            let prev = v.clone();
            par_fill(v, threads, |c| 0.5 * prev[c] + 0.125 * nbr4[c].iter().map(|&k| prev[k as usize]).sum::<f64>());
        }
    };
    let mut rough = rough;
    blur(&mut rough, BUDGET_BLUR);
    let mut lift = vec![0.0; rough.len()];
    par_fill(&mut lift, threads, |c| {
        let (u, v) = cube::cell_at(ROOT, c).uv();
        let sw: f64 = (cascade::CARVE_FROM..=cascade::CARVE_TO).map(|l| cascade::carve_w(l, u, v)).sum();
        (1.0 - cascade::CARVE_PHI) * sw * rough[c] * cascade::front(rough[c])
    });
    blur(&mut lift, LIFT_BLUR);
    // The solve sets the shape of the thalweg surface and, through its roughness, the relief the
    // levels below cut; their scales are set apart. Thalwegs at the solve's own gain stood young
    // ranges' valley floors at 3 km and more (a 90 km window 3.3 to 7.4 km high, Taiwan's 0 to 3.9)
    // and land's mean at 1.1 to 1.4 km; scaled by THALWEG_SCALE the land is near Earth's (mean 0.7
    // to 0.8 km, median 0.4 to 0.5) while the budget, read above, keeps the relief.
    let hs: Vec<f64> = hs.iter().map(|&h| if h > 0.0 { h * THALWEG_SCALE } else { h }).collect();
    let bed: Vec<f32> = hs.iter().map(|&h| h as f32).collect();
    let mut hs: Vec<f64> = hs.iter().zip(&lift).map(|(&h, &l)| if h > 0.0 { h + l } else { h }).collect();
    // Where the lift grows downstream (a river into a range, or a valley whose budget rises) the
    // lifted means would dam the river: closed hollows at every level (3 to 5 % of land at levels
    // 0 to 3). A cell a river runs through is mostly valley, so the river cuts its way: donors
    // before receivers, a receiver is lowered to just under its donor. No cell goes under its
    // ground before the lift (each donor stood above its receiver there), so none reaches the sea.
    let mut order: Vec<u32> = (0..hs.len() as u32).filter(|&c| e.land[c as usize]).collect();
    order.sort_unstable_by(|&a, &b| e.h[b as usize].total_cmp(&e.h[a as usize]).then(a.cmp(&b)));
    for &c in &order {
        let (c, r) = (c as usize, e.recv[c as usize] as usize);
        if e.land[r] && hs[r] > hs[c] - erode::EPS {
            hs[r] = hs[c] - erode::EPS;
        }
    }
    let hs = hs;
    let s3 = (1u64 << ROOT) as f64;
    let mut uplift = vec![0f32; n];
    par_fill(&mut uplift, threads, |k| {
        let c = cube::cell_at(ROOT, k);
        erode::smooth0(c.face, (c.i as f64 + 0.5) / s3, (c.j as f64 + 0.5) / s3, &g.uplift) as f32
    });
    let mut rain = vec![0f32; n];
    par_fill(&mut rain, threads, |k| {
        let c = cube::cell_at(ROOT, k);
        erode::smooth0(c.face, (c.i as f64 + 0.5) / s3, (c.j as f64 + 0.5) / s3, &g.precipitation) as f32
    });
    let mut tsl = vec![0f32; n];
    par_fill(&mut tsl, threads, |k| global::sea_level_temperature(cube::cell_at(ROOT, k).dir()) as f32);
    // Plates: a cell whose level-0 cell and its eight neighbours share a plate takes it; near a
    // boundary the plate field is evaluated at the cell.
    let plates = Plates::new(g.seed);
    let mut plate = vec![0u16; n];
    par_fill(&mut plate, threads, |k| {
        let c = cube::cell_at(ROOT, k);
        let (i0, j0) = ((c.i >> ROOT) as i64, (c.j >> ROOT) as i64);
        let p0 = g.plate[cube::index(cube::wrap(c.face, 0, i0, j0))];
        let same =
            (-1..=1).all(|dj| (-1..=1).all(|di| g.plate[cube::index(cube::wrap(c.face, 0, i0 + di, j0 + dj))] == p0));
        if same { p0 } else { plates.at(c.dir()) }
    });
    let drains = |c: usize| e.land[c];
    let is_river = |c: usize| e.land[c] && e.q[c] >= river::RIVER_MIN_DISCHARGE;
    let mut drain = vec![0u8; n];
    let mut rflags = vec![0u8; n];
    for c in 0..n {
        if !drains(c) {
            continue;
        }
        let out = e.dir[c] as usize;
        let (mut din, mut rin) = (0u8, 0u8);
        for (d, &k) in nbr4[c].iter().enumerate() {
            let k = k as usize;
            if drains(k) && e.recv[k] as usize == c {
                din |= 1 << d;
                if is_river(k) {
                    rin |= 1 << d;
                }
            }
        }
        drain[c] = river::drain_flags(out, din);
        if is_river(c) {
            rflags[c] = river::flags(out, rin);
        }
    }
    let q: Vec<f64> = (0..n).map(|c| if drains(c) { e.q[c] } else { 0.0 }).collect();
    let mut levels = vec![Flat {
        elev: hs,
        rough: Field::F32(rough.iter().map(|&r| r as f32).collect()),
        uplift: Field::F32(uplift),
        tsl: Field::F32(tsl),
        rain: Field::F32(rain),
        plate,
        drain,
        river: rflags,
        q,
        bed,
        cross: Vec::new(),
    }];
    // --- Levels 2 to 0: means and pluralities ---
    for l in (0..ROOT).rev() {
        let fine = levels.last().unwrap();
        let ne = cube::cells_per_edge(l) as usize;
        let nl = 6 * ne * ne;
        let mean64 = |v: &[f64], k: usize| children(k, ne).iter().map(|&c| v[c]).sum::<f64>() * 0.25;
        let mean = |v: &Field| Field::F64((0..nl).map(|k| v.mean(children(k, ne))).collect());
        let elev: Vec<f64> = (0..nl).map(|k| mean64(&fine.elev, k)).collect();
        let (rough, uplift, tsl, rain) = (mean(&fine.rough), mean(&fine.uplift), mean(&fine.tsl), mean(&fine.rain));
        let plate: Vec<u16> = (0..nl)
            .map(|k| {
                let p = children(k, ne).map(|c| fine.plate[c]);
                // Plurality, the lowest plate on a tie.
                let mut best = (0usize, u16::MAX);
                for &x in &p {
                    let count = p.iter().filter(|&&y| y == x).count();
                    if count > best.0 || (count == best.0 && x < best.1) {
                        best = (count, x);
                    }
                }
                best.1
            })
            .collect();
        levels.push(Flat {
            elev,
            rough,
            uplift,
            tsl,
            rain,
            plate,
            drain: Vec::new(),
            river: Vec::new(),
            q: Vec::new(),
            bed: Vec::new(),
            cross: Vec::new(),
        });
    }
    levels.reverse();
    // --- Drainage summaries at levels 0 to 2 ---
    for l in 0..ROOT {
        summarise(l, e, &mut levels[l as usize]);
    }
    Coarse { levels }
}

/// The drainage of level `l` from the level-3 tree (module comment).
fn summarise(l: u8, e: &Eroded, flat: &mut Flat) {
    let ne = cube::cells_per_edge(l) as usize;
    let nl = 6 * ne * ne;
    let sh = ROOT - l;
    let anc = |c: cube::Cell| cube::index(cube::Cell { face: c.face, level: l, i: c.i >> sh, j: c.j >> sh });
    // Per coarse cell: the largest outgoing link (q, edge or 4 for a mouth inside, position along
    // the edge in the cell's local frame).
    let mut best: Vec<(f64, u8, f64)> = vec![(-1.0, 0, 0.0); nl];
    let sea = |k: usize| flat.elev[k] < 0.0;
    let n3 = e.land.len();
    for c in 0..n3 {
        if !e.land[c] {
            continue;
        }
        let r = e.recv[c] as usize;
        let cc = cube::cell_at(ROOT, c);
        let a = anc(cc);
        let b = anc(cube::cell_at(ROOT, r));
        let d = e.dir[c] as usize;
        // An exit carries the stream on into the next coarse cell, or into a coarse sea cell. A
        // stream ending in the sea inside a cell, its own or a neighbour that is land on the
        // whole, is a mouth: there it stops, so it is no way out.
        let link = if a != b && (e.land[r] || sea(b)) {
            let along = if d < 2 { cc.j } else { cc.i };
            let off = (along - ((along >> sh) << sh)) as f64;
            (d as u8, (off + 0.5) / (1u64 << sh) as f64)
        } else if !e.land[r] {
            (4u8, 0.0)
        } else {
            continue;
        };
        if e.q[c] > best[a].0 {
            best[a] = (e.q[c], link.0, link.1);
        }
    }
    let nbr = |k: usize| cube::neighbours4(cube::cell_at(l, k)).map(cube::index);
    // The way out of each land cell: its largest link's edge, or a sea neighbour for an outlet.
    let mut out: Vec<Option<(usize, f64)>> = vec![None; nl];
    for k in 0..nl {
        if sea(k) || best[k].0 < 0.0 {
            continue;
        }
        let (_, d, s) = best[k];
        out[k] = if d < 4 { Some((d as usize, s)) } else { nbr(k).iter().position(|&m| sea(m)).map(|d| (d, 0.5)) };
    }
    let drains = |k: usize| out[k].is_some();
    let q = |k: usize| if drains(k) { best[k].0 } else { 0.0 };
    let is_river = |k: usize| drains(k) && best[k].0 >= river::RIVER_MIN_DISCHARGE;
    flat.drain = vec![0; nl];
    flat.river = vec![0; nl];
    flat.q = (0..nl).map(q).collect();
    flat.cross = vec![Crossing::default(); nl];
    for k in 0..nl {
        let Some((o, s)) = out[k] else { continue };
        let nb = nbr(k);
        let (mut din, mut rin) = (0u8, 0u8);
        for (d, &m) in nb.iter().enumerate() {
            if let Some((om, _)) = out[m]
                && nbr(m)[om] == k
            {
                din |= 1 << d;
                if is_river(m) {
                    rin |= 1 << d;
                }
            }
        }
        flat.drain[k] = river::drain_flags(o, din);
        if is_river(k) {
            flat.river[k] = river::flags(o, rin);
        }
        let c = cube::cell_at(l, k);
        let canon = channel::canonical(c.face, l, c.i as i64, c.j as i64, o);
        flat.cross[k] = Crossing::clamped(if canon { s } else { 1.0 - s }, 0.0);
    }
}

impl Coarse {
    /// The canonical out crossing of draining cell `k` at `level`.
    pub fn crossing(&self, seed: u64, level: u8, k: usize) -> Crossing {
        let f = &self.levels[level as usize];
        if level < ROOT {
            return f.cross[k];
        }
        let nbr = |c: usize| cube::neighbours4(cube::cell_at(level, c)).map(cube::index);
        river::crossing_at(seed, level, k, &nbr, &|c| f.drain[c], &|c| f.river[c], &|c| f.q[c])
    }
}

/// The root's ground: the solve, its finest scale softened by one pass of [1 2 1]/4 along each
/// lattice axis (over the eight true neighbours, so across face edges too), then raised where
/// needed so every land cell is again above the cell it drains to. Subdividing ground that
/// changes sharply from one cell to the next leaves a larger step between two blocks than inside
/// one, so a one-cell valley of the solve showed the root's lattice at every level below it
/// (M2.5 rung 1, `relief grid`: seam 1.15 at level 4 against real ground's 1.064; 1.03 after).
fn root_ground(e: &Eroded, nbr: &[[u32; 8]], threads: usize) -> Vec<f64> {
    let mut h = vec![0.0; e.h.len()];
    par_fill(&mut h, threads, |c| {
        if !e.land[c] {
            return e.h[c];
        }
        let n = &nbr[c];
        let edge: f64 = n[..4].iter().map(|&k| e.h[k as usize]).sum();
        let corner: f64 = n[4..].iter().map(|&k| e.h[k as usize]).sum();
        (4.0 * e.h[c] + 2.0 * edge + corner) / 16.0
    });
    // Receivers are lower in the solve, so in rising order each is settled before its donors.
    let mut order: Vec<u32> = (0..h.len() as u32).filter(|&c| e.land[c as usize]).collect();
    order.sort_unstable_by(|&a, &b| e.h[a as usize].total_cmp(&e.h[b as usize]).then(a.cmp(&b)));
    for &c in &order {
        let (c, r) = (c as usize, e.recv[c as usize] as usize);
        let floor = if e.land[r] { h[r] + erode::EPS } else { erode::EPS };
        h[c] = h[c].max(floor);
    }
    h
}

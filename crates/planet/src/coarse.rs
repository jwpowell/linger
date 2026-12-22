//! The solved levels held whole: the root from the erosion solve (decision 0034), every level above
//! it its average. The cascade roots at the root and refines from there; a window at the root or
//! coarser is a copy of these arrays. A baked planet holds them on disk (`bake`), a generated one
//! in memory.
//!
//! Levels above the root are summaries of it: elevation and roughness are 2x2 means, so every
//! level averages to its parent to within the rounding of an f32. The drainage of a coarse cell is
//! the largest stream leaving it: its way out is the edge that stream crosses (or, if the largest
//! ends at a mouth inside the cell, the cell is an outlet and drains to a neighbouring sea cell,
//! if it has one). The outflow grows strictly along a coarse chain, so the coarse tree has no
//! cycles. The smooth layers (uplift, rain, temperature, plates) are functions of the level-0
//! fields at a cell's centre, the same at every level, and are not stored.

use std::ops::Deref;
use std::sync::Arc;

use crate::channel::{self, Crossing};
use crate::cube;
use crate::erode::{self, Eroded, Lattice, par_fill};
use crate::global::{self, Global};
use crate::river;

/// The root of a planet generated in memory (`Global::generate`): 9.8 km cells, a second or two.
pub const ROOT: u8 = erode::LEVEL;

/// An array of a level: in memory, or a stretch of a bake file mapped from disk.
pub enum Buf<T: 'static> {
    Owned(Vec<T>),
    Mapped { map: Arc<memmap2::Mmap>, offset: usize, len: usize },
}

impl<T> Deref for Buf<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match self {
            Buf::Owned(v) => v,
            // SAFETY: `bake::load` checked that the stretch lies inside the map and is aligned
            // for T, and T is f32 or u8, for which every bit pattern is a value.
            Buf::Mapped { map, offset, len } => unsafe {
                std::slice::from_raw_parts(map.as_ptr().add(*offset) as *const T, *len)
            },
        }
    }
}

impl<T> Default for Buf<T> {
    fn default() -> Self {
        Buf::Owned(Vec::new())
    }
}

/// One whole level, dense by `cube::index`.
#[derive(Default)]
pub struct Flat {
    /// Elevation (m).
    pub elev: Buf<f32>,
    /// Local relief (m): what the detail below scales with.
    pub rough: Buf<f32>,
    /// Drainage flags (`river::DRAIN`), 0 at sea.
    pub drain: Buf<u8>,
    /// River flags (`river::RIVER`), 0 off the rivers.
    pub river: Buf<u8>,
    /// Discharge each draining cell carries out (m³/yr), 0 at sea.
    pub q: Buf<f32>,
    /// Above the root: where the cell's largest stream crosses its way out, canonical. Empty at
    /// the root, where `Coarse::crossing` computes it as the cascade does.
    pub cross: Buf<f32>,
}

pub struct Coarse {
    /// The level the erosion solve ended at, which the cascade refines from.
    pub root: u8,
    /// Levels 0 to `root`.
    pub levels: Vec<Flat>,
}

/// The smooth layers of one cell at the root or above it.
pub struct Smooth {
    pub uplift: f64,
    /// Mean annual temperature reduced to sea level (°C).
    pub tsl: f64,
    /// Mean annual precipitation (mm/yr).
    pub rain: f64,
    pub plate: u16,
}

/// The smooth layers at cell `k` of `level`: the level-0 uplift and rain by the spline the solve
/// reads them with, temperature by latitude, and the plate under the cell's centre.
pub fn smooth(g: &Global, level: u8, k: usize) -> Smooth {
    let c = cube::cell_at(level, k);
    // Plates: a cell whose level-0 cell and its eight neighbours share a plate takes it; near a
    // boundary the plate field is evaluated at the cell.
    let (i0, j0) = ((c.i >> level) as i64, (c.j >> level) as i64);
    let p0 = g.plate[cube::index(cube::wrap(c.face, 0, i0, j0))];
    let same =
        (-1..=1).all(|dj| (-1..=1).all(|di| g.plate[cube::index(cube::wrap(c.face, 0, i0 + di, j0 + dj))] == p0));
    Smooth {
        uplift: erode::smooth_at(level, k, &g.uplift),
        tsl: global::sea_level_temperature(c.dir()),
        rain: erode::smooth_at(level, k, &g.precipitation),
        plate: if same { p0 } else { g.plates.at(c.dir()) },
    }
}

/// Roughness at the root (m): 40 m plus twice the mean step to the four edge neighbours, blurred
/// twice, so detail below follows the solved relief.
fn roughness(h: &[f32], lat: &Lattice, threads: usize) -> Vec<f32> {
    let land = |k: usize| h[k].max(0.0);
    let mut r = vec![0f32; h.len()];
    par_fill(&mut r, threads, |c| {
        let s: f32 = lat.nbr8(c)[..4].iter().map(|&k| (land(c) - land(k)).abs()).sum();
        40.0 + 2.0 * s * 0.25
    });
    for _ in 0..2 {
        let prev = r.clone();
        par_fill(&mut r, threads, |c| 0.5 * prev[c] + 0.125 * lat.nbr8(c)[..4].iter().map(|&k| prev[k]).sum::<f32>());
    }
    r
}

/// The coarse levels of a solved planet. Takes the solve apart as it goes, to keep the peak low.
pub fn build(e: Eroded, threads: usize) -> Coarse {
    let lat = e.lat;
    let root = lat.level;
    let n = lat.n;
    // --- The root ---
    let elev = root_ground(&e, threads);
    let rough = roughness(&elev, &lat, threads);
    let Eroded { land, dir, q, .. } = e;
    let recv = |c: usize| lat.nbr(c, dir[c] as usize);
    let is_river = |c: usize| land[c] && q[c] as f64 >= river::RIVER_MIN_DISCHARGE;
    let mut flags = vec![(0u8, 0u8); n];
    par_fill(&mut flags, threads, |c| {
        if !land[c] {
            return (0, 0);
        }
        let out = dir[c] as usize;
        let (mut din, mut rin) = (0u8, 0u8);
        for (d, &k) in lat.nbr8(c)[..4].iter().enumerate() {
            if land[k] && recv(k) == c {
                din |= 1 << d;
                if is_river(k) {
                    rin |= 1 << d;
                }
            }
        }
        (river::drain_flags(out, din), if is_river(c) { river::flags(out, rin) } else { 0 })
    });
    let drain: Vec<u8> = flags.iter().map(|f| f.0).collect();
    let rflags: Vec<u8> = flags.iter().map(|f| f.1).collect();
    drop(flags);
    // --- Above the root: means, and the drainage summaries ---
    let mut above: Vec<Flat> = Vec::new();
    for l in (0..root).rev() {
        let ll = Lattice::new(l, 1.0);
        let mean = |v: &[f32]| {
            let mut out = vec![0f32; ll.n];
            par_fill(&mut out, threads, |k| (ll.children(k).iter().map(|&c| v[c] as f64).sum::<f64>() * 0.25) as f32);
            out
        };
        let (me, mr) = match above.last() {
            Some(f) => (mean(&f.elev), mean(&f.rough)),
            None => (mean(&elev), mean(&rough)),
        };
        let mut flat = Flat { elev: Buf::Owned(me), rough: Buf::Owned(mr), ..Flat::default() };
        summarise(&ll, &lat, &land, &dir, &q, &mut flat, threads);
        above.push(flat);
    }
    let mut levels = above;
    levels.reverse();
    levels.push(Flat {
        elev: Buf::Owned(elev),
        rough: Buf::Owned(rough),
        drain: Buf::Owned(drain),
        river: Buf::Owned(rflags),
        q: Buf::Owned(q),
        cross: Buf::default(),
    });
    Coarse { root, levels }
}

/// The drainage of level `ll` from the root's tree (module comment).
fn summarise(ll: &Lattice, lat: &Lattice, land: &[bool], dir: &[u8], q: &[f32], flat: &mut Flat, threads: usize) {
    const MOUTH: u8 = 4;
    const NO_WAY: u8 = u8::MAX;
    let sh = (lat.level - ll.level) as usize;
    let side = 1usize << sh;
    let elev = &flat.elev;
    let sea = |k: usize| elev[k] < 0.0;
    // The coarse cell a root cell lies in.
    let anc = |c: usize| {
        let (f, i, j) = lat.split(c);
        ll.at(f, (i >> sh) as i64, (j >> sh) as i64)
    };
    // Per coarse cell: its largest outgoing link (discharge, the edge or MOUTH for a mouth
    // inside, the position along the edge in the cell's own frame).
    let mut best = vec![(-1.0f32, 0u8, 0f32); ll.n];
    par_fill(&mut best, threads, |a| {
        let (f, ci, cj) = ll.split(a);
        let mut best = (-1.0f32, 0u8, 0f32);
        for jj in 0..side {
            for ii in 0..side {
                let (i, j) = ((ci << sh) + ii, (cj << sh) + jj);
                let c = lat.at(f, i as i64, j as i64);
                if !land[c] || q[c] <= best.0 {
                    continue;
                }
                let d = dir[c] as usize;
                let r = lat.nbr(c, d);
                let b = anc(r);
                // An exit carries the stream on into the next coarse cell, or into a coarse sea
                // cell. A stream ending in the sea inside a cell, its own or a neighbour that is
                // land on the whole, is a mouth: there it stops, so it is no way out.
                if a != b && (land[r] || sea(b)) {
                    let off = if d < 2 { jj } else { ii };
                    best = (q[c], d as u8, (off as f32 + 0.5) / side as f32);
                } else if !land[r] {
                    best = (q[c], MOUTH, 0.0);
                }
            }
        }
        best
    });
    // The way out of each land cell: its largest link's edge, or a sea neighbour for an outlet.
    let mut out = vec![(NO_WAY, 0f32); ll.n];
    par_fill(&mut out, threads, |k| {
        let (bq, d, s) = best[k];
        if sea(k) || bq < 0.0 {
            (NO_WAY, 0.0)
        } else if d < MOUTH {
            (d, s)
        } else {
            match ll.nbr8(k)[..4].iter().position(|&m| sea(m)) {
                Some(d) => (d as u8, 0.5),
                None => (NO_WAY, 0.0),
            }
        }
    });
    let drains = |k: usize| out[k].0 != NO_WAY;
    let is_river = |k: usize| drains(k) && best[k].0 as f64 >= river::RIVER_MIN_DISCHARGE;
    let mut cells = vec![(0u8, 0u8, 0f32, 0f32); ll.n];
    par_fill(&mut cells, threads, |k| {
        if !drains(k) {
            return (0, 0, 0.0, 0.0);
        }
        let (o, s) = (out[k].0 as usize, out[k].1 as f64);
        let (mut din, mut rin) = (0u8, 0u8);
        for (d, &m) in ll.nbr8(k)[..4].iter().enumerate() {
            if drains(m) && ll.nbr(m, out[m].0 as usize) == k {
                din |= 1 << d;
                if is_river(m) {
                    rin |= 1 << d;
                }
            }
        }
        let (f, i, j) = ll.split(k);
        let canon = channel::canonical(f as u8, ll.level, i as i64, j as i64, o);
        let cross = Crossing::clamped(if canon { s } else { 1.0 - s }, 0.0).s as f32;
        (river::drain_flags(o, din), if is_river(k) { river::flags(o, rin) } else { 0 }, best[k].0, cross)
    });
    flat.drain = Buf::Owned(cells.iter().map(|c| c.0).collect());
    flat.river = Buf::Owned(cells.iter().map(|c| c.1).collect());
    flat.q = Buf::Owned(cells.iter().map(|c| c.2).collect());
    flat.cross = Buf::Owned(cells.iter().map(|c| c.3).collect());
}

impl Coarse {
    /// The canonical out crossing of draining cell `k` at `level`.
    pub fn crossing(&self, seed: u64, level: u8, k: usize) -> Crossing {
        let f = &self.levels[level as usize];
        if level < self.root {
            return Crossing::clamped(f.cross[k] as f64, 0.0);
        }
        let nbr = |c: usize| cube::neighbours4(cube::cell_at(level, c)).map(cube::index);
        river::crossing_at(seed, level, k, &nbr, &|c| f.drain[c], &|c| f.river[c], &|c| f.q[c] as f64)
    }
}

/// The root's ground: the solve, its finest scale softened by one pass of [1 2 1]/4 along each
/// lattice axis (over the eight true neighbours, so across face edges too), then raised where
/// needed so every land cell is again above the cell it drains to. Subdividing ground that
/// changes sharply from one cell to the next leaves a larger step between two blocks than inside
/// one, so a one-cell valley of the solve showed the root's lattice at every level below it
/// (M2.5 rung 1, `relief grid`: seam 1.15 at level 4 against real ground's 1.064; 1.03 after).
fn root_ground(e: &Eroded, threads: usize) -> Vec<f32> {
    let mut h = vec![0f32; e.h.len()];
    par_fill(&mut h, threads, |c| {
        if !e.land[c] {
            return e.h[c];
        }
        let n = e.lat.nbr8(c);
        let edge: f64 = n[..4].iter().map(|&k| e.h[k] as f64).sum();
        let corner: f64 = n[4..].iter().map(|&k| e.h[k] as f64).sum();
        ((4.0 * e.h[c] as f64 + 2.0 * edge + corner) / 16.0) as f32
    });
    // Receivers before donors, so each is settled before the cells that drain to it.
    for &c in e.order.iter().rev() {
        let (c, r) = (c as usize, e.recv(c as usize));
        // Above the sea at 0, or above a dry lake bed, which the softening left as it was.
        let floor = if e.land[r] || e.sink(r) { h[r] as f64 } else { 0.0 } + erode::EPS;
        if (h[c] as f64) < floor {
            h[c] = floor as f32;
        }
    }
    h
}

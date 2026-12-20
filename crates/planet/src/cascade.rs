//! The refinement cascade (S1): from the global pass down to centimetres. Level k of a face has
//! `BASE << k` cells per edge. A cell's elevation is the smooth (quadratic B-spline) subdivision of
//! its parent level plus band-limited detail, then corrected so the mean of every 2x2 block of
//! children equals the parent cell exactly: each level is constrained by the one above (I3, I4).
//! Detail amplitude follows the terrain's roughness and the cell size (a fractal with Hurst
//! exponent 0.75). Every value depends only on the seed and the cell's address, never on which
//! window was asked for, so any tile at any level regenerates bit for bit (I1, P4).

use crate::channel::Crossing;
use crate::cube;
use crate::det;
use crate::global::{self, Biome, Global};
use crate::river;

/// Finest level: about 1.2 cm cells at the centre of a face for an Earth-sized planet.
pub const MAX_LEVEL: u8 = 21;
/// 2^-0.75: detail amplitude shrinks by this per level (Hurst exponent 0.75).
const AMP_STEP: f64 = 0.594_603_557_501_360_5;
/// Detail at level 1 as a fraction of the global roughness.
const AMP_1: f64 = 0.35;

/// Below the regional scale (finer than level 6, about 1.2 km) relief inherited from the global
/// pass stops being a good guide to surface roughness: it relaxes by this factor per level toward
/// SURFACE_ROUGHNESS_M, a bare-ground value. W2 replaces this with roughness set by process and material.
const ROUGH_RELAX: f64 = 0.8;
const ROUGH_RELAX_FROM: u8 = 6;
const SURFACE_ROUGHNESS_M: f64 = 2.0;

/// Gullies (levels GULLY_FROM to GULLY_TO, about 600 m down to 10 m cells): water cuts slopes
/// into valleys that run downhill, deeper where the slope is steeper (stream power grows with
/// slope). Each level adds V-shaped valleys across the parent's downhill direction, one per
/// GULLY_PERIOD parent cells, with relief GULLY_K times the drop across one parent cell (deeper
/// valleys at the wider spacing put sea-floor cells over the promise's line). Later levels cut the walls
/// the earlier ones made, which branches the valleys. After Phacelle noise (Runevision, 2025):
/// stripes oriented by a smooth direction field, blended as phasors so neighbours never cancel.
const GULLY_FROM: u8 = 7;
const GULLY_TO: u8 = 13;
const GULLY_K: f64 = 0.4;
/// Gully spacing in parent cells. One per parent cell is two child cells, the lattice's own
/// limit: subdivided, such a pattern reads as steps at block edges (M2.5 rung 1, seam at level
/// 14 from 1.06 to 1.04 at two).
const GULLY_PERIOD: f64 = 2.0;

/// Valleys (decision 0033, M2.5 rung 2): at levels VALLEY_FROM to VALLEY_TO the ground is the
/// lower of the land surface and a valley along every channel curve of the level two above, on
/// that channel's bed, so a valley is first drawn about four cells wide. A level's cut is
/// VALLEY_K times its detail amplitude; beds are carried and never raised, so a channel born
/// early ends deeper and wider as later levels lift the land around it.
/// Off: both settings tried (VALLEY_K 2 and 6) drained the ground but lost its texture without a
/// visible network, and kept a seam on coarse cell lines (decision 0033, its outcome).
const VALLEYS: bool = false;

/// The cascade roots at level 3, the erosion solve (decision 0034); off: at level 0 as before.
pub const ERODED: bool = false;

/// The level windows are built up from.
pub fn root_level() -> u8 {
    if ERODED { crate::coarse::ROOT } else { 0 }
}
const VALLEY_FROM: u8 = 2;
const VALLEY_TO: u8 = 15;
const VALLEY_K: f64 = 2.0;
/// The flat floor on each side of a channel, in cells of the level drawing it.
const VALLEY_FLOOR: f64 = 0.75;
/// Where a valley gives way to the land surface again, in cells of the channel's level: the
/// valley fades out between half and all of it, inside the 3 x 3 cells searched.
const VALLEY_REACH: f64 = 1.0;
/// Least fall of a new channel's bed to the bed it drains to, as a slope.
const BED_FALL: f64 = 1e-4;
/// On land each detail octave is at most this share of the drop across its own wavelength, so
/// noise cannot dig closed hollows into a slope or a plain (decision 0033: hollow area at levels 5
/// to 11 from 4 to 11% to under 1%).
const NOISE_SLOPE_K: f64 = 0.25;
/// Rings of blocks around a window whose drainage is built for un-nesting (decision 0033).
const UN_RING: i64 = 2;
const T_UNNEST: u64 = 105;

/// How deep a level cuts its valleys (m), for ground of roughness `rough`.
pub fn valley_cut(level: u8, rough: f64) -> f64 {
    VALLEY_K * rough * amplitude(level.max(1))
}

const T_DETAIL: u64 = 101;
const T_PLATE: u64 = 104;

/// Noise on a plate's share of a child's stencil weight: boundaries wander about a cell per level.
const PLATE_JITTER: f64 = 0.2;

/// A rectangular window of one face at one level.
#[derive(Clone, Debug)]
pub struct Grid {
    pub face: u8,
    pub level: u8,
    pub i0: i64,
    pub j0: i64,
    pub w: usize,
    pub h: usize,
    pub elev: Vec<f64>,
    pub rough: Vec<f64>,
    /// The two newest detail octaves at the cell (levels L-1 and L), already in `elev`: the next
    /// level takes them out before subdividing and evaluates them again at its own cells.
    pub oct: Vec<[f64; 2]>,
    /// Convergence uplift (m), refined smoothly: the plates layer's relief driver.
    pub uplift: Vec<f64>,
    /// Mean annual temperature reduced to sea level (°C).
    pub tsl: Vec<f64>,
    /// Mean annual precipitation (mm/yr).
    pub rain: Vec<f64>,
    /// Tectonic plate.
    pub plate: Vec<u16>,
    /// River flags (`river::RIVER` and directions), 0 off the rivers.
    pub river: Vec<u8>,
    /// Discharge of river cells (m³/yr), 0 elsewhere.
    pub flow: Vec<f64>,
    /// Drainage flags of every land cell (`river::DRAIN` and directions), 0 at sea (decision 0025).
    pub drain: Vec<u8>,
    /// Discharge every draining cell carries out (m³/yr), 0 at sea.
    pub q: Vec<f64>,
    /// Height of the cell's channel where it leaves the cell (m), 0 at sea and below the levels
    /// valleys are drawn from (decision 0033).
    pub bed: Vec<f64>,
    /// Where each draining cell's channel leaves it, canonical (`channel`, decision 0025).
    pub cross: Vec<Crossing>,
}

/// Every layer of one cell. Temperature and biome are derived from the refined fields by the
/// global pass's own rules, so they follow the refined relief (a valley is warmer than its rim).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layers {
    pub elevation: f64,
    pub uplift: f64,
    pub temperature: f64,
    pub precipitation: f64,
    pub plate: u16,
    pub biome: Biome,
    pub river: u8,
}

impl Grid {
    fn with_capacity(face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
        let n = w * h;
        let v = || Vec::with_capacity(n);
        Grid {
            face,
            level,
            i0,
            j0,
            w,
            h,
            elev: v(),
            rough: v(),
            oct: Vec::with_capacity(n),
            uplift: v(),
            tsl: v(),
            rain: v(),
            plate: Vec::with_capacity(n),
            river: Vec::with_capacity(n),
            flow: v(),
            drain: Vec::with_capacity(n),
            q: v(),
            bed: v(),
            cross: Vec::with_capacity(n),
        }
    }

    fn push_from(&mut self, o: &Grid, k: usize) {
        self.elev.push(o.elev[k]);
        self.rough.push(o.rough[k]);
        self.oct.push(o.oct[k]);
        self.uplift.push(o.uplift[k]);
        self.tsl.push(o.tsl[k]);
        self.rain.push(o.rain[k]);
        self.plate.push(o.plate[k]);
        self.river.push(o.river[k]);
        self.flow.push(o.flow[k]);
        self.drain.push(o.drain[k]);
        self.q.push(o.q[k]);
        self.bed.push(o.bed[k]);
        self.cross.push(o.cross[k]);
    }

    /// What a drainage block needs of draining cell `k`, whose four neighbours (`river::STEP`
    /// order, the cell's own frame) are at `nb`.
    pub fn drain_parent(&self, k: usize, nb: [usize; 4]) -> river::DrainParent {
        river::DrainParent {
            flags: self.drain[k],
            river: self.river[k],
            q: self.q[k],
            rflow: self.flow[k],
            nbr_q: nb.map(|n| self.q[n]),
            nbr_rflow: nb.map(|n| self.flow[n]),
            cross: self.cross[k],
            nbr_cross: nb.map(|n| self.cross[n]),
        }
    }

    /// The channel inputs of draining cell (i, j), in its local frame. The cell must be on the
    /// grid's face with its four neighbours in the grid.
    pub fn cell_in(&self, seed: u64, i: i64, j: i64) -> Option<crate::channel::CellIn> {
        let k = self.index(i, j);
        if !river::drains(self.drain[k]) {
            return None;
        }
        let nb = river::STEP.map(|(di, dj)| self.index(i + di, j + dj));
        Some(river::cell_in(seed, self.face, self.level, i, j, &self.drain_parent(k, nb)))
    }

    /// The channel curves of draining cell (i, j), as `cell_in`.
    pub fn curves(&self, seed: u64, i: i64, j: i64) -> Option<crate::channel::Curves> {
        self.cell_in(seed, i, j).map(|c| c.curves())
    }

    pub fn index(&self, i: i64, j: i64) -> usize {
        (j - self.j0) as usize * self.w + (i - self.i0) as usize
    }

    pub fn layers(&self, i: i64, j: i64) -> Layers {
        let k = self.index(i, j);
        let (e, p) = (self.elev[k], self.rain[k]);
        let t = global::temperature_at(self.tsl[k], e);
        Layers {
            elevation: e,
            uplift: self.uplift[k],
            temperature: t,
            precipitation: p,
            plate: self.plate[k],
            biome: global::biome_of(t, p, e),
            river: self.river[k],
        }
    }

    pub fn at(&self, i: i64, j: i64) -> (f64, f64) {
        let k = (j - self.j0) as usize * self.w + (i - self.i0) as usize;
        (self.elev[k], self.rough[k])
    }

    pub fn hash(&self) -> String {
        let mut h = det::Hasher::default();
        for v in [self.face as u64, self.level as u64, self.i0 as u64, self.j0 as u64, self.w as u64, self.h as u64] {
            h.u64(v);
        }
        h.f64s(&self.elev);
        h.f64s(&self.rough);
        h.f64s(&self.uplift);
        h.f64s(&self.tsl);
        h.f64s(&self.rain);
        for &p in &self.plate {
            h.u64(p as u64);
        }
        for &r in &self.river {
            h.u64(r as u64);
        }
        h.f64s(&self.flow);
        for &d in &self.drain {
            h.u64(d as u64);
        }
        h.f64s(&self.q);
        if VALLEYS {
            h.f64s(&self.bed);
        }
        for c in &self.cross {
            h.f64(c.s);
            h.f64(c.lean);
        }
        h.hex()
    }

    /// Bilinear elevation at fractional lattice coordinates (cell centres at integers).
    pub fn sample(&self, fi: f64, fj: f64) -> f64 {
        let (x, y) = (fi - self.i0 as f64, fj - self.j0 as f64);
        let (xf, yf) = (x.floor(), y.floor());
        let (ix, iy) =
            ((xf as i64).clamp(0, self.w as i64 - 2) as usize, (yf as i64).clamp(0, self.h as i64 - 2) as usize);
        let (tx, ty) = ((x - ix as f64).clamp(0.0, 1.0), (y - iy as f64).clamp(0.0, 1.0));
        let e = |a: usize, b: usize| self.elev[b * self.w + a];
        let top = e(ix, iy) + (e(ix + 1, iy) - e(ix, iy)) * tx;
        let bot = e(ix, iy + 1) + (e(ix + 1, iy + 1) - e(ix, iy + 1)) * tx;
        top + (bot - top) * ty
    }
}

/// Amplitude multiplier for detail added at `level` (level >= 1).
pub fn amplitude(level: u8) -> f64 {
    let mut a = AMP_1;
    for _ in 1..level {
        a *= AMP_STEP;
    }
    a
}

/// A rectangle of one face's lattice: [i0, i1] x [j0, j1], inclusive.
#[derive(Clone, Copy, Debug)]
struct Rect {
    i0: i64,
    j0: i64,
    i1: i64,
    j1: i64,
}

impl Rect {
    fn add(r: &mut Option<Rect>, i: i64, j: i64) {
        *r = Some(match *r {
            None => Rect { i0: i, j0: j, i1: i, j1: j },
            Some(q) => Rect { i0: q.i0.min(i), j0: q.j0.min(j), i1: q.i1.max(i), j1: q.j1.max(j) },
        });
    }
}

/// The face-frame window [i0, i0+w) x [j0, j0+h) at `level`, gathered from per-face grids:
/// lattice points past a face edge read the cell they name on the neighbouring face.
fn gather(grids: &[Option<Grid>; 6], face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
    let mut out = Grid::with_capacity(face, level, i0, j0, w, h);
    for j in j0..j0 + h as i64 {
        for i in i0..i0 + w as i64 {
            let c = cube::wrap(face, level, i, j);
            let g = grids[c.face as usize].as_ref().expect("planned grid");
            out.push_from(g, g.index(c.i as i64, c.j as i64));
        }
    }
    out
}

/// Iterations of the smooth mean correction (see `refine`), on the residual low-passed by
/// SMOOTH_BLUR passes of a [1 2 1]/4 filter per axis.
const SMOOTH_ITERS: i64 = 4;
const SMOOTH_STEP: f64 = 1.6;
const SMOOTH_BLUR: i64 = 2;
/// Parent rings the correction reads beyond the blocks it corrects: one per blur pass and per
/// iteration, one for the final subdivision.
const SMOOTH_RING: i64 = SMOOTH_BLUR + SMOOTH_ITERS + 1;

/// Parent cells a child window needs: every parent of a child, the correction's rings, one ring
/// for the subdivision stencil and one more for the slope at the neighbouring parents (gullies).
fn parent_span(i0: i64, j0: i64, w: usize, h: usize) -> (i64, i64, usize, usize) {
    let ring = SMOOTH_RING + UN_RING + 2;
    let (pi0, pj0) = ((i0 >> 1) - ring, (j0 >> 1) - ring);
    let (pi1, pj1) = (((i0 + w as i64 - 1) >> 1) + ring, ((j0 + h as i64 - 1) >> 1) + ring);
    (pi0, pj0, (pi1 - pi0 + 1) as usize, (pj1 - pj0 + 1) as usize)
}

/// The window [i0, i0+w) x [j0, j0+h) of `face` at `level`. It may cross face edges and corners
/// (by less than a face): points past an edge are the cells of the neighbouring face, so tiles
/// work anywhere on the sphere. Every cell is computed in its own face's frame from its own
/// parents, so a cell has the same value whichever window asks for it (I1).
pub fn window(g: &Global, face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
    // Plan top-down: the rectangle each face needs at each level. Requests on one face at one
    // level merge into one rectangle, so the work never fans out across levels.
    let r0 = level.min(root_level());
    let mut need: Vec<[Option<Rect>; 6]> = vec![[None; 6]; level as usize + 1];
    for j in j0..j0 + h as i64 {
        for i in i0..i0 + w as i64 {
            let c = cube::wrap(face, level, i, j);
            Rect::add(&mut need[level as usize][c.face as usize], c.i as i64, c.j as i64);
        }
    }
    for l in (r0 as usize + 1..=level as usize).rev() {
        for f in 0..6u8 {
            let Some(r) = need[l][f as usize] else { continue };
            let (pi0, pj0, pw, ph) = parent_span(r.i0, r.j0, (r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
            for pj in pj0..pj0 + ph as i64 {
                for pi in pi0..pi0 + pw as i64 {
                    let c = cube::wrap(f, l as u8 - 1, pi, pj);
                    Rect::add(&mut need[l - 1][c.face as usize], c.i as i64, c.j as i64);
                }
            }
        }
    }
    // Build bottom-up.
    let mut grids: [Option<Grid>; 6] = Default::default();
    for f in 0..6u8 {
        if let Some(r) = need[r0 as usize][f as usize] {
            grids[f as usize] = Some(root(g, f, r0, r));
        }
    }
    // The level above the parent's, whose channels the valleys follow (decision 0033).
    let mut older: [Option<Grid>; 6] = Default::default();
    for l in r0 + 1..=level {
        let mut next: [Option<Grid>; 6] = Default::default();
        for f in 0..6u8 {
            let Some(r) = need[l as usize][f as usize] else { continue };
            let (w, h) = ((r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
            let (pi0, pj0, pw, ph) = parent_span(r.i0, r.j0, w, h);
            let parent = gather(&grids, f, l - 1, pi0, pj0, pw, ph);
            let grand = (VALLEYS && (VALLEY_FROM..=VALLEY_TO).contains(&l)).then(|| {
                let (gi0, gj0, gw, gh) = parent_span(pi0, pj0, pw, ph);
                gather(&older, f, l - 2, gi0, gj0, gw, gh)
            });
            next[f as usize] = Some(refine(g, &parent, grand.as_ref(), f, l, r.i0, r.j0, w, h));
        }
        older = std::mem::replace(&mut grids, next);
    }
    gather(&grids, face, level, i0, j0, w, h)
}

/// The values of a rectangle inside one face at the root level or above it: copies of the coarse
/// levels (decision 0034), or level 0 of the global pass.
fn root(g: &Global, face: u8, level: u8, r: Rect) -> Grid {
    let (w, h) = ((r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
    if let Some(co) = g.coarse.as_ref().filter(|_| ERODED) {
        let f = &co.levels[level as usize];
        let mut out = Grid::with_capacity(face, level, r.i0, r.j0, w, h);
        for j in r.j0..=r.j1 {
            for i in r.i0..=r.i1 {
                let k = cube::index(cube::Cell { face, level, i: i as u32, j: j as u32 });
                let dr = f.drain[k];
                out.elev.push(f.elev[k]);
                out.rough.push(f.rough.get(k));
                out.oct.push([0.0; 2]);
                out.uplift.push(f.uplift.get(k));
                out.tsl.push(f.tsl.get(k));
                out.rain.push(f.rain.get(k));
                out.plate.push(f.plate[k]);
                out.river.push(f.river[k]);
                out.flow.push(if f.river[k] != 0 { f.q[k] } else { 0.0 });
                out.drain.push(dr);
                out.q.push(if river::drains(dr) { f.q[k] } else { 0.0 });
                out.bed.push(0.0);
                out.cross.push(if river::drains(dr) { co.crossing(g.seed, level, k) } else { Crossing::default() });
            }
        }
        return out;
    }
    assert_eq!(level, 0, "without the coarse levels the cascade roots at level 0");
    let mut out = Grid::with_capacity(face, 0, r.i0, r.j0, w, h);
    for j in r.j0..=r.j1 {
        for i in r.i0..=r.i1 {
            let k = cube::index(cube::Cell { face, level: 0, i: i as u32, j: j as u32 });
            out.elev.push(g.elevation[k]);
            out.rough.push(g.roughness[k]);
            out.oct.push([0.0; 2]);
            out.uplift.push(g.uplift[k]);
            out.tsl.push(g.temperature_sl[k]);
            out.rain.push(g.precipitation[k]);
            out.plate.push(g.plate[k]);
            out.river.push(g.river[k]);
            out.flow.push(if g.river[k] != 0 { g.discharge[k] } else { 0.0 });
            out.drain.push(g.drain[k]);
            out.q.push(if g.drain[k] != 0 { g.discharge[k] } else { 0.0 });
            out.bed.push(if VALLEYS { g.bed[k] } else { 0.0 });
            out.cross.push(if river::drains(g.drain[k]) { river::crossing0(g, k) } else { Crossing::default() });
        }
    }
    out
}

/// Standard deviation of `det::grad3`, measured over a million points (det tests).
const GRAD3_SD: f64 = 0.27;
/// Lattice step of a detail octave in cells of its level: fine enough to keep detail at the
/// pixel when a level is drawn a cell to a pixel, coarse enough that the octave is smooth when it
/// is first subdivided (seam 1.03 to 1.07 against 1.05 to 1.09 at one cell).
const DETAIL_STEP: f64 = 1.5;
/// Detail octaves evaluated at each cell's own position rather than subdivided (see
/// `detail_field`): the cell's level and the one before it. Three were needed under Chaikin's
/// mask; under the quartic mask two give a seam of 1.00 to 1.03 by block size (one: up to 1.06),
/// and each octave dropped is a third of the noise, about half of a map tile's build (decision 0032).
const DIRECT_OCTAVES: u8 = 2;

/// Detail octave `level` as a function of direction: gradient noise on the sphere with a lattice
/// step of DETAIL_STEP cells of that level. Its lattice is turned by a rotation per level so it lines
/// up with neither the cube's lattice nor the other octaves', and it is defined on the sphere, so
/// it runs on across face edges. Unit standard deviation; zero at level 0.
///
/// M2.5 rung 1: per-cell white noise, subdivided at the next level, stepped at every block edge
/// (the lattice seam measured 1.5 to 1.9). Subdividing any octave while it is still rough at the
/// parent's scale does the same, so an octave is evaluated where each cell lies at its own level
/// and the one after it (DIRECT_OCTAVES), and only subdivided from then on, when its lattice step
/// is three parent cells and the quartic subdivision is smooth.
fn detail_field(seed: u64, level: u8) -> impl Fn([f64; 3]) -> f64 {
    let a = det::random_dir(seed, T_DETAIL, level as i64);
    let b = det::norm(det::cross(a, det::random_dir(seed, T_DETAIL, 1000 + level as i64)));
    let c = det::cross(a, b);
    // Lattice step DETAIL_STEP cells of `level` (a cell spans π/2n of arc on average).
    let k = cube::cells_per_edge(level) as f64 * 2.0 / (std::f64::consts::PI * DETAIL_STEP);
    let (a, b, c) = (det::scale(a, k), det::scale(b, k), det::scale(c, k));
    move |d: [f64; 3]| {
        if level == 0 {
            return 0.0;
        }
        det::grad3(seed, T_DETAIL, [det::dot(d, a), det::dot(d, b), det::dot(d, c)]) * (1.0 / GRAD3_SD)
    }
}

/// A draining cell's channel curves with the height of their beds along them (decision 0033):
/// the stem falls linearly in its parameter from where it enters (the upstream cell's bed, or its
/// own bed at a head) to its own bed; a tributary from its upstream cell's bed to the stem's bed
/// where it joins. Positions in the cell's local frame.
struct Lines {
    cv: crate::channel::Curves,
    /// The stem's bed profile: (parameter, bed) from entry to exit, falling, with a knot at each
    /// junction no higher than the tributary arriving there.
    knots: [(f64, f64); 5],
    n_knots: usize,
    trib_in: [f64; 3],
    trib_join: [f64; 3],
}

impl Lines {
    /// Draining cell (i, j) of `grid`, on its face with its four neighbours in the grid.
    fn of(grid: &Grid, seed: u64, i: i64, j: i64) -> Option<Lines> {
        let cin = grid.cell_in(seed, i, j)?;
        let cv = cin.curves();
        let nb_bed = |d: usize| {
            let (di, dj) = river::STEP[d];
            grid.bed[grid.index(i + di, j + dj)]
        };
        let stem_out = grid.bed[grid.index(i, j)];
        let stem_in = match cin.main {
            Some((d, _)) => nb_bed(d).max(stem_out),
            None => stem_out,
        };
        // Junctions in order along the stem.
        let mut joins: [(f64, usize); 3] = [(0.0, 0); 3];
        for (n, jn) in joins.iter_mut().enumerate().take(cv.n_tribs) {
            *jn = (cv.stem.nearest(cv.tribs[n].1.p[3]).0, n);
        }
        joins[..cv.n_tribs].sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut l = Lines { cv, knots: [(0.0, stem_in); 5], n_knots: 1, trib_in: [0.0; 3], trib_join: [0.0; 3] };
        let mut run = stem_in;
        for &(t, n) in &joins[..cv.n_tribs] {
            let tin = nb_bed(cv.tribs[n].0).max(stem_out);
            run = run.min(stem_in + (stem_out - stem_in) * t).min(tin).max(stem_out);
            l.knots[l.n_knots] = (t, run);
            l.n_knots += 1;
            l.trib_in[n] = tin;
            l.trib_join[n] = run;
        }
        l.knots[l.n_knots] = (1.0, stem_out);
        l.n_knots += 1;
        Some(l)
    }

    fn stem_bed(&self, t: f64) -> f64 {
        for w in self.knots[..self.n_knots].windows(2) {
            let ((t0, b0), (t1, b1)) = (w[0], w[1]);
            if t <= t1 {
                return if t1 > t0 { b0 + (b1 - b0) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { b1 };
            }
        }
        self.knots[self.n_knots - 1].1
    }

    /// Every curve's distance from `q` and the bed at its nearest point.
    fn each(&self, q: crate::channel::P2, mut f: impl FnMut(f64, f64)) {
        let (t, d) = self.cv.stem.nearest(q);
        f(d, self.stem_bed(t));
        for n in 0..self.cv.n_tribs {
            let (t, d) = self.cv.tribs[n].1.nearest(q);
            f(d, self.trib_in[n] + (self.trib_join[n] - self.trib_in[n]) * t);
        }
    }
}

/// One level of refinement for a rectangle inside one face, from its parent cells in the same
/// face frame (`parent` covers `parent_span`, unfolded across face edges where it crosses them).
#[allow(clippy::too_many_arguments)]
fn refine(
    g: &Global,
    parent: &Grid,
    grand: Option<&Grid>,
    face: u8,
    level: u8,
    i0: i64,
    j0: i64,
    w: usize,
    h: usize,
) -> Grid {
    let seed = g.seed;
    let p = |i: i64, j: i64| {
        let i = i.clamp(parent.i0, parent.i0 + parent.w as i64 - 1);
        let j = j.clamp(parent.j0, parent.j0 + parent.h as i64 - 1);
        parent.at(i, j)
    };
    // What is subdivided: the parent without its two newest octaves, which the children evaluate
    // again where they lie (`detail_field`).
    let pb = |i: i64, j: i64| {
        let i = i.clamp(parent.i0, parent.i0 + parent.w as i64 - 1);
        let j = j.clamp(parent.j0, parent.j0 + parent.h as i64 - 1);
        let k = parent.index(i, j);
        let o = parent.oct[k];
        // The parent's octaves its children evaluate again: its own (o[1]) and, with three direct
        // octaves, the one before (o[0]).
        let again = match DIRECT_OCTAVES {
            3 => o[0] + o[1],
            2 => o[1],
            _ => 0.0,
        };
        (parent.elev[k] - again, parent.rough[k])
    };
    // Quartic B-spline subdivision (dual, mask 1 5 10 10 5 1 / 16 per axis): a child reads the
    // 3 x 3 parents around it with weights 5/16, 10/16, 1/16 toward its side. Chaikin's quadratic
    // mask (3/4, 1/4) let a twentieth to a tenth of any pattern a few cells across alias into
    // steps at the block edges, and each level carried the steps down (M2.5 rung 1: the seam at
    // the widest block size 1.04 to 1.07 at levels 10 to 14; with this mask 1.00 to 1.03, real
    // ground 0.99 to 1.00).
    let quartic =
        |odd: bool| if odd { [1.0 / 16.0, 10.0 / 16.0, 5.0 / 16.0] } else { [5.0 / 16.0, 10.0 / 16.0, 1.0 / 16.0] };
    let octs: Vec<_> = (0..DIRECT_OCTAVES)
        .map(|k| level as i64 - k as i64)
        // Octaves of the root level and above are in the solved ground already (decision 0034).
        .filter(|&m| m > root_level() as i64)
        .map(|m| (m as u8, detail_field(seed, m as u8)))
        .collect();
    let nc = cube::cells_per_edge(level) as f64;
    let pk = |i: i64, j: i64| {
        let i = i.clamp(parent.i0, parent.i0 + parent.w as i64 - 1);
        let j = j.clamp(parent.j0, parent.j0 + parent.h as i64 - 1);
        parent.index(i, j)
    };
    let gullies = (GULLY_FROM..=GULLY_TO).contains(&level) && !(VALLEYS && (VALLEY_FROM..=VALLEY_TO).contains(&level));
    // Each parent's valleys, once: their depth, and their phase as unit phasors, at the parent's
    // centre and for each offset a child can lie at from it (-1.25 to 1.25 parent cells per axis,
    // in steps of a half). The phase is linear in position, so a child's phasor is the product of
    // three of these, which spares a sine and cosine per child and parent.
    #[derive(Clone, Copy, Default)]
    struct Valleys {
        amp: f64,
        at: (f64, f64),
        ex: [(f64, f64); 6],
        ey: [(f64, f64); 6],
    }
    let turn = |t: f64| (det::cos_turn(t), det::sin_turn(t));
    let valleys: Vec<Valleys> = if gullies {
        (0..parent.h as i64)
            .flat_map(|j| (0..parent.w as i64).map(move |i| (parent.i0 + i, parent.j0 + j)))
            .map(|(qi, qj)| {
                // Downhill gradient at the parent, metres per parent cell.
                let gx = (p(qi + 1, qj).0 - p(qi - 1, qj).0) * 0.5;
                let gy = (p(qi, qj + 1).0 - p(qi, qj - 1).0) * 0.5;
                let g = (gx * gx + gy * gy).sqrt();
                if g <= 0.0 {
                    return Valleys::default();
                }
                // Across-slope coordinate in valleys: one valley per GULLY_PERIOD parent cells.
                let (ux, uy) = (-gy / (g * GULLY_PERIOD), gx / (g * GULLY_PERIOD));
                let off = |k: usize| k as f64 * 0.5 - 1.25;
                Valleys {
                    amp: GULLY_K * g,
                    at: turn(qi as f64 * ux + qj as f64 * uy),
                    ex: std::array::from_fn(|k| turn(off(k) * ux)),
                    ey: std::array::from_fn(|k| turn(off(k) * uy)),
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    // Valley depth at child cell (ci, cj), before the block mean is taken out.
    let gully = |ci: i64, cj: i64| {
        // Child centre in parent lattice units, and the nine parent centres around it, weighted
        // by the quadratic B-spline. Bilinear weights kinked the valleys along every parent line,
        // and subdivision carried the creases down (M2.5 rung 1: seam 1.10 at level 14).
        let (x, y) = ((ci as f64 + 0.5) * 0.5 - 0.5, (cj as f64 + 0.5) * 0.5 - 0.5);
        // The nearest parent centre is the child's own parent (x is a quarter cell from it).
        let (qx, qy) = ((ci >> 1) as f64, (cj >> 1) as f64);
        let bs = |t: f64| [0.5 * (0.5 - t) * (0.5 - t), 0.75 - t * t, 0.5 * (0.5 + t) * (0.5 + t)];
        let (wx, wy) = (bs(x - qx), bs(y - qy));
        let (mut re, mut im, mut amp_sum) = (0.0, 0.0, 0.0);
        for (k, wq) in (0..9).map(|k| (k, wx[k % 3] * wy[k / 3])) {
            let (qi, qj) = (qx as i64 + (k % 3) as i64 - 1, qy as i64 + (k / 3) as i64 - 1);
            let v = &valleys[pk(qi, qj)];
            if v.amp <= 0.0 {
                continue;
            }
            // The child's offset from this parent, as an index into its phasors.
            // Exact: the offsets are multiples of a quarter.
            let (kx, ky) = (((x - qi as f64 + 1.25) * 2.0) as usize, ((y - qj as f64 + 1.25) * 2.0) as usize);
            let mul = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
            let (c, s) = mul(mul(v.at, v.ex[kx]), v.ey[ky]);
            re += wq * c;
            im += wq * s;
            amp_sum += wq * v.amp;
        }
        let m = (re * re + im * im).sqrt();
        if m <= 1e-12 {
            return 0.0;
        }
        // A V valley where the blended phase is zero: |sin(θ/2)| = sqrt((1 - cos θ) / 2), in
        // [0, 1]. Where directions disagree the phasors partly cancel (m < 1) and the valleys fade.
        let v = ((1.0 - re / m) * 0.5).max(0.0).sqrt();
        amp_sum * m * v
    };
    // Every child value over the rectangle grown to whole 2x2 blocks, computed once: a child's
    // value and its block mean read the same table, so the bits match computing them in place.
    // The blocks to correct, and the children of the blocks the correction reads around them.
    let (bi0, bj0) = (i0 & !1, j0 & !1);
    let bw = ((((i0 + w as i64 - 1) | 1) - bi0 + 1) / 2) as usize;
    let bh = ((((j0 + h as i64 - 1) | 1) - bj0 + 1) / 2) as usize;
    let (gi0, gj0) = (bi0 - 2 * (SMOOTH_RING + UN_RING), bj0 - 2 * (SMOOTH_RING + UN_RING));
    let (gw, gh) = (2 * (bw + 2 * (SMOOTH_RING + UN_RING) as usize), 2 * (bh + 2 * (SMOOTH_RING + UN_RING) as usize));
    // The Chaikin stencil as parent indices: (own parent, across i, across j, diagonal).
    let stencil = |ci: i64, cj: i64| {
        let (pi, pj) = (ci >> 1, cj >> 1);
        let ni = if ci & 1 == 0 { pi - 1 } else { pi + 1 };
        let nj = if cj & 1 == 0 { pj - 1 } else { pj + 1 };
        [pk(pi, pj), pk(ni, pj), pk(pi, nj), pk(ni, nj)]
    };
    let smooth = |f: &[f64], k: &[usize; 4]| 0.5625 * f[k[0]] + 0.1875 * f[k[1]] + 0.1875 * f[k[2]] + 0.0625 * f[k[3]];
    #[derive(Clone, Copy, Default)]
    struct Pre {
        sub: f64,
        rough: f64,
        /// The direct octaves at the child, summed, and the two newest alone.
        noise: f64,
        oct: [f64; 2],
        gully: f64,
        uplift: f64,
        tsl: f64,
        rain: f64,
    }
    // The subdivision separably: each parent row filtered along i at every child column, then
    // three of those rows along j.
    let pr0 = (gj0 >> 1) - 1;
    let prn = (((gj0 + gh as i64 - 1) >> 1) + 1 - pr0 + 1) as usize;
    let mut rows = Vec::with_capacity(prn * gw);
    for pj in pr0..pr0 + prn as i64 {
        for ci in gi0..gi0 + gw as i64 {
            let (pi, wx) = (ci >> 1, quartic(ci & 1 == 1));
            let (mut e, mut r) = (0.0, 0.0);
            for (di, wi) in wx.iter().enumerate() {
                let (a, ra) = pb(pi + di as i64 - 1, pj);
                e += wi * a;
                r += wi * ra;
            }
            rows.push((e, r));
        }
    }
    let subdiv = |ci: i64, cj: i64| {
        let (pj, wy) = (cj >> 1, quartic(cj & 1 == 1));
        let (mut e, mut r) = (0.0, 0.0);
        for (dj, wj) in wy.iter().enumerate() {
            let (a, ra) = rows[(pj + dj as i64 - 1 - pr0) as usize * gw + (ci - gi0) as usize];
            e += wj * a;
            r += wj * ra;
        }
        (e, r)
    };
    // Slope at each parent (m per parent cell, land only), and at a child by the quadratic
    // B-spline over the nine parents around it, so the noise limit never steps at a block edge.
    let pslope: Vec<f64> = (0..parent.h as i64)
        .flat_map(|j| (0..parent.w as i64).map(move |i| (parent.i0 + i, parent.j0 + j)))
        .map(|(qi, qj)| {
            let e = |a: i64, b: i64| p(a, b).0.max(0.0);
            let gx = (e(qi + 1, qj) - e(qi - 1, qj)) * 0.5;
            let gy = (e(qi, qj + 1) - e(qi, qj - 1)) * 0.5;
            (gx * gx + gy * gy).sqrt()
        })
        .collect();
    let cslope = |ci: i64, cj: i64| {
        let (x, y) = ((ci as f64 + 0.5) * 0.5 - 0.5, (cj as f64 + 0.5) * 0.5 - 0.5);
        let (qx, qy) = ((ci >> 1) as f64, (cj >> 1) as f64);
        let bs = |t: f64| [0.5 * (0.5 - t) * (0.5 - t), 0.75 - t * t, 0.5 * (0.5 + t) * (0.5 + t)];
        let (wx, wy) = (bs(x - qx), bs(y - qy));
        let mut s = 0.0;
        for k in 0..9 {
            s += wx[k % 3] * wy[k / 3] * pslope[pk(qx as i64 + (k % 3) as i64 - 1, qy as i64 + (k / 3) as i64 - 1)];
        }
        s
    };
    let mut pre = Vec::with_capacity(gw * gh);
    for cj in gj0..gj0 + gh as i64 {
        for ci in gi0..gi0 + gw as i64 {
            let (sub, rough) = subdiv(ci, cj);
            // How much of the land's noise limit applies: none at sea, all of it on land, blended
            // over a band of the level's own detail amplitude so the coast does not step.
            let band = 2.0 * amplitude(level) * rough.max(1e-6);
            let on_land = (sub / band + 0.5).clamp(0.0, 1.0);
            let gc = cslope(ci, cj);
            let k = stencil(ci, cj);
            let d = cube::dir_of(face, -1.0 + (ci as f64 + 0.5) * 2.0 / nc, -1.0 + (cj as f64 + 0.5) * 2.0 / nc);
            // Octave amplitude follows the smooth subdivided roughness, so it never steps at a
            // block edge either.
            let mut oct = [0.0; 2];
            let mut sum = 0.0;
            for (m, f) in &octs {
                // Each octave at most NOISE_SLOPE_K of the drop across its wavelength (on land).
                let wave = DETAIL_STEP * (1u64 << (level - m)) as f64 * 0.5;
                let limit = NOISE_SLOPE_K * gc * wave / amplitude(*m);
                let r = if VALLEYS { rough + on_land * (rough.min(limit) - rough) } else { rough };
                let o = amplitude(*m) * r * f(d);
                sum += o;
                match level - m {
                    0 => oct[1] = o,
                    1 => oct[0] = o,
                    _ => {}
                }
            }
            pre.push(Pre {
                sub,
                rough,
                noise: sum,
                oct,
                gully: if gullies { gully(ci, cj) } else { 0.0 },
                uplift: smooth(&parent.uplift, &k),
                tsl: smooth(&parent.tsl, &k),
                rain: smooth(&parent.rain, &k),
            });
        }
    }
    let at = |ci: i64, cj: i64| &pre[(cj - gj0) as usize * gw + (ci - gi0) as usize];

    // The mean correction (I3, as a tolerance since decision 0028). A child's own value is
    // subdivision plus detail; each block's residual r (the parent less the four children's
    // mean) is added back so the block keeps its parent's mean. Adding it exactly leaves a step
    // on every block edge (M2.5 rung 1: the lattice seam measured 1.5 to 1.9 at every level):
    // the part of r that changes from block to block, subdivided, is constant over a block and
    // flips at its edge, whatever smooth field carries it. So only the smooth part of r is put
    // back: r low-passed (SMOOTH_BLUR passes of [1 2 1]/4), then carried by the same smooth
    // subdivision S of a field y with M S y = r_low, M the block mean, by Richardson iterations
    // y += ω (r_low - M S y) (M S is the 6/64, 1/64 stencil below, eigenvalues in [1/4, 1]).
    // What is left is the block-to-block part of the detail's own mean: noise at the child's
    // scale, a small share of the detail amplitude, far under a pixel wherever the parent is
    // drawn. Each pass reads one parent ring further, so the window carries SMOOTH_RING rings,
    // and a cell's value is the same arithmetic whichever window asks for it (I1).
    // Detail scales with the subdivided roughness, which varies smoothly: the parent's own value
    // would change the amplitude in a step at every block edge.
    let candidate = |q: &Pre| q.sub + q.noise + q.gully;
    let (rw, rh) = (gw / 2, gh / 2);
    let mut res = vec![0.0; rw * rh];
    for (b, r) in res.iter_mut().enumerate() {
        let (pi, pj) = ((gi0 >> 1) + (b % rw) as i64, (gj0 >> 1) + (b / rw) as i64);
        let pc = pk(pi, pj);
        let (ci, cj) = (2 * pi, 2 * pj);
        let m = (candidate(at(ci, cj))
            + candidate(at(ci + 1, cj))
            + candidate(at(ci, cj + 1))
            + candidate(at(ci + 1, cj + 1)))
            * 0.25;
        *r = parent.elev[pc] - m;
    }
    let blur = SMOOTH_BLUR as usize;
    let mut low = res.clone();
    let mut tmp = low.clone();
    for n in 1..=blur {
        for bj in n..rh - n {
            for bi in n..rw - n {
                let v = |di: isize, dj: isize| low[(bj as isize + dj) as usize * rw + (bi as isize + di) as usize];
                tmp[bj * rw + bi] = (4.0 * v(0, 0)
                    + 2.0 * (v(1, 0) + v(-1, 0) + v(0, 1) + v(0, -1))
                    + (v(1, 1) + v(-1, 1) + v(1, -1) + v(-1, -1)))
                    * (1.0 / 16.0);
            }
        }
        std::mem::swap(&mut low, &mut tmp);
        tmp.copy_from_slice(&low);
    }
    let mut y = low.clone();
    let mut next = y.clone();
    let iters = SMOOTH_ITERS as usize;
    for n in blur + 1..=blur + iters {
        for bj in n..rh - n {
            for bi in n..rw - n {
                let v = |di: isize, dj: isize| y[(bj as isize + dj) as usize * rw + (bi as isize + di) as usize];
                let ms = (36.0 * v(0, 0)
                    + 6.0 * (v(1, 0) + v(-1, 0) + v(0, 1) + v(0, -1))
                    + (v(1, 1) + v(-1, 1) + v(1, -1) + v(-1, -1)))
                    * (1.0 / 64.0);
                let b = bj * rw + bi;
                next[b] = y[b] + SMOOTH_STEP * (low[b] - ms);
            }
        }
        std::mem::swap(&mut y, &mut next);
        next.copy_from_slice(&y);
    }
    // The correction at each child of the blocks: S y.
    let yv = |pi: i64, pj: i64| y[(pj - (gj0 >> 1)) as usize * rw + (pi - (gi0 >> 1)) as usize];
    let sy = |ci: i64, cj: i64| {
        let (pi, pj) = (ci >> 1, cj >> 1);
        let ni = if ci & 1 == 0 { pi - 1 } else { pi + 1 };
        let nj = if cj & 1 == 0 { pj - 1 } else { pj + 1 };
        0.5625 * yv(pi, pj) + 0.1875 * yv(ni, pj) + 0.1875 * yv(pi, nj) + 0.0625 * yv(ni, nj)
    };
    // Over the window's blocks and UN_RING rings beyond (un-nesting reads their ground).
    let (cbw, cbh) = (bw + 2 * UN_RING as usize, bh + 2 * UN_RING as usize);
    let (cbi0, cbj0) = ((bi0 >> 1) - UN_RING, (bj0 >> 1) - UN_RING);
    let mut corr = vec![0.0; 4 * cbw * cbh];
    for b in 0..cbw * cbh {
        let (pi, pj) = (cbi0 + (b % cbw) as i64, cbj0 + (b / cbw) as i64);
        let (ci, cj) = (2 * pi, 2 * pj);
        let x = [sy(ci, cj), sy(ci + 1, cj), sy(ci, cj + 1), sy(ci + 1, cj + 1)];
        corr[4 * b..4 * b + 4].copy_from_slice(&x);
    }
    let corrected = |ci: i64, cj: i64| {
        let b = ((cj >> 1) - cbj0) as usize * cbw + ((ci >> 1) - cbi0) as usize;
        candidate(at(ci, cj)) + corr[4 * b + ((cj & 1) * 2 + (ci & 1)) as usize]
    };

    // Drainage: the block of every draining parent, once (river::drain_block, decision 0025), over
    // two rings of blocks beyond the window's: un-nesting below decides for one ring of blocks
    // and reads the channels of the next.
    let (rbi0, rbj0) = ((bi0 >> 1) - UN_RING, (bj0 >> 1) - UN_RING);
    let (rbw, rbh) = (bw + 2 * UN_RING as usize, bh + 2 * UN_RING as usize);
    let rb = |pi: i64, pj: i64| {
        let (x, y) = (pi - rbi0, pj - rbj0);
        (x >= 0 && y >= 0 && x < rbw as i64 && y < rbh as i64).then(|| y as usize * rbw + x as usize)
    };
    let np = cube::cells_per_edge(level - 1) as i64;
    let mut rdrains: Vec<Option<river::DrainBlock>> = (0..rbw * rbh)
        .map(|b| {
            let (pi, pj) = (rbi0 + (b % rbw) as i64, rbj0 + (b / rbw) as i64);
            // Blocks across a face edge are not read: their crossings are in another frame.
            if pi < 0 || pj < 0 || pi >= np || pj >= np {
                return None;
            }
            let pc = pk(pi, pj);
            if !river::drains(parent.drain[pc]) {
                return None;
            }
            let par = parent.drain_parent(pc, river::STEP.map(|(di, dj)| pk(pi + di, pj + dj)));
            Some(river::drain_block(seed, face, level, pi, pj, &par))
        })
        .collect();
    // Valleys (decision 0033): the channels of the level two above, each with its bed line, for
    // every grandparent cell the children here can lie near (on this face).
    let valleys_on = grand.is_some();
    let gp_lines: Vec<Option<Lines>> = match grand {
        Some(gr) => {
            let ng = cube::cells_per_edge(level - 2) as i64;
            (0..gr.h as i64)
                .flat_map(|j| (0..gr.w as i64).map(move |i| (gr.i0 + i, gr.j0 + j)))
                .map(|(gi, gj)| {
                    let inner =
                        gi > gr.i0 && gj > gr.j0 && gi < gr.i0 + gr.w as i64 - 1 && gj < gr.j0 + gr.h as i64 - 1;
                    let on = gi >= 0 && gj >= 0 && gi < ng && gj < ng;
                    if inner && on { Lines::of(gr, seed, gi, gj) } else { None }
                })
                .collect()
        }
        None => Vec::new(),
    };
    // The ground on land: the lower of the land surface and each nearby valley, a flat floor on
    // the bed then walls rising by the level's cut every half cell, fading back to the land
    // surface between half and all of VALLEY_REACH from the channel (so the 3 x 3 grandparent
    // cells searched hold every valley that reaches a child).
    let ground = |ci: i64, cj: i64| {
        let land = corrected(ci, cj);
        if !valleys_on {
            return land;
        }
        let gr = grand.expect("grandparent grid");
        let me = at(ci, cj);
        let cut = valley_cut(level, me.rough.max(0.0));
        let (x, y) = ((ci as f64 + 0.5) * 0.25, (cj as f64 + 0.5) * 0.25);
        let (gx, gy) = (x.floor() as i64, y.floor() as i64);
        // Each nearby curve's valley surface and how much of it applies, and the land's least
        // height above a bed, each divided by its curve's weight so a curve fading out of reach
        // fades out of this too (continuous as curves come into the cells searched).
        let mut vs: [(f64, f64); 36] = [(0.0, 0.0); 36];
        let mut n = 0;
        let quiet = land - me.noise;
        let mut above = f64::INFINITY;
        for dj in -1..=1 {
            for di in -1..=1 {
                let (a, b) = (gx + di, gy + dj);
                if a < gr.i0 || b < gr.j0 || a >= gr.i0 + gr.w as i64 || b >= gr.j0 + gr.h as i64 {
                    continue;
                }
                let Some(l) = &gp_lines[gr.index(a, b)] else { continue };
                l.each([x - a as f64, y - b as f64], |d, bed| {
                    let s = ((VALLEY_REACH - d) / (0.5 * VALLEY_REACH)).clamp(0.0, 1.0);
                    let wgt = s * s * (3.0 - 2.0 * s);
                    if wgt > 0.0 && n < vs.len() {
                        vs[n] = (bed + 2.0 * cut * (4.0 * d - VALLEY_FLOOR).max(0.0), wgt);
                        n += 1;
                        above = above.min((quiet - bed).max(0.0) / wgt);
                    }
                });
            }
        }
        // This level's noise is texture on the slopes between valleys: on land it fades out
        // where the land comes within two cuts of a bed, so a dip in it never sinks below a bed
        // the valley downstream then rims (decision 0033: with no noise the valleys drain).
        let shore = 2.0 * amplitude(level) * me.rough.max(1e-6);
        let on_land = (quiet / shore + 0.5).clamp(0.0, 1.0);
        let fade = ((above - cut) / cut.max(1e-6)).clamp(0.0, 1.0);
        let phi = 1.0 + on_land * (fade - 1.0);
        let land = quiet + phi * me.noise;
        let mut e = land;
        for &(v, wgt) in &vs[..n] {
            e = e.min(land - wgt * (land - v).max(0.0));
        }
        e
    };
    // The ground of every child of the two rings of blocks, once.
    let (rci0, rcj0, rcw, rch) = (2 * rbi0, 2 * rbj0, 2 * rbw, 2 * rbh);
    let groundv: Vec<f64> = (0..rcw * rch).map(|k| ground(rci0 + (k % rcw) as i64, rcj0 + (k / rcw) as i64)).collect();
    let gnd = |ci: i64, cj: i64| groundv[(cj - rcj0) as usize * rcw + (ci - rci0) as usize];
    // Un-nesting (decision 0033): a child off its parent's channel drains to the lowest of the
    // channel children beside it, whichever block they are in, so catchments are not bound to
    // the parents' cell lines and divides leave them. Channel children never change, and a side
    // child only ever drains to one, so no loop can form. Decided for the window's blocks and one
    // ring beyond, whose choices change the window's inflows.
    let nch = cube::cells_per_edge(level) as i64;
    let kid_of = |ci: i64, cj: i64| ((cj & 1) * 2 + (ci & 1)) as usize;
    let on_channel = |ci: i64, cj: i64| {
        (ci >= 0 && cj >= 0 && ci < nch && cj < nch)
            && rb(ci >> 1, cj >> 1).and_then(|b| rdrains[b].as_ref()).is_some_and(|d| d.on[kid_of(ci, cj)])
    };
    let mut moves = Vec::new();
    for pj in rbj0 + 1..rbj0 + rbh as i64 - 1 {
        for pi in rbi0 + 1..rbi0 + rbw as i64 - 1 {
            let Some(db) = rb(pi, pj).and_then(|b| rdrains[b].as_ref()).filter(|_| VALLEYS) else { continue };
            for k in 0..4usize {
                if db.on[k] {
                    continue;
                }
                let (ci, cj) = (2 * pi + (k & 1) as i64, 2 * pj + (k >> 1) as i64);
                let mut best: Option<(f64, usize)> = None;
                for (d, (di, dj)) in river::STEP.iter().enumerate() {
                    let (ni, nj) = (ci + di, cj + dj);
                    if on_channel(ni, nj) && best.is_none_or(|b| gnd(ni, nj) < b.0) {
                        best = Some((gnd(ni, nj), d));
                    }
                }
                if let Some((_, d)) = best
                    && d != river::out_dir(db.flags[k])
                {
                    moves.push((pi, pj, k, d));
                }
            }
        }
    }
    let in_mask = |f: u8| (0..4).filter(|&d| river::enters_from(f, d)).fold(0u8, |m, d| m | 1 << d);
    for &(pi, pj, k, d) in &moves {
        let (ci, cj) = (2 * pi + (k & 1) as i64, 2 * pj + (k >> 1) as i64);
        let b = rb(pi, pj).expect("a block in the rings");
        // The old receiver is in the same block: it loses this inflow.
        let old = river::out_dir(rdrains[b].as_ref().unwrap().flags[k]);
        let (oi, oj) = (ci + river::STEP[old].0, cj + river::STEP[old].1);
        if let Some(ob) = rb(oi >> 1, oj >> 1)
            && let Some(od) = rdrains[ob].as_mut()
        {
            let ok = kid_of(oi, oj);
            let f = od.flags[ok];
            od.flags[ok] = river::drain_flags(river::out_dir(f), in_mask(f) & !(1 << river::back(old)));
        }
        // The new receiver gains it.
        let (ni, nj) = (ci + river::STEP[d].0, cj + river::STEP[d].1);
        let nb = rb(ni >> 1, nj >> 1).expect("a channel child in the rings");
        let (r_out, q_k) = {
            let nd = rdrains[nb].as_mut().unwrap();
            let nk = kid_of(ni, nj);
            let f = nd.flags[nk];
            nd.flags[nk] = river::drain_flags(river::out_dir(f), in_mask(f) | 1 << river::back(d));
            (river::out_dir(f), 0.0)
        };
        let db = rdrains[b].as_mut().unwrap();
        let f = db.flags[k];
        db.flags[k] = river::drain_flags(d, in_mask(f));
        let h = det::hash(seed, T_UNNEST, face as i64, level as i64, ci, cj);
        let lean = 0.5 * crate::channel::dot(crate::channel::outward(r_out), crate::channel::along(d));
        db.cross[k] =
            Crossing::clamped(crate::channel::hashed_s(det::unit(h)), lean + 0.3 * (det::unit(det::mix(h)) - 0.5));
        let qk = db.q[k] + q_k;
        let nd = rdrains[nb].as_mut().unwrap();
        nd.q[kid_of(ni, nj)] += qk;
    }
    let drains: Vec<Option<&river::DrainBlock>> = (0..bw * bh)
        .map(|b| {
            let (pi, pj) = ((bi0 >> 1) + (b % bw) as i64, (bj0 >> 1) + (b / bw) as i64);
            rdrains[rb(pi, pj).expect("a window block")].as_ref()
        })
        .collect();
    // Beds of this level's cells, for the valleys two levels down: a cell on its parent's
    // channel takes the parent's bed line nearest its centre (the parent's exit child exactly
    // the parent's bed), a new head the ground less this level's cut; either at least BED_FALL
    // of a cell above the bed it drains to. Channel children first (their receivers are in their
    // own block), then children draining to a channel child in any block, then the rest.
    let fall = BED_FALL * g.radius_m * std::f64::consts::FRAC_PI_2 / nc;
    let beds_needed = VALLEYS && level + 2 <= VALLEY_TO;
    let mut bedv = vec![f64::NAN; rcw * rch];
    let bi = |ci: i64, cj: i64| (cj - rcj0) as usize * rcw + (ci - rci0) as usize;
    if beds_needed {
        let recv_of = |db: &river::DrainBlock, ci: i64, cj: i64| {
            let (di, dj) = river::STEP[river::out_dir(db.flags[kid_of(ci, cj)])];
            (ci + di, cj + dj)
        };
        for pass in 0..3 {
            for pj in rbj0..rbj0 + rbh as i64 {
                for pi in rbi0..rbi0 + rbw as i64 {
                    let Some(db) = rb(pi, pj).and_then(|b| rdrains[b].as_ref()) else { continue };
                    if pass > 0
                        && (pi == rbi0 || pj == rbj0 || pi == rbi0 + rbw as i64 - 1 || pj == rbj0 + rbh as i64 - 1)
                    {
                        continue;
                    }
                    let pc = pk(pi, pj);
                    let b_out = parent.bed[pc];
                    let lines = if pass == 0 { Lines::of(parent, seed, pi, pj) } else { None };
                    // Channel children along the channel, the exit first.
                    let mut order: Vec<usize> = (0..4).collect();
                    let depth = |mut k: usize| {
                        let mut n = 0;
                        loop {
                            let (ci, cj) = (2 * pi + (k & 1) as i64, 2 * pj + (k >> 1) as i64);
                            let (ri, rj) = recv_of(db, ci, cj);
                            if (ri >> 1, rj >> 1) != (pi, pj) || n > 4 {
                                return n;
                            }
                            (k, n) = (kid_of(ri, rj), n + 1);
                        }
                    };
                    order.sort_by_key(|&k| (depth(k), k));
                    for k in order {
                        let (ci, cj) = (2 * pi + (k & 1) as i64, 2 * pj + (k >> 1) as i64);
                        let (ri, rj) = recv_of(db, ci, cj);
                        let inside = (ri >> 1, rj >> 1) == (pi, pj);
                        let r_bed = if ri >= rci0 && rj >= rcj0 && ri < rci0 + rcw as i64 && rj < rcj0 + rch as i64 {
                            bedv[bi(ri, rj)]
                        } else {
                            f64::NAN
                        };
                        let bed = match pass {
                            0 if db.on[k] && !inside => b_out,
                            0 if db.on[k] => {
                                let mut best = (f64::INFINITY, b_out);
                                if let Some(l) = &lines {
                                    l.each([0.25 + 0.5 * (k & 1) as f64, 0.25 + 0.5 * (k >> 1) as f64], |d, bd| {
                                        if d < best.0 {
                                            best = (d, bd);
                                        }
                                    });
                                }
                                best.1.max(r_bed + fall)
                            }
                            1 | 2 if !db.on[k] && bedv[bi(ci, cj)].is_nan() && !r_bed.is_nan() => {
                                (gnd(ci, cj) - valley_cut(level, at(ci, cj).rough.max(0.0))).max(r_bed + fall)
                            }
                            _ => continue,
                        };
                        bedv[bi(ci, cj)] = bed;
                    }
                }
            }
        }
    }
    let child_bed = |ci: i64, cj: i64| {
        let b = bedv[bi(ci, cj)];
        if b.is_nan() { 0.0 } else { b }
    };
    // Rivers: the block of every river parent, once, along its drainage route (river::refine_block, I3).
    let blocks: Vec<Option<river::Block>> = (0..bw * bh)
        .map(|b| {
            let (pi, pj) = ((bi0 >> 1) + (b % bw) as i64, (bj0 >> 1) + (b / bw) as i64);
            let pc = pk(pi, pj);
            if !river::is_river(parent.river[pc]) {
                return None;
            }
            let route = &drains[b].expect("a river cell drains").river;
            let nb = river::STEP.map(|(di, dj)| pk(pi + di, pj + dj));
            let par = river::Parent {
                elev: parent.elev[pc],
                flags: parent.river[pc],
                flow: parent.flow[pc],
                nbr_elev: nb.map(|k| parent.elev[k]),
                nbr_flow: nb.map(|k| parent.flow[k]),
                // The river bit means the same in every face's frame (directions do not).
                out_is_river: river::is_river(parent.river[nb[river::out_dir(parent.river[pc])]]),
            };
            Some(river::refine_block(level, &par, route))
        })
        .collect();
    let block_of = |ci: i64, cj: i64| blocks[((cj - bj0) >> 1) as usize * bw + ((ci - bi0) >> 1) as usize].as_ref();
    let mut out = Grid::with_capacity(face, level, i0, j0, w, h);
    for cj in j0..j0 + h as i64 {
        for ci in i0..i0 + w as i64 {
            let (bi, bj) = (ci & !1, cj & !1);
            let sibs = [(bi, bj), (bi + 1, bj), (bi, bj + 1), (bi + 1, bj + 1)].map(|(x, y)| at(x, y));
            let mean = |f: fn(&Pre) -> f64| sibs.iter().map(|q| f(q)).sum::<f64>() * 0.25;
            let me = at(ci, cj);
            let pc = pk(ci >> 1, cj >> 1);
            // Roughness follows its parent smoothly; patchiness from cell to cell was white noise in
            // the detail's amplitude, which stepped at block edges a level later (rung 1).
            let mut r = me.rough.max(0.0);
            if level > ROUGH_RELAX_FROM {
                r = SURFACE_ROUGHNESS_M + (r - SURFACE_ROUGHNESS_M) * ROUGH_RELAX;
            }
            let kid = ((cj - bj) * 2 + (ci - bi)) as usize;
            let (e, rf, fl) = match block_of(ci, cj) {
                None => (gnd(ci, cj), 0, 0.0),
                Some(b) if river::is_river(b.flags[kid]) => {
                    (if VALLEYS { b.bed[kid].min(gnd(ci, cj)) } else { b.bed[kid] }, b.flags[kid], b.flow[kid])
                }
                // A bank: its own relief, not raised to make up for the bed. A raise by block was a
                // step at every block edge along every river (M2.5 rung 1); the bed is at most a
                // share of the drop to the next river cell below the parent, so the block's mean
                // stays within a pixel of it (decision 0028).
                Some(_) => (gnd(ci, cj), 0, 0.0),
            };
            out.elev.push(e);
            out.rough.push(r);
            // A river bed carries no detail of its own (its block sets it), so none is taken out.
            out.oct.push(if rf != 0 { [0.0; 2] } else { me.oct });
            out.river.push(rf);
            out.flow.push(fl);
            out.bed.push(child_bed(ci, cj));
            match drains[((cj - bj0) >> 1) as usize * bw + ((ci - bi0) >> 1) as usize] {
                Some(d) => {
                    out.drain.push(d.flags[kid]);
                    out.q.push(d.q[kid]);
                    out.cross.push(d.cross[kid]);
                }
                None => {
                    out.drain.push(0);
                    out.q.push(0.0);
                    out.cross.push(Crossing::default());
                }
            }

            // Smooth layers: subdivided, then corrected so each 2x2 block keeps its parent's mean
            // exactly (to rounding), like elevation (I3). Uplift and temperature shift additively;
            // rainfall scales, so it never goes below zero. Rainfall adds no detail of its own:
            // invented patchiness reads as speckle and dithers biome edges; its fine structure
            // should come from refined relief (orographic rain), not noise.
            out.uplift.push(me.uplift + (parent.uplift[pc] - mean(|q| q.uplift)));
            out.tsl.push(me.tsl + (parent.tsl[pc] - mean(|q| q.tsl)));
            let rm = mean(|q| q.rain);
            out.rain.push(if rm > 0.0 { me.rain * (parent.rain[pc] / rm) } else { parent.rain[pc] });

            // Plate: the child joins whichever plate holds most of its stencil weight, with noise
            // per child and plate, so boundaries grow ragged at every level instead of staying
            // on the parent's cell edges.
            let own = stencil(ci, cj);
            let pl = own.map(|k| parent.plate[k]);
            let mut best = pl[0];
            if pl.iter().any(|&x| x != pl[0]) {
                let w4 = [0.5625, 0.1875, 0.1875, 0.0625];
                let mut top = f64::NEG_INFINITY;
                for a in 0..4 {
                    if pl[..a].contains(&pl[a]) {
                        continue;
                    }
                    let wsum: f64 = (0..4).filter(|&b| pl[b] == pl[a]).map(|b| w4[b]).sum();
                    let jitter = det::gauss(det::hash(seed, T_PLATE, pl[a] as i64, level as i64, ci, cj));
                    let score = wsum + PLATE_JITTER * jitter;
                    if score > top {
                        (top, best) = (score, pl[a]);
                    }
                }
            }
            out.plate.push(best);
        }
    }
    out
}

/// The promise rule as a measure (decision 0028, M1 done-when): the mean of a cell's four
/// children `m` against the cell's own height, in pixels. A parent drawn one cell to a pixel
/// shows a height error as a shifted contour, or, where the ground is flat, as a change of
/// shade. One pixel is the larger of the step to its steepest neighbour (a contour moves one
/// pixel) and the height that changes the map's shade by 10% (a step a viewer notices on shaded relief, whose own texture masks
/// anything smaller) at the
/// exaggeration the map uses at that scale (`map/view.rs`: sqrt(m per pixel / 2) from 1 to 30):
/// 0.1 * cell size / exaggeration. Under the sea the map shades relief over a fifth of the range
/// instead of 0.65 (`shaders/map.comp`: 0.8 to 1.0 against 0.35 to 1.0 on land), so the height
/// for the same change of shade is 3.25 times larger there; the descent draws the sea as a level
/// surface. 1.0 is the line; neighbours outside the window are not read.
/// Elevation against its parent, in `within_a_pixel` units. The rule's line is 1.0. Measured
/// 2026-12-19 (seed 2, generator 18, levels 1 to 14): 7 of 45,360 sampled cells over it, the
/// worst 1.96 at level 8 (open sea floor off a coast, at the window's edge where its steepest
/// step is not read) and 1.2 at levels 6 and 7; under 0.85 from level 9 on (decision 0032).
/// Both are held, at face edges and corners as everywhere: the share of cells over the line and
/// the worst cell.
#[cfg(test)]
pub(crate) const ELEV_PIXELS: f64 = 2.0;
#[cfg(test)]
pub(crate) const ELEV_OVER_SHARE: f64 = 0.002;

#[cfg(test)]
pub(crate) fn within_a_pixel(parent: &Grid, i: i64, j: i64, m: f64) -> f64 {
    let p = parent.at(i, j).0;
    let (w, h) = (parent.w as i64, parent.h as i64);
    let step = [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .iter()
        .filter(|(di, dj)| (0..w).contains(&(i + di - parent.i0)) && (0..h).contains(&(j + dj - parent.j0)))
        .map(|(di, dj)| (parent.at(i + di, j + dj).0 - p).abs())
        .fold(0.0, f64::max);
    let cell_m = std::f64::consts::FRAC_PI_2 * 6_371_000.0 / cube::cells_per_edge(parent.level) as f64;
    let exaggeration = (cell_m / 2.0).sqrt().clamp(1.0, 30.0);
    let shade_range = if p < 0.0 { 0.2 } else { 0.65 };
    (m - p).abs() / step.max(0.1 * cell_m / exaggeration * 0.65 / shade_range)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_agree_wherever_they_overlap() {
        let g = Global::generate(3);
        let a = window(&g, 4, 6, 4000, 4100, 24, 20);
        let b = window(&g, 4, 6, 4010, 4105, 30, 30);
        for j in 4105..4120 {
            for i in 4010..4024 {
                assert_eq!(a.at(i, j).0.to_bits(), b.at(i, j).0.to_bits());
            }
        }
    }

    /// (face, start i, start j, step along the edge, step out of the face).
    type Edge = (u8, i64, i64, (i64, i64), (i64, i64));

    /// Every face edge, from each side.
    fn edges(level: u8, len: i64) -> Vec<Edge> {
        let n = cube::cells_per_edge(level) as i64;
        let m = n / 2 - len / 2;
        let mut v = Vec::new();
        for f in 0..6u8 {
            v.push((f, n - 1, m, (0, 1), (1, 0)));
            v.push((f, 0, m, (0, 1), (-1, 0)));
            v.push((f, m, n - 1, (1, 0), (0, 1)));
            v.push((f, m, 0, (1, 0), (0, -1)));
        }
        v
    }

    // M1 done-when: "Tiles work everywhere, including across the edges of the cube faces."
    #[test]
    fn a_cell_is_the_same_from_either_side_of_a_face_edge() {
        let g = Global::generate(3);
        for level in [1u8, 7, 15] {
            let n = cube::cells_per_edge(level) as i64;
            for f in 0..6u8 {
                // A window over the +u edge (and the corner at the far end), seen from this face.
                let a = window(&g, f, level, n - 4, n - 6, 8, 10);
                for j in n - 6..n + 4 {
                    for i in n - 4..n + 4 {
                        let c = cube::wrap(f, level, i, j);
                        let b = window(&g, c.face, level, c.i as i64 - 1, c.j as i64 - 1, 3, 3);
                        assert_eq!(a.at(i, j).0.to_bits(), b.at(c.i as i64, c.j as i64).0.to_bits(), "{f} {i} {j}");
                    }
                }
            }
        }
    }

    #[test]
    fn children_average_to_their_parent_at_edges_and_corners() {
        let g = Global::generate(5);
        let (mut over, mut cells) = (0usize, 0usize);
        for level in [1u8, 9, 16] {
            let n = cube::cells_per_edge(level) as i64;
            for f in 0..6u8 {
                for (ci, cj) in [(0, 0), (n - 3, 0), (0, n - 3), (n - 3, n - 3)] {
                    let parent = window(&g, f, level, ci, cj, 3, 3);
                    let child = window(&g, f, level + 1, 2 * ci, 2 * cj, 6, 6);
                    for j in cj..cj + 3 {
                        for i in ci..ci + 3 {
                            let m = (child.at(2 * i, 2 * j).0
                                + child.at(2 * i + 1, 2 * j).0
                                + child.at(2 * i, 2 * j + 1).0
                                + child.at(2 * i + 1, 2 * j + 1).0)
                                * 0.25;
                            let p = parent.at(i, j).0;
                            let steps = within_a_pixel(&parent, i, j, m);
                            assert!(steps <= ELEV_PIXELS, "{f} {level} {i} {j}: {m} vs {p} ({steps} pixels)");
                            (over, cells) = (over + (steps > 1.0) as usize, cells + 1);
                        }
                    }
                }
            }
        }
        assert!(over as f64 / cells as f64 <= ELEV_OVER_SHARE, "{over} of {cells} cells over a pixel");
    }

    #[test]
    fn face_edges_leave_no_step() {
        // The height step across a face edge against the step across the face's centre line.
        // Both are block boundaries at every level (power-of-two lines), which step more than
        // other lines anywhere in the cascade, so the centre line is the fair control. Each step
        // is taken relative to the steps over the eight lines around it, since cells near an edge
        // are smaller than at the centre. A seam would show as a larger relative step at the edge.
        let g = Global::generate(7);
        let len = 128i64;
        for level in [3u8, 6, 12, 18] {
            let n = cube::cells_per_edge(level) as i64;
            let relative = |si: i64, f: u8, ai: (i64, i64), oi: (i64, i64), sj: i64| {
                let (mut at, mut around) = (0.0, 0.0);
                let pts: Vec<(i64, i64)> = (0..len)
                    .flat_map(|k| (-4..6).map(move |d| (si + ai.0 * k + oi.0 * d, sj + ai.1 * k + oi.1 * d)))
                    .collect();
                let (i0, i1) = (pts.iter().map(|p| p.0).min().unwrap(), pts.iter().map(|p| p.0).max().unwrap());
                let (j0, j1) = (pts.iter().map(|p| p.1).min().unwrap(), pts.iter().map(|p| p.1).max().unwrap());
                let win = window(&g, f, level, i0, j0, (i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
                for k in 0..len {
                    let e = |d: i64| win.at(si + ai.0 * k + oi.0 * d, sj + ai.1 * k + oi.1 * d).0;
                    for d in -4..5 {
                        let step = (e(d + 1) - e(d)).abs();
                        if d == 0 { at += step } else { around += step / 8.0 }
                    }
                }
                at / around
            };
            let (mut edge, mut centre) = (0.0, 0.0);
            for (f, si, sj, a, o) in edges(level, len) {
                edge += relative(si, f, a, o, sj);
                // The centre line parallel to this edge, stepping the same way.
                let (ci, cj) = if a.0 == 0 { (n / 2 - 1, sj) } else { (si, n / 2 - 1) };
                let (ci, cj) = if o.0 < 0 || o.1 < 0 { (ci + o.0.abs(), cj + o.1.abs()) } else { (ci, cj) };
                centre += relative(ci, f, a, o, cj);
            }
            let ratio = edge / centre;
            assert!((0.8..1.25).contains(&ratio), "level {level}: edge/centre relative step {ratio}");
        }
    }

    #[test]
    fn children_average_to_their_parent() {
        let g = Global::generate(3);
        let parent = window(&g, 2, 7, 9000, 9000, 8, 8);
        let child = window(&g, 2, 8, 18000, 18000, 16, 16);
        for j in 9000..9008 {
            for i in 9000..9008 {
                let m = (child.at(2 * i, 2 * j).0
                    + child.at(2 * i + 1, 2 * j).0
                    + child.at(2 * i, 2 * j + 1).0
                    + child.at(2 * i + 1, 2 * j + 1).0)
                    * 0.25;
                let steps = within_a_pixel(&parent, i, j, m);
                assert!(steps <= 1.0, "{m} vs {} ({steps} pixels)", parent.at(i, j).0);
            }
        }
    }
}

/// M1 done-when: "Any layer at any level, averaged up one level, equals its parent (elevation
/// exactly; other layers within a stated tolerance)." This is the promise as a test.
#[cfg(test)]
mod layer_tests {
    use super::*;

    /// How far the 2x2 children of each parent cell are from it, over windows at every level
    /// centred on places where layers change: coasts, plate boundaries, biome edges and the
    /// cube's face edges and corners.
    #[derive(Default, Debug)]
    pub struct Agreement {
        pub cells: usize,
        /// Worst relative error of the block mean for the exactly kept fields.
        pub exact_rel: f64,
        pub elev_pixels: f64,
        /// Cells whose children's mean is more than a pixel off.
        pub over: usize,
        /// Temperature: worst and mean absolute error of the block mean (°C).
        pub temp_max: f64,
        pub temp_sum: f64,
        /// Cells whose four children are not all of one class, and of those, how many have
        /// the parent's class as (one of) the most common.
        pub plate_mixed: usize,
        pub plate_ok: usize,
        pub biome_mixed: usize,
        pub biome_ok: usize,
    }

    fn plurality_ok<T: PartialEq + Copy>(parent: T, kids: [T; 4]) -> (bool, bool) {
        let mixed = kids.iter().any(|&k| k != kids[0]);
        let count = |c: T| kids.iter().filter(|&&k| k == c).count();
        let top = kids.iter().map(|&k| count(k)).max().unwrap();
        (mixed, count(parent) == top)
    }

    pub fn places(g: &Global) -> Vec<(u8, f64, f64)> {
        // Level-0 cells where a neighbour differs in plate, land/sea or biome, a few of each.
        let mut v = Vec::new();
        let mut take = |pred: &dyn Fn(usize, usize) -> bool, n: usize| {
            let mut got = 0;
            let mut c = 977usize;
            for _ in 0..g.n {
                c = (c + 7919) % g.n;
                if g.nbr[c].iter().any(|&k| pred(c, k as usize)) {
                    let cell = cube::cell_at(0, c);
                    let m = cube::BASE as f64;
                    v.push((cell.face, (cell.i as f64 + 0.5) / m, (cell.j as f64 + 0.5) / m));
                    got += 1;
                    if got == n {
                        break;
                    }
                }
            }
        };
        take(&|a, b| g.plate[a] != g.plate[b], 4);
        take(&|a, b| (g.elevation[a] < 0.0) != (g.elevation[b] < 0.0), 4);
        take(&|a, b| g.biome[a] != g.biome[b] && g.elevation[a] >= 0.0 && g.elevation[b] >= 0.0, 4);
        // Face corners and an edge midpoint, as fractions of the face.
        for f in 0..6u8 {
            v.push((f, 0.0, 0.0));
            v.push((f, 1.0, 0.5));
        }
        v
    }

    pub fn measure(g: &Global, level: u8, places: &[(u8, f64, f64)], side: usize) -> Agreement {
        let mut a = Agreement::default();
        let n = cube::cells_per_edge(level - 1) as f64;
        for &(face, fu, fv) in places {
            let (pi0, pj0) = ((fu * n) as i64 - side as i64 / 2, (fv * n) as i64 - side as i64 / 2);
            let parent = window(g, face, level - 1, pi0, pj0, side, side);
            let child = window(g, face, level, 2 * pi0, 2 * pj0, 2 * side, 2 * side);
            let np = cube::cells_per_edge(level - 1) as i64;
            for j in pj0..pj0 + side as i64 {
                for i in pi0..pi0 + side as i64 {
                    // Past a face corner (outside the face on both axes) the lattice names no
                    // cell; windows there read a stand-in, which is not a cell's children.
                    if !(0..np).contains(&i) && !(0..np).contains(&j) {
                        continue;
                    }
                    let p = parent.layers(i, j);
                    let pk = parent.index(i, j);
                    let ks = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| child.index(2 * i + di, 2 * j + dj));
                    let kl = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| child.layers(2 * i + di, 2 * j + dj));
                    let em = ks.iter().map(|&k| child.elev[k]).sum::<f64>() * 0.25;
                    let px = within_a_pixel(&parent, i, j, em);
                    a.elev_pixels = a.elev_pixels.max(px);
                    if px > 1.0 {
                        a.over += 1;
                    }
                    for (pf, cf) in
                        [(&parent.uplift, &child.uplift), (&parent.tsl, &child.tsl), (&parent.rain, &child.rain)]
                    {
                        let m = ks.iter().map(|&k| cf[k]).sum::<f64>() * 0.25;
                        a.exact_rel = a.exact_rel.max((m - pf[pk]).abs() / pf[pk].abs().max(1.0));
                    }
                    let tm = kl.iter().map(|l| l.temperature).sum::<f64>() * 0.25;
                    let te = (tm - p.temperature).abs();
                    a.temp_max = a.temp_max.max(te);
                    a.temp_sum += te;
                    let (mx, ok) = plurality_ok(p.plate, kl.map(|l| l.plate));
                    a.plate_mixed += mx as usize;
                    a.plate_ok += (mx && ok) as usize;
                    let (mx, ok) = plurality_ok(p.biome, kl.map(|l| l.biome));
                    let _ = ok;
                    let present = kl.iter().any(|l| l.biome == p.biome);
                    a.biome_mixed += mx as usize;
                    a.biome_ok += (mx && present) as usize;
                    a.cells += 1;
                }
            }
        }
        a
    }

    /// The stated tolerances. Elevation, uplift, sea-level temperature and rainfall are refined so
    /// each block keeps its parent's mean: they agree to rounding. Surface temperature is derived
    /// with the lapse rate over land only, so where a block straddles a coast its mean departs a
    /// little. Plates and biomes are classes: averaging up means the parent's class is the most
    /// common among its four children wherever they differ.
    use super::{ELEV_OVER_SHARE, ELEV_PIXELS};
    const EXACT_REL: f64 = 1e-12;
    const TEMP_MAX_C: f64 = 2.0;
    /// One colour step of the temperature layer (65 °C over 256 levels), about 0.25 °C.
    const TEMP_MEAN_C: f64 = 0.25;
    const PLATE_SHARE: f64 = 0.98;
    /// Biomes: where a block's children differ, the parent's biome is one of them (a boundary stays
    /// within a cell of where the parent put it). Per level where 50 blocks are mixed, and pooled.
    const BIOME_SHARE: f64 = 0.9;
    const BIOME_POOLED: f64 = 0.95;

    #[test]
    fn every_layer_at_every_level_averages_to_its_parent() {
        let g = Global::generate(2);
        let pl = places(&g);
        let (mut pm, mut po, mut bm, mut bo, mut eo, mut ec) = (0, 0, 0, 0, 0, 0);
        for level in 1..=MAX_LEVEL {
            let a = measure(&g, level, &pl, 12);
            assert!(a.elev_pixels <= ELEV_PIXELS, "level {level}: elevation off by {} pixels", a.elev_pixels);
            (eo, ec) = (eo + a.over, ec + a.cells);

            assert!(a.exact_rel <= EXACT_REL, "level {level}: kept fields off by {:e}", a.exact_rel);
            assert!(a.temp_max <= TEMP_MAX_C, "level {level}: temperature off by {} °C", a.temp_max);
            assert!(a.temp_sum / a.cells as f64 <= TEMP_MEAN_C, "level {level}: mean temperature error");
            let share = a.biome_ok as f64 / a.biome_mixed.max(1) as f64;
            assert!(a.biome_mixed < 50 || share >= BIOME_SHARE, "level {level}: biome plurality {share}");
            (pm, po) = (pm + a.plate_mixed, po + a.plate_ok);
            (bm, bo) = (bm + a.biome_mixed, bo + a.biome_ok);
        }
        assert!(eo as f64 / ec as f64 <= ELEV_OVER_SHARE, "elevation: {eo} of {ec} cells over a pixel");
        assert!(bo as f64 / bm as f64 >= BIOME_POOLED, "biome plurality {bo}/{bm}");
        assert!(pm > 100, "the places cross plate boundaries ({pm} mixed blocks)");
        assert!(po as f64 / pm as f64 >= PLATE_SHARE, "plate plurality {po}/{pm}");
    }

    #[test]
    #[ignore]
    fn layer_agreement_report() {
        for seed in [1u64, 2] {
            let g = Global::generate(seed);
            let pl = places(&g);
            for level in 1..=MAX_LEVEL {
                let a = measure(&g, level, &pl, 24);
                println!(
                    "seed {seed} level {level:2}: exact {:.1e}  temp max {:.3} mean {:.4}  plate {}/{}  biome {}/{}",
                    a.exact_rel,
                    a.temp_max,
                    a.temp_sum / a.cells as f64,
                    a.plate_ok,
                    a.plate_mixed,
                    a.biome_ok,
                    a.biome_mixed
                );
            }
        }
    }
}

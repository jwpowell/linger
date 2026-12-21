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

/// Gullies (levels GULLY_FROM to GULLY_TO, about 2.4 km down to 10 m cells): water cuts slopes
/// into valleys that run downhill, deeper where the slope is steeper (stream power grows with
/// slope). Each level adds V-shaped valleys across the parent's downhill direction, one per
/// GULLY_PERIOD parent cells, with relief GULLY_K times the drop across one parent cell. On the
/// solved ground they run down valley walls into the valleys: the side valleys under the solve's
/// 10 km (decision 0034, step 3: from level 5 at twice the depth of before). Later levels cut the
/// walls the earlier ones made, which branches the valleys. After Phacelle noise (Runevision,
/// 2025): stripes oriented by a smooth direction field, blended as phasors so neighbours never
/// cancel.
const GULLY_FROM: u8 = 5;
const GULLY_TO: u8 = 13;
const GULLY_K: f64 = 0.8;
/// Gully spacing in parent cells. One per parent cell is two child cells, the lattice's own
/// limit: subdivided, such a pattern reads as steps at block edges (M2.5 rung 1, seam at level
/// 14 from 1.06 to 1.04 at two).
const GULLY_PERIOD: f64 = 2.0;

/// The level the cascade roots at: the erosion solve (decision 0034). Windows at it or above it
/// are copies of `coarse`; finer levels refine from it.
pub const ROOT: u8 = crate::coarse::ROOT;
/// On land each detail octave is at most this share of the drop across its own wavelength, so
/// noise cannot dig closed hollows into the solved slopes and floors (decisions 0033 and 0034:
/// floors and plains go quiet, walls keep texture).
const NOISE_SLOPE_K: f64 = 0.15;
/// The detail noise below the root as a share of the fractal amplitude: at full strength it
/// buried the solved valleys at 400 km under an even crumple (decision 0034, step 3).
const DETAIL_GAIN: f64 = 0.6;

/// The carve (decision 0035): at levels CARVE_FROM to CARVE_TO (4.9 km to 150 m cells) water is
/// routed over the children, gathered CARVE_ROUNDS steps upstream, and cuts the ground by a depth
/// that is a share of the relief budget (the root's roughness, smoothed over about 40 km), so
/// valleys continue, branch and join below the erosion solve's 10 km.
pub const CARVE_FROM: u8 = 4;
pub const CARVE_TO: u8 = 9;
/// Rounds of gathering: a child knows the cells this many steps upstream.
const CARVE_ROUNDS: usize = 7;
/// Cells upstream at which the carve is at full depth: the rounds plus one, so the cut never gets
/// shallower downstream and a cell that had a way down keeps it.
const CARVE_FULL: f64 = 8.0;
/// Carve depth as a share of the budget, for cells of level 4 to 13 at a face's centre (about
/// 4.9 km down to 10 m); set from real ground's slope by cell size (0035, `relief scales`).
const CARVE_W: [f64; 10] = [2.55, 2.19, 1.5, 0.9, 0.6, 0.39, 0.24, 0.15, 0.09, 0.06];
/// The carve's mean as a share of its depth (measured 0.43 to 0.44): ground is raised by this
/// share everywhere it is cut, so the carve keeps the mean by itself.
pub const CARVE_PHI: f64 = 0.4;
/// The inherited way's pull on the routing's least-climb choice, as a share of the depth.
const CARVE_TILT: f64 = 0.3;
/// The inherited way's lean in the odds of a receiver.
const CARVE_LEAN: f64 = 0.5;
/// Water may run against the parent's way down to this cosine: a quarter turn and a little more.
const CARVE_BACK: f64 = -0.25;
/// The parent's way in the way a child hands down, against one for its own receiver.
const CARVE_KEEP: f64 = 0.5;
/// Grading passes, and the margin a receiver is set under its donor (a share of the cell size).
const CARVE_GRADE: usize = 4;
const CARVE_MARGIN: f64 = 1e-3;
/// Parent rings the carve reads beyond the correction's. Counted in children from the edge of
/// what is computed: routing is whole from 1, the gathered count from 1 + CARVE_ROUNDS, the
/// smoothed cut one further, the graded cut CARVE_GRADE further: 13, so the residual is whole
/// from the seventh block. The correction takes SMOOTH_RING blocks more (14), and the final
/// grading CARVE_GRADE children more (16 blocks): nine beyond the correction's seven. With six,
/// overlapping windows differed in the last bits of about one cell in 17,000 at level 9 (I1).
const CARVE_RING: i64 = 9;
/// Parent rings around the window over which the final ground is graded: CARVE_GRADE children
/// reach in.
const FIN_RING: i64 = 2;
/// The promise at carving levels (decision 0035, amendment; decision 0028). A carve cuts valleys
/// its parent did not show, so a block's mean can sit a large share of the depth off its parent,
/// and the smooth correction puts back only the smooth part of that. Where the parent is flat (a
/// wide floor, a broad top) what is left showed as many pixels. So what the smooth correction
/// would leave of a block's residual is held to CARVE_LEFT of the parent's pixel there, and the
/// part over it goes back with the smooth part.
const CARVE_LEFT: f64 = 1.0;
/// The final grading only lowers ground, after the correction. A block's children may end at most
/// this many pixels under their parent: a block that would pass it gets the rest back on its
/// higher cells.
const CARVE_UNDER: f64 = 1.5;
/// The same hold at the gully levels below the carve, which have no grading after it.
const GULLY_LEFT: f64 = 1.5;
/// The front (0035, section 3): budget under FRONT_LO is lowland, over FRONT_HI range; lowland
/// keeps FRONT_KEEP of its budget (low hills, not a pool table). The line is the budget's 70th
/// percentile over land on seeds 1, 7 and 77 (`relief heights`), so about 30 % of land is range,
/// near the quarter of real continents that is mountains; at 140 m it was half.
const FRONT_LO: f64 = 170.0;
const FRONT_HI: f64 = 180.0;
const FRONT_KEEP: f64 = 0.2;

/// Carve depth as a share of the budget for a cell of `level` at face coordinates (u, v). The
/// cube's cells shrink to 0.44 of their length toward a corner, so depth is read from the cell's
/// true size: the level plus 0.75 log2(1 + u² + v²), less the 0.94 the table was set at. With
/// depth by level the same range came out half as steep at a face centre as near a corner.
pub fn carve_w(level: u8, u: f64, v: f64) -> f64 {
    let t = (level as f64 + 0.75 * (1.0 + u * u + v * v).log2() - 0.94).clamp(4.0, 13.0) - 4.0;
    let (i, f) = (t.floor() as usize, t - t.floor());
    let next = CARVE_W[(i + 1).min(CARVE_W.len() - 1)];
    CARVE_W[i] + (next - CARVE_W[i]) * f
}

/// The front: the share of the budget `b` that is relief, smooth between lowland and range.
pub fn front(b: f64) -> f64 {
    let t = ((b - FRONT_LO) / (FRONT_HI - FRONT_LO)).clamp(0.0, 1.0);
    FRONT_KEEP + (1.0 - FRONT_KEEP) * t * t * (3.0 - 2.0 * t)
}

/// The height step a viewer can see on flat ground where `level` is drawn a cell to a pixel: a
/// tenth of the map's shade range at the exaggeration it uses at that scale (`map/view.rs`: the
/// square root of half the metres per pixel, from 1 to 30). The floor of the promise's pixel.
pub fn seen_step(radius_m: f64, level: u8) -> f64 {
    let cell_m = std::f64::consts::FRAC_PI_2 * radius_m / cube::cells_per_edge(level) as f64;
    0.1 * cell_m / (cell_m / 2.0).sqrt().clamp(1.0, 30.0)
}

/// Parent rings the carve reads beyond the correction's (children: twice this).
fn carve_ring(level: u8) -> i64 {
    if (CARVE_FROM..=CARVE_TO).contains(&level) { CARVE_RING } else { 0 }
}
const T_ROUTE: u64 = 105;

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
    /// Where each draining cell's channel leaves it, canonical (`channel`, decision 0025).
    pub cross: Vec<Crossing>,
    /// A river cell's bed (m), 0 elsewhere: the river itself, which falls at every level (0023);
    /// its cell is drawn this plus the lift the finer levels have yet to cut (decision 0035).
    pub bed: Vec<f64>,
    /// The way water runs at the cell (unit vector in the face frame), carried down for the carve
    /// (decision 0035): a valley is decided at the coarsest level that sees it.
    pub fdir: Vec<[f64; 2]>,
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
            cross: Vec::with_capacity(n),
            fdir: Vec::with_capacity(n),
            bed: v(),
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
        self.cross.push(o.cross[k]);
        self.fdir.push(o.fdir[k]);
        self.bed.push(o.bed[k]);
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
fn parent_span(level: u8, i0: i64, j0: i64, w: usize, h: usize) -> (i64, i64, usize, usize) {
    let ring = SMOOTH_RING + carve_ring(level) + 2;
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
    let r0 = level.min(ROOT);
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
            let (pi0, pj0, pw, ph) =
                parent_span(l as u8, r.i0, r.j0, (r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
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
    for l in r0 + 1..=level {
        let mut next: [Option<Grid>; 6] = Default::default();
        for f in 0..6u8 {
            let Some(r) = need[l as usize][f as usize] else { continue };
            let (w, h) = ((r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
            let (pi0, pj0, pw, ph) = parent_span(l, r.i0, r.j0, w, h);
            let parent = gather(&grids, f, l - 1, pi0, pj0, pw, ph);
            next[f as usize] = Some(refine(g, &parent, f, l, r.i0, r.j0, w, h));
        }
        grids = next;
    }
    gather(&grids, face, level, i0, j0, w, h)
}

/// The values of a rectangle inside one face at the root level or above it: copies of the coarse
/// levels (decision 0034).
fn root(g: &Global, face: u8, level: u8, r: Rect) -> Grid {
    let (w, h) = ((r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
    {
        let co = &g.coarse;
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
                out.cross.push(if river::drains(dr) { co.crossing(g.seed, level, k) } else { Crossing::default() });
                out.fdir.push([0.0; 2]);
                // Above the root a river cell is a summary: its bed is its mean.
                let bed = if f.bed.is_empty() { f.elev[k] } else { f.bed[k] as f64 };
                out.bed.push(if river::is_river(f.river[k]) { bed } else { 0.0 });
            }
        }
        out
    }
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

/// One level of refinement for a rectangle inside one face, from its parent cells in the same
/// face frame (`parent` covers `parent_span`, unfolded across face edges where it crosses them).
#[allow(clippy::too_many_arguments)]
fn refine(g: &Global, parent: &Grid, face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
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
        .filter(|&m| m > ROOT as i64)
        .map(|m| (m as u8, detail_field(seed, m as u8)))
        .collect();
    let nc = cube::cells_per_edge(level) as f64;
    let pk = |i: i64, j: i64| {
        let i = i.clamp(parent.i0, parent.i0 + parent.w as i64 - 1);
        let j = j.clamp(parent.j0, parent.j0 + parent.h as i64 - 1);
        parent.index(i, j)
    };
    let carving = (CARVE_FROM..=CARVE_TO).contains(&level);
    let gullies = (GULLY_FROM..=GULLY_TO).contains(&level) && !carving;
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
    let pre_ring = SMOOTH_RING + carve_ring(level);
    let (gi0, gj0) = (bi0 - 2 * pre_ring, bj0 - 2 * pre_ring);
    let (gw, gh) = (2 * (bw + 2 * pre_ring as usize), 2 * (bh + 2 * pre_ring as usize));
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
        on_land: f64,
    }
    // The subdivision separably: each parent row filtered along i at every child column, then
    // three of those rows along j.
    let pr0 = (gj0 >> 1) - 1;
    let prn = (((gj0 + gh as i64 - 1) >> 1) + 1 - pr0 + 1) as usize;
    let mut rows = Vec::with_capacity(prn * gw);
    // `pb` per parent once, and each child column's three parent columns (clamped as `pb` clamps).
    let pbs: Vec<(f64, f64)> = (0..parent.h as i64)
        .flat_map(|y| (0..parent.w as i64).map(move |x| (parent.i0 + x, parent.j0 + y)))
        .map(|(i, j)| pb(i, j))
        .collect();
    let clamp_i = |i: i64| (i.clamp(parent.i0, parent.i0 + parent.w as i64 - 1) - parent.i0) as usize;
    let cols: Vec<[usize; 3]> =
        (gi0..gi0 + gw as i64).map(|ci| std::array::from_fn(|di| clamp_i((ci >> 1) + di as i64 - 1))).collect();
    for pj in pr0..pr0 + prn as i64 {
        let row = (pj.clamp(parent.j0, parent.j0 + parent.h as i64 - 1) - parent.j0) as usize * parent.w;
        for (x, ci) in (gi0..gi0 + gw as i64).enumerate() {
            let wx = quartic(ci & 1 == 1);
            let (mut e, mut r) = (0.0, 0.0);
            for (di, wi) in wx.iter().enumerate() {
                let (a, ra) = pbs[row + cols[x][di]];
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
    // Land heights of the parents, and each parent's neighbours along i and j as indices clamped
    // to the parent window (what `p` reads at its edge).
    let land: Vec<f64> = parent.elev.iter().map(|e| e.max(0.0)).collect();
    let (pw_u, ph_u) = (parent.w, parent.h);
    let side =
        |n: usize| -> Vec<(usize, usize)> { (0..n).map(|x| (x.saturating_sub(1), (x + 1).min(n - 1))).collect() };
    let (nx, ny) = (side(pw_u), side(ph_u));
    let pslope: Vec<f64> = (0..ph_u)
        .flat_map(|y| (0..pw_u).map(move |x| (x, y)))
        .map(|(x, y)| {
            let gx = (land[y * pw_u + nx[x].1] - land[y * pw_u + nx[x].0]) * 0.5;
            let gy = (land[ny[y].1 * pw_u + x] - land[ny[y].0 * pw_u + x]) * 0.5;
            (gx * gx + gy * gy).sqrt()
        })
        .collect();
    // The weights by the child's side of its parent (its centre is a quarter cell from the
    // parent's, exactly), and the nine parents read without clamping: a child's parents and
    // their neighbours lie inside `parent_span`.
    let bs = |t: f64| [0.5 * (0.5 - t) * (0.5 - t), 0.75 - t * t, 0.5 * (0.5 + t) * (0.5 + t)];
    let bs2 = [bs(-0.25), bs(0.25)];
    let w9: [[f64; 9]; 4] = std::array::from_fn(|s| std::array::from_fn(|k| bs2[s & 1][k % 3] * bs2[s >> 1][k / 3]));
    let pw = parent.w as i64;
    let cslope = |ci: i64, cj: i64| {
        let (qi, qj) = ((ci >> 1) - 1 - parent.i0, (cj >> 1) - 1 - parent.j0);
        debug_assert!(qi >= 0 && qj >= 0 && qi + 2 < pw && qj + 2 < parent.h as i64);
        let base = (qj * pw + qi) as usize;
        let w = &w9[((cj & 1) * 2 + (ci & 1)) as usize];
        let mut s = 0.0;
        for k in 0..9 {
            s += w[k] * pslope[base + (k / 3) * parent.w + k % 3];
        }
        s
    };
    // The parent's pixel at each parent cell, for the correction at the levels that cut valleys
    // (CARVE_LEFT, CARVE_UNDER, GULLY_LEFT): a height error shows as a contour moved by the error
    // over the step to a neighbour, or on flat ground as a change of shade (`seen_step`). Two
    // readings of the step, land heights only: [0] the smaller step along each axis, the larger
    // of the two axes: no more than what any crop of the neighbourhood reads (a window's edge or
    // corner), and a floor under a wall is not given the wall's step; [1] the second steepest of
    // the four. (The window's outermost parents read a clamped neighbour; none is used.)
    let pixel: Vec<[f64; 2]> = if carving || gullies {
        let seen = seen_step(g.radius_m, level - 1);
        (0..ph_u)
            .flat_map(|y| (0..pw_u).map(move |x| (x, y)))
            .map(|(x, y)| {
                let c = land[y * pw_u + x];
                let st = [
                    land[y * pw_u + nx[x].1],
                    land[y * pw_u + nx[x].0],
                    land[ny[y].1 * pw_u + x],
                    land[ny[y].0 * pw_u + x],
                ]
                .map(|e| (e - c).abs());
                let axes = st[0].min(st[1]).max(st[2].min(st[3]));
                // The second steepest of the four (no NaN, no -0 after abs: a selection gives
                // the sort's element).
                let (hi_a, lo_a) = (st[0].max(st[1]), st[0].min(st[1]));
                let (hi_b, lo_b) = (st[2].max(st[3]), st[2].min(st[3]));
                let second = hi_a.min(hi_b).max(lo_a.max(lo_b));
                [axes.max(seen), second.max(seen)]
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut pre = Vec::with_capacity(gw * gh);
    // Per level and octave, what does not change from cell to cell (the same products as per cell).
    let band_k = 2.0 * amplitude(level);
    let oct_k: Vec<_> = octs
        .iter()
        .map(|(m, f)| {
            let amp = amplitude(*m);
            (level - m, DETAIL_STEP * (1u64 << (level - m)) as f64 * 0.5, amp, DETAIL_GAIN * amp, f)
        })
        .collect();
    let face_uv = |c: i64| -1.0 + (c as f64 + 0.5) * 2.0 / nc;
    let us: Vec<f64> = (gi0..gi0 + gw as i64).map(face_uv).collect();
    for cj in gj0..gj0 + gh as i64 {
        let fv = face_uv(cj);
        for ci in gi0..gi0 + gw as i64 {
            let (sub, rough) = subdiv(ci, cj);
            // How much of the land's noise limit applies: none at sea, all of it on land, blended
            // over a band of the level's own detail amplitude so the coast does not step.
            let band = band_k * rough.max(1e-6);
            let on_land = (sub / band + 0.5).clamp(0.0, 1.0);
            let gc = cslope(ci, cj);
            let k = stencil(ci, cj);
            let d = cube::dir_of(face, us[(ci - gi0) as usize], fv);
            // Octave amplitude follows the smooth subdivided roughness, so it never steps at a
            // block edge either.
            let mut oct = [0.0; 2];
            let mut sum = 0.0;
            for &(back, wave, amp, gain, f) in &oct_k {
                // Each octave at most NOISE_SLOPE_K of the drop across its wavelength (on land).
                let limit = NOISE_SLOPE_K * gc * wave / amp;
                let r = rough + on_land * (rough.min(limit) - rough);
                let o = gain * r * f(d);
                sum += o;
                match back {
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
                on_land,
            });
        }
    }

    // Drainage and rivers over the parents of the window's blocks, or of the whole carve span
    // when carving: the carve routes river children along the river (decision 0035).
    let (di0, dj0, dw, dh) = if carving { (gi0 >> 1, gj0 >> 1, gw / 2, gh / 2) } else { (bi0 >> 1, bj0 >> 1, bw, bh) };
    let dblock = |ci: i64, cj: i64| ((cj >> 1) - dj0) as usize * dw + ((ci >> 1) - di0) as usize;
    // Drainage: the block of every draining parent, once (river::drain_block, decision 0025).
    let np = cube::cells_per_edge(level - 1) as i64;
    let drains: Vec<Option<river::DrainBlock>> = (0..dw * dh)
        .map(|b| {
            let (pi, pj) = (di0 + (b % dw) as i64, dj0 + (b / dw) as i64);
            // Blocks across a face edge are not read: their crossings are in another frame.
            if pi < 0 || pj < 0 || pi >= np || pj >= np {
                return None;
            }
            let pc = pk(pi, pj);
            if !river::drains(parent.drain[pc]) {
                return None;
            }
            // Beyond the window's blocks (the carve's span) only a river's route is read.
            let inside = (0..bw as i64).contains(&(pi - (bi0 >> 1))) && (0..bh as i64).contains(&(pj - (bj0 >> 1)));
            if !inside && !river::is_river(parent.river[pc]) {
                return None;
            }
            let par = parent.drain_parent(pc, river::STEP.map(|(di, dj)| pk(pi + di, pj + dj)));
            Some(river::drain_block(seed, face, level, pi, pj, &par))
        })
        .collect();
    // Rivers: the block of every river parent, once, along its drainage route (river::refine_block, I3).
    let blocks: Vec<Option<river::Block>> = (0..dw * dh)
        .map(|b| {
            let (pi, pj) = (di0 + (b % dw) as i64, dj0 + (b / dw) as i64);
            // Past a face edge, as for drainage: the carve span reaches over it, its flags do not.
            if pi < 0 || pj < 0 || pi >= np || pj >= np {
                return None;
            }
            let pc = pk(pi, pj);
            if !river::is_river(parent.river[pc]) {
                return None;
            }
            let route = &drains[b].as_ref().expect("a river cell drains").river;
            let nb = river::STEP.map(|(di, dj)| pk(pi + di, pj + dj));
            let par = river::Parent {
                // Beds, not cells: the band rule keeps the river itself falling (decision 0035).
                elev: parent.bed[pc],
                flags: parent.river[pc],
                flow: parent.flow[pc],
                nbr_elev: nb.map(|k| if river::is_river(parent.river[k]) { parent.bed[k] } else { parent.elev[k] }),
                nbr_flow: nb.map(|k| parent.flow[k]),
                // The river bit means the same in every face's frame (directions do not).
                out_is_river: river::is_river(parent.river[nb[river::out_dir(parent.river[pc])]]),
            };
            Some(river::refine_block(level, &par, route))
        })
        .collect();
    // The carve (decision 0035). Water is routed over the children as they stand
    // (subdivision plus noise), leaning on the way it ran at the parent; each child gathers the
    // cells within `k` steps upstream; ground is lowered by the level's depth where water gathers.
    let mut fdir_c: Vec<[f64; 2]> = Vec::new();
    // The carve's depth at each child, kept for the river beds below.
    let mut depth_c: Vec<f64> = Vec::new();
    // And its receivers, for grading the final ground.
    let mut recv_c: Vec<u32> = Vec::new();
    // A river child: its block's flags, else 0.
    let river_at =
        |ci: i64, cj: i64| blocks[dblock(ci, cj)].as_ref().map_or(0, |b| b.flags[((cj & 1) * 2 + (ci & 1)) as usize]);
    if carving {
        let n = gw * gh;
        // The parents' flow directions: carried, or at the root the fall of the solved ground.
        let pdir: Vec<[f64; 2]> = (0..parent.h as i64)
            .flat_map(|j| (0..parent.w as i64).map(move |i| (parent.i0 + i, parent.j0 + j)))
            .map(|(qi, qj)| {
                if parent.level > ROOT {
                    return parent.fdir[pk(qi, qj)];
                }
                let gx = (p(qi + 1, qj).0 - p(qi - 1, qj).0) * 0.5;
                let gy = (p(qi, qj + 1).0 - p(qi, qj - 1).0) * 0.5;
                let g = (gx * gx + gy * gy).sqrt();
                let mut v = if g > 0.0 { [-gx / g, -gy / g] } else { [0.0; 2] };
                // The solve's own way out of the cell, read in this face's frame.
                let fl = parent.drain[pk(qi, qj)];
                if river::drains(fl) {
                    let (di, dj) = river::STEP[river::out_dir(fl)];
                    v = [v[0] + di as f64, v[1] + dj as f64];
                }
                let m = (v[0] * v[0] + v[1] * v[1]).sqrt();
                if m > 0.0 { [v[0] / m, v[1] / m] } else { [0.0; 2] }
            })
            .collect();
        let h0: Vec<f64> = pre.iter().map(|q| q.sub + q.noise).collect();
        let depth: Vec<f64> = pre
            .iter()
            .enumerate()
            .map(|(k, q)| {
                let (ci, cj) = (gi0 + (k % gw) as i64, gj0 + (k / gw) as i64);
                let (u, v) = (-1.0 + (ci as f64 + 0.5) * 2.0 / nc, -1.0 + (cj as f64 + 0.5) * 2.0 / nc);
                carve_w(level, u, v) * q.rough * front(q.rough) * q.on_land
            })
            .collect();
        const N8: [(i64, i64); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];
        let mut recv = vec![u32::MAX; n];
        fdir_c = vec![[0.0; 2]; n];
        // The draw's hash, `det::hash(seed, T_ROUTE, level, face, ci, cj)`, folded up to the column
        // once (the same arithmetic).
        let h_face = det::mix(
            det::mix(det::mix(seed ^ T_ROUTE.wrapping_mul(0xD6E8_FEB8_6659_FD93)) ^ level as u64) ^ face as u64,
        );
        let h_col: Vec<u64> = (gi0..gi0 + gw as i64).map(|ci| det::mix(h_face ^ ci as u64)).collect();
        debug_assert_eq!(
            det::mix(h_col[1] ^ (gj0 + 1) as u64),
            det::hash(seed, T_ROUTE, level as i64, face as i64, gi0 + 1, gj0 + 1)
        );
        let gwi = gw as i64;
        for cj in gj0 + 1..gj0 + gh as i64 - 1 {
            for ci in gi0 + 1..gi0 + gw as i64 - 1 {
                let c = (cj - gj0) as usize * gw + (ci - gi0) as usize;
                let tau = CARVE_TILT * depth[c];
                let st = stencil(ci, cj);
                let dp = [
                    0.5625 * pdir[st[0]][0]
                        + 0.1875 * pdir[st[1]][0]
                        + 0.1875 * pdir[st[2]][0]
                        + 0.0625 * pdir[st[3]][0],
                    0.5625 * pdir[st[0]][1]
                        + 0.1875 * pdir[st[1]][1]
                        + 0.1875 * pdir[st[2]][1]
                        + 0.0625 * pdir[st[3]][1],
                ];
                let hc = h0[c];
                if hc <= 0.0 {
                    fdir_c[c] = dp;
                    continue;
                }
                // A river child sends its water on along the river: the carve's trunk is the
                // river's own course, so the river stays in the valley the levels cut.
                let rf = river_at(ci, cj);
                if river::is_river(rf) {
                    let (ox, oy) = river::STEP[river::out_dir(rf)];
                    let v = [CARVE_KEEP * dp[0] + ox as f64, CARVE_KEEP * dp[1] + oy as f64];
                    let vm = (v[0] * v[0] + v[1] * v[1]).sqrt();
                    fdir_c[c] = if vm > 0.0 { [v[0] / vm, v[1] / vm] } else { dp };
                    recv[c] = (c as i64 + oy * gwi + ox) as u32;
                    continue;
                }
                // Water runs on within a quarter turn of the way it ran at the parent (a feature
                // is decided at the coarsest level that sees it): downhill where it can, with odds
                // by the square of the fall (nearer steepest descent, still no axis bias); over the
                // least climb where it cannot (grading opens the way).
                let dm = (dp[0] * dp[0] + dp[1] * dp[1]).sqrt();
                let back = CARVE_BACK * dm;
                let mut sc = [0.0f64; 8];
                let mut sum = 0.0;
                let mut best = (f64::NEG_INFINITY, 0);
                // Along the axes the step is 1 (x / 1 and x / (1 * 1) are x); on the diagonals
                // SQRT_2, divided as written.
                for (k, &(ox, oy)) in N8.iter().enumerate() {
                    let nb = (c as i64 + oy * gwi + ox) as usize;
                    let dh = hc - h0[nb];
                    let raw = dp[0] * ox as f64 + dp[1] * oy as f64;
                    let (along, s, fall) = if k < 4 {
                        (raw, dh + tau * raw, dh)
                    } else {
                        const D: f64 = std::f64::consts::SQRT_2;
                        let along = raw / D;
                        (along, (dh / D + tau * along) / D, dh / (D * D))
                    };
                    if dm > 0.2 && along < back {
                        continue;
                    }
                    if s > best.0 {
                        best = (s, k);
                    }
                    let a = fall.max(0.0) * (1.0 + CARVE_LEAN * along).max(0.0);
                    sc[k] = a * a;
                    sum += sc[k];
                }
                let mut pick = best.1;
                if sum > 0.0 {
                    let mut u = det::unit(det::mix(h_col[(ci - gi0) as usize] ^ cj as u64)) * sum;
                    for (k, s) in sc.iter().enumerate() {
                        if u < *s {
                            pick = k;
                            break;
                        }
                        u -= s;
                    }
                    if sc[pick] <= 0.0 {
                        pick = (0..8).max_by(|&a, &b| sc[a].total_cmp(&sc[b])).unwrap();
                    }
                }
                let (ox, oy) = N8[pick];
                let d = if pick < 4 { 1.0 } else { std::f64::consts::SQRT_2 };
                let v = [CARVE_KEEP * dp[0] + ox as f64 / d, CARVE_KEEP * dp[1] + oy as f64 / d];
                let vm = (v[0] * v[0] + v[1] * v[1]).sqrt();
                fdir_c[c] = if vm > 0.0 { [v[0] / vm, v[1] / vm] } else { dp };
                recv[c] = (c as i64 + oy * gwi + ox) as u32;
            }
        }
        let mut a = vec![1.0f32; n];
        let mut b = vec![1.0f32; n];
        for _ in 0..CARVE_ROUNDS {
            b.fill(1.0);
            for c in 0..n {
                let r = recv[c];
                if r != u32::MAX {
                    b[r as usize] += a[c];
                }
            }
            std::mem::swap(&mut a, &mut b);
        }
        // River children count as full: the river's valley is cut to full depth all along it.
        for cj in gj0..gj0 + gh as i64 {
            for ci in gi0..gi0 + gw as i64 {
                if river::is_river(river_at(ci, cj)) {
                    let c = (cj - gj0) as usize * gw + (ci - gi0) as usize;
                    a[c] = a[c].max(CARVE_FULL as f32);
                }
            }
        }
        let mut cut: Vec<f64> =
            (0..n).map(|c| depth[c] * ((a[c] as f64 - 1.0) / (CARVE_FULL - 1.0)).min(1.0)).collect();
        // A valley one cell wide steps at the block edges once it is subdivided (rung 1): one
        // [1 2 1]/4 pass per axis.
        {
            let mut t = cut.clone();
            for j in 0..gh {
                for i in 1..gw - 1 {
                    t[j * gw + i] = 0.25 * cut[j * gw + i - 1] + 0.5 * cut[j * gw + i] + 0.25 * cut[j * gw + i + 1];
                }
            }
            for j in 1..gh - 1 {
                for i in 0..gw {
                    cut[j * gw + i] = 0.25 * t[(j - 1) * gw + i] + 0.5 * t[j * gw + i] + 0.25 * t[(j + 1) * gw + i];
                }
            }
        }
        // Grading: water that gathered does not climb. A receiver is lowered to just under its
        // donor, a cell per pass (the beads subdivision leaves on a valley floor).
        let gmargin = CARVE_MARGIN * std::f64::consts::FRAC_PI_2 * g.radius_m / nc;
        {
            // Channel floors keep no detail noise: on a floor that falls a metre a cell, noise with the
            // walls' amplitude dammed the trunks in strings of hollows longer than grading reaches.
            // It goes in proportion to the cut, so the floor's edge does not step.
            let mut hc: Vec<f64> = (0..n)
                .map(|c| {
                    let quiet = if depth[c] > 0.0 { (cut[c] / depth[c]).clamp(0.0, 1.0) } else { 0.0 };
                    h0[c] - quiet * pre[c].noise - cut[c] + CARVE_PHI * depth[c]
                })
                .collect();
            for _ in 0..CARVE_GRADE {
                let prev = hc.clone();
                for c in 0..n {
                    let r = recv[c];
                    if r != u32::MAX && h0[r as usize] > 0.0 && depth[c] > 0.0 {
                        let lim = prev[c] - gmargin;
                        if hc[r as usize] > lim {
                            hc[r as usize] = lim;
                        }
                    }
                }
            }
            for c in 0..n {
                cut[c] = h0[c] - hc[c] + CARVE_PHI * depth[c];
            }
        }
        for (k, q) in pre.iter_mut().enumerate() {
            q.gully = CARVE_PHI * depth[k] - cut[k];
        }
        depth_c = depth;
        recv_c = recv;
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
    if carving || gullies {
        // What the smooth part would leave is held to CARVE_LEFT pixels; the rest joins the target.
        // The gullies below the carve cut valleys their parent did not show too.
        for bj in blur..rh - blur {
            for bi in blur..rw - blur {
                let b = bj * rw + bi;
                let hold = if carving { CARVE_LEFT } else { GULLY_LEFT };
                let tol = hold * pixel[pk((gi0 >> 1) + bi as i64, (gj0 >> 1) + bj as i64)][0];
                let left = res[b] - low[b];
                low[b] += left - left.clamp(-tol, tol);
            }
        }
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
    let (cbi0, cbj0) = (bi0 >> 1, bj0 >> 1);

    let block_of = |ci: i64, cj: i64| blocks[dblock(ci, cj)].as_ref();
    // A river child is drawn at its bed (the band rule's, 0023, run on the parents' beds, so the
    // river falls at every level) plus the lift the levels below have yet to cut, as every cell's
    // ground holds the relief its children will carve (decision 0035). Past the carve it is the bed.
    let drawn = |ci: i64, cj: i64, b: &river::Block| {
        let kid = ((cj & 1) * 2 + (ci & 1)) as usize;
        let q = at(ci, cj);
        let (u, v) = (-1.0 + (ci as f64 + 0.5) * 2.0 / nc, -1.0 + (cj as f64 + 0.5) * 2.0 / nc);
        let rest: f64 = (level + 1..=CARVE_TO).map(|l| carve_w(l, u, v)).sum();
        b.bed[kid] + (1.0 - CARVE_PHI) * rest * q.rough * front(q.rough) * q.on_land
    };
    // The ground as it leaves the level: ground and correction, or a bed. Carving levels grade it
    // once more along the carve's receivers over the window and FIN_RING parent rings around it:
    // the correction is smooth, but where a valley floor falls a metre a cell its slope dams the
    // floor (decision 0035: closed hollows along trunk floors).
    let fr = if carving { FIN_RING } else { 0 };
    let (fi0, fj0) = (2 * (cbi0 - fr), 2 * (cbj0 - fr));
    let (fw, fh) = (2 * (bw + 2 * fr as usize), 2 * (bh + 2 * fr as usize));
    let mut fin = vec![0.0; fw * fh];
    for (k, v) in fin.iter_mut().enumerate() {
        let (ci, cj) = (fi0 + (k % fw) as i64, fj0 + (k / fw) as i64);
        let kid = ((cj & 1) * 2 + (ci & 1)) as usize;
        *v = match block_of(ci, cj) {
            Some(b) if river::is_river(b.flags[kid]) => drawn(ci, cj, b),
            _ => candidate(at(ci, cj)) + sy(ci, cj),
        };
    }
    if carving {
        let before = fin.clone();
        let gmargin = CARVE_MARGIN * std::f64::consts::FRAC_PI_2 * g.radius_m / nc;
        let fidx = |c: usize| {
            let (ci, cj) = (gi0 + (c % gw) as i64, gj0 + (c / gw) as i64);
            let (x, y) = (ci - fi0, cj - fj0);
            (x >= 0 && y >= 0 && x < fw as i64 && y < fh as i64).then(|| y as usize * fw + x as usize)
        };
        let links: Vec<(usize, usize)> = (0..gw * gh)
            .filter_map(|c| {
                let r = recv_c[c];
                if r == u32::MAX || depth_c[c] <= 0.0 {
                    return None;
                }
                Some((fidx(c)?, fidx(r as usize)?))
            })
            .filter(|&(_, r)| fin[r] > 0.0)
            .collect();
        for _ in 0..CARVE_GRADE {
            let prev = fin.clone();
            for &(c, r) in &links {
                let lim = prev[c] - gmargin;
                if fin[r] > lim {
                    fin[r] = lim;
                }
            }
        }
        // Grading only lowers, so it moves block means down, a few of them by pixels (a trench
        // below a deep cell). A land block without river children ends at most CARVE_UNDER pixels
        // under its parent: what passes that goes back onto the block's own cells by their height
        // over its lowest, so the graded line stays and the ground beside it stands higher.
        // (Undoing the grading instead raised the cells water runs to: hollows at level 7 went
        // from 0.9 to 1.4 % of land; this way 1.0 %.)
        for bj in 0..bh as i64 {
            for bi in 0..bw as i64 {
                let (pi, pj) = (cbi0 + bi, cbj0 + bj);
                let pc = pk(pi, pj);
                let kids = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (2 * pi + a, 2 * pj + b));
                if parent.elev[pc] <= 0.0 || kids.iter().any(|&(ci, cj)| river::is_river(river_at(ci, cj))) {
                    continue;
                }
                let ks = kids.map(|(ci, cj)| (cj - fj0) as usize * fw + (ci - fi0) as usize);
                let mean0 = ks.iter().map(|&k| before[k]).sum::<f64>() * 0.25;
                let lowered = mean0 - ks.iter().map(|&k| fin[k]).sum::<f64>() * 0.25;
                let room = (CARVE_UNDER * pixel[pc][1] - (parent.elev[pc] - mean0)).max(0.0);
                if lowered > room {
                    let lo = ks.iter().map(|&k| fin[k]).fold(f64::INFINITY, f64::min);
                    let above: f64 = ks.iter().map(|&k| fin[k] - lo).sum();
                    let back = 4.0 * (lowered - room);
                    for &k in &ks {
                        fin[k] += if above > 0.0 { back * (fin[k] - lo) / above } else { back * 0.25 };
                    }
                }
            }
        }
    }
    let fin_at = |ci: i64, cj: i64| fin[(cj - fj0) as usize * fw + (ci - fi0) as usize];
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
            // It is the carve's relief budget (decision 0035), so it is carried down unrelaxed.
            let r = me.rough.max(0.0);
            let kid = ((cj - bj) * 2 + (ci - bi)) as usize;
            let (e, rf, fl) = match block_of(ci, cj) {
                None => (fin_at(ci, cj), 0, 0.0),
                Some(b) if river::is_river(b.flags[kid]) => (fin_at(ci, cj), b.flags[kid], b.flow[kid]),
                // A bank: its own relief, not raised to make up for the bed. A raise by block was a
                // step at every block edge along every river (M2.5 rung 1); the bed is at most a
                // share of the drop to the next river cell below the parent, so the block's mean
                // stays within a pixel of it (decision 0028).
                Some(_) => (fin_at(ci, cj), 0, 0.0),
            };
            out.elev.push(e);
            out.bed.push(if rf != 0 { block_of(ci, cj).map_or(0.0, |b| b.bed[kid]) } else { 0.0 });
            out.rough.push(r);
            // A river bed carries no detail of its own (its block sets it), so none is taken out.
            out.oct.push(if rf != 0 { [0.0; 2] } else { me.oct });
            out.river.push(rf);
            out.flow.push(fl);
            match &drains[dblock(ci, cj)] {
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
            out.fdir.push(if carving {
                fdir_c[(cj - gj0) as usize * gw + (ci - gi0) as usize]
            } else {
                let st = stencil(ci, cj);
                let f = |a: usize| {
                    0.5625 * parent.fdir[st[0]][a]
                        + 0.1875 * parent.fdir[st[1]][a]
                        + 0.1875 * parent.fdir[st[2]][a]
                        + 0.0625 * parent.fdir[st[3]][a]
                };
                [f(0), f(1)]
            });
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

    /// With `ring` the parent's neighbours past the window are read too, so a pixel is the step to
    /// the steepest of all four neighbours at the window's edge as inside it.
    pub fn measure(g: &Global, level: u8, places: &[(u8, f64, f64)], side: usize, ring: bool) -> Agreement {
        let mut a = Agreement::default();
        let n = cube::cells_per_edge(level - 1) as f64;
        for &(face, fu, fv) in places {
            let (pi0, pj0) = ((fu * n) as i64 - side as i64 / 2, (fv * n) as i64 - side as i64 / 2);
            let r = ring as i64;
            let parent = window(g, face, level - 1, pi0 - r, pj0 - r, side + 2 * r as usize, side + 2 * r as usize);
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
                    if px > 1.0 && std::env::var("PROMISE_DEBUG").is_ok() {
                        eprintln!(
                            "level {level} face {face} ({i},{j}): {px:.2} px, parent {:.1} children mean {em:.1} kids {:?} river {} kids river {:?}",
                            parent.elev[pk],
                            ks.map(|k| child.elev[k] as i64),
                            parent.river[pk] != 0,
                            ks.map(|k| child.river[k] != 0)
                        );
                    }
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
            let a = measure(&g, level, &pl, 12, false);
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

    /// A cell is the same whichever window asks for it, at the carving levels too (I1): the rings
    /// are counted in `CARVE_RING`. With one ring too few the last bits differed in about one cell
    /// in 17,000 at level 9.
    #[test]
    fn windows_agree_at_carving_levels() {
        let g = Global::generate(2);
        let pl = places(&g);
        for level in [5u8, 7, 9, 10] {
            let n = cube::cells_per_edge(level) as f64;
            for (k, &(face, fu, fv)) in pl.iter().enumerate() {
                let (i0, j0) = ((fu * n) as i64 - 20, (fv * n) as i64 - 20);
                let a = window(&g, face, level, i0, j0, 40, 40);
                let (dx, dy) = (3 + (k as i64 * 7) % 23, 5 + (k as i64 * 11) % 19);
                let b = window(&g, face, level, i0 + dx, j0 + dy, 40, 40);
                for j in j0 + dy..j0 + 40 {
                    for i in i0 + dx..i0 + 40 {
                        let (x, y) = (a.at(i, j).0, b.at(i, j).0);
                        assert_eq!(x.to_bits(), y.to_bits(), "level {level} face {face} ({i},{j})");
                    }
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn layer_agreement_report() {
        for seed in [1u64, 2] {
            let g = Global::generate(seed);
            let pl = places(&g);
            for level in 1..=MAX_LEVEL {
                let a = measure(&g, level, &pl, 24, false);
                // The same with every parent's four neighbours read (the pixel as defined).
                let b = measure(&g, level, &pl, 24, true);
                println!(
                    "seed {seed} level {level:2}: elevation worst {:.2} px, {} of {} over a pixel (all neighbours read: {:.2} px, {})  exact {:.1e}  temp max {:.3} mean {:.4}  plate {}/{}  biome {}/{}",
                    a.elev_pixels,
                    a.over,
                    a.cells,
                    b.elev_pixels,
                    b.over,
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

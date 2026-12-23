//! The foot of a range: what its canyons drop where rock meets a basin's floor (alluvial fans),
//! and the washes that cross it.
//!
//! The solve has one river down every valley and nothing that spreads, so a canyon comes out of
//! its range through a notch a cell wide and the floor beyond is a plane that falls toward its
//! washes in a gentle V. Three things are laid on the solved ground here. The bake lays what its
//! cells can hold, so orbit sees the large cones, and every level of a region lays them again on
//! its own solve with the smaller ones added (a cone's size goes by where it is on the planet, so
//! a level's cone is about the one the level above has there):
//!
//! - **Cones.** A canyon leaves its range carrying more than it can carry on the flat and drops
//!   it as a cone with its top at the mouth, sized by the range ground that feeds it (Bull
//!   1977). Every chute of a front builds one, down to a few hectares on the finest levels, so
//!   the foot of a front is a skirt of small steep cones under the large ones.
//! - **Fill up the canyon.** A cone's top stands tens of metres over the rock of its canyon's
//!   mouth, and that fill does not stop at the front: behind the top it runs up the canyon as a
//!   floor, rising less steeply than the rock, until the rock comes up through it. So a
//!   canyon opens through the front on a floor as wide as its fill is deep, and the cone begins
//!   on that floor. (Stopped at the mouth, a cone was a mound against the front with the canyon
//!   plugged behind it.)
//! - **Washes.** Water is routed again over the ground with its cones, and wherever enough of it
//!   runs on alluvium a wash is cut, as deep and as wide as its catchment makes it, deepest at
//!   the head of a cone (the fan-head trench). They run down the cones, along the canyon floors
//!   and on across the basin to its trunk wash.
//!
//! Neither is part of the solve: the next level starts without them and lays its own.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::det;
use crate::erode::{self, Lattice, Level, Work};

/// How far a cone fed by 1 km² reaches (m), and the power of the feeding ground it grows with:
/// the first from 1 km² up (Bull 1977), the second below it, where a cone shrinks faster (at
/// Bull's power the cones of a front's chutes reached 400 m and lay 50 m deep on its foot, one
/// smooth ramp from end to end). It reaches no farther than where its wash meets one TRUNK times
/// as large: the middle of the basin.
const REACH: f64 = 2200.0;
const REACH_POW: (f64, f64) = (0.45, 0.6);
const TRUNK: f32 = 3.0;
/// The slope at the top of a cone fed by 1 km², and the power of the feeding area it falls with.
const SLOPE: f64 = 0.09;
const SLOPE_POW: f64 = -0.2;
/// How much gentler a cone is at its toe than at its top, as a share.
const CONCAVE: f64 = 0.45;
/// How far size and slope vary from cone to cone, as a share either way.
const VARY: f64 = 0.3;
const T_FAN: u64 = 820;
/// The least feeding ground (km²) that builds a cone: this many cells of the level, no less than
/// the first and no more than the second (the bake's least).
const LEAST_AREA: f64 = 64.0;
const LEAST: (f64, f64) = (0.04, 0.5);
/// The most feeding ground that counts (km²), and the least radius in cells a level can hold.
const MOST: f64 = 40.0;
const LEAST_CELLS: f64 = 2.0;
/// A wash builds no cone steeper than this many times its own canyon above the mouth, measured
/// over this share of the cone's radius; and none where the fill at the top would be under the
/// first share of the cone's whole fall. The fill is at most the second share, so many metres,
/// and what the canyon climbs in FILL_BACK of the cone's radius. (Without the first rule a river
/// leaving high land down a valley of 1 in 100 built a cone 480 m high across it; without the
/// metres a canyon of 40 km² was filled 150 m deep; without the last a gully coming off gentle
/// ground built a round mound that stood over the ground behind it.)
const STEEPER: f64 = 1.5;
const CANYON: f64 = 0.15;
const FILL: (f64, f64) = (0.12, 0.85);
const FILL_MOST: f64 = 70.0;
const FILL_BACK: f64 = 0.35;
/// The height (m) over which a cone's edge melts into the ground it lies on, as a share of its
/// fill, and how far out it reaches at all, in radii; it fades from one radius on.
const SOFT: f64 = 0.2;
const END: f64 = 1.6;
/// The fill up a canyon: behind the cone's top its floor rises at this share of the cone's slope,
/// and is gone this many of the cone's radii from the top.
const BACK_SLOPE: f64 = 0.6;
const BACK_REACH: f64 = 1.2;
/// A wash's depth (m) where it gathers 1 km², the power of its catchment it deepens with, and the
/// most; its width (m) likewise. A wash narrower than a cell is cut as its share of the cell.
const WASH_DEEP: (f64, f64, f64) = (1.0, 0.3, 5.0);
const WASH_WIDE: (f64, f64, f64) = (8.0, 0.4, 150.0);
/// The least cut (m) worth making, and the most as a share of a cell's length: a bank no steeper
/// than cells can draw. (Cut to its full depth in 10 m cells, the head of a wash was a slot, and
/// showed from the air as a black pit at every canyon's mouth.)
const WASH_LEAST: f64 = 0.1;
const WASH_BANK: f64 = 0.12;
/// The trench at the head of a cone: its depth as a share of the fill, the least and the most
/// (m). It fades to nothing at the cone's radius.
const TRENCH: (f64, f64, f64) = (0.03, 0.3, 2.5);

/// A cone: its top's cell, the radius it is meant to reach (m), its slope at the top, the height
/// of its top (m), the fill there (m), and the way its wash runs (cells, unit length in metres).
struct Fan {
    c: usize,
    r: f64,
    slope: f64,
    top: f64,
    fill: f64,
    axis: (f64, f64),
}

/// What `lay` laid: the cones, and the cells that are alluvium (a basin's floor, and whatever a
/// cone or a canyon's fill covers).
pub(crate) struct Laid {
    fans: Vec<Fan>,
    soft: Vec<bool>,
}

impl Laid {
    /// The number of cones.
    pub(crate) fn cones(&self) -> usize {
        self.fans.len()
    }
}

/// Lengths near a cell: metres along i, along j, and the cross term of the skewed lattice.
struct Metric {
    ii: f64,
    jj: f64,
    ij: f64,
}

impl Metric {
    fn at(lat: &Lattice, c: usize) -> Metric {
        let (a, b, d) = (lat.len(c, 0), lat.len(c, 2), lat.len(c, 4));
        Metric { ii: a * a, jj: b * b, ij: 0.5 * (d * d - a * a - b * b) }
    }

    fn dot(&self, a: (f64, f64), b: (f64, f64)) -> f64 {
        self.ii * a.0 * b.0 + self.jj * a.1 * b.1 + self.ij * (a.0 * b.1 + a.1 * b.0)
    }

    fn len(&self, a: (f64, f64)) -> f64 {
        self.dot(a, a).sqrt()
    }
}

/// Whether a cell is basin floor.
fn floor(lv: &Level, c: usize) -> bool {
    lv.apron[c] >= 128
}

/// How far a cone has fallen from its top at `r` metres out.
fn fall(slope: f64, reach: f64, r: f64) -> f64 {
    let t = (r / reach).min(END);
    slope * reach * t * (1.0 - 0.5 * CONCAVE * t)
}

/// Range ground (km²) whose water reaches each cell without crossing a floor; on a floor, what
/// comes onto it there.
fn feed(lv: &Level, w: &Work, threads: usize) -> Vec<f32> {
    let lat = &lv.lat;
    let mut s = vec![0f32; lat.n];
    let out = erode::Scattered::new(&mut s);
    for l in 0..w.layers.len().saturating_sub(1) {
        erode::par_each(&w.order[w.layers[l]..w.layers[l + 1]], threads, |&c| {
            let c = c as usize;
            let nb = lat.nbr8(c);
            let mut sum = if floor(lv, c) { 0.0 } else { (lat.area(c) * 1e-6) as f32 };
            for d in 0..8 {
                let k = nb[d];
                if lv.land[k] && !floor(lv, k) && !nb[..d].contains(&k) && lat.nbr(k, w.dir[k] as usize) == c {
                    // SAFETY: a donor lies in a finished layer; c is written by this call alone.
                    sum += unsafe { out.get(k) };
                }
            }
            unsafe { out.set(c, sum) };
        });
    }
    s
}

/// The steps from cell `a` to cell `b` of one face.
fn step(lat: &Lattice, a: usize, b: usize) -> Option<(f64, f64)> {
    let ((fa, ia, ja), (fb, ib, jb)) = (lat.split(a), lat.split(b));
    (fa == fb).then_some((ib as f64 - ia as f64, jb as f64 - ja as f64))
}

/// The cone at cell `c` fed by `feed` km², if this level can hold it.
fn fan_at(lv: &Level, h: &[f32], w: &Work, seed: u64, c: usize, feed: f64) -> Option<Fan> {
    let lat = &lv.lat;
    let m = Metric::at(lat, c);
    // By where it is on the planet, not by its cell, so that a level's cone is about the size of
    // the one the level above has there.
    let d = lat.cell(c).dir();
    let vary = |k: u64| 1.0 + VARY * (2.0 * det::FbmSphere::new(seed, T_FAN + 16 * k, 600.0, 2).at(d)).clamp(-1.0, 1.0);
    let a = feed.min(MOST);
    let r = REACH * a.powf(if a < 1.0 { REACH_POW.1 } else { REACH_POW.0 }) * vary(0);
    // Up the canyon along its largest branch: how steeply the wash comes down to its mouth.
    let (mut k, mut far) = (c, 0.0);
    while far < CANYON * r || k == c {
        let nb = lat.nbr8(k);
        let donor = |&&d: &&usize| lv.land[d] && !floor(lv, d) && lat.nbr(d, w.dir[d] as usize) == k;
        let Some(&d) = nb.iter().filter(donor).max_by(|&&a, &&b| w.q[a].total_cmp(&w.q[b]).then(a.cmp(&b))) else {
            break;
        };
        far += lat.len(d, w.dir[d] as usize);
        k = d;
    }
    if far == 0.0 {
        return None;
    }
    let canyon = (h[k] - h[c]).max(0.0) as f64 / far;
    let slope = (SLOPE * a.powf(SLOPE_POW) * vary(1)).min(STEEPER * canyon);
    // Down its wash to the radius: how far the ground falls by itself, and which way.
    let (mut k, mut at) = (c, (0.0, 0.0));
    let mut axis = None;
    for _ in 0..(4.0 * r / m.ii.min(m.jj).sqrt()) as usize {
        let next = lat.nbr(k, w.dir[k] as usize);
        let Some(s) = step(lat, c, next) else { break };
        (k, at) = (next, s);
        let out = m.len(at);
        if axis.is_none() && out > 0.5 * r {
            axis = Some(at);
        }
        if out >= r || !lv.land[k] || w.q[k] > TRUNK * w.q[c] {
            break;
        }
    }
    // A dry lake bed or the sea nearer than that is where the cone ends.
    let out = m.len(at);
    let r = if lv.land[k] { r.min(out.max(0.35 * r)) } else { r.min(out / END) };
    if r < LEAST_CELLS * m.ii.max(m.jj).sqrt() {
        return None;
    }
    let axis = axis.unwrap_or(at);
    let len = m.len(axis);
    if len == 0.0 {
        return None;
    }
    let whole = fall(slope, r, r);
    let ground = (h[c] - h[k]) as f64;
    if whole - ground < FILL.0 * whole {
        return None;
    }
    let fill = (whole - ground).min(FILL.1 * whole).min(FILL_MOST).min(FILL_BACK * canyon * r);
    if fill < FILL.0 * whole {
        return None;
    }
    // As steep as brings it down to the ground at its radius, along its wash.
    let slope = slope * (fill + ground.max(0.0)) / whole;
    Some(Fan { c, r, slope, top: h[c] as f64 + fill, fill, axis: (axis.0 / len, axis.1 / len) })
}

impl Fan {
    /// Height of the cone's surface (m) `at` cells from its top: falling away before it, and
    /// behind it the fill of its canyon, a floor that rises more gently than the canyon does.
    /// One surface all round, so that fill and cone meet without a step. (Fill given by canyon,
    /// to the cells whose water ran to the top, met the next canyon's fill in a cliff along the
    /// divide between them.)
    fn surface(&self, m: &Metric, at: (f64, f64)) -> f64 {
        let r = m.len(at);
        if r == 0.0 {
            return self.top;
        }
        let back = ((-m.dot(at, self.axis) / r - 0.1) / 0.7).clamp(0.0, 1.0);
        let back = back * back * (3.0 - 2.0 * back);
        let t = r / (BACK_REACH * self.r);
        let up = BACK_SLOPE * self.slope * r - self.fill * t * t;
        self.top + back * up - (1.0 - back) * fall(self.slope, self.r, r)
    }

    /// Lays the cone into `top`, the height of the highest cone over each cell: from its own top
    /// outwards over ground that is lower than it, so it does not reach through a spur.
    fn cover(&self, lv: &Level, h: &[f32], top: &[AtomicU32]) {
        let lat = &lv.lat;
        let m = Metric::at(lat, self.c);
        // The square of cells about its top that it could reach.
        let half = (END * self.r / m.ii.min(m.jj).sqrt() * 1.3).ceil() as i64 + 1;
        let side = (2 * half + 1) as usize;
        let mut seen = vec![false; side * side];
        let place = |at: (f64, f64)| (at.1 as i64 + half) as usize * side + (at.0 as i64 + half) as usize;
        seen[place((0.0, 0.0))] = true;
        let raise = |c: usize, z: f32| {
            // Heights over ground above 0 compare as their bits do.
            top[c].fetch_max(z.max(0.0).to_bits(), Ordering::Relaxed);
        };
        raise(self.c, self.top as f32);
        let mut reached = vec![self.c];
        while let Some(c) = reached.pop() {
            for d in 0..4 {
                let k = lat.nbr(c, d);
                let Some(at) = step(lat, self.c, k) else { continue };
                if !lv.land[k] || at.0.abs() > half as f64 || at.1.abs() > half as f64 {
                    continue;
                }
                if std::mem::replace(&mut seen[place(at)], true) {
                    continue;
                }
                let r = m.len(at);
                let out = r / self.r;
                if out >= END {
                    continue;
                }
                // Over the ground, with a soft edge where the two are near each other in height.
                let over = self.surface(&m, at) - h[k] as f64;
                let soft = SOFT * self.fill;
                let near = (soft - over.abs()).max(0.0);
                let t = ((END - out) / (END - 1.0)).clamp(0.0, 1.0);
                let lies = (over.max(0.0) + near * near / (4.0 * soft)) * t * t * (3.0 - 2.0 * t);
                if lies > 0.02 {
                    raise(k, (h[k] as f64 + lies) as f32);
                    reached.push(k);
                }
            }
        }
    }
}

/// Lays the cones, with their canyons' fill, on ground `h`, which the ordered tree in `w` drains.
/// The ground is left with hollows (between cones, and where a side canyon is dammed): flood it
/// and route it again, then cut the `washes`.
pub(crate) fn lay(lv: &Level, h: &mut [f32], w: &Work, seed: u64, threads: usize) -> Laid {
    let lat = &lv.lat;
    let feed = feed(lv, w, threads);
    let least = (LEAST_AREA * lat.area(lat.n / 2 + lat.ne / 2) * 1e-6).clamp(LEAST.0, LEAST.1);
    let mouths: Vec<usize> = (0..lat.n).filter(|&c| lv.land[c] && floor(lv, c) && feed[c] as f64 >= least).collect();
    let next = AtomicUsize::new(0);
    let ground = &*h;
    let top: Vec<AtomicU32> = (0..lat.n).map(|_| AtomicU32::new(0)).collect();
    let mut fans: Vec<Fan> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads.max(1))
            .map(|_| {
                sc.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&c) = mouths.get(k) else { break };
                        if let Some(f) = fan_at(lv, ground, w, seed, c, feed[c] as f64) {
                            f.cover(lv, ground, &top);
                            out.push(f);
                        }
                    }
                    out
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    fans.sort_by_key(|f| f.c);
    drop(feed);
    let top: Vec<f32> = top.into_iter().map(|z| f32::from_bits(z.into_inner())).collect();
    let mut soft = vec![false; lat.n];
    erode::par_fill(&mut soft, threads, |c| lv.land[c] && (floor(lv, c) || top[c] > ground[c]));
    erode::par_update(h, threads, |c, v| *v = v.max(top[c]));
    Laid { fans, soft }
}

/// Cuts the washes into ground `h` with its cones, which the ordered tree in `w` drains with the
/// discharge in `w.q`. A cell stays above the cell it drains to, so the tree stands.
pub(crate) fn washes(lv: &Level, h: &mut [f32], w: &Work, laid: &Laid, threads: usize) {
    let lat = &lv.lat;
    let cell = lat.len(lat.n / 2 + lat.ne / 2, 0);
    // The trench down each cone from its top, along the water.
    let mut trench = vec![0f32; lat.n];
    for f in &laid.fans {
        let m = Metric::at(lat, f.c);
        let deep = (TRENCH.0 * f.fill).clamp(TRENCH.1, TRENCH.2);
        let mut c = f.c;
        while lv.land[c] {
            let Some(at) = step(lat, f.c, c) else { break };
            let out = m.len(at) / f.r;
            if out >= 1.0 {
                break;
            }
            trench[c] = trench[c].max((deep * (1.0 - out)) as f32);
            c = lat.nbr(c, w.dir[c] as usize);
        }
    }
    // Each cell's own wash: its cut (m), and half its width in cells.
    let mut own = vec![(0f32, 0f32); lat.n];
    erode::par_fill(&mut own, threads, |c| {
        if !laid.soft[c] {
            return (0.0, 0.0);
        }
        let a = w.q[c] as f64 / (lv.cut_rain(c) * 1e-3) * 1e-6;
        let deep = ((WASH_DEEP.0 * a.powf(WASH_DEEP.1)).min(WASH_DEEP.2) + trench[c] as f64).min(WASH_BANK * cell);
        let wide = (WASH_WIDE.0 * a.powf(WASH_WIDE.1)).min(WASH_WIDE.2) / cell;
        if deep * wide.min(1.0) < WASH_LEAST { (0.0, 0.0) } else { (deep as f32, 0.5 * wide as f32) }
    });
    drop(trench);
    // The cut at each cell: the share of it that lies in a wash's bed, of the deepest wash by it.
    let mut cut: Vec<f32> = own.iter().map(|&(deep, half)| deep * (2.0 * half).min(1.0)).collect();
    for (c, &(deep, half)) in own.iter().enumerate() {
        if half <= 0.5 {
            continue;
        }
        let (f, i, j) = lat.split(c);
        let reach = (half + 0.5).ceil() as i64;
        for dj in -reach..=reach {
            for di in -reach..=reach {
                let k = lat.at(f, i as i64 + di, j as i64 + dj);
                let share = (half + 0.5 - (di as f32).hypot(dj as f32)).clamp(0.0, 1.0);
                if laid.soft[k] && deep * share > cut[k] {
                    cut[k] = deep * share;
                }
            }
        }
    }
    drop(own);
    let hs = erode::Scattered::new(h);
    for l in (0..w.layers.len().saturating_sub(1)).rev() {
        erode::par_each(&w.order[w.layers[l]..w.layers[l + 1]], threads, |&c| {
            let c = c as usize;
            if cut[c] <= 0.0 {
                return;
            }
            // SAFETY: c is written by this call alone; its receiver lies in a finished layer.
            unsafe {
                let below = hs.get(lat.nbr(c, w.dir[c] as usize)) + erode::EPS as f32;
                hs.set(c, (hs.get(c) - cut[c]).max(below).min(hs.get(c)));
            }
        });
    }
}

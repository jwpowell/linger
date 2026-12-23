//! Alluvial fans: what a range's canyons drop where they come out on a basin's floor.
//!
//! The solve has one river down every valley and nothing that spreads, so its floors fall toward
//! their washes in a gentle V. A real wash leaves its canyon carrying more than it can carry on
//! the flat, drops it, and moves over to lower ground; what it builds is a cone with its top at
//! the canyon's mouth. Cones are laid on the solved ground here, as a fill that covers what is
//! lower than it: they bury the foot of the range between the canyons, run a little way up the
//! canyons as flat floors, and grow together into one skirt where canyons are close.
//!
//! A fan's size and slope follow the ground that feeds it (Bull 1977): the area goes with the
//! range ground upstream to the 0.9, and small catchments build small steep fans. Every range
//! cell feeds one fan, the first its water meets.
//!
//! Its wash runs down it in a shallow cut along the solved river's own path, so the river stays
//! where the solve put it.
//!
//! The bake lays the fans its cells can hold, so orbit sees them, and every level of a region lays
//! them again on its own solve with the smaller ones added.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::det;
use crate::erode::{self, Lattice, Level, Work};

/// How far a fan fed by 1 km² reaches (m), and the power of the feeding ground it grows with. It
/// reaches no farther than where its wash meets one TRUNK times as large: the middle of the basin.
/// (Fans half as wide lay along the front as a row of small discs, and the ranges looked sunk in
/// their floors.)
const REACH: f64 = 2200.0;
const REACH_POW: f64 = 0.45;
const TRUNK: f32 = 3.0;
/// The slope at the top of a fan fed by 1 km², and the power of the feeding area it falls with.
const SLOPE: f64 = 0.09;
const SLOPE_POW: f64 = -0.2;
/// How much gentler a fan is at its toe than at its top, as a share.
const CONCAVE: f64 = 0.45;
/// How far size and slope vary from fan to fan, as a share either way.
const VARY: f64 = 0.3;
/// The least feeding ground (km²) that builds a fan, the most that counts, and the least radius
/// in cells a level can hold.
const LEAST: f64 = 0.5;
const MOST: f64 = 40.0;
const LEAST_CELLS: f64 = 2.0;
/// The depth of the wash's cut at the top of a fan, as a share of the fill there, and its limits (m).
const CUT: f64 = 0.04;
const CUT_M: (f64, f64) = (1.0, 4.0);
/// The height (m) over which a fan's edge melts into the ground it lies on, as a share of its fill.
const SOFT: f64 = 0.35;
/// How far out a fan reaches at all, in radii; it fades from one radius on.
const END: f64 = 1.6;
/// The lobes and swales that floods leave on a fan, as a share of its fill, and how many lie side
/// by side in about a radian of it.
const LOBES: f64 = 0.07;
const LOBES_WIDE: f64 = 4.0;
const T_FAN: u64 = 820;

/// A fan: its top's cell, the radius it is meant to reach (m), its slope at the top, the height
/// of its top (m), the fill there (m), and the way its wash runs (cells, unit length in metres).
struct Fan {
    c: usize,
    r: f64,
    slope: f64,
    top: f64,
    fill: f64,
    axis: (f64, f64),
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
}

/// Whether a cell is basin floor.
fn floor(lv: &Level, c: usize) -> bool {
    lv.apron[c] >= 128
}

/// How far a fan has fallen from its top at `r` metres out.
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

/// The fan at cell `c` fed by `feed` km², if this level can hold it.
fn fan_at(lv: &Level, h: &[f32], w: &Work, seed: u64, c: usize, feed: f64) -> Option<Fan> {
    let lat = &lv.lat;
    if feed < LEAST {
        return None;
    }
    let m = Metric::at(lat, c);
    // By where it is on the planet, not by its cell, so that a level's fan is about the size of
    // the one the level above has there.
    let d = lat.cell(c).dir();
    let vary = |k: u64| 1.0 + VARY * (2.0 * det::FbmSphere::new(seed, T_FAN + 16 * k, 600.0, 2).at(d)).clamp(-1.0, 1.0);
    let a = feed.min(MOST);
    let r = REACH * a.powf(REACH_POW) * vary(0);
    let slope = SLOPE * a.powf(SLOPE_POW) * vary(1);
    // Down its wash to the radius: how far the ground falls by itself, and which way.
    let (mut k, mut at) = (c, (0.0, 0.0));
    let mut axis = None;
    for _ in 0..(4.0 * r / m.ii.min(m.jj).sqrt()) as usize {
        let next = lat.nbr(k, w.dir[k] as usize);
        let Some(s) = step(lat, c, next) else { break };
        (k, at) = (next, s);
        let out = m.dot(at, at).sqrt();
        if axis.is_none() && out > 0.5 * r {
            axis = Some(at);
        }
        if out >= r || !lv.land[k] || w.q[k] > TRUNK * w.q[c] {
            break;
        }
    }
    // A dry lake bed or the sea nearer than that is where the fan ends.
    let out = m.dot(at, at).sqrt();
    let r = if lv.land[k] { r.min(out.max(0.35 * r)) } else { r.min(out / END) };
    if r < LEAST_CELLS * m.ii.max(m.jj).sqrt() {
        return None;
    }
    let axis = axis.unwrap_or(at);
    let len = m.dot(axis, axis).sqrt();
    if len == 0.0 {
        return None;
    }
    let whole = fall(slope, r, r);
    let fill = (whole - (h[c] - h[k]) as f64).clamp(0.3 * whole, 0.85 * whole);
    Some(Fan { c, r, slope, top: h[c] as f64 + fill, fill, axis: (axis.0 / len, axis.1 / len) })
}

impl Fan {
    /// Height of the fan's surface (m) `at` cells from its top.
    fn surface(&self, m: &Metric, at: (f64, f64)) -> f64 {
        let r = m.dot(at, at).sqrt();
        if r == 0.0 {
            return self.top;
        }
        // Up the canyon the fill is a floor that rises more gently than the canyon does.
        let back = ((-m.dot(at, self.axis) / r - 0.1) / 0.7).clamp(0.0, 1.0);
        let back = back * back * (3.0 - 2.0 * back);
        let t = r / self.r;
        let up = 0.35 * self.slope * r - self.fill * t * t;
        self.top + back * up - (1.0 - back) * fall(self.slope, self.r, r)
    }

    /// Lays the fan into `top`, the height of the highest fan over each cell: from its own top
    /// outwards over ground that is lower than it, so it does not reach through a spur.
    fn cover(&self, lv: &Level, h: &[f32], seed: u64, top: &[AtomicU32]) {
        let lat = &lv.lat;
        let m = Metric::at(lat, self.c);
        // Each fan has lobes of its own, about the same at every level: by its place, not its cell.
        let own = 3000.0 * lat.cell(self.c).dir()[0];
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
                let out = m.dot(at, at).sqrt() / self.r;
                if out >= END {
                    continue;
                }
                // Lobes run down the fan and widen with it.
                // They swing from side to side on the way, or they were rays.
                let turn = 0.5 * det::fbm3(seed, T_FAN + 65, [own, 2.2 * out, at.1.atan2(at.0).cos()], 1.0, 2);
                let (sin, cos) = (at.1.atan2(at.0) + turn).sin_cos();
                let lobes = det::fbm3(seed, T_FAN + 64, [cos * LOBES_WIDE, sin * LOBES_WIDE, 2.5 * out + own], 1.0, 2);
                let lobes = LOBES * self.fill * lobes * (2.0 * out).min(1.0);
                // Over the ground, with a soft edge where the two are near each other in height.
                let over = self.surface(&m, at) + lobes - h[k] as f64;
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

/// Lays the fans on ground `h`, which the ordered tree in `w` drains. The ground is left with
/// hollows (between fans, and where a canyon is dammed): flood it and route it again. Returns
/// the number of fans.
pub(crate) fn lay(lv: &Level, h: &mut [f32], w: &Work, seed: u64, threads: usize) -> usize {
    let lat = &lv.lat;
    let feed = feed(lv, w, threads);
    let mouths: Vec<usize> = (0..lat.n).filter(|&c| lv.land[c] && floor(lv, c) && feed[c] as f64 >= LEAST).collect();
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
                            f.cover(lv, ground, seed, &top);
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
    let mut top: Vec<f32> = top.into_iter().map(|z| f32::from_bits(z.into_inner())).collect();
    // The washes: down the solved river's path from each top, a cut that fades to the toe.
    let mut wash: Vec<(usize, f32)> = Vec::new();
    for f in &fans {
        let m = Metric::at(lat, f.c);
        let deep = (CUT * f.fill).clamp(CUT_M.0, CUT_M.1);
        let (mut c, mut z) = (f.c, f64::MAX);
        while lv.land[c] && top[c] > ground[c] {
            let Some(at) = step(lat, f.c, c) else { break };
            let cut = deep * (1.0 - m.dot(at, at).sqrt() / f.r).max(0.0);
            z = (top[c] as f64 - cut).min(z - erode::EPS);
            // Another fan stands across the way: the water finds its own way round.
            if z < top[c] as f64 - 2.0 * deep - 5.0 {
                break;
            }
            wash.push((c, z as f32));
            c = lat.nbr(c, w.dir[c] as usize);
        }
    }
    for (c, z) in wash {
        top[c] = top[c].min(z);
    }
    erode::par_update(h, threads, |c, v| *v = v.max(top[c]));
    fans.len()
}

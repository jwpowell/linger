//! M2 done-when: "no drawn tile is more than one pixel away from its finest version". The check
//! takes the tiles a frame drew, builds some of them again (generation is a pure function, I1, so
//! these are the meshes that were drawn), and at points on each mesh compares the mesh with the
//! ground of the finest level in the same direction. The difference is given in pixels at the
//! point's distance from the camera. It runs on its own thread from a copy of the frame's tile
//! list, so the game it measures keeps its frame rate (I16).

use std::sync::mpsc::{Receiver, Sender, channel};

use glam::DVec3;
use linger_planet::tile::TileId;
use linger_planet::{Global, cascade, cube};
use serde::Serialize;

use crate::globe::{self, EDGE, MAX_LEVEL, STEPS};

/// One frame's drawn tiles, as the check needs them.
pub struct Shot {
    pub cam: DVec3,
    pub px_angle: f64,
    pub frame: u64,
    pub alt_m: f64,
    /// Tiles drawn and not over the horizon, with the kind of mesh each had.
    pub tiles: Vec<(TileId, u8)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Worst {
    pub px: f64,
    pub off_m: f64,
    pub dist_m: f64,
    pub level: u8,
    pub mesh_step: usize,
    pub frame: u64,
    pub alt_m: f64,
}

/// Bins of a twentieth of a pixel up to two pixels, and one for everything beyond.
const BINS: usize = 41;

#[derive(Clone, Debug)]
pub struct Tally {
    pub shots: u64,
    pub samples: u64,
    pub over_one: u64,
    pub hist: [u64; BINS],
    pub worst: Option<Worst>,
}

impl Default for Tally {
    fn default() -> Self {
        Tally { shots: 0, samples: 0, over_one: 0, hist: [0; BINS], worst: None }
    }
}

impl Tally {
    fn add(&mut self, w: Worst) {
        self.samples += 1;
        self.over_one += (w.px > 1.0) as u64;
        self.hist[((w.px * 20.0) as usize).min(BINS - 1)] += 1;
        if self.worst.as_ref().is_none_or(|b| w.px > b.px) {
            self.worst = Some(w);
        }
    }

    pub fn merge(&mut self, o: &Tally) {
        self.shots += o.shots;
        self.samples += o.samples;
        self.over_one += o.over_one;
        for (a, b) in self.hist.iter_mut().zip(&o.hist) {
            *a += b;
        }
        if let Some(w) = &o.worst
            && self.worst.as_ref().is_none_or(|b| w.px > b.px)
        {
            self.worst = Some(w.clone());
        }
    }

    /// The error in pixels that `q` of the samples stay under (to a twentieth of a pixel).
    pub fn quantile(&self, q: f64) -> f64 {
        let want = (self.samples as f64 * q).ceil() as u64;
        let mut seen = 0;
        for (k, n) in self.hist.iter().enumerate() {
            seen += n;
            if seen >= want {
                return (k + 1) as f64 / 20.0;
            }
        }
        f64::INFINITY
    }
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn unit(z: u64) -> f64 {
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// Lattice coordinates of `dir` at the finest level: face and fractional cell (centres at integers).
fn finest_at(dir: DVec3) -> (u8, f64, f64) {
    let (face, u, v) = cube::face_uv(dir.to_array());
    let n = cube::cells_per_edge(MAX_LEVEL) as f64;
    (face, (u + 1.0) * 0.5 * n - 0.5, (v + 1.0) * 0.5 * n - 0.5)
}

/// The ground of the finest level along `dir`: its height above the sphere, the sea level (m).
pub fn finest(g: &Global, dir: DVec3) -> f64 {
    let (face, fi, fj) = finest_at(dir);
    let grid = cascade::window(g, face, MAX_LEVEL, fi.floor() as i64 - 2, fj.floor() as i64 - 2, 6, 6);
    globe::surface(grid.sample(fi, fj))
}

/// Finest-level cells each side of a cluster's middle: its points share one window of the
/// finest level, which costs about what one point alone does.
const CLUSTER_CELLS: f64 = 12.0;

/// The point of a tile's mesh at grid coordinates (fx, fy), planet frame.
fn on_mesh(b: &globe::Built, step: usize, fx: f64, fy: f64) -> DVec3 {
    let corner = |k: usize| (k * step).min(EDGE - 1);
    let n = (EDGE - 1).div_ceil(step);
    let (qx, qy) = (((fx / step as f64) as usize).min(n - 1), ((fy / step as f64) as usize).min(n - 1));
    let (x0, x1, y0, y1) = (corner(qx), corner(qx + 1), corner(qy), corner(qy + 1));
    let at = |x: usize, y: usize| {
        let p = b.verts[y * EDGE + x].pos;
        DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
    };
    let (a, bb, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    let (u, v) =
        (((fx - x0 as f64) / (x1 - x0) as f64).clamp(0.0, 1.0), ((fy - y0 as f64) / (y1 - y0) as f64).clamp(0.0, 1.0));
    // The two triangles of globe::indices: (a, c, b) holds u + v <= 1.
    let q = if u + v <= 1.0 { a + (bb - a) * u + (c - a) * v } else { d + (c - d) * (1.0 - u) + (bb - d) * (1.0 - v) };
    b.centre + q
}

/// Measure `tiles` of a shot's tiles at `clusters` places each, `per_cluster` points a place. A
/// place is a patch of finest-level cells (CLUSTER_CELLS each side), so a coarse tile's mesh is
/// tested at points a few metres apart, as close as its own triangles' detail.
pub fn measure(g: &Global, shot: &Shot, tiles: usize, clusters: usize, per_cluster: usize) -> Tally {
    let mut t = Tally { shots: 1, ..Tally::default() };
    if shot.tiles.is_empty() {
        return t;
    }
    let r = g.radius_m;
    let cam_r = shot.cam.length();
    let cam_dir = shot.cam / cam_r;
    // The tile's own cells: vertices 1 to TILE, half a cell to each side.
    let span = (EDGE - 2) as f64;
    for k in 0..tiles {
        let h = mix(shot.frame.wrapping_mul(0x9e3779b97f4a7c15) ^ k as u64);
        let (id, kind) = shot.tiles[(h % shot.tiles.len() as u64) as usize];
        let b = globe::build(g, id, None);
        let step = STEPS[kind as usize];
        // A finest cell in the tile's grid units.
        let reach = CLUSTER_CELLS / (1u64 << (MAX_LEVEL - id.level)) as f64;
        for c in 0..clusters {
            let hc = mix(h ^ (c as u64 + 1).wrapping_mul(0xa0761d6478bd642f));
            let (cx, cy) = (0.5 + unit(hc) * span, 0.5 + unit(mix(hc)) * span);
            let (face, ci, cj) = finest_at(on_mesh(&b, step, cx, cy).normalize());
            let n = 2 * CLUSTER_CELLS as usize + 6;
            let (i0, j0) = (ci.floor() as i64 - n as i64 / 2, cj.floor() as i64 - n as i64 / 2);
            let grid = cascade::window(g, face, MAX_LEVEL, i0, j0, n, n);
            for s in 0..per_cluster {
                let (hx, hy) =
                    (mix(hc ^ (2 * s as u64 + 1)), mix(hc ^ (2 * s as u64 + 2).wrapping_mul(0xd6e8feb86659fd93)));
                let fx = (cx + (2.0 * unit(hx) - 1.0) * reach).clamp(0.5, 0.5 + span);
                let fy = (cy + (2.0 * unit(hy) - 1.0) * reach).clamp(0.5, 0.5 + span);
                let p = on_mesh(&b, step, fx, fy);
                let pr = p.length();
                // A point over the horizon of the bare sphere is not in the picture.
                let round = cam_dir.dot(p / pr).clamp(-1.0, 1.0).acos();
                if round > (r / cam_r).min(1.0).acos() + (r / pr).min(1.0).acos() {
                    continue;
                }
                // Inside the cluster's window, else (across a face edge) a window of its own.
                let (f2, fi, fj) = finest_at(p / pr);
                let inside = f2 == face
                    && fi >= (i0 + 1) as f64
                    && fj >= (j0 + 1) as f64
                    && fi <= (i0 + n as i64 - 2) as f64
                    && fj <= (j0 + n as i64 - 2) as f64;
                let ground = if inside { globe::surface(grid.sample(fi, fj)) } else { finest(g, p / pr) };
                let off_m = pr - (r + ground);
                let dist_m = (p - shot.cam).length();
                t.add(Worst {
                    px: off_m.abs() / (dist_m.max(1e-3) * shot.px_angle),
                    off_m,
                    dist_m,
                    level: id.level,
                    mesh_step: step,
                    frame: shot.frame,
                    alt_m: shot.alt_m,
                });
            }
        }
    }
    t
}

/// The check as it runs beside the game: one shot at a time, on its own thread.
pub struct Checker {
    tx: Sender<Shot>,
    rx: Receiver<Tally>,
    busy: bool,
    pub total: Tally,
}

impl Checker {
    pub fn new(g: &'static Global) -> Checker {
        let (tx, shots) = channel::<Shot>();
        let (out, rx) = channel();
        // Not joined: when the checker is dropped the thread ends after the shot it has in hand,
        // and a frame never waits for it.
        std::thread::Builder::new()
            .name("fly-check".into())
            .spawn(move || {
                while let Ok(shot) = shots.recv() {
                    if out.send(measure(g, &shot, 12, 4, 8)).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn the check thread");
        Checker { tx, rx, busy: false, total: Tally::default() }
    }

    /// Take in a finished shot's numbers; true when the thread is free for the next shot.
    pub fn idle(&mut self) -> bool {
        while let Ok(t) = self.rx.try_recv() {
            self.total.merge(&t);
            self.busy = false;
        }
        !self.busy
    }

    pub fn send(&mut self, shot: Shot) {
        if self.tx.send(shot).is_ok() {
            self.busy = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finest_tile_lies_on_the_finest_ground() {
        let g = Global::generate(1);
        let dir = crate::flight::dir_of(16.0, 172.0);
        let c = cube::cell_of(dir.to_array(), MAX_LEVEL);
        let id = TileId { face: c.face, level: MAX_LEVEL, x: c.i / 128, y: c.j / 128 };
        let b = globe::build(&g, id, None);
        let cam = b.centre + b.centre.normalize() * 50.0;
        let shot = Shot { cam, px_angle: 1e-3, frame: 7, alt_m: 50.0, tiles: vec![(id, 0)] };
        let t = measure(&g, &shot, 4, 8, 8);
        assert!(t.samples > 200, "{} samples", t.samples);
        let w = t.worst.unwrap();
        // The mesh's planes cut under the bilinear patches by a hair; single precision adds a little.
        assert!(w.off_m.abs() < 0.05, "a level-16 mesh is {} m off level 16", w.off_m);
    }

    #[test]
    fn a_coarse_tile_seen_close_is_caught() {
        let g = Global::generate(1);
        // Rough hills about 2 km up (the roughest such place on seed 1's solved ground, 0034).
        let dir = crate::flight::dir_of(10.71, -144.78);
        let c = cube::cell_of(dir.to_array(), 8);
        let id = TileId { face: c.face, level: 8, x: c.i / 128, y: c.j / 128 };
        let b = globe::build(&g, id, None);
        let cam = b.centre + b.centre.normalize() * 200.0;
        let shot = Shot { cam, px_angle: 1e-3, frame: 7, alt_m: 200.0, tiles: vec![(id, 3)] };
        let t = measure(&g, &shot, 4, 8, 8);
        assert!(t.over_one > 0 && t.quantile(0.5) > 0.05, "level 8 from 200 m: {:?}", t.worst);
    }
}

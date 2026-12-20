//! Relief statistics of real and generated terrain (M1: mountain fronts and slope and drainage
//! statistics against real elevation data).
//!
//! relief dem              measure .dem-cache (scripts/dem_fetch.py), write docs/references/dem-stats.json
//! relief gen [seed]       measure generated windows of each kind and print them beside the references
//! relief grid [seed [levels]]  M2.5 rung 1 probe: lattice seams and axis bias by level over land places;
//!                         fails where any level shows a grid (GRID_WORST=n prints the n worst places)
//! relief cross [seed [levels]]  0033 lattice probe of the drainage tree: water crossing the lines of
//!                         level L-m against lines offset half a cell (near 1: no lattice in the tree)
//! relief img SEED CELL LEVEL OUT.pgm   a 1024 px hillshade around a level-0 cell
//! relief hollows SEED CELL OUT.ppm | relief hollows real NAME OUT.ppm   hillshade, hollows in orange
//!                         (HOLLOW_LEVEL, default 11; HOLLOW_SIDE, default 1024)
//! relief chan [seed]      Hack's exponent of the carried drainage network (decision 0025)
//! relief proto [seed ks θ smax g σ]   step 3 design A prototype, young ranges (PROTO_IMG=out.pgm)
//! relief erode [seed [cell]]  0026 step 1: uplift against river erosion on a level-6 window, beside
//!                         the cascade's window and real ranges resampled to the same spacing
//!                         (scripts/dem_fetch.py coarse); ERODE_IMG=out.ppm writes hillshades with
//!                         hollows; ERODE="k m u_per_m fold smax dt steps" overrides the parameters
//! relief valley [seed [cell]]  0027 prototype: valleys from carried floors at level 11, beside the
//!                         cascade today and real ranges; VALLEY="share max_grad fill0 fill_max exit0
//!                         min_slope floor_k passes", VALLEY_IMG=out.ppm (valley, cascade, real Annapurna)
use linger_planet::cube;
use linger_planet::relief::{self, Stats};
use linger_planet::{Global, cascade, river};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    kind: String,
    note: String,
    stats: Stats,
}

const REF_PATH: &str = "docs/references/dem-stats.json";

fn dem() {
    let mut out = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(".dem-cache")
        .expect("run scripts/dem_fetch.py first")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter(|p| !p.to_string_lossy().ends_with("_z7.json"))
        .collect();
    names.sort();
    for p in names {
        let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let size = meta["size"].as_u64().unwrap() as usize;
        let sp = meta["spacing_m"].as_f64().unwrap();
        let bytes = std::fs::read(p.with_extension("f32")).unwrap();
        let h: Vec<f64> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64).collect();
        let stats = relief::measure(&h, size, size, sp, sp);
        let e = Entry {
            name: meta["name"].as_str().unwrap().into(),
            kind: meta["kind"].as_str().unwrap().into(),
            note: meta["note"].as_str().unwrap().into(),
            stats,
        };
        row(&e.kind, &e.name, &e.stats);
        out.push(e);
    }
    std::fs::write(REF_PATH, serde_json::to_string_pretty(&out).unwrap() + "\n").unwrap();
}

fn header() {
    println!(
        "{:12} {:22} {:>5} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>5} {:>5} {:>5} {:>5}",
        "kind",
        "region",
        "dx",
        "s50",
        "s90",
        "s99",
        ">50%",
        "fr90",
        "fr99",
        "rel50",
        "rel90",
        "pits",
        "θ",
        "hack",
        "axis",
        "seam"
    );
}

fn row(kind: &str, name: &str, s: &Stats) {
    println!(
        "{:12} {:22} {:5.1} {:6.3} {:6.3} {:6.3} {:6.3} {:6.3} {:6.3} {:6.0} {:6.0} {:6.3} {:5.2} {:5.2} {:5.2} {:5.2}",
        kind,
        name,
        (s.dx_m * s.dy_m).sqrt(),
        s.slope_p50,
        s.slope_p90,
        s.slope_p99,
        s.slope_over_50,
        s.front_p90,
        s.front_p99,
        s.relief5_p50,
        s.relief5_p90,
        s.pit_share,
        s.concavity,
        s.hack,
        s.axis_bias,
        s.seam
    );
}

/// Level-0 cells of each kind, a few spread apart.
pub fn places(g: &Global) -> Vec<(&'static str, usize)> {
    let land: Vec<usize> = (0..g.n).filter(|&c| g.elevation[c] > 200.0).collect();
    let relief =
        |c: usize| g.nbr[c].iter().map(|&k| (g.elevation[k as usize] - g.elevation[c]).abs()).fold(0.0, f64::max);
    let mut out = Vec::new();
    let mut pick = |kind: &'static str, mut cand: Vec<usize>, score: &dyn Fn(usize) -> f64| {
        cand.sort_by(|&a, &b| score(b).total_cmp(&score(a)).then(a.cmp(&b)));
        let mut got: Vec<usize> = Vec::new();
        for c in cand {
            if got.iter().all(|&o| linger_planet::det::dot(g.dir[o], g.dir[c]) < 0.995) {
                got.push(c);
                out.push((kind, c));
                if got.len() == 4 {
                    break;
                }
            }
        }
    };
    pick("young_range", land.clone(), &|c| g.uplift[c]);
    let old: Vec<usize> =
        land.iter().copied().filter(|&c| g.uplift[c].abs() < 200.0 && g.elevation[c] > 500.0).collect();
    pick("old_range", old, &relief);
    let plains: Vec<usize> = land.iter().copied().filter(|&c| g.uplift[c].abs() < 100.0).collect();
    pick("plains", plains, &|c| -relief(c));
    out
}

fn gen_stats(g: &Global, c: usize, level: u8, side: usize) -> Stats {
    let cell = cube::cell_at(0, c);
    let s = 1i64 << level;
    let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
    let (i0, j0) = (ci - side as i64 / 2, cj - side as i64 / 2);
    let win = cascade::window(g, cell.face, level, i0, j0, side, side);
    let d = |i: i64, j: i64| cube::Cell { face: cell.face, level, i: i as u32, j: j as u32 }.dir();
    let ang = |a: [f64; 3], b: [f64; 3]| linger_planet::det::dot(a, b).clamp(-1.0, 1.0).acos();
    let dx = ang(d(ci, cj), d(ci + 1, cj)) * g.radius_m;
    let dy = ang(d(ci, cj), d(ci, cj + 1)) * g.radius_m;
    relief::measure(&win.elev, side, side, dx, dy)
}

/// A hillshade of the generated window around level-0 cell `c` (PGM, 8 bit), sun from the
/// north-west at 45°.
fn image(g: &Global, c: usize, level: u8, side: usize, path: &str) {
    let cell = cube::cell_at(0, c);
    let s = 1i64 << level;
    let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
    let win = cascade::window(g, cell.face, level, ci - side as i64 / 2, cj - side as i64 / 2, side, side);
    let d = |i: i64, j: i64| cube::Cell { face: cell.face, level, i: i as u32, j: j as u32 }.dir();
    let dx = linger_planet::det::dot(d(ci, cj), d(ci + 1, cj)).clamp(-1.0, 1.0).acos() * g.radius_m;
    let mut px = Vec::with_capacity(side * side);
    for j in 0..side {
        for i in 0..side {
            let e = |a: usize, b: usize| win.elev[b.clamp(0, side - 1) * side + a.clamp(0, side - 1)];
            let gx = (e(i + 1, j) - e(i.saturating_sub(1), j)) / (2.0 * dx);
            let gy = (e(i, j + 1) - e(i, j.saturating_sub(1))) / (2.0 * dx);
            let n = [-gx, -gy, 1.0];
            let l = [-0.5, -0.5, std::f64::consts::FRAC_1_SQRT_2];
            let v = (n[0] * l[0] + n[1] * l[1] + n[2] * l[2]) / (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
            let water = win.elev[j * side + i] < 0.0;
            px.push(if water { 40 } else { (v.clamp(0.0, 1.0) * 235.0 + 20.0) as u8 });
        }
    }
    let mut out = format!("P5 {side} {side} 255\n").into_bytes();
    out.extend(px);
    std::fs::write(path, out).unwrap();
}

fn generated(seed: u64) {
    let refs: Vec<Entry> =
        std::fs::read_to_string(REF_PATH).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let g = Global::generate(seed);
    header();
    let mut last = "";
    for (kind, c) in places(&g) {
        if kind != last {
            for e in refs.iter().filter(|e| e.kind == kind) {
                row(&e.kind, &format!("real {}", e.name), &e.stats);
            }
            last = kind;
        }
        let t = std::time::Instant::now();
        let s = gen_stats(&g, c, 11, 1024);
        row(kind, &format!("seed {seed} cell {c}"), &s);
        eprintln!(
            "  {:.1} s, level-0 elevation {:.0} m, uplift {:.0} m",
            t.elapsed().as_secs_f64(),
            g.elevation[c],
            g.uplift[c]
        );
    }
}

/// Hack's exponent of the drainage layer in a window around level-0 cell `c` at `level`.
fn channel_stats(g: &Global, c: usize, level: u8, side: usize) -> (f64, f64, usize) {
    let cell = cube::cell_at(0, c);
    let s = 1i64 << level;
    let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
    let (i0, j0) = (ci - side as i64 / 2, cj - side as i64 / 2);
    let win = cascade::window(g, cell.face, level, i0, j0, side, side);
    let d = |i: i64, j: i64| cube::Cell { face: cell.face, level, i: i as u32, j: j as u32 }.dir();
    let ang = |a: [f64; 3], b: [f64; 3]| linger_planet::det::dot(a, b).clamp(-1.0, 1.0).acos();
    let dx = ang(d(ci, cj), d(ci + 1, cj)) * g.radius_m;
    let dy = ang(d(ci, cj), d(ci, cj + 1)) * g.radius_m;
    let n = side * side;
    let mut heads = 0;
    let recv: Vec<usize> = (0..n)
        .map(|k| {
            let f = win.drain[k];
            if !river::drains(f) {
                return usize::MAX;
            }
            if f >> river::IN_SHIFT & 0xf == 0 {
                heads += 1;
            }
            let (i, j) = ((k % side) as i64, (k / side) as i64);
            let on_face = |i: i64, j: i64| cube::wrap(cell.face, level, i0 + i, j0 + j).face == cell.face;
            let (di, dj) = river::STEP[river::out_dir(f)];
            let (ni, nj) = (i + di, j + dj);
            if !on_face(i, j) || ni < 0 || nj < 0 || ni >= side as i64 || nj >= side as i64 || !on_face(ni, nj) {
                return usize::MAX;
            }
            nj as usize * side + ni as usize
        })
        .collect();
    let (h, a) = relief::network_hack(&recv, side, dx, dy);
    (h, a, heads)
}

fn channels(seed: u64) {
    let g = Global::generate(seed);
    println!("{:12} {:22} {:>5} {:>6} {:>8} {:>6}", "kind", "region", "level", "hack", "Amax km²", "heads");
    for (kind, c) in places(&g) {
        let d = g.dir[c];
        eprintln!("{kind} cell {c}: lat {:.4} lon {:.4}", d[1].asin().to_degrees(), (-d[2]).atan2(d[0]).to_degrees());
        for level in [7u8, 9, 11, 13] {
            let (h, a, heads) = channel_stats(&g, c, level, 512);
            println!(
                "{:12} {:22} {:5} {:6.3} {:8.1} {:5.1}%",
                kind,
                format!("seed {seed} cell {c}"),
                level,
                h,
                a / 1e6,
                100.0 * heads as f64 / (512.0 * 512.0)
            );
        }
    }
}

/// Prototype of decision 0025 step 3, design A, in one window and outside the generator: channel
/// beds integrated up the carried network with a slope from discharge, the ground as a V of side
/// gradient `g` around the channel curves, and the generated elevation's large scale put back as
/// a smooth residual. Measured like `gen`, plus how often a cell ends no higher than the cell it
/// drains to (what the per-level correction would have to keep).
#[derive(Clone, Copy)]
struct Proto {
    ks: f64,
    theta: f64,
    smax: f64,
    g: f64,
    sigma: f64,
}

fn proto_window(
    g: &Global,
    c: usize,
    level: u8,
    side: usize,
    pr: Proto,
    img: Option<&str>,
) -> Option<(Stats, f64, f64)> {
    const M: usize = 96;
    let full = side + 2 * M;
    let cell = cube::cell_at(0, c);
    let s = 1i64 << level;
    let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
    let (i0, j0) = (ci - full as i64 / 2, cj - full as i64 / 2);
    let n_face = cube::cells_per_edge(level) as i64;
    if i0 < 1 || j0 < 1 || i0 + full as i64 + 1 > n_face || j0 + full as i64 + 1 > n_face {
        return None;
    }
    // One ring more so every cell's neighbours are in the grid (cell_in).
    let win = cascade::window(g, cell.face, level, i0 - 1, j0 - 1, full + 2, full + 2);
    let d = |i: i64, j: i64| cube::Cell { face: cell.face, level, i: i as u32, j: j as u32 }.dir();
    let ang = |a: [f64; 3], b: [f64; 3]| linger_planet::det::dot(a, b).clamp(-1.0, 1.0).acos();
    let dx = ang(d(ci, cj), d(ci + 1, cj)) * g.radius_m;
    let dy = ang(d(ci, cj), d(ci, cj + 1)) * g.radius_m;
    let n = full * full;
    let gk = |i: usize, j: usize| win.index(i0 + i as i64, j0 + j as i64);
    let elev: Vec<f64> = (0..n).map(|k| win.elev[gk(k % full, k / full)]).collect();
    let recv: Vec<usize> = (0..n)
        .map(|k| {
            let f = win.drain[gk(k % full, k / full)];
            if !river::drains(f) {
                return usize::MAX;
            }
            let (di, dj) = river::STEP[river::out_dir(f)];
            let (ni, nj) = ((k % full) as i64 + di, (k / full) as i64 + dj);
            if ni < 0 || nj < 0 || ni >= full as i64 || nj >= full as i64 {
                return usize::MAX;
            }
            nj as usize * full + ni as usize
        })
        .collect();
    // Beds carried down the levels: level 0 beds are the global elevation (the global pass makes
    // every land cell stand above the one it drains to). A child draining to a sibling sits one
    // step of slope S(q) above it; the child the parent's channel leaves by sits half a step above
    // the parent's exit crossing. Windows at every level cover the region with a margin.
    let slope = |q: f64| (pr.ks * (q.max(1.0) / 1e6).powf(-pr.theta)).min(pr.smax);
    let span = |l: u8| {
        let sh = level - l;
        let (a0, b0) = ((i0 >> sh) - 3, (j0 >> sh) - 3);
        let wl = ((full as i64 + (1 << sh) - 1) >> sh) as usize + 7;
        (a0, b0, wl)
    };
    let (a0, b0, w0) = span(0);
    let g0 = cascade::window(g, cell.face, 0, a0, b0, w0, w0);
    let mut zp: Vec<f64> = g0.elev.clone();
    let mut prev = (a0, b0, w0, g0);
    for l in 1..=level {
        let (a1, b1, w1) = span(l);
        let gl = cascade::window(g, cell.face, l, a1, b1, w1, w1);
        let dxl = dx * (1u64 << (level - l)) as f64;
        let (pa, pb, pw, ref pg) = prev;
        let pz = |i: i64, j: i64| -> Option<(f64, usize)> {
            let (x, y) = (i - pa, j - pb);
            if x < 0 || y < 0 || x >= pw as i64 || y >= pw as i64 {
                return None;
            }
            let k = y as usize * pw + x as usize;
            Some((zp[k], k))
        };
        let mut zl = vec![f64::NAN; w1 * w1];
        for k0 in 0..w1 * w1 {
            // Walk to the block's exit child, then back up.
            let mut chain = vec![k0];
            let mut k = k0;
            let blk = |k: usize| ((a1 + (k % w1) as i64) >> 1, (b1 + (k / w1) as i64) >> 1);
            let base;
            loop {
                if !zl[k].is_nan() {
                    base = zl[k];
                    chain.pop();
                    break;
                }
                let f = gl.drain[k];
                let (i, j) = (a1 + (k % w1) as i64, b1 + (k / w1) as i64);
                let (pi, pj) = (i >> 1, j >> 1);
                let Some((zpar, pk)) = pz(pi, pj) else {
                    base = gl.elev[k];
                    chain.pop();
                    zl[k] = base;
                    break;
                };
                if !river::drains(f) {
                    base = zpar;
                    zl[k] = gl.elev[k];
                    chain.pop();
                    break;
                }
                let (di, dj) = river::STEP[river::out_dir(f)];
                let (ni, nj) = (i + di, j + dj);
                let inside = ni >= a1 && nj >= b1 && ni < a1 + w1 as i64 && nj < b1 + w1 as i64;
                if inside && (ni >> 1, nj >> 1) == blk(k) {
                    k = (nj - b1) as usize * w1 + (ni - a1) as usize;
                    chain.push(k);
                    continue;
                }
                // Exit child: half a step above the parent's exit crossing.
                let pf = pg.drain[pk];
                let zrecv = if river::drains(pf) {
                    let (qi, qj) = river::STEP[river::out_dir(pf)];
                    pz(pi + qi, pj + qj).map(|v| v.0)
                } else {
                    None
                };
                let pdx = 2.0 * dxl;
                let zr = zrecv.unwrap_or(zpar - slope(pg.q[pk]) * pdx);
                zl[k] = 0.5 * (zpar + zr) + 0.5 * slope(gl.q[k]) * dxl;
                base = zl[k];
                chain.pop();
                break;
            }
            let mut zz = base;
            while let Some(k) = chain.pop() {
                zz += slope(gl.q[k]) * dxl;
                zl[k] = zz;
            }
        }
        zp = zl;
        prev = (a1, b1, w1, gl);
    }
    let (la, lb, lw, _) = prev;
    let z: Vec<f64> = (0..n)
        .map(|k| zp[(j0 + (k / full) as i64 - lb) as usize * lw + (i0 + (k % full) as i64 - la) as usize])
        .collect();
    // Bed samples along every curve, in window cell units, with their bed heights.
    let mut pts: Vec<Vec<([f64; 2], f64)>> = vec![Vec::new(); n];
    for k in 0..n {
        let (i, j) = (k % full, k / full);
        if recv[k] == usize::MAX || z[k].is_nan() {
            continue;
        }
        let Some(cin) = win.cell_in(g.seed, i0 + i as i64, j0 + j as i64) else { continue };
        let cv = cin.curves();
        let zr = z[recv[k]];
        let z_out = 0.5 * (z[k] + zr);
        let nb = |dd: usize| {
            let (di, dj) = river::STEP[dd];
            let (a, b) = (i as i64 + di, j as i64 + dj);
            if a < 0 || b < 0 || a >= full as i64 || b >= full as i64 {
                f64::NAN
            } else {
                z[b as usize * full + a as usize]
            }
        };
        let z_in = match cin.main {
            Some((dd, _)) => {
                let v = nb(dd);
                if v.is_nan() { 2.0 * z[k] - z_out } else { 0.5 * (z[k] + v) }
            }
            None => 2.0 * z[k] - z_out,
        };
        const S: usize = 8;
        let at = |p: [f64; 2]| [i as f64 + p[0], j as f64 + p[1]];
        for m in 0..=S {
            let t = m as f64 / S as f64;
            pts[k].push((at(cv.stem.at(t)), z_in + (z_out - z_in) * t));
        }
        for &(dd, ref tc) in &cv.tribs[..cv.n_tribs] {
            let v = nb(dd);
            let z0 = if v.is_nan() { z[k] } else { 0.5 * (z[k] + v) };
            let (tj, _) = cv.stem.nearest(tc.p[3]);
            let z1 = (z_in + (z_out - z_in) * tj).min(z0);
            for m in 0..=S {
                let t = m as f64 / S as f64;
                pts[k].push((at(tc.at(t)), z0 + (z1 - z0) * t));
            }
        }
    }
    // The envelope at cell centres: the lowest V over the curves of the 5x5 cells around.
    let gm = pr.g * dx;
    let mut env = vec![0.0; n];
    for j in 0..full {
        for i in 0..full {
            let x = [i as f64 + 0.5, j as f64 + 0.5];
            let mut best = f64::INFINITY;
            for b in j.saturating_sub(2)..(j + 3).min(full) {
                for a in i.saturating_sub(2)..(i + 3).min(full) {
                    for &(p, zp) in &pts[b * full + a] {
                        let dd = ((p[0] - x[0]).powi(2) + (p[1] - x[1]).powi(2)).sqrt();
                        best = best.min(zp + gm * dd);
                    }
                }
            }
            env[j * full + i] = if best.is_finite() { best } else { elev[j * full + i] };
        }
    }
    // Put back the large scale: a Gaussian blur of elevation less envelope.
    let r = (3.0 * pr.sigma).ceil() as i64;
    let kern: Vec<f64> = (-r..=r).map(|t| (-(t * t) as f64 / (2.0 * pr.sigma * pr.sigma)).exp()).collect();
    let ks: f64 = kern.iter().sum();
    let diff: Vec<f64> = (0..n).map(|k| elev[k] - env[k]).collect();
    let blur = |src: &[f64], horiz: bool| -> Vec<f64> {
        (0..n)
            .map(|k| {
                let (i, j) = ((k % full) as i64, (k / full) as i64);
                let mut acc = 0.0;
                for (t, w) in (-r..=r).zip(&kern) {
                    let (a, b) = if horiz {
                        ((i + t).clamp(0, full as i64 - 1), j)
                    } else {
                        (i, (j + t).clamp(0, full as i64 - 1))
                    };
                    acc += w * src[b as usize * full + a as usize];
                }
                acc / ks
            })
            .collect()
    };
    let u = blur(&blur(&diff, true), false);
    let h: Vec<f64> = (0..n).map(|k| env[k] + u[k]).collect();
    // Inner window.
    let inner: Vec<f64> = (0..side * side).map(|k| h[(k / side + M) * full + k % side + M]).collect();
    let (mut bad, mut tot) = (0usize, 0usize);
    let mut rms = 0.0;
    for k in 0..n {
        let (i, j) = (k % full, k / full);
        if i < M || j < M || i >= M + side || j >= M + side {
            continue;
        }
        rms += diff[k] * diff[k];
        if recv[k] != usize::MAX {
            tot += 1;
            if h[k] <= h[recv[k]] {
                bad += 1;
            }
        }
    }
    if let Some(path) = img {
        let mut px = Vec::with_capacity(side * side);
        for j in 0..side {
            for i in 0..side {
                let e = |a: usize, b: usize| inner[b.clamp(0, side - 1) * side + a.clamp(0, side - 1)];
                let gx = (e(i + 1, j) - e(i.saturating_sub(1), j)) / (2.0 * dx);
                let gy = (e(i, j + 1) - e(i, j.saturating_sub(1))) / (2.0 * dx);
                let nn = [-gx, -gy, 1.0];
                let l = [-0.5, -0.5, std::f64::consts::FRAC_1_SQRT_2];
                let v = (nn[0] * l[0] + nn[1] * l[1] + nn[2] * l[2]) / (nn[0] * nn[0] + nn[1] * nn[1] + 1.0).sqrt();
                px.push((v.clamp(0.0, 1.0) * 235.0 + 20.0) as u8);
            }
        }
        let mut out = format!("P5 {side} {side} 255\n").into_bytes();
        out.extend(px);
        std::fs::write(path, out).unwrap();
    }
    let rms = (rms / (side * side) as f64).sqrt();
    Some((relief::measure(&inner, side, side, dx, dy), bad as f64 / tot.max(1) as f64, rms))
}

fn proto(seed: u64, pr: Proto, img: Option<&str>) {
    let refs: Vec<Entry> =
        std::fs::read_to_string(REF_PATH).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let g = Global::generate(seed);
    header();
    for e in refs.iter().filter(|e| e.kind == "young_range") {
        row(&e.kind, &format!("real {}", e.name), &e.stats);
    }
    let mut first = true;
    for (kind, c) in places(&g) {
        if kind != "young_range" {
            continue;
        }
        let Some((s, bad, rms)) = proto_window(&g, c, 11, 1024, pr, if first { img } else { None }) else {
            eprintln!("  cell {c}: window crosses a face edge, skipped");
            continue;
        };
        first = false;
        row(kind, &format!("proto {seed} cell {c}"), &s);
        eprintln!("  not above receiver {:.3}, rms elev - envelope {:.0} m", bad, rms);
    }
}

/// A hillshade (sun from the north-west at 45°) with closed hollows (filled more than 2 m)
/// tinted orange, as a PPM: for reports, real and generated side by side.
fn hollow_shade(h: &[f64], side: usize, dx: f64, path: &str) -> f64 {
    let hol = relief::hollows(h, side, side, 2.0);
    let mut out = format!("P6 {side} {side} 255\n").into_bytes();
    for j in 0..side {
        for i in 0..side {
            let e = |a: usize, b: usize| h[b.clamp(0, side - 1) * side + a.clamp(0, side - 1)];
            let gx = (e(i + 1, j) - e(i.saturating_sub(1), j)) / (2.0 * dx);
            let gy = (e(i, j + 1) - e(i, j.saturating_sub(1))) / (2.0 * dx);
            let l = [-0.5, -0.5, std::f64::consts::FRAC_1_SQRT_2];
            let v = (-gx * l[0] - gy * l[1] + l[2]) / (gx * gx + gy * gy + 1.0).sqrt();
            let g = v.clamp(0.0, 1.0) * 235.0 + 20.0;
            let px = if hol[j * side + i] {
                // Orange #f47230 over the shade.
                [0.45 * g + 0.55 * 244.0, 0.45 * g + 0.55 * 114.0, 0.45 * g + 0.55 * 48.0]
            } else {
                [g, g, g]
            };
            out.extend(px.map(|c| c as u8));
        }
    }
    std::fs::write(path, out).unwrap();
    hol.iter().filter(|&&b| b).count() as f64 / hol.len() as f64
}

fn hollows_cmd(args: &[String]) {
    if args[2] == "real" {
        let p = std::path::Path::new(".dem-cache").join(&args[3]);
        let meta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(p.with_extension("json")).unwrap()).unwrap();
        let size = meta["size"].as_u64().unwrap() as usize;
        let sp = meta["spacing_m"].as_f64().unwrap();
        let bytes = std::fs::read(p.with_extension("f32")).unwrap();
        let h: Vec<f64> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64).collect();
        let share = hollow_shade(&h, size, sp, &args[4]);
        println!("{} {size} px, {sp:.1} m: {share:.3} in hollows", args[3]);
        return;
    }
    let seed: u64 = args[2].parse().unwrap();
    let c: usize = args[3].parse().unwrap();
    let g = Global::generate(seed);
    let level: u8 = std::env::var("HOLLOW_LEVEL").ok().and_then(|s| s.parse().ok()).unwrap_or(11);
    let side: usize = std::env::var("HOLLOW_SIDE").ok().and_then(|s| s.parse().ok()).unwrap_or(1024);
    let cell = cube::cell_at(0, c);
    let s = 1i64 << level;
    let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
    let win = cascade::window(&g, cell.face, level, ci - side as i64 / 2, cj - side as i64 / 2, side, side);
    let d = |i: i64, j: i64| cube::Cell { face: cell.face, level, i: i as u32, j: j as u32 }.dir();
    let dx = linger_planet::det::dot(d(ci, cj), d(ci + 1, cj)).clamp(-1.0, 1.0).acos() * g.radius_m;
    let share = hollow_shade(&win.elev, side, dx, &args[4]);
    println!("seed {seed} cell {c} {side} px, {dx:.1} m: {share:.3} in hollows");
}

/// A real DEM resampled (bilinear) to `side` x `side` cells of spacing `dx` around its centre.
fn real_at(name: &str, side: usize, dx: f64) -> Option<Vec<f64>> {
    let p = std::path::Path::new(".dem-cache").join(name);
    let meta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(p.with_extension("json")).ok()?).ok()?;
    let size = meta["size"].as_u64()? as usize;
    let sp = meta["spacing_m"].as_f64()?;
    let bytes = std::fs::read(p.with_extension("f32")).ok()?;
    let h: Vec<f64> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64).collect();
    let half = size as f64 / 2.0;
    let mut out = Vec::with_capacity(side * side);
    for j in 0..side {
        for i in 0..side {
            let x = half + (i as f64 + 0.5 - side as f64 / 2.0) * dx / sp - 0.5;
            let y = half + (j as f64 + 0.5 - side as f64 / 2.0) * dx / sp - 0.5;
            if x < 0.0 || y < 0.0 || x >= (size - 1) as f64 || y >= (size - 1) as f64 {
                return None;
            }
            let (ix, iy) = (x as usize, y as usize);
            let (tx, ty) = (x - ix as f64, y - iy as f64);
            let e = |a: usize, b: usize| h[b * size + a];
            let top = e(ix, iy) + (e(ix + 1, iy) - e(ix, iy)) * tx;
            let bot = e(ix, iy + 1) + (e(ix + 1, iy + 1) - e(ix, iy + 1)) * tx;
            out.push(top + (bot - top) * ty);
        }
    }
    Some(out)
}

/// Hillshade with hollows in orange, as RGB rows, each cell drawn `up` x `up` pixels.
fn shade_rgb(h: &[f64], side: usize, dx: f64, up: usize) -> Vec<[u8; 3]> {
    let hol = relief::hollows(h, side, side, 2.0);
    let mut out = vec![[0u8; 3]; side * up * side * up];
    for j in 0..side {
        for i in 0..side {
            let e = |a: usize, b: usize| h[b.clamp(0, side - 1) * side + a.clamp(0, side - 1)];
            let gx = (e(i + 1, j) - e(i.saturating_sub(1), j)) / (2.0 * dx);
            let gy = (e(i, j + 1) - e(i, j.saturating_sub(1))) / (2.0 * dx);
            let l = [-0.5, -0.5, std::f64::consts::FRAC_1_SQRT_2];
            let v = (-gx * l[0] - gy * l[1] + l[2]) / (gx * gx + gy * gy + 1.0).sqrt();
            let g = v.clamp(0.0, 1.0) * 235.0 + 20.0;
            let px = if h[j * side + i] < 0.0 {
                [40.0, 60.0, 90.0]
            } else if hol[j * side + i] {
                [0.45 * g + 0.55 * 244.0, 0.45 * g + 0.55 * 114.0, 0.45 * g + 0.55 * 48.0]
            } else {
                [g, g, g]
            };
            for y in 0..up {
                for x in 0..up {
                    out[(j * up + y) * side * up + i * up + x] = px.map(|c| c as u8);
                }
            }
        }
    }
    out
}

fn erode_cmd(args: &[String]) {
    use linger_planet::erode;
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut pr = erode::Params::default();
    if let Ok(v) = std::env::var("ERODE") {
        let f: Vec<f64> = v.split_whitespace().map(|x| x.parse().unwrap()).collect();
        pr = erode::Params { k: f[0], m: f[1], u_per_m: f[2], fold: f[3], smax: f[4], dt: f[5], steps: f[6] as u32 };
    }
    eprintln!("{pr:?}");
    let g = Global::generate(seed);
    let cells: Vec<usize> = match args.get(3).and_then(|s| s.parse().ok()) {
        Some(c) => vec![c],
        None => places(&g).into_iter().filter(|(k, _)| *k == "young_range").map(|(_, c)| c).collect(),
    };
    let side = erode::SIDE;
    header();
    let mut panels: Vec<Vec<[u8; 3]>> = Vec::new();
    let mut dx0 = 0.0;
    for (n, &c) in cells.iter().enumerate() {
        let t = std::time::Instant::now();
        let w = erode::solve(&g, c, &pr);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        dx0 = w.dx;
        let before = cascade::window(&g, w.face, erode::LEVEL, w.i0, w.j0, side, side);
        row("young_range", &format!("cascade {seed} cell {c}"), &relief::measure(&before.elev, side, side, w.dx, w.dx));
        row("young_range", &format!("eroded {seed} cell {c}"), &relief::measure(&w.elev, side, side, w.dx, w.dx));
        let umax = w.uplift.iter().cloned().fold(0.0, f64::max);
        let hmax = w.elev.iter().cloned().fold(f64::MIN, f64::max);
        let mean = |v: &[f64]| {
            let k: Vec<f64> = (0..side * side)
                .filter(|k| (64..128).contains(&(k % side)) && (64..128).contains(&(k / side)))
                .map(|k| v[k])
                .collect();
            k.iter().sum::<f64>() / k.len() as f64
        };
        eprintln!(
            "  {ms:.0} ms, dx {:.0} m, uplift max {:.2} mm/yr, highest {hmax:.0} m, centre cell mean {:.0} m (level 0: {:.0} m)",
            w.dx,
            umax * 1e3,
            mean(&w.elev),
            g.elevation[c]
        );
        let steps_b = std::env::var("ERODE_B").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
        let (two, _, _) = erode2(&g, c, &pr, steps_b);
        row("young_range", &format!("two-stage {seed} cell {c}"), &relief::measure(&two, side, side, w.dx, w.dx));
        let deep = |h: &[f64], d: f64| {
            relief::hollows(h, side, side, d).iter().filter(|&&b| b).count() as f64 / (side * side) as f64
        };
        eprintln!(
            "  hollows deeper than 2 / 10 / 20 / 50 / 100 m: two-stage {:.3} {:.3} {:.3} {:.3} {:.3}",
            deep(&two, 2.0),
            deep(&two, 10.0),
            deep(&two, 20.0),
            deep(&two, 50.0),
            deep(&two, 100.0)
        );
        // The mean correction's likely effect: per level-0 cell, the eroded mean less level 0,
        // spread as a cubic B-spline over the cell centres and taken off; central cell measured.
        {
            let cell = cube::cell_at(0, c);
            let (ci, cj) = (cell.i as i64, cell.j as i64);
            let mut off = [[0.0; 3]; 3];
            for (b, row_) in off.iter_mut().enumerate() {
                for (a, o) in row_.iter_mut().enumerate() {
                    let mut m = 0.0;
                    for j in 0..64 {
                        for i in 0..64 {
                            m += two[(b * 64 + j) * side + a * 64 + i];
                        }
                    }
                    let k = cube::index(cube::wrap(cell.face, 0, ci - 1 + a as i64, cj - 1 + b as i64));
                    *o = m / 4096.0 - g.elevation[k];
                }
            }
            let o = |a: i64, b: i64| off[b.clamp(0, 2) as usize][a.clamp(0, 2) as usize];
            let bs = |t: f64| {
                let s = 1.0 - t;
                [
                    s * s * s / 6.0,
                    (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
                    (-3.0 * t * t * t + 3.0 * t * t + 3.0 * t + 1.0) / 6.0,
                    t * t * t / 6.0,
                ]
            };
            let mut cen = Vec::with_capacity(64 * 64);
            for j in 64..128 {
                for i in 64..128 {
                    let (x, y) = ((i as f64 + 0.5) / 64.0 - 0.5, (j as f64 + 0.5) / 64.0 - 0.5);
                    let (qx, qy) = (x.floor(), y.floor());
                    let (wx, wy) = (bs(x - qx), bs(y - qy));
                    let mut v = 0.0;
                    for (dj, wj) in wy.iter().enumerate() {
                        for (di, wi) in wx.iter().enumerate() {
                            v += wi * wj * o(qx as i64 + di as i64 - 1, qy as i64 + dj as i64 - 1);
                        }
                    }
                    cen.push(two[j * side + i] - v);
                }
            }
            let raw: Vec<f64> = (0..4096).map(|q| two[(64 + q / 64) * side + 64 + q % 64]).collect();
            let hol = |h: &[f64]| relief::hollows(h, 64, 64, 2.0).iter().filter(|&&b| b).count() as f64 / 4096.0;
            eprintln!(
                "  offsets (eroded mean - level 0) {:.0?}; centre hollows raw {:.3}, corrected {:.3}",
                off,
                hol(&raw),
                hol(&cen)
            );
        }
        if n == 0 {
            panels.push(shade_rgb(&two, side, w.dx, 2));
            panels.push(shade_rgb(&before.elev, side, w.dx, 2));
            panels.push(shade_rgb(&w.elev, side, w.dx, 2));
        }
    }
    let refs = ["bernese_alps", "annapurna", "southern_alps", "taiwan"];
    for name in refs {
        if let Some(h) = real_at(&format!("{name}_z7"), side, dx0) {
            row("young_range", &format!("real {name}"), &relief::measure(&h, side, side, dx0, dx0));
            let deep = |d: f64| {
                relief::hollows(&h, side, side, d).iter().filter(|&&b| b).count() as f64 / (side * side) as f64
            };
            eprintln!(
                "  hollows deeper than 2 / 10 / 20 / 50 / 100 m: {:.3} {:.3} {:.3} {:.3} {:.3}",
                deep(2.0),
                deep(10.0),
                deep(20.0),
                deep(50.0),
                deep(100.0)
            );
            if name == "annapurna" {
                panels.push(shade_rgb(&h, side, dx0, 2));
            }
        }
    }
    if let Ok(path) = std::env::var("ERODE_IMG") {
        let (pw, gap) = (side * 2, 8);
        let width = panels.len() * pw + (panels.len() - 1) * gap;
        let mut out = format!("P6 {width} {pw} 255\n").into_bytes();
        for y in 0..pw {
            for (k, p) in panels.iter().enumerate() {
                if k > 0 {
                    out.extend(std::iter::repeat_n(255u8, gap * 3));
                }
                for x in 0..pw {
                    out.extend(p[y * pw + x]);
                }
            }
        }
        std::fs::write(&path, out).unwrap();
        eprintln!("wrote {path}: cascade today, eroded, real Annapurna (same spacing; hollows orange)");
    }
}

/// Two stages (0026 step 2 prototype): windows of level-0 cells solved at level 3 and blended,
/// then windows of level-3 cells solved at level 6 from that surface and blended, over the same
/// 192 x 192 region `erode` solves in one window.
fn erode2(g: &Global, c: usize, pr: &linger_planet::erode::Params, steps_b: u32) -> (Vec<f64>, f64, f64) {
    use linger_planet::erode::{self, Window};
    use std::collections::HashMap;
    use std::rc::Rc;
    let cell = cube::cell_at(0, c);
    let (face, ci, cj) = (cell.face, cell.i as i64, cell.j as i64);
    let t = std::time::Instant::now();
    // Stage A: level-0 windows at level 3, blended over the level-3 rect stage B reads.
    let mut a_cache: HashMap<(i64, i64), Rc<Window>> = HashMap::new();
    let elev0 = |f: u8, i: i64, j: i64| -> f64 {
        let s = 8.0;
        let (x, y) = ((i as f64 + 0.5) / s - 0.5, (j as f64 + 0.5) / s - 0.5);
        let (qx, qy) = (x.floor(), y.floor());
        let (tx, ty) = (x - qx, y - qy);
        let e = |di: i64, dj: i64| g.elevation[cube::index(cube::wrap(f, 0, qx as i64 + di, qy as i64 + dj))];
        let top = e(0, 0) + (e(1, 0) - e(0, 0)) * tx;
        let bot = e(0, 1) + (e(1, 1) - e(0, 1)) * tx;
        top + (bot - top) * ty
    };
    let (a0i, a0j, aw) = ((ci - 1) * 8 - 5, (cj - 1) * 8 - 5, 34usize);
    let ka: f64 = std::env::var("ERODE_KA").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let pra = linger_planet::erode::Params { k: pr.k * ka, ..*pr };
    let pr_a = &pra;
    let a = erode::blend(3, a0i, a0j, aw, aw, &mut |qi, qj| {
        a_cache
            .entry((qi, qj))
            .or_insert_with(|| Rc::new(erode::solve_at(g, pr_a, face, 0, qi, qj, 3, pr.steps, false, &elev0)))
            .clone()
    });
    let ta = t.elapsed().as_secs_f64();
    // Stage B: level-3 windows at level 6, starting from stage A interpolated.
    let a_at = |i: i64, j: i64| a[(j - a0j) as usize * aw + (i - a0i) as usize];
    // Cubic B-spline of stage A: the cap stage B cuts into, smooth so ridges left at it show
    // no facets along the level-3 lattice.
    let init_b = |_f: u8, i: i64, j: i64| -> f64 {
        let (x, y) = ((i as f64 + 0.5) / 8.0 - 0.5, (j as f64 + 0.5) / 8.0 - 0.5);
        let (qx, qy) = (x.floor() as i64, y.floor() as i64);
        let (tx, ty) = (x - qx as f64, y - qy as f64);
        let b = |t: f64| {
            let s = 1.0 - t;
            [
                s * s * s / 6.0,
                (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
                (-3.0 * t * t * t + 3.0 * t * t + 3.0 * t + 1.0) / 6.0,
                t * t * t / 6.0,
            ]
        };
        let (wx, wy) = (b(tx), b(ty));
        let mut v = 0.0;
        for (dj, wj) in wy.iter().enumerate() {
            for (di, wi) in wx.iter().enumerate() {
                v += wi * wj * a_at(qx + di as i64 - 1, qy + dj as i64 - 1);
            }
        }
        v
    };
    let mut b_cache: HashMap<(i64, i64), Rc<Window>> = HashMap::new();
    let side = erode::SIDE;
    // Blended over the region and one level-3 cell around it, then filled per level-3 cell over
    // its 3x3 neighbourhood, keeping the centre.
    let (r0i, r0j, rw) = ((ci - 1) * 64 - 8, (cj - 1) * 64 - 8, side + 16);
    let use_min = std::env::var("ERODE_BLEND").is_err();
    // Stage A alone, at level 6, for comparison.
    let a6: Vec<f64> = (0..side * side)
        .map(|q| init_b(face, (ci - 1) * 64 + (q % side) as i64, (cj - 1) * 64 + (q / side) as i64))
        .collect();
    let mut get = |qi: i64, qj: i64| {
        b_cache
            .entry((qi, qj))
            .or_insert_with(|| Rc::new(erode::solve_at(g, pr, face, 3, qi, qj, 3, steps_b, use_min, &init_b)))
            .clone()
    };
    let own: Vec<f64> = (0..side * side)
        .map(|q| {
            let (i, j) = ((ci - 1) * 64 + (q % side) as i64, (cj - 1) * 64 + (q / side) as i64);
            let w = get(i.div_euclid(8), j.div_euclid(8));
            w.elev[(j - w.j0) as usize * 24 + (i - w.i0) as usize]
        })
        .collect();
    row("young_range", "B own window only", &relief::measure(&own, side, side, 1386.9, 1386.9));
    row("young_range", "stage A at level 6", &relief::measure(&a6, side, side, 1386.9, 1386.9));
    let bl = if use_min {
        erode::combine_min(3, r0i, r0j, rw, rw, &mut get)
    } else {
        erode::blend(3, r0i, r0j, rw, rw, &mut get)
    };
    let deep = |h: &[f64], d: f64| {
        relief::hollows(h, side, side, d).iter().filter(|&&b| b).count() as f64 / (side * side) as f64
    };
    eprintln!("  stage A alone at level 6: hollows >2 m {:.3}, >20 m {:.3}", deep(&a6, 2.0), deep(&a6, 20.0));
    let mut out = vec![0.0; side * side];
    let fill_on = std::env::var("ERODE_FILL").is_ok();
    for pj in 0..side / 8 {
        for pi in 0..side / 8 {
            let mut win = vec![0.0; 24 * 24];
            for j in 0..24 {
                for i in 0..24 {
                    win[j * 24 + i] = bl[(pj * 8 + j) * rw + pi * 8 + i];
                }
            }
            let f = if fill_on { erode::fill(&win, 24) } else { win };
            for j in 0..8 {
                for i in 0..8 {
                    out[(pj * 8 + j) * side + pi * 8 + i] = f[(j + 8) * 24 + i + 8];
                }
            }
        }
    }
    let tb = t.elapsed().as_secs_f64() - ta;
    eprintln!(
        "  stage A {} windows {:.0} ms, stage B {} windows {:.0} ms",
        a_cache.len(),
        ta * 1e3,
        b_cache.len(),
        tb * 1e3
    );
    match std::env::var("ERODE_SHOW").as_deref() {
        Ok("a") => (a6, ta, tb),
        Ok("own") => (own, ta, tb),
        _ => (out, ta, tb),
    }
}

fn valley_cmd(args: &[String]) {
    use linger_planet::valley;
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut pr = valley::Params::default();
    if let Ok(v) = std::env::var("VALLEY") {
        let f: Vec<f64> = v.split_whitespace().map(|x| x.parse().unwrap()).collect();
        pr = valley::Params {
            raise: f[0],
            cut: f[1],
            fill0: f[2],
            fill_max: f[3],
            exit0: f[4],
            top0: f[5],
            min_slope: f[6],
            power: f[7],
        };
    }
    eprintln!("{pr:?}");
    let env = |k: &str, d: usize| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (level, side) = (env("VALLEY_LEVEL", 11) as u8, env("VALLEY_SIDE", 1024));
    let refs: Vec<Entry> =
        std::fs::read_to_string(REF_PATH).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let g = Global::generate(seed);
    let cells: Vec<(&str, usize)> = match args.get(3).and_then(|s| s.parse().ok()) {
        Some(c) => vec![("young_range", c)],
        None => places(&g).into_iter().filter(|(k, _)| *k == "young_range").collect(),
    };
    header();
    for e in refs.iter().filter(|e| e.kind == "young_range") {
        row(&e.kind, &format!("real {}", e.name), &e.stats);
    }
    let mut panels: Vec<Vec<[u8; 3]>> = Vec::new();
    let ps = 768.min(side);
    let crop = |h: &[f64]| -> Vec<f64> {
        let o = (side - ps) / 2;
        (0..ps * ps).map(|k| h[(k / ps + o) * side + k % ps + o]).collect()
    };
    let mut dx0 = 0.0;
    for (kind, c) in cells {
        let cell = cube::cell_at(0, c);
        let s = 1i64 << level;
        let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
        let (i0, j0) = (ci - side as i64 / 2, cj - side as i64 / 2);
        let nf = cube::cells_per_edge(level) as i64;
        let far = 12 * s;
        if i0 < far || j0 < far || i0 + side as i64 + far > nf || j0 + side as i64 + far > nf {
            eprintln!("  cell {c}: too near a face edge for the prototype, skipped");
            continue;
        }
        let t = std::time::Instant::now();
        let (levels, reports) = valley::build(&g, &pr, cell.face, level, i0, j0, side);
        let secs = t.elapsed().as_secs_f64();
        let last = levels.last().unwrap();
        let h = valley::window_of(last, i0, j0, side);
        let dx = last.cell_m;
        dx0 = dx;
        let before = cascade::window(&g, cell.face, level, i0, j0, side, side);
        row(kind, &format!("cascade {seed} cell {c}"), &relief::measure(&before.elev, side, side, dx, dx));
        row(kind, &format!("valley {seed} cell {c}"), &relief::measure(&h, side, side, dx, dx));
        eprintln!(
            "  {secs:.1} s; level-0 mean {:.0} m, uplift {:.0} m, roughness {:.0} m",
            g.elevation[c], g.uplift[c], g.roughness[c]
        );
        for r in &reports {
            eprintln!(
                "  level {:2}: edge weight {:8.3} (at low bound {:.3}, high {:.3}), fill {:6.0} m, blocks shifted {:.3} (max {:.0} m), not above receiver {:.3}, flat entries {:.3}, mean error {:.1e} m",
                r.level,
                r.lam_p50,
                r.at_min,
                r.at_max,
                r.fill_p50,
                r.lifted,
                r.lift_max,
                r.not_above,
                r.flat,
                r.mean_err
            );
        }
        // Steps between neighbours along a row, by the coarsest level whose cell line runs
        // between them, split into pairs joined by flow and pairs on a divide.
        let lw = last.grid.w as i64;
        let ix = |i: i64, j: i64| ((j - last.grid.j0) * lw + i - last.grid.i0) as usize;
        let mut by: Vec<[Vec<f64>; 2]> = (0..=level as usize).map(|_| [Vec::new(), Vec::new()]).collect();
        for k in (0..side * side).filter(|k| k % side + 1 < side) {
            let (i, j) = (i0 + (k % side) as i64, j0 + (k / side) as i64);
            let (a, b) = (last.grid.drain[ix(i, j)], last.grid.drain[ix(i + 1, j)]);
            // Directions: 0 east, 1 west.
            let joined = (river::drains(a) && river::out_dir(a) == 0) || (river::drains(b) && river::out_dir(b) == 1);
            let line = level as usize - ((i + 1).trailing_zeros() as usize).min(level as usize);
            by[line][usize::from(!joined)].push((h[k + 1] - h[k]).abs());
        }
        eprintln!(
            "  steps between neighbours (m) by the coarsest cell line between them: joined by flow | on a divide"
        );
        for (line, sets) in by.iter_mut().enumerate() {
            let mut out = format!("    level {line:2} line:");
            for set in sets.iter_mut() {
                if set.is_empty() {
                    out += "       none            |";
                    continue;
                }
                set.sort_by(f64::total_cmp);
                let p = |q: f64| set[((set.len() - 1) as f64 * q) as usize];
                out += &format!(" n {:6} p50 {:5.0} p90 {:5.0} |", set.len(), p(0.5), p(0.9));
            }
            eprintln!("{out}");
        }
        let deep =
            |d: f64| relief::hollows(&h, side, side, d).iter().filter(|&&b| b).count() as f64 / (side * side) as f64;
        eprintln!("  hollows deeper than 2 / 10 / 50 m: {:.3} {:.3} {:.3}", deep(2.0), deep(10.0), deep(50.0));
        if panels.is_empty() {
            panels.push(shade_rgb(&crop(&h), ps, dx, 1));
            panels.push(shade_rgb(&crop(&before.elev), ps, dx, 1));
        }
    }
    if let Ok(path) = std::env::var("VALLEY_IMG") {
        let name = std::env::var("VALLEY_REAL").unwrap_or("annapurna".into());
        if let Some(h) = real_at(&name, ps, dx0) {
            panels.push(shade_rgb(&h, ps, dx0, 1));
        }
        let gap = 8;
        let width = panels.len() * ps + (panels.len() - 1) * gap;
        let mut out = format!("P6 {width} {ps} 255\n").into_bytes();
        for y in 0..ps {
            for (k, p) in panels.iter().enumerate() {
                if k > 0 {
                    out.extend(std::iter::repeat_n(255u8, gap * 3));
                }
                for x in 0..ps {
                    out.extend(p[y * ps + x]);
                }
            }
        }
        std::fs::write(&path, out).unwrap();
        eprintln!("wrote {path}: valley, cascade today, real {name} (same spacing; hollows orange)");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("dem") => {
            header();
            dem()
        }
        Some("img") => {
            let seed = args[2].parse().unwrap();
            let g = Global::generate(seed);
            let c = args[3].parse().unwrap();
            let level = args[4].parse().unwrap();
            image(&g, c, level, 1024, &args[5]);
        }
        Some("chan") => channels(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1)),
        Some("proto") => {
            let a = |k: usize, d: f64| args.get(k).and_then(|s| s.parse().ok()).unwrap_or(d);
            let pr = Proto { ks: a(3, 0.15), theta: a(4, 0.45), smax: a(5, 1.0), g: a(6, 0.7), sigma: a(7, 4.0) };
            let img = std::env::var("PROTO_IMG").ok();
            proto(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1), pr, img.as_deref())
        }
        Some("hollows") => hollows_cmd(&args),
        Some("erode") => erode_cmd(&args),
        Some("valley") => valley_cmd(&args),
        Some("grid") if args.get(2).is_some_and(|a| a == "real") => grid_real(),
        Some("grid") => grid_cmd(&args),
        Some("drain") if args.get(2).is_some_and(|a| a == "real") => drain_real(),
        Some("drain") => drain_cmd(&args),
        Some("cross") => cross_cmd(&args),
        Some("gen") => generated(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1)),
        _ => eprintln!("usage: relief dem | relief gen [seed]"),
    }
}

/// Land places for the grid probe: the kinds `places` picks, then land cells spread by hash.
fn grid_places(g: &Global, extra: usize) -> Vec<usize> {
    let mut out: Vec<usize> = places(g).into_iter().map(|p| p.1).collect();
    let land: Vec<usize> = (0..g.n).filter(|&c| g.elevation[c] > 0.0).collect();
    let mut k = 0i64;
    while out.len() < 12 + extra && k < 10_000 {
        let c = land[(linger_planet::det::hash(g.seed, 0x6121, k, 0, 0, 0) % land.len() as u64) as usize];
        if out.iter().all(|&o| linger_planet::det::dot(g.dir[o], g.dir[c]) < 0.99) {
            out.push(c);
        }
        k += 1;
    }
    out
}

fn lat_lon(d: [f64; 3]) -> (f64, f64) {
    (d[1].clamp(-1.0, 1.0).asin().to_degrees(), (-d[2]).atan2(d[0]).to_degrees())
}

/// M2.5 rung 1, "No grid. No straight line, square or block edge shows in the relief at any zoom
/// or altitude", as numbers: at each level, windows around land places measured for lattice
/// seams (steps across power-of-two block lines against other lines) and axis bias (steep ground
/// facing along a lattice axis). The lines are real ground's own readings at this window size
/// (`relief grid real`, 2,320 windows of ten regions, 2026-12-19): with no lattice, a window's
/// seam reads 1.014 at the median, 1.064 at p90, 1.136 at p99; its axis 1.029, 1.141, 1.489;
/// and the seam at each block size, averaged over windows, 0.99 to 1.00. A level fails when
///
/// Seams are read only at block sizes that are block edges at the level (2 to 2^level cells).
///
/// - the seam at any block size, averaged over the places, passes SEAM_MEAN (a seam that is
///   there everywhere, however faint: real 1.00, the cascade before decision 0031 1.5 to 1.9);
/// - the median place passes real ground's p90 (SEAM_MED, AXIS_MED);
/// - the worst place passes real ground's p99 (SEAM_MAX, AXIS_MAX).
fn grid_cmd(args: &[String]) {
    const SEAM_MEAN: f64 = 1.05;
    const SEAM_MED: f64 = 1.064;
    const SEAM_MAX: f64 = 1.136;
    const AXIS_MED: f64 = 1.141;
    const AXIS_MAX: f64 = 1.489;
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(7);
    let levels: Vec<u8> = args
        .get(3)
        .map(|s| s.split(',').map(|x| x.parse().unwrap()).collect())
        .unwrap_or_else(|| vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18]);
    let worst_n: usize = std::env::var("GRID_WORST").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let g = Global::generate(seed);
    let pl = grid_places(&g, 4);
    println!(
        "seed {seed}: {} land places; pass when every block size's mean seam < {SEAM_MEAN}, the median place's \
         seam < {SEAM_MED} and axis < {AXIS_MED}, the worst place's seam < {SEAM_MAX} and axis < {AXIS_MAX}",
        pl.len()
    );
    println!(
        "{:>5} {:>8} {:>6} {:>6} {:>6} {:>6} {:>6}  {:30} worst place",
        "level", "cell_m", "seam50", "seamX", "axis50", "axisX", "meanX", "mean seam by block size 2, 4, .."
    );
    let mut fails = Vec::new();
    for &level in &levels {
        let side: usize = match level {
            0 => 64,
            1 => 128,
            _ => 192,
        };
        let t = std::time::Instant::now();
        let mut rows: Vec<(f64, f64, usize)> = Vec::new();
        let mut per: Vec<Vec<f64>> = Vec::new();
        for &c in &pl {
            let cell = cube::cell_at(0, c);
            let s = 1i64 << level;
            let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
            // Aligned to 64 cells, so the seam lines are the lattice's block lines.
            let (i0, j0) = ((ci - side as i64 / 2) & !63, (cj - side as i64 / 2) & !63);
            let win = cascade::window(&g, cell.face, level, i0, j0, side, side);
            let d = |i: i64, j: i64| cube::Cell { face: cell.face, level, i: i as u32, j: j as u32 }.dir();
            let ang = |a: [f64; 3], b: [f64; 3]| linger_planet::det::dot(a, b).clamp(-1.0, 1.0).acos();
            let dx = ang(d(ci, cj), d(ci + 1, cj)) * g.radius_m;
            let dy = ang(d(ci, cj), d(ci, cj + 1)) * g.radius_m;
            // Sea floor is not relief the player reads; measure land only, sea set to 0.
            let h: Vec<f64> = win.elev.iter().map(|&e| e.max(0.0)).collect();
            let st = relief::grid_measure(&h, side, side, dx, dy);
            // Only block sizes up to 2^level cells are block edges at this level (a level-0
            // cell's edge is a line every 2^level cells); wider ones read noise.
            let real: Vec<f64> = st.2.iter().copied().take(level as usize).collect();
            let seam = real.iter().copied().filter(|r| r.is_finite()).fold(1.0, f64::max);
            rows.push((seam, st.1, c));
            for (k, &r) in real.iter().enumerate() {
                if per.len() <= k {
                    per.push(Vec::new());
                }
                if r.is_finite() {
                    per[k].push(r);
                }
            }
        }
        let means: Vec<f64> = per.iter().map(|v| v.iter().sum::<f64>() / v.len().max(1) as f64).collect();
        let mean_x = means.iter().copied().fold(0.0, f64::max);
        let med = |k: usize| {
            let mut v: Vec<f64> = rows.iter().map(|r| if k == 0 { r.0 } else { r.1 }).collect();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let sx = rows.iter().map(|r| r.0).fold(0.0, f64::max);
        let ax = rows.iter().map(|r| r.1).fold(0.0, f64::max);
        let score = |r: &(f64, f64, usize)| (r.0 / SEAM_MAX).max(r.1 / AXIS_MAX);
        let worst = rows.iter().max_by(|a, b| score(a).total_cmp(&score(b))).unwrap();
        let (la, lo) = lat_lon(g.dir[worst.2]);
        let cell_m = g.radius_m * (std::f64::consts::FRAC_PI_2 / cube::cells_per_edge(level) as f64);
        let means_s: Vec<String> = means.iter().map(|m| format!("{m:.3}")).collect();
        println!(
            "{level:>5} {cell_m:>8.0} {:>6.3} {sx:>6.3} {:>6.3} {ax:>6.3} {mean_x:>6.3}  {:30} {la:.2},{lo:.2}  ({:.1} s)",
            med(0),
            med(1),
            means_s.join(" "),
            t.elapsed().as_secs_f64()
        );
        if worst_n > 0 {
            let mut r = rows.clone();
            r.sort_by(|a, b| score(b).total_cmp(&score(a)));
            for x in r.iter().take(worst_n) {
                let (la, lo) = lat_lon(g.dir[x.2]);
                println!("        seam {:.3} axis {:.3} at {la:.2},{lo:.2}", x.0, x.1);
            }
        }
        if mean_x >= SEAM_MEAN || med(0) >= SEAM_MED || med(1) >= AXIS_MED || sx >= SEAM_MAX || ax >= AXIS_MAX {
            fails.push(level);
        }
    }
    println!("{}", if fails.is_empty() { "PASS".to_string() } else { format!("FAIL at levels {fails:?}") });
}

/// The grid probe's own noise: `grid_measure` on real elevation (.dem-cache, or DEM_DIR) cut into
/// windows of the probe's size (192 cells) at every offset of a 64-cell step. Real ground has no
/// lattice, so the spread of seam and axis here is what the probe reads on ground with no grid.
fn grid_real() {
    let dir = std::env::var("DEM_DIR").unwrap_or_else(|_| ".dem-cache".into());
    let side = 192usize;
    let (mut seams, mut axes) = (Vec::new(), Vec::new());
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .expect("DEM_DIR or .dem-cache")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    for p in names {
        let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let size = meta["size"].as_u64().unwrap() as usize;
        let sp = meta["spacing_m"].as_f64().unwrap();
        let bytes = std::fs::read(p.with_extension("f32")).unwrap();
        let h: Vec<f64> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64).collect();
        let (mut ws, mut wa) = (Vec::new(), Vec::new());
        let mut j0 = 0;
        while j0 + side <= size {
            let mut i0 = 0;
            while i0 + side <= size {
                let win: Vec<f64> = (0..side)
                    .flat_map(|j| (0..side).map(move |i| (i, j)))
                    .map(|(i, j)| h[(j0 + j) * size + i0 + i].max(0.0))
                    .collect();
                let (s, a, _) = relief::grid_measure(&win, side, side, sp, sp);
                ws.push(s);
                wa.push(a);
                i0 += 64;
            }
            j0 += 64;
        }
        let q = |v: &mut Vec<f64>, f: f64| {
            v.sort_by(f64::total_cmp);
            v[((v.len() - 1) as f64 * f) as usize]
        };
        println!(
            "{:24} {:4} windows  seam p50 {:.3} p90 {:.3} max {:.3}   axis p50 {:.3} p90 {:.3} max {:.3}",
            p.file_stem().unwrap().to_string_lossy(),
            ws.len(),
            q(&mut ws, 0.5),
            q(&mut ws, 0.9),
            q(&mut ws, 1.0),
            q(&mut wa, 0.5),
            q(&mut wa, 0.9),
            q(&mut wa, 1.0)
        );
        seams.extend(ws);
        axes.extend(wa);
    }
    let q = |v: &mut Vec<f64>, f: f64| {
        v.sort_by(f64::total_cmp);
        v[((v.len() - 1) as f64 * f) as usize]
    };
    println!(
        "all {} windows: seam p50 {:.3} p90 {:.3} p99 {:.3} max {:.3}; axis p50 {:.3} p90 {:.3} p99 {:.3} max {:.3}",
        seams.len(),
        q(&mut seams, 0.5),
        q(&mut seams, 0.9),
        q(&mut seams, 0.99),
        q(&mut seams, 1.0),
        q(&mut axes, 0.5),
        q(&mut axes, 0.9),
        q(&mut axes, 0.99),
        q(&mut axes, 1.0)
    );
}

/// Closed hollows count from this depth (m), as the `pits` statistic does, or from DRAIN_REL
/// times the cell size where that is deeper (a hollow's walls steep enough to see).
const DRAIN_DEPTH: f64 = 2.0;

fn drain_depth(cell_m: f64) -> f64 {
    let rel: f64 = std::env::var("DRAIN_REL").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    DRAIN_DEPTH.max(rel * cell_m)
}

fn quant(v: &[f64], f: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * f).round() as usize]
}

/// M2.5 rung 2, "Valleys join and lead downhill to the sea, and there are no fields of closed
/// hollows", as numbers: at each level, windows around the land places of the grid probe, sea
/// cells as outlets. Prints by level the share of land in hollows deeper than 2 m, the share of
/// land whose water ends in one (stranded), the largest single hollow and hollows per 1,000
/// cells, median and worst place. `relief drain real` gives the same on real ground.
/// DRAIN_WORST=n lists the n worst places by stranded share.
fn drain_cmd(args: &[String]) {
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(7);
    let levels: Vec<u8> = args
        .get(3)
        .map(|s| s.split(',').map(|x| x.parse().unwrap()).collect())
        .unwrap_or_else(|| (0..=14).chain([16, 18]).collect());
    let worst_n: usize = std::env::var("DRAIN_WORST").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let g = Global::generate(seed);
    let pl = grid_places(&g, 4);
    println!("seed {seed}: {} land places, hollows deeper than {DRAIN_DEPTH} m or DRAIN_REL x cell", pl.len());
    println!(
        "{:>5} {:>8} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7}  worst place",
        "level", "cell_m", "strd50", "strdX", "holl50", "hollX", "big50", "perk50"
    );
    for &level in &levels {
        let side: usize = match level {
            0 => 64,
            1 => 128,
            _ => 192,
        };
        let t = std::time::Instant::now();
        let mut rows: Vec<(relief::Drain, usize)> = Vec::new();
        for &c in &pl {
            let cell = cube::cell_at(0, c);
            let s = 1i64 << level;
            let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
            let (i0, j0) = (ci - side as i64 / 2, cj - side as i64 / 2);
            let win = cascade::window(&g, cell.face, level, i0, j0, side, side);
            let sea: Vec<bool> = win.drain.iter().map(|&d| d == 0).collect();
            if sea.iter().all(|&s| s) {
                continue;
            }
            let cell_m = g.radius_m * (std::f64::consts::FRAC_PI_2 / cube::cells_per_edge(level) as f64);
            rows.push((relief::drain_measure(&win.elev, &sea, side, side, drain_depth(cell_m)), c));
        }
        let col = |f: &dyn Fn(&relief::Drain) -> f64| rows.iter().map(|r| f(&r.0)).collect::<Vec<f64>>();
        let st = col(&|d| d.stranded);
        let ho = col(&|d| d.hollow);
        let worst = rows.iter().max_by(|a, b| a.0.stranded.total_cmp(&b.0.stranded)).unwrap();
        let (la, lo) = lat_lon(g.dir[worst.1]);
        let cell_m = g.radius_m * (std::f64::consts::FRAC_PI_2 / cube::cells_per_edge(level) as f64);
        println!(
            "{level:>5} {cell_m:>8.0} {:>7.3} {:>7.3} {:>7.3} {:>7.3} {:>7.3} {:>7.2}  {la:.2},{lo:.2}  ({:.1} s)",
            quant(&st, 0.5),
            quant(&st, 1.0),
            quant(&ho, 0.5),
            quant(&ho, 1.0),
            quant(&col(&|d| d.largest), 0.5),
            quant(&col(&|d| d.per_k), 0.5),
            t.elapsed().as_secs_f64()
        );
        if worst_n > 0 {
            let mut r = rows.clone();
            r.sort_by(|a, b| b.0.stranded.total_cmp(&a.0.stranded));
            for x in r.iter().take(worst_n) {
                let (la, lo) = lat_lon(g.dir[x.1]);
                println!(
                    "        stranded {:.3} hollow {:.3} largest {:.3} per k {:.2} at {la:.2},{lo:.2} (cell {})",
                    x.0.stranded, x.0.hollow, x.0.largest, x.0.per_k, x.1
                );
            }
        }
    }
}

/// The rung 2 measures on real ground (.dem-cache, or DEM_DIR): windows of 192 cells at every
/// 64-cell offset, at the DEM's own spacing and block means of 2 and 4 (z7 files) or 2 to 16 (30 m
/// files: the band between 30 m and 1 km, as true area means like the cascade's levels).
/// Ground at or below 0 m is taken as sea. Basin and range regions are listed apart: closed
/// basins are real there and arrive in M3.
fn drain_real() {
    let dir = std::env::var("DEM_DIR").unwrap_or_else(|_| ".dem-cache".into());
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .expect("DEM_DIR or .dem-cache")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    // (basin, spacing class) -> stranded, hollow
    let mut all: std::collections::BTreeMap<(bool, u32), (Vec<f64>, Vec<f64>)> = Default::default();
    for p in names {
        let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let size = meta["size"].as_u64().unwrap() as usize;
        let sp = meta["spacing_m"].as_f64().unwrap();
        let basin = meta["kind"].as_str().unwrap() == "basin_range";
        let bytes = std::fs::read(p.with_extension("f32")).unwrap();
        let h0: Vec<f64> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64).collect();
        let factors: &[usize] = if sp > 500.0 { &[1, 2, 4] } else { &[1, 2, 4, 8, 16] };
        for &f in factors {
            let s = size / f;
            let h: Vec<f64> = (0..s * s)
                .map(|k| {
                    let (i, j) = (k % s, k / s);
                    let mut a = 0.0;
                    for b in 0..f {
                        for q in 0..f {
                            a += h0[(j * f + b) * size + i * f + q];
                        }
                    }
                    a / (f * f) as f64
                })
                .collect();
            let side = 192.min(s);
            let (mut ws, mut wh) = (Vec::new(), Vec::new());
            let mut j0 = 0;
            while j0 + side <= s {
                let mut i0 = 0;
                while i0 + side <= s {
                    let win: Vec<f64> = (0..side * side).map(|k| h[(j0 + k / side) * s + i0 + k % side]).collect();
                    let sea: Vec<bool> = win.iter().map(|&e| e <= 0.0).collect();
                    if !sea.iter().all(|&x| x) {
                        let d = relief::drain_measure(&win, &sea, side, side, drain_depth(sp * f as f64));
                        ws.push(d.stranded);
                        wh.push(d.hollow);
                    }
                    i0 += 64;
                }
                j0 += 64;
            }
            let dx = sp * f as f64;
            println!(
                "{:16} {:>6.0} m {:3} windows  stranded p50 {:.3} max {:.3}  hollow p50 {:.3} max {:.3}",
                p.file_stem().unwrap().to_string_lossy(),
                dx,
                ws.len(),
                quant(&ws, 0.5),
                quant(&ws, 1.0),
                quant(&wh, 0.5),
                quant(&wh, 1.0)
            );
            let e = all.entry((basin, dx.log2().round() as u32)).or_default();
            e.0.extend(ws);
            e.1.extend(wh);
        }
    }
    for ((basin, l2), (s, h)) in &all {
        println!(
            "{} ~{:>6.0} m: {:4} windows  stranded p50 {:.3} p90 {:.3} max {:.3}  hollow p50 {:.3} p90 {:.3} max {:.3}",
            if *basin { "basin&range" } else { "other kinds" },
            2f64.powi(*l2 as i32),
            s.len(),
            quant(s, 0.5),
            quant(s, 0.9),
            quant(s, 1.0),
            quant(h, 0.5),
            quant(h, 0.9),
            quant(h, 1.0)
        );
    }
}

/// Decision 0033's lattice probe for the drainage tree: at level L, how often water crosses the
/// cell lines of level L - m (every 2^m cells) against lines offset by half a coarse cell, for m
/// 1 to 4, over the grid probe's land places. A nested tree crosses its coarser lines only where
/// a coarse channel leaves its cell, so the ratio sits well under 1; near 1 the lattice is out of
/// the tree.
fn cross_cmd(args: &[String]) {
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(7);
    let levels: Vec<u8> =
        args.get(3).map(|s| s.split(',').map(|x| x.parse().unwrap()).collect()).unwrap_or_else(|| vec![6, 9, 12]);
    let g = Global::generate(seed);
    let pl = grid_places(&g, 4);
    println!("seed {seed}: crossings on the lines of level L-m over crossings on lines offset half a cell");
    for &level in &levels {
        let side = 192usize;
        let n = cube::cells_per_edge(level) as i64;
        // [m][on/off] = (crossed, pairs)
        let mut tally = [[(0usize, 0usize); 2]; 5];
        for &c in &pl {
            let cell = cube::cell_at(0, c);
            let s = 1i64 << level;
            let (ci, cj) = (cell.i as i64 * s + s / 2, cell.j as i64 * s + s / 2);
            let (i0, j0) = ((ci - side as i64 / 2) & !63, (cj - side as i64 / 2) & !63);
            let win = cascade::window(&g, cell.face, level, i0, j0, side, side);
            let drains = |i: i64, j: i64| linger_planet::river::drains(win.drain[win.index(i, j)]);
            let out_to = |i: i64, j: i64| {
                let (di, dj) = linger_planet::river::STEP[linger_planet::river::out_dir(win.drain[win.index(i, j)])];
                (i + di, j + dj)
            };
            let on_face = |p: (i64, i64)| p.0 >= 0 && p.1 >= 0 && p.0 < n && p.1 < n;
            let mut pairs = Vec::new();
            for j in j0..j0 + side as i64 {
                for i in i0..i0 + side as i64 {
                    if i > i0 {
                        pairs.push(((i - 1, j), (i, j), i));
                    }
                    if j > j0 {
                        pairs.push(((i, j - 1), (i, j), j));
                    }
                }
            }
            for (a, b, line) in pairs {
                if !on_face(a) || !on_face(b) || !drains(a.0, a.1) || !drains(b.0, b.1) {
                    continue;
                }
                let crossed = out_to(a.0, a.1) == b || out_to(b.0, b.1) == a;
                for (m, t) in tally.iter_mut().enumerate().skip(1) {
                    let p = 1i64 << m;
                    let r = line.rem_euclid(p);
                    let slot = if r == 0 {
                        0
                    } else if r == p / 2 {
                        1
                    } else {
                        continue;
                    };
                    t[slot].0 += crossed as usize;
                    t[slot].1 += 1;
                }
            }
        }
        let share = |t: (usize, usize)| t.0 as f64 / t.1.max(1) as f64;
        let ratios: Vec<String> =
            (1..=4).map(|m| format!("m={m}: {:.3}", share(tally[m][0]) / share(tally[m][1]).max(1e-9))).collect();
        println!("level {level:>2}  {}", ratios.join("  "));
    }
}

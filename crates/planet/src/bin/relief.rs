//! Relief statistics of real and generated terrain (M1: mountain fronts and slope and drainage
//! statistics against real elevation data).
//!
//! relief dem              measure .dem-cache (scripts/dem_fetch.py), write docs/references/dem-stats.json
//! relief gen [seed]       measure generated windows of each kind and print them beside the references
//! relief img SEED CELL LEVEL OUT.pgm   a 1024 px hillshade around a level-0 cell
//! relief chan [seed]      Hack's exponent of the carried drainage network (decision 0025)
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
        Some("gen") => generated(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1)),
        _ => eprintln!("usage: relief dem | relief gen [seed]"),
    }
}

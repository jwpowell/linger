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
//! relief shade NAME SPAN_M PX OUT.ppm  a real region (.dem-cache/NAME) shaded as the map shades relief,
//!                         SPAN_M across at the centre, PX pixels, lit and exaggerated as the centre square
//!                         of a 2560 x 1440 map window (M2.5 rung 3: reference beside our ranges)
//! relief places [seed]   the land places the probes use, by kind, as lat lon for the map
//! relief site [seed]      where the game's site is on the baked planet, as lat,lon, and why
//! relief chan [seed]      Hack's exponent of the carried drainage network (decision 0025)
//! relief erode [seed [lat,lon]]  the erosion solve alone at ERODE_LEVEL (default the root; 6 is 1.2 km
//!                         cells): stage times, convergence, valley headings, heights and slopes; writes
//!                         ERODE_OUT (default captures/erode/sSEED_lLEVEL) _face.ppm (the face with most
//!                         land) and _1600km.ppm, _400km.ppm, _90km.ppm sheets around lat,lon (default the
//!                         highest land), shaded as the map
//! relief region [seed [lat,lon]]  M3's region alone on the baked planet: the nest of solved windows
//!                         around lat,lon (default the site), REGION_CELLS cells a side (default 4096)
//!                         down to REGION_LEVEL (default 11, 38 m cells); prints each level's time and
//!                         how it agrees with the bake and with the level above; writes REGION_OUT
//!                         (default captures/region/sSEED) _lN.ppm (1024 cells of level N at the
//!                         middle), _edgeN.ppm (across the edge of level N's window) and _edgeN_above.ppm
//!                         (that edge at level N - 1), shaded as the map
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
        .filter(|p| !p.file_stem().unwrap().to_string_lossy().contains("_z"))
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
    let g = Global::open(seed);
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
    let g = Global::open(seed);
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
    let g = Global::open(seed);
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("dem") => {
            header();
            dem()
        }
        Some("img") => {
            let seed = args[2].parse().unwrap();
            let g = Global::open(seed);
            let c = args[3].parse().unwrap();
            let level = args[4].parse().unwrap();
            image(&g, c, level, 1024, &args[5]);
        }
        Some("shade") => shade_cmd(&args),
        Some("places") => {
            let g = Global::open(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1));
            for (kind, c) in places(&g) {
                let (la, lo) = lat_lon(g.dir[c]);
                println!("{kind:12} {la:7.2} {lo:8.2} elevation {:6.0} uplift {:6.0}", g.elevation[c], g.uplift[c]);
            }
        }
        Some("site") => {
            let g = Global::open_bare(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1));
            let site = linger_planet::site::choose(&g);
            let (la, lo) = lat_lon(site.dir);
            println!("{la:.3},{lo:.3} at {:.0} m: {}", site.elevation_m, site.why);
        }
        Some("chan") => channels(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1)),
        Some("hollows") => hollows_cmd(&args),
        Some("erode") => erode_cmd(&args),
        Some("region") => region_cmd(&args),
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
    let g = Global::open(seed);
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
    let g = Global::open(seed);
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
    let g = Global::open(seed);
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

/// Quadratic B-spline subdivision of a square grid (the cascade's weights), edges clamped.
fn subdivide(h: &[f64], s: usize) -> Vec<f64> {
    let q = |odd: bool| if odd { [1.0 / 16.0, 10.0 / 16.0, 5.0 / 16.0] } else { [5.0 / 16.0, 10.0 / 16.0, 1.0 / 16.0] };
    let s2 = 2 * s;
    let mut out = vec![0.0; s2 * s2];
    for cj in 0..s2 {
        for ci in 0..s2 {
            let (pi, pj) = ((ci / 2) as i64, (cj / 2) as i64);
            let (wx, wy) = (q(ci & 1 == 1), q(cj & 1 == 1));
            let mut v = 0.0;
            for (dj, wj) in wy.iter().enumerate() {
                for (di, wi) in wx.iter().enumerate() {
                    let x = (pi + di as i64 - 1).clamp(0, s as i64 - 1) as usize;
                    let y = (pj + dj as i64 - 1).clamp(0, s as i64 - 1) as usize;
                    v += wi * wj * h[y * s + x];
                }
            }
            out[cj * s2 + ci] = v;
        }
    }
    out
}

fn write_ppm(path: &str, w: usize, h: usize, px: &[[u8; 3]]) {
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in px {
        out.extend(p);
    }
    std::fs::write(path, out).unwrap();
}

/// The erosion solve alone, at ERODE_LEVEL (default the root), with its numbers and pictures.
fn erode_cmd(args: &[String]) {
    use linger_planet::erode;
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(7);
    let at: Option<(f64, f64)> = args.get(3).map(|s| {
        let v: Vec<f64> = s.split(',').map(|x| x.parse().unwrap()).collect();
        (v[0], v[1])
    });
    let level: u8 = std::env::var("ERODE_LEVEL").ok().and_then(|s| s.parse().ok()).unwrap_or(erode::LEVEL);
    let out = std::env::var("ERODE_OUT").unwrap_or_else(|_| format!("captures/erode/s{seed}_l{level}"));
    if let Some(d) = std::path::Path::new(&out).parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let t = std::time::Instant::now();
    let g = Global::generate_at(seed, 0);
    let t_global = t.elapsed().as_secs_f64() * 1e3;
    let e = erode::solve_to(&g, level, threads);
    println!(
        "seed {seed} level {level}: global pass {t_global:.0} ms, erosion {:.0} ms on {threads} threads",
        e.log.total_ms
    );
    for l in &e.log.levels {
        println!(
            "  level {}: {} land, flood raised {:.3}; ms inputs {:.0} subdivide {:.0} flood {:.0} steps {:.0} ({} steps)",
            l.level,
            l.land,
            l.raised as f64 / l.land.max(1) as f64,
            l.ms[0],
            l.ms[1],
            l.ms[2],
            l.ms[3],
            l.steps.len()
        );
        if l.sinks.0 > 0 {
            println!("    dry lake beds: {} cells in {} beds", l.sinks.0, l.sinks.1);
        }
        let s: Vec<String> = l.steps.iter().map(|(c, m)| format!("{c:.3}/{m:.4}")).collect();
        println!("    receivers changed / height change per step: {}", s.join(" "));
        if l.level >= 4 {
            let [a, b, c, d] = l.phase;
            println!("    ms routing {a:.0} ordering {b:.0} discharge {c:.0} sweep {d:.0}");
        }
    }
    let (carved, lowered, stuck, ms) = e.log.handoff;
    let land_n = e.land.iter().filter(|&&l| l).count();
    println!(
        "  hand-off to four neighbours {ms:.0} ms: {:.3} of land lowered, {lowered:.1} m on average; {stuck} cells flooded again",
        carved as f64 / land_n as f64
    );
    let lat = e.lat;
    let (ne, nf) = (lat.ne, lat.nf);
    // Dry lake beds: how much of the ground they are, and where a few of them lie.
    let beds: Vec<usize> = (0..lat.n).filter(|&c| e.sink(c)).collect();
    if !beds.is_empty() {
        let places: Vec<String> = (0..12)
            .map(|k| {
                let c = beds[(k * 2 + 1) * beds.len() / 24];
                let (la, lo) = lat_lon(cube::cell_at(level, c).dir());
                format!("{la:.2},{lo:.2} ({:.0} m)", e.h[c])
            })
            .collect();
        println!(
            "  dry lake bed {:.4} of land and bed; some at {}",
            beds.len() as f64 / (beds.len() + land_n) as f64,
            places.join("  ")
        );
    }
    let pits = (0..lat.n).filter(|&c| e.land[c] && e.h[c] as f64 <= e.level_of(e.recv(c))).count();
    // Heights and slopes over a sample of land.
    let sample = || (0..lat.n).step_by(1 << (2 * level.saturating_sub(3))).filter(|&c| e.land[c]);
    let hs: Vec<f64> = sample().map(|c| e.h[c] as f64).collect();
    let mean = hs.iter().sum::<f64>() / hs.len() as f64;
    let top = (0..lat.n).filter(|&c| e.land[c]).map(|c| e.h[c]).fold(0.0, f32::max);
    println!(
        "  land {:.3} of the planet; height p50 {:.0} p90 {:.0} p99 {:.0} max {top:.0} mean {mean:.0} m; land cells not above their receiver {pits}",
        land_n as f64 / lat.n as f64,
        quant(&hs, 0.5),
        quant(&hs, 0.9),
        quant(&hs, 0.99),
    );
    let bs: Vec<f64> = sample().map(|c| e.base[c] as f64).collect();
    println!(
        "  base on land p10 {:.0} p50 {:.0} p75 {:.0} p90 {:.0} p99 {:.0} max {:.0}; heights p10 {:.0} p25 {:.0} p75 {:.0}",
        quant(&bs, 0.1),
        quant(&bs, 0.5),
        quant(&bs, 0.75),
        quant(&bs, 0.9),
        quant(&bs, 0.99),
        quant(&bs, 1.0),
        quant(&hs, 0.1),
        quant(&hs, 0.25),
        quant(&hs, 0.75)
    );
    let sl: Vec<f64> =
        sample().map(|c| (e.h[c] as f64 - e.level_of(e.recv(c))) / lat.len(c, e.dir[c] as usize)).collect();
    println!(
        "  slope to the receiver p50 {:.3} p90 {:.3} p99 {:.3} max {:.3}",
        quant(&sl, 0.5),
        quant(&sl, 0.9),
        quant(&sl, 0.99),
        quant(&sl, 1.0)
    );
    // Valley headings over a 24-cell baseline for cells with 16+ cells of their own rain upstream.
    let cells_up = |c: usize| e.q[c] as f64 / (e.rain[c] as f64 * 1e-3 * lat.area(c)).max(1e-9);
    let (mut ax, mut dg, mut tot, mut valley) = (0usize, 0usize, 0usize, 0usize);
    for c in 0..lat.n {
        if !e.land[c] || cells_up(c) < 16.0 {
            continue;
        }
        valley += 1;
        let mut k = c;
        for _ in 0..24 {
            if e.land[k] {
                k = e.recv(k);
            }
        }
        let (a, b) = (cube::cell_at(level, c), cube::cell_at(level, k));
        if a.face != b.face || k == c {
            continue;
        }
        let ang = (b.j as f64 - a.j as f64).abs().atan2((b.i as f64 - a.i as f64).abs()).to_degrees();
        tot += 1;
        ax += !(11.25..=78.75).contains(&ang) as usize;
        dg += (33.75..=56.25).contains(&ang) as usize;
    }
    println!(
        "  valley cells (16+ upstream) {:.3} of land; headings near an axis {:.3}, near a diagonal {:.3} (0.25 each unbiased)",
        valley as f64 / land_n as f64,
        ax as f64 / tot.max(1) as f64,
        dg as f64 / tot.max(1) as f64
    );
    // The face with most land, 1024 px: block means, the largest rivers in blue.
    let face = (0..6).max_by_key(|&f| (0..nf).step_by(17).filter(|&k| e.land[f * nf + k]).count()).unwrap();
    let blk = ne / 1024;
    let side = ne / blk;
    let mut fh = vec![0.0; side * side];
    let mut big = vec![false; side * side];
    for k in 0..nf {
        let (i, j) = (k % ne, k / ne);
        let o = (j / blk) * side + i / blk;
        let c = face * nf + k;
        fh[o] += e.h[c] as f64 / (blk * blk) as f64;
        big[o] |= e.land[c] && e.q[c] > 3e9;
    }
    let dxm = lat.len(face * nf + (ne / 2) * ne + ne / 2, 0);
    let mut px = map_shade(&fh, side, dxm * blk as f64);
    for (p, _) in px.iter_mut().zip(&big).filter(|(_, b)| **b) {
        *p = [60, 110, 200];
    }
    write_ppm(&format!("{out}_face.ppm"), side, side, &px);
    // Sheets around the chosen place (or the highest land), shaded as the map shades relief.
    let centre = match at {
        Some((la, lo)) => {
            let (la, lo) = (la.to_radians(), lo.to_radians());
            cube::cell_of([la.cos() * lo.cos(), la.sin(), -la.cos() * lo.sin()], level)
        }
        None => {
            let k = (0..lat.n).filter(|&c| e.land[c]).max_by(|&a, &b| e.h[a].total_cmp(&e.h[b])).unwrap();
            cube::cell_at(level, k)
        }
    };
    let (la, lo) = lat_lon(centre.dir());
    let dxc = lat.len(cube::index(centre), 0);
    println!("  sheets at {la:.2},{lo:.2} ({dxc:.0} m cells)");
    for (name, span) in [("1600km", 1.6e6), ("400km", 4e5), ("90km", 9e4)] {
        let cells = ((span / dxc).round() as usize).max(4);
        let pad = 4usize;
        let cs = cells + 2 * pad;
        let mut cur: Vec<f64> = (0..cs * cs)
            .map(|k| {
                let (i, j) = ((k % cs) as i64 - (cs / 2) as i64, (k / cs) as i64 - (cs / 2) as i64);
                e.h[lat.at(centre.face as usize, centre.i as i64 + i, centre.j as i64 + j)] as f64
            })
            .collect();
        let (mut s, mut dx, mut m) = (cs, dxc, pad);
        while s - 2 * m < 500 {
            cur = subdivide(&cur, s);
            s *= 2;
            dx *= 0.5;
            m *= 2;
        }
        let inner = s - 2 * m;
        let crop: Vec<f64> = (0..inner * inner).map(|k| cur[(m + k / inner) * s + m + k % inner]).collect();
        write_ppm(&format!("{out}_{name}.ppm"), inner, inner, &map_shade(&crop, inner, dx));
        let lo = crop.iter().copied().fold(f64::MAX, f64::min);
        let hi = crop.iter().copied().fold(f64::MIN, f64::max);
        println!("  {name} sheet: {cells} cells, {inner} px, heights {lo:.0} to {hi:.0} m");
        // What the solve worked against under the same sheet: the rise a step gives in grey (white
        // at 1,000 m), basin floor tinted blue.
        let tec = erode::Tectonics::new(&g);
        let zoom = 500usize.div_ceil(cells);
        let mut px = vec![[0u8; 3]; cells * cells * zoom * zoom];
        for (k, p) in px.iter_mut().enumerate() {
            let (i, j) = ((k % (cells * zoom) / zoom) as i64, (k / (cells * zoom) / zoom) as i64);
            let half = (cells / 2) as i64;
            let c = lat.at(centre.face as usize, centre.i as i64 + i - half, centre.j as i64 + j - half);
            let (_, rise, floor) = tec.at(cube::cell_at(level, c));
            let v = (rise / 1000.0 * 255.0).clamp(0.0, 255.0) as u8;
            *p = [v, v, v.saturating_add(floor / 3)];
        }
        write_ppm(&format!("{out}_{name}_rise.ppm"), cells * zoom, cells * zoom, &px);
    }
}

/// The region alone (M3): its nest of solved windows, and pictures of it in the cascade.
fn region_cmd(args: &[String]) {
    use linger_planet::region;
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let env = |k: &str| std::env::var(k).ok();
    let cells: usize = env("REGION_CELLS").and_then(|s| s.parse().ok()).unwrap_or(region::CELLS);
    let level: u8 = env("REGION_LEVEL").and_then(|s| s.parse().ok()).unwrap_or(region::LEVEL);
    let out = env("REGION_OUT").unwrap_or_else(|| format!("captures/region/s{seed}"));
    if let Some(d) = std::path::Path::new(&out).parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let mut g = Global::open_bare(seed);
    let root = g.coarse.root;
    let dir = match args.get(3) {
        Some(s) => {
            let v: Vec<f64> = s.split(',').map(|x| x.parse().unwrap()).collect();
            let (la, lo) = (v[0].to_radians(), v[1].to_radians());
            [la.cos() * lo.cos(), la.sin(), -la.cos() * lo.sin()]
        }
        None => {
            let site = linger_planet::site::choose(&g);
            println!("site: {}", site.why);
            site.dir
        }
    };
    let win = region::Window::around(&g, dir, (cells >> (level - root)).max(8));
    let (la, lo) = lat_lon(dir);
    let t = std::time::Instant::now();
    let reg = region::Region::build(&g, win, level, threads);
    println!(
        "seed {seed} region at {la:.2},{lo:.2}: face {} root cells {},{} + {}, levels {} to {level}, built in {:.1} s",
        win.face,
        win.i0,
        win.j0,
        win.ne,
        root + 1,
        t.elapsed().as_secs_f64()
    );
    // Each level: its window, and how far its ground moved the baked ground (the mean over each
    // root cell against the bake, in pixels of the bake).
    let flat = &g.coarse.levels[root as usize];
    let pixel = |cell_m: f64| 0.1 * cell_m / (cell_m / 2.0).sqrt().clamp(1.0, 30.0);
    for (s, secs) in reg.sheets.iter().zip(&reg.secs) {
        let lat = s.win.lattice(&g, s.level);
        let (n, ne) = (s.ne, s.win.ne);
        let dx = lat.len(n / 2 * n + n / 2, 0);
        let side = n / ne;
        let rl = s.win.lattice(&g, root);
        let shade_m = pixel(dx * side as f64);
        let (mut drift, mut pix) = (Vec::new(), Vec::new());
        for a in 0..ne * ne {
            let (ai, aj) = (a % ne, a / ne);
            let b = flat.elev[cube::index(rl.cell(a))] as f64;
            if ai < 2 || aj < 2 || ai + 2 >= ne || aj + 2 >= ne || b < 0.0 {
                continue;
            }
            let mut m = 0.0;
            for j in aj * side..(aj + 1) * side {
                for i in ai * side..(ai + 1) * side {
                    m += s.elev[j * n + i] as f64;
                }
            }
            if m.is_nan() {
                continue;
            }
            m /= (side * side) as f64;
            let step = rl.nbr8(a)[..4]
                .iter()
                .map(|&k| (flat.elev[cube::index(rl.cell(k))] as f64 - b).abs())
                .fold(0.0, f64::max);
            drift.push(m - b);
            pix.push((m - b).abs() / step.max(shade_m));
        }
        println!(
            "  level {:2}: {:5.0} km of {:6.1} m cells, {:4.1} s; root-cell means against the bake: mean {:+.1} m, pixels p50 {:.2} p90 {:.2} p99 {:.2}, over one {:.3}",
            s.level,
            dx * n as f64 / 1e3,
            dx,
            secs,
            drift.iter().sum::<f64>() / drift.len().max(1) as f64,
            quant(&pix, 0.5),
            quant(&pix, 0.9),
            quant(&pix, 0.99),
            pix.iter().filter(|&&p| p > 1.0).count() as f64 / pix.len().max(1) as f64
        );
    }
    let sheets: Vec<(u8, region::Window, f64)> = reg
        .sheets
        .iter()
        .map(|s| (s.level, s.win, s.win.lattice(&g, s.level).len(s.ne / 2 * s.ne + s.ne / 2, 0)))
        .collect();
    g.region = Some(reg);
    // 1024 cells of level `l` about point (fi, fj) of the face, in root cells: the cascade with
    // the region in it, as the map shows it.
    let (ci, cj) = (win.i0 as f64 + win.ne as f64 / 2.0, win.j0 as f64 + win.ne as f64 / 2.0);
    let dx_at = |l: u8| sheets.last().unwrap().2 * 2f64.powi(level as i32 - l as i32);
    let view = |l: u8, fi: f64, fj: f64, w: usize| {
        let sc = (1i64 << (l - root)) as f64;
        cascade::window(&g, win.face, l, (fi * sc) as i64 - w as i64 / 2, (fj * sc) as i64 - w as i64 / 2, w, w)
    };
    for &(l, w, _) in &sheets {
        // Each level against the level above it, over the middle: the mean of a cell's four
        // children against the cell, in pixels of the level above (the promise).
        let parent = view(l - 1, ci, cj, 512);
        let child = cascade::window(&g, win.face, l, 2 * parent.i0, 2 * parent.j0, 1024, 1024);
        let shade_m = pixel(dx_at(l - 1));
        let mut pix = Vec::new();
        for j in parent.j0 + 1..parent.j0 + 511 {
            for i in parent.i0 + 1..parent.i0 + 511 {
                let p = parent.at(i, j).0;
                if p <= 0.0 {
                    continue;
                }
                let m =
                    [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(x, y)| child.at(2 * i + x, 2 * j + y).0).sum::<f64>()
                        * 0.25;
                let step = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .map(|(x, y)| (parent.at(i + x, j + y).0 - p).abs())
                    .fold(0.0, f64::max);
                pix.push((m - p).abs() / step.max(shade_m));
            }
        }
        println!(
            "  level {l:2} against level {:2}, the middle: pixels p50 {:.2} p90 {:.2} p99 {:.2} max {:.2}, over one {:.4}",
            l - 1,
            quant(&pix, 0.5),
            quant(&pix, 0.9),
            quant(&pix, 0.99),
            quant(&pix, 1.0),
            pix.iter().filter(|&&p| p > 1.0).count() as f64 / pix.len().max(1) as f64
        );
        write_ppm(&format!("{out}_l{l}.ppm"), 1024, 1024, &map_shade(&child.elev, 1024, dx_at(l)));
        // Across the middle of the window's first edge.
        let e = view(l, w.i0 as f64, w.j0 as f64 + w.ne as f64 / 2.0, 1024);
        write_ppm(&format!("{out}_edge{l}.ppm"), 1024, 1024, &map_shade(&e.elev, 1024, dx_at(l)));
        // The same edge at the level above, which shows this level's means inside it.
        if l > root + 1 {
            let e = view(l - 1, w.i0 as f64, w.j0 as f64 + w.ne as f64 / 2.0, 1024);
            write_ppm(&format!("{out}_edge{l}_above.ppm"), 1024, 1024, &map_shade(&e.elev, 1024, dx_at(l - 1)));
        }
    }
    for l in level + 1..=level + 2 {
        write_ppm(&format!("{out}_l{l}.ppm"), 1024, 1024, &map_shade(&view(l, ci, cj, 1024).elev, 1024, dx_at(l)));
    }
    println!(
        "  wrote {out}_l{{{}..{}}}.ppm (the middle at each level), {out}_edge{{{}..{level}}}.ppm and _edgeN_above.ppm",
        root + 1,
        level + 2,
        root + 1
    );
}

/// The map's height tint (shaders/map.comp `tint`).
fn map_tint(e: f64) -> [f64; 3] {
    if e < 0.0 {
        let t = (-e / 6000.0).clamp(0.0, 1.0).sqrt();
        let (a, b) = ([0.20, 0.42, 0.62], [0.02, 0.06, 0.20]);
        return [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
    }
    const H: [f64; 6] = [0.0, 300.0, 1000.0, 2000.0, 3500.0, 5500.0];
    const C: [[f64; 3]; 6] = [
        [0.20, 0.36, 0.17],
        [0.42, 0.50, 0.25],
        [0.62, 0.55, 0.34],
        [0.52, 0.40, 0.28],
        [0.50, 0.48, 0.46],
        [0.92, 0.93, 0.95],
    ];
    for i in 0..5 {
        if e < H[i + 1] {
            let t = (e - H[i]) / (H[i + 1] - H[i]);
            return [0, 1, 2].map(|k| C[i][k] + (C[i + 1][k] - C[i][k]) * t);
        }
    }
    C[5]
}

/// A real region shaded as the map shades the relief layer, for pictures beside the map's own.
fn shade_cmd(args: &[String]) {
    let name = &args[2];
    let span: f64 = args[3].parse().unwrap();
    let px: usize = args[4].parse().unwrap();
    let meta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!(".dem-cache/{name}.json")).unwrap()).unwrap();
    let size = meta["size"].as_u64().unwrap() as usize;
    let sp = meta["spacing_m"].as_f64().unwrap();
    let bytes = std::fs::read(format!(".dem-cache/{name}.f32")).unwrap();
    let h: Vec<f64> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64).collect();
    assert!(span <= sp * (size - 2) as f64, "{name} covers {:.0} m", sp * size as f64);
    // Bilinear heights at the output pixels, north row first as the cache stores them.
    let m = span / px as f64;
    let at = |x: f64, y: f64| {
        let (fx, fy) = (x / sp + size as f64 * 0.5 - 0.5, y / sp + size as f64 * 0.5 - 0.5);
        let (i, j) = (fx.floor() as usize, fy.floor() as usize);
        let (tx, ty) = (fx - i as f64, fy - j as f64);
        let g = |a: usize, b: usize| h[b.min(size - 1) * size + a.min(size - 1)];
        (g(i, j) * (1.0 - tx) + g(i + 1, j) * tx) * (1.0 - ty) + (g(i, j + 1) * (1.0 - tx) + g(i + 1, j + 1) * tx) * ty
    };
    let o = -span * 0.5 + m * 0.5;
    let e: Vec<f64> = (0..px * px).map(|k| at(o + (k % px) as f64 * m, o + (k / px) as f64 * m)).collect();
    let out = map_shade(&e, px, m);
    write_ppm(&args[5], px, px, &out);
}

/// A square of heights (north row first, `m` metres a pixel) shaded as the map shades the relief
/// layer: its tint, light and exaggeration (shaders/map.comp, map/view.rs) when the square is the
/// centre 1440 px of a 2560 x 1440 map window.
fn map_shade(e: &[f64], px: usize, m: f64) -> Vec<[u8; 3]> {
    let span = m * px as f64;
    let ex = (span / 1440.0 / 2.0).sqrt().clamp(1.0, 30.0);
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let light = [-0.5, 0.5, s2]; // from the top left: west and north, 45 degrees up
    let srgb = |c: f64| {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0 + 0.5) as u8
    };
    let mut out = vec![[0u8; 3]; px * px];
    for j in 0..px {
        for i in 0..px {
            let g = |a: usize, b: usize| e[b.min(px - 1) * px + a.min(px - 1)];
            // East along +i, north along -j.
            let sx = (g(i + 1, j) - g(i.saturating_sub(1), j)) / (2.0 * m) * ex;
            let sy = -(g(i, j + 1) - g(i, j.saturating_sub(1))) / (2.0 * m) * ex;
            let n = (sx * sx + sy * sy + 1.0).sqrt();
            let shade = ((-sx * light[0] - sy * light[1] + light[2]) / n).clamp(0.0, 1.0) / s2;
            let z = e[j * px + i];
            let f = if z >= 0.0 {
                (0.35 + 0.65 * shade.clamp(0.0, 1.6) / 1.6) * 1.25
            } else {
                (0.8 + 0.2 * shade.clamp(0.0, 1.6) / 1.6) * 1.05
            };
            out[j * px + i] = map_tint(z).map(|c| srgb(c * f));
        }
    }
    out
}

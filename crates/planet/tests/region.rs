//! W6 done-when, as checks on the region generator (bands B and C) at a test size (128² over
//! 30 km, 240 m cells; the game solves 512²). Pinned digests change only with GENERATOR_VERSION.

use linger_planet::band_b::Region;
use linger_planet::band_c::RegionField;
use linger_planet::det::Hasher;
use linger_planet::region::RegionInput;

const MOJAVE: &str = include_str!("../../../regions/mojave-block.json");
const HORST: &str = include_str!("../../../regions/granite-horst.json");
const N: usize = 128;

fn solve(text: &str) -> (RegionInput, Region) {
    let input = RegionInput::from_json(text).unwrap();
    let r = Region::solve(&input, 1, N);
    (input, r)
}

/// Every cell's water, followed down its receivers, ends at an open edge of the region or on the
/// floor of a closed basin (a playa): the drainage is one connected system with no stray pits.
fn assert_drainage_connected(input: &RegionInput, r: &Region) {
    let n = r.n;
    let on_open_edge = |k: usize| {
        let (i, j) = (k % n, k / n);
        input.open_edges.iter().any(|e| match e.as_str() {
            "west" => i == 0,
            "east" => i == n - 1,
            "north" => j == 0,
            "south" => j == n - 1,
            _ => false,
        })
    };
    let mut stray = Vec::new();
    for start in 0..n * n {
        let mut k = start;
        for _ in 0..n * n {
            let next = r.receiver[k] as usize;
            if next == k {
                break;
            }
            k = next;
        }
        if r.receiver[k] as usize != k {
            panic!("{}: receivers loop from cell {start}", input.name);
        }
        if !on_open_edge(k) && !r.playa[k] && r.ponded[k] <= 0.0 {
            stray.push((start, k));
        }
    }
    assert!(
        stray.is_empty(),
        "{}: {} cells end in a pit, e.g. {:?}",
        input.name,
        stray.len(),
        &stray[..stray.len().min(5)]
    );
}

#[test]
fn drainage_is_connected_in_both_regions() {
    for text in [MOJAVE, HORST] {
        let (input, r) = solve(text);
        assert_drainage_connected(&input, &r);
    }
}

#[test]
fn a_second_input_file_gives_a_different_coherent_region() {
    let (a_in, a) = solve(MOJAVE);
    let (b_in, b) = solve(HORST);
    assert_ne!(a.hash(), b.hash());
    let stats = |r: &Region| {
        let (lo, hi) = r.z.iter().fold((f64::MAX, f64::MIN), |m, &v| (m.0.min(v), m.1.max(v)));
        let playa = r.playa.iter().filter(|&&p| p).count() as f64 / r.playa.len() as f64;
        (hi - lo, playa)
    };
    let ((ra, pa), (rb, pb)) = (stats(&a), stats(&b));
    // Both have mountains; the dry lake belongs to the closed hot-desert basin, not the horst.
    assert!(ra > 800.0 && rb > 800.0, "relief {ra:.0} m, {rb:.0} m");
    assert!(pa > 0.15 && pb < pa / 2.0, "{}: playa {pa:.2}; {}: {pb:.2}", a_in.name, b_in.name);
}

#[test]
fn the_region_repeats_bit_for_bit() {
    let (_, a) = solve(MOJAVE);
    let (_, b) = solve(MOJAVE);
    assert_eq!(a.hash(), b.hash());
    let c = Region::from_bytes(&a.to_bytes()).unwrap();
    assert_eq!(a.hash(), c.hash());
}

/// Two tiles that share an edge, each built on its own thread with its own query order, give the
/// same bits along it; and the ground anywhere is the same however it is reached.
#[test]
fn band_c_tiles_agree_on_shared_edges() {
    let (input, r) = solve(MOJAVE);
    let field = std::sync::Arc::new(RegionField::new(input, r));
    let x_edge = 12_345.0;
    let tile = |west: bool| {
        let f = field.clone();
        std::thread::spawn(move || {
            // The west tile walks its edge north to south, the east tile south to north, after
            // different work.
            let mut warm = 0.0;
            for k in 0..200 {
                warm += f.height(x_edge + if west { -50.0 } else { 50.0 } + k as f64, 9000.0);
            }
            let mut edge: Vec<(i32, u64)> = (0..256)
                .map(|j| {
                    let j = if west { j } else { 255 - j };
                    (j, f.height(x_edge, 9000.0 + j as f64 * 2.0).to_bits())
                })
                .collect();
            edge.sort();
            (edge, warm)
        })
    };
    let (w, e) = (tile(true).join().unwrap(), tile(false).join().unwrap());
    assert_eq!(w.0, e.0);
}

#[test]
fn region_is_pinned() {
    let (input, r) = solve(MOJAVE);
    let field = RegionField::new(input, r);
    let mut h = Hasher::default();
    for j in 0..32 {
        for i in 0..32 {
            h.f64(field.height(1000.0 + i as f64 * 913.7, 1000.0 + j as f64 * 887.3));
        }
    }
    for s in linger_planet::stops::stops(&field) {
        h.f64s(&[s.x, s.z, s.look[0], s.look[1]]);
    }
    assert_eq!(
        (format!("{:016x}", field.region.hash()), h.hex()),
        ("fb45c18926139ec3".to_string(), "4a3302fb64e0a664".to_string()),
        "band B, and band C with the stops, at 128²"
    );
}

/// Sufficient state: one generic scatter rule reading only fields puts stones at sites found by
/// rules on the fields (no coordinates): coarser at a fan's head than its toe, on wash floors and
/// bars than between them, none on the playa.
#[test]
fn stones_follow_the_fields() {
    // Fans need finer cells than the other checks: at 240 m a fan is a few cells across.
    let input = RegionInput::from_json(MOJAVE).unwrap();
    let r = Region::solve(&input, 1, 256);
    let f = RegionField::new(input, r);
    let r = &f.region;
    let n = r.n;
    let centre = |k: usize| (((k % n) as f64 + 0.5) * r.cell, ((k / n) as f64 + 0.5) * r.cell);
    let fan = linger_planet::stops::largest_fan(&f).expect("a fan");
    let path = &fan.path;
    let (head, toe, mid) = (path[0], *path.last().unwrap(), path[path.len() / 2]);
    let playa = (0..n * n).find(|&k| r.playa[k]).expect("a playa");
    eprintln!("fan: {} cells, {:.0} m to {:.0} m", path.len(), r.z[head], r.z[toe]);
    let survey = |k: usize| {
        let (x, z) = centre(k);
        let s = f.stones(x - 15.0, z - 15.0, x + 15.0, z + 15.0);
        let mean = s.iter().map(|s| s.radius).sum::<f64>() / s.len().max(1) as f64;
        (s.len(), mean, f.grain(x, z).d50_m)
    };
    let (h, t, p) = (survey(head), survey(toe), survey(playa));
    eprintln!("head {h:?}, toe {t:?}, playa {p:?}");
    assert!(h.2 > 2.0 * t.2, "fan head D50 {} m against toe {} m", h.2, t.2);
    assert!(h.0 > 0 && h.1 > t.1, "fan head stones {h:?}, toe {t:?}");
    assert_eq!(p.0, 0, "stones on the playa");
    // Bars and wash floors against the ground between threads, over a 200 m square mid-fan.
    let (cx, cz) = centre(mid);
    let (mut floor, mut between) = ((0.0, 0), (0.0, 0));
    for j in 0..100 {
        for i in 0..100 {
            let (x, z) = (cx - 100.0 + i as f64 * 2.0, cz - 100.0 + j as f64 * 2.0);
            let s = f.surface(x, z);
            let d = f.grain(x, z).d50_m;
            if s.thread > 0.8 {
                floor = (floor.0 + d, floor.1 + 1);
            } else if s.thread < 0.2 {
                between = (between.0 + d, between.1 + 1);
            }
        }
    }
    assert!(floor.1 > 50 && between.1 > 50, "thread floor and between both present: {floor:?} {between:?}");
    let (a, b) = (floor.0 / floor.1 as f64, between.0 / between.1 as f64);
    eprintln!("mid-fan D50: floors {a:.3} m, between {b:.3} m");
    assert!(a > 1.5 * b, "wash floors {a} m against between {b} m");
}

/// The "why is this here" readout says what the fields say at each stop: bare rock at the crest,
/// alluvium on the fan, the dry lake at the playa edge, and always something on water and stones.
#[test]
fn why_reads_the_fields_at_the_stops() {
    let (input, r) = solve(MOJAVE);
    let f = RegionField::new(input, r);
    for s in linger_planet::stops::stops(&f) {
        let why = f.why(s.x, s.z);
        eprintln!("{}:\n  {}", s.name, why.join("\n  "));
        assert!(why.len() >= 4, "{}: {why:?}", s.name);
        let fields = f.fields(s.x, s.z);
        if fields.playa {
            assert!(why[0].starts_with("Dry lake"), "{}: {why:?}", s.name);
        } else if fields.loose < 0.1 {
            // (fields() blends cells bilinearly and why() by spline: compare only clear cases.)
            assert!(why[0].starts_with("Bare"), "{}: {why:?}", s.name);
        }
    }
}

/// PG-G (playtest-5): stones on a steep slope were one size spread evenly. On the steepest bare
/// slopes of the region the rule must give what the slope photos (docs/references/desert-slope.md)
/// agree on: a spread of sizes falling off as a fragmentation law does; a continuous blanket of
/// smaller stones with pockets of fine soil tens of centimetres across but rarely a bare metre;
/// the large stones clustered (4 m quadrat counts over-dispersed); coarser stones on gully and
/// rill floors than between them; and the same stones from overlapping queries.
#[test]
fn stones_on_steep_slopes_are_mixed_and_patchy() {
    let (input, r) = solve(MOJAVE);
    let f = RegionField::new(input, r);
    let r = &f.region;
    let n = r.n;
    // The three steepest bare cells away from the edge, far enough apart to be separate slopes.
    let mut cells: Vec<usize> = (0..n * n)
        .filter(|&k| {
            let (i, j) = (k % n, k / n);
            i > 4 && j > 4 && i < n - 5 && j < n - 5 && r.loose[k] < 0.3 && !r.playa[k]
        })
        .collect();
    let slope = |k: usize| {
        let (i, j) = (k % n, k / n);
        let dx = (r.z[k + 1] - r.z[k - 1]) / (2.0 * r.cell);
        let dz = (r.z[(j + 1) * n + i] - r.z[(j - 1) * n + i]) / (2.0 * r.cell);
        (dx * dx + dz * dz).sqrt()
    };
    cells.sort_by(|a, b| slope(*b).total_cmp(&slope(*a)));
    let mut sites: Vec<usize> = Vec::new();
    for k in cells {
        let far = |s: &usize| {
            let (di, dj) = ((k % n) as i64 - (s % n) as i64, (k / n) as i64 - (s / n) as i64);
            di * di + dj * dj > 100
        };
        if sites.iter().all(far) {
            sites.push(k);
        }
        if sites.len() == 3 {
            break;
        }
    }
    for k in sites {
        let (cx, cz) = (((k % n) as f64 + 0.5) * r.cell, ((k / n) as f64 + 0.5) * r.cell);
        let half = 15.0;
        let st = f.stones(cx - half, cz - half, cx + half, cz + half);
        let sf = f.surface(cx, cz);
        eprintln!(
            "centre: loose {:.2} wash {:.2} hollow {:.2} slope {:.2} grain {:?}",
            f.fields(cx, cz).loose,
            sf.wash,
            sf.hollow,
            sf.slope,
            f.grain(cx, cz)
        );
        let small = st.iter().filter(|s| s.radius < 0.06).count();
        let large = st.iter().filter(|s| s.radius >= 0.24).count();
        let biggest = st.iter().map(|s| s.radius).fold(0.0, f64::max);
        // Quadrat counts: variance over mean is 1 for a random scatter and under 1 for the old
        // lattice's even spread; the share of quadrats with no stone at all.
        let quadrats = |q: f64, min_r: f64| {
            let m = (2.0 * half / q) as usize;
            let mut counts = vec![0.0f64; m * m];
            for s in st.iter().filter(|s| s.radius >= min_r) {
                let (i, j) = (((s.x - cx + half) / q) as usize, ((s.z - cz + half) / q) as usize);
                counts[j.min(m - 1) * m + i.min(m - 1)] += 1.0;
            }
            let mean = counts.iter().sum::<f64>() / counts.len() as f64;
            let var = counts.iter().map(|c| (c - mean) * (c - mean)).sum::<f64>() / counts.len() as f64;
            let bare = counts.iter().filter(|&&c| c == 0.0).count() as f64 / counts.len() as f64;
            (var / mean.max(1e-9), bare)
        };
        let (_, pockets) = quadrats(0.5, 0.0);
        let (_, bare_m) = quadrats(1.0, 0.0);
        let (big_disp, _) = quadrats(4.0, 0.24);
        // Mean radius of the stones over 6 cm on hollow floors against the open slope.
        let (mut hol, mut open) = ((0.0, 0), (0.0, 0));
        for s in st.iter().filter(|s| s.radius >= 0.06) {
            let h = f.surface(s.x, s.z).hollow;
            if h > 0.5 {
                hol = (hol.0 + s.radius, hol.1 + 1);
            } else if h < 0.1 {
                open = (open.0 + s.radius, open.1 + 1);
            }
        }
        eprintln!(
            "slope {:.2} at ({cx:.0}, {cz:.0}): {} stones, {small} under 6 cm, {large} over 24 cm, largest {biggest:.2} m; \
             empty 0.5 m {:.0}%, 1 m {:.0}%; large stones' 4 m var/mean {big_disp:.2}; mean r hollow {:.3} m ({}) open {:.3} m ({})",
            slope(k),
            st.len(),
            100.0 * pockets,
            100.0 * bare_m,
            hol.0 / hol.1.max(1) as f64,
            hol.1,
            open.0 / open.1.max(1) as f64,
            open.1,
        );
        assert!(small > 5 * large.max(1), "sizes: {small} small against {large} large");
        assert!(biggest > 4.0 * 0.03, "largest stone {biggest} m");
        assert!(pockets > 0.05, "no pockets of fine soil: {:.0}% of 0.5 m quadrats empty", 100.0 * pockets);
        assert!(bare_m < 0.1, "bare metres: {:.0}% of 1 m quadrats empty", 100.0 * bare_m);
        assert!(big_disp > 1.5, "large stones not clustered: var/mean {big_disp}");
        if hol.1 >= 10 && open.1 >= 10 {
            assert!(hol.0 / hol.1 as f64 > open.0 / open.1 as f64, "hollows not coarser");
        }
        // Overlapping queries agree on the stones they share.
        let a: Vec<_> = f.stones(cx - 5.0, cz - 5.0, cx + 5.0, cz + 5.0);
        let b: Vec<_> = st
            .iter()
            .filter(|s| (s.x - cx).abs() < 5.0 && (s.z - cz).abs() < 5.0 && s.x < cx + 5.0 && s.z < cz + 5.0)
            .copied()
            .collect();
        let key = |v: &[linger_planet::band_c::Stone]| {
            let mut k: Vec<_> = v.iter().map(|s| (s.x.to_bits(), s.z.to_bits(), s.radius.to_bits())).collect();
            k.sort();
            k
        };
        assert_eq!(key(&a), key(&b), "overlapping queries disagree");
    }
}

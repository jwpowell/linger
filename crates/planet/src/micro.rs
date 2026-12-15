//! Near-field micro-relief (R2): the centimetre-scale shape of each surface the wash dressing
//! chose: wind ripples on loose sand, packed clasts on gravel bars and desert pavement, and crumbly
//! silt on bank faces. Like the rest of generation it is a pure function of the seed and position,
//! built from exact IEEE operations only (P4, I1): no transcendental functions.

use crate::det;
use crate::wash::Surface;

const T_RIPPLE: u64 = 0x5249_5050;
const T_RIPPLE_WARP: u64 = 0x5249_5057;
const T_RIPPLE_FADE: u64 = 0x5249_5046;
const T_CLAST: u64 = 0x434c_4153;
const T_FINE: u64 = 0x4649_4e45;
const T_SILT: u64 = 0x5349_4c54;
const T_SWALE: u64 = 0x5357_414c;
const T_THREAD: u64 = 0x5448_5244;
const T_SCAR: u64 = 0x5343_4152;
const T_STREAK: u64 = 0x5354_524b;
const T_YOUNG: u64 = 0x594f_554e;
const T_EDGE: u64 = 0x4544_4745;
const T_SPILL: u64 = 0x5350_494c;

/// What the micro-relief puts at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MicroSample {
    /// Height above the dressed ground (m); may be slightly negative in ripple troughs.
    pub dh: f64,
    /// A clast (pebble or cobble) surface rather than the sand or silt between clasts.
    pub clast: bool,
    /// Identity of the clast, for its lithology and colour (0 when not a clast).
    pub clast_id: u64,
    /// Signed distance to the nearest clast outline (m): negative inside a clast. Lets a renderer
    /// draw outlines sharper than its vertex spacing. 1.0 where there are no clasts.
    pub edge: f64,
    /// How young the fan surface is here (0 to 1): 0 a mature pavement in pale silt, 1 loose
    /// gravel in sand. Also the share of sand in the fines between clasts.
    pub young: f64,
}

/// The micro-relief generator for one site.
pub struct Micro {
    pub seed: u64,
    /// Unit vector the prevailing (sand-moving) wind blows toward, in (x, z).
    pub toward: [f64; 2],
    /// Largest clast the bankfull flood can move (m), from the wash's Shields estimate.
    pub max_grain_m: f64,
    /// Unit vector down the fan, the way sheetflow and floods run, in (x, z).
    pub downslope: [f64; 2],
    /// Living shrubs (x, z, canopy radius m), bucketed on a SHRUB_CELL grid for lookup.
    shrubs: std::collections::HashMap<(i64, i64), Vec<[f64; 3]>>,
    /// Distance to the edge of the bed sand, when the site has a wash.
    sand: Option<crate::wash::SandEdge>,
    /// Cover read on the OPEN_LATTICE, remembered: neighbouring samples ask for the same points.
    cache: std::cell::RefCell<Vec<(i64, i64, u8, Open)>>,
}

/// The cover is read at the lattice point nearest a clast's cell centre (m). It changes over
/// tens of centimetres, so a 5 cm lattice loses nothing visible and lets a tile reuse each read.
const OPEN_LATTICE: f64 = 0.05;
const CACHE_SLOTS: usize = 1 << 13;

/// Bucket size for the shrub lookup (m): larger than the widest coppice mound.
const SHRUB_CELL: f64 = 4.0;

/// Where the stone cover thins, and why, at one point. Each is 0 to 1.
#[derive(Clone, Copy, Default)]
struct Open {
    /// No stones: under a shrub's coppice mound or in the bare scar a dead shrub left; partly
    /// buried in a sand streak on a bar.
    bare: f64,
    /// Coarse stones only are missing: the silt threads sheetflow cuts across a swale.
    thread: f64,
    /// In a swale of the fan's relict bar-and-swale relief: fewer large stones, more small ones.
    swale: f64,
    /// Fan surface age, inverted (see MicroSample::young).
    young: f64,
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One clast population: cell size (m), clast radius as a fraction of the cell, flattening, the
/// share of cells left empty, and a hash tag.
#[derive(Clone, Copy)]
struct Pack {
    cell: f64,
    fill: f64,
    flat: f64,
    empty: f64,
    /// On young fan surface: the share left empty, and the flattening.
    young_empty: f64,
    young_flat: f64,
    tag: u64,
}

/// Unit normals of a regular hexagon; each clast turns and bends them into its own outline.
const HEX: [[f64; 2]; 6] = [
    [1.0, 0.0],
    [0.5, 0.866_025_403_784_438_6],
    [-0.5, 0.866_025_403_784_438_6],
    [-1.0, 0.0],
    [-0.5, -0.866_025_403_784_438_6],
    [0.5, -0.866_025_403_784_438_6],
];

impl Pack {
    /// A population that is the same on young and mature ground.
    const fn same(cell: f64, fill: f64, flat: f64, empty: f64, tag: u64) -> Pack {
        Pack { cell, fill, flat, empty, young_empty: empty, young_flat: flat, tag }
    }
}

impl Micro {
    /// A generator with the site's flood direction and its living shrubs.
    pub fn new(seed: u64, toward: [f64; 2], wash: &crate::wash::Wash) -> Micro {
        let (flow, placements) = (&wash.flow, &wash.placements);
        let mut m = Micro::plain(seed, toward, flow.max_grain_m, flow.downslope);
        m.sand = Some(wash.sand_edge.clone());
        for p in placements.iter().filter(|p| p.item == crate::wash::Item::Shrub) {
            // Creosote and bursage canopies are a little wider than the shrub is tall.
            let r = 0.6 * p.size;
            let key = ((p.pos[0] / SHRUB_CELL).floor() as i64, (p.pos[2] / SHRUB_CELL).floor() as i64);
            m.shrubs.entry(key).or_default().push([p.pos[0], p.pos[2], r]);
        }
        m
    }

    /// A generator with no shrubs.
    pub fn plain(seed: u64, toward: [f64; 2], max_grain_m: f64, downslope: [f64; 2]) -> Micro {
        let cache = std::cell::RefCell::new(vec![(i64::MIN, 0, 0, Open::default()); CACHE_SLOTS]);
        Micro { seed, toward, max_grain_m, downslope, shrubs: Default::default(), sand: None, cache }
    }

    /// Why the stone cover thins at (x, z). Every term is a process, not a noise patch (PG1:
    /// "a perlin noise look in terms of distribution"):
    /// - Pavement on an old fan keeps a subdued relict bar-and-swale relief, stony bars and
    ///   finer, silty swales elongated down the fan, metres long and one to two metres wide.
    /// - Sheetflow in the swales cuts narrow silt threads that wander downslope.
    /// - Shrubs stand on coppice mounds of trapped sand and silt that bury the stones; a dead
    ///   shrub leaves a round bare scar of vesicular silt that the pavement is slow to close.
    /// - On bars, floods leave sand streaks running downstream between gravel lobes.
    fn open(&self, surface: Surface, x: f64, z: f64) -> Open {
        let [dx, dz] = self.downslope;
        let (along, across) = (x * dx + z * dz, -x * dz + z * dx);
        let mut o = Open::default();
        match surface {
            Surface::Pavement => {
                let sw = det::fbm3(self.seed, T_SWALE, [across * 0.6, along * 0.08, 0.0], 1.0, 2);
                o.swale = smoothstep(-0.1, 0.3, sw);
                // A fan is a patchwork of surfaces of different ages: sheetfloods keep reworking
                // some lobes into loose gravel in sand while others sit for millennia and pack
                // into a varnished pavement. Lobes are tens of metres long down the fan and five
                // to fifteen across; swales are always younger than the bars between them. Most
                // of the floor is young or middling (post-PG2: "less pavement and more rocks,
                // sand, pebbles, dirt"; f02, f04 to f06 in docs/references/desert-floor.md).
                let lobe = det::fbm3(self.seed, T_YOUNG, [across * 0.09, along * 0.03, 0.0], 1.0, 3);
                o.young = smoothstep(-0.35, 0.15, lobe).max(0.7 * o.swale);
                let th = det::fbm3(self.seed, T_THREAD, [across * 3.0, along * 0.5, 0.0], 1.0, 2).abs();
                o.thread = (1.0 - smoothstep(0.025, 0.06, th)) * o.swale;
                // Scars of dead shrubs: about one site in four of a 3.5 m grid, 0.6 to 1.4 m across
                // the long way, stretched a little down the fan by the wash of sheetflow.
                const G: f64 = 3.5;
                let (gi, gj) = ((x / G).floor() as i64, (z / G).floor() as i64);
                for j in -1..=1 {
                    for i in -1..=1 {
                        let h = det::hash(self.seed, T_SCAR, gi + i, gj + j, 0, 0);
                        if det::unit(h) > 0.25 {
                            continue;
                        }
                        let cx = ((gi + i) as f64 + det::unit(det::mix(h ^ 1))) * G;
                        let cz = ((gj + j) as f64 + det::unit(det::mix(h ^ 2))) * G;
                        let r = 0.3 + 0.4 * det::unit(det::mix(h ^ 3));
                        let (ex, ez) = (x - cx, z - cz);
                        let (a, c) = ((ex * dx + ez * dz) / 1.4, -ex * dz + ez * dx);
                        let d = (a * a + c * c).sqrt() / r;
                        o.bare = o.bare.max(1.0 - smoothstep(0.8, 1.0, d));
                    }
                }
            }
            Surface::BarGravel => {
                let st = det::fbm3(self.seed, T_STREAK, [across * 2.0, along * 0.3, 0.0], 1.0, 2);
                // Sand settles over clasts of every size there, leaving some of the larger ones.
                o.bare = 0.75 * smoothstep(0.15, 0.45, st);
            }
            _ => {}
        }
        // Toward the bed sand, gravel thins stone by stone into it, and the sand that blows and
        // washes out of the bed fills between the stones, over about a metre with a ragged edge;
        // a few pebbles lie out on the sand near the edge, and fewer further in (f04 to f06 in
        // docs/references/desert-floor.md). Pavement and bar clasts are read per stone at their
        // centres, so the thinning is a scatter, not a line.
        if let Some(se) = &self.sand {
            let rag = 0.35 * det::fbm3(self.seed, T_EDGE, [x * 1.2, z * 1.2, 0.0], 1.0, 3);
            let d = se.at(x, z) + rag;
            match surface {
                Surface::Pavement | Surface::BarGravel => {
                    let near = 1.0 - smoothstep(0.0, 1.1, d);
                    o.bare = o.bare.max(0.85 * near);
                    o.young = o.young.max(near);
                }
                Surface::BedSand => {
                    let spill = 1.0 - smoothstep(0.0, 0.9, -d);
                    o.bare = 1.0 - 0.012 - 0.6 * spill;
                }
                Surface::Bank => {}
            }
        }
        // Coppice mounds: trapped fines bury the stones out to about 1.5 canopy radii (and rise a
        // few centimetres under the shrub: see `mound`).
        let (bi, bj) = ((x / SHRUB_CELL).floor() as i64, (z / SHRUB_CELL).floor() as i64);
        for j in -1..=1 {
            for i in -1..=1 {
                for &[sx, sz, r] in self.shrubs.get(&(bi + i, bj + j)).map(Vec::as_slice).unwrap_or(&[]) {
                    let rm = 1.5 * r;
                    let (ex, ez) = (x - sx, z - sz);
                    let d2 = (ex * ex + ez * ez) / (rm * rm);
                    if d2 < 1.0 {
                        o.bare = o.bare.max(1.0 - smoothstep(0.6, 1.0, d2.sqrt()));
                    }
                }
            }
        }
        o
    }

    /// `open` at the lattice point nearest (x, z), from the cache when it is there.
    fn open_at(&self, surface: Surface, x: f64, z: f64) -> Open {
        let (i, j) = ((x / OPEN_LATTICE).round() as i64, (z / OPEN_LATTICE).round() as i64);
        let slot = (det::mix((i as u64) ^ ((j as u64) << 32) ^ ((j as u64) >> 32)) as usize) & (CACHE_SLOTS - 1);
        let tag = surface as u8;
        if let Some(&(ci, cj, cs, o)) = self.cache.borrow().get(slot)
            && (ci, cj, cs) == (i, j, tag)
        {
            return o;
        }
        let o = self.open(surface, i as f64 * OPEN_LATTICE, j as f64 * OPEN_LATTICE);
        self.cache.borrow_mut()[slot] = (i, j, tag, o);
        o
    }

    /// Height of the coppice mounds at (x, z) (m), read exactly so the ground stays smooth.
    fn mound(&self, x: f64, z: f64) -> f64 {
        let mut m: f64 = 0.0;
        let (bi, bj) = ((x / SHRUB_CELL).floor() as i64, (z / SHRUB_CELL).floor() as i64);
        for j in -1..=1 {
            for i in -1..=1 {
                for &[sx, sz, r] in self.shrubs.get(&(bi + i, bj + j)).map(Vec::as_slice).unwrap_or(&[]) {
                    let rm = 1.5 * r;
                    let d2 = ((x - sx) * (x - sx) + (z - sz) * (z - sz)) / (rm * rm);
                    if d2 < 1.0 {
                        m = m.max(0.12 * r * (1.0 - d2) * (1.0 - d2));
                    }
                }
            }
        }
        m
    }

    /// The share of a pack's cells left empty where the cover is open as `o` says. Coarse stones
    /// go first; the finest clasts fill swales, and only a scar or mound clears them.
    fn empty(p: &Pack, o: &Open, young: bool) -> f64 {
        let coarse = smoothstep(0.02, 0.08, p.cell);
        let mut e = if young {
            // Young lobes keep the bar-and-swale sorting sharper: cobbles crowd the bar crests
            // and leave the swales to pebbles and sand.
            p.young_empty + 0.5 * coarse * (o.swale - 0.4) - 0.15 * (1.0 - coarse) * o.swale
        } else {
            p.empty + (0.3 * coarse - 0.15 * (1.0 - coarse)) * o.swale
        };
        e += (1.0 - e) * o.thread * coarse;
        // A mound or scar at its fullest buries every stone.
        e + (1.0 - e) * o.bare * (0.9 + 0.1 * coarse).max(smoothstep(0.8, 1.0, o.bare))
    }

    pub fn sample(&self, surface: Surface, x: f64, z: f64) -> MicroSample {
        match surface {
            Surface::BedSand if self.sand.is_none() => {
                MicroSample { dh: self.ripples(x, z), clast: false, clast_id: 0, edge: 1.0, young: 1.0 }
            }
            // Pebbles out on the bed sand, sparse but for the edge (open).
            Surface::BedSand => self.clasts(
                Surface::BedSand,
                x,
                z,
                &[Pack::same(0.07, 0.45, 0.8, 0.0, T_SPILL), Pack::same(0.03, 0.45, 0.9, 0.0, T_SPILL ^ 1)],
            ),
            Surface::BarGravel => {
                // Bars: clasts up to about a third of the floodable size, over pebbles and granules,
                // with sand showing between (the bar-gravel photos in docs/references).
                let coarse = (self.max_grain_m * 0.3).clamp(0.03, 0.15);
                self.clasts(
                    Surface::BarGravel,
                    x,
                    z,
                    &[
                        Pack::same(coarse, 0.55, 0.55, 0.45, T_CLAST),
                        Pack::same(0.03, 0.5, 0.55, 0.25, T_CLAST ^ 0x31),
                        Pack::same(0.012, 0.5, 0.5, 0.3, T_FINE),
                    ],
                )
            }
            Surface::Pavement => {
                // Mature pavement: one layer of flat-lying angular stones in pale silt that shows
                // between them (o41, o42 in docs/references). A long-tailed size spread: rare flat
                // slabs up to about 15 cm, a scatter of 5 to 8 cm stones, most 1 to 3 cm, about half
                // cover. Young fan surface: loose, rounder pebbles of 1 to 4 cm standing proud in
                // sand, a few cobbles, no slabs, sand showing between (f02, f04 to f06).
                self.clasts(
                    Surface::Pavement,
                    x,
                    z,
                    &[
                        Pack {
                            cell: 0.26,
                            fill: 0.55,
                            flat: 0.3,
                            empty: 0.85,
                            young_empty: 0.97,
                            young_flat: 0.6,
                            tag: T_CLAST ^ 0x52,
                        },
                        Pack {
                            cell: 0.11,
                            fill: 0.6,
                            flat: 0.6,
                            empty: 0.6,
                            young_empty: 0.82,
                            young_flat: 0.9,
                            tag: T_CLAST ^ 0x50,
                        },
                        Pack {
                            cell: 0.035,
                            fill: 0.6,
                            flat: 1.0,
                            empty: 0.6,
                            young_empty: 0.5,
                            young_flat: 1.1,
                            tag: T_CLAST ^ 0x51,
                        },
                        Pack {
                            cell: 0.015,
                            fill: 0.55,
                            flat: 1.0,
                            empty: 0.7,
                            young_empty: 0.55,
                            young_flat: 1.0,
                            tag: T_FINE ^ 0x50,
                        },
                    ],
                )
            }
            Surface::Bank => {
                let n = det::fbm3(self.seed, T_SILT, [x * 25.0, z * 25.0, 0.5], 1.0, 3);
                MicroSample { dh: 0.003 * n, clast: false, clast_id: 0, edge: 1.0, young: 0.0 }
            }
        }
    }

    /// Whether (x, z) lies inside a clast of pack `p` (by its round reach, not its outline).
    fn in_lee(&self, surface: Surface, p: &Pack, x: f64, z: f64) -> bool {
        let (ci, cj) = ((x / p.cell).floor() as i64, (z / p.cell).floor() as i64);
        let h = det::hash(self.seed, p.tag, ci, cj, 0, 0);
        let (ccx, ccz) = ((ci as f64 + 0.5) * p.cell, (cj as f64 + 0.5) * p.cell);
        let o = self.open_at(surface, ccx, ccz);
        if det::unit(det::mix(h ^ 7)) < Self::empty(p, &o, det::unit(det::mix(h ^ 11)) < o.young) {
            return false;
        }
        let px = (ci as f64 + 0.2 + 0.6 * det::unit(h)) * p.cell;
        let pz = (cj as f64 + 0.2 + 0.6 * det::unit(det::mix(h ^ 1))) * p.cell;
        let r = p.cell * p.fill * (0.55 + 0.45 * det::unit(det::mix(h ^ 2)));
        (x - px) * (x - px) + (z - pz) * (z - pz) < r * r
    }

    /// Impact ripples. Wavelength near 8.5 cm (set by the saltation hop length), height index about
    /// 18, crests across the wind with a gentle stoss and a steeper lee. Crests wander, fork and
    /// fade out, as ripples on a real bed do.
    fn ripples(&self, x: f64, z: f64) -> f64 {
        let [tx, tz] = self.toward;
        let along = x * tx + z * tz;
        let across = -x * tz + z * tx;
        // Wavelength varies by adding a bounded phase drift, never by dividing the distance along
        // the wind by a varying wavelength: that drift grows with distance from the origin and
        // curls the crests into rings tens of metres out.
        let lam = 0.085;
        let drift = 1.2 * det::value3(self.seed, T_RIPPLE, [across * 1.5, along * 1.5, 0.0]);
        let warp = 0.9 * det::fbm3(self.seed, T_RIPPLE_WARP, [across * 2.5, along * 0.8, 0.0], 1.0, 2);
        let phase = along / lam + drift + warp;
        let f = phase - phase.floor();
        let s = if f < 0.7 { f / 0.7 } else { (1.0 - f) / 0.3 };
        let s = s * s * (3.0 - 2.0 * s);
        let fade = smoothstep(-0.4, 0.2, det::fbm3(self.seed, T_RIPPLE_FADE, [x * 0.8, z * 0.8, 0.0], 1.0, 2));
        (s - 0.5) * (lam / 18.0) * fade
    }

    /// Packed clasts from several populations, the highest surface winning. Each clast is an
    /// angular outline (a hexagon turned, bent and stretched its own way) whose faces rise steeply
    /// to a tilted top, set into the matrix by a quarter of its height, so its facets catch the light.
    fn clasts(&self, surface: Surface, x: f64, z: f64, packs: &[Pack]) -> MicroSample {
        let ripples = if surface == Surface::BedSand { self.ripples(x, z) } else { 0.0 };
        let mound = self.mound(x, z) + ripples;
        let bar = surface == Surface::BarGravel;
        let [fx, fz] = self.downslope;
        let young = self.open_at(surface, x, z).young;
        let mut best = MicroSample { dh: mound, clast: false, clast_id: 0, edge: 1.0, young };
        // Outside every clast: how far to the nearest one's outline.
        let mut gap: f64 = 1.0;
        for p in packs {
            let (cx, cz) = ((x / p.cell).floor() as i64, (z / p.cell).floor() as i64);
            for j in -1..=1 {
                for i in -1..=1 {
                    let h = det::hash(self.seed, p.tag, cx + i, cz + j, 0, 0);
                    // Cover, read at the cell's centre so a clast is wholly there or not.
                    let (ccx, ccz) = (((cx + i) as f64 + 0.5) * p.cell, ((cz + j) as f64 + 0.5) * p.cell);
                    let o = self.open_at(surface, ccx, ccz);
                    // Each clast belongs to the young or the mature surface by the cover at its
                    // centre, so where lobes meet the two populations interleave stone by stone.
                    let yc = det::unit(det::mix(h ^ 11)) < o.young;
                    if det::unit(det::mix(h ^ 7)) < Self::empty(p, &o, yc) {
                        continue;
                    }
                    // A sand shadow: the flow drops sand in the lee of a large clast, so smaller
                    // ones are buried just downstream of it.
                    if bar
                        && !std::ptr::eq(p, &packs[0])
                        && self.in_lee(
                            surface,
                            &packs[0],
                            ccx - fx * 0.6 * packs[0].cell,
                            ccz - fz * 0.6 * packs[0].cell,
                        )
                    {
                        continue;
                    }
                    let px = ((cx + i) as f64 + 0.2 + 0.6 * det::unit(h)) * p.cell;
                    let pz = ((cz + j) as f64 + 0.2 + 0.6 * det::unit(det::mix(h ^ 1))) * p.cell;
                    let r = p.cell * p.fill * (0.55 + 0.45 * det::unit(det::mix(h ^ 2)));
                    // Long axis direction (a, b) and elongation.
                    let (ua, ub) = (det::unit(det::mix(h ^ 3)) * 2.0 - 1.0, det::unit(det::mix(h ^ 5)) * 2.0 - 1.0);
                    // Imbrication: floods roll bar clasts until the long axis lies across the flow.
                    let (ua, ub) = if bar { (-fz + 0.6 * ua, fx + 0.6 * ub) } else { (ua, ub) };
                    let len = (ua * ua + ub * ub).sqrt().max(1e-6);
                    let (a, b) = (ua / len, ub / len);
                    let e = 1.0 + 0.6 * det::unit(det::mix(h ^ 4));
                    let (dx, dz) = (x - px, z - pz);
                    if dx * dx + dz * dz >= r * r * e * e * 1.6 {
                        continue;
                    }
                    let (l1, l2) = ((dx * a + dz * b) / e, -dx * b + dz * a);
                    // Outline: the farthest of six bent faces.
                    let mut m: f64 = 0.0;
                    for (k, n) in HEX.iter().enumerate() {
                        let bend = det::unit(det::mix(h ^ (16 + k as u64))) - 0.5;
                        // Fractured, not worn: faces bent far and set at very different reaches,
                        // so outlines have sharp corners and uneven sides (blind test round 4: "blobby").
                        let (nx, nz) = (n[0] - bend * n[1], n[1] + bend * n[0]);
                        let nl = (nx * nx + nz * nz).sqrt();
                        let reach = 0.6 + 0.8 * det::unit(det::mix(h ^ (32 + k as u64)));
                        m = m.max((l1 * nx + l2 * nz) / (nl * reach));
                    }
                    if m >= r {
                        gap = gap.min(m - r);
                        continue;
                    }
                    // A convex top inside an angular outline: o41's stones are fractured in plan
                    // but weathered round on top, so light rolls across each one from a lit
                    // shoulder to a shaded side. Flat facets read as pasted chips (blind test
                    // round 5); a crease shimmers (verify, dusk 0.0205). A small tilt stays.
                    let q = m / r;
                    let (tx, tz) = (det::unit(det::mix(h ^ 8)) - 0.5, det::unit(det::mix(h ^ 9)) - 0.5);
                    // ...and leans it on its neighbour downstream, so its upstream end dips.
                    let (tx, tz) =
                        if bar { (tx + 0.5 * (fx * a + fz * b), tz + 0.5 * (-fx * b + fz * a)) } else { (tx, tz) };
                    let tilt = 0.3 * (l1 * tx + l2 * tz) / r;
                    let knee = (1.0 - q * q).max(0.0).sqrt();
                    // A pavement stone is set into the silt by a quarter of its height; a loose
                    // pebble on young ground sits on the sand, buried by a tenth.
                    let (flat, sunk) = if yc { (p.young_flat, 0.1) } else { (p.flat, 0.25) };
                    let top = mound + r * flat * ((knee + tilt).max(0.0) - sunk);
                    if top > best.dh {
                        // Bit 1 marks grit (the sub-centimetre population), which takes its own
                        // palette; bit 2 a stone of the young surface (unvarnished, mixed colours).
                        let grit = if p.cell < 0.02 { 2 } else { 0 };
                        let fresh = if yc { 4 } else { 0 };
                        best = MicroSample {
                            dh: top,
                            clast: true,
                            clast_id: (h & !7) | fresh | grit | 1,
                            edge: m - r,
                            young,
                        };
                    }
                }
            }
        }
        if !best.clast {
            best.edge = gap;
        }
        best
    }
}

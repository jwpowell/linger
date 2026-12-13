//! G1 (S5): layered ground near the player. Each 2 cm cell is a column of material layers over a
//! datum; only cells something has touched are held, the rest are the generated base. Material
//! moves only by physics (I8): tools take and drop volumes, and granular relaxation lets slopes
//! fail until each one stands at what its material allows (C7). Digging costs time from the mass
//! lifted and the material's resistance (C8).
//!
//! Stability of a step between two cells. A cohesionless slope stands up to its angle of repose. A
//! cohesive one can also stand steeper, up to Culmann's critical height for a vertical cut,
//! H = 4c/γ · tan(45° + φ/2): damp sand holds a wall a few decimetres high, the silty Av horizon
//! more, caliche far more. Beyond that, the excess slides to the lower cell, top layer first, so
//! what slumps carries its material (C7).
//!
//! Deterministic: fixed sweep order over a BTreeMap and single-threaded f32 arithmetic, so a replay
//! of the same tool actions gives the same ground (P1, I1 for the base).

use std::collections::{BTreeMap, BTreeSet};

/// Cell size (m): the spec's Z1 range is 2 to 5 cm; 2 cm keeps a spade's cut sharp.
pub const CELL: f64 = 0.02;
/// How far below the generated surface a column describes (m); below it the base is unchanged.
pub const DEPTH: f32 = 1.2;
const G: f32 = 9.81;

/// Ground materials (S2 atoms for the wash). Values are typical soil-mechanics figures; the
/// sources are in docs/decisions/0014-layered-ground.md.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Mat {
    /// Loose bed sand.
    Sand = 0,
    /// Bar gravel: sandy pebble gravel.
    Gravel = 1,
    /// Desert pavement: the stone lag one stone thick, on its silt.
    Pavement = 2,
    /// Av horizon: vesicular silt with clay, crusted when dry, sticky when wet.
    Silt = 3,
    /// Pedogenic carbonate: cemented, nearly rock to a shovel.
    Caliche = 4,
    /// Debris-flow beds: gravel and boulders in a muddy matrix.
    DebrisFlow = 5,
    /// Sheetflood beds: laminated sand and fine gravel.
    Sheetflood = 6,
    /// Colluvium: angular rock pieces in a silty matrix, crept and washed down a slope.
    Colluvium = 7,
    /// Bedrock, weathered and jointed near the surface: a spade barely scrapes it.
    Rock = 8,
}

pub struct Props {
    /// Bulk density in place (kg/m³).
    pub density: f32,
    /// Angle of repose, dry (degrees).
    pub repose_deg: f32,
    /// Cohesion (Pa) when dry, and the most moisture adds (apparent cohesion from water bridges).
    pub cohesion_dry: f32,
    pub cohesion_damp: f32,
    /// Digging rate for one person with a shovel (m³ of material in place per hour), from
    /// excavation handbooks; its inverse sets the work a cut takes beyond lifting (C8).
    pub dig_m3_per_h: f32,
}

impl Mat {
    pub fn name(self) -> &'static str {
        match self {
            Mat::Sand => "sand",
            Mat::Gravel => "gravel",
            Mat::Pavement => "pavement",
            Mat::Silt => "silt",
            Mat::Caliche => "caliche",
            Mat::DebrisFlow => "debris-flow beds",
            Mat::Sheetflood => "sheetflood beds",
            Mat::Colluvium => "stony slope soil",
            Mat::Rock => "rock",
        }
    }

    pub fn props(self) -> Props {
        match self {
            Mat::Sand => {
                Props { density: 1600.0, repose_deg: 33.0, cohesion_dry: 0.0, cohesion_damp: 1500.0, dig_m3_per_h: 1.8 }
            }
            Mat::Gravel => {
                Props { density: 1900.0, repose_deg: 38.0, cohesion_dry: 0.0, cohesion_damp: 300.0, dig_m3_per_h: 1.0 }
            }
            Mat::Pavement => Props {
                density: 1800.0,
                repose_deg: 36.0,
                cohesion_dry: 2000.0,
                cohesion_damp: 3000.0,
                dig_m3_per_h: 0.8,
            },
            Mat::Silt => Props {
                density: 1500.0,
                repose_deg: 30.0,
                cohesion_dry: 8000.0,
                cohesion_damp: 12000.0,
                dig_m3_per_h: 0.6,
            },
            Mat::Caliche => Props {
                density: 2100.0,
                repose_deg: 40.0,
                cohesion_dry: 300_000.0,
                cohesion_damp: 250_000.0,
                dig_m3_per_h: 0.03,
            },
            Mat::DebrisFlow => Props {
                density: 2000.0,
                repose_deg: 40.0,
                cohesion_dry: 4000.0,
                cohesion_damp: 6000.0,
                dig_m3_per_h: 0.4,
            },
            Mat::Sheetflood => Props {
                density: 1700.0,
                repose_deg: 34.0,
                cohesion_dry: 200.0,
                cohesion_damp: 2000.0,
                dig_m3_per_h: 1.4,
            },
            // Stony colluvium digs like a gravelly clay loam with stones: hard going.
            Mat::Colluvium => Props {
                density: 1900.0,
                repose_deg: 38.0,
                cohesion_dry: 3000.0,
                cohesion_damp: 5000.0,
                dig_m3_per_h: 0.5,
            },
            // Weathered jointed rock: a pick's work; a spade takes flakes (handbook: rippable rock
            // by hand well under a hundredth of a cubic metre an hour).
            Mat::Rock => Props {
                density: 2500.0,
                repose_deg: 45.0,
                cohesion_dry: 1.0e6,
                cohesion_damp: 1.0e6,
                dig_m3_per_h: 0.005,
            },
        }
    }

    /// The tallest vertical face this material holds at this moisture (m): Culmann's critical height.
    pub fn critical_height(self, moisture: f32) -> f32 {
        let p = self.props();
        let c = p.cohesion_dry + (p.cohesion_damp - p.cohesion_dry) * damp_factor(moisture);
        let phi = p.repose_deg.to_radians();
        4.0 * c / (p.density * G) * (std::f32::consts::FRAC_PI_4 + phi * 0.5).tan()
    }
}

/// How much of a material's damp cohesion its moisture gives (0 dry, 1 at the optimum). Water
/// bridges between grains peak at a few percent water by mass and vanish when dry.
fn damp_factor(moisture: f32) -> f32 {
    (moisture / 0.05).clamp(0.0, 1.0)
}

/// One layer of a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub mat: Mat,
    /// Thickness (m).
    pub thick: f32,
    /// Water content by mass (0.05 is damp sand).
    pub moisture: f32,
    /// Dug, thrown or slumped: the grain fabric and its water bridges are broken, so it keeps only
    /// a tenth of its cohesion (remoulded strength) until water and time knit it again.
    pub loose: bool,
}

impl Seg {
    pub fn critical_height(&self) -> f32 {
        self.mat.critical_height(self.moisture) * if self.loose { 0.1 } else { 1.0 }
    }
}

/// A column: layers bottom to top over a datum DEPTH below the generated surface.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub datum: f32,
    pub segs: Vec<Seg>,
    /// Touched by a tool or a slump: its surface no longer carries the generated dressing.
    pub disturbed: bool,
}

impl Column {
    pub fn top(&self) -> f32 {
        self.datum + self.segs.iter().map(|s| s.thick).sum::<f32>()
    }

    pub fn surface(&self) -> Option<&Seg> {
        self.segs.last()
    }

    /// Take `h` metres off the top; returns what came off, top first.
    fn take(&mut self, mut h: f32) -> Vec<Seg> {
        let mut out = Vec::new();
        while h > 1e-7 {
            let Some(s) = self.segs.last_mut() else { break };
            let t = s.thick.min(h);
            out.push(Seg { thick: t, ..*s });
            s.thick -= t;
            h -= t;
            if s.thick <= 1e-7 {
                self.segs.pop();
            }
        }
        out
    }

    /// Lay material on top, merging with a top layer of the same material.
    fn put(&mut self, s: Seg) {
        if s.thick <= 0.0 {
            return;
        }
        if let Some(t) = self.segs.last_mut()
            && t.mat == s.mat
            && t.loose == s.loose
        {
            let th = t.thick + s.thick;
            t.moisture = (t.moisture * t.thick + s.moisture * s.thick) / th;
            t.thick = th;
            return;
        }
        self.segs.push(s);
    }
}

pub type Cell = (i32, i32);

/// Most cells one relaxation sweep visits.
const RELAX_BUDGET: usize = 1500;

/// The generated ground at a cell: what a column starts as before anything touches it.
pub trait Base {
    fn column(&self, cell: Cell) -> Column;
    /// The generated surface height at a cell; the same as column(cell).top(), which a base may
    /// answer without building the column (relaxation asks it for every neighbour).
    fn top(&self, cell: Cell) -> f32 {
        self.column(cell).top()
    }
}

/// The generated ground of the seed-1 style wash: what each surface lies on (W2's strata). Bed
/// sand is dry in its top 15 cm and damp below, where the last flood's water is held; bars are
/// gravel over sand; the fan is the pavement lag over the Av silt, caliche and the older beds; a
/// bank face exposes the strata at its depth.
pub struct WashBase {
    pub seed: u64,
}

impl Base for WashBase {
    fn top(&self, c: Cell) -> f32 {
        // column() lays DEPTH of strata over a datum DEPTH below this, so its top is this.
        crate::nearfield::base_height(self.seed, (c.0 as f64 + 0.5) * CELL, (c.1 as f64 + 0.5) * CELL) as f32
    }

    fn column(&self, c: Cell) -> Column {
        use linger_planet::wash::{Deposit, Surface};
        let (x, z) = ((c.0 as f64 + 0.5) * CELL, (c.1 as f64 + 0.5) * CELL);
        let top = crate::nearfield::base_height(self.seed, x, z) as f32;
        if let Some(rw) = crate::worldgen::region(self.seed) {
            return region_column(rw, x, z, top);
        }
        let (surface, si) = crate::nearfield::surface_at(self.seed, x, z);
        let w = &crate::worldgen::world(self.seed).wash;
        // Layers from the top down as (material, thickness, moisture).
        let mut down: Vec<(Mat, f32, f32)> = Vec::new();
        let strata = |from: f64, down: &mut Vec<(Mat, f32, f32)>| {
            let mut d = from;
            let end = from + DEPTH as f64;
            while d < end - 1e-6 {
                let l = w.layer_at(d);
                let bottom = (l.top + l.thickness).max(d + 0.01).min(end);
                let m = match l.deposit {
                    Deposit::AvHorizon => Mat::Silt,
                    Deposit::Caliche => Mat::Caliche,
                    Deposit::DebrisFlow => Mat::DebrisFlow,
                    Deposit::Sheetflood => Mat::Sheetflood,
                };
                // Desert subsoil holds a few percent water by mass.
                down.push((m, (bottom - d) as f32, 0.02));
                d = bottom;
            }
        };
        match surface {
            // Air-dry desert sand holds a few tenths of a percent of water: enough for a crumbling
            // edge a few centimetres high, not for a wall (the damp sand below holds one).
            Surface::BedSand => {
                down.push((Mat::Sand, 0.15, 0.003));
                down.push((Mat::Sand, DEPTH - 0.15, 0.06));
            }
            Surface::BarGravel => {
                down.push((Mat::Gravel, 0.3, 0.003));
                down.push((Mat::Gravel, 0.2, 0.04));
                down.push((Mat::Sand, DEPTH - 0.5, 0.06));
            }
            // A gentle bank the near field draws as fan surface (nearfield::surface_at_by): a thin
            // lag of stones over the strata at the bank's depth, not the fan's soft Av silt, which
            // wetted on that slope and slumped without end in the first real-time rain (OOM).
            Surface::Pavement if w.surface[si] == Surface::Bank => {
                down.push((Mat::Pavement, 0.03, 0.01));
                strata(crate::nearfield::bank_depth(self.seed, x, z) + 0.03, &mut down);
            }
            Surface::Pavement => {
                down.push((Mat::Pavement, 0.03, 0.01));
                strata(0.03, &mut down);
            }
            Surface::Bank => strata(crate::nearfield::bank_depth(self.seed, x, z), &mut down),
        }
        // Clip to DEPTH and turn bottom-up.
        let mut left = DEPTH;
        let mut segs = Vec::new();
        for (m, t, w) in down {
            let t = t.min(left);
            if t > 0.0 {
                segs.push(Seg { mat: m, thick: t, moisture: w, loose: false });
                left -= t;
            }
        }
        if left > 1e-6
            && let Some(s) = segs.last_mut()
        {
            s.thick += left;
        }
        segs.reverse();
        // Merge equal neighbours (same material and moisture) so columns stay short.
        let mut merged: Vec<Seg> = Vec::new();
        for s in segs {
            match merged.last_mut() {
                Some(t) if t.mat == s.mat && t.moisture == s.moisture => t.thick += s.thick,
                _ => merged.push(s),
            }
        }
        Column { datum: top - DEPTH, segs: merged, disturbed: false }
    }
}

/// The ground under a point of a generated region, from its fields (PG-G: the wash's strata,
/// pavement over silt over caliche, lay under every crest and canyon floor, and the spade met
/// caliche a few centimetres down everywhere):
/// - a dry lake: silt, crusted and dry on top, damp below;
/// - a wash thread's floor: bed sand, dry in its top 15 cm;
/// - other alluvium: bar gravel over sand;
/// - rock: a mantle of stony slope soil (colluvium), thick on gentle ground and a few centimetres
///   near the critical slope, over weathered rock.
fn region_column(rw: &crate::worldgen::RegionWorld, x: f64, z: f64, top: f32) -> Column {
    let (rx, rz) = (rw.origin[0] + x, rw.origin[1] + z);
    let s = rw.field.surface(rx, rz);
    let f = rw.field.fields(rx, rz);
    let mut down: Vec<(Mat, f32, f32)> = Vec::new();
    if f.playa {
        down.push((Mat::Silt, 0.1, 0.02));
        down.push((Mat::Silt, DEPTH - 0.1, 0.08));
    } else if s.wash >= 0.5 {
        if s.thread >= 0.5 {
            down.push((Mat::Sand, 0.15, 0.003));
            down.push((Mat::Sand, DEPTH - 0.15, 0.06));
        } else {
            down.push((Mat::Gravel, 0.3, 0.003));
            down.push((Mat::Gravel, 0.2, 0.04));
            down.push((Mat::Sand, DEPTH - 0.5, 0.06));
        }
    } else {
        let steep = (s.slope / s.critical_slope.max(0.1)).clamp(0.0, 1.0) as f32;
        let mantle = (0.8 - 0.75 * steep).clamp(0.05, 0.8);
        down.push((Mat::Colluvium, mantle, 0.02));
        down.push((Mat::Rock, DEPTH - mantle, 0.01));
    }
    let mut segs: Vec<Seg> =
        down.into_iter().rev().map(|(mat, thick, moisture)| Seg { mat, thick, moisture, loose: false }).collect();
    segs.retain(|s| s.thick > 0.0);
    Column { datum: top - DEPTH, segs, disturbed: false }
}

impl<B: Base> Base for &B {
    fn column(&self, c: Cell) -> Column {
        (*self).column(c)
    }
}

/// What a cut took out and what it cost.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cut {
    /// Material removed, by material: (volume m³, mass kg, mean moisture).
    pub taken: BTreeMap<Mat, (f32, f32, f32)>,
    /// Time a person needs for it (s): lifting the mass plus working the material (C8).
    pub effort_s: f32,
}

impl Cut {
    pub fn mass(&self) -> f32 {
        self.taken.values().map(|v| v.1).sum()
    }
    pub fn volume(&self) -> f32 {
        self.taken.values().map(|v| v.0).sum()
    }
    /// Time to swing the load off the spade: the lift again, and at least a second (C8).
    pub fn drop_effort_s(&self) -> f32 {
        (self.mass() * G * LIFT_M / POWER_W).max(1.0)
    }
}

/// Useful mechanical power a person keeps up while digging (W), and the lift per shovelful (m).
const POWER_W: f32 = 60.0;
const LIFT_M: f32 = 0.6;

pub struct Ground<B: Base> {
    base: B,
    cols: BTreeMap<Cell, Column>,
    /// Cells whose neighbourhood may be unstable.
    active: BTreeSet<Cell>,
    /// Cells whose surface changed since the last take_changed (for the tiles and meshes).
    changed: BTreeSet<Cell>,
    /// The base's top by cell, remembered: relaxation asks for it a few dozen times a cell, and a
    /// generated region's ground costs microseconds a sample (a pure function of the cell, so
    /// remembering changes nothing; cleared past TOPS_MAX).
    tops: std::cell::RefCell<std::collections::HashMap<Cell, f32>>,
    /// The base's surface layer by cell, remembered for relaxation the same way (building a
    /// generated column takes several band C samples; it was most of a ground tick's cost while
    /// sockets slumped, PG-G profile 2026-12-13).
    surfaces: std::cell::RefCell<std::collections::HashMap<Cell, Option<Seg>>>,
    /// The square of cells around the player where the ground moves: (centre, half-width).
    /// None moves everywhere (tests, previews).
    focus: Option<(Cell, i32)>,
    /// Cells woken outside the focus. They keep their state and wake when the focus reaches them.
    dormant: BTreeSet<Cell>,
}

const TOPS_MAX: usize = 1 << 20;

/// Half-width of the square around the player where the ground relaxes and stones come to life
/// (I7: spatial work is cut, never time). Outside it a slump waits, unchanged, for the player to
/// return. Without a bound one step on a generated range slope set off slump after slump down
/// and across it, each undermining stones whose sockets slumped in turn (PG-G dry run,
/// 2026-12-13: 400k cells, 1,100 stones, then out of memory).
pub const ACTIVE_RADIUS_M: f64 = 8.0;

impl<B: Base> Ground<B> {
    pub fn new(base: B) -> Self {
        Ground {
            base,
            cols: BTreeMap::new(),
            active: BTreeSet::new(),
            changed: BTreeSet::new(),
            tops: Default::default(),
            surfaces: Default::default(),
            focus: None,
            dormant: BTreeSet::new(),
        }
    }

    /// Centre the active square on (x, z) (I7). Dormant cells inside it wake; awake cells outside
    /// it go dormant. Cheap when the player stays within the same metre.
    pub fn set_focus(&mut self, x: f64, z: f64) {
        let centre = Self::cell_at(x, z);
        let half = (ACTIVE_RADIUS_M / CELL) as i32;
        // Re-sort only when the centre has moved a metre, so a walk does not rescan every tick.
        let step = (1.0 / CELL) as i32;
        if let Some((c, _)) = self.focus
            && (c.0 - centre.0).abs() < step
            && (c.1 - centre.1).abs() < step
        {
            return;
        }
        self.focus = Some((centre, half));
        let inside = |c: &Cell| (c.0 - centre.0).abs() <= half && (c.1 - centre.1).abs() <= half;
        let (wake, keep): (Vec<Cell>, Vec<Cell>) = self.dormant.iter().partition(|c| inside(c));
        let (stay, sleep): (Vec<Cell>, Vec<Cell>) = self.active.iter().partition(|c| inside(c));
        self.dormant = keep.into_iter().chain(sleep).collect();
        self.active = stay.into_iter().chain(wake).collect();
    }

    /// Whether cell c lies where the ground moves.
    pub fn in_focus(&self, c: Cell) -> bool {
        match self.focus {
            None => true,
            Some((f, half)) => (c.0 - f.0).abs() <= half && (c.1 - f.1).abs() <= half,
        }
    }

    /// Whether cell c has lost ground: its surface stands more than 2 mm below what the generator
    /// made (a dig, a slump's source, a footprint). Material laid on it is not a loss.
    pub fn lowered(&self, c: Cell) -> bool {
        self.height(c) < self.base_top(c) - 0.002
    }

    /// Cells waiting outside the active square.
    pub fn dormant(&self) -> usize {
        self.dormant.len()
    }

    pub fn cell_at(x: f64, z: f64) -> Cell {
        ((x / CELL).floor() as i32, (z / CELL).floor() as i32)
    }

    pub fn column(&self, c: Cell) -> Column {
        self.cols.get(&c).cloned().unwrap_or_else(|| self.base.column(c))
    }

    fn col_mut(&mut self, c: Cell) -> &mut Column {
        let base = &self.base;
        self.cols.entry(c).or_insert_with(|| base.column(c))
    }

    pub fn height(&self, c: Cell) -> f32 {
        self.cols.get(&c).map(Column::top).unwrap_or_else(|| self.base_top(c))
    }

    /// The generated ground's surface height at c (remembered).
    pub fn generated_top(&self, c: Cell) -> f32 {
        self.base_top(c)
    }

    /// The base's surface layer at c, remembered.
    fn base_surface(&self, c: Cell) -> Option<Seg> {
        if let Some(s) = self.surfaces.borrow().get(&c) {
            return *s;
        }
        let s = self.base.column(c).surface().copied();
        let mut m = self.surfaces.borrow_mut();
        if m.len() >= TOPS_MAX {
            m.clear();
        }
        m.insert(c, s);
        s
    }

    /// The base's top at c, remembered.
    fn base_top(&self, c: Cell) -> f32 {
        if let Some(t) = self.tops.borrow().get(&c) {
            return *t;
        }
        let t = self.base.top(c);
        let mut m = self.tops.borrow_mut();
        if m.len() >= TOPS_MAX {
            m.clear();
        }
        m.insert(c, t);
        t
    }

    /// Height of the over-steep face that falls from cell c toward (di, dj): the drop to the
    /// first step that is no steeper than `tan` (a cohesive face stands only if all of it is
    /// within the material's critical height, not each 2 cm step of it). The walk stops once the
    /// face passes `limit`, since the caller only asks whether it is within it (on a generated
    /// slope steeper than repose the face runs to the foot of the range otherwise).
    fn face_height(&self, c: Cell, di: i32, dj: i32, run: f32, tan: f32, limit: f32) -> f32 {
        let h0 = self.height(c);
        let mut prev = h0;
        let mut k = 1;
        loop {
            let h = self.height((c.0 + di * k, c.1 + dj * k));
            if prev - h <= tan * run || k >= 200 || h0 - prev > limit {
                return h0 - prev;
            }
            prev = h;
            k += 1;
        }
    }

    /// Cells held because something changed them.
    pub fn touched(&self) -> impl Iterator<Item = (&Cell, &Column)> {
        self.cols.iter()
    }

    /// Cells awake for relaxation.
    pub fn awake(&self) -> usize {
        self.active.len()
    }

    pub fn is_settled(&self) -> bool {
        self.active.is_empty()
    }

    /// Cut the ground in a disc of `radius` around (x, z) down by up to `depth` metres below its
    /// current surface, as a spade does. Returns what came out and the effort it took.
    pub fn dig(&mut self, x: f64, z: f64, radius: f64, depth: f32) -> Cut {
        let mut cut = Cut::default();
        let area = (CELL * CELL) as f32;
        let r = (radius / CELL).ceil() as i32;
        let (ci, cj) = Self::cell_at(x, z);
        let mut work = 0.0;
        for j in -r..=r {
            for i in -r..=r {
                let c = (ci + i, cj + j);
                let (cx, cz) = ((c.0 as f64 + 0.5) * CELL - x, (c.1 as f64 + 0.5) * CELL - z);
                if cx * cx + cz * cz > radius * radius {
                    continue;
                }
                let col = self.col_mut(c);
                col.disturbed = true;
                for s in col.take(depth) {
                    let p = s.mat.props();
                    let v = s.thick * area;
                    let m = v * p.density * (1.0 + s.moisture);
                    let e = cut.taken.entry(s.mat).or_insert((0.0, 0.0, 0.0));
                    e.2 = (e.2 * e.0 + s.moisture * v) / (e.0 + v);
                    e.0 += v;
                    e.1 += m;
                    // Working the material: the handbook rate is for a whole cycle at about
                    // POWER_W, so its inverse is energy per volume; the lift is counted on its own.
                    work += v * (POWER_W * 3600.0 / p.dig_m3_per_h);
                    work += m * G * LIFT_M;
                }
                self.wake(c);
            }
        }
        cut.effort_s = work / POWER_W;
        cut
    }

    /// Drop material in a disc around (x, z), loosened: it bulks by a quarter and lands dry-side up
    /// as it fell. It then slumps by relaxation.
    pub fn drop(&mut self, x: f64, z: f64, radius: f64, what: &Cut) {
        let r = (radius / CELL).ceil() as i32;
        let (ci, cj) = Self::cell_at(x, z);
        let mut cells = Vec::new();
        for j in -r..=r {
            for i in -r..=r {
                let cx = ((ci + i) as f64 + 0.5) * CELL - x;
                let cz = ((cj + j) as f64 + 0.5) * CELL - z;
                if cx * cx + cz * cz <= radius * radius {
                    cells.push((ci + i, cj + j));
                }
            }
        }
        let area = (CELL * CELL) as f32 * cells.len().max(1) as f32;
        for &c in &cells {
            let col = self.col_mut(c);
            col.disturbed = true;
            for (&mat, &(v, _, moist)) in &what.taken {
                // A pavement's stones and silt come apart when dug: they land as silt with
                // gravel in it; kept as one loose layer here.
                let mat = if mat == Mat::Pavement { Mat::Silt } else { mat };
                col.put(Seg { mat, thick: v / area * 1.25, moisture: moist, loose: true });
            }
            self.wake(c);
        }
    }

    /// Flowing water's work on the ground (G2, I8): over the cells whose centres lie in the
    /// rectangle [x0, x1) × [z0, z1), take `cut` metres off the top, then lay `sand` and `silt`
    /// metres of waterlaid grains: loose and saturated.
    pub fn water_work(&mut self, (x0, z0): (f64, f64), (x1, z1): (f64, f64), cut: f32, sand: f32, silt: f32) {
        // Cells whose centre lies in [x0, x1). Every 10 cm a centre falls exactly on a 5 cm water
        // cell's edge, where x1 of one and x0 of the next round differently: those cells took
        // the water's work twice or never, a grid of ridges and grooves (PG2 note). Snapping
        // both ends the same way gives each cell to exactly one water cell.
        let first = |v: f64| ((v / CELL) - 0.5 - 1e-6).ceil() as i32;
        let (i0, j0) = (first(x0), first(z0));
        let (i1, j1) = (first(x1), first(z1));
        for j in j0..j1 {
            for i in i0..i1 {
                let col = self.col_mut((i, j));
                col.disturbed = true;
                col.take(cut);
                // Waterlaid grains are as wet as they can hold (about a fifth by mass).
                col.put(Seg { mat: Mat::Sand, thick: sand, moisture: 0.2, loose: true });
                col.put(Seg { mat: Mat::Silt, thick: silt, moisture: 0.2, loose: true });
                self.wake((i, j));
            }
        }
    }

    /// A footfall (G5, C6): the sole presses the ground in an ellipse `len` by `width` metres
    /// centred on (x, z), its long axis along `heading` (radians, from +x toward +z). How far it
    /// sinks depends on what is underfoot. Loose dry grains also push a rim up around the print,
    /// and its walls then slump by the ground's own rules, so a print in dry sand softens to a
    /// dish while one in damp sand stays crisp. Returns the deepest sink (m).
    pub fn press(&mut self, x: f64, z: f64, heading: f64, len: f64, width: f64) -> f32 {
        let (a, b) = (len * 0.5, width * 0.5);
        let (ch, sh) = (heading.cos(), heading.sin());
        let r = (a / CELL).ceil() as i32 + 3;
        let (ci, cj) = Self::cell_at(x, z);
        let area = (CELL * CELL) as f32;
        let mut displaced = 0.0f32;
        let mut deepest = 0.0f32;
        let mut rim: Vec<(Cell, f32)> = Vec::new();
        for j in -r..=r {
            for i in -r..=r {
                let c = (ci + i, cj + j);
                let (px, pz) = ((c.0 as f64 + 0.5) * CELL - x, (c.1 as f64 + 0.5) * CELL - z);
                // In the sole's frame: u along the foot, v across it.
                let (u, v) = (px * ch + pz * sh, -px * sh + pz * ch);
                let e = (u / a).powi(2) + (v / b).powi(2);
                if e > 1.0 {
                    // A ring a few centimetres wide outside the sole takes what the sole pushes aside.
                    let (ua, vb) = (u / (a + 0.03), v / (b + 0.03));
                    if ua * ua + vb * vb <= 1.0 {
                        rim.push((c, 1.0));
                    }
                    continue;
                }
                let col = self.column(c);
                let Some(top) = col.surface().copied() else { continue };
                let sink = Self::sole_sink(top);
                // Heel and ball carry the weight; the arch and the edge of the sole press less.
                let ball = 1.0 - 0.35 * (-((u / a).powi(2) * 6.0)).exp();
                let d = sink * (1.0 - e.powi(3)) as f32 * ball as f32;
                if d < 2e-4 {
                    continue;
                }
                let col = self.col_mut(c);
                col.take(d);
                if d > 0.003 {
                    col.disturbed = true;
                }
                deepest = deepest.max(d);
                if top.moisture < 0.02 && top.mat.props().cohesion_dry < 500.0 {
                    displaced += d * area * 0.5;
                }
                self.wake(c);
            }
        }
        if displaced > 0.0 && !rim.is_empty() {
            let each = displaced / (rim.len() as f32 * area);
            for (c, _) in rim {
                let col = self.col_mut(c);
                let Some(top) = col.surface().copied() else { continue };
                col.put(Seg { thick: each, loose: true, ..top });
                col.disturbed = true;
                self.wake(c);
            }
        }
        deepest
    }

    /// How far a walking person's sole sinks into this surface (m): about 15 kPa under a heel at
    /// each step. Dry loose sand gives way (2 cm); damp sand holds (half a centimetre); wet sand and
    /// wet silt are soft; a dry silt crust, pavement and caliche barely mark.
    fn sole_sink(s: Seg) -> f32 {
        let wet = s.moisture;
        let d = match s.mat {
            Mat::Sand => {
                if wet >= 0.15 {
                    0.012
                } else if wet >= 0.03 {
                    0.006
                } else {
                    0.02
                }
            }
            Mat::Sheetflood => {
                if wet >= 0.03 {
                    0.005
                } else {
                    0.012
                }
            }
            Mat::Gravel => 0.008,
            Mat::Silt => {
                if wet >= 0.15 {
                    0.02
                } else if wet >= 0.05 {
                    0.008
                } else {
                    0.003
                }
            }
            Mat::Pavement | Mat::DebrisFlow | Mat::Colluvium => 0.002,
            Mat::Caliche | Mat::Rock => 0.0,
        };
        // Freshly dug or thrown ground is soft: the foot sinks further.
        if s.loose { d * 2.5 } else { d }
    }

    /// Lower cell c's surface to h where a stone's underside sat in it (G3). The generated world
    /// drew the ground through its stones, so the socket's volume was stone, not ground: nothing
    /// comes out. The walls are not woken; the stone holds them until it leaves (`stir`).
    pub fn carve(&mut self, c: Cell, h: f32) -> bool {
        let top = self.height(c);
        if top <= h + 1e-4 {
            return false;
        }
        let col = self.col_mut(c);
        col.take(top - h);
        col.disturbed = true;
        self.changed.insert(c);
        true
    }

    /// Let these cells and their neighbours fail again (a stone left the socket that held them).
    pub fn stir(&mut self, cells: &[Cell]) {
        for &c in cells {
            self.wake(c);
        }
    }

    /// Cells whose surface changed since the last call.
    pub fn take_changed(&mut self) -> BTreeSet<Cell> {
        std::mem::take(&mut self.changed)
    }

    /// Surface height of a disturbed cell at (x, z), if there is one (the player stands on it).
    pub fn disturbed_height(&self, x: f64, z: f64) -> Option<f32> {
        self.cols.get(&Self::cell_at(x, z)).filter(|c| c.disturbed).map(Column::top)
    }

    /// What a cut would take and cost, without making it.
    pub fn preview_dig(&self, x: f64, z: f64, radius: f64, depth: f32) -> Cut {
        let mut probe = Ground::new(&self.base);
        let r = (radius / CELL).ceil() as i32 + 1;
        let (ci, cj) = Self::cell_at(x, z);
        for j in -r..=r {
            for i in -r..=r {
                let c = (ci + i, cj + j);
                if let Some(col) = self.cols.get(&c) {
                    probe.cols.insert(c, col.clone());
                }
            }
        }
        probe.dig(x, z, radius, depth)
    }

    fn wake(&mut self, c: Cell) {
        self.changed.insert(c);
        for j in -1..=1 {
            for i in -1..=1 {
                let n = (c.0 + i, c.1 + j);
                if self.in_focus(n) {
                    self.active.insert(n);
                } else {
                    self.dormant.insert(n);
                }
            }
        }
    }

    /// One relaxation sweep over the active cells. Every unstable step to a lower neighbour sheds
    /// half its excess from the higher cell's top. Returns the volume moved (m³).
    pub fn relax(&mut self) -> f32 {
        let area = (CELL * CELL) as f32;
        // At most RELAX_BUDGET cells a sweep, in cell order; the rest stay awake for the next
        // (I7: under load spatial work is cut, never time).
        let mut cells: Vec<Cell> = Vec::with_capacity(self.active.len().min(RELAX_BUDGET));
        while cells.len() < RELAX_BUDGET {
            let Some(c) = self.active.pop_first() else { break };
            cells.push(c);
        }
        let mut moved = 0.0;
        const N: [(i32, i32, f32); 8] = [
            (1, 0, 1.0),
            (-1, 0, 1.0),
            (0, 1, 1.0),
            (0, -1, 1.0),
            (1, 1, std::f32::consts::SQRT_2),
            (-1, 1, std::f32::consts::SQRT_2),
            (1, -1, std::f32::consts::SQRT_2),
            (-1, -1, std::f32::consts::SQRT_2),
        ];
        for c in cells {
            let h = self.height(c);
            let top = match self.cols.get(&c) {
                Some(col) => col.surface().copied(),
                None => self.base_surface(c),
            };
            let Some(top) = top else { continue };
            let p = top.mat.props();
            let tan = p.repose_deg.to_radians().tan();
            let hc = top.critical_height();
            // Every lower neighbour the step to is unstable takes a share of the excess, in
            // proportion to it (thermal-erosion style), so slumps spread in a few sweeps.
            let mut out: Vec<(Cell, f32)> = Vec::new();
            let mut sum = 0.0;
            let mut most: f32 = 0.0;
            let base_c = self.base_top(c);
            for (di, dj, w) in N {
                let n = (c.0 + di, c.1 + dj);
                let dh = h - self.height(n);
                let run = CELL as f32 * w;
                // A step the generated ground already has has stood for centuries (a cut bank
                // is cemented and rooted): only what a change adds to it is unstable. Without
                // this one footprint beside a bank woke the whole bank, cell by cell, until the
                // game ran out of memory (49 GB, 2026-12-13).
                let allowed = (tan * run).max(base_c - self.base_top(n));
                // A tenth of a millimetre is settled: below that, rounding keeps cells awake.
                if dh <= allowed + 1e-4 {
                    continue;
                }
                // A cohesive face stands steeper than repose up to its critical height.
                if hc > 0.0 && self.face_height(c, di, dj, run, tan, hc) <= hc {
                    continue;
                }
                let excess = dh - allowed;
                out.push((n, excess));
                sum += excess;
                most = most.max(excess);
            }
            if out.is_empty() {
                continue;
            }
            // Shed half the largest excess, so no step overshoots past stable.
            let shed = most * 0.5;
            let segs = {
                let col = self.col_mut(c);
                col.disturbed = true;
                col.take(shed)
            };
            let got: f32 = segs.iter().map(|s| s.thick).sum();
            for (n, e) in out {
                let share = got * e / sum;
                let to = self.col_mut(n);
                to.disturbed = true;
                // The shed material, top layer first, split by share.
                let mut left = share;
                for s in segs.iter().rev() {
                    let t = (s.thick * e / sum).min(left);
                    left -= t;
                    to.put(Seg { thick: t, loose: true, ..*s });
                    moved += t * area;
                }
                self.wake(n);
            }
            self.wake(c);
        }
        moved
    }

    /// Relax until settled or `max_sweeps` pass; returns the sweeps used.
    pub fn settle(&mut self, max_sweeps: usize) -> usize {
        for k in 0..max_sweeps {
            if self.active.is_empty() {
                return k;
            }
            self.relax();
        }
        max_sweeps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat ground of one material, 1.2 m deep.
    struct Flat(Mat, f32);
    impl Base for Flat {
        fn column(&self, _c: Cell) -> Column {
            Column {
                datum: -DEPTH,
                segs: vec![Seg { mat: self.0, thick: DEPTH, moisture: self.1, loose: false }],
                disturbed: false,
            }
        }
    }

    /// Volume above the undisturbed surface (m³), and how many cells hold it.
    fn total(g: &Ground<Flat>) -> (f64, usize) {
        let v: f64 = g.touched().map(|(_, c)| c.segs.iter().map(|s| s.thick as f64).sum::<f64>() - DEPTH as f64).sum();
        (v * CELL * CELL, g.touched().count())
    }

    /// Steepest settled slope (degrees) along +x through row j, over cells that were touched.
    fn steepest(g: &Ground<Flat>, j: i32, i0: i32, i1: i32) -> f32 {
        let mut m: f32 = 0.0;
        for i in i0..i1 {
            let dh = (g.height((i, j)) - g.height((i + 1, j))).abs();
            m = m.max((dh / CELL as f32).atan().to_degrees());
        }
        m
    }

    /// Cut a straight trench of the given depth: cells x in [0, w) for rows -r..r.
    fn trench(g: &mut Ground<Flat>, depth: f32) {
        for j in -15..15 {
            for i in 0..15 {
                let c = (i, j);
                let col = g.col_mut(c);
                col.take(depth);
                col.disturbed = true;
                g.wake(c);
            }
        }
    }

    #[test]
    fn the_wash_base_top_matches_its_column() {
        // Base::top is a shortcut for column().top(); relaxation relies on them agreeing.
        let b = WashBase { seed: 1 };
        for c in [(0, 0), (-400, 300), (-870, 700), (123, -456), (-600, 250)] {
            let (a, t) = (b.top(c), b.column(c).top());
            assert!((a - t).abs() < 1e-5, "cell {c:?}: top {a}, column {t}");
        }
    }

    /// Sand with a generated vertical step 1 m high along x = 0 (higher for x < 0).
    struct Step;
    impl Base for Step {
        fn column(&self, c: Cell) -> Column {
            let lift = if c.0 < 0 { 1.0 } else { 0.0 };
            Column {
                datum: -DEPTH + lift,
                segs: vec![Seg { mat: Mat::Sand, thick: DEPTH, moisture: 0.0, loose: false }],
                disturbed: false,
            }
        }
    }

    #[test]
    fn a_footprint_beside_a_generated_bank_stays_local() {
        // The generated step stands; a print at its foot settles in its own few cells.
        let mut g = Ground::new(Step);
        g.press(0.15, 0.0, 0.0, 0.27, 0.10);
        let sweeps = g.settle(2_000);
        assert!(g.is_settled(), "still moving after {sweeps} sweeps");
        let n = g.touched().count();
        assert!(n < 400, "{n} cells touched");
    }

    /// Sand generated as a 45° slope falling toward +x, 40 m long: steeper than sand's repose, as
    /// a generated range's slopes are (they stand because the generator made them, not the sand).
    struct Slope(f32);
    impl Base for Slope {
        fn column(&self, c: Cell) -> Column {
            let top = self.0 - (c.0.clamp(-1000, 1000) as f32) * CELL as f32;
            Column {
                datum: top - DEPTH,
                segs: vec![Seg { mat: Mat::Sand, thick: DEPTH, moisture: 0.0, loose: false }],
                disturbed: false,
            }
        }
    }

    #[test]
    fn a_footprint_on_a_generated_slope_steeper_than_repose_stays_local() {
        // PG-G dry run, 2026-12-13: one step on a generated range slope woke cell after cell
        // down and across it (a tick of 19.6 s, then the machine ran out of memory).
        // At sea level and at a range's real height (f32 steps are 6e-5 m at 1 km).
        for lift in [1000.0, 0.0] {
            let mut g = Ground::new(Slope(lift));
            g.press(0.15, 0.0, 0.0, 0.27, 0.10);
            let sweeps = g.settle(2_000);
            assert!(g.is_settled(), "at {lift} m still moving after {sweeps} sweeps, {} awake", g.awake());
            // The rim's loose sand trickles down the face, as real sand does on rock steeper than
            // its repose, then stops: about 1,200 cells (measured), not the whole slope.
            let n = g.touched().count();
            assert!(n < 2_000, "at {lift} m {n} cells touched");
        }
    }

    #[test]
    fn a_slump_outside_the_active_square_waits_then_ends_as_if_it_never_had() {
        // I7: ground away from the player keeps its state, and moves on when they come near.
        let mut free = Ground::new(Slope(1000.0));
        free.press(20.15, 0.0, 0.0, 0.27, 0.10);
        free.settle(2_000);

        let mut g = Ground::new(Slope(1000.0));
        g.set_focus(0.0, 0.0);
        g.press(20.15, 0.0, 0.0, 0.27, 0.10);
        g.settle(2_000);
        assert!(g.is_settled() && g.dormant() > 0, "{} awake, {} dormant", g.awake(), g.dormant());
        let waiting = g.touched().count();
        assert!(waiting < 300, "{waiting} cells touched while out of focus");

        g.set_focus(20.0, 0.0);
        let sweeps = g.settle(2_000);
        assert!(g.is_settled() && g.dormant() == 0, "{} awake, {} dormant after {sweeps}", g.awake(), g.dormant());
        let a: Vec<_> = g.touched().map(|(c, col)| (*c, col.top().to_bits())).collect();
        let b: Vec<_> = free.touched().map(|(c, col)| (*c, col.top().to_bits())).collect();
        assert_eq!(a, b, "the waited slump ended differently");
    }

    #[test]
    fn water_work_over_adjacent_water_cells_touches_each_cell_once() {
        // 5 cm water cells handing 1 cm of sand each to 2 cm ground cells, as the engine does.
        let mut g = Ground::new(Flat(Mat::Sand, 0.0));
        let wc = 0.05;
        for k in -40..40 {
            for l in -4..4 {
                let lo = (k as f64 * wc, l as f64 * wc);
                g.water_work(lo, (lo.0 + wc, lo.1 + wc), 0.0, 0.01, 0.0);
            }
        }
        for i in -90..90 {
            let h = g.height((i, 0));
            assert!((h - 0.01).abs() < 1e-5, "cell {i} raised {h}");
        }
    }

    #[test]
    fn dry_sand_slumps_to_its_angle_of_repose() {
        // C7: a vertical cut in dry sand does not stand; it fails back to about 33°.
        let mut g = Ground::new(Flat(Mat::Sand, 0.0));
        trench(&mut g, 0.3);
        let sweeps = g.settle(20_000);
        assert!(g.is_settled(), "still moving after {sweeps} sweeps");
        let a = steepest(&g, 0, -20, 20);
        assert!((a - 33.0).abs() < 4.0, "settled face {a:.1}°");
    }

    #[test]
    fn damp_sand_holds_a_wall() {
        // C7: the same cut in damp sand stands vertical (Culmann height about 0.6 m).
        let mut g = Ground::new(Flat(Mat::Sand, 0.06));
        trench(&mut g, 0.3);
        g.settle(20_000);
        let a = steepest(&g, 0, -20, 20);
        assert!(a > 80.0, "damp sand face {a:.1}°");
        assert!(Mat::Sand.critical_height(0.06) > 0.3 && Mat::Sand.critical_height(0.0) == 0.0);
    }

    #[test]
    fn silt_with_clay_stands_and_gravel_slides() {
        // C7: the clay-bearing Av silt holds a dry cut; bar gravel runs down to its repose angle.
        let mut g = Ground::new(Flat(Mat::Silt, 0.01));
        trench(&mut g, 0.4);
        g.settle(20_000);
        assert!(steepest(&g, 0, -20, 20) > 80.0);
        let mut g = Ground::new(Flat(Mat::Gravel, 0.0));
        trench(&mut g, 0.3);
        g.settle(20_000);
        let a = steepest(&g, 0, -20, 20);
        assert!((a - 38.0).abs() < 4.0, "gravel face {a:.1}°");
    }

    #[test]
    fn a_dropped_heap_spreads_into_a_cone_and_keeps_its_mass() {
        let mut g = Ground::new(Flat(Mat::Sand, 0.0));
        let cut = g.dig(0.0, 0.0, 0.1, 0.1);
        let v0 = cut.volume();
        g.drop(0.5, 0.0, 0.03, &cut);
        let (before, _) = total(&g);
        g.settle(50_000);
        assert!(g.is_settled());
        let (after, n) = total(&g);
        // Relaxation moves material and never makes or loses it, to f32 rounding in each column
        // (about 1e-7 m on 1.2 m).
        let tol = n as f64 * 2e-7 * CELL * CELL;
        assert!((before - after).abs() < tol, "volume changed by relaxation: {before} -> {after} (tolerance {tol})");
        // Bulking: what was dropped is a quarter more than what was cut.
        assert!((before - v0 as f64 * 0.25).abs() < 1e-6, "{before} vs {}", v0 * 0.25);
        // The heap sits at cell (25, 0); its flanks stand at the repose angle, not flatter.
        let a = steepest(&g, 0, 10, 40);
        assert!(a > 28.0 && a < 37.0, "heap flank {a:.1}°");
    }

    #[test]
    fn thrown_damp_spoil_slumps_though_the_damp_ground_held_a_wall() {
        // C7: damp sand stands in a cut, but the same sand thrown on a heap has lost its fabric
        // and runs down to a heap, not a column.
        let mut g = Ground::new(Flat(Mat::Sand, 0.06));
        for _ in 0..6 {
            let cut = g.dig(0.0, 0.0, 0.098, 0.1);
            g.drop(0.6, 0.0, 0.147, &cut);
            g.settle(400);
        }
        g.settle(50_000);
        assert!(g.is_settled());
        let base = 0.0;
        let (mut peak, mut reach) = (0.0f32, 0.0f64);
        for (c, col) in g.touched() {
            let (x, z) = ((c.0 as f64 + 0.5) * CELL - 0.6, (c.1 as f64 + 0.5) * CELL);
            let h = col.top() - base;
            if x * x + z * z < 0.36 {
                peak = peak.max(h);
                if h > 0.002 {
                    reach = reach.max((x * x + z * z).sqrt());
                }
            }
        }
        let slope = (peak as f64 / reach).atan().to_degrees();
        assert!(peak > 0.05 && slope < 45.0, "heap {peak:.3} m high over {reach:.3} m: {slope:.1}°");
        // The hole's walls still stand steeper than the angle of repose.
        let wall = steepest(&g, 0, -12, 0);
        assert!(wall > 45.0, "hole wall {wall:.1}°");
    }

    #[test]
    fn effort_follows_mass_and_hardness() {
        // C8: twice the volume of the same material takes twice as long; caliche takes far longer
        // than sand for the same volume.
        let mut sand = Ground::new(Flat(Mat::Sand, 0.0));
        let a = sand.dig(0.0, 0.0, 0.1, 0.05);
        let b = sand.dig(1.0, 0.0, 0.1, 0.1);
        assert!((b.effort_s / a.effort_s - 2.0).abs() < 0.05, "{} vs {}", a.effort_s, b.effort_s);
        let mut cal = Ground::new(Flat(Mat::Caliche, 0.0));
        let c = cal.dig(0.0, 0.0, 0.1, 0.05);
        assert!(c.effort_s > 30.0 * a.effort_s, "caliche {} s, sand {} s", c.effort_s, a.effort_s);
        // A spadeful of sand (about 3 litres) takes a few seconds, as in life.
        let mut s = Ground::new(Flat(Mat::Sand, 0.0));
        let one = s.dig(0.0, 0.0, 0.098, 0.1);
        assert!(one.volume() > 0.0025 && one.volume() < 0.0035, "{} m³", one.volume());
        assert!(one.effort_s > 3.0 && one.effort_s < 10.0, "{} s", one.effort_s);
    }

    #[test]
    fn relaxation_is_deterministic() {
        let run = || {
            let mut g = Ground::new(Flat(Mat::Sand, 0.0));
            let cut = g.dig(0.0, 0.0, 0.15, 0.2);
            g.drop(0.3, 0.1, 0.05, &cut);
            g.settle(50_000);
            g.touched().map(|(c, col)| (*c, col.top().to_bits())).collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }
    #[test]
    fn a_footprint_in_dry_sand_is_deep_and_softens_one_in_damp_sand_stays_crisp() {
        // Dry bed sand: a 2 cm print with a rim; its walls slump to repose.
        let mut g = Ground::new(Flat(Mat::Sand, 0.003));
        let d = g.press(0.0, 0.0, 0.0, 0.27, 0.1);
        assert!((0.015..0.03).contains(&d), "dry sand print {d} m");
        let rim = (-15..15).map(|i| g.height((i, 3))).fold(f32::MIN, f32::max);
        assert!(rim > 0.001, "no rim: {rim}");
        g.settle(200);
        assert!(steepest(&g, 0, -12, 12) <= 33.5, "dry walls stand at {}", steepest(&g, 0, -12, 12));
        let floor = g.height((0, 0));
        assert!(floor < -0.008, "print filled in to {floor}");
        // Damp sand: shallower, no rim, and the walls hold.
        let mut g = Ground::new(Flat(Mat::Sand, 0.06));
        let d = g.press(0.0, 0.0, 0.0, 0.27, 0.1);
        assert!((0.003..0.008).contains(&d), "damp sand print {d} m");
        let shape = |g: &Ground<Flat>| {
            (-8..8).flat_map(|j| (-12..12).map(move |i| (i, j))).map(|c| g.height(c)).collect::<Vec<_>>()
        };
        let before = shape(&g);
        g.settle(200);
        let moved = before.iter().zip(shape(&g)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(moved < 1e-4, "damp walls slumped by {moved} m");
        assert_eq!((-15..15).map(|i| g.height((i, 3))).fold(f32::MIN, f32::max), 0.0);
        // Caliche takes no print; a dry silt crust only a few millimetres.
        assert_eq!(Ground::new(Flat(Mat::Caliche, 0.02)).press(0.0, 0.0, 0.0, 0.27, 0.1), 0.0);
        assert!(Ground::new(Flat(Mat::Silt, 0.02)).press(0.0, 0.0, 0.0, 0.27, 0.1) < 0.004);
    }
}

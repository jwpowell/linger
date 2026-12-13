//! The inputs band B is handed for one region (W6): uplift, rock column, climate, base level and
//! duration, in the format the planet pass (band A, W8) will later produce. W6 reads them from a
//! hand-set file (`regions/*.json`); the generator holds no coordinates or landform names of its own
//! (I18), so a different file is a different region with no code change.

use serde::{Deserialize, Serialize};

use crate::det::{self, Hasher};

/// Everything band B needs for a region. Lengths in metres, times in years, x east and z south
/// from the region's north-west corner (z grows southward, as in the site frame).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegionInput {
    pub name: String,
    /// Side of the square region (m).
    pub size_m: f64,
    /// Elevation all drainage runs to: ground at or below it is lake floor (m).
    pub base_level_m: f64,
    /// Blocks rising or sinking along faults; their rates add.
    pub blocks: Vec<Block>,
    pub rock: RockColumn,
    pub climate: Climate,
    /// How long the processes have run (years), and the step band B takes through it.
    pub duration_yr: f64,
    pub step_yr: f64,
    /// Erodibility of loose sediment, and the transport capacity coefficient (1/yr) in
    /// capacity = c A S (m³/yr, scaled with rain like K), which sets where the load is laid.
    pub sediment: Sediment,
    /// Linear hillslope diffusivity (m²/yr).
    pub diffusivity_m2_yr: f64,
    /// Region edges ("north", "south", "east", "west") open to a river beyond at base level; the
    /// others are closed, so water reaching them stays in the region.
    #[serde(default)]
    pub open_edges: Vec<String>,
}

/// A fault-bounded block: ground on the `up` side of the fault line rises at `rate` at the fault,
/// falling off linearly to zero `width` metres away (the back-tilt of a tilted block); ground on the
/// other side sinks at `hanging_rate`, falling off over `hanging_width`. Along the strike the motion
/// tapers to zero over `taper` metres past each end of the trace.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Block {
    pub fault: [[f64; 2]; 2],
    /// +1: the block lies to the left of the trace walking from its first point to its second
    /// (with x east and z south), -1: to the right.
    pub side: f64,
    pub rate_m_yr: f64,
    pub width_m: f64,
    pub hanging_rate_m_yr: f64,
    pub hanging_width_m: f64,
    pub taper_m: f64,
}

/// Layered rock over a basement. The column's top lies at `top_m` at the region's origin and dips
/// along `dip_toward` (a unit vector in x, z) by `dip_slope` metres per metre. The rock rises with
/// the block that carries it, so a tilted block tilts its beds too.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RockColumn {
    pub top_m: f64,
    pub dip_toward: [f64; 2],
    pub dip_slope: f64,
    /// From the top down.
    pub layers: Vec<Layer>,
    pub basement: Layer,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    /// Ignored for the basement.
    pub thickness_m: f64,
    /// Stream-power erodibility K for m = 0.5, n = 1 (1/yr).
    pub erodibility: f64,
    /// Steepest slope the rock stands at before it fails (rise over run).
    pub critical_slope: f64,
    /// Spacing of joints (m): the size of the blocks it breaks into.
    pub joint_spacing_m: f64,
    /// A plain linear-sRGB tint for the form view.
    pub tint: [f64; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Climate {
    pub rain_mm_yr: f64,
    /// Rain the erodibilities are quoted for (mm/yr); K scales with the square root of the ratio.
    pub reference_rain_mm_yr: f64,
    /// Toward which the prevailing wind blows, a unit vector in x, z, and its mean speed (m/s).
    pub wind_toward: [f64; 2],
    pub wind_m_s: f64,
    /// Open-water evaporation (mm/yr) and the share of rain that runs off: a closed hollow whose
    /// floor would evaporate more than its catchment sends never fills to its spill.
    pub evaporation_mm_yr: f64,
    pub runoff_ratio: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sediment {
    pub erodibility: f64,
    pub deposition: f64,
    pub critical_slope: f64,
    /// Share of the load fine enough to reach a lake floor.
    pub fines: f64,
}

impl RegionInput {
    pub fn from_json(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text)
    }

    /// Hash of every input value, joined with the generator version into every pin and cache key.
    pub fn hash(&self) -> u64 {
        let mut h = Hasher::default();
        h.u64(crate::GENERATOR_VERSION as u64);
        h.f64s(&[self.size_m, self.base_level_m, self.duration_yr, self.step_yr, self.diffusivity_m2_yr]);
        for b in &self.blocks {
            h.f64s(&[b.fault[0][0], b.fault[0][1], b.fault[1][0], b.fault[1][1], b.side, b.rate_m_yr, b.width_m]);
            h.f64s(&[b.hanging_rate_m_yr, b.hanging_width_m, b.taper_m]);
        }
        let r = &self.rock;
        h.f64s(&[r.top_m, r.dip_toward[0], r.dip_toward[1], r.dip_slope]);
        for l in r.layers.iter().chain(std::iter::once(&r.basement)) {
            h.f64s(&[l.thickness_m, l.erodibility, l.critical_slope, l.joint_spacing_m]);
        }
        let c = &self.climate;
        h.f64s(&[
            c.rain_mm_yr,
            c.reference_rain_mm_yr,
            c.wind_toward[0],
            c.wind_toward[1],
            c.wind_m_s,
            c.evaporation_mm_yr,
            c.runoff_ratio,
        ]);
        let s = &self.sediment;
        h.f64s(&[s.erodibility, s.deposition, s.critical_slope, s.fines]);
        for e in &self.open_edges {
            h.u64(crate::det::hash(0, 0, e.len() as i64, e.as_bytes()[0] as i64, 0, 0));
        }
        h.finish()
    }

    /// Rock uplift rate at (x, z) (m/yr; negative where the ground sinks).
    pub fn uplift(&self, x: f64, z: f64) -> f64 {
        let mut u = 0.0;
        for b in &self.blocks {
            let [a, e] = b.fault;
            let (dx, dz) = (e[0] - a[0], e[1] - a[1]);
            let len = (dx * dx + dz * dz).sqrt();
            let (tx, tz) = (dx / len, dz / len);
            // Along the trace from its first point, and across it: positive on the block's side.
            let along = (x - a[0]) * tx + (z - a[1]) * tz;
            let across = ((x - a[0]) * tz - (z - a[1]) * tx) * b.side;
            let past = if along < 0.0 {
                -along
            } else if along > len {
                along - len
            } else {
                0.0
            };
            let taper = if b.taper_m > 0.0 {
                (1.0 - past / b.taper_m).max(0.0)
            } else if past > 0.0 {
                0.0
            } else {
                1.0
            };
            let v = if across >= 0.0 {
                b.rate_m_yr * (1.0 - across / b.width_m).max(0.0)
            } else {
                b.hanging_rate_m_yr * (1.0 + across / b.hanging_width_m).max(0.0)
            };
            u += v * taper;
        }
        u
    }

    /// Index of the layer (into `rock.layers`, `layers.len()` for the basement) found at elevation
    /// `y` at (x, z) after the rock there has risen `risen` metres.
    pub fn layer_at(&self, x: f64, z: f64, y: f64, risen: f64) -> usize {
        let r = &self.rock;
        let top = r.top_m - r.dip_slope * (x * r.dip_toward[0] + z * r.dip_toward[1]) + risen;
        let mut depth = top - y;
        for (i, l) in r.layers.iter().enumerate() {
            if depth < l.thickness_m {
                return i;
            }
            depth -= l.thickness_m;
        }
        r.layers.len()
    }

    pub fn layer(&self, i: usize) -> &Layer {
        self.rock.layers.get(i).unwrap_or(&self.rock.basement)
    }

    /// Erodibility scaled by the climate's rain.
    pub fn rain_factor(&self) -> f64 {
        (self.climate.rain_mm_yr / self.climate.reference_rain_mm_yr).sqrt()
    }

    /// Low initial roughness (m) that seeds the drainage before uplift organises it.
    pub fn initial_roughness(&self, seed: u64, x: f64, z: f64) -> f64 {
        2.0 * det::fbm3(seed, 0x5245_4749, [x, 0.0, z], 1.0 / 2000.0, 5)
    }
}

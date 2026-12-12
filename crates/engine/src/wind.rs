//! G4 (S7 wind and S5 plants): the local wind over the patch and the shrubs it moves.
//!
//! - **Regional wind** follows the desert's day: calm before dawn, rising after the surface heats,
//!   strongest in mid-afternoon, dying after sunset, with slow synoptic swings from the seed. A
//!   dev `env.weather` wind overrides it.
//! - **Local wind** on a 4 m grid: speed-up on rises and shelter in hollows and behind upwind
//!   ground (a Winstral-style upwind exposure index), a log-law profile over sand with roughness
//!   z0, and gusts as frozen turbulence advected with the mean wind (Taylor's hypothesis), so a
//!   gust is seen moving across the ground and through the shrubs in turn.
//! - **Shrubs** are damped oscillators driven by drag from the wind at their crown, so they lean
//!   with the wind, ring after gusts and move in waves as gusts pass.
//! - **Sand** moves when the friction velocity passes Bagnold's threshold for the bed; the saltation
//!   flux (Owen/Kawamura form) drives the blowing-sand layer the renderer draws.
//!
//! Driven only by the tick count and the seed, so replays match (I7, I8).

use glam::{DVec2, DVec3};
use linger_planet::det;

use crate::worldgen;

pub const KARMAN: f64 = 0.4;
/// Aerodynamic roughness of a sparse-shrub sand fan (m).
pub const Z0: f64 = 0.002;
/// Threshold friction velocity for fine desert sand (Bagnold), m/s.
pub const USTAR_THRESHOLD: f64 = 0.26;
const AIR_DENSITY: f64 = 1.1;
const GRID: usize = 64;
const CELL: f64 = 4.0;
const TURBULENCE: f64 = 0.28;
const GUST_LENGTH_M: f64 = 40.0;
const GUST_TIME_S: f64 = 12.0;
const T_GUST: u64 = 0x5749_4e44_0001;
const T_SYN: u64 = 0x5749_4e44_0002;
const T_VEER: u64 = 0x5749_4e44_0003;

/// The regional 10 m wind at planet time `t` with the local solar hour `hour`: speed (m/s) and the
/// direction it blows toward, as a unit vector in the local frame (x east, z south).
pub fn regional(seed: u64, t: f64, hour: f64) -> (f64, DVec2) {
    // Diurnal: mixing from surface heating; peak about 15:00, calm 22:00 to 07:00.
    let d = ((hour - 9.0) / 12.0).clamp(0.0, 1.0);
    let day = (d * std::f64::consts::PI).sin().max(0.0);
    let day = day * day.sqrt();
    let syn = det::fbm3(seed, T_SYN, [t / 172_800.0, 0.3, 0.7], 1.0, 3); // swings over days
    let speed = (1.2 + 5.5 * day) * (1.0 + 0.45 * syn);
    // Prevailing wind from the west-southwest, veering slowly.
    let ang = (250.0 + 40.0 * det::fbm3(seed, T_VEER, [t / 86_400.0, 0.1, 0.9], 1.0, 2)).to_radians();
    // Meteorological "from" angle (0 = from north, clockwise) to a "toward" vector: x east, z south.
    let toward = DVec2::new(-ang.sin(), ang.cos());
    (speed.max(0.0), toward)
}

/// Upwind exposure and terrain speed-up on a grid over the patch, for one wind direction.
pub struct Field {
    dir: DVec2,
    factor: Vec<f64>,
}

impl Field {
    pub fn new(seed: u64, dir: DVec2) -> Field {
        let half = GRID as f64 * CELL * 0.5;
        let h = |x: f64, z: f64| worldgen::ground_height(seed, x, z);
        let mut factor = vec![1.0; GRID * GRID];
        for j in 0..GRID {
            for i in 0..GRID {
                let (x, z) = (-half + (i as f64 + 0.5) * CELL, -half + (j as f64 + 0.5) * CELL);
                let z0 = h(x, z);
                // Shelter: the steepest upwind rise within 60 m (Winstral's Sx, as a slope).
                let mut sx: f64 = -1.0;
                for k in 1..=15 {
                    let d = k as f64 * 4.0;
                    let up = h(x - dir.x * d, z - dir.y * d);
                    sx = sx.max((up - z0) / d);
                }
                // Rises speed the wind up and hollows slow it (Jackson-Hunt, to first order).
                let mut ring = 0.0;
                for (ox, oz) in [(12.0, 0.0), (-12.0, 0.0), (0.0, 12.0), (0.0, -12.0)] {
                    ring += h(x + ox, z + oz);
                }
                let rel = z0 - ring * 0.25;
                let f = (1.0 + 0.8 * rel / 12.0) * (1.0 - 4.0 * sx.max(0.0)).max(0.35);
                factor[j * GRID + i] = f.clamp(0.3, 1.6);
            }
        }
        Field { dir, factor }
    }

    pub fn dir(&self) -> DVec2 {
        self.dir
    }

    fn factor_at(&self, x: f64, z: f64) -> f64 {
        let half = GRID as f64 * CELL * 0.5;
        let fx = ((x + half) / CELL - 0.5).clamp(0.0, (GRID - 1) as f64);
        let fz = ((z + half) / CELL - 0.5).clamp(0.0, (GRID - 1) as f64);
        let (i, j) = ((fx as usize).min(GRID - 2), (fz as usize).min(GRID - 2));
        let (tx, tz) = (fx - i as f64, fz - j as f64);
        let f = |a: usize, b: usize| self.factor[b * GRID + a];
        let top = f(i, j) + (f(i + 1, j) - f(i, j)) * tx;
        let bot = f(i, j + 1) + (f(i + 1, j + 1) - f(i, j + 1)) * tx;
        top + (bot - top) * tz
    }
}

/// The wind state for one tick.
pub struct Wind {
    pub seed: u64,
    /// Regional 10 m speed (m/s) and the direction it blows toward.
    pub speed10: f64,
    pub dir: DVec2,
    pub t: f64,
    field: Field,
}

impl Wind {
    pub fn new(seed: u64) -> Wind {
        let dir = DVec2::new(1.0, 0.0);
        Wind { seed, speed10: 0.0, dir, t: 0.0, field: Field::new(seed, dir) }
    }

    /// Set the regional wind for this tick; the exposure grid is rebuilt when the direction moves
    /// by more than about 3 degrees.
    pub fn update(&mut self, t: f64, speed10: f64, dir: DVec2) {
        self.t = t;
        self.speed10 = speed10;
        self.dir = dir.normalize_or(DVec2::X);
        if self.field.dir().dot(self.dir) < 0.9986 {
            self.field = Field::new(self.seed, self.dir);
        }
    }

    /// Gust factor (around 1) at a point: frozen turbulence carried with the mean wind.
    fn gust(&self, x: f64, z: f64) -> f64 {
        let u = self.speed10.max(0.5);
        let (ax, az) = (x - self.dir.x * u * self.t, z - self.dir.y * u * self.t);
        // Stretch along the wind: gusts are longer than wide.
        let along = ax * self.dir.x + az * self.dir.y;
        let across = -ax * self.dir.y + az * self.dir.x;
        let n = det::fbm3(
            self.seed,
            T_GUST,
            [along / (GUST_LENGTH_M * 1.8), across / GUST_LENGTH_M, self.t / GUST_TIME_S],
            1.0,
            3,
        );
        (1.0 + TURBULENCE * 2.2 * n).max(0.1)
    }

    /// Mean 10 m speed at a point, with terrain and gusts (m/s).
    pub fn speed10_at(&self, x: f64, z: f64) -> f64 {
        self.speed10 * self.field.factor_at(x, z) * self.gust(x, z)
    }

    pub fn ustar_at(&self, x: f64, z: f64) -> f64 {
        KARMAN * self.speed10_at(x, z) / (10.0 / Z0).ln()
    }

    /// Wind velocity at height `h` above the ground (m/s), log law.
    pub fn at(&self, x: f64, z: f64, h: f64) -> DVec3 {
        let us = self.ustar_at(x, z);
        let u = us / KARMAN * (h.max(Z0 * 1.5) / Z0).ln();
        DVec3::new(self.dir.x * u, 0.0, self.dir.y * u)
    }

    /// Saltation mass flux (kg/m/s) at a point (Owen 1964 form with Kawamura's threshold factor).
    pub fn sand_flux(&self, x: f64, z: f64) -> f64 {
        let us = self.ustar_at(x, z);
        if us <= USTAR_THRESHOLD {
            return 0.0;
        }
        let r = USTAR_THRESHOLD / us;
        2.6 * AIR_DENSITY / 9.81 * us * us * us * (1.0 - r) * (1.0 + r) * (1.0 + r)
    }
}

/// A shrub's lean: a damped oscillator about its base driven by drag at the crown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sway {
    /// Lean vector (rad): direction and angle of the crown's tilt.
    pub lean: DVec2,
    pub vel: DVec2,
}

pub struct Shrub {
    pub id: String,
    pub pos: DVec3,
    pub size: f64,
    pub omega: f64,
    pub sway: Sway,
}

/// Lean per (m/s)² of crown wind: about 10 degrees at 10 m/s.
const DRAG_LEAN: f64 = 0.0017;
const DAMPING: f64 = 0.15;

pub fn step(shrubs: &mut [Shrub], wind: &Wind, dt: f64) {
    for s in shrubs {
        let v = wind.at(s.pos.x, s.pos.z, s.size * 0.7);
        let u = DVec2::new(v.x, v.z);
        let target = u * u.length() * DRAG_LEAN;
        let w = s.omega;
        let acc = (target - s.sway.lean) * (w * w) - s.sway.vel * (2.0 * DAMPING * w);
        s.sway.vel += acc * dt;
        s.sway.lean += s.sway.vel * dt;
    }
}

/// Natural frequency of a shrub (rad/s): smaller shrubs ring faster (about 2 Hz at 0.5 m, 1 Hz at 1.6 m).
pub fn natural_omega(size: f64) -> f64 {
    std::f64::consts::TAU * 1.4 / size.max(0.2).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_sand_moves_below_threshold() {
        let mut w = Wind::new(1);
        w.update(0.0, 3.0, DVec2::X);
        assert!(w.ustar_at(0.0, 0.0) < USTAR_THRESHOLD);
        assert_eq!(w.sand_flux(0.0, 0.0), 0.0);
    }

    #[test]
    fn flux_grows_about_as_ustar_cubed() {
        let mut w = Wind::new(1);
        w.update(0.0, 12.0, DVec2::X);
        let (a, ua) = (w.sand_flux(0.0, 0.0), w.ustar_at(0.0, 0.0));
        w.update(0.0, 24.0, DVec2::X);
        let (b, ub) = (w.sand_flux(0.0, 0.0), w.ustar_at(0.0, 0.0));
        let ratio = b / a;
        // Above threshold the (1 - r)(1 + r)^2 factor sits close to 1, so the ratio is near (ub/ua)^3.
        assert!(ratio > (ub / ua).powi(2) && ratio < (ub / ua).powi(4), "ratio {ratio}");
    }

    #[test]
    fn log_law_increases_with_height() {
        let mut w = Wind::new(1);
        w.update(0.0, 8.0, DVec2::X);
        let low = w.at(5.0, 5.0, 0.3).length();
        let high = w.at(5.0, 5.0, 2.0).length();
        assert!(high > low && low > 0.0);
    }

    #[test]
    fn shrub_settles_to_its_drag_lean() {
        let mut w = Wind::new(1);
        w.update(0.0, 10.0, DVec2::X);
        let size = 1.0;
        let mut s =
            vec![Shrub { id: "s".into(), pos: DVec3::ZERO, size, omega: natural_omega(size), sway: Sway::default() }];
        for _ in 0..60 * 30 {
            step(&mut s, &w, 1.0 / 60.0);
        }
        let v = w.at(0.0, 0.0, size * 0.7).length();
        let want = v * v * DRAG_LEAN;
        assert!((s[0].sway.lean.length() - want).abs() < want * 0.02);
        assert!(s[0].sway.lean.x > 0.0, "leans downwind");
    }
}

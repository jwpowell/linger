//! Astronomy fixed at save creation (S1 global pass, used by S7): the planet's day, year, axial
//! tilt and orbit, and its moon. Drawn from narrow ranges around Earth's values so the POC sky
//! stays familiar; the ranges widen when other planet classes arrive.

use serde::{Deserialize, Serialize};

use crate::det;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Astronomy {
    /// Sidereal rotation period (s).
    pub sidereal_day_s: f64,
    /// Orbital period (s).
    pub year_s: f64,
    /// Axial tilt (degrees).
    pub obliquity_deg: f64,
    pub eccentricity: f64,
    /// Longitude of perihelion measured from the northern spring equinox (degrees).
    pub perihelion_deg: f64,
    /// Mean planet-sun distance (m) and solar luminosity relative to the Sun.
    pub semi_major_axis_m: f64,
    pub star_luminosity: f64,
    pub star_radius_m: f64,
    pub star_temperature_k: f64,
    /// The moon: sidereal orbital period (s), distance (m), radius (m), inclination (degrees),
    /// geometric albedo, and the phase angle at planet time zero (degrees).
    pub moon_period_s: f64,
    pub moon_distance_m: f64,
    pub moon_radius_m: f64,
    pub moon_inclination_deg: f64,
    pub moon_albedo: f64,
    pub moon_phase0_deg: f64,
}

const T_ASTRO: u64 = 301;

impl Astronomy {
    pub fn generate(seed: u64) -> Astronomy {
        let r = |k: i64, lo: f64, hi: f64| lo + (hi - lo) * det::unit(det::hash(seed, T_ASTRO, k, 0, 0, 0));
        Astronomy {
            sidereal_day_s: r(0, 0.95, 1.05) * 86_164.1,
            year_s: r(1, 0.92, 1.08) * 31_558_149.8,
            obliquity_deg: r(2, 18.0, 28.0),
            eccentricity: r(3, 0.004, 0.03),
            perihelion_deg: r(4, 0.0, 360.0),
            semi_major_axis_m: 1.495_978_707e11 * r(5, 0.97, 1.03),
            star_luminosity: 1.0,
            star_radius_m: 6.957e8,
            star_temperature_k: 5772.0,
            moon_period_s: r(6, 25.0, 30.0) * 86_400.0,
            moon_distance_m: r(7, 3.6e8, 4.0e8),
            moon_radius_m: r(8, 1.6e6, 1.9e6),
            moon_inclination_deg: r(9, 3.0, 7.0),
            moon_albedo: r(10, 0.10, 0.14),
            moon_phase0_deg: r(11, 0.0, 360.0),
        }
    }

    pub fn hash(&self) -> String {
        let mut h = det::Hasher::default();
        h.f64s(&[
            self.sidereal_day_s,
            self.year_s,
            self.obliquity_deg,
            self.eccentricity,
            self.perihelion_deg,
            self.semi_major_axis_m,
            self.star_luminosity,
            self.star_radius_m,
            self.star_temperature_k,
            self.moon_period_s,
            self.moon_distance_m,
            self.moon_radius_m,
            self.moon_inclination_deg,
            self.moon_albedo,
            self.moon_phase0_deg,
        ]);
        h.hex()
    }
}

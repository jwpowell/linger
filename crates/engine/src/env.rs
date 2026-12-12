//! Planet clock and a placeholder sky (stand-in for S7 until W5). The clock is the single time
//! source: planet time advances in fixed ticks, one tick per 1/60 s of real time, and never runs
//! faster or slower (I7). Sun and sky values are rough clear-sky approximations in physical units.

use glam::DVec3;

use crate::params::{PValue, ParamId, Params};
use crate::scene::Weather;

pub const TICK_HZ: u64 = 60;
pub const TICK_DT: f64 = 1.0 / TICK_HZ as f64;

/// Session start in planet time: day 172, 16:30 local solar time (late afternoon, as PG1 asks).
pub const DEFAULT_START_S: f64 = 171.0 * 86400.0 + 16.5 * 3600.0;

pub struct EnvParams {
    pub latitude: ParamId,
}

impl EnvParams {
    pub fn register(p: &mut Params) -> Self {
        Self {
            latitude: p.register(
                "env.latitude_deg",
                "S7",
                PValue::F32(34.0),
                (-90.0, 90.0),
                "deg",
                "Latitude of the place (placeholder until the planet generator sets it)",
            ),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sky {
    /// Unit vector toward the sun (y up, x east, z south).
    pub sun_dir: DVec3,
    pub sun_elevation_deg: f64,
    /// Illuminance from the sun on a surface facing it, at the ground, in lux.
    pub sun_lux: f64,
    /// Relative colour of sunlight (luminance-normalised linear RGB).
    pub sun_color: [f32; 3],
    pub sun_angular_radius: f64,
    /// Sky luminance at zenith and horizon in cd/m² per linear RGB channel.
    pub zenith: [f32; 3],
    pub horizon: [f32; 3],
}

pub fn planet_time(start_s: f64, tick: u64, offset_s: f64) -> f64 {
    start_s + tick as f64 * TICK_DT + offset_s
}

fn luminance(c: [f64; 3]) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn norm_lum(c: [f64; 3]) -> [f32; 3] {
    let l = luminance(c).max(1e-12);
    [(c[0] / l) as f32, (c[1] / l) as f32, (c[2] / l) as f32]
}

pub fn sky(planet_time_s: f64, latitude_deg: f64, weather: &Weather) -> Sky {
    let day = (planet_time_s / 86400.0).floor();
    let hour = (planet_time_s - day * 86400.0) / 3600.0;
    let doy = day.rem_euclid(365.0) + 1.0;
    let decl = (-23.44f64).to_radians() * ((360.0 / 365.0) * (doy + 10.0)).to_radians().cos();
    let lat = latitude_deg.to_radians();
    let ha = ((hour - 12.0) * 15.0).to_radians();
    let sin_el = lat.sin() * decl.sin() + lat.cos() * decl.cos() * ha.cos();
    let el = sin_el.clamp(-1.0, 1.0).asin();
    let cos_az = ((decl.sin() - el.sin() * lat.sin()) / (el.cos() * lat.cos()).max(1e-9)).clamp(-1.0, 1.0);
    let mut az = cos_az.acos();
    if ha > 0.0 {
        az = std::f64::consts::TAU - az;
    }
    let sun_dir = DVec3::new(az.sin() * el.cos(), el.sin(), -az.cos() * el.cos());
    let el_deg = el.to_degrees();

    // Kasten-Young relative air mass, and simple per-channel extinction.
    let am = if el_deg > -0.5 {
        1.0 / (el.max(0.0).sin() + 0.50572 * (el_deg.max(0.0) + 6.07995).powf(-1.6364))
    } else {
        40.0
    };
    let tau = [0.09, 0.15, 0.30];
    let trans = [(-tau[0] * am).exp(), (-tau[1] * am).exp(), (-tau[2] * am).exp()];
    let horizon_fade = ((el_deg + 0.5) / 1.0).clamp(0.0, 1.0);
    let clouds = 1.0 - 0.75 * weather.cloud_cover.powf(3.4);
    let sun_lux = 128_000.0 * luminance(trans) * horizon_fade * clouds;

    // Zenith luminance: daylight term above the horizon, twilight falling about a decade per
    // 3.3 degrees below it, and a moonless-night floor of airglow and starlight.
    let day_l = 9000.0 * el.max(0.0).sin().powf(0.8);
    let twilight = 300.0 * 10f64.powf(el_deg.min(0.0) / 3.3);
    let night = 2.0e-4;
    let lz = (day_l + twilight) * (1.0 - 0.5 * weather.cloud_cover) + night;
    let blue_shift = (1.0 - (el_deg / 30.0).clamp(0.0, 1.0)) * 0.4;
    let zenith_c = norm_lum([0.55 - blue_shift * 0.2, 0.75, 1.25 + blue_shift]);
    let horizon_c = norm_lum([1.0 + (1.0 - horizon_fade) * 0.3, 0.95, 0.95]);
    let lh = lz * 1.6;
    let scale = |c: [f32; 3], l: f64| [c[0] * l as f32, c[1] * l as f32, c[2] * l as f32];
    Sky {
        sun_dir,
        sun_elevation_deg: el_deg,
        sun_lux,
        sun_color: norm_lum(trans),
        sun_angular_radius: 0.00465,
        zenith: scale(zenith_c, lz),
        horizon: scale(horizon_c, lh),
    }
}

/// Approximate linear sRGB colour of a black body, luminance-normalised.
pub fn kelvin_rgb(k: f64) -> [f32; 3] {
    let t = k / 100.0;
    let r = if t <= 66.0 { 255.0 } else { 329.7 * (t - 60.0).powf(-0.1332) };
    let g = if t <= 66.0 { 99.47 * t.ln() - 161.12 } else { 288.12 * (t - 60.0).powf(-0.0755) };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.52 * (t - 10.0).ln() - 305.04
    };
    let lin = |c: f64| {
        let c = (c / 255.0).clamp(0.0, 1.0);
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    norm_lum([lin(r), lin(g), lin(b)])
}

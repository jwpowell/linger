//! W5 (S7): a weather front that arrives from upwind. A front is a line moving across the land at a
//! steady speed from a compass direction. Everything it brings is a function of `s`, the distance
//! (km) of the front line upwind of a point: positive while it is still coming, negative once it
//! has passed. The same profile sets the weather at the site (cloud cover, rain for G2, wind for
//! G4) and the cloud deck the sky draws (shaders/sky.glsl `front_*`, which mirrors these
//! functions), so what the player sees on the upwind horizon is what will arrive (C15).
//!
//! The profile is a desert squall line with a stratiform tail, the common warm-season storm of the
//! American Southwest: altostratus thickening a few tens of kilometres ahead, a convective line
//! with a low shelf at its gust front, the heaviest rain just behind the line, light rain trailing
//! for about 15 km, then clearing (Houze 1989 for the squall-line structure; NWS Tucson monsoon
//! climatology for rates of 25 to 50 mm/h in the cores).
//!
//! Deterministic (I1, P1): pure functions of the front's logged start and planet time.

use serde::{Deserialize, Serialize};

/// A front set moving at planet time `start_s`, `dist_km` upwind of the site then, coming from
/// `from_deg` (compass degrees: 0 from the north, 90 from the east) at `speed_m_s`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Front {
    pub start_s: f64,
    pub dist_km: f64,
    pub from_deg: f64,
    #[serde(default = "default_speed")]
    pub speed_m_s: f64,
}

fn default_speed() -> f64 {
    12.0
}

fn smooth(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What the front brings to a point the front line is `s` km upwind of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Local {
    /// Fraction of the sky the deck covers (0 to 1).
    pub cover: f64,
    /// Cloud base and top above the ground (km).
    pub base_km: f64,
    pub top_km: f64,
    /// Rain at the ground (mm/h).
    pub rain_mm_h: f64,
    /// Wind the front adds (m/s), blowing away from where the front comes from, and the speed of
    /// the steady wind behind it.
    pub gust_m_s: f64,
    pub behind: f64,
}

/// The front's profile at distance s (km, positive upwind).
pub fn profile(s: f64) -> Local {
    // Ahead: a broken sky thickening and lowering, gaps enough to see the line's towers coming;
    // overcast from a couple of km ahead of the line to well behind it; then breaking up.
    let ahead = 0.05 + 0.4 * smooth(60.0, 12.0, s) + 0.55 * smooth(12.0, 2.0, s);
    let cover = if s >= -8.0 { ahead } else { 1.0 - 0.75 * smooth(-8.0, -30.0, s) };
    let line = (-((s - 1.0) / 4.0).powi(2)).exp();
    let shelf = (-((s - 1.5) / 1.5).powi(2)).exp();
    let base_km =
        (4.0 - 1.8 * smooth(60.0, 5.0, s) + if s < 0.0 { 0.6 * smooth(0.0, -15.0, s) } else { 0.0 }) - 0.8 * shelf;
    let top_km = base_km + 0.8 + 8.0 * line + if s < 0.0 { 1.5 * smooth(0.0, -10.0, s) } else { 0.0 };
    let tail = if s < 0.0 && s > -15.0 { 3.0 * (1.0 + s / 15.0) } else { 0.0 };
    let rain_mm_h = 30.0 * (-((s + 1.0) / 2.5).powi(2)).exp() + tail;
    // The cold outflow runs a few km ahead of the rain (the gust front), then the wind behind the
    // line settles from the front's direction.
    let gust_m_s = 9.0 * (-((s - 2.0) / 2.0).powi(2)).exp();
    let behind = smooth(1.0, -4.0, s);
    Local { cover, base_km, top_km, rain_mm_h: if rain_mm_h < 0.05 { 0.0 } else { rain_mm_h }, gust_m_s, behind }
}

impl Front {
    /// Distance (km) of the front line upwind of the site at planet time t.
    pub fn s_at(&self, t: f64) -> f64 {
        self.dist_km - self.speed_m_s * (t - self.start_s) / 1000.0
    }

    /// Unit vector (x east, z south) pointing toward where the front comes from.
    pub fn upwind(&self) -> (f64, f64) {
        let a = self.from_deg.to_radians();
        (a.sin(), -a.cos())
    }

    /// The front's weather at the site at planet time t.
    pub fn at_site(&self, t: f64) -> Local {
        profile(self.s_at(t))
    }

    /// Wind at the site with the front: the regional wind (speed, direction toward) blended toward
    /// the front's own (gust front, then the steady wind behind the line).
    pub fn wind(&self, t: f64, speed: f64, toward: (f64, f64)) -> (f64, (f64, f64)) {
        let l = self.at_site(t);
        let (ux, uz) = self.upwind();
        let away = (-ux, -uz);
        let behind_speed = 6.0;
        let vx = toward.0 * speed * (1.0 - l.behind) + away.0 * (behind_speed * l.behind + l.gust_m_s);
        let vz = toward.1 * speed * (1.0 - l.behind) + away.1 * (behind_speed * l.behind + l.gust_m_s);
        let v = (vx * vx + vz * vz).sqrt();
        if v < 1e-6 { (0.0, toward) } else { (v, (vx / v, vz / v)) }
    }

    /// Planet time when the line reaches the site.
    pub fn arrival_s(&self) -> f64 {
        self.start_s + self.dist_km * 1000.0 / self.speed_m_s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front() -> Front {
        Front { start_s: 1000.0, dist_km: 20.0, from_deg: 250.0, speed_m_s: 12.0 }
    }

    #[test]
    fn a_front_is_seen_coming_before_it_rains_and_clears_after() {
        let f = front();
        let arrive = f.arrival_s();
        assert!((arrive - (1000.0 + 20_000.0 / 12.0)).abs() < 1e-9);
        // When it is set, 20 km out: a broken sky overhead, thickening, but nothing falls.
        let now = f.at_site(1000.0);
        assert!(now.cover > 0.3 && now.cover < 0.6, "{now:?}");
        assert_eq!(now.rain_mm_h, 0.0);
        // Its leading edge, 20 km upwind, stands high on the horizon: a deep convective line.
        let edge = profile(1.0);
        assert!(edge.top_km > 8.0 && edge.base_km < 2.0, "{edge:?}");
        // The gust front arrives before the rain.
        let peak_gust = (0..400)
            .map(|k| 1000.0 + k as f64 * 10.0)
            .max_by(|a, b| f.at_site(*a).gust_m_s.total_cmp(&f.at_site(*b).gust_m_s));
        let peak_rain = (0..400)
            .map(|k| 1000.0 + k as f64 * 10.0)
            .max_by(|a, b| f.at_site(*a).rain_mm_h.total_cmp(&f.at_site(*b).rain_mm_h));
        assert!(peak_gust.unwrap() < peak_rain.unwrap());
        // Heavy rain in the core, light in the tail, none an hour after.
        let core = f.at_site(arrive + 1000.0 / 12.0);
        assert!((20.0..50.0).contains(&core.rain_mm_h), "{core:?}");
        let tail = f.at_site(arrive + 8000.0 / 12.0);
        assert!((0.5..5.0).contains(&tail.rain_mm_h), "{tail:?}");
        let later = f.at_site(arrive + 3600.0);
        assert_eq!(later.rain_mm_h, 0.0);
        assert!(later.cover < 0.5, "{later:?}");
    }

    #[test]
    fn behind_the_line_the_wind_comes_from_the_front() {
        let f = front();
        let (ux, uz) = f.upwind();
        let (v, d) = f.wind(f.arrival_s() + 1800.0, 2.0, (0.0, 1.0));
        assert!(v > 4.0);
        // Blowing away from the upwind side.
        assert!(d.0 * ux + d.1 * uz < -0.9, "{d:?}");
        // Long before it, the regional wind is untouched.
        let (v, d) = f.wind(f.start_s - 7200.0, 2.0, (0.0, 1.0));
        assert!((v - 2.0).abs() < 0.05 && d.1 > 0.99);
    }
}

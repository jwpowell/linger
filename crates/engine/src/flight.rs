//! M2 descent: the player anywhere on the planet, flying or on foot. Position is planet-centred in
//! f64 (P3). Heading is kept against a tangent frame carried along with the player (parallel
//! transport, as the map's view does), so there is no special place on the sphere, poles included.
//!
//! Flight is limited by height above the ground: never faster than the player's own altitude per
//! second (M2 done-when), with a brisk walk's pace as the floor so the last metres can be flown.
//! The ground under the player is the cascade's, read at a level whose cells are a sixteenth of the
//! altitude or finer, down to the finest level drawn (globe::MAX_LEVEL): the same samples the
//! tiles are made of.

use glam::{DMat3, DQuat, DVec3};
use linger_planet::Global;
use linger_planet::cascade::{self, Grid};
use linger_planet::cube;
use serde::{Deserialize, Serialize};

use crate::globe;
use crate::player::{Input, keys};

/// Mean level-0 cell edge (m).
const CELL0_M: f64 = 78_200.0;
/// Fraction of the altitude flown per second: with Shift, and without.
const RATE_BRISK: f64 = 1.0;
const RATE: f64 = 0.4;
/// The slowest flight (m/s): a brisk walk (B4), so the player can always land and take off.
const MIN_SPEED: f64 = 3.0;
/// Flight eases toward the speed asked for over about this long (s), so the tiles ahead can be
/// asked for by where the player is heading (globe.rs) and nothing starts with a jolt.
const EASE_S: f64 = 0.25;
/// Cells per side of the window of ground kept under the player.
const WINDOW: usize = 48;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Planet-centred position of the eye (m).
    pub pos: [f64; 3],
    /// The tangent frame carried with the player; up is the direction of `pos`.
    pub east: [f64; 3],
    pub north: [f64; 3],
    /// Heading from `north` toward `east`, and pitch above the horizon (rad).
    pub yaw: f64,
    pub pitch: f64,
    pub walking: bool,
    /// Height of the eye above the ground at the last tick (m).
    pub alt: f64,
    /// Velocity over the last tick, planet frame (m/s).
    #[serde(default)]
    pub vel: [f64; 3],
}

/// A window of the cascade under the player, rebuilt when they leave it. A cache only: the heights
/// are the cascade's whatever the window (I1).
#[derive(Default)]
pub struct Probe {
    grid: Option<Grid>,
}

impl Probe {
    /// Height of the drawn ground above the sphere along `dir`, read at `level`: the sea is level.
    pub fn ground(&mut self, g: &Global, dir: DVec3, level: u8) -> f64 {
        globe::surface(self.elev(g, dir, level))
    }

    /// Elevation along `dir` read at `level` (m), below zero under the sea.
    pub fn elev(&mut self, g: &Global, dir: DVec3, level: u8) -> f64 {
        let (face, u, v) = cube::face_uv(dir.to_array());
        let n = cube::cells_per_edge(level) as f64;
        let (fi, fj) = ((u + 1.0) * 0.5 * n - 0.5, (v + 1.0) * 0.5 * n - 0.5);
        let w = WINDOW as i64;
        let inside = self.grid.as_ref().is_some_and(|gr| {
            gr.face == face
                && gr.level == level
                && fi >= (gr.i0 + 2) as f64
                && fj >= (gr.j0 + 2) as f64
                && fi <= (gr.i0 + w - 3) as f64
                && fj <= (gr.j0 + w - 3) as f64
        });
        if !inside {
            let (i0, j0) = (fi.floor() as i64 - w / 2, fj.floor() as i64 - w / 2);
            self.grid = Some(cascade::window(g, face, level, i0, j0, WINDOW, WINDOW));
        }
        self.grid.as_ref().unwrap().sample(fi, fj)
    }
}

/// The level the ground is read at from a given altitude.
pub fn ground_level(alt: f64) -> u8 {
    let l = (CELL0_M * 16.0 / alt.max(1.0)).log2().ceil();
    l.clamp(0.0, globe::MAX_LEVEL as f64) as u8
}

/// Unit vector at a latitude and longitude, as the map names places (map::view::dir_of).
pub fn dir_of(lat_deg: f64, lon_deg: f64) -> DVec3 {
    let (la, lo) = (lat_deg.to_radians(), lon_deg.to_radians());
    DVec3::new(la.cos() * lo.cos(), la.sin(), -la.cos() * lo.sin())
}

/// Geographic east and north at a direction (east along the pole's side at the poles themselves).
pub fn geographic(up: DVec3) -> (DVec3, DVec3) {
    let e = DVec3::Y.cross(up);
    let east = if e.length_squared() < 1e-18 { DVec3::X } else { e.normalize() };
    (east, up.cross(east))
}

impl Flight {
    /// Above (lat, lon) at `alt_m` over the ground, facing `heading_deg` from north.
    pub fn at(g: &Global, probe: &mut Probe, lat: f64, lon: f64, alt_m: f64, heading_deg: f64, pitch_deg: f64) -> Self {
        let up = dir_of(lat, lon);
        let (east, north) = geographic(up);
        let alt = alt_m.max(0.0);
        let ground = probe.ground(g, up, ground_level(alt));
        Flight {
            pos: (up * (g.radius_m + ground + alt)).to_array(),
            east: east.to_array(),
            north: north.to_array(),
            yaw: heading_deg.to_radians().rem_euclid(std::f64::consts::TAU),
            pitch: pitch_deg.to_radians().clamp(-1.55, 1.55),
            walking: false,
            alt,
            vel: [0.0; 3],
        }
    }

    pub fn up(&self) -> DVec3 {
        DVec3::from(self.pos).normalize()
    }

    /// Level heading and the direction to its right.
    fn level(&self) -> (DVec3, DVec3) {
        let (e, n) = (DVec3::from(self.east), DVec3::from(self.north));
        (n * self.yaw.cos() + e * self.yaw.sin(), e * self.yaw.cos() - n * self.yaw.sin())
    }

    pub fn forward(&self) -> DVec3 {
        self.level().0 * self.pitch.cos() + self.up() * self.pitch.sin()
    }

    pub fn right(&self) -> DVec3 {
        self.level().1
    }

    pub fn apply_look(&mut self, look: [f64; 2]) {
        self.yaw = (self.yaw + look[0]).rem_euclid(std::f64::consts::TAU);
        self.pitch = (self.pitch + look[1]).clamp(-1.55, 1.55);
    }

    /// Latitude, longitude (degrees, as the map's) and heading from geographic north (degrees).
    pub fn place(&self) -> (f64, f64, f64) {
        let up = self.up();
        let (east, north) = geographic(up);
        let f = self.level().0;
        (
            up.y.clamp(-1.0, 1.0).asin().to_degrees(),
            (-up.z).atan2(up.x).to_degrees(),
            f.dot(east).atan2(f.dot(north)).to_degrees().rem_euclid(360.0),
        )
    }

    /// Rotation taking planet-frame vectors into the render frame at the player: x east, y up,
    /// z south (the frame the sky and the shaders work in).
    pub fn to_local(&self) -> DMat3 {
        let up = self.up();
        let (east, north) = geographic(up);
        DMat3::from_cols(east, up, -north).transpose()
    }

    /// The speed limit here (m/s).
    pub fn speed(&self, brisk: bool) -> f64 {
        (self.alt * if brisk { RATE_BRISK } else { RATE }).max(MIN_SPEED)
    }

    /// Advance one simulation tick. `walk` and `brisk` are the walking paces (m/s), `eye` the eye
    /// height (m).
    pub fn tick(&mut self, input: &Input, dt: f64, g: &Global, probe: &mut Probe, walk: [f64; 2], eye: f64) {
        let held = |k: u32| input.keys & k != 0;
        let up0 = self.up();
        let mut p = DVec3::from(self.pos);
        let (ahead, right) = self.level();
        if self.walking && held(keys::UP) {
            self.walking = false;
        }
        let mut mv = DVec3::ZERO;
        let fwd = if self.walking { ahead } else { self.forward() };
        for (key, dir) in [(keys::FORWARD, fwd), (keys::BACK, -fwd), (keys::RIGHT, right), (keys::LEFT, -right)] {
            if held(key) {
                mv += dir;
            }
        }
        if !self.walking {
            for (key, dir) in [(keys::UP, up0), (keys::DOWN, -up0)] {
                if held(key) {
                    mv += dir;
                }
            }
        }
        let speed = if self.walking { walk[held(keys::BRISK) as usize] } else { self.speed(held(keys::BRISK)) };
        let want = mv.normalize_or_zero() * speed;
        let v = if self.walking {
            want
        } else {
            // Eased, and never faster than the altitude per second however fast the ground comes up.
            let v0 = DVec3::from(self.vel);
            (v0 + (want - v0) * (1.0 - (-dt / EASE_S).exp())).clamp_length_max(self.speed(true))
        };
        let p0 = p;
        p += v * dt;
        let up = p.normalize();
        let ground = g.radius_m + probe.ground(g, up, ground_level(self.alt));
        let floor = ground + eye;
        if self.walking || p.length() <= floor {
            // On the ground: the eye rides at eye height, and a flight that reaches it has landed.
            p = up * floor;
            if !held(keys::UP) {
                self.walking = true;
            }
        }
        self.alt = p.length() - ground;
        self.pos = p.to_array();
        self.vel = ((p - p0) / dt).to_array();
        // Carry the frame to the new place by the smallest turn.
        let q = DQuat::from_rotation_arc(up0, up);
        let east = q * DVec3::from(self.east);
        let east = (east - up * up.dot(east)).normalize();
        self.east = east.to_array();
        self.north = up.cross(east).to_array();
    }

    pub fn hash_into(&self, h: &mut crate::hash::StableHasher) {
        let scalars = [self.yaw, self.pitch, self.alt];
        for v in self.pos.iter().chain(&self.east).chain(&self.north).chain(&self.vel).chain(&scalars) {
            h.f64(*v);
        }
        h.u64(self.walking as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fly(f: &mut Flight, g: &Global, p: &mut Probe, keys: u32, ticks: usize) {
        let input = Input { keys, look: [0.0; 2] };
        for _ in 0..ticks {
            f.tick(&input, 1.0 / 60.0, g, p, [1.4, 3.0], 1.65);
        }
    }

    #[test]
    fn flight_is_never_faster_than_altitude_per_second_and_lands() {
        let g = Global::generate(1);
        let mut p = Probe::default();
        let mut f = Flight::at(&g, &mut p, 20.0, 30.0, 14.0e6, 0.0, -80.0);
        let mut ticks = 0;
        while !f.walking {
            let (before, alt) = (DVec3::from(f.pos), f.alt);
            fly(&mut f, &g, &mut p, keys::FORWARD | keys::BRISK, 1);
            let v = (DVec3::from(f.pos) - before).length() * 60.0;
            assert!(v <= alt.max(MIN_SPEED) * 1.0001, "{v} m/s at {alt} m");
            ticks += 1;
            assert!(ticks < 60 * 120, "still flying at {} m after two minutes", f.alt);
        }
        assert!((f.alt - 1.65).abs() < 1e-6, "standing at eye height: {}", f.alt);
        // On foot the eye follows the ground.
        fly(&mut f, &g, &mut p, keys::FORWARD, 600);
        assert!(f.walking && (f.alt - 1.65).abs() < 1e-6);
        // Up takes off again.
        fly(&mut f, &g, &mut p, keys::UP, 60);
        assert!(!f.walking && f.alt > 3.0);
    }

    #[test]
    fn the_frame_stays_square_over_a_pole() {
        let g = Global::generate(1);
        let mut p = Probe::default();
        // One second north at 200 km a second from one degree short of the pole: across it.
        let mut f = Flight::at(&g, &mut p, 89.0, 0.0, 2.0e5, 0.0, 0.0);
        let heading0 = f.level().0;
        fly(&mut f, &g, &mut p, keys::FORWARD | keys::BRISK, 60);
        let (e, n, up) = (DVec3::from(f.east), DVec3::from(f.north), f.up());
        assert!(e.dot(n).abs() < 1e-12 && e.dot(up).abs() < 1e-12 && (e.length() - 1.0).abs() < 1e-12);
        // Still heading the same way in space, which is now south, down the far meridian.
        assert!(f.level().0.dot(heading0) > 0.99);
        let (lat, lon, heading) = f.place();
        assert!((89.0..90.0).contains(&lat) && (lon.abs() - 180.0).abs() < 1e-6, "at {lat}, {lon}");
        assert!((heading - 180.0).abs() < 1e-6, "heading {heading}");
    }

    #[test]
    fn the_ground_read_is_the_tile_surface() {
        let g = Global::generate(1);
        let mut p = Probe::default();
        let dir = dir_of(12.0, 40.0);
        let level = 9;
        let h = p.ground(&g, dir, level);
        let c = cube::cell_of(dir.to_array(), level);
        let w = cascade::window(&g, c.face, level, c.i as i64 - 2, c.j as i64 - 2, 5, 5);
        let near = globe::surface(w.at(c.i as i64, c.j as i64).0);
        let spread =
            (0..25).map(|k| globe::surface(w.elev[k])).fold((f64::MAX, f64::MIN), |a, e| (a.0.min(e), a.1.max(e)));
        assert!(h >= spread.0 - 1e-9 && h <= spread.1 + 1e-9, "{h} outside {spread:?} near {near}");
    }
}

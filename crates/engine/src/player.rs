//! Stand-in for S8: a walking camera at human eye height that never moves faster than B4 allows.
//! Positions are f64 in world space (P3); the renderer works relative to the camera.

use glam::DVec3;
use serde::{Deserialize, Serialize};

use crate::params::{PValue, ParamId, Params};
use crate::worldgen;

pub mod keys {
    pub const FORWARD: u32 = 1;
    pub const BACK: u32 = 2;
    pub const LEFT: u32 = 4;
    pub const RIGHT: u32 = 8;
    pub const BRISK: u32 = 16;
    /// Flight (M2): rise and sink.
    pub const UP: u32 = 32;
    pub const DOWN: u32 = 64;
}

/// Player input for one frame. Logged whenever it changes, so replays move the same way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub keys: u32,
    /// Look change this frame in radians.
    #[serde(default)]
    pub look: [f64; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub pos: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    /// A development view placed by a directive: holds its height until the player walks.
    #[serde(default)]
    pub free: bool,
    /// The carried lamp is lit.
    #[serde(default)]
    pub lamp: bool,
}

pub struct PlayerParams {
    pub walk: ParamId,
    pub brisk: ParamId,
    pub eye: ParamId,
    pub fov: ParamId,
    pub lamp_lumens: ParamId,
    pub lamp_kelvin: ParamId,
}

impl PlayerParams {
    pub fn register(p: &mut Params) -> Self {
        Self {
            walk: p.register("player.walk_speed", "S8", PValue::F32(1.4), (0.3, 3.0), "m/s", "Walking pace"),
            brisk: p.register(
                "player.brisk_speed",
                "S8",
                PValue::F32(3.0),
                (0.3, 3.0),
                "m/s",
                "Brisk pace with Shift (B4 sustained limit)",
            ),
            eye: p.register("player.eye_height", "S8", PValue::F32(1.65), (1.4, 1.9), "m", "Eye height above ground"),
            fov: p.register("player.fov_deg", "S9", PValue::F32(65.0), (20.0, 100.0), "deg", "Vertical field of view"),
            // A kerosene hurricane lantern: about 10 cd from a flame near 1,950 K.
            lamp_lumens: p.register(
                "player.lamp_lumens",
                "S8",
                PValue::F32(120.0),
                (1.0, 2000.0),
                "lm",
                "Carried lamp output (L toggles it)",
            ),
            lamp_kelvin: p.register(
                "player.lamp_kelvin",
                "S8",
                PValue::F32(1950.0),
                (1000.0, 7000.0),
                "K",
                "Carried lamp colour temperature",
            ),
        }
    }
}

impl Camera {
    pub fn spawn(seed: u64) -> Self {
        let (x, z) = (0.0, 6.0);
        Self {
            pos: [x, worldgen::ground_height(seed, x, z) + 1.65, z],
            yaw: 0.0,
            pitch: -0.08,
            free: false,
            lamp: false,
        }
    }

    pub fn forward(&self) -> DVec3 {
        DVec3::new(self.yaw.sin() * self.pitch.cos(), self.pitch.sin(), -self.yaw.cos() * self.pitch.cos())
    }

    /// Where the carried lamp hangs: from the right hand, arm down, a little ahead of the body.
    pub fn lamp_pos(&self) -> DVec3 {
        let f = DVec3::new(self.yaw.sin(), 0.0, -self.yaw.cos());
        let r = DVec3::new(self.yaw.cos(), 0.0, self.yaw.sin());
        DVec3::from(self.pos) + f * 0.15 + r * 0.3 - DVec3::Y * 0.9
    }

    pub fn apply_look(&mut self, look: [f64; 2]) {
        self.yaw = (self.yaw + look[0]).rem_euclid(std::f64::consts::TAU);
        self.pitch = (self.pitch + look[1]).clamp(-1.5, 1.5);
    }

    /// Advance one simulation tick.
    /// `foot` gives the surface of disturbed ground (G1) where there is some; elsewhere the player
    /// stands on the generated ground.
    pub fn tick(
        &mut self,
        input: &Input,
        dt: f64,
        seed: u64,
        params: &Params,
        pp: &PlayerParams,
        foot: impl Fn(f64, f64) -> Option<f64>,
    ) {
        let mut mv = DVec3::ZERO;
        let f = DVec3::new(self.yaw.sin(), 0.0, -self.yaw.cos());
        let r = DVec3::new(self.yaw.cos(), 0.0, self.yaw.sin());
        if input.keys & keys::FORWARD != 0 {
            mv += f;
        }
        if input.keys & keys::BACK != 0 {
            mv -= f;
        }
        if input.keys & keys::RIGHT != 0 {
            mv += r;
        }
        if input.keys & keys::LEFT != 0 {
            mv -= r;
        }
        if mv.length_squared() > 0.0 {
            self.free = false;
            let speed = if input.keys & keys::BRISK != 0 { params.f32(pp.brisk) } else { params.f32(pp.walk) };
            let step = mv.normalize() * speed as f64 * dt;
            self.pos[0] += step.x;
            self.pos[2] += step.z;
        }
        if !self.free {
            let (x, z) = (self.pos[0], self.pos[2]);
            let g = foot(x, z).unwrap_or_else(|| worldgen::ground_height(seed, x, z));
            self.pos[1] = g + params.f32(pp.eye) as f64;
        }
    }
}

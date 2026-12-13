//! Stand-in for the world-state owners (S3/S5 objects, S7 environment) until those subsystems
//! exist. It owns the effective scene: base objects from the generator plus the development
//! overlay (I17). Scene directives are applied here, by the owner, never by the link directly (I8).

use std::collections::BTreeMap;

use anyhow::{Result, anyhow, bail};
use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::hash::StableHasher;
use crate::worldgen::{self, Kind};

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub kind: Kind,
    pub variant: u32,
    pub material: u32,
    pub pos: DVec3,
    pub yaw: f64,
    pub scale: f64,
    pub base: bool,
    /// Full orientation once the object has moved as a rigid body (G3); before that it stands
    /// upright, turned by yaw.
    pub rot: Option<DQuat>,
}

impl Object {
    pub fn rotation(&self) -> DQuat {
        self.rot.unwrap_or_else(|| DQuat::from_rotation_y(-self.yaw))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    pub pos: DVec3,
    /// Luminous flux in lumens.
    pub lumens: f64,
    pub kelvin: f64,
    pub radius: f64,
}

/// A development change to the world. Every one lives in the overlay, tagged and removable.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DevOp {
    Place {
        id: String,
        kind: Kind,
        pos: [f64; 3],
        #[serde(default)]
        yaw: f64,
        #[serde(default = "one")]
        scale: f64,
        #[serde(default)]
        material: Option<String>,
        #[serde(default)]
        variant: u32,
    },
    Move {
        id: String,
        #[serde(default)]
        pos: Option<[f64; 3]>,
        #[serde(default)]
        yaw: Option<f64>,
        #[serde(default)]
        scale: Option<f64>,
    },
    Remove {
        id: String,
    },
    Light {
        id: String,
        pos: [f64; 3],
        #[serde(default = "lamp_lumens")]
        lumens: f64,
        #[serde(default = "lamp_kelvin")]
        kelvin: f64,
        #[serde(default = "lamp_radius")]
        radius: f64,
    },
    /// Set planet time, as an offset from the session's natural clock.
    Time {
        offset_s: f64,
    },
    Weather {
        #[serde(default)]
        cloud_cover: Option<f64>,
        #[serde(default)]
        wind_speed: Option<f64>,
        #[serde(default)]
        wind_dir_deg: Option<f64>,
        /// Rain rate at the ground (mm/h); 0 stops it.
        #[serde(default)]
        rain_mm_h: Option<f64>,
        /// Peak of a flood's tail coming down the wash (L/s) from a storm upstream; it recedes
        /// from the moment it is set. 0 stops it.
        #[serde(default)]
        stream_l_s: Option<f64>,
    },
    /// Set a weather front moving toward the site (W5), or clear it (None).
    Front {
        #[serde(default)]
        front: Option<crate::weather::Front>,
    },
}

fn one() -> f64 {
    1.0
}
fn lamp_lumens() -> f64 {
    300.0
}
fn lamp_kelvin() -> f64 {
    2700.0
}
fn lamp_radius() -> f64 {
    0.02
}

#[derive(Clone, Debug, Serialize)]
pub struct OverlayEntry {
    pub seq: u64,
    pub frame: u64,
    #[serde(flatten)]
    pub op: DevOp,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub cloud_cover: f64,
    pub wind_speed: f64,
    pub wind_dir_deg: f64,
    /// A dev override of the wind is in force; otherwise the wind follows the day (wind.rs).
    pub wind_set: bool,
    /// Rain at the ground (mm/h), until the weather front (W5) brings its own.
    pub rain_mm_h: f64,
    /// Peak of the stream coming down the wash (L/s) as last set (G2).
    pub stream_l_s: f64,
    /// A front on its way, or passed (W5).
    pub front: Option<crate::weather::Front>,
}

pub struct Scene {
    pub seed: u64,
    base: Vec<worldgen::BaseObject>,
    pub objects: BTreeMap<String, Object>,
    pub lights: BTreeMap<String, Light>,
    pub time_offset_s: f64,
    pub weather: Weather,
    pub overlay: Vec<OverlayEntry>,
    /// Where simulation has moved objects (G3, S3): kept over the base and overlay on rebuild.
    moved: BTreeMap<String, (DVec3, DQuat)>,
    next_seq: u64,
    pub dirty: bool,
}

impl Scene {
    pub fn new(seed: u64) -> Self {
        let mut s = Self {
            seed,
            base: worldgen::base_objects(seed),
            objects: BTreeMap::new(),
            lights: BTreeMap::new(),
            time_offset_s: 0.0,
            weather: Weather {
                cloud_cover: 0.0,
                wind_speed: 2.0,
                wind_dir_deg: 270.0,
                wind_set: false,
                rain_mm_h: 0.0,
                stream_l_s: 0.0,
                front: None,
            },
            overlay: Vec::new(),
            moved: BTreeMap::new(),
            next_seq: 1,
            dirty: true,
        };
        s.rebuild();
        s
    }

    fn reset_to_base(&mut self) {
        self.objects = self
            .base
            .iter()
            .map(|b| {
                (
                    b.id.clone(),
                    Object {
                        kind: b.kind,
                        variant: b.variant,
                        material: b.material,
                        pos: b.pos,
                        yaw: b.yaw,
                        scale: b.scale,
                        base: true,
                        rot: None,
                    },
                )
            })
            .collect();
        self.lights.clear();
        self.time_offset_s = 0.0;
        self.weather = Weather {
            cloud_cover: 0.0,
            wind_speed: 2.0,
            wind_dir_deg: 270.0,
            wind_set: false,
            rain_mm_h: 0.0,
            stream_l_s: 0.0,
            front: None,
        };
    }

    fn rebuild(&mut self) {
        self.reset_to_base();
        let ops: Vec<DevOp> = self.overlay.iter().map(|e| e.op.clone()).collect();
        for op in ops {
            let _ = self.apply_op(&op);
        }
        for (id, (p, r)) in &self.moved {
            if let Some(o) = self.objects.get_mut(id) {
                o.pos = *p;
                o.rot = Some(*r);
            }
        }
        self.dirty = true;
    }

    /// Simulation moved an object (G3): only the owning subsystem calls this (I8).
    pub fn set_pose(&mut self, id: &str, pos: DVec3, rot: DQuat) {
        if let Some(o) = self.objects.get_mut(id) {
            o.pos = pos;
            o.rot = Some(rot);
            self.moved.insert(id.to_string(), (pos, rot));
        }
    }

    /// Check a directive and fill in defaults without applying it.
    pub fn validate(&self, op: &DevOp) -> Result<()> {
        match op {
            DevOp::Place { id, material, .. } => {
                if self.objects.contains_key(id) || self.lights.contains_key(id) {
                    bail!("id {id} already exists");
                }
                if let Some(m) = material
                    && worldgen::material_by_name(m).is_none()
                {
                    bail!("unknown material {m}");
                }
            }
            DevOp::Move { id, .. } | DevOp::Remove { id } => {
                if !self.objects.contains_key(id) && !self.lights.contains_key(id) {
                    bail!("no object or light with id {id}");
                }
            }
            DevOp::Light { id, lumens, .. } => {
                if self.objects.contains_key(id) {
                    bail!("id {id} is an object");
                }
                if !(0.0..=1e6).contains(lumens) {
                    bail!("lumens out of range");
                }
            }
            DevOp::Time { .. } => {}
            DevOp::Front { front } => {
                if let Some(f) = front
                    && (!(0.0..=500.0).contains(&f.dist_km) || !(0.5..=40.0).contains(&f.speed_m_s))
                {
                    bail!("front: dist_km must be 0..500 and speed_m_s 0.5..40");
                }
            }
            DevOp::Weather { cloud_cover, rain_mm_h, stream_l_s, .. } => {
                // A wash this size carries metres a second in flood; the tail of one is litres.
                if let Some(q) = stream_l_s
                    && !(0.0..=200.0).contains(q)
                {
                    bail!("stream_l_s must be 0..200");
                }
                if let Some(c) = cloud_cover
                    && !(0.0..=1.0).contains(c)
                {
                    bail!("cloud_cover must be 0..1");
                }
                // The heaviest rain ever measured is a few hundred mm/h for minutes.
                if let Some(r) = rain_mm_h
                    && !(0.0..=300.0).contains(r)
                {
                    bail!("rain_mm_h must be 0..300");
                }
            }
        }
        Ok(())
    }

    fn apply_op(&mut self, op: &DevOp) -> Result<()> {
        self.validate(op)?;
        match op.clone() {
            DevOp::Place { id, kind, pos, yaw, scale, material, variant } => {
                let material = material.and_then(|m| worldgen::material_by_name(&m)).unwrap_or(match kind {
                    Kind::Rock => worldgen::MAT_SANDSTONE,
                    Kind::Plant => worldgen::MAT_SHRUB,
                    Kind::Box => worldgen::MAT_GREY,
                    Kind::Drift => worldgen::MAT_DRIFT,
                });
                let variant = match kind {
                    Kind::Rock => variant % worldgen::ROCK_VARIANTS,
                    Kind::Plant => variant % crate::gfx::plants::SHRUB_VARIANTS,
                    _ => 0,
                };
                self.objects.insert(
                    id,
                    Object { kind, variant, material, pos: DVec3::from(pos), yaw, scale, base: false, rot: None },
                );
            }
            DevOp::Move { id, pos, yaw, scale } => {
                if pos.is_some() || yaw.is_some() {
                    self.moved.remove(&id);
                }
                if let Some(o) = self.objects.get_mut(&id) {
                    if let Some(p) = pos {
                        o.pos = DVec3::from(p);
                    }
                    if let Some(y) = yaw {
                        o.yaw = y;
                        o.rot = None;
                    }
                    if let Some(s) = scale {
                        o.scale = s;
                    }
                } else if let Some(l) = self.lights.get_mut(&id)
                    && let Some(p) = pos
                {
                    l.pos = DVec3::from(p);
                }
            }
            DevOp::Remove { id } => {
                self.moved.remove(&id);
                if self.objects.remove(&id).is_none() {
                    self.lights.remove(&id);
                }
            }
            DevOp::Light { id, pos, lumens, kelvin, radius } => {
                self.lights.insert(id, Light { pos: DVec3::from(pos), lumens, kelvin, radius });
            }
            DevOp::Time { offset_s } => self.time_offset_s = offset_s,
            DevOp::Front { front } => self.weather.front = front,
            DevOp::Weather { cloud_cover, wind_speed, wind_dir_deg, rain_mm_h, stream_l_s } => {
                if let Some(q) = stream_l_s {
                    self.weather.stream_l_s = q;
                }
                if let Some(c) = cloud_cover {
                    self.weather.cloud_cover = c;
                }
                if let Some(r) = rain_mm_h {
                    self.weather.rain_mm_h = r;
                }
                if let Some(w) = wind_speed {
                    self.weather.wind_speed = w;
                    self.weather.wind_set = true;
                }
                if let Some(d) = wind_dir_deg {
                    self.weather.wind_dir_deg = d;
                    self.weather.wind_set = true;
                }
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Apply a directive and record it in the overlay. Returns the overlay sequence number.
    pub fn apply(&mut self, op: DevOp, frame: u64) -> Result<u64> {
        self.apply_op(&op)?;
        let seq = self.next_seq;
        self.next_seq += 1;
        self.overlay.push(OverlayEntry { seq, frame, op });
        Ok(seq)
    }

    pub fn remove_overlay_entry(&mut self, seq: u64) -> Result<()> {
        let n = self.overlay.len();
        self.overlay.retain(|e| e.seq != seq);
        if self.overlay.len() == n {
            return Err(anyhow!("no overlay entry {seq}"));
        }
        self.rebuild();
        Ok(())
    }

    pub fn clear_overlay(&mut self) {
        self.overlay.clear();
        self.rebuild();
    }

    pub fn new_id(&self, prefix: &str) -> String {
        (1..)
            .map(|i| format!("{prefix}-dev{i}"))
            .find(|id| !self.objects.contains_key(id) && !self.lights.contains_key(id))
            .unwrap()
    }

    pub fn describe(&self, filter: &str, near: Option<(DVec3, f64)>) -> Value {
        let ok = |id: &str, p: DVec3| id.contains(filter) && near.is_none_or(|(c, r)| p.distance(c) <= r);
        let objects: Vec<Value> = self
            .objects
            .iter()
            .filter(|(id, o)| ok(id, o.pos))
            .map(|(id, o)| {
                json!({"id": id, "kind": o.kind, "material": worldgen::MATERIALS[o.material as usize].0,
                       "pos": o.pos.to_array(), "yaw": o.yaw, "scale": o.scale, "variant": o.variant, "base": o.base,
                       "rot": o.rot.map(|r| r.to_array())})
            })
            .collect();
        let lights: Vec<Value> = self
            .lights
            .iter()
            .filter(|(id, l)| ok(id, l.pos))
            .map(|(id, l)| json!({"id": id, "pos": l.pos.to_array(), "lumens": l.lumens, "kelvin": l.kelvin}))
            .collect();
        json!({"objects": objects, "lights": lights,
               "weather": {"cloud_cover": self.weather.cloud_cover, "wind_speed": self.weather.wind_speed,
                           "wind_dir_deg": self.weather.wind_dir_deg, "rain_mm_h": self.weather.rain_mm_h, "stream_l_s": self.weather.stream_l_s,
                           "front": self.weather.front},
               "time_offset_s": self.time_offset_s})
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        h.u64(self.seed);
        for (id, o) in &self.objects {
            h.str(id);
            h.u64(o.kind as u64);
            h.u64(o.variant as u64);
            h.u64(o.material as u64);
            o.pos.to_array().iter().for_each(|v| h.f64(*v));
            h.f64(o.yaw);
            h.f64(o.scale);
            if let Some(r) = o.rot {
                r.to_array().iter().for_each(|v| h.f64(*v));
            }
        }
        for (id, l) in &self.lights {
            h.str(id);
            l.pos.to_array().iter().for_each(|v| h.f64(*v));
            h.f64(l.lumens);
            h.f64(l.kelvin);
            h.f64(l.radius);
        }
    }

    pub fn hash_env_into(&self, h: &mut StableHasher) {
        h.f64(self.time_offset_s);
        h.f64(self.weather.cloud_cover);
        h.f64(self.weather.wind_speed);
        h.f64(self.weather.wind_dir_deg);
        h.f64(self.weather.rain_mm_h);
        h.f64(self.weather.stream_l_s);
        if let Some(f) = self.weather.front {
            [f.start_s, f.dist_km, f.from_deg, f.speed_m_s].iter().for_each(|v| h.f64(*v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(s: &Scene) -> u64 {
        let mut h = StableHasher::default();
        s.hash_into(&mut h);
        h.finish()
    }

    #[test]
    fn overlay_entries_are_removable_and_clear_restores_the_base() {
        let mut s = Scene::new(1);
        let base = hash(&s);
        let place = DevOp::Place {
            id: "r".into(),
            kind: Kind::Rock,
            pos: [1.0, 0.0, 1.0],
            yaw: 0.0,
            scale: 1.0,
            material: None,
            variant: 0,
        };
        let a = s.apply(place, 0).unwrap();
        let b = s.apply(DevOp::Remove { id: "boulder-0".into() }, 1).unwrap();
        assert!(s.objects.contains_key("r") && !s.objects.contains_key("boulder-0"));
        s.remove_overlay_entry(b).unwrap();
        assert!(s.objects.contains_key("boulder-0"));
        s.remove_overlay_entry(a).unwrap();
        assert_eq!(hash(&s), base);
        s.apply(DevOp::Time { offset_s: 60.0 }, 2).unwrap();
        s.clear_overlay();
        assert_eq!(s.time_offset_s, 0.0);
        assert_eq!(hash(&s), base);
    }

    #[test]
    fn invalid_directives_are_rejected_without_changes() {
        let mut s = Scene::new(1);
        assert!(s.apply(DevOp::Remove { id: "nope".into() }, 0).is_err());
        assert!(
            s.apply(
                DevOp::Weather {
                    cloud_cover: Some(2.0),
                    wind_speed: None,
                    wind_dir_deg: None,
                    rain_mm_h: None,
                    stream_l_s: None
                },
                0
            )
            .is_err()
        );
        assert!(s.overlay.is_empty());
    }
}

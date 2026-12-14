//! The map's view: an orthographic projection about a centre direction, with screen right and up
//! as a frame carried along by every pan (parallel transport), so there is no special place on the
//! sphere, poles included. Longitude grows eastward, a positive turn about +y (north) from +x:
//! direction = (cos lat cos lon, sin lat, -cos lat sin lon).

use glam::{DQuat, DVec3};
use linger_planet::Global;
use linger_planet::cascade::MAX_LEVEL;
use linger_planet::cube;
use linger_planet::tile::{TILE, TileId};
use serde_json::{Value, json};

use super::gpu::MapGpu;

/// Grid step (pixels) for finding the tiles a view needs. A wanted tile is at least 90 px across.
const SAMPLE_PX: u32 = 16;
/// The closest zoom: metres per pixel (a 10 m view is 2,000 px at this scale).
pub const MIN_M_PER_PX: f64 = 0.005;

#[derive(Clone, Debug)]
pub struct View {
    pub centre: DVec3,
    pub east: DVec3,
    pub north: DVec3,
    pub m_per_px: f64,
}

pub fn dir_of(lat_deg: f64, lon_deg: f64) -> DVec3 {
    let (la, lo) = (lat_deg.to_radians(), lon_deg.to_radians());
    DVec3::new(la.cos() * lo.cos(), la.sin(), -la.cos() * lo.sin())
}

/// Cell edge at level 0 at face coordinates (u, v): the gnomonic arc per unit u is
/// sqrt(1 + v^2) / (1 + u^2 + v^2); the smaller of the two axes is taken (as map.comp does).
fn cell0_m(r: f64, u: f64, v: f64) -> f64 {
    r * 2.0 / cube::BASE as f64 * (1.0 + (u * u).min(v * v)).sqrt() / (1.0 + u * u + v * v)
}

/// Mean cell edge of a tile (at its centre).
pub fn cell_m(g: &Global, id: TileId) -> f64 {
    let n = cube::cells_per_edge(id.level) as f64;
    let half = TILE as f64 * 0.5;
    let u = -1.0 + (id.x as f64 * TILE as f64 + half) * 2.0 / n;
    let v = -1.0 + (id.y as f64 * TILE as f64 + half) * 2.0 / n;
    cell0_m(g.radius_m, u, v) / (1u64 << id.level) as f64
}

impl View {
    pub fn whole_planet(r: f64, height: u32) -> View {
        let mut v = View { centre: DVec3::X, east: DVec3::NEG_Z, north: DVec3::Y, m_per_px: 1.0 };
        v.goto(20.0, 0.0, 2.2 * r, height.max(1), r);
        v.m_per_px = 2.2 * r / height.max(1) as f64;
        v
    }

    pub fn max_m_per_px(r: f64, height: u32) -> f64 {
        2.4 * r / height.max(1) as f64
    }

    /// Centre the view on (lat, lon) with `span_m` metres across `width` pixels, north up.
    pub fn goto(&mut self, lat: f64, lon: f64, span_m: f64, width: u32, _r: f64) {
        let c = dir_of(lat, lon);
        let lo = lon.to_radians();
        let mut east = DVec3::new(-lo.sin(), 0.0, -lo.cos());
        if lat.abs() > 89.999 {
            east = self.east;
        }
        let east = (east - c * c.dot(east)).normalize();
        self.centre = c;
        self.east = east;
        self.north = c.cross(east);
        self.m_per_px = (span_m / width.max(1) as f64).max(MIN_M_PER_PX);
    }

    /// Direction under a pixel, or None off the planet.
    pub fn dir_at(&self, px: f64, py: f64, w: u32, h: u32, r: f64) -> Option<(DVec3, f64)> {
        let s = (px - w as f64 * 0.5) * self.m_per_px / r;
        let t = (py - h as f64 * 0.5) * self.m_per_px / r;
        let rr = s * s + t * t;
        (rr < 1.0).then(|| (self.centre * (1.0 - rr).sqrt() + self.east * s - self.north * t, rr))
    }

    fn rotate(&mut self, q: DQuat) {
        let c = (q * self.centre).normalize();
        let n = q * self.north;
        let n = (n - c * c.dot(n)).normalize();
        self.centre = c;
        self.north = n;
        self.east = n.cross(c);
    }

    /// Drag the map by (dx, dy) pixels: the ground moves with the pointer.
    pub fn pan(&mut self, dx: f64, dy: f64, r: f64) {
        let len = (dx * dx + dy * dy).sqrt();
        if len == 0.0 {
            return;
        }
        let a = len * self.m_per_px / r;
        let dir = (self.east * -dx + self.north * dy) / len;
        let target = self.centre * a.cos() + dir * a.sin();
        self.rotate(DQuat::from_rotation_arc(self.centre, target.normalize()));
    }

    /// Zoom by `f` (below 1 zooms in) keeping the ground under pixel (px, py) in place.
    pub fn zoom_at(&mut self, f: f64, px: f64, py: f64, w: u32, h: u32, r: f64) {
        let before = self.dir_at(px, py, w, h, r);
        self.m_per_px = (self.m_per_px * f).clamp(MIN_M_PER_PX, Self::max_m_per_px(r, h));
        let after = self.dir_at(px, py, w, h, r);
        if let (Some((b, _)), Some((a, _))) = (before, after) {
            self.rotate(DQuat::from_rotation_arc(a, b));
        }
    }

    /// The level map.comp draws at a direction: cells about one pixel (within 2^±0.5).
    pub fn level_at(&self, d: DVec3, rr: f64, r: f64, bias: f64) -> u8 {
        let (_, u, v) = cube::face_uv(d.to_array());
        let foot = self.m_per_px / (1.0 - rr).max(1e-6).sqrt();
        let l = ((cell0_m(r, u, v) / foot).log2() - bias).ceil();
        l.clamp(0.0, MAX_LEVEL as f64) as u8
    }

    /// Every tile the view draws at its wanted level, coarsest first, then nearest the centre.
    /// With a `margin`, the band that many pixels beyond the window instead (pan prefetch).
    pub fn wanted(&self, g: &Global, w: u32, h: u32, bias: f64, margin: f64) -> Vec<TileId> {
        let r = g.radius_m;
        let mut set = std::collections::HashMap::new();
        let m = margin as i64;
        let step = SAMPLE_PX as usize;
        let xs: Vec<i64> = (-m..w as i64 + m).step_by(step).chain([w as i64 - 1 + m]).collect();
        let ys: Vec<i64> = (-m..h as i64 + m).step_by(step).chain([h as i64 - 1 + m]).collect();
        for &y in &ys {
            for &x in &xs {
                if m > 0 && x >= 0 && y >= 0 && x < w as i64 && y < h as i64 {
                    continue;
                }
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let Some((d, rr)) = self.dir_at(px, py, w, h, r) else { continue };
                let level = self.level_at(d, rr, r, bias);
                let id = TileId::of(cube::cell_of(d.to_array(), level));
                let dist = (px - w as f64 * 0.5).powi(2) + (py - h as f64 * 0.5).powi(2);
                let e = set.entry(id).or_insert(dist);
                *e = e.min(dist);
            }
        }
        let mut v: Vec<(TileId, f64)> = set.into_iter().collect();
        v.sort_by(|a, b| a.0.level.cmp(&b.0.level).then(a.1.total_cmp(&b.1)).then(a.0.cmp(&b.0)));
        v.into_iter().map(|t| t.0).collect()
    }

    /// Vertical exaggeration for hill shading: none at street scale, growing toward planet scale
    /// as on printed relief maps, where real slopes would be invisible.
    fn exaggeration(&self) -> f64 {
        (self.m_per_px / 2.0).sqrt().clamp(1.0, 30.0)
    }

    pub fn write_params(&self, g: &mut MapGpu, r: f64, bias: f64, layer: u32) {
        let mut b = Vec::with_capacity(super::gpu::HEADER);
        for v in [self.centre, self.east, self.north] {
            for x in [v.x, v.y, v.z, 0.0] {
                b.extend_from_slice(&x.to_le_bytes());
            }
        }
        for x in [self.m_per_px, r, bias, self.exaggeration()] {
            b.extend_from_slice(&x.to_le_bytes());
        }
        let ext = g.extent;
        for x in [ext.width, ext.height, (super::gpu::TABLE - 1) as u32, layer] {
            b.extend_from_slice(&x.to_le_bytes());
        }
        debug_assert_eq!(b.len(), super::gpu::HEADER);
        g.params.write(0, &b);
    }

    pub fn describe(&self, _r: f64, width: u32) -> Value {
        let c = self.centre;
        let r6 = |x: f64| (x * 1e6).round() / 1e6;
        json!({
            "lat": r6(c.y.clamp(-1.0, 1.0).asin().to_degrees()),
            "lon": r6((-c.z).atan2(c.x).to_degrees()),
            "span_m": (self.m_per_px * width as f64 * 1000.0).round() / 1000.0,
            "m_per_px": self.m_per_px,
        })
    }
}

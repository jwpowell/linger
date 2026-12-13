//! G3 (S5): stones as rigid bodies, promoted from scenery and demoted back to it.
//!
//! Every rock in the world is scenery: a pose in the scene and nothing else. A rock joins the
//! rigid-body world when something acts on it: the player's hands, the ground going from under it
//! (a spade or water), a moving stone coming near, or a live-link placement. Its neighbours join
//! asleep, so they cost nothing until a moving stone touches them, which wakes them: that is
//! promotion on touch (C10). When every body is asleep again and nothing is held, all of them go
//! back to scenery at their new poses (demotion), and the world is empty until the next touch.
//!
//! The ground is a heightfield of the layered ground's 2 cm cells over the bodies' footprint.
//! The generated world draws the ground through its half-buried stones, so a stone joining the
//! world first cuts its socket into the ground (`Ground::carve`); lifted out, it leaves the hollow
//! it sat in, and the socket's walls are free to slump.
//!
//! Deterministic (P1): Rapier with `enhanced-determinism` (libm, scalar maths), one 1/60 s step a
//! tick (I7), bodies inserted in id order. Only simulation moves a stone (I8): the player's hand is
//! a logged change, resolved here.

use std::collections::{BTreeMap, BTreeSet};

use glam::{DQuat, DVec3};
use rapier3d::math::{Pose, Rotation as RQ, Vector as RV};
use rapier3d::parry::utils::Array2;
use rapier3d::prelude::*;

use crate::ground::{Base, CELL, Cell, Ground};
use crate::scene::Object;
use crate::worldgen::{self, Kind};

/// How far the hands reach from the standing eye (m): a stoop or a crouch brings the hands to the
/// ground about a metre ahead of the feet, as the spade's reach does.
pub const REACH_M: f64 = 2.2;
/// The heaviest stone a person lifts and carries in front of them without help (kg). Manual
/// handling guidance puts a close two-handed lift at 25 kg for most adults.
pub const LIFT_MAX_KG: f32 = 25.0;
/// A shove: about 300 N for 0.3 s at the stone's surface (N s).
const SHOVE_NS: f32 = 90.0;
/// A carried stone is held this far ahead of and below the eye (m), and moves toward that point
/// no faster than a hand does (m/s).
const HOLD_AHEAD_M: f64 = 0.5;
const HOLD_BELOW_M: f64 = 0.5;
const HAND_SPEED: f64 = 1.5;
/// The ground heightfield extends this far beyond the bodies (m), and at most this wide.
const HF_MARGIN_M: f64 = 0.6;
const HF_MAX_M: f64 = 10.0;
/// A stone gathers the scenery around it only while it moves faster than this (m/s, rad/s).
const GATHER_SPEED: f32 = 0.05;
const GATHER_SPIN: f32 = 0.5;
/// A stone slower than this (m/s, rad/s) for REST_TICKS in a row goes back to scenery on its own,
/// whatever the stones touching it do. The physics only sleeps a whole touching group at once, and
/// a hundred stones settling against each other on the 2 cm heightfield never all stopped: they
/// stayed simulated at 50 ms a step (PG-G dry run, 2026-12-13).
const REST_SPEED: f32 = 0.01;
const REST_SPIN: f32 = 0.1;
const REST_TICKS: u32 = 30;
/// I7: at most this many stones are simulated at once; the ground's changes and moving stones
/// bring no more to life past it (a stone in hand always comes). A stony fan undermined at the
/// player's feet brought a hundred into the world at about 0.5 ms a step each, and the game fell
/// seconds behind (PG-G dry run, 2026-12-13).
pub const MAX_BODIES: usize = 24;
/// Angular rock on rock and gravel: friction about 0.85 at low normal stress (Byerlee 1978), so a
/// stone rests up to about 40°; little bounce off sand or stone. At 0.6 every stone woken on a
/// generated range slope crept off its seat (PG-G dry run, 2026-12-13).
const FRICTION: f32 = 0.85;
const RESTITUTION: f32 = 0.1;

/// Bulk density of a stone by its material (kg/m³).
pub fn density(material: u32) -> f32 {
    match material {
        worldgen::MAT_BASALT => 2900.0,
        worldgen::MAT_SANDSTONE => 2300.0,
        _ => 2600.0,
    }
}

fn rv(v: DVec3) -> RV {
    RV::new(v.x as f32, v.y as f32, v.z as f32)
}
fn dv(v: RV) -> DVec3 {
    DVec3::new(v.x as f64, v.y as f64, v.z as f64)
}
fn rq(q: DQuat) -> RQ {
    RQ::from_xyzw(q.x as f32, q.y as f32, q.z as f32, q.w as f32).normalize()
}
fn dq(q: RQ) -> DQuat {
    DQuat::from_xyzw(q.x as f64, q.y as f64, q.z as f64, q.w as f64).normalize()
}

struct Body {
    handle: RigidBodyHandle,
    collider: ColliderHandle,
    /// The socket cells it still props, each with the ground's height before the cut: a cell is
    /// released (its walls may fail) once no part of the stone is left in its hole.
    socket: Vec<(Cell, f32)>,
    mass: f32,
    /// Ticks in a row it has been at rest (see REST_TICKS).
    still: u32,
}

struct Field {
    handle: ColliderHandle,
    /// Cells [lo, hi) it samples, and its heights (rows along z), kept so a change rewrites only
    /// its own cells: reading every cell from the ground again took 50 to 120 ms a rebuild, every
    /// tick while sockets slumped (PG-G dry run, 2026-12-13).
    lo: Cell,
    hi: Cell,
    heights: Array2<f32>,
    scale: RV,
}

/// What the hands did, for the HUD and the live link.
#[derive(Clone, Debug, PartialEq)]
pub enum Hand {
    Lifted { id: String, kg: f32 },
    SetDown { id: String },
    Shoved { id: String, kg: f32 },
    Nothing,
}

pub struct Stones {
    world: PhysicsWorld,
    /// Unit hull points of each rock variant.
    hulls: Vec<Vec<RV>>,
    /// World position of the physics origin (the physics runs in f32 near it).
    origin: DVec3,
    bodies: BTreeMap<String, Body>,
    field: Option<Field>,
    /// Ground cells changed under the field since it was last brought up to date.
    stale: BTreeSet<Cell>,
    held: Option<String>,
    /// Ground cells this module changed itself (sockets), not to be read back as undermining.
    own: BTreeSet<Cell>,
    ticks: u64,
    pub promoted: u64,
    pub demoted: u64,
    /// Socket cells cut, and socket cells released (the stone moved off them).
    pub socket_cut: u64,
    pub socket_released: u64,
    /// Heightfields built (each reads the ground under every body), and updated in place.
    pub field_builds: u64,
    pub field_updates: u64,
}

/// Whether any of a stone is still in a socket cell's hole: on the vertical through the cell's
/// centre between the floor (`floor`, from a little below) and the ground's height before the
/// cut (`top`). While it is, the hole's walls lean on it.
fn in_hole(shape: &dyn Shape, pose: &Pose, origin: DVec3, cell: Cell, floor: f32, top: f32) -> bool {
    let x = (cell.0 as f64 + 0.5) * CELL - origin.x;
    let z = (cell.1 as f64 + 0.5) * CELL - origin.z;
    let from = (floor as f64 - origin.y - 0.02) as f32;
    let ray = Ray::new(RV::new(x as f32, from, z as f32), RV::new(0.0, 1.0, 0.0));
    shape.cast_ray(pose, &ray, (top - floor).max(0.0) + 0.02, true).is_some()
}

impl Stones {
    pub fn new(seed: u64) -> Self {
        let hulls = (0..worldgen::ROCK_VARIANTS)
            .map(|v| crate::gfx::mesh::rock_points(seed, v).into_iter().map(|p| RV::new(p.x, p.y, p.z)).collect())
            .collect();
        Stones {
            world: PhysicsWorld::new(),
            hulls,
            origin: DVec3::ZERO,
            bodies: BTreeMap::new(),
            field: None,
            stale: BTreeSet::new(),
            held: None,
            own: BTreeSet::new(),
            ticks: 0,
            promoted: 0,
            socket_cut: 0,
            socket_released: 0,
            field_builds: 0,
            field_updates: 0,
            demoted: 0,
        }
    }

    pub fn active(&self) -> usize {
        self.bodies.len()
    }

    /// Bodies moving faster than the gather threshold.
    pub fn fast(&self) -> usize {
        self.bodies
            .values()
            .filter(|b| {
                let rb = &self.world.bodies[b.handle];
                !rb.is_sleeping() && (rb.linvel().length() > GATHER_SPEED || rb.angvel().length() > GATHER_SPIN)
            })
            .count()
    }

    pub fn awake(&self) -> usize {
        self.bodies.values().filter(|b| !self.world.bodies[b.handle].is_sleeping()).count()
    }

    /// The awake bodies: id, position, speed (m/s) and spin (rad/s), for the live link.
    pub fn awake_bodies(&self) -> Vec<(String, DVec3, f64, f64)> {
        self.bodies
            .iter()
            .filter(|(_, b)| !self.world.bodies[b.handle].is_sleeping())
            .map(|(id, b)| {
                let rb = &self.world.bodies[b.handle];
                (
                    id.clone(),
                    dv(rb.translation()) + self.origin,
                    rb.linvel().length() as f64,
                    rb.angvel().length() as f64,
                )
            })
            .collect()
    }

    pub fn held(&self) -> Option<(&str, f32)> {
        self.held.as_deref().map(|id| (id, self.bodies[id].mass))
    }

    pub fn is_simulated(&self, id: &str) -> bool {
        self.bodies.contains_key(id)
    }

    /// The rock's collision shape at its scale.
    fn shape(&self, o: &Object) -> SharedShape {
        let s = o.scale as f32;
        let pts: Vec<RV> = self.hulls[(o.variant % worldgen::ROCK_VARIANTS) as usize].iter().map(|p| *p * s).collect();
        SharedShape::convex_hull(&pts).unwrap_or_else(|| SharedShape::ball(0.4 * s))
    }

    fn pose(&self, pos: DVec3, rot: DQuat) -> Pose {
        Pose::from_parts(rv(pos - self.origin), rq(rot))
    }

    pub fn mass_of(&self, o: &Object) -> f32 {
        self.shape(o).mass_properties(density(o.material)).mass()
    }

    /// Bring a rock into the rigid-body world (promotion). Cuts its socket. A new body always
    /// starts awake (it sleeps once at rest); `awake` also wakes one already simulated.
    pub fn promote<B: Base>(&mut self, id: &str, o: &Object, awake: bool, ground: &mut Ground<B>) {
        if o.kind != Kind::Rock {
            return;
        }
        if let Some(b) = self.bodies.get(id) {
            if awake {
                self.world.bodies[b.handle].wake_up(true);
            }
            return;
        }
        if self.bodies.is_empty() {
            // Keep the f32 physics near its stones: centimetre-exact at any distance from spawn.
            self.origin = DVec3::new((o.pos.x / CELL).round() * CELL, o.pos.y.round(), (o.pos.z / CELL).round() * CELL);
        }
        let shape = self.shape(o);
        let pose = self.pose(o.pos, o.rotation());
        let mass = shape.mass_properties(density(o.material)).mass();
        let socket = self.carve_socket(&*shape, &pose, ground);
        // Always inserted awake: one inserted asleep and woken later (by a neighbour or a field
        // rebuild) fell through the field for several steps before its contacts formed (traced,
        // 2026-12-13). At rest in its socket it falls asleep again within a few steps.
        let body = RigidBodyBuilder::dynamic().pose(pose).build();
        let collider = ColliderBuilder::new(shape)
            .density(density(o.material))
            .friction(FRICTION)
            .restitution(RESTITUTION)
            .build();
        let (handle, collider) = self.world.insert(body, collider);
        self.bodies.insert(id.to_string(), Body { handle, collider, socket, mass, still: 0 });
        self.promoted += 1;
    }

    /// Cut the stone's socket: every cell under it whose ground stands above the stone's underside.
    fn carve_socket<B: Base>(&mut self, shape: &dyn Shape, pose: &Pose, ground: &mut Ground<B>) -> Vec<(Cell, f32)> {
        let aabb = shape.compute_aabb(pose);
        let (lo, hi) = (dv(aabb.mins) + self.origin, dv(aabb.maxs) + self.origin);
        let c0 = Ground::<B>::cell_at(lo.x, lo.z);
        let c1 = Ground::<B>::cell_at(hi.x, hi.z);
        let mut out = Vec::new();
        let up = RV::new(0.0, 1.0, 0.0);
        let below = (lo.y - 0.05 - self.origin.y) as f32;
        let span = (hi.y - lo.y + 0.1) as f32;
        for j in c0.1..=c1.1 {
            for i in c0.0..=c1.0 {
                let x = (i as f64 + 0.5) * CELL - self.origin.x;
                let z = (j as f64 + 0.5) * CELL - self.origin.z;
                let ray = Ray::new(RV::new(x as f32, below, z as f32), up);
                if let Some(t) = shape.cast_ray(pose, &ray, span, true) {
                    let h = (self.origin.y + (below + t) as f64) as f32;
                    let top = ground.height((i, j));
                    if ground.carve((i, j), h) {
                        out.push(((i, j), top));
                        self.own.insert((i, j));
                    }
                }
            }
        }
        // The heightfield must take the socket too: ground_changed skips the stone's own cells,
        // so without this a stone joining under an existing field sat inside uncut ground and
        // was pushed out of it, centimetres, as if it had left its seat (PG-G dry run, 2026-12-13).
        self.stale.extend(out.iter().map(|(c, _)| *c));
        self.socket_cut += out.len() as u64;
        out
    }

    /// Ground cells changed this tick (dig, slump, water). Rebuild the field under the bodies, wake
    /// bodies over the change, and promote scenery rocks the change undermined.
    pub fn ground_changed<B: Base>(
        &mut self,
        cells: &BTreeSet<Cell>,
        objects: &BTreeMap<String, Object>,
        ground: &mut Ground<B>,
    ) {
        let own = std::mem::take(&mut self.own);
        let cells: Vec<Cell> = cells.iter().filter(|c| !own.contains(c)).copied().collect();
        if cells.is_empty() {
            return;
        }
        let (mut lo, mut hi) = ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN));
        for c in &cells {
            lo = (lo.0.min(c.0), lo.1.min(c.1));
            hi = (hi.0.max(c.0), hi.1.max(c.1));
        }
        if let Some(f) = &self.field
            && lo.0 < f.hi.0
            && hi.0 >= f.lo.0
            && lo.1 < f.hi.1
            && hi.1 >= f.lo.1
        {
            self.stale
                .extend(cells.iter().filter(|c| (f.lo.0..f.hi.0).contains(&c.0) && (f.lo.1..f.hi.1).contains(&c.1)));
        }
        let set: BTreeSet<Cell> = cells.iter().copied().collect();
        let over = |x0: f64, z0: f64, x1: f64, z1: f64| {
            let (a, b) = (Ground::<B>::cell_at(x0, z0), Ground::<B>::cell_at(x1, z1));
            if a.0 > hi.0 || b.0 < lo.0 || a.1 > hi.1 || b.1 < lo.1 {
                return false;
            }
            (a.1..=b.1).any(|j| (a.0..=b.0).any(|i| set.contains(&(i, j))))
        };
        // Bodies over the change wake (a sleeping body does not feel its support go).
        for b in self.bodies.values() {
            let c = &self.world.colliders[b.collider];
            let aabb = c.compute_aabb();
            let (l, h) = (dv(aabb.mins) + self.origin, dv(aabb.maxs) + self.origin);
            if over(l.x - CELL, l.z - CELL, h.x + CELL, h.z + CELL) {
                self.world.bodies[b.handle].wake_up(true);
            }
        }
        // Scenery rocks are undermined only where the change took ground from under them: sand a
        // slump or a footprint's rim lays against a stone does not move it (PG-G dry run: every
        // rim woke the stones beside it, which slid on the range's slopes and slumped their
        // sockets, and the chain ran on).
        let lost: BTreeSet<Cell> = cells.iter().copied().filter(|c| ground.lowered(*c)).collect();
        let under = |x0: f64, z0: f64, x1: f64, z1: f64| {
            let (a, b) = (Ground::<B>::cell_at(x0, z0), Ground::<B>::cell_at(x1, z1));
            (a.1..=b.1).any(|j| (a.0..=b.0).any(|i| lost.contains(&(i, j))))
        };
        let (x0, z0) = (lo.0 as f64 * CELL, lo.1 as f64 * CELL);
        let (x1, z1) = ((hi.0 + 1) as f64 * CELL, (hi.1 + 1) as f64 * CELL);
        let hit: Vec<(String, Object)> = objects
            .iter()
            .filter(|(id, o)| {
                let r = 0.5 * o.scale;
                o.kind == Kind::Rock
                    && !self.bodies.contains_key(*id)
                    && ground.in_focus(Ground::<B>::cell_at(o.pos.x, o.pos.z))
                    && o.pos.x + r >= x0
                    && o.pos.x - r <= x1
                    && o.pos.z + r >= z0
                    && o.pos.z - r <= z1
                    && over(o.pos.x - r, o.pos.z - r, o.pos.x + r, o.pos.z + r)
                    && under(o.pos.x - r, o.pos.z - r, o.pos.x + r, o.pos.z + r)
            })
            .map(|(id, o)| (id.clone(), o.clone()))
            .collect();
        for (id, o) in hit {
            if self.bodies.len() >= MAX_BODIES {
                break;
            }
            self.promote(&id, &o, true, ground);
        }
    }

    /// Bring scenery rocks near moving stones into the world asleep, so a moving stone meets them.
    /// The stones moving, each as the centre and reach of the room it may sweep soon.
    fn moving(&self) -> Vec<(DVec3, f64)> {
        self.bodies
            .values()
            // Moving, not merely awake: a stone settling into its seat at millimetres a second
            // meets nothing, and gathering for it made each newcomer gather its neighbours, a
            // flood over a whole stony fan (PG-G dry run, 2026-12-13: 500 stones).
            .filter(|b| {
                let rb = &self.world.bodies[b.handle];
                !rb.is_sleeping() && (rb.linvel().length() > GATHER_SPEED || rb.angvel().length() > GATHER_SPIN)
            })
            .map(|b| {
                let c = &self.world.colliders[b.collider];
                let aabb = c.compute_aabb();
                let centre = dv((aabb.mins + aabb.maxs) * 0.5) + self.origin;
                let speed = self.world.bodies[b.handle].linvel().length() as f64;
                (centre, 0.5 * dv(aabb.maxs - aabb.mins).length() + 0.3 + speed * 0.5)
            })
            .collect()
    }

    fn gather<B: Base>(&mut self, objects: &BTreeMap<String, Object>, ground: &mut Ground<B>) {
        let moving = self.moving();
        if moving.is_empty() {
            return;
        }
        let near: Vec<(String, Object)> = objects
            .iter()
            .filter(|(id, o)| {
                o.kind == Kind::Rock
                    && !self.bodies.contains_key(*id)
                    // I7: stones come to life only where the ground moves (the player's square).
                    && ground.in_focus(Ground::<B>::cell_at(o.pos.x, o.pos.z))
                    && moving.iter().any(|(c, r)| o.pos.distance(*c) < r + 0.6 * o.scale)
            })
            .map(|(id, o)| (id.clone(), o.clone()))
            .collect();
        for (id, o) in near {
            if self.bodies.len() >= MAX_BODIES {
                break;
            }
            self.promote(&id, &o, false, ground);
        }
    }

    /// Make sure the heightfield covers every body; rebuild it from the ground when it does not or
    /// when the ground under it changed.
    fn fit_field<B: Base>(&mut self, ground: &Ground<B>) {
        let (mut lo, mut hi) = (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN));
        for b in self.bodies.values() {
            let aabb = self.world.colliders[b.collider].compute_aabb();
            lo = lo.min(dv(aabb.mins) + self.origin);
            hi = hi.max(dv(aabb.maxs) + self.origin);
        }
        let need0 = Ground::<B>::cell_at(lo.x - 0.2, lo.z - 0.2);
        let need1 = Ground::<B>::cell_at(hi.x + 0.2, hi.z + 0.2);
        let oy = self.origin.y as f32;
        if let Some(f) = &mut self.field
            && need0.0 >= f.lo.0
            && need0.1 >= f.lo.1
            && need1.0 < f.hi.0
            && need1.1 < f.hi.1
        {
            // It still covers every body: rewrite the changed cells only.
            let stale = std::mem::take(&mut self.stale);
            let mut any = false;
            for c in stale {
                if (f.lo.0..f.hi.0).contains(&c.0) && (f.lo.1..f.hi.1).contains(&c.1) {
                    f.heights[((c.1 - f.lo.1) as usize, (c.0 - f.lo.0) as usize)] = ground.height(c) - oy;
                    any = true;
                }
            }
            if any {
                let shape = SharedShape::heightfield(f.heights.clone(), f.scale);
                self.world.colliders[f.handle].set_shape(shape);
                self.field_updates += 1;
            }
            return;
        }
        self.stale.clear();
        let max_cells = (HF_MAX_M / CELL) as i32;
        let mut c0 = Ground::<B>::cell_at(lo.x - HF_MARGIN_M, lo.z - HF_MARGIN_M);
        let mut c1 = Ground::<B>::cell_at(hi.x + HF_MARGIN_M, hi.z + HF_MARGIN_M);
        // A wide spread of bodies is cut to the field's limit around their middle (I7).
        for (a, b) in [(&mut c0.0, &mut c1.0), (&mut c0.1, &mut c1.1)] {
            if *b - *a > max_cells {
                let m = (*a + *b) / 2;
                *a = m - max_cells / 2;
                *b = m + max_cells / 2;
            }
        }
        let (nx, nz) = ((c1.0 - c0.0 + 1) as usize, (c1.1 - c0.1 + 1) as usize);
        // Rows advance along z, columns along x (parry's heightfield layout).
        let heights = Array2::from_fn(nz, nx, |r, c| ground.height((c0.0 + c as i32, c0.1 + r as i32)) - oy);
        let scale = RV::new(((nx - 1) as f64 * CELL) as f32, 1.0, ((nz - 1) as f64 * CELL) as f32);
        let centre = DVec3::new(
            (c0.0 as f64 + 0.5 + (nx - 1) as f64 * 0.5) * CELL - self.origin.x,
            0.0,
            (c0.1 as f64 + 0.5 + (nz - 1) as f64 * 0.5) * CELL - self.origin.z,
        );
        let collider = ColliderBuilder::heightfield(heights.clone(), scale)
            .translation(rv(centre))
            .friction(FRICTION)
            .restitution(0.0)
            .build();
        if let Some(f) = self.field.take() {
            self.world.remove_collider(f.handle);
        }
        let handle = self.world.insert_collider(collider, None);
        self.field_builds += 1;
        self.field = Some(Field { handle, lo: c0, hi: (c1.0 + 1, c1.1 + 1), heights, scale });
    }

    /// One tick of the stones. `eye` and `ahead` (horizontal unit) place a carried stone. Returns
    /// the poses of the stones that moved, and the stones demoted to scenery this tick.
    pub fn tick<B: Base>(
        &mut self,
        eye: DVec3,
        ahead: DVec3,
        objects: &BTreeMap<String, Object>,
        ground: &mut Ground<B>,
    ) -> Vec<(String, DVec3, DQuat)> {
        if self.bodies.is_empty() {
            return Vec::new();
        }
        self.ticks += 1;
        if self.ticks.is_multiple_of(6) {
            self.gather(objects, ground);
        }
        self.fit_field(ground);
        if let Some(id) = &self.held {
            let b = &self.bodies[id];
            let target = eye + ahead * HOLD_AHEAD_M - DVec3::Y * HOLD_BELOW_M;
            let rb = &mut self.world.bodies[b.handle];
            let pos = dv(rb.center_of_mass()) + self.origin;
            let mut v = (target - pos) / crate::env::TICK_DT;
            if v.length() > HAND_SPEED {
                v = v.normalize() * HAND_SPEED;
            }
            rb.set_linvel(rv(v), true);
            rb.set_angvel(rb.angvel() * 0.8, true);
            // Caught on something it cannot pass, beyond the arms' reach: the hands let go.
            if pos.distance(eye) > REACH_M + 0.3 {
                rb.set_gravity_scale(1.0, true);
                self.held = None;
            }
        }
        self.world.step();
        let mut moved = Vec::new();
        let mut stir = Vec::new();
        let origin = self.origin;
        for (id, b) in self.bodies.iter_mut() {
            let rb = &self.world.bodies[b.handle];
            if rb.is_sleeping() {
                b.still = REST_TICKS;
                continue;
            }
            let p = dv(rb.translation()) + origin;
            // Socket cells the stone has moved off are released, one by one; those it still rests
            // over stay propped. Releasing the whole socket once a stone moved a little let every
            // stone settling a few centimetres into the simulation slump its socket and wake the
            // next (PG-G dry run, 2026-12-13: 400 stones, 180k cells).
            if !b.socket.is_empty() && self.ticks.is_multiple_of(6) {
                let c = &self.world.colliders[b.collider];
                let before = b.socket.len();
                b.socket.retain(|&(cell, top)| {
                    let still = in_hole(c.shape(), c.position(), origin, cell, ground.height(cell), top);
                    if !still {
                        stir.push(cell);
                    }
                    still
                });
                self.socket_released += (before - b.socket.len()) as u64;
            }
            if rb.linvel().length() < REST_SPEED && rb.angvel().length() < REST_SPIN {
                b.still += 1;
            } else {
                b.still = 0;
            }
            moved.push((id.clone(), p, dq(*rb.rotation())));
        }
        if !stir.is_empty() {
            ground.stir(&stir);
        }
        // Stones at rest go back to scenery one by one, where they lie (their last pose went out
        // with `moved`); the one in hand stays.
        // Not while a moving stone could reach it, nor while one still settling touches it: as
        // scenery it would no longer stop or hold that stone.
        let mut moving = self.moving();
        for b in self.bodies.values().filter(|b| b.still < REST_TICKS) {
            let aabb = self.world.colliders[b.collider].compute_aabb();
            let centre = dv((aabb.mins + aabb.maxs) * 0.5) + self.origin;
            moving.push((centre, 0.5 * dv(aabb.maxs - aabb.mins).length() + 0.02));
        }
        let rested: Vec<String> = self
            .bodies
            .iter()
            .filter(|(id, b)| {
                if b.still < REST_TICKS || self.held.as_deref() == Some(id.as_str()) {
                    return false;
                }
                let aabb = self.world.colliders[b.collider].compute_aabb();
                let centre = dv((aabb.mins + aabb.maxs) * 0.5) + self.origin;
                let r = 0.5 * dv(aabb.maxs - aabb.mins).length();
                !moving.iter().any(|(c, reach)| c.distance(centre) < reach + r)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in rested {
            if let Some(b) = self.bodies.remove(&id) {
                self.world.remove_body(b.handle);
                self.demoted += 1;
            }
        }
        // All at rest and nothing in hand: back to scenery.
        if self.held.is_none() && self.bodies.values().all(|b| self.world.bodies[b.handle].is_sleeping()) {
            self.demoted += self.bodies.len() as u64;
            self.clear();
        }
        moved
    }

    /// Empty the rigid-body world (a demotion of everything in it, or a scene rebuild).
    pub fn clear(&mut self) {
        self.world = PhysicsWorld::new();
        self.bodies.clear();
        self.field = None;
        self.held = None;
    }

    /// The nearest rock the ray from `eye` along `dir` meets within reach, before the ground.
    pub fn pick<B: Base>(
        &self,
        eye: DVec3,
        dir: DVec3,
        objects: &BTreeMap<String, Object>,
        ground: &Ground<B>,
    ) -> Option<(String, f64)> {
        let ground_t = ground_hit(eye, dir, ground).unwrap_or(REACH_M);
        let mut best: Option<(String, f64)> = None;
        let origin = eye.floor();
        for (id, o) in objects {
            if o.kind != Kind::Rock || o.pos.distance(eye) > REACH_M + o.scale {
                continue;
            }
            let shape = self.shape(o);
            let pose = Pose::from_parts(rv(o.pos - origin), rq(o.rotation()));
            let ray = Ray::new(rv(eye - origin), rv(dir));
            if let Some(t) = shape.cast_ray(&pose, &ray, ground_t as f32 + 0.05, true)
                && best.as_ref().is_none_or(|b| (t as f64) < b.1)
            {
                best = Some((id.clone(), t as f64));
            }
        }
        best
    }

    /// The player's hands at the ray from `eye` along `dir` (S8 → IF8 → S5): set down what they
    /// hold where they look; lift a stone a person can carry; shove one too heavy to lift.
    pub fn hand<B: Base>(
        &mut self,
        eye: DVec3,
        dir: DVec3,
        objects: &BTreeMap<String, Object>,
        ground: &mut Ground<B>,
    ) -> Hand {
        if let Some(id) = self.held.take() {
            let b = &self.bodies[&id];
            // Where the look meets the ground or another stone, within reach.
            let mut others = objects.clone();
            others.remove(&id);
            let t_ground = ground_hit(eye, dir, ground).unwrap_or(REACH_M);
            let t = self.pick(eye, dir, &others, ground).map_or(t_ground, |(_, t)| t.min(t_ground));
            let spot = eye + dir * t.min(REACH_M);
            let rb = &mut self.world.bodies[b.handle];
            let aabb = self.world.colliders[b.collider].compute_aabb();
            let p = dv(rb.translation()) + self.origin;
            let (lo, hi) = (dv(aabb.mins) + self.origin, dv(aabb.maxs) + self.origin);
            let mid = (lo + hi) * 0.5;
            let to = DVec3::new(spot.x + (p.x - mid.x), spot.y + (p.y - lo.y) + 0.01, spot.z + (p.z - mid.z));
            rb.set_translation(rv(to - self.origin), true);
            rb.set_linvel(RV::ZERO, true);
            rb.set_angvel(RV::ZERO, true);
            rb.set_gravity_scale(1.0, true);
            return Hand::SetDown { id };
        }
        let Some((id, t)) = self.pick(eye, dir, objects, ground) else { return Hand::Nothing };
        let o = &objects[&id];
        let kg = self.mass_of(o);
        self.promote(&id, o, true, ground);
        let b = &self.bodies[&id];
        let rb = &mut self.world.bodies[b.handle];
        if kg <= LIFT_MAX_KG {
            rb.set_gravity_scale(0.0, true);
            self.held = Some(id.clone());
            Hand::Lifted { id, kg }
        } else {
            let flat = DVec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
            let at = eye + dir * t;
            rb.apply_impulse_at_point(rv(flat * SHOVE_NS as f64), rv(at - self.origin), true);
            Hand::Shoved { id, kg }
        }
    }
}

/// Distance along the ray to the ground, within reach.
fn ground_hit<B: Base>(eye: DVec3, dir: DVec3, ground: &Ground<B>) -> Option<f64> {
    let mut t = 0.0;
    while t < REACH_M {
        t += 0.01;
        let p = eye + dir * t;
        if p.y <= ground.height(Ground::<B>::cell_at(p.x, p.z)) as f64 {
            return Some(t);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ground::{Column, DEPTH, Mat, Seg};

    /// Flat damp sand at y = 0.
    struct Flat;
    impl Base for Flat {
        fn column(&self, _c: Cell) -> Column {
            Column {
                datum: -DEPTH,
                segs: vec![Seg { mat: Mat::Sand, thick: DEPTH, moisture: 0.05, loose: false }],
                disturbed: false,
            }
        }
    }

    fn rock(pos: [f64; 3], scale: f64, material: u32) -> Object {
        Object { kind: Kind::Rock, variant: 1, material, pos: DVec3::from(pos), yaw: 0.3, scale, base: true, rot: None }
    }

    struct World {
        stones: Stones,
        ground: Ground<Flat>,
        objects: BTreeMap<String, Object>,
    }

    impl World {
        fn new(rocks: &[(&str, Object)]) -> Self {
            World {
                stones: Stones::new(1),
                ground: Ground::new(Flat),
                objects: rocks.iter().map(|(id, o)| (id.to_string(), o.clone())).collect(),
            }
        }

        /// Run until everything is back to scenery (or `max_s` passes). Returns the seconds taken.
        fn run(&mut self, max_s: f64) -> f64 {
            let n = (max_s * 60.0) as usize;
            for k in 0..n {
                self.ground.settle(4);
                let changed = self.ground.take_changed();
                self.stones.ground_changed(&changed, &self.objects, &mut self.ground);
                let eye = DVec3::new(0.0, 1.65, 1.0);
                for (id, p, r) in self.stones.tick(eye, DVec3::new(0.0, 0.0, -1.0), &self.objects, &mut self.ground) {
                    let o = self.objects.get_mut(&id).unwrap();
                    o.pos = p;
                    o.rot = Some(r);
                }
                if self.stones.active() == 0 {
                    return k as f64 / 60.0;
                }
            }
            max_s
        }

        fn wake(&mut self, id: &str) {
            let o = self.objects[id].clone();
            self.stones.promote(id, &o, true, &mut self.ground);
        }

        /// Lowest point of a stone (m).
        fn bottom(&self, id: &str) -> f64 {
            let o = &self.objects[id];
            let s = self.stones.shape(o);
            let pose = Pose::from_parts(rv(o.pos), rq(o.rotation()));
            s.compute_aabb(&pose).mins.y as f64
        }
    }

    #[test]
    fn a_field_of_undermined_stones_brings_no_more_than_the_cap_to_life() {
        // 100 seated cobbles on a 50 cm grid, and the ground dug out under every one at once.
        let names: Vec<String> = (0..100).map(|k| format!("r{k}")).collect();
        let rocks: Vec<(&str, Object)> = names
            .iter()
            .enumerate()
            .map(|(k, n)| {
                let (x, z) = ((k % 10) as f64 * 0.5 - 2.25, (k / 10) as f64 * 0.5 - 2.25);
                (n.as_str(), rock([x, worldgen::seat_y(0.0), z], 0.2, worldgen::MAT_BASALT))
            })
            .collect();
        let mut w = World::new(&rocks);
        for (_, o) in &rocks {
            let c = Ground::<Flat>::cell_at(o.pos.x, o.pos.z);
            for (di, dj) in [(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1)] {
                w.ground.carve((c.0 + di, c.1 + dj), -0.05);
            }
        }
        let mut most = 0;
        for _ in 0..120 {
            w.ground.settle(4);
            let changed = w.ground.take_changed();
            w.stones.ground_changed(&changed, &w.objects, &mut w.ground);
            w.stones.tick(DVec3::new(0.0, 1.65, 1.0), DVec3::new(0.0, 0.0, -1.0), &w.objects, &mut w.ground);
            most = most.max(w.stones.active());
        }
        assert!(most > 0, "the dug ground woke no stone");
        assert!(most <= MAX_BODIES, "{most} stones simulated at once");
    }

    #[test]
    fn a_seated_stone_woken_stays_in_its_seat() {
        // Generated stones seated as the generator seats them, woken (undermined nearby) or
        // gathered asleep beside a moving one, settle a few centimetres into the simulation and
        // must keep propping their sockets: in the PG-G dry run each such settle released a whole
        // socket, whose slump woke the next stone (2026-12-13: 400 stones, 180k cells).
        let d = 0.3;
        let seated = |x: f64| rock([x, worldgen::seat_y(0.0), 0.0], d, worldgen::MAT_BASALT);
        let mut w = World::new(&[("a", seated(0.0)), ("b", seated(0.6))]);
        w.wake("a");
        w.stones.tick(DVec3::new(0.0, 1.65, 1.0), DVec3::new(0.0, 0.0, -1.0), &w.objects, &mut w.ground);
        let o = w.objects["b"].clone();
        w.stones.promote("b", &o, false, &mut w.ground);
        let t = w.run(10.0);
        let (cut, released) = (w.stones.socket_cut, w.stones.socket_released);
        let slumped = w.ground.touched().count() as u64 - cut;
        eprintln!("back to scenery after {t:.2} s; {released} of {cut} socket cells released, {slumped} cells slumped");
        assert!(t < 5.0, "still moving after {t} s");
        assert!(released * 10 < cut, "{released} of {cut} socket cells released");
        assert!(slumped * 10 < cut, "{slumped} cells slumped beyond {cut} socket cells");
    }

    #[test]
    fn a_dropped_stone_comes_to_rest_on_the_ground_and_returns_to_scenery() {
        let mut w = World::new(&[("a", rock([0.0, 0.5, 0.0], 0.2, worldgen::MAT_BASALT))]);
        w.wake("a");
        let t = w.run(20.0);
        assert!(t < 15.0, "still moving after {t} s");
        assert_eq!(w.stones.active(), 0);
        assert_eq!(w.stones.demoted, 1);
        let b = w.bottom("a");
        assert!(b.abs() < 0.01, "rests with its underside at {b} m");
    }

    #[test]
    fn a_stone_set_on_another_stays_and_one_set_overhanging_topples() {
        // A flat-bottomed slab, and a cobble on it, centred and then well off its edge.
        for (off, stays) in [(0.0, true), (0.17, false)] {
            let mut w = World::new(&[
                ("slab", rock([0.0, 0.0, 0.0], 0.4, worldgen::MAT_SANDSTONE)),
                ("top", rock([off, 0.35, 0.0], 0.15, worldgen::MAT_BASALT)),
            ]);
            w.wake("slab");
            w.wake("top");
            w.run(30.0);
            assert_eq!(w.stones.active(), 0);
            let on = w.bottom("top") > 0.05;
            assert_eq!(on, stays, "offset {off}: top stone's underside at {}", w.bottom("top"));
        }
    }

    #[test]
    fn hands_lift_a_cobble_set_it_down_and_only_shove_a_boulder() {
        let mut w = World::new(&[
            ("cobble", rock([0.0, 0.0, 0.0], 0.18, worldgen::MAT_BASALT)),
            ("boulder", rock([0.0, 0.0, -0.9], 0.9, worldgen::MAT_BASALT)),
        ]);
        let eye = DVec3::new(0.0, 1.45, 0.5);
        let at = |p: DVec3| (p - eye).normalize();
        // The cobble weighs a few kilograms: lifted, carried, set down a little way off.
        let h = w.stones.hand(eye, at(DVec3::new(0.0, 0.02, 0.0)), &w.objects, &mut w.ground);
        let Hand::Lifted { kg, .. } = h else { panic!("{h:?}") };
        assert!((1.0..LIFT_MAX_KG).contains(&kg), "{kg} kg");
        for _ in 0..90 {
            for (id, p, r) in w.stones.tick(eye, DVec3::new(0.0, 0.0, -1.0), &w.objects, &mut w.ground) {
                let o = w.objects.get_mut(&id).unwrap();
                o.pos = p;
                o.rot = Some(r);
            }
        }
        assert!(w.objects["cobble"].pos.y > 0.7, "carried at {}", w.objects["cobble"].pos.y);
        let spot = DVec3::new(0.5, 0.0, 0.3);
        let h = w.stones.hand(eye, at(spot), &w.objects, &mut w.ground);
        assert!(matches!(h, Hand::SetDown { .. }), "{h:?}");
        w.run(20.0);
        let c = w.objects["cobble"].pos;
        assert!((c.x - spot.x).abs() < 0.15 && (c.z - spot.z).abs() < 0.15, "set down at {c}");
        // The boulder weighs most of a tonne: a shove does not move it.
        let before = w.objects["boulder"].pos;
        let h = w.stones.hand(eye, at(before + DVec3::Y * 0.1), &w.objects, &mut w.ground);
        let Hand::Shoved { kg, .. } = h else { panic!("{h:?}") };
        assert!(kg > 300.0, "{kg} kg");
        w.run(20.0);
        assert!(w.objects["boulder"].pos.distance(before) < 0.03);
    }

    #[test]
    fn digging_under_a_stone_brings_it_down_into_the_hole() {
        let mut w = World::new(&[("a", rock([0.0, -0.02, 0.0], 0.25, worldgen::MAT_SANDSTONE))]);
        let y0 = w.objects["a"].pos.y;
        // A spade bite right beside it, and one under its edge.
        w.ground.dig(0.14, 0.0, 0.1, 0.1);
        w.ground.dig(0.08, 0.0, 0.1, 0.1);
        let t = w.run(30.0);
        assert!(w.stones.promoted >= 1, "never promoted");
        assert_eq!(w.stones.active(), 0, "still moving after {t} s");
        let a = &w.objects["a"];
        assert!(a.pos.y < y0 - 0.01 || a.rot.is_some_and(|r| r.angle_between(DQuat::from_rotation_y(-0.3)) > 0.05));
    }

    #[test]
    fn the_same_touch_gives_the_same_poses() {
        let go = || {
            let mut w = World::new(&[
                ("a", rock([0.0, 0.6, 0.0], 0.2, worldgen::MAT_BASALT)),
                ("b", rock([0.05, 0.0, 0.0], 0.3, worldgen::MAT_SANDSTONE)),
            ]);
            w.wake("a");
            w.run(20.0);
            w.objects.values().map(|o| (o.pos.to_array(), o.rotation().to_array())).collect::<Vec<_>>()
        };
        let (a, b) = (go(), go());
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
    }
}

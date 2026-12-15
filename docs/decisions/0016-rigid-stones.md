# 0016: Stones as Rapier rigid bodies, promoted from scenery on demand (G3)

Date: 2026-12-13. Status: accepted.

## Context

G3 asks whether any rock in the scenery can become a physical object and settle again: stones
push, roll, stack and topple; scenery rocks promote on touch or undermining and demote when at rest
(C9, C10). The wash holds thousands of rocks. Replays must be exact (P1, P4), the clock never slows
(I7), and only simulation moves a stone (I8).

## Decision

- **Rapier 3D 0.36 with `enhanced-determinism`** (dropped by 0024). That feature makes parry and glam use libm
  and scalar maths, so a step gives the same bits on any x86-64 or ARM machine. One 1/60 s step
  per tick, with bodies inserted in id order.
- **Scenery by default; a rigid-body world only around something that moved.**
  - A rock joins the world (promotion) when:
    - the hands act on it;
    - the ground under its footprint changes (a spade bite, a slump, the water's hand-off), which
      is undermining;
    - a live-link placement puts it down.
  - Scenery rocks near a moving stone join asleep, so they cost nothing until it touches them.
    Rapier's waking of a touched sleeping body is the promotion on touch.
  - When every body is asleep and nothing is held, all of them return to the scene at their new
    poses (demotion), and the world is emptied. Between touches the cost is zero.
- **The ground is a heightfield of the layered ground's 2 cm cells**, fitted to the bodies'
  footprint plus 0.6 m and at most 10 m across. It is rebuilt when the ground under it changes.
  Bodies over a change are woken, because a sleeping body does not feel its support go.
- **Sockets.** The generated world draws its ground through half-buried stones. A stone joining the
  world first cuts its socket into the layered ground, down to its underside, with nothing coming
  out, because that volume was stone. Lifted out, it leaves the hollow it sat in. Once it has
  moved 2 cm, the socket's walls are woken and slump by G1's rules.
- **Shapes and mass.** The collider is the convex hull of the drawn rock at a coarser subdivision
  (162 points). Densities: basalt 2900 kg/m³, sandstone 2300, others 2600. Friction 0.6, little
  bounce.
- **Hands (key E, a logged `Change::Hand` with the look ray).**
  - A stone of 25 kg or less (the usual guide for a close two-handed lift) is lifted. It is carried
    half a metre ahead of and below the eye, moving toward that point no faster than 1.5 m/s, so
    it still collides on the way. E again sets it down where the player looks, on the ground or on
    another stone, which is how stacks are built.
  - A heavier stone gets a shove: 90 N s, about 300 N for 0.3 s, at the point touched. That rocks
    a 100 kg boulder and does not move a tonne.
- **Poses** live in the scene as a full rotation once a stone has moved. They are kept over the base
  and the overlay on rebuild and included in the scene hash.

## Alternatives

- **A custom solver** (convex hulls on a heightfield with sequential impulses) was rejected for
  now. It is a few weeks of work to reach Rapier's stacking stability, and determinism is
  available off the shelf.
- **Jolt, through bindings,** was rejected. Its determinism is as good, but it brings a C++
  toolchain and FFI into a pure Rust build.
- **Simulating every rock in the active zone all the time** was rejected. Thousands of sleeping
  bodies still cost broad-phase upkeep and memory, and gain nothing over waking them on demand.
- **Lifting a promoted stone clear of its embedding** instead of cutting a socket was rejected.
  It pops every touched stone upward, and lifting a stone would leave no hollow.

## Still to do

- Sound of stone on stone and on sand from contact impulses (A1 has the synthesis).
- Stones in water: buoyancy, drag, and blocking the flow (the water reads only the ground).
- The player's body does not collide with stones, and does not push them by walking into them.
- Small clasts drawn into the ground tiles are texture, not objects: disturbing them is G5.

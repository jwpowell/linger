# 0023: Stones from a fragmentation law and the slope's processes

Date: 2026-12-13. Status: accepted for playtest-6.

## Context

PG-G (playtest-5): "the rocks/pebbles seem really out of place in the 10 m range. Their evenness is
uncanny: I would not expect to see an even spread of the same sized rocks across a steep slope."
Band C's stone rule put at most one stone in each cell of a 0.5 m lattice, with a radius drawn from
0.35 to 1.65 times half the median. That gives a single size class and an even, nearly regular
spread: the variance of the stone count in 2 m squares was under its mean.

Fourteen photos of steep slopes in Death Valley and the Mojave (docs/references/desert-slope.md)
agree on these points:
- The ground is a continuous blanket of angular pieces from 2 to 30 cm.
- Sizes follow roughly a power law: many small stones, few cobbles, a rare boulder.
- Large blocks gather at ledges, breaks in slope and in channels.
- Fine soil shows in pockets tens of centimetres across, rarely as a bare metre.
- A slope's stones share one rock's colour.

## Alternatives

- **Tune the old rule** with a wider spread of radii and some noise on the cover. The lattice
  still makes the spread even, and one draw cannot give both many pebbles and a rare boulder.
- **Simulate the slope** (blocks released from ledges, rolling, creep, rainsplash). This is the
  most faithful, but it is not a pure function of the point (I1). It needs a solve per block, as
  band C gave up in decision 0021.
- **Size classes with process fields** (chosen). This stays a pure function of the region and the
  lattice cell.

## Decision

`RegionField::stones` draws seven size classes, doublings of radius from 3 cm to 3.84 m.
- **Lattice:** each class has its own lattice, with cells twice its largest radius.
- **Share of cover:** each class takes 2^(-0.3c) of the stone cover, which is N(>D) ∝ D^-2.3 for
  talus and colluvium. A class is cut where the ground's largest piece ends: twice the median on
  rock (a joint block), three times on alluvium.
- **Where the cover goes:**
  - Rill and gully floors keep a coarse lag (band C's surface now reports `hollow`).
  - Blocks gather near the critical slope.
  - Patches run down the slope (`gullies()` stripes plus value noise, scaled to unit spread).
    One field is shared by every class, and each class has its own field, more clumped for the
    larger sizes (lognormal).
  - Fine-soil pockets come from a 0.8 m field.
- **Overlap:** a stone that would sit inside a larger one is left out. Larger classes are drawn
  over a margin, so overlapping queries still agree.
- **Rock:** each stone carries the bed it came from, so the game colours a slope by its rock.
- **Arithmetic:** `exp` comes from `det::exp` (exactly rounded operations, P4), and the class
  shares are constants.

Bare rock now keeps a cover of 35 to 65% instead of 12 to 47%. Alluvium in `grain` is band C's
blended `wash`, not a smoothstep of the blended loose depth. The spline of the depth carried a
valley's fill tens of metres up the slopes beside it, which marked steep bare slopes as alluvium.

The engine thins gravel with distance: stones under 6 cm stop at 12 m and stones under 12 cm at
22 m, each stone at a hashed threshold, so the edge is a gradient and not a ring.

## Check

`stones_on_steep_slopes_are_mixed_and_patchy` (crates/planet/tests/region.rs) runs on the three
steepest bare slopes. It requires:
- more than five stones under 6 cm for each stone over 24 cm
- fine-soil pockets in at least 5% of 0.5 m squares, but bare 1 m squares under 10%
- large stones clustered, with the variance of 4 m square counts over 1.5 times the mean
- coarser stones on hollow floors
- identical stones from overlapping queries

Measured 2026-12-13: about 7,500 small to 120 to 260 large stones on each slope, pockets 17%, bare
metres 1 to 2%, large-stone variance over the mean 2.8 to 3.3, and mean radius 0.13 to 0.15 m on
hollow floors against 0.11 to 0.13 m between them. The old rule fails the size check, because it
drew no stones under 6 cm.

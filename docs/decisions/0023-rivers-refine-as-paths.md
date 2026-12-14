# 0023 Rivers are paths refined inside their parent cells

Date: 2026-12-14. Status: accepted.

Serves the M1 done-when line: "A river traced at planet scale is the same river at 10 m: same course, same
direction, never uphill."

## Decision

- **Rivers are decided on the 78 km lattice.** The global pass's drainage (priority flood, then flow to the lowest
  neighbour) gives each land cell a downstream neighbour. Cells whose catchment discharge is at least 2.5e10 m³/yr
  (about 800 m³/s) carry a river. After the last erosion pass, every land cell is raised to at least 0.5 m above
  the cell it drains to (pits filled to their spill), so level 0 falls strictly along every river.
- **Each cell carries flags, not geometry**: a river bit, the direction it leaves by, and the directions rivers enter
  by, in the cell's own face frame. A block of four children reads only its own parent's flags, so no flag is ever
  read in another face's frame.
- **A finer river stays in its parent's cells.** A river cell's children carry it on a 4-connected path from the
  child at the edge it enters by to the child at the edge it leaves by; tributaries join the nearest child already
  on the river. Which of the two children along a shared edge the river crosses at is a hash of the two parents'
  global indices, ordered by the child pairs' global indices, so both sides choose the same pair, across face edges
  too. Same course and same direction hold by construction.
- **Beds fall by construction.** River children are set in a band below their parent, ordered by steps to the
  block's exit: bed = E + h(1.5 rank - 1), with h at most half the fall to the downstream parent and half the rise
  to every upstream one. Every bed lies strictly between the midpoints to its neighbouring parents, so it falls
  across block boundaries as well as within them. The block's other children (banks) keep their own detail and
  are raised so the four average to the parent exactly (0022 holds). If the river fills all four children, the
  beds are centred on the parent instead. At a mouth the bed falls toward the sea by at most 2^-level m a level.
- **The map's rivers layer** draws a line from each river cell's centre to the next, at a bankfull width of
  4 sqrt(Q) m (Leopold and Maddock), never under a pixel.

## Ruled out

- **Routing flow on each level's own elevation.** A finer level's noise and gullies would move the river or send
  it into another basin. That breaks the promise.
- **Carving a precomputed polyline.** It needs either global state per window or a search over every river near a
  tile, and cutting a fixed depth breaks the exact parent mean unless the banks pay for it, which is what the
  block scheme does anyway.

## Limits, known

- The smallest fall between neighbouring river cells shrinks about 4x a level (31 mm at level 1, 1e-10 m at
  level 16). Below about level 19 it reaches f64 rounding on high ground and may become flat (not uphill).
- On the 4-neighbour lattice, level-0 courses make square detours that every finer level keeps. They show on the
  map as rectilinear bends 78 km across ("looks like a map of a real place", still open).
- Beds sit in a band only a fraction of the local fall below the banks, so rivers cut no visible valley on flat
  land yet. Incision scaled by discharge is the next generator step for rivers.
- Only rivers decided at level 0 exist; finer streams are still the gully pattern (levels 7 to 13), and catchments
  have no layer yet.

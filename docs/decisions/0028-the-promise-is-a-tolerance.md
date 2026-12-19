# 0028 The promise is a tolerance; mountains leave M1

Date: 2026-12-19. Status: accepted (Jeremy, after a project review in chat: "make the changes"). Answers report
question 58457b7c#q1. Changes `docs/Linger.md`; no code.

## What happened

The M1 line "mountain fronts as steep as real ones, statistics within the range of real data" took five days and
about nine designs (0025 tries 1 and 2, the step 3 carves, projected iterations, design A; 0026 one window, blended
stages, cut-only stages; 0027 carried floors, shared heights). Nothing reached the map. Each design stopped after
two tries, as the rules ask, with a correct diagnosis of its own failure, and the next one started the same day.

All of them kept three rules and changed only how ground is drawn inside them:

1. Children average exactly to their parent.
2. A cell's water stays inside the cell until its one exit (the nested drainage tree of 0025).
3. A tile is built from a small ring of parents, sharp within 1 s of a jump, the planet regenerated in 5 s.

Real catchments do not nest in squares. The seam measure rose as each build followed the rules more closely: 1.6
in the map, 3.3 to 3.5 (carve), 6.0 (carried floors), 9.5 (shared heights); real ground is 1.0. The one build
whose drainage agreed with itself (0026, one erosion window) was dropped for cost: 28 s against rule 3.

## Why the requirements led there

- `docs/Linger.md` stated the mechanism (exact averages, a 78 km base, halving) as the rule. The mechanism became
  tests, the tests passed on 2026-12-14, and after that they were fixed points the geology had to fit.
- The bar was "within the range of real data", which is pass or fail with no steps between. Partial gains had
  nowhere to land, and a table of seven statistics stood in for Jeremy's eye. One build beat real ground on
  closed hollows while its picture was trays and walls.
- The time budgets were proposals written before any cost was known.
- The hardest problem of the project sat inside the milestone for a development tool, judged only in 2D shaded
  relief.

## Decision

1. The promise rule is a tolerance: a finer level may not visibly contradict a coarser one (under a pixel at the
   size the coarser one is drawn; a river stays in its valley). Exact averages and nested drainage become the
   design of the day, Claude's to change by decision record.
2. The mountains line is replaced by rungs Jeremy can see: no grid, water makes sense, ranges read as ranges,
   then his ten-minute pan and three descents. Statistics against real data move to M3, for the one desert region.
3. M1 closes as the tool it is, with a playtest of the map as it stands.
4. M2 (descent) comes next on today's terrain. Mountains become milestone M2.5, after it. The descent gives the
   relief work its judge (3D, clay, air) and its real speed budget (flight). Cost: the descent is flown over
   soft hills.
5. New rule in `CLAUDE.md`: after a second design fails on one done-when line, question the line and the rules
   around it before a third design.

## Alternatives weighed

- **Park the line in M3 unchanged (58457b7c option A).** Carries the same rules to M3, where one range would hit
  the same wall.
- **Rework the drainage tree now (option B).** Probably part of the answer, but as a tenth design under the old
  bar, with no rung to land on and no 3D view to judge it in.
- **Bend the lattice (option C).** Hides straight lines; the cells stay four-sided and one size per level.
- **Mountains before M2.** Tackles the risk first, but keeps judging in the harshest view and against guessed
  budgets, and Jeremy has had nothing new to open since 2026-12-14.

## What this does not decide

The M2.5 design. Freed by the tolerance, the candidates are divides that wander (children draining across their
parent's lines), a once-per-seed pass finer than 78 km that agrees with itself everywhere (0026's last section),
and ground built from carried channel beds (0027's working half). That choice gets its own record when M2.5
starts, with the alternatives on one page first.

## Tests

No test changes now. The exact-average and exact-course tests stay while the design is what it is. If the M2.5
design replaces exact averages with the tolerance, the tests change with it in that decision record. That is a
changed requirement, not a test weakened to pass.

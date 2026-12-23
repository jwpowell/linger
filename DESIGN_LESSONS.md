# Design lessons from Linger

Written 2026-12-23 for a team starting again from nothing with roughly the same requirements. No code carries
over, so nothing here depends on how this codebase is laid out. Each lesson says what happened and what to do
instead. Where the advice was proved here, it says so. Where it is my judgment from what failed, it is marked
**not tried here**.

Timings are from a 16-core desktop.

## What was being built

A procedurally generated planet of Earth's size (radius 6,371 km) from a seed. The player flies from orbit down
to the ground and walks. One promise sits above everything else: **the ground you land on is the ground you saw
from orbit.** Nothing pops in and nothing is swapped for something else as you get closer.

The land has to look like the work of natural forces: valleys that join and reach the sea, ranges with crests and
fronts. One kind of region, desert basin and range, has to hold up at eye height. The look is plain clay with sun,
sky and shadows. Terrain is a heightfield. The same seed gives the same planet.

## The decisions, in short

1. Solve the whole planet's drainage once and keep it on disk. Do not build terrain lazily from local rules.
2. Make the finest data first and average it up. Never push a coarse level's values back onto a fine one.
3. Write the promise, determinism and speed as tolerances on what a player can see, not as mechanisms.
4. Go finer with a nest of solved windows, each started from the one above. Decide on day one whether it follows
   the player.
5. Use an erosion model that lays sediment down as well as cutting rock.
6. Give the tectonic input as much design as the erosion, including rock of varying hardness.
7. Treat the grid as the enemy. Every algorithm has to be free of lattice directions and block edges.
8. One terrain, one way to read it, and one pipeline that runs the same code at every size.
9. A visible boundary must come from two surfaces meeting, never from a threshold on a smooth field.
10. Build the smallest renderer and engine that show shape, and build the orbit-to-ground spine before anything
    at eye level.

## 1. Drainage is not local, so solve it globally and bake it

A valley is where it is because of all the land upstream of it. A scheme that builds a piece of ground from its
neighbourhood alone cannot make valleys that join. This project proved that nine ways before accepting it.

The first architecture made the planet a pure function of seed and cell address. A 78 km base grid was refined
level by level (smooth subdivision of the parent plus noise), so any tile could be built from a small ring of
parent cells in under 100 ms and a new planet appeared in 5 seconds. Under it, 10 to 20% of mountain land sat in
closed hollows (real ranges: 0.5 to 1.7%), slopes were a tenth of real ones, and no zoom level showed a valley
network. The hollows were dug by noise at cells 5 to 40 km across, and no valley cut at a finer level can drain
a basin that size.

What fixed it was one stream-power erosion solve over the whole planet: uplift against river cutting, solved
implicitly in the order of Braun and Willett (2013). Route every cell to a lower neighbour, order the cells from
outlets upstream, sum discharge downstream, then update heights from the outlets up. Run coarse to fine, each
level starting from the one above. At 1.2 km cells that is 400 million cells, one to two minutes, about 10 GB of
memory while solving and 8 GB on disk. A new seed costs the player one wait.

Two numbers worth keeping:

- A view needs about 40 solved cells across before it reads as a valley network. A planet-wide solve at 1 km
  therefore carries views from orbit down to about 50 km across. Anything closer needs a finer solve (lesson 4).
- Real processes are needed only where land depends on far-away land. Below the finest solve, cheap local rules
  that follow the solved slopes are enough, as long as what they add is too small to see at the level above.

## 2. Average up; never correct down

The original rule was "every 2 by 2 block of children averages exactly to its parent", enforced after each level
added its detail. A valley floor lies far below the mean of the cell it runs through. Any step that restores the
mean lifts the floor, and a lifted floor is a dam. Shifting whole blocks, smooth corrections, weighted
corrections and projected iterations all ended as dams or as a step on every block edge.

The arrangement that works: the solve owns the finest data, and every coarser level shown to the player is an
average of it. Coarse levels then cannot contradict fine ones.

A finer solve started from a coarser one drifts, because finer cells resolve more relief and the land stands
higher. Take the drift out as a smooth field per coarse cell. Where finer solved ground exists, make the coarser
levels display its means. Without that the descent's one-pixel check read 1.55 px; with it, 0.48 px.

## 3. Requirements are tolerances on what is seen

Three requirements were first written as mechanisms. Each became a test, and each test then blocked the terrain.

- **The promise.** Write it as: drawn at the size the coarser level is shown, the finer level differs by less
  than a pixel, and a river stays in its valley flowing the same way. Do not write "exact averages".
- **Determinism.** Write it as: the same seed and build give the same planet, wall-clock time and thread timing
  never decide content, and tiles built in any order agree to a millimetre. Bit-for-bit and cross-architecture
  agreement forced a maths-library ban and single-threaded solver stages, and bought nothing a player can see.
- **Speed.** Only the frame has a hard budget. The tile and regeneration budgets were written before any cost
  was known, and they killed the one design whose drainage agreed with itself (28 s against a 1 s line).

## 4. Go finer with a nest, and decide early whether it moves

What fails:

- **Windows solved apart and blended.** Each window's drainage depends on where its boundary is, so neighbours
  put valleys in different places. Averaging a valley with a ridge gives a dammed valley, taking the minimum
  leaves cliffs, and tapering leaves creases.
- **One fine window in coarse land.** From altitude it shows as a patch of sharper ground.

What worked: concentric windows about one centre, all with the same cell count (4096 a side), each half as wide
as the one above. Each solve starts from the one above, its outer ring is held at that ground, and it fades in
over a tenth of its width along an outline that wanders. Across any window edge the land differs by one octave
of detail, and no window shows. Seven levels from 715 m to 11 m cells take about a minute and 2.2 GB.

Stream power alone at fine cells is a field of spikes, because slope grows without limit as the catchment
shrinks. Three additions were needed:

- Below a least catchment a cell is hillside, standing on the channels around it at a slope no steeper than rock
  holds (an eikonal pass). State that catchment as a physical area, not a number of cells.
- Channel slope has a cap that eases as the channel gathers ground, so a large gully lies below a small one and
  they stay joined.
- Each level roughens its hillsides before routing water. Otherwise the flat walls left by the level above
  drain in parallel lines and the slopes look combed.

The open decision: this nest was fixed at one site. Everywhere else the planet below 1.2 km is noise and local
gullies, and it looks soft. If "detailed anywhere on the surface" is a real requirement, the nest has to follow
the player and be solved ahead of travel, and that shapes the whole data flow. Capping flight speed at one
altitude per second gives the solver its time. If it is not a real requirement, say so and offer landing sites.
Make planet radius a parameter either way; a smaller planet is the cheap way out.

## 5. Use an erosion model that deposits

Stream power as used here only cuts. At steady state it gives ridge and valley everywhere, with no plains,
valley fill, fans or buried mountain fronts. The region chosen for eye level, desert basin and range, is mostly
deposited ground.

So everything depositional was laid on the solved ground by rule: basin floors from a mask, a cone at each canyon
mouth, washes cut where enough water runs, fill against the foot of the range. Each took three to five rules.
Their by-products were fans that stood as domes up to 480 m high, moats along the foot of a range, rows of discs,
cliffs along divides, and one smooth line where every spur stopped. The range front was the worst fault in every
review and was never fixed.

**Not tried here:** start with a sediment-conserving erosion and deposition law in the same implicit framework
(Yuan et al. 2019 is the usual reference). Tectonics then supplies only each basin's base level, and fans,
floors and the ragged front come out of the solve. Keep overlays for detail smaller than a solved cell.

Closed basins did work and are worth copying. Stream power drains every hollow, so pick the deep, dry hollows of
the tectonic surface at coarse resolution and treat each as a base level, like the sea at its own height. Decide
them in the planet-wide solve, where orbit can see them.

## 6. The tectonic input decides what ranges look like

Erosion only sharpens the uplift it is given. An evenly rising strip gets a straight central crest with canyons
of one size down both sides. Ranges read as cords, ribbons and corduroy until the uplift had structure: tilted
blocks, a crest near the front, knots and saddles along it. Three things follow.

- **Shape outlines by warping, not by adding noise.** Added noise leaves knobs and splinters on the basin floors.
  A warp cannot make an island.
- **Put structure at every scale into the inputs.** Plates, uplift and climate lived on 78 km cells and were
  spread by splines, so coasts and plate boundaries are smooth arcs hundreds of km long, and high land away from
  the fault blocks is a carpet of equal bumps.
- **Anything visible from orbit must be in the planet-wide inputs.** A regional solve can only sharpen. The
  tectonic model needs a province type for every kind of region the game means to stand in.

**Not tried here:** uniform rock gives no ledges, benches, plateaus or cliffs, and at eye height a rock face is
an even, soft dimple. Carry a rock-hardness field with layers and joints from the start. In the erosion law it
is only a coefficient that varies, and it gives knickpoints and benches without new machinery.

## 7. The grid is the enemy

Grid artefacts were the most frequent fault in the project. Assume any operation whose result depends on lattice
direction or block edges will be seen from the air.

| What showed | Cause | What fixed it |
| --- | --- | --- |
| Straight ridges on cell lines at every scale | Drainage tree nested in a quadtree: children drain inside their parent, so divides sit on cell lines | Nothing. Do not nest drainage in squares |
| A square grid of trunk rivers | Routing to four neighbours | Eight neighbours |
| Valleys favouring axes and diagonals | Steepest-descent routing (30% of headings near an axis; unbiased is 25%) | Pick the receiver among lower neighbours with odds by slope, from a hash fixed across iterations |
| Parallel drainage along the lattice | Smooth starting surface | Hashed roughness on the start |
| A faint grid one level below any added detail | Quadratic (Chaikin) subdivision aliases 5 to 10% into block-edge steps | Quartic B-spline subdivision, about 1% |
| A dead-straight ridge 1,500 km long | Plate boundaries that were nearly great-circle arcs, and value noise on an axis-aligned lattice | Warp plate boundaries at every scale; gradient noise with the lattice turned per octave |
| Kinks along parent cell lines | Anything interpolated bilinearly between parent centres | Quadratic or higher weights over 3 by 3 parents |
| Ruler-straight lines on basin floors | Parallel sweeps in bands, stopped before they converged | Sweep until nothing moves |
| Flat panels facing eight ways | Distances measured by a flood along lattice directions | Finish with a true eikonal sweep |

The cube-sphere added costs of its own. Cells at cube corners are 0.47 the size of cells at face centres, so
land stood about 10% higher toward face edges. Face-edge cases ran through every algorithm, and a solved window
could not cross a face edge.

**Not tried here:** run the planet-wide solve on an irregular mesh of the sphere. The solver needs only a graph,
an irregular mesh has no directions to favour, and several rows of the table go away. Resample to regular tiles
for drawing.

## 8. One terrain, one pipeline, the same code at every size

Four separations cost time here:

- **The walking game began with its own local terrain.** It later had to be moved onto the planet's tiles, and
  its dry wash is still not the planet's wash.
- **Tests and tools used a small in-memory planet built by a different path**, with 10 km cells, no fine region
  and no fault blocks. The pinned hashes guard a planet no player sees.
- **The lazy refinement of the first architecture stayed on** as the layer solved data is read through. Solved
  ground and the old noise rules have to be faded against each other wherever they meet.
- **The on-disk cache was keyed by the text of the whole generator.** Any edit cost a three-minute rebuild.

What to build instead:

- One query, "ground at this point at this level", used by the orbit view, the map, the ground under the feet
  and the placement of stones and plants.
- A pipeline of stages (tectonics, planet solve, nest, detail), each with stated inputs and each cached by a
  hash of its own parameters and what feeds it.
- Every stage runnable alone on a small window, with a picture out in under half a minute. The most useful tool
  in this project was exactly that for the solve (25 s).
- Parameters in physical units, so the same land comes out at any resolution. An erodibility that scaled with
  cell size was a bug that had to be hunted.
- **Not tried here:** tests that run the real pipeline on a planet of small radius, not a second code path.

Tests that earned their keep were invariants: every land cell has a lower neighbour to drain to; a river never
runs uphill at any level; coarse equals the mean of fine within a pixel; the planet is the same on 1 thread and
on 32; tiles agree across face edges; no frame holds a NaN. Statistics against real elevation data were poor
judges. One build beat real ground on closed hollows while its picture was flat trays ringed by straight walls.
A real elevation model shaded by the same code, beside ours at the same scale, found faults faster.

## 9. Boundaries come from surfaces meeting

Every boundary defined as a threshold on a smooth field read as a cut-out: the foot of a range (a contour of the
block field), the edge of a basin floor, the edge of a tectonic province, the coast. Detail hung on such a line
inherits its smoothness, which is why five rules for the range foot left the same fault.

A real mountain front is ragged because two surfaces with their own relief meet there, rock and the sediment
heaped against it. Build boundaries that way. The same holds for blending: a weighted blend of two surfaces is
safe only when one is a refinement of the other. If they disagree about where a feature is, no weight works.

## 10. Keep the renderer and engine small, and build the spine first

The first days went to an eye-level slice with terrain of its own: a hardware ray-traced renderer with bounce
light and temporal accumulation, a model of the human eye, ray-traced sound, digging, running water that moves
sediment, rigid-body stones and a weather front. The planet came after. Most of that was shelved, and none of it
tested the promise.

The renderer kept costing: history smearing while walking, GPU hangs from reused tile slots, 2 GB of ray-tracing
structures for terrain tiles before meshes followed distance, bounce rays cut to hold 60 fps at 4K, and a
walking view still at 30 to 53 fps.

**Not tried here:** for a clay look, a rasteriser with sun shadows, sky light and aerial perspective would do.
What judging terrain does need is light: a low raking sun and little haze. Morning light from behind hid the
land, and above 100 km haze left it nearly blank.

Build order: orbit to ground on one dataset first, then one region to eye height, then whatever lives at eye
height.

## What worked and should be done again

- Player position held planet-centred in 64-bit floats, each frame drawn in a local frame at the player.
- Tiles in a quadtree, split by the on-screen size of their cells (3 px). The parent is drawn until all four
  children are in, then the two cross-fade.
- Tiles requested for where the player will be in half a second, with mesh density set by distance.
- A game that runs headless and takes a camera position on the command line, so a picture of any place is one
  command.
- Places named by what they are ("the basin floor under the highest dry range front"), not by coordinates. Any
  change to the generator moves everything.

## Unsolved when this stopped

The new team inherits these as open problems, not as tuning left over.

- The range front: where rock ends and basin floor begins (lessons 5 and 9).
- Hillsides: gullies of one width and spacing from crest to foot, chevrons where they meet a straight valley,
  and valleys in rock that are sharp Vs.
- Rock at eye height (lesson 6).
- Land away from the one solved region: soft below 1.2 km, lowland either a fine crinkle or an empty plain, and
  no trunk valleys or main divides in the highlands.
- Coasts that are smooth arcs.

# Plan: the generator's first proof (10 km to 1 m)

Draft, 2026-12-13. Follows the generation design (https://claude.ai/artifact/4jX3NLcbtWrXpHkSUsuTot), which is being
revised; this plan changes with it. Work starts when the source docs are final. Decisions that survive go into
`docs/decisions/` when they shape code.

## Order of work

1. **Region file and form view** (so everything after can be looked at).
   - `regions/mojave-block.ron`: uplift map (a tilted fault block as a few analytic pieces: fault trace, rate on
     the scarp side, back-tilt), rock column (3 to 4 layers: thickness, erodibility K, dip and strike, joint spacing,
     over a basement), climate (mean annual rain, storm distribution, wind), base level, duration. Parsed into fixed
     values; the file's hash joins the generator version in every pin.
   - Form view behind `dev`: clay albedo tinted per dominant material, sun direct light with ray-traced shadows plus
     the physical sky's irradiance (exempt from the darkness audit, so shadows still show form), no texture, glints,
     haze or eye adaptation (fixed exposure from the sun). Key V toggles realistic and form; a second key cycles
     field tints (water frequency, surface age, grain size, loose depth, bedrock layer). The realistic path is
     untouched.
   - A far view: the region drawn as one coarse mesh out to 30 km so the eye can follow the near ground outward.
     The current far field is replaced for this region.

2. **Reference before tuning.** Download a public USGS 3DEP 1 m DEM tile of a Mojave range front with fans
   (candidates: Providence or Granite Mountains, or a Death Valley range front) into `captures/lidar/` (gitignored).
   A small `lingerctl`-free tool in `crates/planet/examples/` measures slope distribution, slope against contributing
   area along channels (concavity and steepness index), drainage density and channel spacing. Write the target ranges
   into `docs/references/terrain.md` before band B is tuned.

3. **Band B, region scale (10 km to about 30 m).** One solve over the whole region, cached on disk by
   (seed, generator version, region-file hash) and reproducible bit for bit.
   - Grid of about 1024² at 30 m. Flow routing D8 with ties broken by cell index; depressions filled by priority
     flood (Barnes et al. 2014) with an index tie-break, so the only closed low is the basin.
   - Stream power by the implicit O(n) method of Braun and Willett (2013), with n = 1 and m = 0.5: the update is
     linear and the only transcendental is `sqrt`, which IEEE rounds exactly, so no libm and P4 holds. Erodibility
     K comes from the rock layer the surface cuts at each cell, so resistant beds form benches and cliffs by
     themselves. Fixed number of steps over the duration.
   - Hillslope: linear diffusion between channels in fixed steps, plus a threshold slope (landsliding to a critical
     angle per rock layer, as in Tzathas et al. 2024) so range fronts can reach 50 to 70%.
   - Fans and the playa: where a channel leaves the block, deposition by a transport-capacity rule along the
     receiver tree (sediment flux carried downstream, deposited where capacity drops), building fans and filling the
     basin to a flat lake floor.
   - Out of the solve come the fields at 30 m: elevation, flow direction, area, discharge per storm class, sediment
     flux, the bedrock layer at the surface, loose-ground depth (from deposition minus erosion), and a provenance tag.
   - The spine: channels where area passes the channel-head threshold, extracted as a tree of polylines whose
     vertices are fixed-point (integer micrometres) and whose crossings of every cell edge are stored, with bed
     height and discharge there. A child reads crossings from the parent, never recomputes them.

4. **Band C, hillslope scale (about 30 m to 1 m).** Per cell of a fixed 96 m block grid, from the parent fields and a
   one-block ring, with the spine as a hard constraint and the parent's predicted relief (valley depth, channel
   spacing, drainage density) to realise within tolerance.
   - Refine: upsample elevation with the spine's beds pinned, add the tributaries and rills the area threshold allows
     at this resolution (Schott et al. 2024 style amplification by erosion at each scale), then a short fixed
     stream-power and diffusion solve at 3 m and again at 1 m.
   - Talus and cliffs: where the slope passes the layer's critical angle the face stands as rock and the excess goes
     to an apron at repose below it.
   - Channel reaches: the hydraulics of `wash.rs` (flood peak from area, width and depth, the Shields limit on grain
     size, bank strata) run per spine segment, not per site, giving bed, bars and banks.
   - Fields at 1 m: elevation, grain-size distribution (as a few fraction weights, not a type), loose depth,
     bedrock layer, surface age, water frequency, sediment flux, provenance.
   - Surface age without simulating history: the active belt (cells the 10-year flood reaches) is young; inset
     surfaces age with their height above the active bed and their distance from it (older fan surfaces stand higher
     and are abandoned first), with lobe switching chosen by a hash per fan, so age follows from the form.

5. **Hand-off into the existing near field.** The near-field tiles and the layered ground read the 1 m fields in
   place of `wash` and the four surface types. Materials in the clay view come from the grain fractions. Water, dig
   and stones consume the new ground as-is; where they conflict, they change, not the generator.

6. **Checks before the playtest** (each a test or a measured number in STATUS):
   - No site code: grep-level check for coordinates and landform names in `crates/planet/src/gen/`; a second region
     file (different rock column and uplift) yields a different coherent region with no code change.
   - Drainage connected: every channel reaches the basin; one closed low.
   - Shape: slope histogram, slope-area exponent and channel spacing inside the lidar ranges; range-front slopes 50
     to 70%.
   - Seams: neighbouring blocks agree bit for bit on shared edges; region and tile hashes pinned.
   - Sufficient state: one generic scatter rule reading only fields puts stones at five unscripted sites, coarser at
     a fan head than its toe, on bars than banks, none on the playa.
   - Provenance: `place.why` returns the chain of causes at any point.
   - Cost: region solve time (target under a minute, cached after), band C block and near tile against the 250 ms
     tile budget.

7. **Playtest** "The land makes sense": Jeremy walks the region in form view; five suggested, unscripted stops
   (crest, canyon, fan head, mid-fan wash, playa edge) and his own.

## Answers to the design's technical questions

- Band B solver: implicit stream power on a grid (Braun and Willett), not solved along a graph with slopes filled
  between. The grid gives the drainage tree, the K-by-layer interaction and the fixed-order solve together; the graph
  is extracted from it as the spine.
- Surface age: derived from form and the active channel belt, as in step 4, not simulated.
- Spine storage: fixed-point polylines with stored edge crossings (position, bed height, discharge), keyed by the
  parent cell; children only read them.

## What stays parked

Rain look, scrub detail, pavement polish, water dynamics, nights. The real-time rain settle runaway (STATUS) is left
open because the ground it runs on will be regenerated.

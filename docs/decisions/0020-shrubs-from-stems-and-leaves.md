# 0020: Shrubs are stems and leaves as real triangles, shared per variant

Date: 2026-12-13. Status: accepted.

## Context

Shrubs were a placeholder: fourteen boxes with a box at each tip. After PG2 Jeremy asked for
believable scrub. He also said flora matters later: "we're going to need to render many leaves all
moving in the wind, and having them cast shadows on each other and the ground". The near field is
ray traced: every surface is triangles in a BLAS, and a hit is opaque.

## Decision

- **Real geometry.** `gfx::plants` builds creosote and white bursage from tapered five-sided stem
  tubes and cupped diamond leaves (two triangles each).
  - **Creosote** is 12 to 22 stems from one crown. Each forks up to three times. Its leaflet pairs
    crowd the last forks, and older wood is bare. About one stem in seven is dead.
  - **Bursage** is a low mound of short arching stems that fork twice. It is leafy on the outer
    shell, and a third of its wood is dead and bleached.
  - The forms were read off f10 to f13 in docs/references/desert-floor.md.
- **Leaves are opaque triangles, not alpha-cut cards.** With ray queries a card needs a
  candidate-hit loop with a texture read on every leaf a ray passes. Opaque leaf triangles keep
  every ray on the fast opaque path. Shadows between leaves and dappling on the ground come
  directly from the ray tracer. A variant is 9 000 to 29 000 triangles: 4 000 to 12 000 leaves.
- **Shared per variant.** There are eight variants (five creosote, three bursage), each built once
  into its own BLAS. Instances choose a variant by a hash of the placement, so the base-world pin
  changes. Albedo is per vertex, packed as the tiles pack it, so bark, leaf and dead wood share a
  mesh.
- **Wind, for now:** the whole-shrub lean from wind.rs, as before.

## The path to leaves moving in the wind

Per-branch motion will deform vertices in a compute pass and refit, not rebuild, the BLAS
(`ALLOW_UPDATE`). This will cover only the shrubs within a few metres, each as its own instance of
the mesh. Shrubs further out keep the shared variant and the whole-shrub lean. A vertex will carry
its branch's index and a weight, so the deformation is a short hierarchy walk. This keeps the
renderer at one opaque ray type, and refits are cheap next to builds.

## Not yet

- Leaf transmission: thin leaves glow when lit from behind. Shading is still Lambert on both faces.
- Species placement by habitat. The hash spreads species evenly, where bursage should favour the
  wash edges and creosote the fan.
- Litter and dead twigs on the ground under the canopy.

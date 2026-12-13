# 0013: Desert aerosol and a hue-preserving display toe

Date: 2026-12-13

## Context

The C1 blind judge (round 3) named "saturated navy shadows" as a top giveaway. Probing a shadowed
pixel at 16:30 gave radiance with B/R about 3.8. The darkest tenth of the frame showed sRGB
[15, 32, 65]. The pavement photo o41 shows [34, 35, 38]. Two causes were found.

1. The sky used Hillaire's default Mie coefficient. That is an aerosol optical depth of about 0.005,
   cleaner than any desert. Skylight was too dim (5.8 klx against 43 klx of sun) and too blue.
2. The Narkowicz ACES curve is applied per channel. Its convex toe stretches channel ratios in dark
   values, so a moderately blue shadow came out navy.

## Decision

- Mie scattering is 0.060/km and extinction 0.0667/km, over a 1.2 km scale height. That is an AOD of
  about 0.08 at 500 nm with dust single-scattering albedo 0.9, inside the 0.03 to 0.12 monthly range
  measured at the AERONET Tombstone AZ site. Skylight is now 8.2 klx, and the shadow B/R is 2.9.
- In the display curve, values below a luminance of 0.2 are tone mapped on luminance and keep their
  hue. The blend reaches the per-channel curve by luminance 1.0, so highlights still desaturate as
  before. The darkest tenth now shows [38, 48, 65].

## Alternatives

- Adding warmth to the white point or the shadows was rejected, because the light would stop being physical (I5).
- A fully luminance-based tone curve was rejected, because highlights would stop rolling off to white
  the way film and eyes do.

## Result

On the verify views, dusk shimmer p95 is 0.0145 and ΔE mean 0.46, both passing. C1 is still 9/9 for
the judge. Its remaining cues are now about structure, not colour: stones all the same size and
rounded, no continuous sand matrix, plants, and hills.

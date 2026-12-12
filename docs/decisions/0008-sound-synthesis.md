# 0008 Sound: synthesized from physical drivers, propagated by ray tracing

Date: 2026-12-12. Milestone A1. Spec: S11, S2, I8, B14; requirement C23.

## Question

A1 asks: should sound be synthesized, sampled or both?

## Decision

Synthesize every source from the quantity that physically drives it. Calibrate the sources in
pascals against published levels. Compute propagation by tracing rays on the same geometry and
materials the renderer and simulation use. Samples stay out for now. They come back only as
measured references to tune against (see "What would change this").

| Source | Driver from the simulation | Model |
| --- | --- | --- |
| Footsteps | Distance walked, walking speed, the S2 material under the foot, drift underfoot | Ground reaction force rate drives Poisson grain contacts through material resonances, plus a heel thud whose pitch and length follow the ground's stiffness (after Cook's PhISEM and Farnell's footstep models) |
| Wind at the ear | G4 wind at head height, gusts included, and the wind's direction relative to the head | Low-passed turbulence noise. Level rises 32 dB per decade of speed, cutoff rises with speed, and the windward ear is louder |
| Plants | G4 crown wind for the 8 nearest shrubs | Broadband leaf rustle (60 dB per decade of crown speed) and Aeolian tones at f = 0.2 U / d from 3 mm twigs. Each shrub is placed by head shadow and interaural delay, with ISO 9613-1 air absorption over its distance |
| Blowing sand | G4 saltation flux at the listener | High-passed hiss with grain-impact crackle. Level follows the flux |
| Water | A source's bubble rate (workbench only until PG2 water exists) | Minnaert bubbles: f = 3.26 / r, damping and rising pitch after van den Doel (2005) |

Propagation (`audio/acoustics.rs`):

- A worker thread traces 384 rays from the feet. Whenever the listener moves a metre, it re-traces them across the height field, the rocks and their per-band absorption.
- Diffuse rain to a receiver sphere at the head gives an energy response in two bands (500 Hz and 4 kHz), with ISO 9613-1 air absorption.
- The mixer takes up to 12 early reflections from that response, placed by direction. It also takes a late decay: an 8-line feedback delay network with RT60 per band, from a Schroeder fit, and a level matched to the traced late energy.

The mixer carries everything in pascals. One calibration, `audio.full_scale_pa`, maps pascals to output samples. It plays the role S10 plays for light (I6).

## Why not samples

- **Every source here is driven by a continuous simulation quantity.** Samples give a fixed take at one level. Matching them to a varying flux, a gusting crown wind or a walking speed needs crossfades and pitch shifting, which are a synthesis model anyway, only with worse control.
- **Repetition.** A player who lingers hears the same footstep within a minute. Synthesis gives each step its own grain stream.
- **Materials.** S2 gives every material one property set (I8, the "one world" rule). The footstep model reads grain size, stiffness and absorption from that set, so a new material sounds right without new recordings.
- **Propagation has to come from geometry anyway (S11).** A dry synthesized source is exactly what the propagation needs. A recorded sample already carries the reverberation of the place it was recorded in.

The cost is realism in the fine texture. A good field recording of gravel still beats this model, and the footstep tuning session (T5) is where that gets judged. The material table in `audio/materials.rs` is the starting set for that session.

## What was measured

From `audio.ir`, `audio.clip` and the verify audio suite:

- **Open flat sand.** The ground reflection arrives 3.75 ms after the direct sound, about 9 dB under it, and there is no late field (−62 dB).
- **Slot canyon** (1.5 m wide, 25 m tall sandstone walls, sand floor). RT60 is 1.1 s at 500 Hz and 0.55 s at 4 kHz. The late field is −6 dB re the direct sound at 1 m, and C50 is 6.6 dB.
- **Seed-1 wash** (0.7 m deep): open. Late field about −53 dB, a few reflections from the banks and boulders.
- **Footsteps at the ear,** 1 s clips at 1.6 m:
  - Gravel: 51 dB, centroid 4.2 kHz.
  - Drift: 52 dB, 5.3 kHz.
  - Basalt: 47 dB, energy around 250 Hz.
  - Sand: 37 dB.
  - Silt: 33 dB.
- **ISO 9613-1 air absorption** matches the standard's table (20 °C, 70 % RH: 22.9 dB/km at 4 kHz, 2.8 dB/km at 500 Hz).
- **Cost.** Sim CPU p99 rose from 0.31 to 0.33 ms. The trace takes 1 to 3 ms on its own thread. The mixer runs on the device thread.
- **Latency (B14).** A parameter change reaches the mixer on the next tick and is smoothed over 20 ms, which puts it well under 100 ms. This is an estimate from the design, not a measurement.

## What would change this

- **Jeremy prefers recordings in the footstep tuning session.** Then go hybrid: use measured grain-impact sample banks driven by the same contact process. The process stays synthesized; only the grains are recorded.
- **Distant sources need diffraction around banks and boulders.** Rays don't model diffraction. Add an edge-diffraction term (UTD) or a coarse wave solver for low frequencies.
- **Larger enclosed spaces (caves at PG3).** These may need more rays or a longer histogram than the 3 s used now.

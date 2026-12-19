# Local models as development tools: test results (2026-12-19)

A side investigation while Jeremy was away. Kept for later review. **Not adopted**: nothing here changes
`docs/Linger.md`, `CLAUDE.md`, `STATUS.md` or any method in use.

Question: can local models on this machine judge frames and clips, to cut Claude's token use and the playtest
burden? Where else could local models help? Scope set by Jeremy: development tools only. They never ship in the
game and never need to run beside it (capture frames first, then judge).

## Machine and server

- RX 9070 (16 GB VRAM), 60 GB RAM, 32 threads.
- Lemonade server, system service `lemond`, OpenAI-compatible API at `http://127.0.0.1:13305/api/v1/`.
  Only the llama.cpp Vulkan backend is installed. llama.cpp's `--fit` is on by default, so
  `lemonade load MODEL --ctx-size 16384 --llamacpp vulkan` fits models larger than VRAM by itself.
- Requests used temperature 0 and `chat_template_kwargs: {"enable_thinking": false}`. Thinking mode was 3 to 4
  times slower and no better on the one test it was tried on.

## Tests

All sets are small, so ranks are a guide, not a measurement.

1. **Easy map set** (30 frames, seed 7, shown at 1200 px): 10 clean frames; 4 real faults (three axis-aligned "+"
   lowland crosses, straight latitude edges in the biome layer); 16 synthetic tile faults (black hole, coarse
   tile, flipped seam, grid lines, tint). Asked for `{defect, kinds, where}`.
2. **Hard map set** (34 frames): the same 10 clean and 4 real faults; 20 subtle synthetic faults (5% tint, mild
   blur, 24 px seam offset, faint 1 px grid).
3. **Straight lines**: one narrow question ("does anything run along a perfectly straight horizontal or vertical
   line?") on the 4 real faults and the 10 clean frames.
4. **C1 pairs**: the 57 game-vs-photo ground pairs from `captures/c1` with their answer keys.
5. **Photo ladder** (36 pairs): a real photo next to the same photo altered: repeated texture tiles, blur (lost
   fine detail), lower contrast (flat shading), each at three strengths. Measures how small a difference a
   judge still sees.
6. **Clips** (6 strips of 4 zoom frames): 3 clean, 3 where one middle frame has a black or coarse tile popping
   in. Asked whether any frame pops. llama.cpp takes stills only; clips are sent as one strip image.

## Results: vision-language models

| Model (GGUF, Q4) | Easy set: found / false alarms | Hard set: found / false alarms | Straight lines: found / false alarms | Ladder | Clips | C1 pairs | s per frame |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Gemma-4-12B | n/a | **19/24** / 1/10 | **3/4** / 0/10 | 26/36 | 6/6 | 57/57 | **0.9** |
| Qwen3.6-27B (dense) | n/a | 11/24 / 1/10 | 2 of 3 crosses, bands unread / not measured | **36/36** | 5/6 | 57/57 | 4 to 7 |
| Qwen3-VL-8B | 16/20 / 0/10 | 8/24 / 0/10 | 0/4 / not measured | 31/36 | 6/6 | 54/57 | 0.7 |
| Qwen4-35B-A3B | 17/20 / 0/10 | 13/24 / 0/10 | 1+ of 4 (output cut) / not measured | 29/36 | 5/6 | 57/57 | 4.2 |
| Qwen3.6-35B-A3B | 15/20 / 0/10 | 9/24 / 0/10 | 1/4 / 0/10 | 33/36 | 6/6 | 57/57 | 4.2 |
| Qwen3.8-27B | n/a | 12/24 / 0/10 | 2/4 / not measured | 32/36 | 6/6 | 57/57 | 4.3 |
| Gemma-4-26B-A4B | n/a | 10/24 / 0/10 | 1/4 / not measured | 31/36 | 6/6 | 57/57 | 1.8 |
| Gemma-4-31B | n/a | 10/24 / 0/10 | 1/4 / 0/10 | 30/36 | 6/6 | 57/57 | 6.2 |
| Ornith-1.5-35B-A3B | n/a | 9/24 / 0/10 | 1/4 / 0/10 | 31/36 | 6/6 | 57/57 | 2.8 |
| MiniCPM-V-4.5 | n/a | 9/24 / 0/10 | 1/4 / 0/10 | 30/36 | n/a (bad JSON) | 57/57 | 1.0 |
| Inkling-2-Mini | n/a | 0/24 / 0/10 | 0/4 / 0/10 | 17/36 | 4/6 | 21/57 | 11.6 |
| Gemma-4-E2B | 4/20 / 0/10 | n/a | n/a | n/a | n/a | 31/57 | 0.4 |

Not finished: Muse-Glimmer-30B (stopped while loading). "Not measured": the false-alarm half of the
straight-line check was added after those runs and stopped before it reran them.

Findings:

- **Gemma-4-12B** was best at map faults and the only model that reliably saw the "+" crosses, at under a
  second a frame. It fits wholly in VRAM. It is weak on flattened shading in the ladder (0/4 at the strongest).
- **Qwen3.6-27B** was the only model to get every ladder pair right, so it sees subtle ground differences best.
  It is slow because the dense model spills out of VRAM.
- Every model got the C1 pairs right except the two weakest. The C1 set no longer separates judges; the ladder
  does.
- Bigger was not better: the 26 to 35B models did no better than Gemma-4-12B on map faults.
- Common blind spot: large, soft geometric faults (the crosses). Models read the ragged coastline detail and miss
  the overall shape. One description of land_1 at 512 px said "cross or plus shape"; at 1600 px it did not.
- A quick pixel measure (row and column averages) did not separate the crosses from clean frames either; a
  real "no grid" measure would need design work on the elevation data.

## Results: image embeddings (CPU)

Embedding models give a deterministic number instead of a verdict. Test: C1 game and photo crops; a logistic
classifier trained on the other rounds and tested on each held-out round; mean cosine distance from each round's
game crops to the nearest real photo; the same for distinct photos as a baseline.

| Model | Held-out accuracy | Distance by C1 round r1 to r7 | Photo baseline |
| --- | --- | --- | --- |
| DINOv2-small | 1.00 | 0.62, 0.40, 0.31, 0.34, 0.32, 0.27, 0.22 | 0.09 |
| DINOv2-base | 1.00 | 0.72, 0.49, 0.38, 0.43, 0.40, 0.38, 0.31 | n/a |
| DINOv2-large | 0.99 | 0.76, 0.53, 0.49, 0.50, 0.52, 0.48, 0.40 | 0.14 |
| SigLIP-base | 0.99 | 0.27, 0.19, 0.17, 0.16, 0.18, 0.17, 0.12 | 0.05 |
| SigLIP2-base | 0.99 | 0.23, 0.15, 0.14, 0.14, 0.15, 0.14, 0.12 | 0.04 |

- The distance tracks the C1 rounds. Rounds 4 and 5 were no closer to the photos than round 3, a signal the
  blind judge (which picked the photo every round) never gave.
- DINOv2-small is the cheapest and clearest. Bigger models added nothing.
- DINOv2 barely registers blur or contrast changes (ladder distances 0.001 to 0.02). SigLIP is somewhat more
  sensitive to them.

## Running beside the game

Not needed (development tools only), but measured once. Walking game, headless 2560x1440, 6 s windows: no model
56 fps (first window, still warming up), GPU p99 19 ms; Qwen4-35B-A3B resident and idle, or busy judging, still 60 fps, no frame over
50 ms. VRAM was 17.08 of 17.1 GB and a busy model raised GPU clocks, which made the game's GPU times look better.
Any timing run should have no model loaded.

## Token and time savings (from the 32 past sessions' transcripts)

- Images read by Claude: 347. Each is about 1,100 tokens and stays in context until compaction; together about
  48M of 1,301M context tokens (3.7%). The 7 blind-judge subagents cost about 0.3 to 0.4M tokens each.
  Replacing all of it would save about 4% of tokens; realistically 2 to 3%, since flagged frames still need a look.
- Time per check barely changes: judge subagents took 6 to 18 s, the local model 5 to 10 s.
- Possible larger gains, not quantified: faults found before a playtest instead of in one; stopping polishing
  rounds that make no gain (the DINOv2 distance would have flagged C1 rounds 4 and 5); checking many more places
  than by eye.
- Where the tokens go: average context is about 180,000 tokens per step. Context size is the bigger lever, not
  vision.

## How it could be used (proposal only, not adopted)

- After each visual change: a fixed set of 30 to 60 captured views, screened by Gemma-4-12B, plus the DINOv2
  distance for ground crops. Claude looks only at flagged frames.
- Before a playtest tag: a sweep of 1,000+ random places across seeds and altitudes in the background; Claude
  reviews the 20 most suspect.
- End of a polish round: Qwen3.6-27B as a second opinion on near-ground realism.
- Never: in the generation path (P4, I1), as the acceptance judge on a done-when line (a weak judge failing to
  tell game from photo is not a pass), or in place of Jeremy's playtests.
- Faults Jeremy reports would become labelled frames, to re-score any judge after a change of prompt or model.

## Reproducing

Scripts are in `docs/research/local-models/`. They expect a work folder holding `frames/`, `clips/`, `eval/`,
`hard/` and `ladder/`, and read `captures/c1` (gitignored, local to this machine) for the C1 pairs and photos.

1. `docs/research/local-models/capture.sh WORK` from the repo root re-captures the seed-7 map frames and zoom clips.
2. In `WORK`: `mkdefects.py` (easy set), `mkhard.py` (hard set and photo ladder), `mkclips.py` (clip strips).
3. `bench.sh MODEL [llama.cpp args]` loads a model, runs `judge.py` (hard set), `ladder.py`, `lines.py`,
   `clip.py` and `pairs.py`, and unloads it. `judge.py MODEL fast eval` runs the easy set.
4. `emb.py MODEL_ID` (Hugging Face id) needs torch, transformers, scikit-learn, numpy and pillow; it was run in a
   scratch uv virtualenv with CPU torch.

Every model listed was downloaded into the lemonade cache, which then held 304 GB.

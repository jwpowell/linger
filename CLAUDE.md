# Linger

A procedurally generated, true-size planet to explore. The promise: the ground you land on is the ground you saw
from orbit, because every level of detail refines the one above and never visibly contradicts it. Claude owns the
repo and its technical decisions; Jeremy owns the product.

Source of truth: `docs/Linger.md` (promise, goals, non-goals, milestones M1 map, M2 descent, M2.5 ranges, M3 stand
there). Read it before a milestone. It replaced the earlier Claude Docs on 2026-12-13; those remain only as
background for the rule ids below: requirements https://claude.ai/artifact/2wcJNGpbso4AMwTprxDFTX, architecture
spec https://claude.ai/artifact/D5XpkSDsur1qkQYHbLsfzh. `STATUS.md` says where the work stands; `docs/decisions/`
records each technical choice and why.

The player never sees labels, tints or readouts explaining the land; generator data views are development tools.
Digging and stone lifting are shelved (no player shaping of the world beyond footprints).

## Commands

```sh
cargo build --profile fast -p linger   # quick iteration build (target/fast); --release for timings and merges
scripts/check.sh                       # gate: fmt, clippy -D warnings, unit tests; before every commit
scripts/playtest.sh [REV]              # Jeremy plays a frozen copy of REV (default: newest playtest-N tag)
linger                                 # in a window: the planet game, in orbit (M2); --map the map, --walk the site
linger --headless                      # an agent's walking game: ephemeral port, written to sessions/agent.addr
linger --fly --at 16,172 --headless    # an agent's planet game over a place, driven by `fly.*` (lingerctl help)
linger --map --headless                # an agent's map, driven by `map.*` (lingerctl help)
lingerctl help                         # drive the agent's game; --player reaches Jeremy's (127.0.0.1:47800)
lingerctl probe.run name=shimmer       # in-game measurement kernels (shaders/probes/*.comp)
lingerctl script.run path=scripts/luau/descent.luau wait=true   # M2: orbit to standing, with its numbers
scripts/verify.py                      # F2 suites: only as the gate for a merge to main
scripts/xdrive.py                      # real input to a windowed game on a nested Xwayland (see its header)
```

Crates: `link` (IF11 transport), `engine` (the `linger` binary; `gfx/` renderer and shader hot reload, `devlink.rs`
S14, `globe.rs` and `flight.rs` the planet in 3D), `planet` (deterministic generation), `ctl` (`lingerctl`). `shaders/` is GLSL compiled at runtime and hot
reloaded from the working folder. `sessions/` and `captures/` are gitignored.

## Rules the spec forces

Cite the id in a code comment where a rule shapes the code.

- Deterministic: frame, simulation and generation are native code with no GC (P1). Base-world generation is a pure
  function of the seed (I1), never using wall-clock time, threads or GPU floats to decide content (P4).
- One clock: 1/60 s ticks, 1:1 with real time. Under load cut spatial work, never slow time (I7).
- Light only from registered sources in physical units, no ambient fill (I5, I6).
- Only simulation changes the world (I8); live-link directives go through the owning subsystem into the dev overlay (I17).
- Dev tooling stays behind the `dev` feature, idle cost under 0.5 ms per frame (I16, B13).
- Every live change goes through the session log (`session::Change` and replay) so replays are exact; logged
  floats must round-trip bit for bit.

## How Claude works here

- Branches `claude/<topic>`, small commits with imperative subjects, push freely. Nothing merges to `main` without
  Jeremy's explicit OK (usually at the end of his session); the full verify is the gate for that merge, never run
  while iterating.
- Every playtest build is a pushed tag `playtest-N`. Jeremy runs exactly `git pull --tags && scripts/playtest.sh`
  from his checkout of main (it plays the newest tag); give him that command in each playtest call, never a path into
  a worktree.
- Jeremy plays only through `scripts/playtest.sh`, never from the repo folder. Agent games are headless on their own
  port; never pass `--player` unless Jeremy asks for something in his game.
- Playtests are set up in game (keys, scenarios, on-screen help and notes); Jeremy never types live-link commands.
  Before calling one, drive the windowed game with real input yourself.
- Measure with in-game kernels that return numbers (motion, smear, shimmer, darkness). Look at images only where
  judgment needs eyes, at 1200 px or less (a hook enforces it); a judge subagent reads photo sheets and returns text.
- Reference first: before building or polishing anything visible, put the frame next to licensed photos
  (`docs/references/`) and write down the biggest gaps. If two rounds of a blind test bring no gain, stop
  polishing and bring it to the next playtest.
- Keep `WORKLIST.md` (gitignored) current. A Stop hook refuses to end a turn with open items unless a `WAITING:`
  line says why. Long commands and waits run in the background (a hook enforces it). Checkpoints never stop work.
- Prove a milestone with its done-when line turned into a test or check; record numbers in STATUS.md. Never weaken
  or delete a test to make it pass. Tests from before the replan (2026-12-13) stay only if they support code the
  current work uses or test an implementation the plan will actually use; delete the rest rather than preserve them,
  so old design does not harden into new milestones. Write a decision record when choosing between real alternatives.
- At the start of every session read `docs/Linger.md` and `STATUS.md` before anything else. On a bare "continue",
  state the done-when line being picked up and a five-line plan, then work. If STATUS.md does not say what is next,
  say so; don't guess.
- Update STATUS.md at the end of each session and whenever the work changes line. Its Now section (ten lines at most)
  always names the current milestone, the done-when line in progress and the next step, so Jeremy never has to.
- Executive reports (HTML, timestamped) live in `docs/reports/`: read `docs/reports/README.md` before writing one.
  A report is committed with the code it refers to and merges to main with it.
  Write one only when Jeremy asks, or when stuck and needing his input to go on. Ids like `3f349b67#q2` refer to a report's questions.
- Tell Jeremy the exact command to run the game at the end of each session and what to expect. If the current work is not playable, say so instead.
- Ask Jeremy before sudo or system packages.
- Subagent models: Fable for architecture, Opus for principal development, Sonnet for well-scoped tasks.
- Staying on course (the full reasoning is in `docs/JEREMY.md`; these are Claude's half of it):
  - Before starting a piece of work, name the `docs/Linger.md` done-when line it serves. If none, don't start; say so.
  - Open a milestone or large piece with a five-line plan whose first visible result comes early, not at the end.
  - Reports are three lines: the done-when line, what Jeremy can now see or run, what failed twice. Say "exists and
    passes its own test" when that is all "done" means.
  - After two tries at the same problem without a gain, stop and say what is actually wrong instead of a third try.
  - After a second design fails on the same done-when line, do not start a third. Question the line and the rules
    around it (which of them the promise really needs, see decision 0028) and bring that to Jeremy in three lines.
  - Write done-when lines as rungs Jeremy can see, plainest fault first, each one mergeable. Not as
    "indistinguishable from real data"; statistics are guard rails.
  - Ideas outside the current milestone go under Later in `docs/Linger.md`, not into the work.
  - If Jeremy changes direction in chat, ask once whether it goes into `docs/Linger.md` or under Later, then follow it.
  - If Jeremy says it looks wrong while the measures pass, the measure is wrong: fix the test before polishing.
- IMPORTANT: never use or copy code from ~/projects/place. Linger restarted from scratch on purpose.

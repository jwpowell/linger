# Linger

A game about being in a natural place. It renders the few metres around the player as close to real as possible
and pays for it with restrictions: walking speed, small hand tools, physics and light never faked. Claude owns
the repo and its technical decisions; Jeremy owns the product.

Source of truth, in Claude Docs (read with the Claude Docs connector before a milestone): requirements
https://claude.ai/artifact/2wcJNGpbso4AMwTprxDFTX, architecture spec https://claude.ai/artifact/D5XpkSDsur1qkQYHbLsfzh,
POC plan with playtest gates PG1 to PG3 https://claude.ai/artifact/HcX9zwPHxHaejQpXaaggxe. `STATUS.md` says where
the work stands; `docs/decisions/` records each technical choice and why.

## Commands

```sh
cargo build --profile fast -p linger   # quick iteration build (target/fast); --release for timings and merges
scripts/check.sh                       # gate: fmt, clippy -D warnings, unit tests; before every commit
scripts/playtest.sh [REV]              # Jeremy plays a frozen copy of REV (default: newest playtest-N tag)
linger --headless                      # an agent's game: ephemeral port, written to sessions/agent.addr
lingerctl help                         # drive the agent's game; --player reaches Jeremy's (127.0.0.1:47800)
lingerctl probe.run name=shimmer       # in-game measurement kernels (shaders/probes/*.comp)
scripts/verify.py                      # F2 suites: only as the gate for a merge to main
```

Crates: `link` (IF11 transport), `engine` (the `linger` binary; `gfx/` renderer and shader hot reload, `devlink.rs`
S14), `planet` (deterministic generation), `ctl` (`lingerctl`). `shaders/` is GLSL compiled at runtime and hot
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
- Every playtest build is a pushed tag `playtest-N`. Jeremy runs exactly `git fetch --tags && scripts/playtest.sh`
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
  or delete a test to make it pass. Write a decision record when choosing between real alternatives.
- Update STATUS.md at the end of each session. Ask Jeremy before sudo or system packages.
- Subagent models: Fable for architecture, Opus for principal development, Sonnet for well-scoped tasks.
- IMPORTANT: never use or copy code from ~/projects/place. Linger restarted from scratch on purpose.

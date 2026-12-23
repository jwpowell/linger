# Linger

A procedurally generated, true-size planet to explore. The promise: the ground you land on is the ground you saw
from orbit, because every level of detail refines the one above and never visibly contradicts it.

This is Jeremy's hobby project. He is messing around, not running an engineering programme. Claude owns the repo
and its technical decisions; Jeremy owns what the game is. Keep the process light: build the thing, show it, move
on.

`docs/Linger.md` says what Linger is and what each milestone needs. `STATUS.md` says where the work stands and what
is next; a hook puts it in front of you at the start of a session. Read `docs/Linger.md` then too.
`docs/decisions/` is a history of earlier choices; read one when you touch what it describes.

## Commands

```sh
scripts/build.sh [release]             # format, then build everything into target/fast (or release, for timings)
scripts/in-build.sh cargo test ...     # any other cargo command that has to build the game
scripts/look.py fly|map|walk ...       # pictures of a place from a headless game, with one sheet to read
scripts/compare_relief.py region|erode # our land beside a real place, and one by one for ground-critic
scripts/repin.py                       # pin the generator's digests again after a deliberate change
scripts/check.sh                       # fmt, clippy -D warnings, unit tests; ship.sh runs it; skips code that passed
scripts/ship.sh -F MSG [--playtest --view 'GAME ARGS' --shows 'LINE']   # check, commit, merge to main, push;
                                       # and tag the next playtest-N with where it opens and what is seen there
scripts/playtest.sh [REV]              # Jeremy plays a frozen copy of REV (default: newest playtest-N tag),
                                       # opened on the view its tag names
linger                                 # in a window: the planet game, in orbit; --map the map, --walk the site
linger --headless                      # an agent's walking game: ephemeral port, written to sessions/agent.addr
linger --fly --at 16,172 --headless    # an agent's planet game over a place, driven by `fly.*` (lingerctl help)
linger --fly --at site,40000,90,-30    # over the site, wherever this build puts it: 40 km up, facing east, 30° down
linger --walk --yaw 200                # the walking game, first look turned 200° (as look.py walk's yaws)
linger --map --headless                # an agent's map, driven by `map.*` (lingerctl help)
lingerctl help                         # drive the agent's game; --player reaches Jeremy's (127.0.0.1:47800)
lingerctl script.run path=scripts/luau/descent.luau wait=true   # orbit to standing, with its numbers
scripts/xdrive.py                      # real input to a windowed game on a nested Xwayland (see its header)
```

`linger`, `lingerctl` and `relief` here are `target/fast/linger` and so on. This machine has no `alsa-lib-devel`, so
a plain `cargo build` of the game fails on the host; the scripts build in the toolbox `linger-build`, and the
binaries run on the host.

Crates, by folder: `link` (`linger-link`, transport), `engine` (`linger`; `gfx/` renderer and shader hot reload,
`devlink.rs`, `globe.rs` and `flight.rs` the planet in 3D), `planet` (`linger-planet`, generation), `ctl`
(`lingerctl`, not `linger-ctl`). `shaders/` is GLSL compiled at runtime. `sessions/` and `captures/` are gitignored.

The game's planet is baked: the first start of a seed on a new build of the solve bakes it ("baking planet") into
`~/.cache/linger/planets/` (the newest six are kept; `LINGER_BAKE_LEVEL=5` takes a quarter of the time and space).
A bake is keyed by the text of its sources, so format before baking, not after (`scripts/build.sh` does).
`Global::generate` is the small in-memory planet tests and tools use. `relief erode SEED lat,lon` with
`ERODE_LEVEL=6` draws the solve alone.

The baked planet has one region solved finer (`planet/src/region.rs`): a nest of windows around the site, kept
beside the bake. Sizes and times of both are in `STATUS.md`, under "Sizes and times", and only there.
`relief region SEED` draws each level at the middle and across its window's edge; `LINGER_REGION=0` opens the
planet without it.

## What the code must keep

- The promise rule in `docs/Linger.md`, as a tolerance (under a pixel at the size the coarser level is drawn).
- Same seed and build, same planet. Wall-clock time and thread timing never decide content. Tiles built in any
  order agree to a millimetre; bit-for-bit agreement is not required, so don't pay for it.
- One clock: 1/60 s ticks, 1:1 with real time. Under load cut work, never slow time.
- The player never sees labels, tints or readouts explaining the land; data views are development tools, behind
  the `dev` feature.
- Ids like I1, P4 or B13 in old comments come from a retired spec. Don't add new ones, and don't treat them as
  rules beyond the list above.

## How to work

- Work on a branch `claude/<topic>`, small commits, push freely. Merge to `main` yourself when `scripts/check.sh`
  passes and the result is better than what was there. Git history is the undo.
- Keep the loop fast (Jeremy, 2026-12-22). `scripts/check.sh` is the only thing a merge waits for. After changing the
  renderer, the frame loop or the replay path, run `scripts/verify.py` once in the background: a few minutes, and
  the merge does not wait for it. `--full` (20 minutes) only when Jeremy asks. No script holds the game still longer
  than a measurement needs.
- When there is something worth looking at, tag it `playtest-N`, push the tag, and tell Jeremy:
  `git pull --tags && scripts/playtest.sh`, plus one line on what he will see. Then keep working. Nothing waits
  for his verdict. He plays only through that script; agent games are headless on their own port.
- A playtest opens on the thing it is meant to show (Jeremy, 2026-12-22: a plain start in orbit put him half a
  planet from the work). `ship.sh --playtest` takes `--view`, the game arguments for that view, and `--shows`, the
  line on what he will see; both go in the tag and `playtest.sh` starts there. Pick the view from a `look.py`
  picture you have looked at, and name the place as `site` when it is the site, since the site moves with the
  planet. A view from above about 100 km shows haze and little else.
- Before tagging a playtest, stand on the ground: `scripts/look.py walk`, and look at the sheet. M3 is judged at eye
  height, and land that is right from the air can be wrong there. Tell Jeremy what you saw, good or bad.
- Show, don't measure. The test of a visible thing is a picture next to a real one (`docs/references/`) and
  Jeremy's eye. Use the existing probes when a fault needs pinning down; don't build a new probe or a new
  statistic unless nothing else can find the fault. If Jeremy says it looks wrong while a measure passes, the
  measure is wrong.
- Tests: keep the ones that guard something `docs/Linger.md` still asks for. Delete tests, probes and code that
  enforce requirements it dropped; don't weaken a test that still applies just to make it pass.
- Paperwork is optional. No required decision records, reports or worklists. A choice worth remembering gets a
  few lines in the commit message; write a decision record only for a choice that reverses an earlier one and
  would otherwise be redone by mistake. Write a report (`docs/reports/README.md`) only if Jeremy asks.
- Keep `STATUS.md` short: what works now, what is next, what is known to be wrong. Update it when the work
  changes direction and at the end of a session. History lives in git, not there.
- When talking to Jeremy: a few plain lines. What he can see or run now, what is next, anything only he can
  decide. No tables of numbers unless he asks.
- End every turn with one line naming the model and effort level (low, medium, high, xhigh, max) that should
  do the next step and why (Fable for architecture and design calls, Opus for principal development, Sonnet
  for well-scoped tasks; high or above only where a wrong call would be costly to undo).
- After two tries at the same problem without a gain, stop and say what is actually wrong. If two designs fail
  on the same requirement, question the requirement and bring it to Jeremy in three lines; he has said anything
  can change.
- Ideas outside the current milestone go under Later in `docs/Linger.md`. If Jeremy changes direction in chat,
  write it into `docs/Linger.md`.
- Look at images at 1200 px or less, and run long commands in the background (hooks enforce both).
- Ask Jeremy before sudo or system packages.
- Subagent models: Fable for architecture, Opus for principal development, Sonnet for well-scoped tasks.
- When the land has changed, have the `ground-critic` agent look once before a playtest: you built it, so you see
  what you meant. Give it pictures and what they should show, never what changed. It is there to say what looks
  uncanny or wrong; it does not have to be fooled, and telling ours from a real place is not a test.
- The critic's list is information, not a worklist (Jeremy, 2026-12-23). It names a worst fault every time, however
  good the land is, so it can never be satisfied: don't run it again to see whether a fix pleased it, and don't hold
  a playtest for it. Fix what is cheap and in the milestone's way, put the rest in `STATUS.md`, and take what to do
  next from `docs/Linger.md` and Jeremy's eye. The same fault at the top twice means a design call, not another round.
- Don't wait for a background job with sleeps. Do other work or end the turn; you are woken when it exits.
- IMPORTANT: never use or copy code from ~/projects/place. Linger restarted from scratch on purpose.

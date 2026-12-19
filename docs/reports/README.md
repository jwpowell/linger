# Executive reports

Reports for Jeremy: where the work stands, the problem being solved, open questions and the next steps, at
executive level. Write one only when Jeremy asks, or when the work is stuck and needs his input to go on (for
example after two tries without a gain, when the way forward is a product call). Never on a schedule, never
unasked at a milestone. STATUS.md stays the short running record; a report is the readable picture around it.

## Files

- One self-contained HTML page per report: `docs/reports/YYYY-MM-DD-HHMM-topic.html` (local time, 24 h).
- Its images in a folder of the same name: `docs/reports/YYYY-MM-DD-HHMM-topic/`. Link them relatively.
- No external scripts, fonts or CDNs. Inline CSS and inline SVG only, so it renders from a plain checkout
  in any browser.
- A report is committed on the branch of the code it refers to and merges to main with that code, never held
  back on a branch of its own (Jeremy, 2026-12-19). A report about code already on main merges with the next merge.
- Never edit an old report. Write a new one; they are snapshots. (The first report got its ids afterwards, once.)

## Ids: how Jeremy and Claude refer to reports in chat

- Every report has an id: 8 random hex digits (`python3 -c "import secrets; print(secrets.token_hex(4))"`),
  e.g. `3f349b67`. It goes in `<meta name="report-id" content="3f349b67">` and as a chip in the meta line.
- Every open question has an id `REPORTID#qN` (`3f349b67#q2`) and an HTML anchor `id="qN"`, so
  `file:///...report.html#q2` opens at it. Other items Jeremy may want to point at can get `#nN` (next steps)
  the same way. Numbers are never reused within a report.
- Each id is a chip: clicking it copies the id to the clipboard. Copy the `.ref` CSS, the chip markup and the
  `<script>` at the end of `2026-12-16-0850-terrain.html`; no other script is allowed in a report.
- When Jeremy writes an id in chat, find the report with `grep -l 'report-id" content="ID' docs/reports/*.html`.
  In chat, refer to questions by their id too (`3f349b67#q1`), not by "question 1".
- Give Jeremy the report as a clickable browser URL with the absolute path, e.g.
  `file:///home/jeremy/projects/linger/.claude/worktrees/reports/docs/reports/2026-12-16-0850-terrain.html`
  (the worktree path until it merges, then the main checkout's), never a bare repo-relative path.

## Reader

Jeremy is technical but does not carry the design in his head. He owns the product; Claude owns the design.
So:

- Start from the promise in `docs/Linger.md` and walk down to the problem in a few plain steps. A short
  chain of boxes (promise → rule → mechanism → side effect → why it matters) works well. Never name a
  problem by its internal term ("I3", "Richardson correction", "band rule") without saying what it is.
- Every number gets its real-world reference next to it ("0.06, real young ranges 0.49 to 0.66").
- Explain why a fix failed in one sentence a non-specialist can repeat.
- Add a short glossary at the end, folded in a `<details>`.

## Sections, in order

1. **Title and meta line:** date and time, milestone, branch and whether it is merged.
2. **In short:** at most four bullets: state, the problem, what was learned, what's next and its first visible
   result.
3. **Where the milestone stands:** every done-when line from `docs/Linger.md` with a dot: met (green), not
   met (red), not yet judged (amber), and a one-line why for the red and amber ones.
4. **The problem, from the top:** the chain above, then a picture that shows it.
5. **What was tried:** a chart of the tries against the real range, and one image of a failure if it
   teaches something.
6. **What we found:** the diagnosis, with the measurement that proves it.
7. **Open questions:** each with its id chip (`ID#qN`); only questions that are Jeremy's (product, scope, trade-offs he would feel). Each one
   ends with Claude's recommendation. Technical choices are Claude's: decide them and report them.
8. **Planned next steps:** numbered, each with the visible result that shows it worked.
9. **Words used here.**

## Pictures and charts

- Real next to generated, at the same scale and lighting, says more than any table. `relief hollows real
  NAME OUT.ppm` and `relief hollows SEED CELL OUT.ppm` (crates/planet/src/bin/relief.rs, on `claude/relief`
  until merged) make shaded relief with closed hollows in orange. `relief img` makes plain shaded relief.
  Real elevation data is in `.dem-cache/` (scripts/dem_fetch.py).
- Images at most 1200 px (a hook enforces it when reading them), saved as JPEG around 100 KB each.
- Charts as inline SVG. Load the `dataviz` skill first and follow it: one axis, thin marks, text in text
  colours, a gray band for the real range, a `<title>` on each mark for hover, a legend when there is more
  than one kind of mark. Support dark mode with `prefers-color-scheme`.
- Before committing, screenshot the page and look at it:
  `google-chrome --headless --hide-scrollbars --window-size=1100,4000 --screenshot=OUT.png file://$PWD/REPORT.html`,
  then crop to at most 1200 px tall pieces. Check label collisions, cut-off text and image sizes.

## Example

`2026-12-16-0850-terrain.html`: terrain realism in M1, six tries and the finding that the hollows come from
coarse-level noise.

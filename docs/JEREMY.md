# Driving Linger with Claude

Notes for Jeremy, written by Claude on 2026-12-13 from the first two days of this repo. The examples are from
`STATUS.md` and the playtests.

## The split

You own what the game is and whether it feels right. Claude owns how it is built. Most trouble so far came from
one of us working on the other's side of that line: Claude deciding by itself that a look was good enough to keep
polishing, or you having to steer implementation because the goal was loose.

Your tools are `docs/Linger.md` (what we are making), the done-when lines of the current milestone (how we know),
and playtests (whether it worked). If those three are right, you rarely need to look at anything else.

## How to tell it is in the weeds

You can see all of these without reading code.

1. **The work does not point at a done-when line.** Ask "which done-when line is this for?" If the answer takes
   more than a sentence, it is a detour.
2. **The same test keeps failing while the fixes get finer.** The blind photo judge picked the real photo every
   time for seven rounds while Claude went from stone colour to stone outlines to sand grains below the vertex
   grid. Two rounds without a gain should have ended it. That rule is in `CLAUDE.md` now; hold Claude to it.
3. **Reports get longer and more numeric, and nothing you can see changes.** A good report is three lines. A wall
   of measurements usually means Claude is proving effort instead of showing a result.
4. **Tools and measurements are being built instead of the thing.** Some are needed. A second measurement tool
   for the same question is a warning.
5. **"First slice" piles up.** On day two there were first slices of digging, water, stones, footprints, wind and
   weather, none finished. Breadth feels like progress and hides that nothing is believable yet.
6. **The numbers pass and it still looks wrong to you.** Your eye wins. At playtest 4 the measurements were all
   green and your verdict was "ok but not believable". When that happens the test is wrong, so ask for the test
   to be changed, not for more polish.
7. **"Fixed on the way" shows up often.** One is fine. Several means the scope is drifting.
8. **Work appears on things `docs/Linger.md` lists under Later or Non-goals.**

## How much to monitor

Do not watch turns. Check at three points.

- **Start of a milestone or a big piece.** Ask for the plan in five lines: what will be built, in what order,
  what you will see first and when. Reject plans where the first visible thing comes at the end.
- **Once a session, two minutes.** Ask these three questions:
  - Which done-when line are you on?
  - What is finished since last time that I can see or run?
  - What have you tried twice that has not worked?
- **Playtests.** These are the real checkpoints. Keep them few and large, as you already asked.

If the answers to the three questions are short and concrete, say "keep going". If they are vague, long or the
same as last time, stop and dig in.

## Keep going, or scrutinise

Say "keep going" when:

- the work has a test Claude can check without you (determinism, frame time, a level averaging to its parent);
- it is inside the current milestone;
- it can be undone (a branch, not `main`).

Scrutinise when:

- it changes what the player sees or does;
- only your eyes can judge it (believability, feel, whether a map looks like a real place);
- it adds scope, or Claude proposes a new milestone, subsystem or tool;
- it cannot be undone (a merge to `main`, deleting shelved code, a rewrite of something that works);
- Claude reports success on something you have not seen.

Do not review the implementation. Review the test. "How will you know this is done, and would I agree if I
looked?" is worth more than reading any code, because if the done-when is right the code has to follow it, and if
it is wrong, good code does not help.

Ask for design detail only at the hard part of each milestone, and ask for one page with the alternatives
considered. The hardest one is the band between 78 km and 600 m, where mountain building and river networks have
to become real processes. It was first put inside M1 and is now its own milestone, M2.5 (decision 0028). The rest
of M1 is plumbing and you can leave it alone.

## What Claude is good and bad at here

Good: systems with a measurable test, determinism, performance, physics from references, building quickly.

Bad:

- **Judging believability.** Claude can measure colour difference and cannot tell that evenly spread stones look
  fake. You spotted that in seconds.
- **Stopping.** Claude will always find more to do, and it will be reasonable work. It needs a stated end.
- **Reporting plainly.** "First slice done" can mean "exists and passes its own test". Ask "would I call it done
  if I played it?"
- **Scope.** Told to make ten metres believable, it built an eye model with rod and cone adaptation. Correct, and
  not what the milestone needed.

## Your side

The direction changed four times in two days: near field, then playtest fixes, then generation first, then this
replan. Each change was reasonable, and each one threw away work in flight. Some of that was you testing how far
Claude can run, which is fair, and that test is done now.

- **Change the doc, not the chat.** If a new idea is real, it goes into `docs/Linger.md`. If it is not worth
  editing the doc for, it goes under Later.
- **One direction change per milestone at most,** and preferably at a playtest.
- **In playtest feedback, say what you felt and saw, not the fix.** "The stones look placed by a machine" was more
  useful than any instruction about stone sizes would have been.
- **Sort your notes into must-fix and later** before handing them over, or tell Claude to sort them and show you
  the list before it starts.
- **Ask to see ugly things early.** A rough map on day one tells you more than a polished one on day five.

## Starting work in a new context

A new session knows only what is in `CLAUDE.md` and a short index of Claude's saved notes. It has not read
`docs/Linger.md` or `STATUS.md`, and it remembers nothing of earlier conversations. Whatever you do not put in the
first message or in those files does not exist for it.

You do not have to track which milestone or done-when line is current. That is Claude's job: `CLAUDE.md` tells
every session to read `docs/Linger.md` and `STATUS.md` before working, and `STATUS.md` must always say the current
milestone, the done-when line in progress and the next step. So the normal first message is short:

> Continue.

Claude should answer with the line it is picking up and a five-line plan, then work. If it cannot tell what is
next from `STATUS.md`, that is a failure of the last session, and it should say so instead of guessing.

Add more only when you want something other than the next step:

- **A different target.** "Work on the river done-when line instead."
- **A stop.** "Stop when there is something I can look at." Without one, Claude works until the line passes its
  test or it needs you.
- **Input it cannot find.** "I played playtest-7; sort my notes into must-fix and later and show me the list."
- **A check with no work.** "Tell me in ten lines where the milestone stands against each done-when line. Change
  nothing." This is the cheapest way to check on the project after time away.

Things that go wrong at the start:

- **A stale `STATUS.md`.** "Continue" is only as good as the last update. End a session with "update STATUS.md
  for the next session" if Claude has not already done it, and before the context is nearly full.
- **A big goal with no stop.** "Make the mountains better" produces a day of plausible work. Either say
  "continue" and let the done-when line bound it, or give your own stop.
- **Explaining the design again in chat.** If a new session needs it, it belongs in `docs/Linger.md`. Your chat
  explanation is lost when the session ends, and it may quietly disagree with the doc.
- **Several topics in one session.** One piece of work per session. For a second topic, start a second session;
  each works on its own `claude/<topic>` branch.
- **Trusting the first plan because it is confident.** Check one thing in it: when do you first see something?

## Things to say

- "Which done-when line is this for?"
- "Show me, don't tell me." (A playtest tag, a picture or a number you can check.)
- "What would you cut to get to the playtest sooner?"
- "You have tried that twice. Stop and tell me what you think is actually wrong."
- "Put that under Later."
- "Three lines."
- "Keep going until the next playtest unless you hit something only I can decide."

## Housekeeping that helps

- Start a fresh session for each piece of work. Long sessions drift.
- Keep the "Now" section of `STATUS.md` to ten lines. If Claude cannot say where things stand in ten lines, it
  does not know.
- Nothing merges to `main` without your OK. That is your undo button, so keep it.

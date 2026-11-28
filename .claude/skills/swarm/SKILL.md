---
name: swarm
description: Run parallel agent lanes on Kiln as the coordinator - plan a wave, write lane briefs, start Codex or Claude lanes, check on them cheaply, review, gate and merge. Use when the user asks for a swarm, lanes, parallel agents, or to speed work up with more agents.
---

# Running a Kiln swarm

You are the coordinator. You plan, brief, review and merge. Lanes build. If you catch yourself writing lane code, stop and brief a lane.

The mechanics are in `tools/swarm.sh` (`start`, `resume`, `status`, `gate`, `land`). The current wave's lanes, file sets, approvals and open decisions are in `notes/swarm/wave.md`: read it first, and keep it current, because a long session gets summarized and lanes run for hours. The rules every lane gets are in `lane-rules.md` beside this file; `start` puts them in front of each brief. Lane worktrees, briefs, logs and build output live in `E:/kiln-lanes`. Lane notes live in `%USERPROFILE%\Kiln-data\notes\swarm`.

## 1. Plan a wave

- **A lane is a file set, not a topic.** Two lanes run together only if their file sets don't overlap. List each lane's files before you write a brief. If two lanes need the same file, run them one after the other or move the shared part into one of them.
- **Shared seams go first, alone.** Work that many later lanes build on (a type everyone uses, the `App` struct, the gate) lands before the lanes that need it start.
- **Inventory before you brief.** Send an Opus reader for the call sites, types and line numbers a brief will point at. In wave 4 two such reads corrected the coordinator's notes (a constructor's name, and how the app opened archives) before a lane could build on them.
- **One writer for the docs per wave.** `DECISIONS.md` takes entries at the top, so two lanes that both write there conflict. Let the one app lane write its records; the others put theirs in the report and the coordinator writes them after that lane lands.
- **Size a wave by what you can review.** Three to five lanes. Every lane ends in a diff you read and a full gate, so more lanes than that queue at the merge, not at the keyboard.
- **Every lane ends in something the owner can try** or a check that runs in the gate. A lane whose result can't be seen or checked isn't ready to brief.
- **Ask the owner before a change of direction.** Lanes carry out decisions. They don't make them.

## 2. Write the brief

One file per lane, under 60 lines. `lane-rules.md` already covers how to work, so the brief holds only:

1. **Goal:** one sentence, then why it matters to the game.
2. **You own:** the exact files and folders. Then **Don't touch**, with who owns those.
3. **What's there now:** file and line pointers to the code that matters. Point, don't paste.
4. **The approach:** the shape you want and the choices already made. This is the lane's Fable consult, so make it specific enough to act on.
5. **Focused checks:** the one or two fast commands to use while working.
6. **Done means:** observable results and the commands that show them. When you write "touches only your files", say "and the project records", or the lane will skip `DECISIONS.md` and `ENGINE.md`.

## 3. Start, and stay cheap while lanes run

- **Start:** `bash tools/swarm.sh start <lane> <brief.md>`, run in the background. It tells you when the lane ends.
- **Models:** Codex lanes on Astra at xhigh do the building. Claude subagents on Opus do reads and reviews. Fable coordinates, writes briefs and makes the merge call. Don't spend the coordinator on anything a lane or a reviewer can do.
- **Checking in costs one command:** `bash tools/swarm.sh status`. Act only on a change. Don't read lane logs unless a lane failed.
- **A running lane that has been quiet for 15 minutes has stalled.** `status` shows minutes since each lane's log last grew. A Codex session can stop responding with its process still alive. Its commits are safe: stop the process tree and continue the lane with `resume` and a message saying which step it had reached.
- **A send-back is new work, and gets the same review as the first pass.** Finding the requested fix in the code is not a review. Read a small diff in full; send a large one to the reviewer again before it lands.
- **When a lane ends,** read its report (`E:/kiln-lanes/<lane>-last.md`), not its log.

## 4. Review, gate, merge, one lane at a time

1. **Read the report, then the diff** (`git diff master...lane-<lane>`). For a large diff, give it to an Opus reviewer with the brief and ask what breaks, what left the lane's file set and which expected values changed. Send real problems back with `bash tools/swarm.sh resume <lane> <message.md>`, which continues the lane's own session in its worktree.
2. **Gate:** `bash tools/swarm.sh gate <lane>` merges `master` into the lane, runs the full gate there and stamps the tree that passed.
3. **Land:** `bash tools/swarm.sh land <lane> "<merge message>"` merges that stamped tree into `master` and proves `master` is now exactly it. The gate already ran on those bytes, so it isn't run again. The message says what the lane gives the game and ends with your co-author line.
4. **Tell the other lanes `master` moved** only if their files are affected.

Merging into `master` needs the owner's OK: either for that merge, or a standing rule for the wave. When the owner's rule is "after review from a Fable agent", the pre-merge reviewer runs on Fable (`model: fable`), or the Fable coordinator reads a small diff itself; an Opus review alone doesn't satisfy it. `notes/swarm/wave.md` records the rule in force, in the owner's words.

## 5. Rules that came from what went wrong

- **A flaky gate stops the line.** One marginal memory bound cost a night: four merges went in on reruns, two were parked and one lane spent three and a half hours on it. When a check fails for a reason unrelated to the change, fix or quarantine that check before the next merge, and tell the owner.
- **Count outcomes, not consultations.** A lane that asked Fable eleven times isn't better reviewed than one that asked twice. What counts is the diff, the gate and what the owner sees.
- **Don't trust a report you haven't checked.** Verify the claim that matters in the diff or by running the command.
- **Feel is the owner's to judge.** Scripted checks show that something works, not that it feels right. Never let unplayed work pile up: close every wave with a play list (below) and wait for notes before stacking more feel work on top.
- **Keep the owner's question list short.** Take the documented default, list it, and ask only what blocks.
- **"Nothing changed" needs the play path too.** A baseline of the gate's result lines covers the checked modes only. For a wave meant to be invisible, also take the same `--shot` from a build before and after and compare the files, launch plain play with `--frames`, and run `tools/check.sh --provinces`. Compare pixels, not only hashes, and take each shot twice: the default Riverwood view is byte-stable, but the Honningbrew view (`--cell 7 -5 --spawn 439 263`) flickers by one or two levels in two pixels from run to run on the same build.
- **Every lane gets a second reader.** A lane that ends without a report, or changes a large reader or system, gets an Opus review of its diff before it lands, not after.
- **Stopping a gate doesn't stop its check.** Killing a background `swarm.sh gate` leaves `tools/check.sh` and its children running and writing the same log, and a second gate then shares the lane's worktree and build folder with it. `gate` now refuses to start while the lane's last check is alive. If you must stop one, kill its process tree, and look for strays before trusting a log. Keep the main checkout clean while a `land` is queued, or the landing is refused.
- **A new message needs its quiet case.** A lane asked to warn about a missing plugin warned about seventy on the owner's healthy install, and its report didn't say so. When a brief adds a warning or an error, "Done means" says what a start on the owner's install prints.
- **"Changes nothing" is a result, not a forecast.** Don't tell the owner a lane will be invisible before a probe or a pixel comparison has said so.
- **Benchmark old against new, back to back, with the owner's leave.** Two stalled runs cost an evening of doubt: one was taken at the wrong size and both while another session's jobs ran. Check the GPU (`nvidia-smi`), not only the process list; copy the earlier run's exact command; and when a run looks bad, alternate the previous build and the new one so noise falls on both. The benchmark opens a window on the owner's screen, so ask before running it while they are at the PC, and stop after the first pair if it is clear.
- **An expected answer must not come from the code under test.** The interpreter lane's install-wide test computed each script's starting state the way the interpreter did, so 14,302 passes agreed with a bug in 55 of them. In "Done means", say where a check's expected answers come from (freshly parsed files, a second reader, a name that states the value), and ask the reviewer to write its own audit program outside the repo: both reader reviews that did found what the lane's tests could not.
- **Fix what the next consumer would trip on before landing, not after.** When a review says "merge with follow-ups" and tags some "before the next lane builds on it", send those back now, while the lane's session has the context. Carry only the rest forward.
- **Plain words for test-data work.** A Codex session was ended by its provider's content filter while feeding damaged copies of our own files to our own readers. Describe such work as what it is (checking that readers reject bad files safely), commit often, and finish the lane's gate yourself if its session ends.

## 6. Close the wave

- **Play list:** write up to five things for the owner to try, each with the command, what to look for and which lane it came from. Their notes are the top of the next wave's queue.
- **Ledger:** add one line per lane to `notes/swarm/ledger.md`: lane, runner, minutes, merged or not, times sent back, gate failures, and what the owner said after playing. Read the last wave's lines before planning the next one. This is how the swarm gets cheaper.
- **Clean up:** remove merged worktrees (`git worktree remove`) and keep the branches. List the finished lanes' build folders under `E:/kiln-lanes/targets` for the owner to delete; don't delete folders outside the repo yourself.

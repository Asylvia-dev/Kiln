# Working here

Kiln: a native Rust engine that runs the player's own Skyrim SE install with new movement, combat, physics and AI.
What it should be: `docs/DESIGN.md`. How it's built: `docs/ENGINE.md`. Why: `docs/DECISIONS.md`.

## The loop

1. Read the code you'll touch and the docs above. Ask the user before a change of direction or installing anything.
2. Ask Fable, the advisor, before you commit to an approach, when you're stuck, and before you call anything done.
3. Make the smallest change that does the whole job: skip it, reuse what's here, the standard library, a dependency we already have, then new code. Own small tools rather than add big ones.
4. Prove it: `tools/check.sh` passes. A visual change gets `kiln-app --shot` before and after, and you look at both.
5. Record it: a real choice is one entry in `docs/DECISIONS.md`, and a change a player would notice is one line in `CHANGELOG.md`. Keep `docs/ENGINE.md` true.
6. Report what you verified and what you didn't.

## Models

- Fable advises every chat. In Claude Code it's the advisor tool (`.claude/settings.json`). In Codex or any other agent, ask from the project folder with `claude -p --model fable "<question>"`, and make the question self-contained: the goal, the files, what you found and what you plan.
- Claude Code subagents and side sessions run on Opus 5.5 (or Fable) at medium effort or higher. Pass `model: "opus"` and `effort` on every call; a hook refuses a call without them. Codex keeps the same bar: no lighter models, high effort or more. Spawn helpers for real parallel work, not for a lookup you can do yourself.

## Sharing the folder

Several chats work in this checkout at once.
- Each owns the files its brief names. Tell the owner before you edit their files.
- Build with your own `CARGO_TARGET_DIR`, such as `$TEMP/kiln-target-<name>`.
- Edit `DECISIONS.md` and `ENGINE.md` in small pieces, re-reading first. Never rewrite them whole.
- Contracts and hand-over notes go in the shared notes folder your brief names.
- A swarm runs through `tools/swarm.sh`. Its coordinator follows the `swarm` skill in `.claude/skills/swarm/`.

## Tools

- Game files never enter the repo. The engine reads the install at runtime, and renders stay in the ignored `shots/`.
- `kiln/build.sh` for every build (locked dependencies). `play.ps1` to play. `tune.txt` for live values.
- The scripts are bash. From PowerShell, run them through Git's bash: `& "C:\Program Files\Git\bin\bash.exe" tools/check.sh`.
- rea (github.com/morluto/rea) for reverse engineering, only where public docs and the install's own files don't settle it. Read-only, and say what you observed and what you inferred.

The checks are the rules. If a check fails, fix the cause. When something keeps going wrong, add a tripwire to `tools/tripwires.sh` instead of a line here.

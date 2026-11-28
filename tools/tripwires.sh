#!/usr/bin/env bash
# Tripwires: fail loudly on things we never want in the repo, instead of writing more rules.
# Run from anywhere: tools/tripwires.sh
set -u
cd "$(dirname "$0")/.."
fail=0
trip() { echo "TRIP $1"; fail=1; }
# The [dependencies] names of one Cargo.toml.
deps() { awk '/^\[/{on=($0=="[dependencies]")} on && /^[A-Za-z0-9_-]+ *=/{sub(/ *=.*/,""); print}' "$1"; }

# 1. No game files: the engine reads them from the player's own install, never from here.
found=$(find . -path ./shots -prune -o -path ./kiln/target -prune -o -path ./.claude -prune -o -type f \( -iname '*.bsa' -o -iname '*.ba2' -o -iname '*.esm' -o -iname '*.esp' -o -iname '*.esl' -o -iname '*.nif' -o -iname '*.dds' -o -iname '*.hkx' -o -iname '*.pex' -o -iname '*.wav' -o -iname '*.xwm' -o -iname '*.fuz' \) -print)
[ -n "$found" ] && trip "game files in the repo: $found"

# 2. Renders of game content stay in the ignored shots/ folder.
pngs=$(find . -path ./shots -prune -o -path ./kiln/target -prune -o -path ./.claude -prune -o -type f -iname '*.png' -print)
[ -n "$pngs" ] && trip "screenshots outside shots/: $pngs"

# 3. shots/ and game file types must stay ignored.
for p in 'shots/' '*.bsa' '*.esm' '*.nif' '*.dds'; do
  grep -qxF "$p" .gitignore 2>/dev/null || trip ".gitignore is missing $p"
done

# 4. Format readers only read: no file writes in kiln/formats.
if grep -rnE 'File::create|fs::write|OpenOptions' kiln/formats/src >/dev/null; then
  trip "kiln/formats writes files; it must only read the install"
fi

# 5. The build stays locked to the pinned dependencies.
grep -q -- '--locked' kiln/build.sh || trip "kiln/build.sh lost --locked"

# 6. The shared sim stays portable and deterministic: libm only, no std float maths, clocks or OS randomness.
extra=$(deps kiln/core/Cargo.toml | grep -vxF libm)
[ -n "$extra" ] && trip "kiln/core depends on more than libm: $extra"
hits=$(grep -rnE '\.(sin|cos|tan|asin|acos|atan|atan2|sinh|cosh|tanh|exp|exp2|ln|log|log2|log10|powf|powi|sqrt|cbrt|hypot|sin_cos)\(|Instant|SystemTime|thread_rng|getrandom' kiln/core/src --include='*.rs' | grep -vE '^[^:]+:[0-9]+:\s*//')
[ -n "$hits" ] && trip "kiln/core uses std float maths, a clock or OS randomness (use libm and the seeded rng): $hits"

# 7. Layers point inward: formats knows nothing of the sim, the scripts or the app; core knows nothing of
# any of them; script knows only formats.
bad=$(deps kiln/formats/Cargo.toml | grep -E '^(kiln-core|kiln-script|kiln-app|wgpu|winit)$')
[ -n "$bad" ] && trip "kiln/formats depends on $bad"
extra=$(deps kiln/script/Cargo.toml | grep -vxF kiln-formats)
[ -n "$extra" ] && trip "kiln/script depends on more than kiln-formats: $extra"
# Scripts decide what happens in the world, so they stay as repeatable as the sim: no clocks, no OS
# randomness, no std float maths, and no hashed collections, whose order differs from run to run.
hits=$(grep -rnE '\.(sin|cos|tan|asin|acos|atan|atan2|sinh|cosh|tanh|exp|exp2|ln|log|log2|log10|powf|powi|sqrt|cbrt|hypot|sin_cos)\(|Instant|SystemTime|thread_rng|getrandom|HashMap|HashSet' kiln/script/src --include='*.rs' | grep -vE '^[^:]+:[0-9]+:\s*//')
[ -n "$hits" ] && trip "kiln/script uses a clock, OS randomness, std float maths or a hashed collection (use BTreeMap): $hits"

# 8. Every dependency is a choice on record. Adding one means a docs/DECISIONS.md entry and a line here.
ALLOWED="libm lz4_flex miniz_oxide bytemuck glam png pollster wgpu winit kiln-core kiln-formats kiln-script"
for f in kiln/core/Cargo.toml kiln/formats/Cargo.toml kiln/script/Cargo.toml kiln/app/Cargo.toml kiln/tools/*/Cargo.toml; do
  [ -f "$f" ] || continue
  for d in $(deps "$f"); do
    case " $ALLOWED " in *" $d "*) ;; *) trip "$f adds $d: record why in docs/DECISIONS.md, then allow it in tools/tripwires.sh" ;; esac
  done
done

# 9. AGENTS.md stays short. A new rule should be a check here instead.
n=$(wc -l < AGENTS.md)
[ "$n" -gt 40 ] && trip "AGENTS.md is $n lines (cap 40): turn a rule into a tripwire instead"

# 10. The model rules stay in force: Fable advises, subagents run on Opus.
grep -q '"advisorModel": *"fable"' .claude/settings.json 2>/dev/null || trip ".claude/settings.json lost advisorModel fable"
grep -q '"CLAUDE_CODE_SUBAGENT_MODEL": *"opus"' .claude/settings.json 2>/dev/null || trip ".claude/settings.json lost the Opus subagent model"
[ -f .claude/hooks/agent-model.ps1 ] || trip ".claude/hooks/agent-model.ps1 is missing"

# Skyrim app readers must use the session's load-order view.
if grep -r -n 'open_data_dir' kiln/app/src; then
  trip "app rescans archives instead of sharing the profile asset view"
fi

for opener in 'LoadOrder::open(' 'Archives::from_load_order('; do
  sites=$(grep -rnF --include='*.rs' "$opener" kiln/app/src)
  if [ "$(echo "$sites" | wc -l)" -ne 1 ] || [[ "$sites" != kiln/app/src/world.rs:* ]]; then
    trip "only the shared Skyrim session may call $opener: $sites"
  fi
done

[ $fail -eq 0 ] && echo "tripwires: clear"
exit $fail

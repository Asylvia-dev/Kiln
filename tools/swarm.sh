#!/usr/bin/env bash
# The swarm's mechanics, so the rules are commands instead of prose. How to use it: .claude/skills/swarm/SKILL.md
#   tools/swarm.sh start <lane> <brief.md>   new worktree and branch from master, then run a Codex lane on the brief (blocks until it ends)
#   tools/swarm.sh resume <lane> <message.md>  send a finished lane back with a message (its session, its worktree)
#   tools/swarm.sh status                    one line per lane: commits ahead/behind, last commit, running, gated
#   tools/swarm.sh gate <lane>               merge master into the lane, run the full gate there, stamp the tree that passed
#   tools/swarm.sh land <lane> "<message>"   merge the stamped tree into master and prove master now is that tree
# KILN_LANES (default E:/kiln-lanes) holds worktrees, briefs, logs and build output. KILN_CODEX_MODEL picks the model.
set -u
MAIN="$(cd "$(dirname "$0")/.." && pwd)"; MAIN="$(cygpath -m "$MAIN" 2>/dev/null || echo "$MAIN")"
LANES="${KILN_LANES:-E:/kiln-lanes}"
MODEL="${KILN_CODEX_MODEL:-gpt-6.2-astra}"
HOMEDIR="$(cygpath -m "${USERPROFILE:-$HOME}" 2>/dev/null || echo "${USERPROFILE:-$HOME}")"
NOTES="${KILN_NOTES:-$HOMEDIR/Kiln-data/notes/swarm}"
die() { echo "swarm: $*" >&2; exit 1; }
lane="${2:-}"; wt="$LANES/$lane"; branch="lane-$lane"

case "${1:-}" in
start)
  brief="${3:-}"; [ -n "$lane" ] && [ -f "$brief" ] || die "usage: swarm.sh start <lane> <brief.md>"
  [ -e "$wt" ] && die "$wt exists: pick another name, or send that lane back with 'swarm.sh resume'"
  mkdir -p "$LANES/targets/$lane" "$NOTES"
  git -C "$MAIN" worktree add -q -b "$branch" "$wt" master || die "could not create the worktree"
  { cat "$MAIN/.claude/skills/swarm/lane-rules.md"; echo; cat "$brief"; } \
    | sed -e "s|{LANE}|$lane|g" -e "s|{WORKTREE}|$wt|g" -e "s|{BRANCH}|$branch|g" -e "s|{TARGET}|$LANES/targets/$lane|g" -e "s|{NOTES}|$NOTES/$lane.md|g" \
    > "$LANES/$lane-prompt.md"
  echo $$ > "$LANES/$lane.pid"; trap 'rm -f "$LANES/$lane.pid"' EXIT
  date +%s > "$LANES/$lane.started"
  codex exec -C "$wt" -m "$MODEL" -c model_reasoning_effort='"xhigh"' --approve-for-me \
    --add-dir "$LANES/targets" --add-dir "$HOMEDIR/Kiln-data" --add-dir "$HOMEDIR/.cargo" \
    -o "$LANES/$lane-last.md" - < "$LANES/$lane-prompt.md" > "$LANES/$lane.log" 2>&1
  code=$?
  echo "lane $lane ended (exit $code) after $(( ($(date +%s) - $(cat "$LANES/$lane.started")) / 60 )) min; report: $LANES/$lane-last.md"
  git -C "$wt" log --oneline "master..$branch" | head -20
  exit $code ;;
resume)
  # A send-back is a fresh session in the lane's worktree: it reads the lane's notes and last report, then the message.
  msg="${3:-}"; [ -d "$wt" ] && [ -f "$msg" ] || die "usage: swarm.sh resume <lane> <message.md>"
  n=$(ls "$LANES"/$lane-report*.md 2>/dev/null | wc -l); cp "$LANES/$lane-last.md" "$LANES/$lane-report$n.md" 2>/dev/null
  { sed -e "s|{LANE}|$lane|g" -e "s|{WORKTREE}|$wt|g" -e "s|{BRANCH}|$branch|g" -e "s|{TARGET}|$LANES/targets/$lane|g" -e "s|{NOTES}|$NOTES/$lane.md|g" "$MAIN/.claude/skills/swarm/lane-rules.md"
    echo "You are continuing this lane after the coordinator's review. First read your notes file, your original brief ($LANES/$lane-prompt.md, below the rules) and your last report ($LANES/$lane-report$n.md). Then do this:"; echo; cat "$msg"; } > "$LANES/$lane-resume$n.md"
  echo $$ > "$LANES/$lane.pid"; trap 'rm -f "$LANES/$lane.pid"' EXIT
  codex exec -C "$wt" -m "$MODEL" -c model_reasoning_effort='"xhigh"' --approve-for-me     --add-dir "$LANES/targets" --add-dir "$HOMEDIR/Kiln-data" --add-dir "$HOMEDIR/.cargo"     -o "$LANES/$lane-last.md" - < "$LANES/$lane-resume$n.md" > "$LANES/$lane-resume$n.log" 2>&1
  code=$?; echo "lane $lane sent back and ended (exit $code); report: $LANES/$lane-last.md"
  git -C "$wt" log --oneline "master..$branch" | head -20; exit $code ;;
status)
  git -C "$MAIN" worktree list --porcelain | awk '/^worktree /{print $2}' | while read -r w; do
    b=$(git -C "$w" branch --show-current 2>/dev/null); case "$b" in lane-*) ;; *) continue ;; esac
    l=${b#lane-}
    run=idle; [ -f "$LANES/$l.pid" ] && kill -0 "$(cat "$LANES/$l.pid")" 2>/dev/null && run=RUNNING
    gated=no; [ -f "$LANES/$l.gated" ] && [ "$(cat "$LANES/$l.gated")" = "$(git -C "$w" rev-parse 'HEAD^{tree}')" ] && gated=yes
    dirty=$(git -C "$w" status --short | wc -l)
    # Minutes since the lane's newest log grew. A running lane that is silent for 15 or more has stalled.
    newest=$(ls -t "$LANES/$l.log" "$LANES"/$l-resume*.log 2>/dev/null | head -1); quiet=-
    [ -n "$newest" ] && quiet="$(( ($(date +%s) - $(stat -c %Y "$newest")) / 60 ))m"
    printf '%-10s %-7s quiet:%-4s +%s/-%s  gated:%-3s dirty:%s  %s\n' "$l" "$run" "$quiet" \
      "$(git -C "$MAIN" rev-list --count "master..$b")" "$(git -C "$MAIN" rev-list --count "$b..master")" \
      "$gated" "$dirty" "$(git -C "$w" log -1 --format='%cr: %s' | cut -c1-80)"
  done ;;
gate)
  [ -d "$wt" ] || die "no lane $lane"
  [ -z "$(git -C "$wt" status --short)" ] || die "$lane has uncommitted changes"
  git -C "$wt" merge -q --no-edit master || { git -C "$wt" merge --abort; die "master does not merge cleanly into $branch: send it back to the lane"; }
  export CARGO_TARGET_DIR="$LANES/targets/$lane"
  # One gate per lane at a time. Stopping this script from outside can leave its check running and
  # writing the same log, so the check's own pid is recorded and tested before another starts.
  lock="$LANES/$lane.gating"
  if [ -f "$lock" ] && kill -0 "$(cat "$lock")" 2>/dev/null; then
    die "a gate for $lane is still running (bash pid $(cat "$lock")): wait for it, or stop that process tree first"
  fi
  (cd "$wt" && exec bash tools/check.sh > "$LANES/$lane-gate.log" 2>&1) & echo $! > "$lock"
  if wait "$(cat "$lock")"; then rm -f "$lock"
    git -C "$wt" rev-parse 'HEAD^{tree}' > "$LANES/$lane.gated"; echo "GATE PASS $lane $(git -C "$wt" rev-parse --short HEAD)"
  else
    rm -f "$lock" "$LANES/$lane.gated"; echo "GATE FAIL $lane at: $(grep -E '^== ' "$LANES/$lane-gate.log" | tail -1)"
    grep -E 'panicked|FAIL|TRIP|error(\[|:)' "$LANES/$lane-gate.log" | head -8 | cut -c1-220; exit 1
  fi ;;
land)
  [ -d "$wt" ] || die "no lane $lane"
  [ "$(git -C "$MAIN" branch --show-current)" = master ] && [ -z "$(git -C "$MAIN" status --short)" ] || die "the main checkout must be on a clean master"
  git -C "$MAIN" merge-base --is-ancestor master "$branch" || die "$branch does not contain master: run 'swarm.sh gate $lane' again"
  [ -f "$LANES/$lane.gated" ] && [ "$(cat "$LANES/$lane.gated")" = "$(git -C "$wt" rev-parse 'HEAD^{tree}')" ] || die "$branch changed since its gate: run 'swarm.sh gate $lane' again"
  git -C "$MAIN" merge -q --no-ff "$branch" -m "${3:-Merge the $lane lane}" || die "merge failed"
  git -C "$MAIN" diff --quiet "$branch" HEAD || die "master is not the gated tree: stop and look"
  echo "LANDED $lane as $(git -C "$MAIN" rev-parse --short HEAD), identical to the gated tree" ;;
*) sed -n '2,7p' "$0"; exit 2 ;;
esac

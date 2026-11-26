#!/usr/bin/env bash
# The gate: every check in order, stopping at the first failure. Pass it before you say anything works.
#   tools/check.sh          tripwires, Rust tests, format probe, movement, exterior and combat checks
#   tools/check.sh --quick  tripwires and core tests only (needs no Skyrim install)
# The install comes from SKYRIM_DATA, else the default Steam library on E:. Sessions sharing this folder
# each set their own CARGO_TARGET_DIR, so their builds never overwrite each other's.
set -e
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${TEMP:-/tmp}/kiln-target}"
DATA="${SKYRIM_DATA:-E:/SteamLibrary/steamapps/common/Skyrim Special Edition/Data}"

echo "== tripwires"; bash tools/tripwires.sh
echo "== core tests"; bash kiln/build.sh test
[ "${1:-}" = "--quick" ] && { echo "check: quick pass (install checks skipped)"; exit 0; }
echo "== format probe"; bash kiln/build.sh run --release -p kiln-formats --example probe -- "$DATA" 5 -11
echo "== walk test"; bash kiln/build.sh build --release -p kiln-app
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --walk
echo "== road crossing"
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --road-crossing
echo "== the whole road: Riverwood to Honningbrew Meadery and back, three times, through the streaming worker"
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app road_trip::tests::whole_road -- --ignored --nocapture --test-threads=1
echo "== all Tamriel exterior regions"
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --skyrim-audit
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --skyrim-routes
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app stream_edges:: -- --ignored
echo "== installed exterior art and placement checks"
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app world:: -- --ignored --test-threads=1
echo "== body and combat checks"
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --body
echo "check: all pass"

#!/usr/bin/env bash
# The gate: every check in order, stopping at the first failure. Pass it before you say anything works.
#   tools/check.sh              the per-merge gate: tripwires, Rust tests, and every Skyrim SE probe, walk, exterior, magic and combat check
#   tools/check.sh --quick      tripwires and Rust tests only (install-free)
#   tools/check.sh --provinces  only the Morrowind and Oblivion checks, paused out of the per-merge gate (docs/DECISIONS.md)
# SKYRIM_DATA, MORROWIND_DATA and OBLIVION_DATA override the Steam defaults on E:. Sessions sharing this folder
# each set their own CARGO_TARGET_DIR, so their builds never overwrite each other's.
set -e
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${TEMP:-/tmp}/kiln-target}"
DATA="${SKYRIM_DATA:-E:/SteamLibrary/steamapps/common/Skyrim Special Edition/Data}"
MW="${MORROWIND_DATA:-E:/SteamLibrary/steamapps/common/Morrowind/Data Files}"
OB="${OBLIVION_DATA:-E:/SteamLibrary/steamapps/common/Oblivion Remastered/OblivionRemastered/Content/Dev/ObvData/Data}"

provinces() {
  echo "== Morrowind GOTY (Steam), Seyda Neen lighthouse"
  bash kiln/build.sh run --release -p kiln-formats --example tes3_probe -- "$MW"
  MORROWIND_DATA="$MW" bash kiln/build.sh test --release -p kiln-formats tes3::tests::installed_region -- --ignored --nocapture
  "$CARGO_TARGET_DIR/release/kiln-app" --data "$MW" --seyda-neen-walk
  "$CARGO_TARGET_DIR/release/kiln-app" --world morrowind --data "$MW" --check-textures
  echo "== Oblivion Remastered (Steam classic data), Imperial Prison sewer exit"
  bash kiln/build.sh run --release -p kiln-formats --example tes4_probe -- "$OB"
  OBLIVION_DATA="$OB" bash kiln/build.sh test --release -p kiln-formats tes4::tests::installed_sewer_materials -- --ignored --nocapture
  "$CARGO_TARGET_DIR/release/kiln-app" --data "$OB" --imperial-sewer-walk
  "$CARGO_TARGET_DIR/release/kiln-app" --world oblivion --data "$OB" --check-textures
  MORROWIND_DATA="$MW" OBLIVION_DATA="$OB" bash kiln/build.sh test --release -p kiln-app installed_painted_regions -- --ignored --nocapture
}
if [ "${1:-}" = "--provinces" ]; then
  bash kiln/build.sh build --release -p kiln-app; provinces; echo "check: provinces pass"; exit 0
fi

echo "== tripwires"; bash tools/tripwires.sh
echo "== core tests"; bash kiln/build.sh test
[ "${1:-}" = "--quick" ] && { echo "check: quick pass (install checks skipped)"; exit 0; }
echo "== format probe"; bash kiln/build.sh run --release -p kiln-formats --example probe -- "$DATA" 5 -11
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-formats --test installed_meshes -- --ignored --nocapture
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-formats --test installed_mutations -- --ignored --nocapture
echo "== Skyrim SE plugin precedence, expansion placement and light FormIDs"
bash kiln/build.sh run --release -p kiln-formats --example loadorder_probe -- "$DATA"
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-formats --example loadorder_probe -- --ignored --test-threads=1
echo "== quest, loot and sound records across the load order"
bash kiln/build.sh run --release -p kiln-formats --example quest_probe -- "$DATA"
bash kiln/build.sh run --release -p kiln-formats --example loot_probe -- "$DATA"
bash kiln/build.sh run --release -p kiln-formats --example sound_probe -- "$DATA"
echo "== compiled scripts, and which archive or loose file each asset comes from"
bash kiln/build.sh run --release -p kiln-formats --example pex_probe -- "$DATA"
bash kiln/build.sh run --release -p kiln-formats --example asset_probe -- "$DATA"
echo "== Skyrim's own HUD movie and font, and its art painted at five window sizes"
bash kiln/build.sh run --release -p kiln-formats --example swf_probe -- "$DATA"
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app installed_skyrim_hud_fits_every_window -- --ignored
echo "== placed actors and the NPC records they stand on"
bash kiln/build.sh run --release -p kiln-formats --example actor_probe -- "$DATA"
echo "== every script's state functions and every quest stage on the interpreter"
bash kiln/build.sh run --release -p kiln-script --example script_probe -- "$DATA"
echo "== walk test"; bash kiln/build.sh build --release -p kiln-app
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --walk
echo "== Riverwood Trader and Sleeping Giant Inn door and lighting survey"
bash kiln/build.sh run --release -p kiln-formats --example interior_survey -- "$DATA"
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app interiors::avatar:: -- --ignored --test-threads=1
echo "== installed interior lights, GPU radius, shadow and repeatability checks"
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --interior-lights
echo "== enter the Trader, take an item, return and reload in a fresh process"
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --interior-trip
echo "== Riverwood resident packages, civilian body and full scheduled day"
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-formats installed_embry -- --ignored
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app installed_inn_approaches_use_the_doors_xndp_faces -- --ignored
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app installed_embry_ -- --ignored --test-threads=1
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --npc-day
echo "== Whiterun gate to the market, cold city reload and return to Tamriel"
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app sparse_city_tiles_mark_only_their_own_cells_ready -- --ignored --nocapture
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --whiterun-trip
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
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app texture_return:: -- --ignored
echo "== magic: spell records, two-hand casting and physical missiles"
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --magic
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --cast
SKYRIM_DATA="$DATA" bash kiln/build.sh test --release -p kiln-app installed_spell_depth_and_light -- --ignored --nocapture
echo "== body and combat checks"
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --body
"$CARGO_TARGET_DIR/release/kiln-app" --data "$DATA" --gait
echo "check: all pass"

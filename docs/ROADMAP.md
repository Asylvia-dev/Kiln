# From Riverwood to Tamriel

**Walk from Riverwood to Honningbrew Meadery and home in one session.** Cross the village bridge and follow the road from forest to open tundra until Whiterun comes into view. That one journey tests whether the engine can keep the ground solid beneath a sprinting player and preserve the landscape as distant scenery comes within reach.

## What works at either end

The default start is Riverwood at `(5, -11)`. The game begins with a 7 × 7 block there and streams detailed scenery and collision as you walk. Honningbrew at `(7, -5)` lies three cells beyond the starting block's northern edge. The first measured crossing along this road now works with ordinary keyboard input.

| Check on the local Skyrim SE install, 2026-11-25 | Result |
|---|---|
| Road landmarks in the Tamriel worldspace | Riverwood02 `(5, -11)`, RiverwoodBridge `(5, -10)`, RiverwoodPath `(5, -9)`, HonningbrewMeaderyExterior01 `(7, -5)` |
| Format probe centred on Honningbrew | 40 terrain seams matched exactly. The central nine cells yielded 783 references and 184 distinct referenced meshes, all found and parsed. |
| Kiln launched directly at Honningbrew, radius 3 | 49 terrain cells, 2,769 objects placed and 1,439,459 collision triangles. The view includes the buildings, bridge and Whiterun skyline. The loader also reported 14 missing textures across the block. |

To reproduce the destination view from the project root in PowerShell, run `.\play.ps1 --cell 7 -5 --spawn 439 263 --shot shots/world-road-honningbrew.png`. For the reader check, run the existing [format probe](../kiln/formats/examples/probe.rs) with the Skyrim Data directory and arguments `7 -5`. Both are separate starts. Continuous travel is the milestone.

## Three jobs for the world engine

### 1. The first boundary has a repeatable test

From the project root, run `.\play.ps1 --road-crossing`. Six placed cobblestones mark the path from X/Z `(409.588, 416.060)` to `(391.622, 405.482)` metres. The road bends northwest across the edge of cells `(6, -8)` and `(6, -7)`. Walking both ways takes 512 fixed ticks with the current movement defaults.

Two overlapping static blocks agreed to the displayed precision of 0.0001 m throughout the trip. Terrain, cobble contact, feet and water must agree within 0.02 m. The test also probes both sides of the seam one millimetre from the boundary. With the northern row withheld, the first failure was tick 108 at X/Z `(403.343, 409.593)` in `(6, -7)`. With the row present, the player crossed back on tick 413 and reached the starting cobble. Entry ticks are derived from the healthy walk so movement tuning can change the timing.

### 2. Walk across the streamed boundary

Run `.\play.ps1 --road-play` and walk forward along the cobbles. The renderer and collision worker prepare the northern row during the approach. Walking back uses the same published geometry. This passed through ordinary W/S input in the playable window and through a 512-tick measured replay against a direct load. Two eviction-and-return cycles recovered the same road surface, draw counts, collision triangles and tracked GPU bytes. The [exterior test guide](EXTERIORS.md) records the controls, measurements and regional worker commands.

### 3. Walk the whole road

Extend the recorded road from Riverwood's bridge to the meadery door. Use its real bends, decks and road supports as waypoints. Keep the existing short replay as the regression for the first boundary. The regional work can proceed alongside this longer continuous route.

For longer journeys, compare the horizon after walking several regions with a fresh launch at the destination. Near detail follows the player and authored city stand-ins retain fine distant object blocks. The rest of the province backdrop chooses its detail levels around the launch cell. Use the two-way Whiterun approach as a reference when extending that comparison to another city.

**Pass when** three round trips succeed, including a sprint and a quick reversal. Compare matched viewpoints with direct loads, especially at the river and where the Whiterun skyline gives way to detailed buildings. Back at the same stop after warm-up, resident cells, live assets and memory should settle within recorded limits.

**Status, 2026-11-26: the road passes.** The road now runs 55 waypoints from Riverwood's village road over the bridge to the stairs at the meadery door. Three round trips (walk, sprint, a reversal across the first tile seam) replay through the streaming worker in `tools/check.sh`. Every tick and every crossing matches a direct load. Riverwood's residency returns exactly, within recorded memory limits. In the window, all three trips ran with zero held steps. The quietest 4K run kept 99.30% of travel frames within 16.7 ms. Matched views after walking differ from a fresh launch only in backdrop mountains. Open items:

- Riverwood's textures come home at reduced mips.
- Under GPU contention, frame times stretch at the same places, worst at the junction below Whiterun.
- Lanes sharing the GPU contaminated most timings; a clean retake is pending.
- No cold-disk run yet.

The [exterior guide](EXTERIORS.md) has the numbers.

**Ownership.** The world chat starts in [world loading](../kiln/app/src/world.rs), [collision](../kiln/app/src/collision.rs) and a focused route check. The movement chat owns player feel and the existing walk/combat checks. The graphics chat owns GPU uploads, the terrain bake and near/distant transitions. Agree on the incoming and outgoing cell data with those owners before editing shared app startup or renderer code. Leave the next chat the exact command, the last passing waypoint and the first failing observation.

**Performance acceptance.** Record time to first playable frame separately. During the trip log end-to-end frame times at cell crossings, CPU work preparing cells, GPU pass times, upload bytes, process RAM and resident GPU bytes. The existing `KILN_BENCH` is a stationary rendering reference. At 4K on the 4080 SUPER, aim for 99% of travel frames within 16.7 ms and trace every frame over 33.3 ms to a cause. Repeat at 1080p with reduced texture and detail budgets. Record hardware, settings, peak usage and cold versus repeat travel so a faster second run cannot hide a first-visit hitch. Minimum-spec claims wait for an actual lower-end PC run.

## What that road unlocks

**Order, set on 2026-11-26.** Before any of these grows, the engine gets its spine: load order in the game, an actor runtime, one physics world per area, and `main.rs` split into game state and modes. Morrowind, Oblivion and Hammerfell are paused until then (see the [decision log](DECISIONS.md)).

**2026-11-28.** The owner played the result and found the game no further on: most of the spine so far is readers and an interpreter that nothing in the game uses. Proposed, for the owner to confirm: the next work is what they meet on the walk from Riverwood to Whiterun and in the bandit fight, and a reader or the interpreter grows only when one of those needs it. The first such job is a bandit built from his own NPC record, which the actor reader can now supply.

These are proposed milestones. The two small reader experiments can start as soon as the road works, before the save format is settled. Full province work can follow the Skyrim milestones.

| Milestone | First playable proof | What to expand after it passes |
|---|---|---|
| An inhabited Skyrim stop | Passed on 2026-11-26. Walk from the village road into the Riverwood Trader, take the placed Iron Mace, return outside and quit after saving. A fresh process restores the exit marker and re-enters through the same door. The mace stays in inventory and its place inside stays empty. Run `--interior-trip`. Embry follows his installed daily packages, leaves the inn on foot and resumes at the proper spot after a Trader visit or a save. Run `--npc-day`. | Trade with a scheduled resident and persist the exchange. |
| Whiterun through its main gate | The reciprocal gate connects the Tamriel approach to a streamed WhiterunWorld. `--whiterun-trip` walks into the market, saves there, resumes in a fresh process and walks back outside. | The city streets and market stalls are playable. City shops, inhabitants and schedules are future stops. |
| Wider Skyrim coverage | Reader proof passed on 2026-11-26. Update.esm wins the tempering skill multiplier (2 → 1), Dawnguard places Skyrim's cave lamp outside Dimhollow, and Rare Curios resolves Sload Soap at FE00181E on the surveyed install. The road and interior checks in a snowy hold and a dense settlement are still pending. | Load order, expansions and a per-world coverage list for exteriors, interiors, actors and interactions. Add original quest execution later and test a recognizable quest end to end. |
| Morrowind and Oblivion | On 2026-11-26, both textured 5×5 blocks ran in the game window with Kiln's equipped player. Walk past the Seyda Neen lighthouse with `--world morrowind` or approach the Imperial Prison sewer gate with `--world oblivion`. Every central LAND and mesh base texture resolved across 193 and 170 model-bearing placements respectively. Both original grounded walks still run separately. | Grow Vvardenfell and Cyrodiil from these places to a usable door. Track official expansions, scripted behavior, dialogue and original quests separately for each title. |
| Original Hammerfell | Author one settlement gate, a road to a ruin and a return encounter. Build the ground, place a landmark, give an NPC a reason to travel and persist one change on the journey home. | Repeat the authoring process for a second location. Use the time, assets and tools that took to estimate a district, then a province. |

**Library boundaries.** Start with the existing Rust crates. Title-specific records, identifiers, units and archive layouts belong in `kiln-formats`. The app translates them into placed objects, surfaces and destinations and manages their lifetimes. `kiln-core` consumes ground and player inputs at its fixed tick. Use the second real reader to decide which types are shared. Keep source game, worldspace and local identity distinct so two games can each have a `Tamriel` or the same numeric record ID. An authored Hammerfell location should reach the same runtime through its own content source.

The [design](DESIGN.md) carries the feel and visual goals. Update this roadmap when a playable proof passes or reveals a better next step. Record implementation details in the [engine notes](ENGINE.md).

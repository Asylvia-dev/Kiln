# Playing and testing Skyrim's exterior

From the project folder, run `.\play.ps1 --road-play`. You start on the southern cobbles facing the crossing toward Honningbrew. Hold W to cross and S to back up. Click to capture the mouse and steer. Normal Riverwood play uses the same streaming system. A worker prepares nearby scenery and collision while the player moves.

## The whole road: Riverwood to Honningbrew Meadery and back

```powershell
& "C:\Program Files\Git\bin\bash.exe" -c 'bash kiln/build.sh test --release -p kiln-app road_trip::tests::whole_road -- --ignored --nocapture'
.\play.ps1 --road-trip-bench --size 3840 2160
.\play.ps1 --road-trip-views --shot shots/road-trip-views.png
```

The road has 55 waypoints from the installed placements, listed in `kiln/app/src/road_trip.rs`. It starts at Riverwood's three-way road `01CD88` and follows the village ramps to the bridge deck `022469` over the White River. From there it takes the crossroads curve, the placed road surfaces and the painted road down to the cobbles at `(6, -8)`. It continues through the switchbacks to the junction by signpost `0D99F3`, then along the meadery path between the signposts to the dirt stairs `07CE46` at the door `03CF65`. Each waypoint carries a surveyed LAND and support height. Painted-road points sit on the centre of the `dirt02` paint where nothing is placed. `survey_route` in the same file reprints the heights.

Three round trips take 37,511 fixed ticks (10 min 25 s of play) over 3.83 km and cross 84 cell edges. Trip 1 walks both ways. Trip 2 sprints both ways, holding Shift while stamina lasts and pressing again when it is full. Trip 3 walks out with a quick reversal: 20 ticks past the Z 409.6 m edge where the starting block meets its first streamed tile, it turns back across that edge for one second, then carries on. It sprints home.

**The gate**, in `tools/check.sh`, records those inputs on one direct collision load of cells `(4, -12)` to `(9, -4)`, 1,575,786 triangles. It replays them through the game's streaming worker on an offscreen GPU, starting from normal play's 7 × 7 Riverwood block. Before each tick the worker gets every tile it wants, and fades run on simulated time, so a run does not depend on machine speed. On 2026-11-26 it passed in 65–75 s:

- Every tick matched the direct load in feet, LAND, floor, support, water, velocity, grounding and stamina. The largest difference printed as 0.0000 m.
- All 84 crossings matched the direct load's probes on both sides of the edge, 1 mm out, also 0.0000 m.
- The feet stood within 2 cm of their support at 400 of the 403 crossings and waypoint passes. The other three were downhill steps that lifted them less than a step height.
- 85 tiles were published. The Riverwood block retired on each trip out and was reloaded as one 49-cell job on each trip home, prepared 2.0–2.8 s ahead at 118–140 m.
- As a control, a direct load without the meadery rows held the same inputs at tick 5,704, exactly the first step into `(8, -5)`.

Riverwood residency measured before the returning-tile texture upgrade was introduced:

| Stop | Streamed tiles | LAND cells | Collision triangles | Tracked GPU | Working set | Private |
|---|---:|---:|---:|---:|---:|---:|
| Launch | 1 | 49 | 1,245,652 | 3,383.7 MiB | 1,436 MiB | 6,361 MiB |
| Home after trip 1 | 1 | 49 | 1,245,652 | 2,397.8 MiB | 1,471 MiB | 5,709 MiB |
| Home after trip 2 | 1 | 49 | 1,245,652 | 1,996.7 MiB | 1,601 MiB | 5,854 MiB |
| Home after trip 3 | 1 | 49 | 1,245,652 | 1,996.7 MiB | 1,623 MiB | 5,807 MiB |

The recorded limits:

- **Geometry:** tiles, LAND cells, collision triangles, and GPU draw parts and instances return exactly to the first return.
- **Tracked GPU bytes:** they may not grow past the first return, and repeat returns must agree within 1% of it. They must keep at least half of launch and three quarters of the first return. At default budgets repeat returns matched to the byte. With `KILN_GPU_MB=3072` and `KILN_MAX_TEX=2048` the gate also passes: launch 1,823.7 MiB, then 1,308.7, 1,157.4 and 1,154.4 MiB on the three returns.
- **Live memory.** Fence worker retirements, finish newly eligible upgrades and drain GPU writes. All live Rust must stay within 4 MiB of return one on the three-trip route. On longer runs, raw growth across three trips is limited to 4 MiB. The fixed first-return bound remains 4 MiB after accounting for measured Vulkan barrier capacity. Matching GPU residency must reproduce the HAL world resources. After teardown Rust may retain 1 MiB over entry and Windows private commit 384 MiB. Both OS counters are printed at every return.

The lower mip levels in the historical table were chosen against the memory live when each tile arrived. With texture upgrades enabled, a drained return now holds 3,398.2 MiB at the default budget and 1,838.2 MiB at the 3,072 MiB budget with 2K textures.

Set `KILN_ROAD_TRIPS=6`, `12` or `48` to extend the third trip's gait and reversal. The asynchronous worker follows the usual schedule. Set `KILN_ROAD_IDLE_UPLOADS=1` for the diagnostic with at most two paced streaming submissions outstanding and the original 4 MiB total-heap bound at every return. Run the test in its own process with `--nocapture --test-threads=1`. From return seven, adjacent three-return means outside measured barriers may grow by at most 1 MiB. From return 30, compare the three-return mean outside measured barriers with the fixed mean at returns 25-27, also within 1 MiB.

The test-only `KILN_ROAD_LEAK` controls retain real allocations. Use `heap2` or `heap3` for 2 or 3 MiB per trip, `late2` to start after return six, or `heap64k` for slow drift. `gpu` retains a raw buffer and texture, `barrier` imitates retained encoder scratch, and `orphan` leaves 2 MiB allocated across fixture teardown.

### Travel timing

The bench replays the same inputs in the game window at 60 Hz ticks, AutoVsync, on the Core i9-13900K, RTX 4080 SUPER and 64 GiB with warm filesystem caches. Any held step fails it. Every run below finished all 37,511 ticks with zero held steps and a 0.0000 m largest difference from the direct load. "Taken alone" was not possible this session. The other two lanes ran their own renderers on the same GPU, sometimes under other executable names. A sampler every 15 s recorded them, and the column says how often. Desktop applications also held about 2 GB and 30% of the GPU at idle.

| Run | First present | p50 | p95 | p99 | Worst | Within 16.7 ms | Over 33.3 ms | Peak tracked GPU | Peak working set | Other Kiln renderers seen |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 4K, run 3 (quietest) | 6.09 s | 10.20 ms | 13.20 ms | 15.81 ms | 273.32 ms | 99.30% | 3 | 4,376 MiB | 7,163 MiB | 3 of 42 samples |
| 4K, run 1 | 6.15 s | 11.29 ms | 18.04 ms | 25.10 ms | 200.80 ms | 92.88% | 108 | 4,376 MiB | 7,172 MiB | not sampled; renderers seen before and after |
| 4K, run 2 | 6.01 s | 11.49 ms | 23.10 ms | 37.70 ms | 430.70 ms | 86.64% | 848 | 4,376 MiB | 7,164 MiB | not sampled |
| 1080p | 6.09 s | 9.68 ms | 14.97 ms | 20.25 ms | 41.89 ms | 97.21% | 34 | 4,376 MiB | 7,162 MiB | 8 of 42 samples |
| 1080p, `KILN_GPU_MB=3072`, `KILN_MAX_TEX=2048` (contaminated, not a usable result) | 5.44 s | 10.10 ms | 14.10 ms | 40.80 ms | 685.33 ms | 97.42% | 589 | 2,241 MiB | 4,083 MiB | 31 of 45 samples |

The quietest 4K run meets the 99% aim.

- **Crossings:** the 84 crossings (ticks within 30 of each) measured p99 15.41 ms and worst 27.94 ms, with none over 33.3 ms.
- **First and repeat visits at the same gait:** leg 1 (first walk out) measured p50 10.25 and p99 16.62 ms. Leg 5 (walk out, repeat) measured 10.32 and 15.62 ms. The sprint legs measured p99 14.57–16.04 ms.
- **Worker:** 84 tiles took 61.5 s of CPU preparation in all, the slowest 2.52 s, which was the Riverwood block. Uploads totalled 5,869 MiB and the largest tile was 427 MiB. The reduced-budget 1080p run uploaded 1,986 MiB.
- **GPU passes:** the travel profile averaged 8.89 ms and its slowest sampled frame took 11.58 ms.
- **First present** includes opening the install, recording the road on the direct load (0.47 s) and loading the 7 × 7 block with the province backdrop (3.5 s).

Cold versus repeat here means first visit versus repeat visit within one process, with the OS file cache already warm. A cold-disk run needs a reboot and has not been measured.

Every frame over 33.3 ms traced to one of three causes:

- **Run 3's three frames,** at 74, 258 and 273 ms, all fell about 10 s into the run, near X/Z (330–336, 617–623). The time was lost before the redraw handler ran. That interval also covers work after the previous present, such as the window title update. Update took 3.5–5.2 ms and draw+submit about 11 ms. The sampler saw no other Kiln process until about 45 s in, and the pattern did not repeat in the other four runs. Cause unknown.
- **Contention (observed in the sampled runs, inferred for runs 1 and 2).** Slow frames waited in surface acquire or in draw+submit, or the sampled GPU passes themselves stretched. One G-buffer sample took 162.8 ms against a 4.7 ms mean. The clusters moved between runs.
- **Places where contention bites.** In contended runs, draw+submit clusters of 18–46 ms recur at the same places at both resolutions, worst at the junction by signpost `0D99F3`, X/Z (470–490, 240–290). In the quiet run the same stretch measured p99 15.1 ms and worst 23.6 ms over 6,421 frames, with none over 33.3 ms. So the cost there appears only under contention. Whether it comes from GPU back-pressure or CPU time is not settled; the GPU samples every 1,024 frames miss the slow frames. Eight slow frames across the runs contained a tile publication, each taking 0.01 ms.

`KILN_FRAME_LOG=<file.csv>` writes one row per present for offline cuts.

### Walked views against fresh launches

`--road-trip-views` walks the first two round trips through the worker, then photographs three cameras: the Whiterun skyline from the meadery path, and the White River from the bridge on each way home. It then launches fresh at each camera's cell with radius 3 and photographs the same camera. Fresh launches put the meadery camera in `(7, -5)` and the bridge cameras in `(5, -10)`. The image has one row per view, with columns for walked, fresh launch and changed blocks. A block counts as changed when its 8 × 8 pixels' mean RGB moves by more than six display levels.

- **Skyline:** at 1280 × 720, 1.49% of blocks changed: 2.76% of the upper half and 0.22% of the lower. The changes are the snowy peaks to the north-east. The province backdrop chooses its detail levels around the launch cell, so a player who walked from Riverwood sees a different silhouette there than one launched at the meadery. Whiterun's walls, towers and Dragonsreach match.
- **River after the first return:** 0.00% of blocks changed. The walked state held 3,196 MiB tracked with five tiles resident; the fresh launch held 3,325 MiB.
- **River after the repeat return:** also 0.00%, at 2,934 MiB walked. The reduced mips Riverwood reloads with do not reach the screen at 720p from this camera. A 4K comparison close to the village's own surfaces has not been made.

[Walked and fresh views](../shots/road-trip-views.png)

## Walking up to Whiterun

```powershell
.\play.ps1 --whiterun-play
.\play.ps1 --whiterun-view --size 1920 1080 --shot shots/whiterun-view.png
.\play.ps1 --whiterun-check --shot shots/whiterun-approach.png
.\play.ps1 --whiterun-bench --size 3840 2160
```

The playable start is on the cobbles above Honningbrew, facing Dragonsreach. The image check visits two fixed viewpoints on this approach. At each it deliberately publishes and retires a real tile, holds lighting and wind fixed, and measures consecutive frames. The output shows the prior view, the first frame after the change, and the views 200 and 667 ms later. A second image ending in `-travel.png` follows the normal worker over 97.3 m of road out and back. The windowed benchmark replays walking inputs over the same gate corridor and compares the player's contacts with a direct load.

### Through the main gate

Follow the approach to the wooden double doors, face them within two metres and press E. Inside, the street rises past the smithy into the market. E at the same gate takes you back outside. F5 saves your position and heading, including which side of the wall you are on. F9 loads it. To start the game there after quitting, run `.\play.ps1 --load "$env:USERPROFILE\Kiln-data\saves\quicksave.kiln"`.

Run `--whiterun-trip --shot shots/whiterun-plains.png` to photograph the Plains District and the market twice, after walking in and after restarting in the city. The proof uses isolated save slots. The six-digit IDs below are local to Skyrim.esm.

| Installed record | Survey |
|---|---|
| Tamriel to WhiterunWorld | In WRLD `00003C`, persistent door `01B1F1` links to `01B1F3` in WRLD `01A26F`. Its XTEL places the player at (19516.027, −7428.370, −3639.560) game units facing east. |
| WhiterunWorld to Tamriel | The reverse XTEL places the player at (19243.535, −7427.343, −3595.405) facing west. This is the city's only reciprocal exterior gate. |
| Spatial records | 113 grid cells plus one persistent cell, 1,251 temporary REFRs and 478 persistent REFRs. The destination of the walk is WhiterunMarketplaceMarker `02BE1B`. |
| Landscape | Seven local LAND records and 106 inherited grids. Twelve of the 137 shared edges differ in the raw records by up to 1,056 game units. The loader uses the child’s sculpted boundary heights for both sides. |
| Water and sky | Parent `00003C`, parent-use flags `007F`, world flags `89`. The inherited water default is −14,000 game units. Cells (8, −4) and (9, −2) set −5,050. The city uses exterior daylight and the Tamriel horizon. Its world flags suppress grass and distant water. |

The walk checks foot support in both directions, crosses beyond the launch tile, and pushes into the closed gate for 180 simulation ticks. The cold reader verifies the pose bits saved at the market, the collision depth of stall `05B2E4`, and 36 grounded idle ticks. It walks back out, checks the Tamriel worker, and uses F9 across the two worldspaces in both directions. The log includes process working set, private commit, peak working set and tracked GPU bytes at the market and outside.

The writer starts with a 3 × 3 tile and crosses onto a streamed tile before it saves. The reader uses the ordinary `--load` default, which opened 7 × 7 cells at the market on this install. In the matched 1600 × 900 captures, every RGB channel agreed exactly in the Dragonsreach view and within one display level in the market view.

| Screenshot run, MiB | Working set | Private commit | Peak working set in process | Tracked GPU |
|---|---:|---:|---:|---:|
| Walked into the market | 1,592 | 5,108 | 4,588 | 2,442 |
| Fresh process at the market | 1,571 | 4,725 | 4,373 | 2,095 |
| Same reader back outside | 1,686 | 5,972 | 6,408 | 2,879 |

Fully covered neighbourhoods use ordinary exterior tiles. Along the city's irregular boundary, a partially covered block streams individual cells. A missing city cell leaves the parent's distant objects and terrain visible when looking out over the walls.

Reproduce the read-only survey with `bash kiln/build.sh run --release -p kiln-formats --example whiterun_survey -- "$SKYRIM_DATA"` in Git Bash, with `SKYRIM_DATA` set to the install’s Data directory.

### Honningbrew valley and city detail

`--whiterun-view` waits for the normal streamer at each camera and captures, at the requested resolution, the overlook, river road and eastern wall from player height, the road ahead toward the gate (`-road`), the farm from the wall walk (`-wall`) and open tundra (`-tundra`). With `KILN_BENCH=N` it also prints GPU pass times at each view. For a still with the sword and the ordinary first-person camera, pass `--frames 1400 --shot shots/whiterun-first-person.png` to `--whiterun-play`. The fourth comparison camera looks out across the farm from the wall, using `--cell 7 -1 --radius 1 --cam 442 -25 48 -152 -4`. [Four matched views](../shots/whiterun-compare.html) · [First-person capture](../shots/whiterun-first-person.png)

The installed Tamriel backdrop contains 76,912 additional road, fence, rock and plant placements and 40,094 grass groups. Its material controls and tiled textures take 44 MiB. Of 40,837 visible distant trees, 40,754 have a matching source tree for the middle distance. The renderer also pairs seven Whiterun exterior stand-ins with ten child-world placements. The largest assembly, Dragonsreach, uses 27,578 triangles through the approach. The exterior's original 1,328 triangles still supply collision.

With the new materials, trees and clouds enabled, the largest measured one-frame change on tile arrival or retirement was 0.43% of the river skyline band and 0.11% of the gate band. Both measured landmark patches stayed below the pixel-change threshold on every transition frame. Removing each incoming tile restored the original view. All 99 regional two-way collision routes passed, and the [province atlas](../shots/valley-province.png) samples a separate 3 × 3 neighborhood per region. The sparse outer map edges and angular mountain silhouettes are visible in that atlas.

Windowed measurements below use warm filesystem caches, the same RTX 4080 SUPER and the ordinary streamed release renderer. The previous-build gate replay used identical inputs. The 1080p run used a 3,072 MiB configuration and a 2,048-pixel texture cap on the same card. Tracked scene bytes exclude frame targets and driver allocations.

| Route and resolution | Median | p99 | Worst | Peak tracked scene |
|---|---:|---:|---:|---:|
| Previous build, Whiterun gate, 4K | 6.51 ms | 8.87 ms | 12.77 ms | 3,722 MiB |
| Whiterun gate, 4K | 9.49 ms | 12.08 ms | 16.92 ms | 3,841 MiB |
| Honningbrew crossing, 4K | 10.03 ms | 13.66 ms | 15.99 ms | 3,095 MiB |
| Riverwood region (0, −1), 4K | 9.36 ms | 14.20 ms | 16.99 ms | 4,178 MiB |
| Whiterun gate, budgeted 1080p | 9.94 ms | 12.29 ms | 25.69 ms | 1,865 MiB |

Each round trip matched the directly loaded collision and recorded zero blocked movement steps. On the gate route, time to first present rose from 3.51 to 4.43 seconds. A separate 4K gate run during other GPU activity measured 23.92 ms at p99 before the renderer began clipping fully hidden branches ahead of rasterization. That optimization produced zero differing RGB pixels at all three fixed cameras.

On the local base-game install, the former and revised renderers produced these peak one-frame changes. The percentage counts 8 × 8 pixel blocks whose average RGB changes by more than six display levels. The gate patch is 80 × 48 pixels. A single frame changing over 5% of the wider band or 15% of the landmark patch fails the check.

| View | Old arrival | Revised arrival | Old retreat | Revised retreat |
|---|---:|---:|---:|---:|
| River and city band | 31.79% | 1.30% | 37.72% | 2.12% |
| Roadside band near the west gate | 7.07% | 0.87% | 8.04% | 0.76% |
| West gate patch | 26.67% | 0.00% | 30.00% | 0.00% |

At 667 ms the river view differed from a directly uploaded tile in 0.27% of measured blocks. The gate view and both retired views matched their references at the same threshold. Before the tile arrives, 82% of the revised gate patch matches its near view, up from 52%. Each comparison uses the same lighting within its build. The older captures predate the independent change to valley fog. [Gate comparison](../shots/whiterun-gate-comparison.png) · [Recorded walk](../shots/whiterun-after-travel.png)

The architecture pass found 437 exterior placements with qualifying size and no authored distant art. They share 148 installed models, about 25.3 MiB of geometry and 1.9 MiB of diffuse mips capped at 128 pixels. Four blocks containing authored city stand-ins keep their finest distant object geometry even from a western Skyrim start. At coarser LODs other blocks can lack per-cell triangle ownership. The measured image coverage above is specific to the Whiterun approach.

### Frame times and memory on the approach

These release runs used the local RTX 4080 SUPER, AutoVsync and Steam Skyrim SE installation. Each process started with the western tile absent and the OS filesystem cache warm. The original renderer and revised gate renderer replayed identical 1,094-tick player inputs and kept presenting for one second after the return. At 3840 × 2160 the west gate tile finished 16.5 m ahead of the player. Its worker took 1.87 s, publication took 0.01 ms, and the frame containing publication took 7.39 ms. The subsequent second also peaked at 7.39 ms. The measured crossings out and back peaked at 9.18 and 8.25 ms. Collision matched the direct load throughout.

| Gate approach at 4K | First frame | Median frame | p99 frame | Worst frame | Frames over 33.3 ms | Tracked scene at finish | Peak process working set |
|---|---:|---:|---:|---:|---:|---:|---:|
| Previous renderer | 2.87 s | 6.39 ms | 8.10 ms | 9.77 ms | 0 | 3,642 MiB | 4,104 MiB |
| Revised renderer | 3.38 s | 6.49 ms | 8.48 ms | 11.78 ms | 0 | 3,676 MiB | 4,166 MiB |

The revised gate run peaked at 3,676 MiB of tracked scene resources, including the time both representations were present. Render targets and driver allocations add to that figure. A separate 4K replay of the original Honningbrew cobbles finished all 512 ticks with a p99 of 11.76 ms and a maximum of 14.21 ms. Its wider prefetch area held 2,931 MiB at finish, up from 2,422 MiB on the earlier build.

The same gate at 1920 × 1080 with `KILN_GPU_MB=3072` and `KILN_MAX_TEX=2048` measured 7.42 ms p99, 9.15 ms worst and 1,700 MiB peak tracked scene resources. The 4K regional route `--region-bench 0 -1` measured 10.17 ms p99 and 12.14 ms worst. All four final replays had zero held steps and zero intervals over 33.3 ms. An earlier build showed a 48.25 ms road frame in draw submission and three 34.94–37.51 ms intervals on the budgeted gate run dominated by surface acquisition. None coincided with a tile publish. Frame pacing on another GPU or a cold disk still needs a separate measurement.

## The original Honningbrew road measurement

```powershell
.\play.ps1 --road-crossing
.\play.ps1 --road-bench --size 3840 2160
.\play.ps1 --road-bench-static --size 3840 2160
```

The first command is the fast headless control. It also deliberately withholds the northern LAND and checks that the walk detects it. The other two open the normal game window, replay the same fixed inputs and compare the player's feet, terrain, raised cobble contacts and water against a direct load. The streamed run starts without the destination. The control prepares it before the first frame. Add `--shot shots/road-north.png` to either benchmark for the same north-side camera after timing finishes.

Release build on 2026-11-25, Core i9-13900K, RTX 4080 SUPER, 64 GiB system memory, local Skyrim SE install and local material overrides. Each row is a separate process with warm filesystem caches and AutoVsync. The window clock measures elapsed time between successful presents, including any waiting to acquire the next image. The first present is measured separately from process entry and excludes the Cargo build. Startup and the final screenshot are outside the travel percentiles.

| Resolution and loading | Present intervals | p50 | p95 | p99 | Worst | Over 33.3 ms | First present | Peak process working set |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 3840 × 2160, streamed | 1,315 | 7.68 ms | 8.90 ms | 9.32 ms | 11.35 ms | 0 | 2.80 s | 4,196 MiB |
| 3840 × 2160, preloaded | 1,258 | 7.71 ms | 8.68 ms | 9.11 ms | 9.73 ms | 0 | 4.06 s | 4,194 MiB |
| 1920 × 1080, streamed | 2,612 | 3.54 ms | 4.65 ms | 5.16 ms | 6.58 ms | 0 | 2.76 s | 4,194 MiB |
| 1920 × 1080, preloaded | 2,535 | 3.60 ms | 4.71 ms | 5.28 ms | 6.88 ms | 0 | 4.09 s | 4,195 MiB |
| 1920 × 1080, streamed with a 3,072 MiB budget and 2K texture cap | 2,678 | 3.52 ms | 4.50 ms | 4.82 ms | 6.47 ms | 0 | 2.33 s | 2,233 MiB |

All five runs completed 512 movement ticks. The player crossed north at tick 108 and back at tick 413. There were zero held steps and the largest contact difference printed as 0.0000 m. At 4K the worker prepared the new tile in 1.41 s, uploaded 323 MiB and published it at tick 85 in 0.02 ms. The worst interval within half a second of the outbound crossing was 8.76 ms, and 9.50 ms on the return. Across 42 GPU timestamp samples, render passes averaged 7.02 ms and the slowest sample took 8.56 ms.

The default road run held 2,422 MiB in tracked GPU scene resources. Setting `KILN_GPU_MB=3072` and `KILN_MAX_TEX=2048` reduced this to 1,374 MiB on the same card. Driver allocations and frame targets have additional costs. A lower-end card and cold disk still need their own measurements. The ordinary road-play window also crossed both ways with W/S input.

## One region per worker

Use the two signed region coordinates printed by the audit or shown beneath a picture in the [local region atlas](../shots/skyrim-regions.png). A region owns 12 × 12 exterior cell slots, starting at `(12 × RX, 12 × RY)`. The loader derives its work from the installed LAND records. Each audit worker holds one collision neighborhood at a time and there are at most three in parallel. The visual sweep uses a single GPU and evicts the previous detailed neighborhood.

| Worker job | All regions | One region, using the Riverwood area as an example |
|---|---|---|
| Compare collision terrain and shared edges with the install | `.\play.ps1 --skyrim-audit` | `.\play.ps1 --region-check 0 -1` |
| Record a route and replay it across a collision tile in both directions | `.\play.ps1 --skyrim-routes` | `.\play.ps1 --region-route 0 -1` |
| Render representative neighborhoods | `.\play.ps1 --skyrim-views` | `.\play.ps1 --region-view 0 -1` |
| Play the region's verified route from its starting position | | `.\play.ps1 --region-play 0 -1` |
| Profile the same crossing in the actual game window | | `.\play.ps1 --region-bench 0 -1 --size 1920 1080` |
| Profile its preloaded control | | `.\play.ps1 --region-bench-static 0 -1 --size 1920 1080` |

For a regional repair, pick one coordinate and keep the first failing cell, route tick or image. Run the single-region command during the fix. The cell on the west or south side owns its shared edge, including an edge on the region boundary. Rerun the neighboring region when a change affects its view or contacts. Return the exact command, result and remaining defect. Run timed windows serially on a machine so workers competing for the same GPU cannot distort the result.

The full `tools/check.sh` gate includes the province collision audit, regional CPU round trips and origin/sprint tests. For the longer GPU eviction regression, run `kiln/build.sh test --release -p kiln-app repeated_exterior_residency -- --ignored --nocapture --test-threads=1` from Git Bash.

### Two regional timing checks

The preloaded control uses the live scheduler's interest radius along the recorded route. It loads side tiles too, so a crossing near a corner has the same detailed scenery available as the completed streamed run.

| Region and resolution | Streamed p99 / worst | Preloaded p99 / worst | Movement |
|---|---|---|---|
| `(0, −1)`, 4K, land west of Honningbrew | 9.82 / 11.94 ms | 9.94 / 74.40 ms | 1,279 ticks, east at 606 and back at 680 |
| `(5, 4)`, 1080p, northeastern open sea | 2.40 / 3.93 ms | 2.05 / 3.43 ms | 2,309 ticks, north at 1,095 and back at 1,222 |

All four replays matched their reference with zero held steps. Both regions also crossed out and back using ordinary W/S input. The land route brought three new detailed tiles into view and ended at 4,225 MiB of tracked GPU scene resources in both modes. Its preloaded control had two early long intervals, 74.40 and 67.07 ms on frames 5 and 6, before any crossing. No tile was published on those frames. The first GPU sample took 65.34 ms, including 52.09 ms in the G-buffer and 10.47 ms in shadows. Neither crossing window exceeded 33.3 ms. The exact driver-level cause of those startup frames is unresolved.

A repeat with per-frame CPU timestamps reproduced a 41.39 ms sixth frame. Acquiring the next surface image took 30.49 ms and drawing/submitting took 9.45 ms. Tile publication took 0.00 ms. The original cobbled road also repeated at 4K with a 9.32 ms p99 and a 9.84 ms worst interval. Slow-frame logs now include redraw delay, simulation and streaming, surface acquisition, draw submission and presentation.

## Province coverage

The local base-game Tamriel worldspace spans authored LAND coordinates X −57 through 61 and Y −43 through 50. It occupies all 99 regions in the rectangle RX −5 through 5, RY −4 through 4.

- **Terrain and collision.** All 11,186 cells matched their source height grids. Five points in each cell exercised terrain, floor and water. The 54,004 samples on walkable slopes also had a supporting triangle. The audit checked 22,159 shared edges, each at 33 vertices. It found zero engine mismatches and 49 height discontinuities present in the installed LAND. The largest measured 1.37161 m between cells `(31, 42)` and `(32, 42)`. Reproduce it with `--region-check 2 3`.
- **Movement.** All 99 regions passed one real two-way CPU replay apiece, totalling 151,991 fixed ticks. There were 68 dry walks, four wades, 21 swims and six mixed routes. Each checks the held step with the destination absent, then compares movement and contacts against a direct load covering exactly the same two tiles. The largest difference printed as 0.0000 m. The regional sampler chooses a traversable crossing. Difficult roads, bridges and other individual landmarks still benefit from named regressions like the Honningbrew cobbles.
- **Scenery.** The 3520 × 1764 atlas contains one full-detail 3 × 3 neighborhood per region viewed through the game renderer, displayed as 320 × 180 images. It contains 71 dry and 28 above-water cameras. Tracked GPU scene resources ranged from 375 to 2,411 MiB and ended at 375 MiB after 98 evictions. Use `--region-view RX RY` to render a selected sample at 1600 × 900. The far north includes open sea. Sparse landscape and angular distant terrain are visible near some outer edges.
- **Ownership and eviction.** The reference index check found 250,830 distinct exterior reference identities, including 14,643 persistent references. In the repeated-residency test a pending load lost interest, the player position moved outside authored LAND, and the stream returned home twice. Under the revised prefetch policy both returns restored the same five tiles, 1,054,034 collision triangles, 3,031,431,164 tracked GPU bytes (2,845,513,552 before reduced tiles were restored to full texture quality) and the raised road support at −13.4531 m. Separate installed-data tests crossed the four-tile corner at the world origin on both diagonals and held a 9.45 m/s sprint safely at an unloaded edge for 60 retries.

This coverage is for the exterior Tamriel worldspace in `Skyrim.esm`. Interior doors, separate city worldspaces, later plugin overrides, expansions, quests and NPC schedules are subsequent milestones in the [world roadmap](ROADMAP.md).

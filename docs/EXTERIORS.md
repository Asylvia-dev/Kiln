# Playing and testing Skyrim's exterior

From the project folder, run `.\play.ps1 --road-play`. You start on the southern cobbles facing the crossing toward Honningbrew. Hold W to cross and S to back up. Click to capture the mouse and steer. Normal Riverwood play uses the same streaming system. A worker prepares nearby scenery and collision while the player moves.

## Walking up to Whiterun

```powershell
.\play.ps1 --whiterun-play
.\play.ps1 --whiterun-view --size 1920 1080 --shot shots/whiterun-view.png
.\play.ps1 --whiterun-check --shot shots/whiterun-approach.png
.\play.ps1 --whiterun-bench --size 3840 2160
```

The playable start is on the cobbles above Honningbrew, facing Dragonsreach. The image check visits two fixed viewpoints on this approach. At each it deliberately publishes and retires a real tile, holds lighting and wind fixed, and measures consecutive frames. The output shows the prior view, the first frame after the change, and the views 200 and 667 ms later. A second image ending in `-travel.png` follows the normal worker over 97.3 m of road out and back. The windowed benchmark replays walking inputs over the same gate corridor and compares the player's contacts with a direct load.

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

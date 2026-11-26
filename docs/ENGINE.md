# Kiln — engine design

A native Rust engine that runs the player's own Skyrim Special Edition install with new movement, combat, physics and AI.

## Layout

```
kiln/
  formats/   readers for the install's files (read-only, no game data in the repo)
    bsa.rs     archives v104/v105: index by path, LZ4-frame / zlib decompression, seek-read
    esm.rs     plugins: records, groups, subrecords; index of models, worldspaces, cells, water
    nif.rs     meshes (20.2.0.7 / BS 100): node tree, BSTriShape, skinned SSE geometry, NiTriShape
    dds.rs     texture headers; BC1-7 data goes to the GPU untouched
    examples/  probe (format checks vs the install), nifinfo, water
  core/      shared simulation: movement (generic over any Ground), creatures, combat, tunables
  app/       the game: world loading, collision, renderer (wgpu), window (winit), controller
  build.sh   short build dir, GNU tools on PATH, locked dependencies
play.ps1     checks the incremental release build, then runs it from the project root
tools/tripwires.sh
```

## Skyrim SE plugin resolution

The read-only `loadorder` module discovers the installed implicit masters, then game-root `Skyrim.ccc` entries, then active entries in the player's `plugins.txt`. Master flags and file extensions determine the master tier. A master can pull a later dependency forward. Full plugins receive slots 00–FD and light plugins FE:000–FFF in independent sequences. Conflict precedence follows the resulting list. [libloadorder ordering](https://github.com/Ortham/libloadorder/blob/master/doc/src/load_order_mechanisms.md), [plugin types](https://github.com/Ortham/libloadorder/blob/master/doc/src/plugin_types.md), [Skyrim.ccc discovery](https://github.com/Ortham/libloadorder/blob/master/src/game_settings.rs).

`loadorder_probe <Data>` prints headers and both file-local and resolved IDs. It walks one plugin at a time and retains only requested histories, including each version's supplying file and enclosing WRLD and CELL. On disk, the high byte selects a MAST entry or self. Light owners use a 12-bit object number. HEDR 1.71 supports the extended low range. The ordinary app still opens its single Skyrim master. [xEdit FormID examples](https://tes5edit.github.io/docs/8-managing-mod-files.html), [xEdit on low object IDs](https://github.com/TES5Edit/TES5Edit/issues/1427).

The installed probe pins the ten-plugin Steam profile. Its three light slots are Survival Mode (FE:000), Rare Curios (FE:001) and the Resource Pack (FE:002). This agrees with the order of the installed entries in both `Skyrim.ccc` and Wrye Bash's independent SE list. A different official content selection can give an ingredient a different global number. [Wrye Bash Skyrim SE order](https://github.com/wrye-bash/wrye-bash/blob/dev/Mopy/bash/game/skyrimse/__init__.py#L321-L400).

## Riverwood resident and game time

Embry (NPC_ 03550B, placed ACHR 03550C) is a male Nord in outfit 0B0108. The reader follows his race skeleton, outfit armor add-ons, FaceGen mesh and PKID list in Skyrim.esm. PSDT supplies hour, minute and duration in minutes. PKCU names the template. UNAM indexes its input values, PLDT/PTDA resolve locations and targets, and PNAM identifies the template procedures. His exterior marker's IDLM links to the installed civilian sway. Furniture and ownership checks distinguish usable seats from nearby beds. Breakfast uses the installed seated eating pose and right-hand bread. The evening chair and morning bench use their enabled NIF seat transforms. Sitting, getting up and materializing after a cell change all use time since arrival and time to the next package. [xEdit Skyrim definitions](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas), [NIF furniture slots](https://github.com/niftools/nifxml/blob/develop/nif.xml)

| Package start | Installed package | Destination |
|---|---|---|
| 00:00 | 08AFC3 Sleep | Editor location in the Sleeping Giant Inn |
| 07:00 | 08AFC5 Eat | EmbryEatMarker 08AFC4 and nearby bench 09DCE5 |
| 08:00 | 08B827 Sandbox | EmbrySandboxMarker 08B823 and outdoor DrunkIdleMarker 08B82F |
| 17:00 | 08AFC2 Sandbox | Sleeping Giant Inn, chair 09DCF9 |
| Any hour | 035535 Patrol | Exterior reference 08B829. Higher-priority packages cover every minute. |

Skyrim.esm's GLOB 0000003A (TimeScale, FLTV 20.0) gives 180 fixed ticks per game minute. `--start-hour 0..23` sets the initial hour and `--clock` shows HH:MM in play. The schedule in kiln-core resolves overlapping packages and samples cumulative 3D walking distance by absolute tick. Separate inn and Tamriel meshes share only the reciprocal door transition. Departure uses the source NAVM door triangle and arrival uses XTEL. Within 48 metres in the same place the civilian skeleton animates and the pose drives 18 physical capsules. Away from the player the tick advances without stepping that body. The optional v1 resident record saves the placed actor, package and tick. An F9 reload can resume between two path points.

`--npc-day --shot shots/npc-day.png` checks every tick of two rebuilt days, walks into and out of the Trader using the ordinary activation handler, and reloads a private save partway through the morning journey. It also writes the inn view beside the exterior shot.

## Riverwood interiors and saves

The Trader has two reciprocal exterior doors and the Sleeping Giant Inn has one. The app resolves each pair from Skyrim.esm. Each source REFR's XTEL supplies the other door, the arrival position in the destination cell, and a clockwise heading in radians. Interior scenes draw the CELL's enabled references and build collision from the same placed meshes. Entering joins the exterior worker and retires its draw and collision blocks. Returning starts a new block at the authored exit and reuses the open install index.

The deferred light pass takes the resolved XCLL/LTMP ambient RGB, directional RGB, direction and fade. Both rooms inherit colours from FarmLightingTemplate, with a local directional fade of zero. Placed light sources, animated fire and lighting quality are still open work.

E picks the nearest eligible visible triangle within two metres of the eye. Pickup removes the exact instance from the draw batches, collision and activation targets. English FULL strings name the item. I browses the carried stacks. F5 and F9 write and restore `%USERPROFILE%\Kiln-data\saves\quicksave.kiln`. `--load <file>` also restores a save at launch. Each v1 stack records its original placement, base and quantity. The app verifies these against the installed master before applying a load. Pose uses render-space metres and camera yaw in radians.

`--interior-trip --shot shots/interiors-trader.png` walks from Riverwood's road, takes the Trader's Iron Mace, returns to Tamriel and saves. The writer exits before a fresh reader starts with `--load`. The reader checks the outdoor pose and re-enters the room to check inventory and world geometry. Matched GPU captures check that the mace disappears from view. F5 and F9 exercise an isolated slot. A third process starts directly in the saved room, holds its footing and walks back outside. Passing gate runs clean up their own saves. The screenshot command retains the outdoor save for play.

WhiterunWorld uses the same door transition. Its exterior source shares the plugin, archives, index and decoded textures with Tamriel. The stream holds its own worldspace's LAND ownership and persistent-reference groups. The city draws the parent's distant scenery and its own placed objects, inherits default water, and honors its local water heights and flags for grass and distant water. The avatar remains equipped as the scene changes. A cold v1 load selects the saved WRLD before constructing collision, the worker and the avatar.

## Installed TES3 and TES4 exterior checks

The `tes3` and `tes4` modules in `kiln-formats` read the Steam base masters and matching mesh archives. The two probe examples print the edition, data directory, plugin, archive, placement, face counts and seam measurements. The full `tools/check.sh` uses `MORROWIND_DATA` and `OBLIVION_DATA` for alternate installs. Pass each probe its title's data directory.

| App check | Asset source and landmark | Decoded neighbourhood |
|---|---|---|
| `--seyda-neen-walk` | Steam Morrowind GOTY, `Data Files/Morrowind.esm` and `Morrowind.bsa`. Vvardenfell cell (−2, −10), lighthouse FRMR `0001BD6A`. | Nine 65×65 LANDs, 1,551 placements, 1,980 visible triangles and 432 beneath the NIF 4.0.0.2 `RootCollisionNode`. |
| `--imperial-sewer-walk` | Steam Oblivion Remastered, `Content/Dev/ObvData/Data/Oblivion.esm` and `Oblivion - Meshes.bsa`. Tamriel cell (11, 20), Imperial Prison sewer exit REFR `00181CBA`. | Nine 33×33 LANDs, 821 local and seven persistent REFR placements, 362 visible triangles and 100 authored collision triangles. The NIF 20.0.0.4 MOPP tree points to a static `bhkNiTriStripsShape`. |

Both use 128-unit LAND sample spacing. Cells span 8,192 units in Morrowind and 4,096 in Oblivion. The app triangulates alternating grid diagonals, applies the reference transform to object-local NIF geometry, and converts to metres for the existing collision grid. Each walk checks its initial surveyed height, its wall position and grounded support on every fixed tick. The terrain-only controls reached 2.54 m and 2.55 m beyond the respective walls. Both colliding runs finished at 0.400 m centre clearance and held contact for 34 ticks.

The survey constants come from a separate read-only traversal of the installed ESM, BSA and NIF bytes. The starts were placed 370 and 420 native units out from the selected faces, then sampled on their respective LAND triangles. Both references rotate only about Z. At final contact the visual face must lie within 5 cm of the collision face. The measured gap was 5.8 mm at the lighthouse and under 0.1 mm at the sewer.

The two original walk flags retain their isolated wall controls and plain-material shots. For the playable scenes, run `.\play.ps1 --world morrowind` or `.\play.ps1 --world oblivion`. Both accept `--data DIR` and `--cell X Y`. Each starts on a fixed block of 25 exterior cells. Adding `--shot shots/seyda-neen-textured.png` or `--shot shots/imperial-sewer-textured.png` captures the game window from the player's starting viewpoint and exits. The equipped body and sword come from the user's Skyrim SE install.

TES3 resolves LTEX/VTEX, vertex colours and NIF base maps through loose files and Morrowind.bsa. It reads DDS, TGA and BMP, including DDS replacements for older texture names. TES4 composites its BTXT/ATXT/VTXT quadrants in layer order, resolves LTEX and reads DDS from the classic textures archive. Duplicate quadrant-edge samples use the eastern and southern owners. TES4 trees use the installed billboard DDS and TREE dimensions. The app uploads both regions through the shared mesh, terrain, sky and water passes. Kiln animates water ripples from the first installed Morrowind water frame or a periodic normal on the Imperial shore. Both titles use the native water surface for swimming.

`--check-textures` walks the dependencies of each central placement and LAND layer and reports missing references, paths and reasons. It also walks the actual window spawn and pushes against the surveyed wall with the surrounding scenery loaded. The gate checks shared painted edges, terrain normals, texture tiling and collision. The first playable blocks cover the base masters. Province streaming, full SpeedTree trunks, native particle animation, NPC assembly, doors and saves for these two titles are open.

## Spaces and units

- **Game space:** X east, Y north, Z up, game units.
- **Render and sim space:** X east, Y up, Z south, metres. 1 unit = 0.0142875 m.
- **Reference rotation:** `Rx(-rx) · Ry(-ry) · Rz(-rz)`. Verified on Riverwood's stacked logs; the other order scatters them.
- **NIF Matrix33:** the nine floats are rows (OpenMW's reading). Verified on the lumber mill; reading them as columns scatters its stairs.

## Loading a block of cells (`app/src/world.rs`)

Normal play opens `WorldFiles` once. It starts with a 7 × 7 block around Riverwood at `(5, -11)`. A different `--cell X Y` starts at that cell's centre unless `--spawn x z` supplies an exact position. Offscreen single-scene checks still support direct loading.

During play, one worker prepares nearby terrain, placed meshes, material uploads, water, grass and collision. Most incoming tiles contain 3 × 3 cells. Tiles that overlap the initial block split at its edge so each cell has one owner. Ground within 50 m has priority. Before movement starts, the first request uses the player's facing direction to choose between nearby tiles. Visual prefetch reaches 112 m, with up to 30 m of additional lead along the player's velocity. Tiles stay resident within 170 m for turnarounds. The game publishes the prepared draw list and collision together before simulation. A step onto missing LAND holds the last supported position. Stale completions and retired tile resources go back to the worker for destruction.

The province backdrop and detailed scene share a complementary screen-space coverage pattern. Detailed scenery gains coverage from 110 m to 65 m. Newly ready or retiring tiles also blend over 0.5 seconds, with separate coverage for objects, LAND and water. Eight sample phases let temporal antialiasing resolve the coverage on stone and terrain. Shadow-map samples stay fixed to avoid a moving shadow pattern. The finest distant BTO meshes identify the source cell for groups of triangles, preserving walls that overhang a cell boundary. Buildings without distant art can use a shared middle-distance model and small native diffuse mips. Both representations use the same reference enable-state predicate. These landmarks fade out between 550 and 700 m. Neighbouring chunks use a one-cell LAND halo for shared normals and material blends. Live tiles share mesh buffers, textures and terrain array pages. The uploader paces new data in batches and selects the incoming texture mip budget against the allocation already held by live tiles. A tile that arrives reduced that way is re-prepared on the worker once it is fully shown, nothing else is loading, the player stands still and memory allows: the new copy reuses every texture it doesn't sharpen, may peak at seven eighths of `KILN_GPU_MB` while both copies are live, must settle within the world budget, and swaps in at the tile's current coverage. The worker reuses the resident collision grid during texture upgrades. A live texture is shared only at the requesting tile's quality or better. `KILN_NO_TEXTURE_UPGRADE=1` keeps arrival quality for A/B. The decoded texture cache has a 384 MiB limit. The [exterior test guide](EXTERIORS.md) covers visibility, frame times and collision.

The whole-road test fences the worker, rechecks texture upgrades after retirement, submits pending writes and waits for the GPU. The test allocator counts all live Rust bytes. On 64-bit Vulkan it also measures capacity added by the pinned backend's buffer-barrier allocation pattern during queue submission. HAL resource counts, submitted work and post-teardown process commit guard different stages of the same replay.

The middle distance keeps the two strongest painted LAND materials at each sampled control point, the source vertex colour, the blended grass cover of every painted layer, and repeatable diffuse and normal tiles of 128 texels per 7.3 m. It blends into the installed terrain atlas over 390–560 m. Each LOD block's installed normal map (model space: red east, green up, blue north) supplies the relief under the tiles at every distance. Fences, roads, rocks and crops use their placed exterior models and share geometry across the province. The renderer first culls sectors, then 96 m patches, and combines adjacent visible instance ranges. Non-landmark structures and rocks fade by 500 m and foliage by 300 m. Sparse grass groups use eligible LAND and GRAS records out to 480 m. Detailed collision still comes from the streamed neighborhood.

Whiterun's detailed architecture lives in a child worldspace. The loader pairs an exterior stand-in with an enabled child placement by model and transform, then verifies the faces it will replace in the finest distant object block. Dragonsreach also requires three separately placed roof and entrance pieces. A complete match switches between the detailed assembly and the original distant faces over 550–700 m. An incomplete match keeps the installed stand-in. The exterior stand-in continues to supply near collision.

1. Open every BSA in load order and index `Skyrim.esm`. Both take about 0.2 s.
2. Gather references from the cells in range, plus the worldspace's persistent references that stand inside the area.
3. Hide references that are initially disabled, or whose enable parent says so.
4. Load each mesh once and instance it, one GPU draw per mesh part. Texture paths are normalised: some carry a build-machine prefix.
5. Build terrain from LAND: a 33×33 height grid, vertex colours, and per-vertex texture weights. Each quadrant's base texture and its painted layers (ATXT/VTXT) combine as alpha over, in layer order. Vertices on a quadrant or cell edge average the blends of every quadrant that shares them, so neighbours meet without a seam. Each quadrant draws with a palette of up to 16 land textures.
6. Add water per cell from XCLW, or the worldspace default when a cell has water.
7. Grass, the way Skyrim grows it. Each land texture lists its grasses (LTEX GNAM), each with a density and slope limits (GRAS DATA). A jittered 20-unit grid (Skyrim's own `iMinGrassSize`) covers the loaded cells. At each point a land texture is drawn by its blend weight there, then a grass by chance; the tuft fits the slope when its GRAS says so. Instances are sorted into 16 m tiles and drawn only within 110 m, the dense blades' reach, with wind sway and a shrink-out fade from 77 m. They cast shadows only in the nearest cascade. Riverwood gets about 33 k tufts of 15 kinds, built in 0.4 s. On top of these sits Kiln's own dense grass and loose stones (see Rendering).
8. Distant terrain uses LAND heights, LOD terrain textures and skirts over T-junctions. A quadtree of 4-, 8-, 16- and 32-cell blocks gets coarser with distance from the start. The live backdrop covers the authored Tamriel extent. Mountains, cliffs and large buildings use BTO meshes. BTT/LST billboards turn distant trees toward the camera. Cells whose water can show get a plane, with a sea plane beyond them. Distant land casts shadows into the farthest cascade.

## Rendering (`app/src/gpu.rs`, shaders in `app/src/gpu/`)

Deferred, HDR, physically based. Every frame, in order:

| Pass | What it does |
|---|---|
| Atmosphere | Hillaire's sky model (2020). The transmittance and multiple-scattering LUTs are built once. Every frame builds the sky-view LUT (192×108), a 32³ aerial-perspective froxel volume (to 24 km) and the sky's irradiance as L2 SH. LUTs are stored per unit of sun illuminance. |
| Shadows | Four cascades at 2048², each the bounding sphere of a slice of the view frustum, out to 220 m. Each is snapped to whole texels so edges don't crawl. Casters are kept up to 600 m toward the sun, and cut-outs are alpha-tested. |
| G-buffer | Albedo (sRGB, alpha flags foliage), normal (octahedral) and roughness, F0, and motion vectors. Depth is reverse-Z with an infinite far plane. Statics use Skyrim's normal maps through the mesh tangent frame. Terrain uses its own pipeline (`terrain.wgsl`): land textures in texture arrays (one per block format), and a height blend from each texture's luminance. |
| GTAO | Three slices with five steps in both directions at half resolution, over a 1.4 m radius. The normal target's alpha distinguishes solid surfaces, cutout foliage and grass. A foliage or grass sample has 30% coverage in the horizon estimate. The slices rotate every frame and a depth-aware 5×5 blur filters the result. |
| Lighting | A compute pass lights surfaces with Lambert diffuse and Smith GGX. PCSS sizes the penumbra from the blocker depth and the sun's disc. The last 15% of each shadow split blends into the next map, and the last map fades to full daylight. Sky SH irradiance supplies diffuse fill with multi-bounce AO. Diffuse skylight has a 1.6× gain on surfaces and the deep-water term. Sky reflections use an analytic environment BRDF and specular occlusion. Foliage transmits backlight. Land and water sample the atmospheric volume from the eye to the surface with 4× optical distance for Tamriel's scale. Sky pixels get the sky radiance and a limb-darkened sun disc. |
| Water | Forward, over a copy of the lit frame. Normals come from Skyrim's own maps: `defaultwater.dds` in two drifting layers, and `riverflow.dds` advected along the per-cell flow maps (`textures\water\skyrim.esm\flow.X.Y.dds`, packed into one texture over the loaded cells), in two phases half a cycle apart. Then refraction with depth-based absorption, screen-space reflections falling back to the sky, and the sun's glint. |
| TAA | 8-sample Halton jitter, 3×3 YCoCg variance clipping, a 5-tap Catmull-Rom history fetch and reprojection by the nearest depth's motion. Dynamic parts keep last frame's vertices, so moving characters reproject too. |
| Bloom | A 6-level chain: the 13-tap downsample with a Karis average on the first level, then tent upsampling. |
| Tonemap | AgX with a mild contrast and saturation look, and sub-LSB dither. It writes linear light into the sRGB target. |

**Ground bake:** at load, one top-down pass renders the terrain at 0.25 m per texel into a ground colour, normal, height (depth) and density map. The density map's B channel is grass and A is stoniness, from each land texture's `land_grass` and `land_stones` weights blended exactly as the terrain shader blends its layers. A second pass records the lowest solid surface above the ground (floors, decks, foundations, water), so nothing grows under them.

**Dense grass** (`grass.wgsl`):
- **Candidates:** about 2.1 M per frame, in four camera-centred rings: 4.5 cm spacing to 16 m, 9 cm to 36 m, 18 cm to 70 m and 36 cm (wider blades) to 110 m, the edge of the detailed tiles. They hand over by stochastic thinning, and each cell is hashed from its absolute world position, so nothing swims.
- **Canopy:** past the blades the ground takes their colour (`grass_canopy` in `common.wgsl`, used by `terrain.wgsl` and the province paint): the blade colour derived from the ground under it, weighted by the LTEX grass cover and flat ground, with the blades' 15% specular coverage and 0.9 roughness. It ramps in on the near terrain from 44 m to 110 m, so the ground between the sparser outer blades already carries it, and covers the whole backdrop. Bright snow keeps its own colour. `CANOPY_GAIN` was matched within a few display levels against the blades on the slope below the Honningbrew overlook (`KILN_DEBUG=nograss,canopyall`).
- **Cull:** a compute pass keeps blades that are on screen, growing (bake density × clump noise at about 1 m) and uncovered, and writes them for an indirect draw. Typically 60–70 k survive.
- **Blades** use tapered 9-vertex strips with lean, wind sway and motion vectors from last frame's time. Colour comes from the ground under each blade, saturated toward living green, darker at the root (in the AO channel) and lighter at the tip. Both sides use the same normal, leaning 70% toward the ground normal. A flag in the normal target's alpha selects the grass sheen with roughness 0.9 and 15% specular coverage.
- **Pushing:** blades bend away from up to four spheres set with `Gpu::set_pushers` (feet, bodies), and from the camera when it is within 2.2 m of the ground.
- **Shadows** only in the nearest cascade.

**Loose stones:** a compute pass scatters a procedural pebble (a roughened, subdivided icosahedron with the stoniest land texture's albedo and normal map) on a 0.16 m grid to about 22 m. Stones gather in noise patches, measure 5–40 cm (mostly small), lean, are sunk a quarter, and are drawn indexed-indirect through the ordinary geometry pipeline with shadows in the two nearest cascades.

**Profiling:** `KILN_BENCH` also prints GPU time per pass from timestamp queries, which other programs loading the machine can't skew. With everything on, Riverwood costs 4.4–7.2 ms per 4K frame; dense grass and stones together cost about 0.3–0.5 ms. `KILN_DEBUG=nograss`, `grasscull` and `grass` (paints blades red) help A/B, as do `nocanopy`, `nofarblades` (drops the 70–110 m ring) and `canopyall` (the canopy at every distance, for calibration), and `KILN_BAKE_DUMP=<dir>` writes the ground bake as PNGs. `KILN_MOTION` now also checks wind: still camera, swaying grass, history must help.

**Material mapping from Skyrim:** roughness comes from the Blinn-Phong glossiness (α = √(2/(n+2))) and F0 from the specular strength. On opaque, standard-lit placed meshes with an alpha-bearing tangent-space normal, the normal map's alpha scales both the direct highlight and reflected skylight. Low-mask grout stays dark at grazing angles. Materials with authored PBR roughness or metalness keep their independent maps. The remaining legacy materials blend roughness and F0 toward a dull base as the mask falls. Shapes without the specular flag get roughness 0.85 and F0 0.03. Vertex colours apply only when the shader's vertex-colour flag is set. With the Vertex_Alpha flag, vertex alpha multiplies the texture's alpha before the cut-out test (hay, rock overlay layers), except on Tree_Anim shapes, where vertex alpha is wind weight.

**Snow (Skyrim's directional materials):**
- **Where:** a STAT's DNAM names a MATO (and a max angle, unused: no source says what it limits, and Skyrim's shader has no angle term). Single-pass MATOs give the snow's falloff, noise and texture scales, projection direction and colour. Distant objects get snow on shapes named `objsnow…`, with common rock values.
- **Formula,** after Skyrim's lighting shader (as Community Shaders reconstructs it): weight = dot(normal-mapped normal, direction) × vertex alpha − falloff bias − falloff scale × noise, eased in over ±0.1. Distant `…HD` shapes add (vertex alpha − 0.5) × 2.5 instead of scaling.
- **Look:** the global textures `textures\effects\projected{diffuse,normal,noise,normaldetail}.dds`, projected from above in world space. The snow buries the rock's relief by the record's normal dampener, then carries its own. Roughness goes to 0.6.
- **Brightness (Kiln's call):** Skyrim's snow is about as dark as its rock and leans on overbright lighting. Directional snow is set to about 0.55 linear. Land textures named "snow" are lifted so their mean reaches about 0.5 linear, the snow brightness in Skyrim's own distant-land textures, so the loaded land meets the distant land without a seam. Pure snow layers are lifted whole. In mixed layers (snowy rocks, grassy snow, snowy paths), texels brighter than the layer's mean and colourless get the full lift, grey rock half of it (in stops), grass and dirt none. Albedo is capped at 0.9.
- **Parts:** a mesh with snow gets parts of its own, since other bases share the NIF without it.
- `KILN_DEBUG=nosnow` turns it off. Cost: about 0.5 ms at 4K with a cliff filling the view.

**Material overrides (higher-resolution PBR sets):**
- **Lookup:** every Skyrim texture path a mesh or a land texture uses goes through one lookup (`Loader::material` in world.rs). It looks in a folder outside the repo (`KILN_MATERIALS`, default `%USERPROFILE%\Kiln-data\materials`) for a key folder: the path lowercased, without `textures/` and `.dds`, with `_n`/`_s`/`_m` folded in.
- **Files:** a folder may hold `albedo.dds`, `normal.dds` (BC5 XY or RGB) and `orm.dds` (R = AO, G = roughness, B = metalness, A = height), plus `material.json` (channels, `normal_y`, `uv_scale`, `tint`). `index.json` at the root lists them, so nothing is probed per texture.
- **Fallback:** whatever a set lacks falls back to Skyrim's own texture. Meshes are untouched.
- **Shading:** metalness tints the reflection and removes diffuse. Baked AO multiplies ambient. Height drives parallax occlusion mapping on meshes and the height blend on terrain.
- **Texture size:** `KILN_MAX_TEX` (default 4096) caps the edge loaded by skipping top mips.
- **Budget:** overrides are only reserved while the world loads, then loaded under a byte budget of 60% of `KILN_GPU_MB` (default 6144). Sets are ranked by the surface they cover in this world, measured from mesh triangles × instances and terrain blend weights. Every set first gets a 1024-texel floor, largest surface first, then grows toward full size while the budget lasts. A set that can't get its floor uses Skyrim's own textures; it never leaves a hole. The stats line reports sets, MB, how many are reduced and how many fell back.
- **Terrain UV scale:** land layers use `terrain_uv_scale` (relative to the 512-unit tile), falling back to `uv_scale`.
- **Detail mode:** with `"mode": "detail"`, Skyrim's albedo and normal stay as the macro surface, so the mountains keep their painted cracks, and the set adds fine detail at `real_width_m`.
  - Meshes project it world-space triplanar, independent of Skyrim's stretched UVs. Terrain projects it planar per layer.
  - The detail normal is UDN-blended onto the macro normal (Golus). Albedo is multiplied by a high-pass, the scan over its own mean colour, clamped to 0.3–2. The detail ORM supplies roughness and AO.
  - Skyrim's maps stay on Skyrim's UVs: `uv_scale` and `terrain_uv_scale` are ignored in detail mode, and `real_width_m` alone scales the detail.
  - It fades out between 60% and 100% of `detail_far_m` (default 60). Optional `detail_albedo` and `detail_normal` (default 1) set the strength.
  - `KILN_DEBUG=nodetail` turns it off. Cost: about 0.5 ms at 4K with mountains in view.
- **Terrain-only sets:** `"terrain_only": true` restricts a set to land layers. Meshes that share the path (alpha-tested decals) keep Skyrim's texture.
- **What gets uploaded:** only textures a part binds go to the GPU on their own. Land textures exist only in the terrain arrays.
- **Parallax range:** parallax runs within 20 m.
- **Cost with Riverwood's 111 real sets:** 3.7 GB, 2 s to load, 4.6–5.0 ms per 4K frame.
- **Terrain arrays:** up to 6 per role (albedo, normal, ORM), keyed by block format and size, so Skyrim's 1–2K land textures and 4K sets sit side by side. A map whose format has no array is reported at load; a missing albedo draws a neutral earth colour, never another layer's texture. `KILN_LAND_LIST=1` prints the arrays and any folding.
- **Spec and verification:** the full spec is in the shared notes' `material-overrides.md`. It was verified with a synthetic procedural set on a mesh path (`architecture/farmhouse/stonewall01`) and a land path (`landscape/fieldgrass02`).

**Tangent frames:** in `BSVertexDataSSE` and `NiTriShapeData`, nif.xml's "tangent" follows +V and its "bitangent" follows +U, so `nif.rs` stores them swapped. The probe checks this against UV gradients (mean dot about 0.94). The normal map's green channel goes along +V, which is DirectX style. This was settled by looking: stones read as raised only this way round.

Lighting is pre-exposed. The sun is 120 000 lux above the atmosphere, multiplied by `1 / (1.2 · 2^EV100)` before it's stored, which keeps f16 targets in range. `Look` holds the sun angle (default azimuth 250°, elevation 28°), EV100 13.2, bloom and the grade.

**Env overrides for checks:** `KILN_SHOT_SIZE=3840x2160` sets the screenshot size. `KILN_BENCH=N` times N offscreen frames after the shot. `KILN_SUN="az el"` and `KILN_EV=x` change the look. `KILN_DEBUG=flipg,nonormal,noshadow,ao,normals,nobloom,nowater,flow,noorm,nodetail,nosnow` toggles features or shows a buffer; `flow` draws stripes along the water's flow, which should follow the banks. `KILN_MOTION=1` checks TAA in motion: it converges, moves the camera, and compares two frames carrying history against a converged frame (written as `-moving` and `-still` PNGs, PASS when history helps). Offscreen captures render 16 frames of the same pose so TAA and the noise converge; characters hold still for a capture.

The original offscreen renderer took 3.8–8.9 ms per frame at 3840×2160 on an RTX 4080 SUPER across the brief's cameras and two vistas. Current gameplay measurements use the streamed 4K and 1080p return trips in [the exterior test guide](EXTERIORS.md).

## Collision and movement

- **Collision** (`app/src/collision.rs`): the world's own triangles, from terrain and solid opaque meshes, about 1.1 M around Riverwood, in a 4 m grid. Alpha-tested shapes are excluded.
- **Floor:** the highest walkable surface (normal Y ≥ 0.45) no higher than feet + 0.45 m, and never below the terrain whatever its slope. You walk under bridges and roofs and step up kerbs; steep slopes push back like walls.
- **Walls:** two stacked spheres above the step height, pushed out of steep triangles.
- **Movement:** `kiln_core::player::step_player`, generic over a `Ground` trait. The procedural test world and the Skyrim world run the same code. It runs at a fixed 60 Hz, and the camera interpolates between ticks.

## Magic

`kiln_formats::magic::MagicRecords` reads SPEL effect lists in file order and indexes MGEF and PROJ forms. `app/src/magic_data.rs` selects unconditional, instant, aimed Destruction damage and converts projectile units and effect feet to metres. For these ingredients the base price is the sum of each MGEF base cost times its magnitude raised to 1.1. At school skill `s` the unperked price is that sum times `1 − (s / 400)^0.65`. The cast debits the unrounded preview. Individual skill-15 display prices are 117 for Fireball and 42 for Ice Spike. [Effect-cost calculation](https://forums.nexusmods.com/topic/7894068-how-to-calculate-magicka-costs-for-new-spells/) · [Player skill multiplier](https://www.nexusmods.com/skyrimspecialedition/mods/86567) · [Prima's spell tables](https://primagames.com/eguides/elder-scrolls-v-skyrim-special-edition-eguide/Training/inventory/spells)

`kiln_core::magic::Caster::tick` resolves both hands at 60 Hz against shared magicka, left first on a simultaneous release. A released missile is a spherical `physics::Body` with the installed speed, gravity multiplier, collision radius and range. `Bolt::tick` checks the path from shoulder to palm on release, then sweeps each flight segment against scenery triangles and the target poses supplied for that tick. It excludes the caster. A wall blocks splash. Each affected actor receives one `MagicHit` containing the limb, contact, applied impulse and individual effect amounts. Damage stays at authored magnitude within each effect's radius. Radial impulse falls linearly to zero at its edge. The window's controls, hand poses, HUD and effects await the next pass.

## Checks

| Command | What it proves |
|---|---|
| `tools/check.sh` | Runs tripwires, Rust tests, the install probe, `--walk`, `--road-crossing`, the whole road, the regional audits and `--body`. Pass `--quick` for tripwires and Rust tests only. |
| `kiln/build.sh test` | core: determinism, movement, combat |
| `kiln/build.sh run --release -p kiln-formats --example probe -- "<Data>"` | every archive indexes fully; `Skyrim.esm` walks to EOF; terrain seams match; meshes parse with no layout mismatch; every texture is found |
| `kiln-app --walk` | on Riverwood's geometry: standing is stable, walking stays grounded, you can leave spawn, a wall stops you, the bridge deck holds you, walking under it keeps you under, jumps land, a mountainside sprint never sinks you into the terrain |
| `kiln-app --road-crossing` | Walks six cobbles north of Riverwood and back. Replays the same inputs on an overlapping static block, checks terrain, supporting triangles, water and foot position within 2 cm, and detects a withheld cell at the entry tick. |
| `bash kiln/build.sh test --release -p kiln-app road_collision_matches_full_scene -- --ignored` | Replays a walk recorded with the full scene loader against the headless collision loader on the same block. Requires the Skyrim SE install. |
| `bash kiln/build.sh test --release -p kiln-app whole_road -- --ignored --nocapture` | The whole road (`app/src/road_trip.rs`): three round trips from Riverwood's village road over the bridge to the stairs at Honningbrew Meadery's door, walking, sprinting and reversing across a tile seam. The inputs are recorded on one direct collision load and replayed through the streaming worker on an offscreen GPU, with the worker given every tile it wants before each tick and fades on simulated time. Every tick matches the direct load within 2 cm, every cell crossing probes both sides of its edge, and residency at Riverwood after each return must settle within the limits in the [exterior guide](EXTERIORS.md). |
| `kiln-app --road-trip-bench [--size W H]` | Replays the same three round trips in the game window in real time. Fails on any held step, and reports frame times overall, per leg, at every cell crossing and by resident tile count, worker preparation, upload bytes, process memory and tracked GPU bytes. `KILN_FRAME_LOG=<file.csv>` writes one row per present. |
| `kiln-app --road-trip-views [--shot out.png]` | Walks the first two round trips through the streaming worker, photographs the Whiterun skyline from the meadery path and the White River from the bridge on each way home, and compares each with a fresh launch at the same place. |
| `kiln-app --shot x.png` | renders a frame offscreen to look at |
| `kiln-app --magic` | Quotes and casts Fireball plus Ice Spike at the standing Riverwood bandit, checks selective splash, measured momentum, charge, magicka recovery and a simultaneous sword strike, then repeats the fixed-tick trace bit for bit. A second installed carrier checks gravity. |
| `kiln-app --body` | Exercises the bandit, sword carry, cuts and physical blocking, then the scripted fights. Add `--shot shots/combat.png` for first-person and side filmstrips, and `-fight-*.png` strips of the fights. |
| `kiln-app --fight` | Only the scripted fights against the bandit: he approaches, your guard stops his cuts, an unguarded blow costs health, he blocks a share of your swings, a heavy staggers him and he recovers, either fighter dies at zero health and the fight restarts, two runs with one seed give the same bits, every NAVM in Skyrim.esm reads exactly, and he walks round a wicker fence near the spawn to reach you (and cannot without the mesh). `KILN_FIGHT_PROBE=1` adds a table of each of his attacks at three distances, guarded and not. It starts with the smoothness check. |
| `kiln-app --gait` | Only the smoothness check: on open Riverwood ground, you walk, sprint, and walk while looking around, and he approaches, all drawn at an uneven 144 Hz the way the window draws (whole ticks, then the fraction of the next). The largest frame-to-frame change of velocity of your hands and blade tip (in view and in the world), your chest and hips, and his chest, hips, hand and blade tip must stay under 0.4 m/s. `--shot` adds film strips and height-against-frame charts; `KILN_GAIT_TRACE=1` lists each part's largest jolts. |
| `kiln-app --player` | Checks the full player model, hand contact and planted feet. Add `--shot shots/player.png` for first-person, side and top views of the held overhead and moving arm, plus the look-down and third-person views. |
| `kiln-app --frames N` | the window opens, renders N frames and quits |
| `tools/tripwires.sh` | no game files or stray renders in the repo, readers never write, build stays locked, core stays libm-only and clock-free, layers point inward, dependencies on the allowlist, AGENTS.md short, model rules in config |

## Not done yet

- **Terrain:** normals come from the 33×33 height grid only. Grass has no per-tuft colour variation (GRAS colour range) yet.
- **Distant land.** The province backdrop is built at launch. Height sampling keeps at least one vertex every 14.6 m on authored LAND. Whiterun's verified buildings retain fine object blocks. Matched trees use their original placed trunk and branch meshes through the middle distance, blending to a camera-facing tree card over 330–460 m.
- **Lighting.** Fixed daylight uses four installed SkyrimClear_A textures for high cloud and horizon banks. Sky pixels and water reflections sample the same directions. Skylight and aerial perspective come from the atmospheric model. Weather transitions, cloud shadows and local light records remain future work. Player and bandit armour use skinned tangent-space normal maps (the fighting bandit is drawn through the same `PlayerBody`). The swords still use the generic diffuse-only dynamic material.
- **Water:** WATR records (per-water colours, fog) aren't read, so every water uses one tint. There are no waterfalls or foam (effect shaders).
- **Records:** only `Skyrim.esm`; Update.esm and the DLC are not read yet. NiTriStrips and effect shaders are not drawn.
- **Characters and creatures:** skeletons and animation. Milestone 2 starts with our own physics-driven motion rather than Skyrim's animation files.
- **Scripts and quests:** a Papyrus VM, later.

## Bodies (Milestone 2)

- **`kiln/app/src/body.rs`:** loads the skeleton and skinned meshes (armour, hands, head) from the install and skins them on the CPU.
- **`kiln/app/src/ragdoll.rs`:** builds the physical body from the skeleton's ragdoll data and owns everything around it:
  - fixes hinge signs by geometry
  - stance drives, gravity compensation and root assist
  - hits that soften the body
  - the crosshair raycast and player push-out
- **`kiln/core/src/physics.rs`:** XPBD bodies, joints (ball with cone and twist limits, hinge), damped three-axis drives and soft springs, contacts with static and dynamic friction and rolling resistance, a terrain backstop, and capsule-against-capsule self-collision between listed body pairs (each allowed its bind overlap).
- **`kiln-app --body [--shot x.png]`:** skinning checks, joints at bind against their limits, a bind round trip, a limp drop, standing, the raycast and a shove, with film strips.
- **In game:** the bandit stands three metres in front of you and fights (see The fight below). **E** shoves where you aim, **Shift+E** hits hard, **R** stands him back up and restarts the fight. Walking into him pushes him. Values live in `tune.txt`.

## Your sword (Milestone 2)

- `kiln/core/src/swing.rs` handles tap or hold selection, chambering, striking, contact and recovery. It keeps the fallback hand paths and buffers one follow-up input, including its chosen side. The view frame is x right, y forward and z up.
- `kiln/core/src/physics.rs` resolves the blade capsule against both bodies and scenery over substeps. For thin scenery it checks the whole blade segment against triangle faces and edges. The solver reports contact impulse and inward speed for deciding whether a scrape stops the stroke.
- `kiln/formats/src/hkx.rs` reads the installed Skyrim SE Havok skeleton, track bindings and spline-compressed transforms. `kiln/app/src/combat_motion.rs` maps those tracks to the equipped skeleton, pairs the first-person upper body with the third-person stance and gaze for armed idle, block, two standing slashes, two sidestep cuts, a short jab, an advancing thrust and a held overhead. Both point attacks use different windows of the first-person stab. The jab has a planted stance and the longer thrust uses a forward step. The overhead uses the planted power attack in both views. The input and strike phases set their timing. Both cameras draw the same equipped body and physical blade. A held guard retains a quarter of the breathing motion around a braced pose so its coverage stays consistent.
- `kiln/app/src/sword.rs` guides the physical blade along the sampled path for cuts, thrusts and jabs in free space. Under contact the wrist can yield, and the speed correction is limited when the blade comes free. Rendering and arm posing both use the resulting physical grip.
- `kiln/app/src/player_body.rs` poses a single player skeleton in both cameras. The installed Blades gauntlets and sleeves use the armour's diffuse, normal and specular data. `arm_mesh.rs` refines the curved surfaces on the close-up gauntlets. Foot placement uses the ground, and the shoulder and wrist track the physical hilt. The first-person view hides the head and helmet. The lens stays clear of the posed collar during a leaning cut and while the camera eases up a step. When the sword sleeve comes close to the face, the eye can ease up and left by up to 2.5 cm on each axis. Point attacks use that same eye for aim.
- **`kiln/app/src/audio.rs`:** waveOut mixer thread and the fight's sounds from the install (blade swings, heavy swings, flesh hits, hits on leather).
- `--body` exercises both side cuts, overhead, jab and advancing thrust against the bandit, along with misses, return to guard, scenery contacts and the physical block. It measures how much of the first-person view the upper arm covers on hits and misses, and tracks the installed blade mesh during sprinting and turning. Pass `--shot` for first-person and side filmstrips. `--sound` loads the installed fight sounds and plays a sample through the audio device.
- `tune.txt` holds weapon strength, attack timing, block timing and combat feedback. `swing.overhead_hold` is the time in seconds that distinguishes a held overhead from a tapped side cut. The two point attacks have separate extension times in `swing.jab_strike` and `swing.thrust_strike`. The loader appends missing settings. The existing `input.swing_dead_zone` controls how much mouse travel registers a deliberate flick.
- Flick left, right or down as you tap left mouse to cut in that direction. A steady opening tap at takeoff or in the air selects the light downward cut, including while advancing. Tap early to raise the hand on the way up and cut at the crest. A tap on the way down cuts as soon as the hand is ready. Tap again across touchdown for a rising return. On the ground, a steady opening tap with W thrusts, A or D selects a side cut, and a stationary tap slashes. Holding left mouse charges the heavy overhead. Middle mouse jabs, right mouse guards and V switches cameras.
- The light downward cut and the descending finish of the three-tap chain use a wider portion of Skyrim’s one-handed diagonals, from the raised hand through the low finish. The movement tick promotes an uncommitted primary press within `input.jump_attack_lead` seconds before actual takeoff (55 ms by default) to the jump opener. The first airborne tap retains its choice through landing. The jump keeps its normal trajectory. The eye follows the body through the apex, and the legs blend into the installed `mt_jumpfall` pose as the boots clear the ground. They extend toward their ground targets before landing.
- At load time, each landing return blends the low end of a diagonal with the opposite standing cut. Tilting that cut at the shoulder puts the elbow, hand and blade on the same rising path in both views. The resulting pose drives the ordinary sword collider.

The camera can aim during windup. A committed slash keeps its heading while the player looks around. As the camera pitches, the native upper-body motion tilts smoothly around the ribs, up to about 29 degrees. The stab brings its point toward the first-person sightline. The overhead holds the sampled high-hand pose until release. Both cameras draw the resulting physical blade. The inverse placement transform starts recovery from the constrained hilt after contact. Initiating an attack eases sprint speed toward walking speed and preserves steering.

Sprinting lowers the hand and adds a small sway based on distance travelled. On uneven ground the upper body follows the smoothed eye height and the legs absorb changes at the feet. The pelvis rises gradually when a supporting boot leaves a ledge. A swinging boot can lower toward the next step without dropping the torso in one tick. The camera and grip use the same smoothed eye height. The held sword inherits the player's acceleration and turning while retaining its collider. Live settings include `sword.sprint_drop`, `sword.sprint_sway`, `swing.strike`, `swing.heavy_strike` and `swing.recover`.

Holding right mouse raises the blade across the chest. It can interrupt windup or queue behind a committed strike. Releasing lowers it. `block.raise_time` sets the transition time in seconds. In `--body`, the raised sword intercepts straight and angled incoming strikes. The same frontal strike reaches the torso after release or when facing away. A low strike also passes under the raised sword. The `-block.png` strip shows the frontal interception.

## The fight (Milestone 2)

- **`kiln/core/src/ai.rs`** is his mind. Each tick it takes what he senses: the distance, your swing as he reads it after `bandit.reaction` seconds, and his own state. It returns footwork, an attack to start with its wind-up length, a hold, a guard or a turn. Beyond `bandit.aggro` (straight-line) he lets you go and waits; once he has taken you on he follows until `bandit.give_up` (along his path). Within range he closes in, holds `bandit.engage`, drifts sideways, and steps in to `bandit.reach` while winding up. Each attack he sees is answered once, by a roll: guard, step back or miss. He punishes openings with a quicker wind-up and rests between his own attacks. The brain is pure and seeded, and `Brain::tally` counts what he did.
- **Finding his way to you.** Skyrim's own navigation meshes, read from the install:
  - `kiln_formats::navmesh` reads a NAVM record's NVNM data exactly. Its doc comment gives the layout, settled against all 15,966 NAVMs in Skyrim.esm. 87 neighbour entries in 30 meshes name a triangle that does not share the edge; they are listed as `broken` and left unjoined.
  - `app/src/nav.rs` reads every NAVM once at bind (0.5 s for the whole file), keeps Tamriel's cells within the loaded radius and joins them into one mesh. A link between meshes is joined only when its edge's ends lie within 0.25 m of the other triangle's edges. Link kinds 1 and 2 (paired, far apart, likely jumps) are not walked.
  - `kiln/core/src/nav.rs` searches it: triangles are located by position and height, `clear` walks the straight line across triangles, and `path` runs A* (ties broken on the triangle index, a budget per search) and a funnel whose portal ends are pulled in by his radius where they sit on the mesh's outer edge. A turn at an inner vertex is walked past when the straight line allows.
  - `app/src/pursuit.rs` uses it only while the mesh says the straight walk to you is cut off (arriving at your height, not a deck above), scenery crosses the line at knee or chest height, the path is at least 1 m longer than the straight line, and his own swing is not under way. Then he faces and walks toward a point 1 m ahead along the path, turning at most 4 rad/s, replans when either of you changes triangle or he stops gaining, and starts no attacks. His senses take the path length as the distance. In the open, or with either of you off the mesh, nothing changes.
- **`kiln/core/src/health.rs`** is one damage rule for both fighters. Damage is contact impulse above `damage.floor`, times `damage.per_impulse` and a zone multiplier from the struck bone. It is capped per blow and latched per strike.
- **`kiln/app/src/fight.rs`** builds him like the player:
  - a core `PState` walker on the same ground;
  - a second `PlayerBody` in the bandit's armour, whose installed clips and gait come from his own `Swing` (an attack's wind-up is his telegraph, set through `swing.windup`);
  - a second `Sword` in the same physics world, held against your capsules and against your blade.
- **His physical body.** `Ragdoll::track` drives every joint toward the animated pose and carries the root anchor with it. A blow softens it as before. He is drawn from the animated pose and blends to the physical one while soft, fully once he is dead and limp. A blow of `fight.stagger_blow` or a heavy staggers him: his wind-up is cancelled, his feet are pushed and follow where his body went, and his mind waits until his tone is back.
- **Your body** is kinematic copies of his capsules on your drawn skeleton. His blade landing there costs you health. A hard blow staggers you and cuts your swing short. Blade on blade stops whichever was striking.
- **Death and the restart.** At zero health the fallen fighter's body goes limp. Yours is a second ragdoll of your skeleton (`collapse.rs`), built at bind and seeded at death from your hit capsules in his world; the camera follows its head down through a critically damped spring and settles 0.3 m above it. Then, after `fight.restart` seconds both stand at full health. R does the same at once.
- **`kiln/app/src/hud.rs`** draws the two health bars as a small pass over the finished frame (yours low, his high, both fading in only near a fight), and stamps them into `--live-shot` captures.
- **`fight::tick`** is the whole duel tick. The window and `fight_check.rs` both call it, so the scripted fights exercise exactly what you play. Fighting is off on the road and route timings.
- **Drawing between ticks.** `fight::you_drawn` is what a frame draws of you, for the window and the smoothness check alike. The physical sword is placed on the tick, and is drawn carried through the aim's change since then (`Carry::drawn`), so looking around moves the blade with the view. The hips settle toward what each boot needs through a critically damped spring (`body.hip_spring`). A swinging boot counts where it will plant, a stride ahead of where the body will be, 5 cm deeper (`body.landing_margin`) and at most a 0.2 m crouch (`body.landing_crouch`). The hips drop straight to a planted boot's need only if the spring falls behind (`authored_body.rs`). His facing is interpolated like his feet. A big step down still jolts: see `docs/DECISIONS.md`.
- **Not yet:** his mesh covers the cells loaded at the start, not cells streamed in later; he has no feints or parries, and tracks only one opponent. A thrust can slip under your high guard.

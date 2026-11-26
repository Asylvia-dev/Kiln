# Materials: high-resolution overrides

Skyrim's textures are soft and have little real depth. Kiln can substitute higher-resolution PBR material sets for any texture path, from a local folder outside the repo. Two sources fill it:

1. **Scanned CC0 materials** (Poly Haven, 4K) as **detail layers**: on mountains and terrain, Skyrim's own colour and shapes stay, and the scan adds real fine relief at its true size (the renderer's `mode: detail`). Straight replacement looked worse in-game on mountains and architecture, so it isn't used there (see DECISIONS.md).
2. **AI-upscaled copies of the player's own textures** (UltraSharp through realesrgan-ncnn-vulkan, up to 4K, back-projected so colour never drifts) for everything else. These are derived from the player's install and never leave their PC.

Nothing here goes in the repo: no Bethesda-derived files, no downloads, no renders.

**State (2026-11-24, Riverwood):** 91 live sets, 2.56 GB: 78 upscales and 13 detail scans (mountainslab01/02 and 11 terrain textures). The check shows 0 faults. What went live was chosen by 4K in-game before/after shots of four Riverwood views (village, ground, mountain, inn), not by testing every set one at a time.

## Tools (`kiln/tools/matkit/`)

| Part | Job |
|---|---|
| `matkit` (Rust, own lockfile) | `survey`: which textures an area uses, how much surface each covers, and metres per UV unit measured from the meshes. `extract`: copies textures out of the archives. `ddsinfo`: reads output with the engine's own DDS parser. |
| `matkit.py` (Pillow + numpy) | `fetch`, `scans`, `upscale`, `check`, `index`, `meta` (rewrite material.json fields, no re-encode), `prune` (remove live sets the spec no longer owns), `preview <dir>` (live + staged sets hard-linked into a throwaway root for shots). |
| `riverwood.json` | the spec: which scan replaces which texture, budgets, the area to survey. |

```
cd kiln/tools/matkit && CARGO_TARGET_DIR="$TEMP/kiln-target-tex" cargo build --release --locked
py -I matkit.py fetch riverwood.json     # CC0 scans -> E:\KilnCache\raw
py -I matkit.py scans riverwood.json     # scanned materials -> staging (or live if scans_live)
py -I matkit.py upscale riverwood.json   # upscaled materials -> override folder
py -I matkit.py check riverwood.json     # fails on anything that would draw wrong
```

External tools live in `E:\KilnCache\tools` and are never installed system-wide: `texconv` (Microsoft DirectXTex, MIT, BC7 encoding) and `realesrgan-ncnn-vulkan` (BSD-3). The upscale model is set by the spec's `upscale_model`: `ultrasharp-4x` (Kim2091, CC BY-NC-SA 4.0, fine for local use, never shipped), chosen by A/B over `realesrgan-x4plus` (too smooth on fibres) and Remacri and NMKD Siax (they amplify Skyrim's BC compression blocks).

## Folders

- **Override folder (live):** `KILN_MATERIALS`, else `%USERPROFILE%\Kiln-data\materials`. Not under AppData: Windows redirects a packaged app's AppData writes (the Claude app's tools included) to a private store the game can't see. Every run of the game loads it, so only sets that passed a side-by-side go here.
- **Staging:** `KILN_MATERIALS_STAGE`, else `%USERPROFILE%\Kiln-data\staging`: scans not yet cleared for the live folder.
- **Cache:** `KILN_CACHE`, else `E:\KilnCache`. It holds downloads (with `source.json`: URL, SHA-256, date, licence), extracted textures, the survey and temporary files.

## Layout (the contract with the renderer)

The key is the Skyrim texture path, lowercase, with `textures/` and `.dds` dropped:
`textures\landscape\dirt02.dds` -> `<root>/landscape/dirt02/`

| File | Content | Format |
|---|---|---|
| `albedo.dds` | sRGB colour; alpha kept for cut-out textures | BC7 sRGB |
| `normal.dds` | **DirectX green like Skyrim's `_n.dds`**. Scans: tangent XY, Z rebuilt (BC5). Upscales: Skyrim's own form, RGB normal plus its specular mask in alpha (BC7), so they shade exactly like vanilla. Land-only upscales (no mesh uses the path) use BC5, since terrain never reads the mask | BC5 / BC7 |
| `orm.dds` | scans only: linear R = AO, G = roughness, B = metalness, A = height | BC7, one size below albedo |
| `material.json` | `mode`, `source`, `res`, `normal_y` (always `-y`), `real_width_m`, `skyrim_m_per_uv`, `uv_scale`, `terrain_uv_scale`, `colour_match`, `terrain_only` (scans of land textures: never on meshes that share the path), detail mode's `detail_albedo` / `detail_normal` (strengths, default 1) and `detail_far_m` (fade distance, default 60), `channels`, `licence`, `credit`, `inputs` | |

Root files: `index.json` (`{"version":1, "materials": {"landscape/dirt02": {"files": ["albedo.dds", ...], "res": 4096, "bytes": N}}}`) lists every material, so a renderer can budget VRAM without probing the disk. `CREDITS.md` credits every scan.

Every DDS has a full mip chain, so the renderer can drop top levels under a VRAM budget (4K -> 2K -> 1K) without re-encoding. When no override exists, or the budget is full, Skyrim's own texture is used.

A folder may hold only some files; a missing role falls back to Skyrim's own texture. There is no `tint`: colour matching is baked into the albedo, and `colour_match` only records what was done.

**Scale.** `uv_scale` multiplies mesh UVs: `skyrim_m_per_uv / real_width_m`. `terrain_uv_scale` is relative to the renderer's terrain tile (512 units, 7.3 m): `7.315 / real_width_m`. They are separate because the same texture tiles differently on meshes (about 2.5 to 3.2 m per UV) and on terrain. Upscales keep Skyrim's tiling: 1 for both.

**Modes.** `replace`: the set stands in for the Skyrim texture. `detail`: Skyrim's albedo and normal stay as the macro surface, and the set adds a blended normal, an albedo high-pass (scan ÷ its own mean, so its colour never shows) and ORM roughness/AO. It is projected at `real_width_m` in world space: triplanar on meshes, planar on terrain. `uv_scale` and `terrain_uv_scale` are ignored in detail mode.

Absent channels (`channels.x = false`) get defaults: AO 1, metal 0, height 0.5. Upscales carry no ORM; the renderer uses Skyrim's gloss and specular mask as it does for vanilla. Nothing is invented.

## Budgets

Learned from SNARK: every material has a budget, one heavy job runs at a time, builds are cached by content, and an automatic check fails only on what would draw wrong.

- Per material: albedo 4096, normal 4096, orm 2048, at most 52 MB on disk (it's the same in VRAM, since BC data uploads as is).
- `matkit.py` holds a lock in the cache, so two heavy jobs never run together. A build is skipped when its inputs, settings and the script are unchanged.
- Upscaling runs only on textures the surveyed area uses, and not normal maps, masks, LOD, grass sprites or effects. Each texture grows by the smallest step (2× or 4×) that reaches 1024 texels per metre on the surfaces that use it, capped at 4096. A texture already that dense keeps Skyrim's own.
- Each upscale is back-projected: shrunk back, it must match its source, so the model adds detail but never shifts colour.
- `check` fails on: a missing albedo, incomplete mips, non-power-of-two sizes, a normal map in the wrong format for its kind, an upscale whose wrap edges seam worse than Skyrim's own texture scaled to the same size, a material.json that breaks the agreed fields, a material over budget, or an upscale that, shrunk back, sits under 30 dB from its source (the model invented content).

**The check passing is not acceptance.** Every change to what's live gets an in-game before/after (`kiln-app --shot`, with `KILN_MATERIALS` pointed at an empty folder for the before). The first scans passed the check and still looked worse.

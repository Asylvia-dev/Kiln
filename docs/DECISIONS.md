# Decision log

Newest first. One entry per real choice, with the reason.

## 2026-11-28 — The HUD is Skyrim's own art, read from the install

The owner looked at the rectangle HUD below and said it "sucks and is not stylized at all". They had asked for "an hud from Skyrim", and the install has exactly that: the HUD is a Flash movie of vector shapes, and the typeface is in another. So Kiln reads both (`kiln_formats::swf`) and paints them itself, and the entry below now describes only the fallback.

- **A reader and a painter, no Flash player.** The art needs solid, gradient and bitmap fills and masks, and has no outlines or morphs in the parts drawn, so the reader keeps fills and skips outlines, counting them. No dependency was added.
- **No script runs.** The movie's script moves the compass, empties the meters and places the brackets. Kiln does those from what the movie's frames show: health and the foe's bar close on the middle in their own timelines. Which end magicka and stamina keep is in the script alone, so it stays from memory and unverified.
- **Painted once per window size into one texture,** at the size it is shown, so nothing is scaled on screen. A meter empties by cropping.
- **The earlier HUD stays as the fallback** for an install whose movie is missing or refused.
- Colours are blended in the movie's stored values while painting and linearly when laid over the game, so translucent art may sit slightly differently on the scene than in Skyrim. The owner judges that by eye.

## 2026-11-28 — The HUD is Kiln's own drawing in Skyrim's arrangement

The owner asked for "an hud from Skyrim or in that style that functions and displays properly". Skyrim's HUD is a Scaleform movie and its typeface is inside another, and Kiln reads neither, so the HUD is drawn from flat rectangles in Skyrim's arrangement: compass on top, the enemy's health and name under it, magicka, health and stamina along the bottom, a crosshair and an activation prompt.

- **Laid out in a centred 16:9 area.** The owner's display is 3440×1440; meters pinned to the window's corners would sit at the edge of sight. A test places every piece at five window sizes and fails on an overlap or a piece off screen.
- **Text is drawn at its size, in a face Windows ships.** The old notice text was one 24-pixel line scaled up, which goes blocky. Bahnschrift Condensed is the nearest stock face to Skyrim's; no font is bundled or installed.
- **The prompt and the E key share one pick,** so the screen can't promise what the key won't do. It offers only what the game can do: `Open`, `Take`, and a bare name for a person, because nothing can be said to anyone yet.
- **Names come from the install.** A door shows its destination's own name through the string tables; the bandit has no record yet, so "Bandit" is Kiln's word.
- Unverified against the running game: that magicka keeps its left end and stamina its right as they empty. That is from memory.

## 2026-11-28 — A change is judged in the window the player opens

The owner played the build and said: "It feels like we have made no progress what so ever ... we can't even get down the fucking opening walk from Riverrun to Whiterun? And fight a bandit with out it being fucking janky." An audit agreed with them. On 2026-11-27, 11,800 lines went into `kiln/formats`, 4,400 into `kiln/script` and 1,500 into `kiln/app`, and that day's changelog has no line about look or feel. Every check passed, several at 0.0 mm, while the default launch stood a grey bandit three metres away who had the player at 82 health after 240 frames with no key pressed. The checks compare the code with itself; none looks at the window.

So a change a player would notice is now proved in the playable window: `KILN_HOLD` walks without hands, `KILN_TRACE` records what each presented frame showed, and the before and after captures come from `--live-shot`. A new PASS line is not that proof. Four choices came from the first traces, on the owner's 3440×1440 display at 240 Hz:

- **The game advances by the average of the last twelve frame times** (`frame.average`). On the road at 1600×900 the measured frame time varied by 14% and the camera's step by 15% from frame to frame; averaging brought the change between neighbouring steps from 12% to 1.6%. That evens the game's clock. It does not make frames arrive evenly: from the default start they took 13.3 to 14.0 ms at 1600×900 with the GPU otherwise idle, against a 4.2 ms refresh, and 20 ms at 3840×2160 while another program held 63% of the GPU. Holding each frame for a fixed number of refreshes, and a clean measure of what the scene costs, are the next steps and are not done. Snapping to the refresh was not chosen because the game can't tell a fixed-rate display from a variable one. Every measured time still counts once, so the clock doesn't drift. Timed replays keep the measured time.
- **The eye never jumps in a fall.** When a fall's speed passed 2.5 m/s the eye's lag behind the feet was dropped in one tick, 17 cm across two frames in the trace. The lag now closes on the same spring in the air. A jump still places the eye on the feet exactly, which the jump-cut check requires because the sword hand is placed from it, and a landing still stops it with them.
- **The sky's ray comes from the camera's rotation and lens.** It was rebuilt by unprojecting a point 6 cm ahead and subtracting the camera's position, which rounds differently at every step. A calculation of that rounding gives up to 2 pixels at 4K in Riverwood and 13 at the far side of the map. Measured at 3840×2160 with two shots 2.5 cm apart and no turn, the sky's mean change fell from 0.47 of 255 to 0.02, and the share of sky pixels changing by more than 2 from 2% to none. The same loss remains in positions rebuilt from depth and in every vertex; camera-relative drawing is the fix and is not done.
- **The bandit waits 18 m ahead in play** (`bandit.waits`), beyond the 12 m at which he takes the player on. Checks and road modes keep three metres.

The meters follow Skyrim's layout and its rule of showing a meter only while it is in use. Proposed and not decided, because the 2026-11-26 order was the owner's: playable work on the Riverwood to Whiterun walk and the bandit fight comes before more readers.

## 2026-11-27 — Scripts run one stack at a time, as plain data, and say which rules are unverified

`kiln-script` keeps frames, stacks, instances and arrays as plain data with no closures, so a later lane can save them. The stack at the head of the queue runs until it ends, waits on a latent call or spends its budget, and a stack that spent its budget continues first: the game never interleaves two stacks inside a script, and the first version, which gave each stack one instruction a turn, let two events read the same stale value. An event's handler is chosen when its stack starts, so a second event sees the state the first one left. A new instance starts in its nearest ancestor's auto state; 55 installed classes rely on that and a test that computed its expected answers the interpreter's own way missed it, so the probe's answers now come from freshly parsed files. A failed object cast gives none and records nothing, as the game does. Strings stop at 65,535 bytes and the error list at 1,024 entries; those caps are Kiln's. Not modelled yet: what the game does with a script's lock while a stack waits or calls into another script, and fairness between objects (one long stack delays every other object's). `kiln/script/RULES.md` lists these beside the rules whose source could not be opened, float comparison tolerance among them.

## 2026-11-27 — Inheritance stops at the first leveled list, and unverified traits stay marked

`esm::actor` traces each of an NPC's thirteen template categories to the record that supplies it and stops where the chain reaches a leveled list. The game makes one pick per spawn through such a list and reads every inherited category from that pick, so the actor store must pick once and reuse it; 8,387 of the 12,945 placed actors on the installed order need that pick. The pick itself (level, chance, encounter-zone limits) is not written yet: it belongs with the store, where something can call it. `NpcField::source` says which category governs each field and flag. Where the public sources disagree or are silent (Unique, Ghost, Invulnerable, Does Not Bleed, the stamina offset) the answer is marked unverified and both readings are kept: twelve NPCs differ between their own Unique bit and their supplier's, and which one quests use is still open.

## 2026-11-27 — A minimised game pauses

A minimised window used to be drawn at one pixel and crashed on a bloom chain deeper than the texture. Now the chain is as deep as the size allows and a minimised window skips the whole frame: drawing, the simulation tick and streaming. A single-player game that keeps running unseen would let the bandit win while the player looks elsewhere. It began as the default taken with the crash fix; the owner then chose it over keeping the world running ("Pause is fine").

## 2026-11-27 — In a province mode, `--data` chooses the province and Skyrim comes from its own setting

Morrowind and Oblivion scenes borrow Skyrim's player body. `--data` names the province's files; the Skyrim install is `SKYRIM_DATA` or Steam discovery, as before, now opened through the session every other mode shares. That builds Skyrim's whole record index for an avatar (two to four seconds at province start); a lighter open is a follow-up for the next app lane.

## 2026-11-27 — Give the yard bandit a temporary encounter identity

The player casts as Skyrim reference 000014. The yard bandit has no placed record, so his fixed encounter ID sorts after the player and cannot acquire a plugin owner in a save. A bandit placed from a record will use that record's identity.

## 2026-11-27 — The script interpreter is its own crate, between the readers and the game

`kiln-script` depends on `kiln-formats` and nothing else. It can't live in `core`, which may not know the install's file formats, and it shouldn't live in `app`, where every test would wait on the renderer's build. Engine functions reach a script through a host trait, so the interpreter is tested against a recording host and the game supplies the real one later. Scripts decide what happens in the world, so the crate is held to the sim's rule by a tripwire: no clocks, no OS randomness, no std float maths and no hashed collections.

## 2026-11-27 — Name a reference by its records, never by when it loaded

One `RefId` names a character, container, door or marker for a session. A placed reference takes the session FormID the load order gives it. One made while playing takes a serial from a counter that is saved simulation state and advances only on a tick. Sorting, tie-breaks and each reference's random seed follow the id, so the order cells stream in can't change a result, and two machines agree when they run the same load order. A save writes the source game, owning plugin and local number, as it already does for places and items. The id covers every reference because quests name doors and markers and create items: of the Golden Claw's seventeen aliases ten are forced references, three are unique actors, two are made inside Arvel's inventory, one is found by type in a location and one is the location. The installed order has no record for reference 000014, the player, so the actor store adds the player itself. Not chosen: a slot handed out as actors load, which would tie results to load timing, and a hash of plugin name and number, where a collision would be a failure built into the design.

## 2026-11-27 — A compiled script is the unit a reader keeps or refuses

A Papyrus instruction's width isn't stored, so an unknown opcode or value type can't be skipped. The reader reports the function, instruction and byte position, and the probe goes on to the next script. Trailing bytes and debug rows are kept as written. Debug state labels aren't trusted: 733 function bodies in named states have their line table filed under the empty state, so lines are never reassigned by a length match. Jumps count instructions from the jump itself, and a jump to the end of a function is a return (11,109 of the install's 39,570 jumps). Names resolve through the parent chain: 1,144 operands name an ancestor's property variable. A Fable review rebuilt all 14,302 installed scripts byte for byte from the reader's types, so nothing is dropped.

## 2026-11-27 — Keep the clock when the resident’s schedule changes

The save’s tick drives both the time of day and Embry’s position. Cold load and F9 retain it and sample the current schedule if the actor or package changed. A missing resident row starts at the configured hour.

## 2026-11-27 — Resolve files and records from the same profile

Open one asset view for the record snapshot and share it across worldspaces and checks. Loose names are fixed at launch so a streaming archive hit needs no filesystem lookup. The installed comparison changes one overlapping mesh, the Rare Curios flame stalk supplied by Saints & Seducers in the active order. Kiln skips `MarketplaceTextures.bsa` and its 136 store menu images because the archive belongs to no active plugin and is absent from the default archive list in Skyrim_Default.ini.

## 2026-11-27 — Loot preserves actor identities and checks the type of live targets

ACBS controls which fields an NPC inherits. A listed actor keeps its identity even when a leveled template supplies its traits. A broken template branch reports the problem and returns the closest readable actor so callers can still use its data.

The loot probe accepts spell bases on placed references. Skyrim uses one on REFR 000A9D18, and xEdit 4.1.5 lists SPEL for this field. Other live targets must match their field type. A missing target keeps its translated ID and contributes to the probe's note. [xEdit REFR/NAME definition](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.5/Core/wbDefinitionsTES5.pas#L11558-L11562).

## 2026-11-27 — Quests run as authored by default, and named questlines are reimagined on the same framework

The owner confirmed the vision: their own Skyrim install in a new engine, the world as Bethesda authored it, the body replaced, feel over polish. They added that some questlines should be reimagined: the Companions, the College of Winterhold and the Civil War, with "the framework for those ... roughly the same".

So the quest, dialogue, condition and script runtime is built to run the installed quests as they are. That is the default, and a quest playing as it does in Skyrim is the proof the runtime is right. The same runtime must let Kiln's own content replace or extend a quest, because the reimagined lines are written in it. Running the installed scripts in an interpreter fits both: a faithful quest needs no rewrite, and a reimagined one is new content in the same form.

The owner plays a clean install: five official masters, the four Creation Club add-ons bundled with Special Edition and the resource pack, no mods. Readers keep tolerating unusual data because it is cheap and a wrong assumption fails loudly, but mod support is not a goal to spend a lane on.

## 2026-11-27 — An INFO override can inherit its place in a topic

Kiln keeps a same-topic override in its inherited slot when the plugin omits PNAM. A new INFO without PNAM appends, and an explicit link places the INFO after its predecessor. xEdit appends on absent PNAM without distinguishing overrides. The installed plugins supply PNAM on every override, so the inherited-slot rule remains a Kiln choice pending a vanilla SE comparison. [xEdit’s insertion routine](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbImplementation.pas#L26795-L26820)

## 2026-11-27 — Readers keep what they can't interpret, and probes separate our errors from the data's

Three reader families landed for quests and dialogue, loot, and sound. A Fable review of each found no misread field, and the same gap in all three: an unknown condition function, script property, subrecord or dangling entry failed the whole record. A player's modded install has all of those.

- **Keep and report.** An unknown value becomes a variant holding its raw bytes, an unlisted subrecord is kept, a damaged entry costs that entry. The reader returns what it read beside a list of what it could not.
- **A probe fails on our mistakes, not the game's.** Each probe lists the tags its reader consumes and ignores on purpose, and fails on any other tag, a decode error or a link to the wrong type. Defects in the shipped data are printed as a counted note: thirty `Skyrim.esm` cells name a sound region that exists in no plugin, and four quest links point at engine-defined, deleted or absent records.
- **Selection stays out of the readers.** Leveled lists expose levels, counts and chance and a loop-free walk of what they can produce. Choosing is game logic.
- **xEdit is the authority for widths and scales,** over a reviewer's recollection: script fragment indices are 32-bit, and a response's reset interval maps the raw 16-bit value across 24 hours.
- **Voice and music need a decoder that Kiln doesn't have.** They are WMA audio. Five routes are costed in the swarm notes (`sound-findings.md`); adding a dependency is the owner's call and none is chosen.

## 2026-11-27 — A lane lands after a Fable agent has reviewed its diff

The owner's rule from wave 3 on, in their words: lanes "can merge with your permission or any fable agent", "after review from a fable agent". The earlier second readers ran on Opus and checked safety and scope. The Fable reviews checked field meanings against the formats and whether the types fit the code that will use them, and each led to a send-back the lane's own numbers could not have prompted. Loosening a gate threshold is still the owner's decision: the navigation check's fixed limit became a rate on their say.

## 2026-11-27 — Scale the navigation check to the installed order

The owner chose a maximum of one malformed edge per 10,000 internal neighbour entries read. The ten-plugin profile contains 85 from Skyrim, 21 from Dawnguard and 116 from Dragonborn. A rate accommodates authored defects across expansions while exposing systematic misreads.

## 2026-11-26 — Use the installed record order in play and checks

Worlds, spells, navigation and residents share the winning records for the installed profile. Keeping the existing archive precedence lets us attribute changes in the world to specific records. Localized item names use their supplier’s English table. Furniture seats read the winning model from the existing archives.

## 2026-11-26 — Preserve readable mesh geometry

Use the vertex descriptor, triangle count and block boundary to read geometry when an exporter writes a stale byte count. Each texture slot has its own length, so a short texture list can still supply the diffuse and normal maps. The shipped mesh digest records the resulting geometry and materials before these changes.

For NIFs, the first use of each linked block or name is covered by its stored bytes. Repeated copies share an allowance of eight file lengths. A shape can draw with an empty label when its repeated name exceeds the allowance. A skinned mesh needs its bone names to bind vertices to the right joints, so a refused binding omits that shape. HKX charges every owned string against eight data-section lengths because different offsets can point into the same text. A skeleton or clip that cannot keep its required names returns an error. The highest observed ratios were 0.358 file lengths for meshes and 0.177 section lengths for HKX text across 7,705 installed packfiles.

The install has 524 nonempty SSE particle arrays in 350 mesh files. Each stores six 16-bit words per vertex and three per triangle. A nonzero field enables the arrays, so their schema counts locate the next field even when an exporter misstates the size. [niftools BSTriShape definition](https://github.com/niftools/nifxml/blob/develop/nif.xml#L7497-L7516)

## 2026-11-26 — Preserve the owning slot of injected forms

A plugin's HEDR and master list determine how to read its self-slot object numbers. A save records the resolved owner. Restoring that owner's prefix directly preserves low IDs that a newer plugin injects into an older master's slot.

## 2026-11-26 — Share a load-order snapshot with streaming

The merged index owns the small plugin naming and master tables. Keeping them with the winning headers lets a worker resolve links after discovery returns and lets saves recover the owning plugin from a full or light slot. The snapshot also retains immutable plugin bytes and shares each plugin by filename through an Arc so the game can reuse its 250 MiB Skyrim master. A file lock per plugin made sixteen-thread placement reads take 24.65 ms across 1,000 populated cells. Shared bytes reduced that to 0.66 ms on the same records.

## 2026-11-26 — The session owns the commands consumed by simulation

Game owns queued jumps, shoves and resets alongside the bodies they affect. App turns raw keyboard and timed mouse gestures into those commands, owns the sound variation seed, and selects static preload during window setup. Scripted trips use the same session as play.

## 2026-11-26 — First spine wave: four changes a player can't see

Each lane had to leave every result line of the gate unchanged, so the wave could land before anyone played the work under it.

- **`main.rs` loses its moves, not its `App`.** Flags, capture helpers, the walk and body suites and the modes that finish before the world loads moved to their own files, verbatim. The `--body` suite keeps its own hand-rolled tick for now: re-seating it on the game's tick would change what it measures. Startup and the `App` stay together until game state is split from the window.
- **The browser prototype is gone from `kiln-core`:** the 30 Hz `Sim`, the C ABI, the `cdylib` and twenty tune slots nothing read. The procedural test map stays. Multiplayer on the shared sim remains possible; a WebAssembly build is no longer kept warm.
- **One recorded hash guards the sim across machines.** Run-against-run tests can't see a difference between two compilers. The replay's inputs are constants in the test, so the hash moves only when the sim's maths do, and it is then updated in its own commit.
- **Sword moves have names.** The swing machine matched moves by float value (`-0.80`). Named moves and one combo sub-state replace that with no change in any pose or timing: the seed-77 fight keeps its hash. This is the step before a weapon can bring its own moveset.
- **Load order is built in the readers first.** The merged index and the load-order asset view sit beside the single-plugin readers, proven equal on every untouched Skyrim.esm record. Switching the game is its own change, because it is the first one a player will see.
- **Archives open if they can be read safely.** A first version rejected any archive whose layout hints disagreed with its contents, which could drop a mod's archive the old reader opened. Reads and allocations stay bounded; advisory fields are no longer trusted or required.
- **Readers report unsupported files as unsupported.** The public error type stayed, so `nif::explain` names the reason. The installed game carries BS versions 83 (one mesh) and 100, and both are accepted. All 33,468 installed meshes decode as before.

## 2026-11-26 — Build the spine before more breadth, and pause the other provinces

A whole-project review found the world layer general (any exterior cell, any interior, every walled city) and everything about actors, combat and game state built for one case: one bandit, one resident, the player's sword inside the bandit's physics world, only `Skyrim.esm` loaded, and a 2,450-line `main.rs` that every lane edits. The owner chose to fix that first: load order wired into the game, an actor runtime, one physics world per area, and `main.rs` split into game state and a mode registry.

Morrowind, Oblivion and Hammerfell wait until that spine exists. The owner wants every province to end up in one world, and how they live together is decided when two regions actually run. Their checks moved from the per-merge gate to `tools/check.sh --provinces`, so a merge needs only the Skyrim SE install. Run the province checks before any work that touches `tes3`, `tes4` or the province scenes.

## 2026-11-26 — Run swarms through one script and one short guide

The first overnight swarm merged about a dozen lanes, and its costs were in the process: a marginal memory bound failed four merges that then went in on a rerun, the full gate ran in the lane and again on `master` after each merge, and advisor consultations were counted as if the count were quality. `tools/swarm.sh` now starts a lane in its own worktree, reports every lane in one line, gates a lane on the tree that will land and merges only that stamped tree. The coordinator's guide is the `swarm` skill (`.claude/skills/swarm/`), and the rules every lane works by are prepended to its brief. The coordinator's brief is a lane's approach consult and the coordinator's review of the diff is its consult before done, so a lane asks Fable again only when it departs from the brief or is stuck.

## 2026-11-26 — Measure road memory by live ownership at a drained return

The road gate once saw a 936.3 MiB working-set increase while private commit grew 0.6 MiB. During a twelve-return soak, every drained return held 19,920 GPU buffers, 838 textures and 3,398.2 MiB of tracked world data. The Vulkan device held 79–84 backing allocations and Windows charged the process 5,881–6,211 MiB of GPU commit. The decoded cache held 379.5 MiB throughout. The Riverwood texture upgrade uploaded 1,247.2 MiB beside the live tile before the worker retired the spare.

An unrestricted 48-trip replay added 6.066 MiB of live Rust. Allocation stacks identified Vulkan command encoders growing their temporary buffer-barrier arrays as different encoders handled a large upload. The same-size buddy allocator slabs stayed at eight in a separate 25-return trace. Dropping the replay left 281.4 MiB of private commit and 4,601 live Rust bytes. A six-trip run with no other Kiln process still gained 480.3 MiB of private commit and only 2.045 MiB of live Rust.

Keep the 4 MiB all-Rust bound for the original three returns. Longer runs keep that bound over every three-trip interval and retain a fixed first-return bound on all other Rust. Only measured capacity added during the pinned Vulkan submission path receives a separate allowance, limited to one 224 KiB array per actual encoder. Check the encoder count against peak outstanding submissions. In a contended run, adjacent late means grew 1.114 MiB in total and only 0.168 MiB outside the measured barrier capacity. Apply the 1 MiB late-mean limit to that latter quantity. Keep raw process counters and a coarse private-commit check after teardown. Driver-owned allocations below that backstop remain difficult to distinguish from paging and retained arenas.

## 2026-11-26 — Keep each interior light's authored reach

Skyrim supplies radius, RGB and fade in relative units. Kiln treats colour as sRGB and gives a white unit-fade source roughly unit diffuse radiance on a facing white surface at one quarter of its radius. Irradiance falls as inverse distance squared, softened over 12 cm, with a smooth cutoff at the effective radius. This keeps small candles local and lets hearths light nearby beams without changing the inherited room ambient. FormID-seeded flicker and pulse use the saved simulation clock. Fixed world-space clusters include the full movement envelope and have variable-length lists.

Budget three 512² point-shadow cubes. Ranking uses unflickered linear luminance × fade × radius squared and the placed FormID breaks ties, so flame motion never trades one shadow for another. Three slots cover every authored omnidirectional caster in these rooms. In the isolated 4K sweep, raising the cap from two to three cost 0.07 ms of shadow time with the equipped avatar in the Trader. The inn uses two slots at either setting. Each active slot uses 12 MiB of depth textures. The installed fixtures use separate placed emitters and particle add-ons, so each authored source contributes once.

## 2026-11-26 — Cast from the hand that released the spell

The window queues equipment and mouse edges in order. The fixed tick poses each hand, samples the palm and launches its equipped recipe on release. This keeps a short click distinct from a charged cast and preserves the physical sword in the other hand. The spellmaker pauses the encounter while the player compares cost and chooses equipment. Both camera views choose a target ahead of the casting palms. The collision sweep from shoulder to palm handles anything touching the arm at release.

Crossing a door carries both equipped hands, current magicka and its regeneration delay. Loading a save after the player falls starts one fresh round immediately, including when the destination parks the fight in Whiterun. Both equipped hands carry into that round.

For the first playable trial Kiln uses 2.24 kg as the effective carrier mass. At Fireball’s installed speed this transfers 80.01 N·s, reproducing the existing ragdoll shove. The torso moved 24.9 cm relative to the unstruck control within ten ticks. The proof compares the same moving opponent and sword inputs with and without the bolt. Standing balance depends on the character's stance and velocity, so the acceptance distance is a game feel choice measured on Kiln's tracked body. [Hof, Gazendam and Sinke, The condition for dynamic stability](https://pubmed.ncbi.nlm.nih.gov/15519333/)

## 2026-11-26 — Embry's day follows his own package order

Alvor's smithing schedule depends on MQ102's stage. Faendal also has quest-dependent packages. Embry's five unconditional NPC_ packages cover a whole day within two places the player can visit. Use their PKID priority, including the midnight overlap. The sleep template runs Sandbox while searching for a bed. The nearest of the inn's three beds is 1,019 game units away, outside his 500-unit radius. Kiln lets him wait at the editor location during that search. For the daytime sandbox, use the nearby permitted drunk idle marker and one of its installed sways. Breakfast pairs Eat with Sit on the permitted side of the table bench. The evening sandbox can sit, so use the nearby chair. Skyrim supplies a front entry and exit for the chair. For the backless bench Kiln blends into its installed seated pose on the permitted rear approach. Quest aliases, general sandbox activity selection and dynamic daylight remain open.

A package starts the journey at its recorded hour. Walk at the installed unarmed gait's root-motion speed, 1.178 m/s. The PACK preferred-speed field reads Run. The walking milestone deliberately uses the civilian walk for these short trips. Tick and placed actor identity survive a save, with the active package as a cross-check. A distant resident samples the same path through the inn's doors and over the same triangle surfaces. Earlier saves start the clock at the requested hour, noon by default. [xEdit Skyrim PACK definitions](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas)

## 2026-11-26 — Walk through Whiterun's authored gate into its own world

WhiterunWorld and Tamriel share map coordinates. The city has its own houses, gates and persistent references. Give each exterior stream one WRLD for its lifetime and use the existing load-door transition in both directions. A reciprocal pair of persistent doors identifies the main gate. Each source XTEL supplies the destination pose. The city uses the equipped player from unopposed rooms, with outdoor collision and daylight. The v1 save already identifies the worldspace.

Use the child LAND where it exists and inherit the parent's grid elsewhere within the city's authored cells. Twelve raw joins disagree. At a shared vertex where the child sculpts a different height, carry its height to every incident grid when decoding for rendering and collision. This keeps the sculpted city and leaves the source files untouched. Tamriel supplies the distant skyline. [Child and parent worldspace behavior](https://dyndolod.info/Help/Child-Parent-Worldspace-Copies)

## 2026-11-26 — Resolve a Skyrim record in the file that supplies it

Keep the source game, owning plugin and local object number as the durable identity. Assign a global FormID only within the active order. Each override retains its contributing plugin so NAME links, group labels and later localized strings can be interpreted in that file. Dawnguard's Dimhollow lamp and an unrelated Dragonborn CELL both store 02014E70 on disk. Only their MAST tables distinguish them. The reader proof uses the installed profile and reports broken dependencies. Switching world loading waits for tests of merged cell children, asset precedence and streaming residency.

## 2026-11-26 — Keep native cell size and authored paint in the first playable provinces

Load a fixed five-by-five block around the lighthouse or sewer. Build the walking floor from the same painted triangles the player sees. Keeping each title's grid spacing, tile repetition, water levels and mesh transforms in its reader lets both places use Kiln's existing camera, equipped player, collision and lighting. Walking stops at the last loaded ground. Further travel needs a province-aware streaming worker.

Kiln lights both places with its shared daylight. Its water shader gets a ripple normal from Morrowind's first installed water frame. Oblivion's DefaultWater record supplies no exterior surface map, so the lake uses a periodic ripple normal at its authored water height.

Oblivion's TREE records supply the dimensions of its installed tree billboards. Draw these with Kiln's camera-facing foliage path. The cards have no solid canopy or trunk. Full SpeedTree geometry, animated particles and native weather are later work.

## 2026-11-26 — Keep the placed reference when taking an item

The first stop uses the Trader's ground-floor door and Iron Mace. Its other door and the Sleeping Giant Inn share the same reciprocal XTEL path. On a place change, retire the exterior blocks and keep the install index. A room has its own collision and authored lighting. Doors and loose items get first claim on E within two metres on a clear sightline. Otherwise E keeps its shove. I cycles through carried stacks.

F5 and F9 share one quicksave in the player's Kiln-data saves folder. Version 1 stores the source game, defining plugin, worldspace or interior CELL, and local placed reference. The inventory entry also suppresses that placement on reload, so taking one copy leaves the others in place. Door checks write their own slots and run the writer and reader in separate processes.

## 2026-11-26 — Price the ingredients and give the spell one physical carrier

The spellmaker selects individual instant damage effects from installed spells. Each retains its authored magnitude and area. The crafter chooses one missile to carry them, and pays the sum of their effect costs with one school-skill adjustment. This lets one impact deliver frost to the struck limb and fire to everyone within the fire radius. A fully absorbed missile transfers its momentum at contact. The event records that impulse so combat can soften the body and apply damage exactly once.

## 2026-11-26 — Test each new title against its own authored wall

A player can stop on a steep bank before ever reaching a building. Load the nine LAND grids and the one named placement. First walk on the terrain alone and locate the body crossing a surveyed face of the landmark. Replay the same inputs with its NIF collision present and keep pushing for at least 20 ticks. The player must stand on a triangle throughout and finish one body radius from the face. At the Imperial Prison sewer the apron caught the player before the front jamb, so the repeatable route approaches the northwest side wall.

Keep record layout, archive lookup and mesh decoding in each title's reader. The two readers share native height grids, object-local visual and collision triangles, and separate fields for the source game, world, plugin and local identity. The app places that data and converts it to metres before it enters Kiln's existing triangle collision. The full gate requires all three installs so a missing province cannot be reported as a passing walk. The quick gate remains install-free.

## 2026-11-26 — He finds his way to you on Skyrim's own navigation meshes

- **Skyrim's NAVM records, not a grid of our own.** They are authored for exactly this, cover every walkable place, and come with the install. The NVNM layout was recalled, so it was settled against the file before anything was built on it:
  - All 15,966 NAVMs in Skyrim.esm parse to the last byte with every index in range (version 12, magic A5E9A03C). The cover section is a count and sorted 16-bit triangles; the grid header is 32 bytes.
  - Edge k runs from vertex k to k+1: 6,178,770 of 6,178,857 internal neighbours share that edge. The other 87, in 30 meshes, share neither vertices nor positions; they are bad data and stay unjoined.
  - Every edge flagged as leaving the mesh indexes the link list (194,820 of 194,820). Kind-0 links meet the other mesh's edge (median 0.16 units apart horizontally); kinds 1 and 2 come in pairs about 60 units apart (likely jumps) and are not walked.
  - Exterior meshes store the grid as y then x (14,440 meshes centre in the cell named that way round, 210 the other). 28% of Riverwood's vertices over terrain sit on it within 2 cm, which settles units and frame; the rest are on floors, rocks and steps.
- **The search is core code:** A* over triangles with ties broken on the index, then a funnel whose ends are pulled in by his radius at the mesh's outer edge. A first version scored each portal at its midpoint and chose a corridor that bent round an inner vertex. Scoring at the point nearest the line to the goal, and walking past any turn at an inner vertex where the straight line allows, fixed it.
- **Used only while the straight walk is cut off,** by the mesh's own straight-line walk, which must arrive at your height (not on a deck above or the ground below). Two more conditions keep him in an ordinary duel: scenery must cross the line at knee or chest height, and the path must be at least 1 m longer than the line. At sword's length near the spawn the mesh cuts off 213 of 2,852 pairs; 141 still send him round, and in a duel staged at one of those he starts 4 attacks in 8 s. He never steers mid-swing. In the open, or with either fighter off the mesh, he does exactly what he did before, so every earlier fight line and its bits stayed the same with the mesh loaded (c3124721, 232e934d, 1ec4915c) before the new state joined the hashes.
- **On the path he faces the way he walks and starts no attacks.** Facing you through a fence would have him walk the detour sideways. He steers at a point 1 m ahead along the path and turns at most 4 rad/s. Snapping to each corner jolted his hips 1.25 m/s; now 0.50. That is still above the 0.4 limit for straight walking: the rest is his hips dipping as he turns.
- **He notices you by straight distance, follows by path length.** A 13 m path round a fence 4 m away is past his 12 m aggro range, so he would never set off. Once he has taken you on he follows to `bandit.give_up` (30 m along the path), which lets him chase you through Riverwood.
- **Measured** by `--fight`: you 4.0 m apart across a wicker fence near the spawn, a 13.4 m path. Without the mesh he presses into the fence and never reaches you. With it he reaches you in 3.8 s, and two runs give the same bits.

## 2026-11-26 — You fall through your own body physics

- **A second ragdoll of your skeleton** (`collapse.rs`), built at bind like his and dormant until you die. At death each of its bodies takes the place and motion of your hit capsule on the same bone in his physics world. So the fall carries on from the pose and speed you had, and the killing blow's push lands on the part it struck. It is stepped on its own in his world's frame, against the ground and scenery, and is what the window draws of you until the restart. It does not touch him or either blade: he can walk through your body, and your dropped sword falls through it.
- **Why not your hit capsules themselves.** They are kinematic and follow your animated pose every tick, and the hit test in both directions relies on that. A separate limp body leaves them alone; they are parked out of the way while you are down.
- **The camera follows your head through a critically damped spring** (`fight.fallen_follow`, 12 rad/s), starting at your eye with its speed. Pinned to the head, the blow's jerk snapped the view at 1.88 m/s. Through the spring the largest frame-to-frame jolt is 0.16 m/s. It rises to 0.3 m above the head over 0.6 s (`fight.fallen_lift`, `fight.fallen_settle`), so you watch him from the ground, not from inside your own collar. The mouse still aims the view.
- **Measured** by `--fight`: the fastest body gains 0.39 m/s on the first tick, the head comes to rest 0.13 m above the ground, nothing sinks, the sword is back in your guard within 0.06 m after the restart, and two deaths give the same bits.

## 2026-11-26 — Walking bodies move smoothly between ticks

- **Cause, measured.** A smoothness check walked and sprinted a straight, open course on Riverwood's ground, drawn at an uneven 144 Hz. On master the chest, hands and held sword jumped 2–3 m/s from one frame to the next at every stride, the same amount in view and in the world. The hips took each tick's "lowest the legs need" as it came, so a trailing boot planting farther or lower than the last one dropped the whole rig in one tick. A spring on the torso alone smoothed the view, but the hips still snapped.
- **Fix.** The hips settle toward what every boot needs through a critically damped spring (`body.hip_spring`, 16 rad/s).
  - A swinging boot counts at the spot where it will plant: the usual stride ahead of where the body will then be, at that spot's ground height.
  - The hips aim 5 cm lower than that landing needs (`body.landing_margin`), never more than a 0.2 m crouch, so they are already low when the boot plants.
  - A planted boot still reaches its ground: if the spring is behind, the hips go straight to it. The planted-boot check stays at 0.0 mm.
  - A first version counted the landing at the spot itself, not relative to where the body would be. It left both bodies walking 19 cm low; the stride ahead is what fixed that. Hips now ride 0.82 m above the feet against master's 0.88, and the bandit's 0.88 against 0.90.
- **Turning the camera.** The physical sword is placed on the 60 Hz tick while the camera turns every frame, so the blade lagged and caught up on each tick when you looked around. The drawn sword (and the hand on it) is now carried through the aim's change since the tick, about the eye. Physics is unchanged.
- **The bandit's facing** was drawn at the tick value while his feet were interpolated. It is now interpolated too, which removed a 1.3 m/s jolt in his walk.
- **Result.** Measured in view and as the third-person camera sees you:
  - Walking, sprinting and looking around on even ground: at most 0.33 m/s of frame-to-frame jolt, against 2.1–2.6 m/s on master.
  - His approach: 0.10 m/s, against 1.34.
  - The check fails above 0.4 m/s. It stops measuring if the ground blocks you, because a wall stopping the body is a real jolt.
- **Not solved: a big step down.** On a 0.45 m step the jolt is 1.94 m/s, against 4.09 on master. The capsule drops in one tick and the eye eases after it. The boot that plants below then needs the hips at once, and they carry the hands with them. The check reports this course as NOTE, not PASS or FAIL. Easing the camera by what the legs can reach, or delaying the plant until the leg reaches, are the candidate fixes.

## 2026-11-26 — The bandit fights with the player's own sword system

- **The same machinery, an AI on the inputs.** He has the core's movement for his feet, the installed clips through a second `PlayerBody` in the bandit's armour, the same `Swing` state machine and a second physical `Sword` in the same physics world. His mind (`core/src/ai.rs`) only presses, releases and blocks, as a mouse would. A separate enemy combat system would drift from the player's in feel and in physics.
- **What we took from For Honor, Bannerlord, Kingdom Come and Chivalry 2.** These are the claims checked against sources this session:
  - **For Honor (Ubisoft's 2020 Testing Grounds posts).** Light attacks run about 400–500 ms. The defender sees at least the last 333–400 ms of animation and indicator, about 233 ms of reaction time at the high-level benchmark, and Ubisoft wanted defence to be read rather than reacted to. His wind-ups are therefore 0.30–0.54 s, never shorter than a human can answer, and he varies them so you have to read him.
  - **Chivalry (the series wiki).** Wind-up, release and recovery are separate phases. A wind-up can be cancelled, including by taking damage, but a release is committed. Here, a blow interrupts his uncommitted wind-up, and his strike holds its heading once released, so a sidestep can beat it.
  - **Bannerlord (modding community).** AI combat parameters are computed from weapon skill in `AgentStatCalculateModel`. The exact parameter names were not confirmed.
  - **From general knowledge, not checked this session:** Bannerlord-style chance-based defence; Kingdom Come's pacing and spacing.
  - What follows from these:
    - He perceives your swing 0.22 s late.
    - He answers each attack with a roll: block about half, step back from a fifth, miss the rest.
    - He holds a fighting distance, drifts sideways and steps in during his wind-up.
    - He rests between attacks and punishes openings (a stopped or missed swing, a stagger) with a quicker wind-up.
  - Every value is in `tune.txt` under `bandit.*`.
- **A powered ragdoll that tracks the clip, drawn from the clip while he is steady.** His physical body follows the animated pose through stiffer drives (`Ragdoll::track`), so blades meet the body he shows. A blow softens the drives as before. The drawn body blends to the physical one while he is soft, so a stagger reads through physics, and fully when he dies limp. Drawing the ragdoll at all times put 18 capsules' lag and foot slide on screen during every cut.
- **The player's body is kinematic capsules.** Copies of his own capsules follow your drawn skeleton by velocity. That gives his blade something to land on without simulating the player's body. Your sword already lived in his world, so blade-on-blade contact is one more pair.
- **One damage rule.** Damage is impulse above a floor, times a zone multiplier (head 1.7, torso 1, leg 0.7, arm 0.6, hand 0.35), capped at 45% of health per blow. Measured with both fighters standing still: your cuts on him reach 6–30 N·s and his on you 6–23 N·s. His blade stops dead on your kinematic capsules while yours meets a ragdoll that gives, and the two land on similar scales. It is latched per strike so a blade resting on a body counts once. A blow of 16 N·s or a heavy staggers either fighter. At zero health the fight restarts 4 s later.
- **Measured:** at 1.45 m his cuts and overheads meet a raised guard. From 1.2 m in, a downward cut or overhead can pass it, and a thrust slips under a high guard. His strike distance is therefore 1.45 m and thrusts are 12% of his attacks. While guarding he watches your sword arm, 1.8 m up (`bandit.guard_height`), so his raised blade sits where your level cuts arrive. Watching your chest, as for his own cuts, left most of your cuts passing over his guard to his head: 6% met his blade, against 50% at 1.8 m.
- **No pathfinding yet.** He walks straight at you, so a fence between you stops him. The scripted fights are staged along open ground. Beyond `bandit.aggro` (12 m) he lets you go and waits where he is, so the road out of Riverwood stays quiet.

## 2026-11-26 — Prove the whole road against one direct load, and time it separately

Record three round trips from Riverwood's village road to the stairs at Honningbrew's door on one direct collision load of every cell the road crosses plus a ring. Steer at the placed road surfaces, cobbles, bridge deck and meadery path from `Skyrim.esm`, and use the painted LAND road only where nothing is placed. Survey each waypoint's LAND and support height so a moved or missing placement fails by name.

The gate replays those inputs through the real streaming worker on an offscreen GPU, starting from normal play's 7 × 7 Riverwood block. Before each tick the worker gets every tile it wants at that position, and fades run on simulated time. The resident set at every tick is then the same on any machine, so the gate can demand exact agreement with the direct load and exact geometry on every return. Whether the worker keeps up with a sprinting player is a property of real time. The window bench asserts it as zero held steps, and records the frame times.

## 2026-11-26 — Bring a returning tile's textures back to launch quality

Riverwood's 7 × 7 block came home from Honningbrew with its 4K material sets at 2048 px and never recovered: the uploader picked mips against the 13 road tiles still live at its arrival, so once those retired the world settled at 2,371 MiB tracked against 3,397 MiB at launch, and a later tile reused the reduced copies from the shared texture cache. Re-prepare such a tile in the background once memory allows and swap it in at its current coverage. A live copy is now shared only at the requesting tile's quality or better.

- **The swap briefly holds both copies.** The uploader estimates the re-upload of Riverwood's 4K sets at 2.3 GB beside the 2048 px copies, more than the world budget (three quarters of `KILN_GPU_MB`) leaves free. Measured, the copies added 1.7 GB, so the estimate over-counts textures the new copy ends up sharing. Rather than refine it now, an upgrade may borrow from the quarter reserved for frame targets and drivers, up to seven eighths of `KILN_GPU_MB`, and the tile must settle within the world budget as an arrival must. Measured peak on the Riverwood round trip: 4,098 MiB tracked at the default 6,144 MiB (2,209 MiB at 3,072 MiB with a 2K cap).
- **Textures sharpen in one frame** when the upgrade lands, about two seconds after the tile is fully shown. A per-texture upgrade could hide that and avoid the transient, at the cost of rebuilding material and terrain-array bindings in place.
- **Only while standing still.** An upgrade occupies the worker for about two seconds, so it is requested only when nothing else is loading and the player's velocity is under 0.5 m/s; travel benchmarks showed every tile arriving at the same distance as before.

## 2026-11-26 — Carry the grass canopy past the blades instead of ending the field at 70 m

Beyond Riverwood the biggest difference from the near view was colour, not detail: dense blades stopped at 70 m and the ground behind them was Skyrim's brown land paint, so the tundra around Whiterun read as bare dirt from the Honningbrew overlook and the city wall. Ghost of Tsushima's grass talk (as second-hand accounts describe it) widens and thins blades with distance; matching the ground beyond the last blade to the grass is Kiln's own call. A fourth blade ring reaches the detailed tiles' edge at 110 m, Skyrim's grass tufts go as far, and past them the near terrain and the province paint take the blades' own colour, weighted by the same LTEX grass cover that grows them.

- **Measured, not picked.** The canopy colour and its view independence were matched against rendered blades (`KILN_DEBUG=nograss,canopyall`) on the slope below the overlook and from the wall walk. Blades seen from above show the ground between them, so the ground under the outer rings takes the canopy colour too; otherwise a raised view shows a brown band where the blades thin.
- **This recolours the province.** Every LTEX with `land_grass` cover (tundra, field grass, forest floor, some dirt) now reads golden-green beyond 44 m. That is an art-direction change for the owner to accept. Snow keeps its own colour.
- **Skyrim's LOD normal maps are model space** (red east, green up, blue north), settled by comparing the normal buffer with the LOD mesh's own normals: the other blue sign tripled the difference.

## 2026-11-25 — Preserve the farm and castle between the near cells and the horizon

From Honningbrew the farmhouse roof was visible while its fence, crops and the painted ground beneath it disappeared. Retain reduced material detail for those source placements and share their geometry across regions. Store the original LAND paint and colour in compact controls so the eye can move across the province without loading a full-detail neighborhood for each visible field. Use the authored horizon atlas beyond the distance where the ground tiles read.

Whiterun has a second failure mode. Its exterior castle is a silhouette assembled for distant viewing. Match a child-world building to the exact triangles it replaces and verify the bounds of the whole assembly. The first Dragonsreach replacement was missing the pitched upper roof because the main hall and its towers are separate placements. The repeatable road, river and eastern-wall cameras catch different errors at the same daylight settings.

## 2026-11-25 — Give fine foliage partial coverage in ambient occlusion

On the forest slope north of Riverwood, switching off screen-space occlusion revealed individual blades in a nearly black patch. Turning up skylight alone brought out bark but left the patch dark. Give a depth sample on grass or a cutout spray of needles 30% of a solid surface's weight when estimating the local occlusion horizon. Trunks and rocks still cast full contact shade. A 1.6× gain on diffuse skylight brings out the bark and trail at the existing daylight exposure. The sun, sky image and specular reflections keep their original calibration.

## 2026-11-25 — Preserve a landmark through a tile change

Some Whiterun walls and towers extend across the boundary of the cell that placed them. Skyrim's finest distant object meshes record that owner for each group of triangles. Follow the owner through the transition so the full wall changes detail together. For large exterior buildings with no authored distant mesh, reuse the installed model and small diffuse mips in spatial batches. This gives the gatehouses and approach bridge a silhouette before the detailed tile arrives.

Collision becomes usable as soon as its tile is ready. Rendering blends according to distance and elapsed time, including when the player reverses direction. The Whiterun regression deliberately delays and withdraws real tiles with the eye held still. It checks changes between consecutive images, and compares the settled result with a direct upload. A second pass follows the cobbles in both directions through the normal loader.

## 2026-11-25 — Let the clear sky light the valley

The old height fog hid the edge of the first 400 m of scenery. Below the world's zero height it grew dense enough to turn the Whiterun watchtower and the mountain behind it nearly white. With the province backdrop in place, use the sky model's aerial perspective for land and water. Four metres of optical path per scene metre give the compressed ridgelines some depth. The integral starts at the eye so nearby surfaces stay clear.

The pale streaks in sun-facing grass persisted when shadows were switched off. They came from lighting fine groundcover ribbons as individually reflective surfaces. Both sides now share a clump normal with a broad, low-coverage sheen. Shadow cascades also blend their filtered results through the overlap so a surface receives a continuous shadow as it moves between maps.

## 2026-11-25 — Stream playable cells and divide exterior verification by region

Prepare one incoming tile at a time, upload it on a worker and publish its draw list and collision in the same update. The coarse landscape stays visible until that update. A second eviction distance gives the player room to turn around without immediately reloading the ground they just left.

Derive 12 × 12 verification regions from the installed base game's actual Tamriel LAND records. Each worker can reproduce its own signed region coordinates. The regional audit compares both sides of an edge to the source records so a gap already in Skyrim can be distinguished from a loader error. Keep the timed road as a separate windowed reference with an identical preloaded control.

## 2026-11-25 — Give world streaming a measured road to match

The first reference route follows six placed cobbles through cells `(6, -8)` and `(6, -7)`. Save the actual player inputs from a static round trip and replay them against the candidate collision. The raised road surface and LAND have independent height checks so a missing cobble cannot pass just because the ground underneath still holds the player.

The routine check opens the install index once and builds one 3 × 3 collision neighborhood at a time. It shares reference placement, mesh solidity, terrain triangles and water bounds with the game loader. Skipping textures, grass and distant scenery reduced this local release check from 4.90 s and 2,002 MiB peak working set to 0.38 s and 309 MiB on warm filesystem reads. These timings cover the headless check. In-game crossing frame times belong to the streaming milestone.

## 2026-11-25 — Build toward Tamriel, starting in Skyrim

The owner wants Skyrim, Morrowind, the content of Oblivion and eventually an original Hammerfell to share Kiln's Rust engine. Riverwood stays the reference for movement, combat and graphics. Expanding the playable world gives those systems more places to prove themselves while existing stories can wait for their runtimes. The proposed sequence is in the [world roadmap](ROADMAP.md).

## 2026-11-25 — Read a jump attack at takeoff and show the whole downcut

- Waiting for negative vertical speed turned early taps into ground attacks. The first neutral jump tap now raises the sword immediately and can release at the crest. Jump and click can arrive in either order around the same movement tick. The light downward cuts include more of Skyrim’s shoulder motion before and after contact. A clean stroke finishes low, and an obstruction can still cut it short.

## 2026-11-25 — Carry the jump slash through landing

- A second neutral tap used to choose a different cut on adjacent ticks around touchdown. Descent now selects the opener, and the follow-up uses the finishing side of the blade. A clear cut can flow straight into the return. On contact the sword takes the first quarter of its rebound before the buffered cut can start. An explicit flick can still choose a different direction.

## 2026-11-25 — Use regular one-handed cuts for the descending stroke

- The light down slash waited until release to raise the sword, then stretched two frames of a power attack across the strike. It now starts gathering on the press and uses the installed one-handed diagonal takes. The same takes give the third cut of a chain a visible downward finish on either side. Holding the button can still carry the preparation into the power attack.

## 2026-11-25 — Give a tap its own downward cut

- A downward flick selects a light shoulder-to-low cut. A tap after the jump apex defaults to the same stroke so the player can keep sight of a target below. An explicit side flick wins in the air. The press remembers the choice across landing. The quick cut uses a shorter part of the installed power-attack clip and the regular attack force. Jump height, steering and sword contact still come from physics.

## 2026-11-25 — Let a deliberate camera flick choose a slash

- Walking forward used to select a thrust even when the player swept the mouse to cut. A brief lateral flick now chooses the side on a tap, including buffered taps. A steady camera leaves movement openers available. A held press still selects the overhead.
- Skyrim provides a first-person stab and a standing power attack. The shorter jab uses the stab over a planted stance and the advancing thrust pairs its longer extension with a forward step. Retargeting the stab directly put the armored elbow in front of the opponent. The arm can swivel and the hilt can roll around the blade while its point stays on aim. Both cameras use the equipped body, and all attacks drive the same constrained sword.

## 2026-11-25 — Use Skyrim’s player motion for one-handed combat

- The equipped player uses the installed skeleton and one-handed clips for ready, side cuts and block. A fixed grip alone could hold the sword correctly while the arm still moved awkwardly. The first-person takes frame the hand where the player can see it. The third-person takes keep the stance and gaze suitable for a full body. The resulting pose supplies the unconstrained motion. Kiln retains the physical blade, planted feet and contact response so an obstruction can displace the sword and the arm together.

## 2026-11-25 — Pose the wrist and weapon together

- The old raised pose put the pommel along the forearm and folded the wrist back. Five fingertip distances missed the overlap between the sleeve, cuff and hilt. The overhead now starts beside the shoulder, and the physical sword carries the wrist through a continuous roll on the way down. We check the posed gauntlet from the side as well as from the game camera.
- The thumb closes across the index while the other four fingers hold the wrap. Grip checks use the posed glove and the actual handle, guard and pommel surfaces. The combat filmstrips draw the same equipped player as the game.

## 2026-11-24 — Movement openers and close-up arms

- The player liked the steadier carry and wanted faster, more varied attacks. A tap samples held movement keys on the press. Strafe wins on diagonals, advance chooses the thrust, and standing or retreating keeps the side slash. The shortened windup leaves time to read the blade crossing. A rising return and descending finish reward repeated taps while a hold or middle click can branch out of the chain.
- First-person armour needs a readable silhouette as well as texture detail. We compared six installed kits at the same grip pose and chose the Blades gauntlets and sleeves for their separate finger plates and leather palm. The player material path carries the installed normal map and skinned tangent frame through the same poses as the physical grip.

## 2026-11-24 — Player body and repeatable sword attacks

- Playtesting exposed two separate problems. Camera motion changed which attack started, and the physical blade lagged behind the intended cut even in open space. Taps now alternate sides, a hold chooses an overhead, and the free blade tracks the hand path. Solid scenery contact can end a strike at the blade's actual position.
- Both cameras draw the same installed armour on a grounded player skeleton. The sword socket drives the right wrist, so the player can see the body that is holding the blade.

## 2026-11-24 — Sword handling and blocking

- Sprinting lowers the physical sword and carries it with the player's motion. The original guard could keep spinning after the player stopped. The carry check repeats a sprint, turn and stop both near the bandit and 120 m away.
- A fresh flick chooses the cut. Once it starts, the shoulder keeps the strike heading while the camera remains free. Side and overhead cuts have a compact hand path and a longer blade arc so the player can read the windup and follow-through.
- Held right mouse raises a frontal guard. Its coverage comes from blade contact. A scripted incoming strike lets us check that coverage while the bandit remains passive, as requested.

## 2026-11-24: High-resolution materials (docs/MATERIALS.md)

- **Hybrid route, chosen by the user:** CC0 photo-scanned materials for big tileable surfaces, local AI upscales of the player's own textures for the rest, generated art later where something new is wanted. Everything lands in an override folder outside the repo, keyed by Skyrim texture path. The layout was agreed with the renderer.
- **Tools outside the dependency list:** `matkit` is its own crate with its own lockfile, with no new crates and only a path dependency on `kiln-formats`, so the engine's locked build is untouched. `matkit.py` needs only Pillow and numpy. `texconv` (Microsoft, MIT, signed) and `realesrgan-ncnn-vulkan` (BSD-3) live in `E:\KilnCache\tools`, never installed system-wide; the user approved both downloads.
- **Budgets after SNARK:** per-material size and MB caps, upscales capped by texel density (1024 px/m on the surfaces that use them), one heavy job at a time (a lock), builds keyed by their inputs, and a check that fails on what would draw wrong.
- **Upscales back-project to their source.** Real-ESRGAN alone drifted colour (the check measured 22 dB on pine bark). After two back-projection rounds an upscale shrinks back to its source within 30 dB or better (46 dB on the bark): the model adds detail but never changes colour.
- **Upscale model: UltraSharp,** by side-by-side on thatch, bark, wood, rock and a barrel. realesrgan-x4plus smoothed fibres (thatch read softer than vanilla at 4K), while Remacri and NMKD Siax turned Skyrim's BC compression blocks into visible squares. UltraSharp's licence is non-commercial (CC BY-NC-SA 4.0), which fits outputs that stay on the player's PC. The model files live in `E:\KilnCache\tools` and never ship.
- **Upscales keep Skyrim's shading.** The normal map stays RGB with Skyrim's specular mask in alpha (BC7), and there's no ORM, so the renderer shades them like vanilla, NIF gloss included. An invented gloss-to-roughness map was dropped.
- **Scans only as detail layers, and only where they win a side-by-side.** Replacing a texture outright lost every time: mountains (17 m per UV) looked like clay, and Skyrim's architecture art is chunkier than real scale (0.4 m painted stones against 0.17 m real ones). With the renderer's detail mode, Skyrim's colour and shapes stay and the scan adds fine relief at its true size. That won on the mountains and was neutral to slightly better on land (`detail_albedo` 0.7 keeps Skyrim's ground debris readable). The riverbed lost, with dark blotches through shallow water, so it's upscaled instead. Terrain scans carry `terrain_only`, so mesh decals that share the path keep their cut-outs.
- **Detail scans keep the photo's colour.** The renderer uses only the scan's variation, so no colour match is needed. A colour match (luminance detail around Skyrim's mean, Skyrim's hue) exists in matkit for replace-mode scans, but no live set uses it.
- **Walls stay as they are,** after a 4K test. A rock-grain detail layer on `stonewall01` flattened its painted stones at full strength and barely changed them at half strength. Wood-grain detail would have had to replace the UltraSharp upscale, and the upscale looked better. Running UltraSharp over the 4K wall and shrinking it back only cleaned compression noise. Making walls sharper needs new art, not more processing of Skyrim's.
- **Result for Riverwood:** 91 sets, 2.55 GB on disk. The 86 used in the loaded cells take 2.37 GB of the renderer's 3.7 GB budget, all at full size. Load time is 2.6 s against 1.7 s for vanilla.

## 2026-11-24: How we work

- **Tripwires over rules, after SNARK.** `AGENTS.md` is capped at 40 lines. What must hold is a check in `tools/tripwires.sh`: the core stays libm-only and clock-free, layers point inward, and every dependency is on an allowlist, so a new one needs an entry here.
- **One gate, `tools/check.sh`:** tripwires, core tests, the format probe and the walk test, in order. `--quick` skips the two that need the install.
- **The model rule is enforced in config.** `.claude/settings.json` sets Fable as advisor, and Opus at medium effort as the subagent default. A PreToolUse hook (`.claude/hooks/agent-model.ps1`) refuses any Agent call that doesn't state Opus or Fable and medium effort or higher. The default model isn't forced, because forcing it would rule out Fable. The hook doesn't see forks (they inherit the parent's model), Workflow agents, or side sessions. The user asked for this: "no dumb models".
- **Codex works here too, on the same AGENTS.md.** It has no advisor tool, so it asks Fable through `claude -p --model fable`. The hook doesn't apply to it, so its model bar is written in AGENTS.md.
- **Three docs, one job each.** `DESIGN.md` says what Kiln should be, `ENGINE.md` what is built, and this log why. `BRIEF.md` is the pitch. `CHANGELOG.md` is for players.

## 2026-11-24: Renderer, toward a 2026 look at 4K

- **Deferred, not forward.** Shadows, sky and AO are sampled once per pixel in one compute lighting pass, and the alpha-tested pines only pay for G-buffer writes. Water stays forward, over a copy of the lit frame.
- **Reverse-Z with an infinite far plane.** Depth precision holds at kilometres, which AO, fog and SSR reconstruction need.
- **Physical units, pre-exposed.** The sun is 120 klx above the atmosphere and the exposure is a fixed EV100 (13.2, chosen by looking after the bloom fix), so before and after shots compare. Auto-exposure waits for interiors.
- **Hillaire's atmosphere plus an analytic height fog.** The physical atmosphere barely hazes the 400 m we load, so the fog supplies the valley haze until distant terrain exists.
- **AgX, not ACES.** It keeps hue on bright foliage and sky instead of skewing to yellow and cyan. A mild look (contrast 1.12, saturation 1.1) is a taste setting.
- **Skyrim's specular mapped to GGX** (roughness from glossiness, the normal map's alpha as the mask). The data is Blinn-Phong, and this keeps its intent.
- **NIF tangent and bitangent stored swapped**, verified against UV gradients. The normal-map green channel was settled by a pair of shots.
- **Terrain blends are averaged across quadrant edges**, so the CK's per-quadrant data shows no seams. Up to 14 textures meet in one quadrant, so there are 16 slots.
- **Land textures go in one texture array per block format,** at the smallest size in each group; larger ones drop their top mips. There's no CPU decoding.
- **Offscreen captures render 16 frames**, so a shot shows the converged TAA image, as the screen does.
- **Never dynamically index a `let` array in WGSL:** NVIDIA's Vulkan compiler crashes on what naga emits for it. Use `var`.
- **No new dependencies.** It's still wgpu, glam, bytemuck and png. Shaders are concatenated with a shared `common.wgsl`.
- **Distant land from the install's LOD, terrain from LAND.** The BTO object LOD and BTT tree billboards are Skyrim's own, read as-is. Distant terrain is rebuilt from LAND heights rather than the BTR meshes, because only exact heights meet the loaded terrain without gaps. The LOD terrain textures are kept.
- **Material overrides by texture path, from a folder outside the repo.** Higher-resolution PBR sets (albedo, normal, ORM, material.json) stand in for any Skyrim texture path, meshes and terrain alike, with no mesh edits. Whatever a set lacks falls back to Skyrim's own texture. The layout was agreed with the texture session: DDS only, ORM packing R = AO, G = roughness, B = metal, A = height. A small built-in JSON reader keeps it dependency-free.
- **Detail blending rather than replacing big rock.** Scans at their real size can't stand in for Skyrim's mountain slabs: at the 8.7× tiling they need, the macro cracks become clay. So detail sets keep Skyrim's albedo and normal and add the scan's normal (UDN), an albedo high-pass and roughness. Meshes project it triplanar in world space; terrain projects it planar.
- **Override textures load under a byte budget, ranked by coverage, after SNARK's tiers** (texture share 0.6 of a GPU budget). There's a floor for everyone first, then upgrades by surface area, and Skyrim's own texture wherever the budget runs short. Riverwood's full override set is 4.45 GB against 258 MB of vanilla textures. LRU eviction and a per-frame upload cap wait for streaming; the world loads once today.
- **Dense grass and loose stones are Kiln's call, on top of Skyrim's data** (superseding "grass follows Skyrim's data"). The user wants Crimson Desert ground, not printed textures, and Skyrim's GRAS lists leave Riverwood's main fields bare.
  - Grass: GPU blades where the ground's layers read as grassy, by name: field and tundra grass 1, pine forest 0.85, dirt 0.3, never on roads, rock, river or snow.
  - Stones: on rocks, riverbank, paths and dirt.
  - Skyrim's own GRAS tufts, flowers and ferns still grow on top. The weights live in `land_grass` and `land_stones` in world.rs.
- **Grass placement on the GPU, from a top-down bake, culled by compute.** The bake captures what the terrain shader actually draws (height blend, overrides, vertex colours), which CPU-side blend weights can't. Blades hash from world cells, so they're stable under TAA. A first stateless version, with placement in the vertex shader, worked but repeated placement in all 9 vertices of every candidate; the compute cull draws only survivors.
- **GPU timestamps in the bench.** With other sessions sharing the machine, wall-clock frame times swung from 6 to 10 ms between identical runs. Per-pass timestamps are steady.
- **Snow follows Skyrim's own data and formula, at physical brightness.** Rocks and mountains get snow from their STAT's directional material (MATO), using the weight formula from Skyrim's lighting shader as Community Shaders reconstructs it. A hand-tuned "snow on upward faces" would have ignored the artists' vertex-alpha masks and per-rock falloffs.
  - **Inferred, not observed:** whether the projection vector's sign matters (most point down, a few up; both are taken as snow on top), the noise and texture periods (the record's UV scales read as game units), how the normal dampener applies (as how far snow flattens the rock's relief), and the values for distant snowy objects (the most common rock MATO's).
  - **The STAT's max angle is ignored.** Reading it as "how far the reference may lean" took snow off 12 of 189 refs, and no source we could reach says what it limits.
  - **Brightness:** Skyrim's snow textures are as dark as its rock, so the snow is lifted to the brightness of snow in Skyrim's own distant-land textures. That also hides the seam where loaded land meets distant land. A first lift by absolute brightness also lifted the rock inside snowy-rock textures and made those patches look like camouflage; mixed layers now lift only their snow fully.
- **Vertex alpha cuts out only without Tree_Anim.** Hay and rock overlays need it. Ferns and shrubs carry wind weight in vertex alpha, and using it there made them vanish.
- **(Superseded above.) At first, grass followed Skyrim's data, not a look.** It used the GRAS densities on Skyrim's 20-unit grid, placed once on the CPU for the loaded cells and culled per 16 m tile. Riverwood's main field texture lists no grass in Skyrim.esm or Update.esm, so that ground stayed bare, as in the original. The GRAS tufts still work this way.
- **Water flow from the per-cell flow maps,** two-phase advection of Skyrim's own river normal map. Direction is read as rg = east and north. A debug view (`KILN_DEBUG=flow`) settled the sign: stripes follow the banks on diagonal reaches, and flipping green makes them cross. Downstream versus upstream still wants a look in motion.
- **Bloom is an energy-conserving average of its six levels** (a 4% mix). Summing them first lifted and veiled the whole frame, and the first exposure pick was made on top of that bug.

## 2026-11-24: Milestone 1, walking around Riverwood

- **Direction: a new engine for the player's own Skyrim SE, OpenMW-style.** Native PC, single-player first. SNARK supplies ideas only. The goal is Skyrim that moves and feels right; mods can't get there inside the old engine.
- **Rust, GNU toolchain, no Visual Studio.** Installed rustup with the `x86_64-pc-windows-gnu` host.
- **No extra toolchain install. Four crates are pinned instead:** `libloading 0.8.6`, `parking_lot 0.12.3`, `parking_lot_core 0.9.10`, `winapi-util 0.1.9`. Newer releases use raw-dylib imports, which need a full MinGW `dlltool` plus assembler. These versions ship import libraries. `build.sh` passes `--locked`, so `cargo update` can't undo this.
- **Short build directory** (`%TEMP%\kiln-target`). The session folder's path is long enough to break Windows' 260-character limit inside cargo.
- **Few dependencies.** Formats: `lz4_flex`, `miniz_oxide`. App: `wgpu 24.0.5` and `winit 0.30.12` (exact pins), `glam`, `bytemuck`, `pollster`, `png`. The GPU and window layers aren't worth owning. The small ones (`lz4`, `png`, `pollster`) could become our own code later.
- **Formats from public docs, verified on the install.** niftools nif.xml, OpenMW's loaders. UESP blocks automated reads.
- **Settled by looking:** reference rotation order and NIF matrix layout, each settled by a pair of screenshots (see ENGINE.md).
- **Skinned trees drawn in bind pose.** Wind sway comes later with our own animation.
- **Collision from render triangles,** not Havok data. It's simpler and already loaded. Havok shapes may come in for physics props later.
- **The browser prototype was removed:** JS, three.js, the wasm build and the library models. The core keeps its procedural world as a test map that needs no install.
- **60 Hz movement tick** (was 30 Hz from the browser plan): a feel-first native game can afford it, and the walk test passes at 60.
- **Terrain is always a floor**, whatever its slope; steep terrain pushes back as a wall. Before this, a slope steeper than the walkable limit had no floor and you could sink into a mountainside.
- **Walk speed 5.4 m/s** (was 4.6): the first playtest said walking was a little slow.
- **Cut-out shapes are solid unless they are foliage.** Walkway planks, stair treads and fences are alpha-tested, so excluding every alpha-tested shape left stairs with no treads. Only trees, plants and grass now skip collision.
- **Camera step smoothing:** a critically damped spring from eye toward feet while grounded (13 rad/s, at most 0.6 m of lag). Plain exponential easing still lurched after each step. Jumps and falls are followed exactly.

## 2026-11-24: Milestone 2, part 1: a physical bandit

- **Bodies come from Skyrim's own ragdoll data** in `skeleton.nif`: 18 capsule bodies (masses, damping, friction), 9 ragdoll joints (cone and twist limits) and 8 limited hinges. Havok units are metres. The plane limits aren't read yet; cone and twist are.
- **Skinning convention, settled by measurement:** bone world × NiSkinData bone offset. Raw positions are relative to the mesh's own origin. SSE's shared vertex buffer stores global bone indices, so remapping through partition bone lists changes nothing.
- **Physics: XPBD rigid bodies in `kiln-core`** (Müller 2020, following the author's joint code). Pure Rust on libm, deterministic, 32 substeps, two joint passes. Simulated in a per-character local frame, because f32 at Riverwood's coordinates would make XPBD velocities noisy.
- **Compliant constraints (pose drives, root spring) are three rows on fixed axes,** each with its own accumulated λ and XPBD damping (Macklin 2016). A single row along the error left motion around the target undamped, so a kicked joint orbited forever. Two core tests now guard this.
- **Pose drives are set as frequency and damping ratio,** from the inertia of everything below each joint about its pivot.
- **Gravity compensation:** each joint cancels the weight below it, scaled by muscle tone. Limbs hold their pose without being stiff, and slump when hit.
- **Root assist:** a soft spring plus an upright drive on the pelvis, with gravity feed-forward (the anchor is held g/ω² higher). On a hit, the anchor drifts toward where the body went (`follow`), so a shove reads as a stagger. Unassisted balance is future work.
- **Hits soften the body:** drive compliance multiplies with an impulse-scaled "softness" that decays over `recover` seconds. That's the Euphoria-style moment of lost tone.
- **Stance:** bind pose with hinges kept a margin inside their limits and a relaxed elbow bend. Skyrim's bind rests elbows and wrists exactly on a limit, which made drives chatter. Spine twist ranges are recentred on the bind.
- **Foot capsules are lifted to the boot soles.** Skyrim's reach about 7 cm below them.
- **Live tuning:** `tune.txt` at the project root holds stance, hit and player values, reread within half a second of saving.
- **Self-collision between body parts:** capsule-against-capsule contacts between every pair that isn't jointed together (136 pairs). Each pair is allowed the overlap it has at bind (Skyrim's capsules overlap at the hips and shoulders), so a contact only pushes parts apart when they go deeper than that. The playtest saw arms sink into the torso. Measured: a limp body clips 0.061 m without it, 0.000 m with it.
- **Firmer stance defaults** after the playtest called the body "a little too much like jello": spine 6.5 Hz, legs 5, arms 4, damping ratio 1.3, root 2 Hz, upright 3 Hz, recover 0.3 s.
- **Softening keeps the damping ratio.** Damping is stored as a time constant (2ζ/ω). A hit divides stiffness by `loose` (up to about 19), so ω drops by √loose and the effective ζ dropped with it: 1.3 fell to about 0.35, an underdamped ring in the half second after a hit. The time constants now grow by √loose while softened. Measured as the chest's lean over the pelvis: a hard hit to the head swung back 10% past upright with 2 reversals before, and 0% with none after. A shove knocks him 0.18 m and he recovers in 1.05 s. `--body` now fails if a hit swings back more than 15% or reverses more than once.

## 2026-11-24: Milestone 2, part 2: your sword

- **The sword is a real body in his physics world,** pulled toward the pose the swing wants by a stiff, damped, force-capped spring and drive (the arm: 9 Hz, 700 N, 90 N·m) behind a kinematic anchor. Contact with his capsules stops it and pushes him. A scripted sword sweeping through hit boxes was the alternative; it can't stop on a body or glance off one.
- **One measured number drives the feedback:** the contact impulse the physics reports for each blade-and-body pair (`pair_impulse`). His flinch, the hit-stop, the camera kick and the sound volume all scale from it. The core test checks that the struck body gains exactly the reported momentum (within 5%).
- **Kinematic anchors move by their velocity across the substeps,** so springs pulling on them see their true speed. An anchor teleported once per frame looks 32 times too fast to XPBD damping.
- **A hit reaction on top of the physics:** 2.5 times the contact impulse, aimed horizontally away from you and split between the struck part and his torso. A real body recoils from a cut harder than the blade's momentum alone would move it (a 1.3 kg sword at 25 m/s carries about 15 N·s, which knocks a 70 kg man about 2 cm). Aimed along the impulse itself, a chop pushed him into the ground and read as nothing. Measured: the struck part moves 5 to 23 cm and he recovers in 0.8 to 1.3 s within the wobble limits. `--body` fails if a blow moves what it hits less than 4 cm (10 cm for a heavy one).
- **The arm holds the sword lightly at guard** (0.2 of its strength), so walking into him with the blade raised can't shove him. Checked by the walk-in test with the sword attached.
- **A light strike rebounds on contact; a heavy one drives through for 80 ms first** with 1.8 times the arm's force. Measured blow on the same chop: light 20 N·s, heavy 26 N·s.
- **Directional swings are pure core code** (`kiln-core/src/swing.rs`): mouse motion over the last tenth of a second, snapped to eight directions, or a thrust when the mouse is still. Hold past 0.22 s for heavy. Cut poses use minimum-jerk easing (Flash and Hogan 1985). The grip circles a pivot close to the sword shoulder (0.3 m) and the blade's turn supplies the reach: a wide grip circle sent the hand where a right arm can't go.
- **First-person arms are posed by our own two-bone IK onto the physical sword's grip.** No authored animation: the arm follows the sword. The elbow keeps its bind bend carried round with the arm (a fixed "down and out" hint twisted the arm even at bind). The wrist's twist is spread over the forearm twist bones. The fingers are curled once about the handle's axis.
- **First-person meshes bind in their own pose, not the skeleton file's,** with their origin 1.65 m up at head height. The rest pose comes from the meshes' skin offsets, carried into skeleton space by the rigid move that puts Spine2 where the skeleton has it.
- **SSE skin partitions: trust the global "triangles copy".** On the first-person meshes the partition triangles mapped through the vertex map join the wrong vertices (mean edge 5 times too long); on third-person meshes all readings agree. Settled by measuring edge lengths per reading.
- **Sound is our own mixer on winmm's waveOut,** linked from the GNU toolchain's bundled `libwinmm.a`, so nothing to install. Three 20 ms buffers, about 60 ms latency. Skyrim's own WAV files from the install, resampled and panned. WASAPI can replace the backend without changing callers.
- **Hit-stop and camera kick:** 35 to 110 ms of held world, and a critically damped kick against the swing, both scaled by the landed blow, once per swing. The kick spring steps in 4 ms slices, since a single explicit step at 22 rad/s diverges below about 27 fps.
- **Skin meshes without vertex normals get smooth ones rebuilt from their triangles.** Skyrim lights bare skin with model-space normal maps, so those meshes carry no normals, and the default straight-up normal shaded them flat white.
- **Combat values live in `tune.txt`,** and settings added since a player's file was written are appended to it with their defaults, never overwriting the player's own values.

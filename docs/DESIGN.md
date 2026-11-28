# Kiln: what it should be

Kiln is a native Rust RPG engine for playing across Tamriel. The first place is Riverwood. The ambition is to explore Skyrim, Morrowind and the world of Oblivion with one set of movement, combat, magic and world systems, then use those same systems to build Hammerfell. A player arriving in a new province should recognize the place, keep control of their character and find something worth doing there.

**Next playable goal.** Leave Riverwood on foot, cross its bridge, follow the road to Honningbrew Meadery and come home in the same session. The engineering steps and acceptance checks are in the [world roadmap](ROADMAP.md). The [engine notes](ENGINE.md) describe what runs today. The [decision log](DECISIONS.md) records why.

## The bar

In the user's words:
- **"How Elder Scrolls 6 needs to play."** Cut no corners. Magic, weapons and armour are smooth, and weighty when they should be.
- **Graphics at "Crimson Desert level"** at 4K, holding 60 fps or better on the user's RTX 4080 SUPER.
- **"Be smart about this... in a way that isn't going to make my PC blow up."** Keep within budgets for VRAM, RAM and disk, and degrade gracefully when they're tight. C: is nearly full, so big caches go to E:.
- **"We can do anything now."** Where Skyrim's own data falls short, as with its 2011 textures, make better.

When the correct approach and a quick stand-in differ, take the correct one, and research it first. Still slice the work so each step can be seen and played.

## Settled

- **Native PC first, single-player first.** Written in Rust, reading the player's own Skyrim Special Edition install, like OpenMW does for Morrowind.
- **SNARK supplies ideas only.** None of its code.
- **Combat** works in first and third person. The first opponent is a bandit. All four of these matter: weight and impact, skill and timing, real weapon physics, and smart enemies.
- **Bodies react through Kiln’s physics.** The player can use one-handed combat poses and swings from the installed Skyrim skeleton. The physical sword and its contacts determine where the hand finishes.
- **Quests run as authored, and the weak ones get better.** By default Skyrim's own quests, dialogue and scripts run from the install. Some questlines are to be reimagined on that same framework of stages, aliases, dialogue, conditions and scripts. The owner named the Companions, the College of Winterhold and the Civil War: "all of those quest are just so bad and the civil war quest is just so inconsequential it's sad ... we can do better than what was given to us for sure." What better means for each is the owner's call, and none is rewritten without asking.

## Pillars, in order

| | Good means | Proven by |
|---|---|---|
| **1. Movement** | Weight and momentum. Feet that plant. Real climbing, jumping and sprinting, not a floaty capsule. | `--walk` on Riverwood's real geometry, then the user playing it |
| **2. Combat** | Hits land with impact and enemies react. No swinging at air. | scripted hit checks, film strips, play |
| **3. Bodies** | Euphoria-style: bodies stumble, brace and get knocked around. Muscle tone drops on a hit and comes back. The bandit keeps his balance through physical responses. | `--body` checks and film strips |
| **4. World and AI** | NPCs with goals and lives, and a world that keeps moving when you're not looking. | `--npc-day` follows Embry through a full Riverwood day, a Trader visit and a mid-walk reload |

The feel comes first. A pillar higher in the list wins a conflict with one below it.

## What carries across Tamriel

- **A place keeps its identity.** Preserve the terrain, architecture, routes, local characters and established stories supplied by each game. New lighting and materials should still let a returning player recognize a place from the road. Hammerfell adds original places, encounters and assets. Province connections and the treatment of different eras can be settled when two regions actually run.
- **Choose systems by playing them.** Candidates include Morrowind's spellmaking, Oblivion's NPC schedules and Skyrim's freedom to switch between a weapon and a spell. Give each idea a small encounter. For spellmaking, build a spell from two effects, see its cost, cast it on a target and feel whether the result justifies that cost. Adopt or revise the system after playing it. Full quest and dialogue compatibility comes later.
- **Ordinary hardware belongs in the design.** Keep the 4080 SUPER as the 4K visual reference. Also take the same trip at 1080p with smaller textures and shorter detail distances. Movement, collision and interactions must survive that reduction. Set a minimum PC spec after measuring the trip on a named, less powerful machine.

## Shape

Ideas borrowed from SNARK, built fresh in Rust.

- **One shared, deterministic simulation.** `kiln-core` runs the movement, bodies and combat. It uses libm maths, a fixed 60 Hz tick, seeded randomness and no clocks, so the same inputs give the same bits on any machine. The procedural test world and the Skyrim world run the same code. That keeps multiplayer possible later without a rewrite: client and server would run the same maths, the client predicting and the server deciding. It also keeps replays possible. Tripwires 6 and 7 hold the line.
- **Layers point inward.** `formats` reads the install and knows nothing else. `core` is the sim and knows nothing of files or screens. `script` runs the install's compiled scripts and knows only `formats`: every engine function a script calls comes from its host. `app` joins them to the window and the GPU.
- **Live tuning.** Every feel value is a number you can change while playing and feel at once (`tune.txt` today). Nothing should need a restart to tune.
- **Spend precision where it matters.** Split the tick and frame budgets between jobs on purpose. The player's feet and a sword hit need exactness; a distant banner, smoke or a far NPC's errand does not. Things degrade by tier under load, such as textures dropping from 4K to 2K to 1K by skipping mips, instead of stuttering.
- **The player's install is the content.** The engine reads it at runtime. Upgrades such as 4K materials live outside the repo in override folders keyed by Skyrim's own paths, so nothing is redistributed.
- **Every feature gets a scripted trip.** Like `--walk` and `--body`, a check plays the feature on real data and fails loudly. Visual work is also judged by eye from `--shot` images.

## Look

Skyrim's places and palette, lit like a modern game: HDR with a filmic tonemap, physically based shading fed from Skyrim's own maps, stable cascaded shadows, an atmospheric sky with aerial perspective, ambient occlusion, temporal anti-aliasing and blended terrain. Textures take the hybrid route the user chose: CC0 4K scans for big surfaces such as terrain, rock and wood, and local upscales of the user's own textures for the rest, kept on their PC. Following SNARK, the material pipeline has hard budgets per texture and a fixed VRAM share, and falls back to Skyrim's own texture when that share is full. It runs one heavy job at a time, caches by content so nothing is redone, and has a check that fails bad output.

## Open questions

Each of these is direction only. Ask the user before building any of them.

- **Content packs:** SNARK-style packs that add or override items, creatures and scenes.
- **An in-game admin panel:** live tuning and world editing beyond `tune.txt`.
- **Rewind:** recorded positions you can scrub back through, for debugging and admin.
- **Agent players:** programs that play as players, useful as automated testers.
- **Multiplayer,** on the shared sim.
- **A wiki generated from the game's own data.**

Started: a Papyrus interpreter for Skyrim's scripts and quests runs the install's compiled scripts against a stand-in host. The engine functions, and quests in the game, are not started (see `ENGINE.md`).

## Off the table

- No Bethesda files in this repo, ever.
- No redistributing game content. Renders of it stay in the ignored `shots/` folder.

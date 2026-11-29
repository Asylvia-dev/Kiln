# Changelog

What changed for someone playing, newest first. One line per change, in a player's words.

## 2026-11-28

- You start in Riverwood with nobody on top of you. The bandit waits 18 metres ahead and takes you on when you walk up to him. `bandit.waits` in `tune.txt` sets the distance.
- A steady walk advances by steady steps instead of following each frame's uneven timing (`frame.average` in `tune.txt`; 1 is the old behaviour). The game still draws fewer frames than a 240 Hz display shows, so motion is not fully smooth yet.
- Walking off a ledge no longer drops your view in a single frame as the fall begins.
- The clouds no longer shift when you move without turning.
- Magicka, health and stamina meters sit along the bottom of the screen. Each appears when it drops or a fight starts and fades once it is full.
- A compass runs along the top of the screen and turns with you. Once the bandit has taken you on, a red mark shows which way he is, and his health and name sit under the compass.
- Look at a door or a loose item within reach and the screen says what E will do: "E Open, Riverwood Trader", "E Take, Iron Mace". Looking at Embry shows his name.
- A small crosshair marks the middle of the view.
- The HUD keeps its place and its sharpness at any window size, and stays in the middle on an ultrawide display.
- The HUD is Skyrim's own: the compass with its knotwork ends, the framed magicka, health and stamina meters, the enemy's bar and the brackets round his name, the crosshair, and the game's Futura lettering, all read from your install.

## 2026-11-27

- You can shrink Kiln to a tiny window, minimise it and restore it without crashing. The game pauses while minimised.
- Loading a save after Embry’s schedule changes keeps your possessions, location and time of day. He resumes his current routine at that hour.
- Loose meshes, textures, sounds and string tables under Skyrim’s Data folder override the active plugins’ archives when you start Kiln.
- Kiln warns at startup when a plugin you marked active in `plugins.txt` is missing from Data.
- Kiln explains which plugin prevents startup and how to fix its load order or installation.
- Play can continue when spellcasting or Riverwood’s resident cannot load. The console identifies the unavailable feature.
- Loading a save skips a changed pickup and restores the other stacks. Skyrim-only saves keep the original format.

## 2026-11-26

- A tree removed by a later plugin also disappears from the distant view.
- Saves remember which plugin owns a place or item, so a carried stack survives changes to plugin slot numbers.
- Update.esm, Dawnguard, Hearthfire, Dragonborn and installed Creation Club content now supply terrain, objects, item names, spells and navigation in their installed order. Update.esm thickens the grass and adds ferns around Riverwood. Fishing adds gear, a rod and a book at the waterfront.
- Parts of a heavily instanced modded mesh stay visible when they share a name with an earlier part.
- Modded objects can keep their geometry and textures when an exporter leaves an incorrect size or an incomplete texture list.

- Candlelight and hearthlight flicker across the Riverwood Trader counter and the Sleeping Giant Inn, casting shadows from furniture and people.
- A spell that lands after you fall can still kill the bandit while your death camera and restart timer continue.
- Your left-hand sword returns to its grip after a door or debug flight, and restarting indoors no longer refills magicka.
- A charged release reports when the player hand model is unavailable and keeps your magicka.
- Switching the off hand to a spell mid-cut releases guard and leaves the next sword attack available.
- The spellmaker skips installed effects and carriers with invalid damage or flight data.
- Cast with either hand inside Whiterun and keep your equipped spell and remaining magicka when you cross the gate.
- Loading a save after you fall restores full magicka along with your health for the new round.
- The chase camera stays above the ground when you look up, and a nearby wall or fighter behind your casting hand can no longer pull your shot backward.
- Equip a sword or a charged spell in either hand. Aim and release a bolt from your palm while the other hand keeps its own pose and action.
- Open the spellmaker with M to combine two installed damage effects, choose their carrier, compare the cost with your magicka and equip the result.
- If a release costs more magicka than you have, the HUD shows the cost and the amount available.
- Spell hits take health and can stagger the bandit. The charge, flying missile and impact illuminate nearby surfaces.
- Embry eats at the Sleeping Giant Inn, spends the day outside and walks back in the evening. His day continues while you are away and resumes when you load your save.
- Start at a particular hour with `--start-hour 0..23` and add `--clock` to show the in-game time.
- Press E within reach of Embry to see his name.
- The bandit finds his way to you: he walks round fences, rocks and houses on Skyrim's own navigation paths, and once he has taken you on he chases you through Riverwood.
- When you die, your body falls limp through the same physics as his, and the camera rides your head down so you see the fall and watch him from the ground.
- Press E at Whiterun’s main gate to enter the city. Walk through the Plains District to the market, look up at Dragonsreach, and use the gate to return to the tundra.
- Save inside Whiterun with F5. F9 or a fresh launch with `--load` restores your spot and heading inside the walls.
- Walk past the textured lighthouse, boardwalks and houses of Seyda Neen with `--world morrowind`.
- Explore the wooded shore at the Imperial Prison sewer exit with `--world oblivion`. Both worlds accept `--cell X Y` and use your usual movement controls.
- Walk through the doors of the Riverwood Trader and Sleeping Giant Inn and return where Skyrim places you outside.
- Press E to take a loose item in reach. Its name appears on screen and I browses what you carry. E still shoves when there is nothing to activate.
- F5 saves your place and inventory. F9 or `--load <file>` brings you back with the same items in your pack and their old spots empty.
- On even ground, walking, sprinting and looking around are smooth: your body and sword no longer jump with every stride or lag behind as you turn, and the bandit walks and turns without jerks. Stepping down a big ledge still jolts, though less than before.
- Run `--magic` to see what a fire-and-frost spell costs, how hard it hits the Riverwood bandit and which effect reaches a second target.
- Kiln can replay a walk up to Seyda Neen’s lighthouse and the Imperial Prison sewer exit using the terrain and walls from your installed games.
- The bandit fights back. He closes in, circles at sword's length and attacks with the same cuts, thrust and overhead as you. Each attack has a wind-up you can read, and its direction and timing vary.
- He raises his guard against some of your swings and steps back from others. When your swing is stopped or misses, he presses in.
- His blade stops on your raised guard and on scenery, just as yours does.
- A hard blow or an overhead staggers him through his body, and he gathers himself before he fights on. A hard blow staggers you too.
- Health for both of you: a blow costs more the harder it lands, and most on the head. At zero health the fallen fighter goes down, and the fight starts over a few seconds later. R restarts it at once.
- Two thin health bars, yours at the bottom and his at the top, appear only while you fight.
- New fight settings in `tune.txt`: the bandit's reactions, guard and wind-up times, health and damage.
- Launch with `--road-trip-bench` to watch three round trips from Riverwood over the bridge to the steps of Honningbrew Meadery's door and home, walking and sprinting, on ground that streams in as you go.
- Riverwood's textures are as sharp after a trip to Honningbrew and back as when you started, instead of getting blurrier with every return.

- The grassland around Whiterun stays grassy into the distance instead of turning to bare brown ground past the nearby fields, and distant hills show more of their shape.

- High wispy cloud fades out softly at its edges instead of ending in a straight wall of cloud.

## 2026-11-25

- From the Honningbrew road you can see the farm fences, planted ground and individual pines below Whiterun, the pitched upper roofs of Dragonsreach, and banks of cloud along the mountain skyline.

- On the sun-facing road, individual cobbles catch the light while the dirt between them stays dark.

- Bark, grass and stones are easier to see under the pines as you come in from a sunlit road.

- Whiterun’s gatehouses and outer walls are visible farther down the road, and their detail builds gradually as you walk up or turn back. Launch with `--whiterun-play` to walk the approach.

- Looking toward the sun, you can see the pines, towers and snowy ridges across the valley. Backlit grass keeps its colour as you turn.

- You can walk past the edge of Riverwood's starting area into the surrounding Skyrim exterior. Launch with `--road-play` to start on the cobbles leading toward Honningbrew.

- Jump and tap to slash down, including while moving forward. An early tap raises the blade on the way up and cuts as you start falling. Grounded down slashes now sweep from a higher hand to a lower finish.

- Tap again just before or after landing a jump slash to bring the blade back up from its low finish. If it catches, the next swing comes from the side where it stopped.

- A quick down slash starts moving as you press, cuts diagonally from the shoulder and links into the next swing. Three ordinary taps now visibly finish with a descending cut from either side.

- Flick down and tap to slash down from your shoulder, or tap as you start falling from a jump. A sideways flick still cuts across. Your knees lift in the air and the camera follows the descent smoothly.

- Flick left or right as you tap to cut that way, even while advancing. A steady forward tap thrusts, middle mouse gives a shorter jab, and holding left mouse raises a chop. All three use installed Skyrim animations and the same physical sword as the slashes.

- Your ready stance, block, alternating slashes and sidestep cuts now use Skyrim’s sword animations on your equipped body. The glove sits closer around the hilt, and the sword still catches on scenery.

- Raising the sword for an overhead now lifts the hand beside your shoulder. The wrist follows the forearm and the pommel clears the cuff as the blade comes down.

## 2026-11-25

- The right hand now lifts the sword beside your shoulder. The pommel clears the cuff and the thumb closes across the index finger as you hold, cut and block.

## 2026-11-24

**Looks**
- New lighting: a real sky and sun, soft shadows that sharpen where objects meet the ground, and haze in the distance.
- Stone, wood and bark show their surface relief, and wet or polished surfaces catch the light.
- The ground blends grass, dirt and stones the way the original map painted them, with no hard seams.
- Corners and crevices darken naturally. Edges are smooth, with no jaggies, and bright light glows softly.
- The river reflects the bank and the bridges, and you can see into its shallows.
- The world no longer ends at the edge of Riverwood: mountains, forests and Bleak Falls Barrow stand on the horizon, blue with distance.
- Grass, ferns, flowers and riverbed kelp grow where the map says they do, and sway in the wind.
- Meadows and forest floors are thick with real grass, blade by blade, in clumps that bend out of your way as you walk through them.
- Loose stones and pebbles lie on paths, riverbanks and rocky ground.
- The river flows: ripples run downstream along its course and bend around rocks.
- Snow lies on the mountains and rocks again: on ledges, peaks and the tops of boulders, as the original placed it. Snowfields on the slopes are white instead of grey.
- Hay piles are soft mounds with frayed edges instead of jagged flat cards.

**Combat**
- Your sword lowers slightly when you sprint. Starting an attack eases you toward walking speed.
- Tap left mouse while advancing to thrust, while sidestepping to cut that way, or while standing to slash. Two more taps link a rising return and a descending finish. Hold and release for an overhead, or click middle mouse to jab.
- Hold right mouse to raise your sword across your chest and block from the front.
- Fitted leather gloves, steel finger plates and matching sleeves move with your hands. Their surface detail catches the light as the wrists turn. Look down for your boots, or press V for the full body.
- The blade follows the swing in open space. A solid hit on scenery ends the cut where it lands. Brushing past an obstacle still lets the blade slide.
- Skin is lit properly: your arms and the bandit no longer look flat and chalky.
- New sword and combat settings in `tune.txt` (added to your file without touching your own values).
- Hits land with weight: a moment of hit-stop, a jolt of the camera and Skyrim's own blade sounds, louder the harder you hit.

**Bodies**
- A bandit stands in Riverwood, built from your own install's skeleton and armour.
- Shove him with E or hit hard with Shift+E: he staggers, loses his footing for a moment and recovers. R stands him back up.
- Walking into him pushes him.
- Grass parts around his feet as well as yours.
- His arms and legs no longer pass into his body.
- He's firmer: a hit rocks him and he comes back without wobbling.
- Edit `tune.txt` while playing to change his muscles, how hard hits land, and your own walk, sprint and jump.

**Riverwood**
- Walk around Riverwood loaded straight from your Skyrim install: terrain, about 2,700 objects, pines, the river and both bridges.
- Walk, sprint, jump and swim with weight and momentum.
- Stairs and walkways can be climbed. You walk under bridges and roofs.
- Walking is a little faster, and the camera glides up steps instead of jerking.

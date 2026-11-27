//! Replay the game-window commands against the actual Riverwood fight. A matched no-release
//! run isolates the bolt's impulse and displacement from the bandit's own walking and animation.
use crate::{casting::{Casting, Edge}, collision::Collision, fight, fight_check, start_yaw,
    to_local, tuning::Tuning, world::{WorldData, WorldFiles}, Body};
use glam::Vec3;
use kiln_core::{health::Zone, m::V3, magic::Equipped, player::Ground, swing::{self, CutAim, Footwork, Swing}};
use kiln_formats::{bsa::Archives, esm::MergedIndex, magic::MagicRecords};
use std::{error::Error, path::Path, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
enum Trial { Cast, Hold, Dual, Lethal, Splash }

struct Frame {
    parts: Vec<(V3, V3)>, // position and linear momentum, measured after all impacts
    drawn: Vec<V3>,
    bits: Vec<u32>,
}

struct Trace {
    frames: Vec<Frame>,
    hit: Option<(usize, usize, V3)>,
}

struct Scene<'a> {
    data: &'a Path,
    index: &'a MergedIndex,
    world: &'a WorldData,
    ground: &'a Collision,
    feet: Vec3,
    yaw: f32,
    arch: Archives,
    records: MagicRecords,
}

fn button(hand: usize, down: bool) -> Edge {
    Edge::Button { hand, down, feet: Footwork::Standing, flick: None }
}

impl Scene<'_> {
    fn upward_cast(&self) -> Result<(), Box<dyn Error>> {
        let t = Tuning::default();
        let mut b = fight_check::build(&self.arch, self.ground, self.feet, self.yaw, &t);
        let cast = Casting::load(&self.records, self.feet)?;
        let book = crate::spellmaker::Spellmaker::new(&cast)?;
        let mut live = crate::live_magic::LiveMagic { cast, book, shoulder: 0., previous_shoulder: 0. };
        let mut body = Body::at(self.ground, self.feet.x, self.feet.y, self.feet.z);
        body.third = true;
        let (mut swing, mut cut_aim, mut last, mut landed) = (Swing::new(), CutAim::default(), swing::guard(), false);
        swing.tune = t.swing;
        let cam = crate::Camera { pos: body.eye(1.), yaw: self.yaw, pitch: 60f32.to_radians(), fov_y: 70f32.to_radians() };
        let d = cam.dir();
        let gaze = V3::from_arr([d.x, -d.z, d.y]);
        live.book.key(winit::keyboard::KeyCode::Digit2, &mut live.cast);
        live.cast.queue(button(0, true));
        let release = live.book.composed.charge_ticks() + 2;
        for tick in 0..=release {
            body.tick(self.ground, 0., 0., self.yaw, 0);
            if tick == release {
                let eye = body.eye(1.);
                let right = Vec3::new(cam.yaw.cos(), 0., -cam.yaw.sin());
                let raw = eye - d * 3.5 + Vec3::Y * 0.3 + right * live.shoulder;
                let lens = crate::live_magic::chase_eye(self.ground, eye, &cam, live.shoulder);
                let floor = self.ground.floor(raw.x, eye.y, raw.z);
                assert!(raw.y < floor && lens.y > self.ground.floor(lens.x, eye.y, lens.z));
                live.cast.queue(button(0, false));
            }
            let mut you = fight::You { body: &mut body, swing: &mut swing, cut_aim: &mut cut_aim, last_pose: &mut last,
                landed: &mut landed, cam_yaw: self.yaw, cam_pitch: cam.pitch, sprint_held: false };
            live.tick(Some(&mut b), None, &mut you, self.ground, &t, &cam);
        }
        let bolt = live.cast.bolts.first().ok_or("steep upward cast failed to leave the palm")?.body();
        let rise = bolt.x.z - live.cast.palms[0].palm.z;
        let alignment = bolt.v.norm_or(V3::ZERO).dot(gaze);
        assert!(rise > 0.3 && alignment > 0.95, "upward cast rose {rise:.3} m with gaze alignment {alignment:.3}");

        // Put a real target capsule between the lens and the palms. The same near clip
        // must work even without terrain to shorten the arm, in either hand.
        let chest = b.rd.phys.bodies[b.rd.com_body].x;
        let centre = b.rd.origin + Vec3::new(chest.x, chest.z, -chest.y);
        let lens = centre - d * 0.8;
        for i in 0..2 {
            live.cast.caster.hands[i].equip(Equipped::Spell(live.book.composed.clone()));
            live.cast.palms[i].palm = to_local(live.cast.origin, centre + d * (1.2 + i as f32 * 0.1));
            live.cast.palms[i].aim = gaze;
        }
        let aim = crate::live_magic::aim(&live.cast, Some(&b), self.ground, lens, &cam);
        assert!(aim.iter().all(|a| a.dot(gaze) > 0.99), "a capsule behind the palms reversed aim");
        println!("PASS looking up 60 degrees in Riverwood: the chase lens clears the ground, the released bolt rises {rise:.3} m on its first tick (gaze dot {alignment:.3}), and a fighter behind both palms cannot reverse aim.");
        Ok(())
    }

    fn trace(&self, trial: Trial, shots: Option<(&Path, (u32,u32))>) -> Result<Trace, Box<dyn Error>> {
        let t = Tuning::default();
        let mut b = fight_check::build(&self.arch, self.ground, self.feet, self.yaw, &t);
        assert!(b.player.as_ref().unwrap().spell_clips_loaded(), "installed one-handed spell animation tracks");
        let forward = Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos());
        let mut home = self.feet + forward * 7.0;
        home.y = self.ground.floor(home.x, self.feet.y + 1.0, home.z);
        b.home = home;
        b.fight.as_mut().unwrap().stage(home, b.yaw, 171);
        fight::restart(&mut b, self.ground, &t);
        if trial == Trial::Lethal {
            // A wounded fighter takes exactly the same torso hit, this time crossing zero.
            b.fight.as_mut().unwrap().foe.health.strike(50.0);
        }
        let mut body = Body::at(self.ground, self.feet.x, self.feet.y, self.feet.z);
        body.streaming = true;
        let mut casting = Casting::load(&self.records, self.feet)?;
        let mut recorder = match shots {
            Some((path, size)) => Some(crate::cast_shots::Recorder::new(self.data, self.index, &self.records, self.world, &mut b, &casting, path, size)?),
            None => None,
        };
        let (mut swing, mut cut_aim, mut last, mut landed) = (Swing::new(), CutAim::default(), swing::guard(), false);
        swing.tune = t.swing;
        let mut book = crate::spellmaker::Spellmaker::new(&casting)?;
        let spell = if trial == Trial::Dual {
            // Two affordable recipes must actually launch simultaneously, each from its own palm.
            let i = casting.catalog.iter().position(|c| c.name == "Ice Spike").unwrap();
            casting.recipe([i, i], i)?
        } else { book.composed.clone() };
        let pool = casting.caster.magicka;
        let chest = b.rd.names.iter().position(|n| n.contains("Spine1")).ok_or("no physical chest")?;
        let release = 45usize;
        let mut trace = Trace { frames: Vec::new(), hit: None };
        let (mut hits, mut airborne, mut sword_started) = (0, 0, false);
        let mut seeds = Vec::new();
        let mut deaths = 0;
        let mut restarts = 0;
        let mut sight = None;
        let restart_wait = if trial == Trial::Lethal { (t.fight.restart * 60.0).ceil() as usize } else { 0 };
        for k in 0..release + 28 + restart_wait {
            if k == 0 {
                if trial == Trial::Dual {
                    casting.queue(Edge::Equip(0, Equipped::Spell(spell.clone())));
                    casting.queue(Edge::Equip(1, Equipped::Spell(spell.clone())));
                } else {
                    assert!(book.key(winit::keyboard::KeyCode::Digit2, &mut casting));
                }
                // A tap between two physics ticks must not grant a full tick of charge.
                casting.queue(button(0, true));
                casting.queue(button(0, false));
            }
            if k == 1 { for i in 0..2 { casting.queue(button(i, true)); } }
            if k == release {
                if trial != Trial::Hold { casting.queue(button(0, false)); }
                casting.queue(button(1, false));
            }
            let target = b.rd.phys.bodies[chest];
            let target_pos = to_local(casting.origin, b.rd.origin) + target.x;
            let eye = to_local(casting.origin, body.eye(1.0));
            let view = (target_pos - eye).norm_or(V3::Y);
            let (yaw, pitch) = if trial == Trial::Splash { (self.yaw, -34f32.to_radians()) }
                else { ((-view.x).atan2(view.y), view.z.asin()) };
            let mut cam = crate::Camera { pos: body.eye(1.0), yaw, pitch, fov_y: 70f32.to_radians() };
            if trial == Trial::Splash {
                cam.pos = crate::live_magic::chase_eye(self.ground, cam.pos, &cam, crate::live_magic::shoulder_side(&casting));
            }
            let mut aim = crate::live_magic::aim(&casting, Some(&b), self.ground, cam.pos, &cam);
            if trial == Trial::Splash && k == release {
                let d = cam.dir();
                let distance = self.ground.raycast_distance(cam.pos, d, 40.0).expect("Riverwood ground under crosshair");
                let point = to_local(casting.origin, cam.pos + d * distance);
                let palm = casting.palms[0].palm;
                let miss = (point - palm).cross(aim[0]).len();
                let far = (to_local(casting.origin, cam.pos + d * 40.0) - palm).norm_or(V3::Y);
                let far_miss = (point - palm).cross(far).len();
                assert!(miss < 0.005 && far_miss > 0.25,
                    "charged socket's ray misses crosshair by {miss:.3} m (40 m plane misses by {far_miss:.3} m)");
                sight = Some((point, far_miss));
            }
            if trial == Trial::Dual { aim[1] = V3::Z; }
            body.tick(self.ground, 0.0, 0.0, yaw, 0);
            let hp_before = b.fight.as_ref().unwrap().foe.health.hp;
            let mut you = fight::You { body: &mut body, swing: &mut swing, cut_aim: &mut cut_aim, last_pose: &mut last,
                landed: &mut landed, cam_yaw: yaw, cam_pitch: pitch, sprint_held: false };
            let events = casting.tick(&mut b, &mut you, self.ground, &t, aim);
            if let Some(r) = &mut recorder { r.tick(self.ground, &b, &body, &cut_aim, yaw, pitch, &casting)?; }
            if k == 0 {
                assert!(casting.caster.hands[0].charge().is_none() && casting.bolts.is_empty());
                assert_eq!(casting.caster.magicka.to_bits(), pool.to_bits());
            }
            if k == release - 1 {
                assert_eq!(casting.caster.hands[0].charge(), Some(spell.charge_ticks()));
                assert_eq!(casting.caster.magicka.to_bits(), pool.to_bits());
            }
            if k == release {
                let n = match trial { Trial::Cast | Trial::Lethal | Trial::Splash => 1, Trial::Hold => 0, Trial::Dual => 2 };
                assert_eq!(casting.bolts.len(), n, "each successful release must begin in free flight");
                assert!((casting.caster.magicka - (pool - n as f32 * spell.cost())).abs() < 0.001);
                for (i, bolt) in casting.bolts.iter().enumerate() {
                    assert!(Arc::ptr_eq(bolt.spell(), &spell), "preview and release must share the recipe");
                    let palm = casting.palms[i];
                    let dir = bolt.body().v.norm_or(V3::ZERO);
                    assert!(dir.dot(palm.aim.norm_or(V3::ZERO)) > 0.999, "launch followed the sampled palm");
                    let travel = bolt.body().x - palm.palm;
                    assert!(travel.dot(dir) > 0.1 && travel.cross(dir).len() < 0.006);
                    seeds.push(bolt.visual_seed);
                }
                if n == 2 {
                    assert_ne!(seeds[0], seeds[1]);
                    assert!(casting.bolts[0].body().v.norm_or(V3::Y).dot(casting.bolts[1].body().v.norm_or(V3::Y)) < 0.8);
                    assert_eq!(b.rd.phys.bodies[b.sword.body].radius, 0.0);
                }
            }
            if trial != Trial::Dual && k >= release && events.iter().any(|e| matches!(e, fight::Event::Swing { yours: true, heavy: true, .. })) {
                sword_started = true;
            }
            if !casting.bolts.is_empty() { airborne += 1; }
            if events.iter().any(|e| matches!(e, fight::Event::FoeDown)) {
                deaths += 1;
                let fight = b.fight.as_ref().unwrap();
                assert!(fight.foe.health.dead() && fight.over.is_some_and(|(_, you)| !you));
                assert!(fight.foe.sword.pairs.clone().all(|k| b.rd.phys.self_pairs[k].2 > 0.0));
            }
            if events.iter().any(|e| matches!(e, fight::Event::Restart)) {
                restarts += 1;
                assert_eq!(b.fight.as_ref().unwrap().foe.health.hp, t.fight.damage.max);
                assert_eq!(casting.caster.magicka, pool);
            }
            let mut bits = vec![casting.caster.magicka.to_bits(), b.fight.as_ref().unwrap().foe.health.hash()];
            for palm in casting.palms { bits.extend(palm.palm.arr().map(f32::to_bits)); bits.extend(palm.aim.arr().map(f32::to_bits)); }
            for bolt in &casting.bolts {
                bits.push(bolt.visual_seed);
                bits.extend(bolt.body().x.arr().map(f32::to_bits));
                bits.extend(bolt.body().v.arr().map(f32::to_bits));
            }
            for burst in casting.bursts.iter().filter(|burst| burst.age_ticks == 0) {
                if trial == Trial::Splash {
                    let (point, far_miss) = sight.expect("sight recorded on release");
                    let contact = burst.impact.point;
                    let position = casting.origin + Vec3::new(point.x, point.z, -point.y);
                    let floor = |dx: f32, dz: f32| self.ground.floor(position.x + dx, position.y + 0.2, position.z + dz);
                    let normal = kiln_core::m::v3(floor(-0.025, 0.0) - floor(0.025, 0.0),
                        floor(0.0, 0.025) - floor(0.0, -0.025), 0.05).norm_or(V3::Z);
                    let dir = burst.direction;
                    let incidence = dir.dot(normal).abs();
                    assert!(incidence > 0.3, "ground trial requires a non-grazing floor hit");
                    // A finite sphere contacts a plane r*cot(theta) before the centreline hit.
                    // Require the actual burst (including hand motion) to land within that
                    // footprint, allowing 2 cm for local triangle slope changes.
                    let radius = casting.catalog[0].ingredient.missile.radius;
                    let sphere_offset = radius * (1.0 - incidence * incidence).max(0.0).sqrt() / incidence;
                    let miss = (contact - point).len();
                    assert!(miss <= sphere_offset + 0.02,
                        "actual burst misses sighted floor by {miss:.3} m (sphere offset {sphere_offset:.3} m)");
                    assert_eq!(burst.impact.hits.len(), 1);
                    let hit = &burst.impact.hits[0];
                    let fire = spell.effects()[0];
                    assert!(!hit.direct && hit.amounts == [(fire.id, fire.kind, fire.magnitude)]);
                    let loss = hp_before - b.fight.as_ref().unwrap().foe.health.hp;
                    assert_eq!(loss, fire.magnitude);
                    println!("PASS Riverwood floor splash: burst {miss:.3} m from shoulder-camera crosshair, sphere offset {sphere_offset:.3} m. Old 40 m ray misses the sighted point by {far_miss:.3} m. Fire alone took {loss:.0} HP.");
                    hits += 1;
                    continue;
                }
                for hit in &burst.impact.hits {
                    assert!(hit.direct, "expected the bolt to hit a limb directly at tick {k}: {hit:?}");
                    let name = &b.rd.names[hit.body];
                    let nominal: f32 = spell.effects().iter().map(|e| e.magnitude).sum();
                    let expected = (nominal * t.fight.damage.zone_scale(Zone::of_bone(name))).min(hp_before);
                    let actual = hp_before - b.fight.as_ref().unwrap().foe.health.hp;
                    assert!((expected - actual).abs() < 0.001, "one spell on {name}: expected {expected} HP, lost {actual}");
                    assert!(b.fight.as_ref().unwrap().foe.staggered);
                    if trial == Trial::Cast && trace.hit.is_none() {
                        println!("     impact at tick {k}: {name}, {:.2} HP, {:.2} N s", actual, hit.impulse.len());
                    }
                    trace.hit = Some((k, hit.body, hit.impulse));
                    hits += 1;
                    bits.extend(hit.impulse.arr().map(f32::to_bits));
                    bits.extend(hit.point.arr().map(f32::to_bits));
                }
            }
            let parts = b.rd.phys.bodies.iter().map(|p| {
                let momentum = p.momentum().0;
                bits.extend(p.x.arr().map(f32::to_bits));
                bits.extend(momentum.arr().map(f32::to_bits));
                (p.x, momentum)
            }).collect();
            let (pose, at, yaw) = b.fight.as_ref().unwrap().draw_pose(&b.rd, 1.0);
            let model = crate::char_model(at, yaw);
            let drawn = b.rd.body_bone.iter().map(|bone| bone.map_or(V3::ZERO, |i| {
                to_local(b.rd.origin, model.transform_point3(pose[i].w_axis.truncate()))
            })).collect();
            trace.frames.push(Frame { parts, drawn, bits });
        }
        if let Some(r) = recorder { r.finish()?; }
        assert_eq!(hits, usize::from(trial != Trial::Hold), "each aimed cast must affect the bandit exactly once");
        if trial != Trial::Hold { assert!(airborne >= 2, "must sweep through multiple flight ticks"); }
        if trial != Trial::Dual { assert!(sword_started, "right sword must strike while the left spell fires"); }
        if trial == Trial::Lethal {
            assert_eq!((deaths, restarts), (1, 1), "one death and normal round restart");
            // A bolt already in flight may kill the opponent after the player has fallen.
            let f = b.fight.as_mut().unwrap();
            f.you.damage_once(f.you.hp);
            f.over = Some((0.25, true));
            let hit = kiln_core::magic::MagicHit { target: crate::casting::BANDIT_ACTOR, body: chest,
                point: b.rd.phys.bodies[chest].x, impulse: V3::Y, direct: true,
                amounts: vec![(spell.effects()[0].id, spell.effects()[0].kind, 1000.)] };
            assert!(f.apply_magic_hit(&mut b.rd, &hit, &t));
            assert_eq!(fight::you_fell(&b), Some(0.25), "a late lethal hit reset the player's death camera or restart timer");
        }
        if trial == Trial::Cast { assert_eq!(deaths, 0, "the stagger measurement requires a living fighter"); }
        if trial == Trial::Splash { assert_eq!(b.fight.as_ref().unwrap().foe.health.hp, t.fight.damage.max - spell.effects()[0].magnitude); }
        if trial == Trial::Dual {
            fight::restart(&mut b, self.ground, &t);
            casting.reset();
            let expensive = casting.recipe([0, 1], 0)?;
            for k in 0..=36 {
                match k {
                    0 => {
                        casting.queue(Edge::Equip(0, Equipped::Sword));
                        casting.queue(button(0, true)); // Off-hand sword uses the guard binding.
                    }
                    1 => {
                        casting.queue(Edge::Equip(0, Equipped::Empty));
                        casting.queue(button(0, false));
                        casting.queue(button(0, true)); // Bare left guards without a physical blade.
                    }
                    2 => {
                        casting.queue(Edge::Equip(0, Equipped::Spell(expensive.clone())));
                        casting.queue(Edge::Equip(1, Equipped::Spell(expensive.clone())));
                        casting.queue(button(0, false)); // Outgoing guard release cannot cast.
                        casting.queue(button(1, true));
                        casting.queue(Edge::Cancel);
                    }
                    3 => { casting.queue(button(0, true)); casting.queue(button(1, true)); }
                    36 => {
                        casting.queue(button(1, false)); // Same tick: left has first claim.
                        casting.queue(button(0, false));
                    }
                    _ => {}
                }
                body.tick(self.ground, 0.0, 0.0, self.yaw, 0);
                let mut you = fight::You { body: &mut body, swing: &mut swing, cut_aim: &mut cut_aim, last_pose: &mut last,
                    landed: &mut landed, cam_yaw: self.yaw, cam_pitch: 0.0, sprint_held: false };
                let events = casting.tick(&mut b, &mut you, self.ground, &t, [V3::Z, V3::Y]);
                if k == 36 {
                    assert!(events.iter().any(|e| matches!(e, fight::Event::LowMagicka { cost, available }
                        if *cost == expensive.cost() && *available == pool - *cost)));
                }
                if k == 0 { assert!(swing.block_engaged() && casting.has_sword()); }
                if k == 1 { assert!(swing.block_engaged() && b.rd.phys.bodies[b.sword.body].radius == 0.0); }
                if k == 2 {
                    assert!(!swing.block_active() && casting.caster.hands.iter().all(|h| h.charge().is_none()));
                    assert_eq!(casting.caster.magicka, pool);
                }
            }
            assert_eq!(casting.bolts.len(), 1);
            assert!(casting.bolts[0].body().v.norm_or(V3::ZERO).dot(casting.palms[0].aim) > 0.999);
            assert!((casting.caster.magicka - (pool - expensive.cost())).abs() < 0.001);
            fight::restart(&mut b, self.ground, &t);
            casting.reset();
            swing = Swing::new();
            let mut swapped = false;
            let mut swings = 0;
            for k in 0..150 {
                if k == 0 {
                    casting.queue(Edge::Equip(0, Equipped::Empty));
                    casting.queue(Edge::Equip(1, Equipped::Sword));
                }
                if k == 0 || k == 90 {
                    casting.queue(button(1, true));
                    casting.queue(button(1, false));
                }
                if !swapped && swing.striking() {
                    casting.queue(button(0, true));
                    casting.queue(Edge::Equip(0, Equipped::Spell(expensive.clone())));
                    swapped = true;
                }
                if k == 80 { casting.queue(button(0, false)); }
                body.tick(self.ground, 0., 0., self.yaw, 0);
                let mut you = fight::You { body: &mut body, swing: &mut swing, cut_aim: &mut cut_aim, last_pose: &mut last,
                    landed: &mut landed, cam_yaw: self.yaw, cam_pitch: 0., sprint_held: false };
                let events = casting.tick(&mut b, &mut you, self.ground, &t, [V3::Y; 2]);
                swings += events.iter().filter(|e| matches!(e, fight::Event::Swing { yours: true, .. })).count();
                if k == 80 {
                    assert!(swapped && !swing.block_engaged(), "old off-hand guard remained latched after the cut");
                    assert!(casting.bolts.is_empty() && casting.caster.magicka == pool,
                        "releasing the old guard fired the newly equipped spell");
                }
            }
            assert_eq!(swings, 2, "a new right-hand cut must start after changing the off hand in a strike");
            println!("PASS equipping a spell while holding guard during a right-hand strike leaves the next cut usable.");
            b.player = None;
            let mana = casting.caster.magicka;
            for k in 0..=expensive.charge_ticks() {
                if k == 0 { casting.queue(button(0, true)); }
                if k == expensive.charge_ticks() { casting.queue(button(0, false)); }
                let mut you = fight::You { body: &mut body, swing: &mut swing, cut_aim: &mut cut_aim, last_pose: &mut last,
                    landed: &mut landed, cam_yaw: self.yaw, cam_pitch: 0., sprint_held: false };
                let events = casting.tick(&mut b, &mut you, self.ground, &t, [V3::Y; 2]);
                if k == expensive.charge_ticks() {
                    assert!(events.iter().any(|e| matches!(e, fight::Event::NoCastingHands)));
                    assert!(casting.bolts.is_empty() && casting.caster.magicka == mana);
                }
            }
        }
        Ok(trace)
    }
}

fn check_catalog(mut records: MagicRecords) -> Result<(), Box<dyn Error>> {
    let cast = Casting::load(&records, Vec3::ZERO)?;
    let count = cast.catalog.len();
    for a in 0..count {
        for b in 0..count {
            for carrier in 0..count { cast.recipe([a, b], carrier)?; }
        }
    }
    // Damage and carrier data are independent inputs into the paused spellmaker.
    // Break one popular effect and one optional carrier in memory, leaving the install alone.
    let fire = cast.catalog[0].ingredient.effect.id;
    records.effects.get_mut(&fire).unwrap().base_cost = f32::NAN;
    let carrier = cast.catalog.last().unwrap().ingredient.missile.form;
    records.projectiles.get_mut(&carrier).unwrap().speed_units_s = 0.;
    let filtered = Casting::load(&records, Vec3::ZERO)?;
    assert!(filtered.catalog.iter().all(|c| c.ingredient.effect.id != fire && c.ingredient.missile.form != carrier));
    crate::spellmaker::Spellmaker::new(&filtered)?;
    println!("PASS all {} installed effect-pair/carrier recipes compose. Invalid damage and carrier records are skipped before preview.", count.pow(3));
    Ok(())
}

pub fn run(data: &Path, world: &WorldData, ground: &Collision, feet: Vec3, shots: Option<(&Path, (u32,u32))>) -> Result<(), Box<dyn Error>> {
    let yaw = fight_check::clear_heading(ground, feet, start_yaw(world, feet), 7.0);
    let index = WorldFiles::records(data)?;
    let scene = Scene { data, index: &index, world, ground, feet, yaw, arch: Archives::open_data_dir(data)?,
        records: MagicRecords::read_merged(&index)? };
    let first = scene.trace(Trial::Cast, shots)?;
    let second = scene.trace(Trial::Cast, None)?;
    let control = scene.trace(Trial::Hold, None)?;
    let mut words = 0usize;
    for (tick, (a, b)) in first.frames.iter().zip(&second.frames).enumerate() {
        assert_eq!(a.bits, b.bits, "cast replay diverged at tick {tick}");
        words += a.bits.len();
    }
    let (tick, part, impulse) = first.hit.ok_or("spell missed")?;
    let momentum = first.frames[tick].parts[part].1 - control.frames[tick].parts[part].1;
    assert!((momentum - impulse).len() < 0.02, "momentum change {momentum:?} versus one impulse {impulse:?}");
    let direction = impulse.norm_or(V3::Y);
    let peak = first.frames[tick..].iter().zip(&control.frames[tick..]).map(|(a,b)|
        (a.parts[part].0 - b.parts[part].0).dot(direction)).fold(0.0, f32::max);
    assert!(peak >= 0.10, "matched cast displaced the struck limb by {peak:.3} m; --body shove threshold is 0.10 m");
    let visible = first.frames[tick..=tick + 10].iter().zip(&control.frames[tick..=tick + 10]).map(|(a,b)|
        (a.drawn[part] - b.drawn[part]).dot(direction)).fold(0.0, f32::max);
    assert!(visible >= 0.10, "drawn limb displaced {visible:.3} m within ten ticks");
    scene.trace(Trial::Dual, None)?;
    scene.trace(Trial::Lethal, None)?;
    scene.trace(Trial::Splash, None)?;
    scene.upward_cast()?;
    check_catalog(scene.records)?;
    println!("PASS left composed spell and right sword: one impulse, {peak:.3} m forward versus the matched unstruck limb. {words} identical trace words.");
    println!("PASS living bandit's drawn bone moved {visible:.3} m against control within ten ticks. A lethal cast drops his sword and restarts one round.");
    println!("PASS both hands charge, aim and pay for independent bolts. Between-tick tap consumes no magicka.");
    Ok(())
}

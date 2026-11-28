//! Exercise ordinary Trader activation and saves, with simulation time advanced in batches.
use super::*;
use crate::gpu::Camera;
use crate::{App, Game, Gpu};
use glam::{Vec2, Vec3};
use kiln_core::rng::Rng;
use kiln_core::player::Ground;
use kiln_core::schedule::{tick_at, DAILY_TICKS, MINUTE_TICKS};
use std::path::Path;

const WORLD: u32 = 0x3c;
const INN: u32 = 0x133c6;
const TRADER: u32 = 0x133c9;

fn check(ok: bool, msg: impl Into<String>) -> Result<()> {
    if ok { Ok(()) } else { Err(msg.into().into()) }
}

fn survey_id(tick: u64) -> u32 {
    match schedule::clock_time(tick).0 {
        0..=6 => 0x8afc3,
        7 => 0x8afc5,
        8..=16 => 0x8b827,
        _ => 0x8afc2,
    }
}

fn replay(life: &Life) -> Result<u64> {
    let mut hash = 0xcbf29ce484222325_u64;
    let mut last = life.schedule.sample(DAILY_TICKS - 1);
    let mut crossings = 0;
    for t in 0..DAILY_TICKS {
        let s = life.schedule.sample(t);
        let p = s.waypoint;
        check(s.package == survey_id(t), format!("wrong installed package at tick {t}"))?;
        check(life.meshes[&p.place].locate(p.pos, 0.04).is_some(), format!("off mesh at tick {t}: {p:?}"))?;
        if p.place == last.waypoint.place {
            check((p.pos-last.waypoint.pos).len() <= life.walk_speed/60.0 + 0.0002, format!("discontinuous step at {t}"))?;
        } else { crossings += 1; }
        for bits in [s.package, p.place, p.pos.x.to_bits(), p.pos.y.to_bits(), p.pos.z.to_bits(),
                     s.direction.x.to_bits(), s.direction.y.to_bits(), s.direction.z.to_bits(),
                     s.travelling as u32, s.leg, s.elapsed, s.settled_ticks, s.until_switch] {
            hash = (hash ^ u64::from(bits)).wrapping_mul(0x100000001b3);
        }
        last = s;
    }
    check(crossings == 2 && life.schedule.sample(0) == life.schedule.sample(DAILY_TICKS), "door count or midnight mismatch")?;
    Ok(hash)
}

impl App {
    fn leave_trader_charged(&mut self) -> Result<()> {
        use crate::KeyCode;
        use winit::event::{ElementState, MouseButton};

        let clock = self.game.trip_resident()?.snapshot();
        check(self.spell_key(KeyCode::KeyM) && self.game.trip_magic()?.book.open, "spellmaker did not open")?;
        self.update(3.0 * crate::DT);
        check(self.game.trip_resident()?.snapshot() == clock, "spellmaker advanced the resident clock")?;
        self.spell_key(KeyCode::KeyM);
        self.spell_key(KeyCode::Digit2);
        let magic = self.game.trip_magic()?;
        let mana = magic.cast.caster.magicka;
        let ticks = magic.book.composed.charge_ticks();
        self.hand_button(MouseButton::Right, ElementState::Pressed);
        for _ in 0..ticks { self.update(crate::DT); }
        check(self.game.trip_magic()?.cast.caster.hands[0].charge() == Some(ticks), "spell did not charge in the Trader")?;

        self.walk_and_use(0x133e9, false)?;
        self.hand_button(MouseButton::Right, ElementState::Released);
        self.update(crate::DT);
        let cast = &self.game.trip_magic()?.cast;
        check(cast.caster.hands[0].charge().is_none() && cast.bolts.is_empty() && cast.bursts.is_empty()
            && cast.caster.magicka == mana, "releasing a charge from the Trader fired or spent magicka in Riverwood")?;
        println!("PASS spellmaker paused the resident clock and the Trader exit cancelled the held charge without spending magicka");
        Ok(())
    }

    pub(crate) fn npc_day(&mut self) -> Result<()> {
        self.game.trip_magic()?;
        let r = self.game.resident.as_mut().ok_or("trip requires the Riverwood resident")?;
        let rebuilt = Life::read(self.game.files.as_ref().unwrap(), self.game.visits.as_ref().unwrap())?;
        let seed = 0x3550c;
        let hash = replay(&r.life)?;
        check(hash == replay(&rebuilt)?, "rebuilt daily trace differs bitwise")?;
        // Run the live off-screen clock in seeded, unequal batches. Compare with a
        // freshly built day at every observation, including across midnight.
        for _ in 0..2 {
            let mut rng = Rng::new(seed);
            let mut now = tick_at(23, 57).unwrap();
            let end = now + DAILY_TICKS;
            r.restore(now, Place::interior(TRADER), Vec3::ZERO);
            while now < end {
                let batch = (1 + (rng.next() * 1800.0) as u64).min(end-now);
                r.advance(batch, Place::interior(TRADER), Vec3::ZERO, None);
                now += batch;
                check(r.tick == now && !r.active && r.life.schedule.sample(r.tick) == rebuilt.schedule.sample(now),
                    "bulk off-screen travel diverged from the full day")?;
            }
        }
        println!("PASS two independent installed days, 259200 surface samples each, seed {seed:08x}, hash {hash:016x}");
        let inn = self.game.files.as_ref().unwrap().load_interior(INN, &Default::default())?;
        let inn_collision = crate::Collision::build(&inn);
        drop(inn);
        // Independent Skyrim.esm/NIF survey, in native Z-up units. The two seat
        // approaches include 0.4 m of clearance on the allowed entry side.
        for (hour, reference, place, observed) in [
            (0, 0x3550c, INN, [-211.026,203.098,0.0]),
            (7, 0x9dce5, INN, [-228.234,226.863,0.014]),
            (8, 0x8b82f, WORLD, [22642.639,-44960.547,-147.222]),
            (17, 0x9dcf9, INN, [-82.520,113.742,0.402]),
        ] {
            let start = tick_at(hour,0).unwrap();
            let id = survey_id(start);
            // PACK hours begin the walk. All four stops must be occupied within
            // the first quarter of their scheduled hour at the installed walk speed.
            let arrived = (start..=start+15*MINUTE_TICKS).find(|&t| !rebuilt.schedule.sample(t).travelling)
                .ok_or_else(|| format!("late for package {id:06x}"))?;
            let m = rebuilt.markers[&id];
            let p = rebuilt.schedule.sample(arrived).waypoint;
            let error = (p.pos-native(observed)).len();
            check(m.form == reference && p.place == place && error <= 0.12,
                format!("missed surveyed marker {reference:06x} by {error:.3} m"))?;
            if m.form == 0x9dce5 || m.form == 0x9dcf9 {
                let later = tick_at(hour, 30).unwrap();
                let (occupied, _, posture) = rebuilt.pose(rebuilt.schedule.sample(later));
                check(posture.is_seated() && posture.is_meal() == (hour == 7),
                    format!("wrong posture at {hour}:30 on {reference:06x}"))?;
                // Furniture occupies a hole in the walking surface. The nav anchor
                // stays on the approach while the posed body uses the NIF seat slot.
                let seat = if hour == 7 { [-228.234,271.058,33.841] } else { [-64.800,163.582,34.242] };
                let top = nav::from_nav(native(seat));
                check((occupied - top).with_y(0.0).length() < 0.02 &&
                    rebuilt.meshes[&place].locate(rebuilt.schedule.sample(later).waypoint.pos, 0.04).is_some(),
                    format!("body or nav anchor misplaced at {hour}:30"))?;
                let feet = nav::from_nav(p.pos);
                let (x,z) = inn_collision.collide(feet.x, feet.y, feet.z, BODY_RADIUS);
                check((x-feet.x).hypot(z-feet.z) < 0.005 &&
                    (inn_collision.floor(feet.x, feet.y, feet.z) - feet.y).abs() < 0.08,
                    format!("standing approach to {:06x} intersects the inn geometry", m.form))?;
            }
            let (h,min) = schedule::clock_time(arrived);
            println!("PASS {h:02}:{min:02} {} at {:06x}, marker error {error:.3} m", rebuilt.package(id).editor_id, m.form);
        }

        self.game.npc_wait(6, 30)?;
        self.walk_waypoint(Vec2::new(312.8, 640.2), "around the bandit toward the Trader")?;
        self.walk_and_use(0x1341f, true)?;
        check(self.game.snapshot().place == Place::interior(TRADER), "Trader entry failed")?;
        self.game.npc_wait(8, 0)?;
        // Save during the morning walk. Reload through the F9 path after he has arrived.
        let r = self.game.resident.as_mut().ok_or("trip requires the Riverwood resident")?;
        r.advance(20, Place::interior(TRADER), self.game.body.feet(1.0), None);
        let saved = self.game.snapshot();
        let tick = saved.resident.ok_or("missing saved Riverwood resident")?.tick;
        let expected = rebuilt.schedule.sample(tick);
        check(expected.travelling && !self.game.trip_resident()?.active, "resident should be walking off-screen")?;
        let slot = saved.write_trip_in(&crate::interior_trip::save_dir()?, self.game.save_order())?;
        let result = (|| -> Result<()> {
            self.game.npc_wait(13, 0)?;
            self.visit_slot(crate::KeyCode::F9, &slot)?;
            let r = self.game.trip_resident()?;
            check(r.snapshot() == saved.resident.ok_or("missing saved Riverwood resident")? && r.life.schedule.sample(r.tick) == expected && !r.active, "F9 lost mid-walk state")?;
            let mut changed = saved.clone();
            let another = rebuilt.person.packages.iter().find(|p| p.form != expected.package)
                .ok_or("need another installed package for the stale save check")?;
            changed.resident.as_mut().and_then(|r| r.assignment.as_mut()).ok_or("missing resident assignment")?.package = another.form;
            changed.write_in(&crate::interior_trip::save_dir()?, &slot, self.game.save_order())?;
            self.visit_slot(crate::KeyCode::F9, &slot)?;
            check(self.game.snapshot() == saved, "F9 failed to reschedule a changed resident and restore the rest of the save")?;
            self.game.npc_wait(12, 0)?;
            check(!self.game.trip_resident()?.active, "physical actor active in Trader")?;
            self.leave_trader_charged()?;
            let r = self.game.trip_resident()?;
            let p = r.life.schedule.sample(r.tick);
            check(self.game.snapshot().place == Place::world(WORLD) && r.active && p == rebuilt.schedule.sample(r.tick)
                && p.package == 0x8b827 && !p.travelling, "resident failed to materialize on schedule after Trader exit")?;
            println!("PASS Trader E entry, off-screen morning walk, F9 mid-leg, four game hours indoors and E exit to daytime marker");
            Ok(())
        })();
        result?;

        // Physical capsule must be at the actual actor's location after materialization.
        let r = self.game.resident.as_mut().ok_or("trip requires the Riverwood resident")?;
        let feet = nav::from_nav(r.life.schedule.sample(r.tick).waypoint.pos);
        check(r.ray(feet + Vec3::Y * 1.08 + Vec3::Z * 1.5, Vec3::NEG_Z, 2.0).is_some(), "daytime actor has no torso at marker")?;
        r.advance(1800, Place::world(WORLD), feet + Vec3::X * 200.0, None);
        check(!r.active && r.ray(feet + Vec3::Y, Vec3::Z, 2.0).is_none(), "far exterior actor remained physical")?;
        r.advance(1, Place::world(WORLD), self.game.body.feet(1.0), Some((&self.game.ground, &self.game.tune.value)));
        check(r.active && r.life.schedule.sample(r.tick) == rebuilt.schedule.sample(r.tick), "return from distant exterior lost the route")?;
        println!("PASS same-world distance disables physical occupancy and return restores it on schedule");
        if let Some(path) = self.shot_path.clone() {
            for _ in 0..72 { self.game.resident_tick(); }
            self.game.resident_shot(&mut self.state.as_mut().unwrap().gpu, Path::new(&path))?;
        }
        let visits = self.game.visits.as_ref().unwrap();
        let (mut inn, _) = visits.use_target(0x13424, self.game.body.feet(1.0), self.game.cam.yaw)?;
        inn.resident = self.game.snapshot().resident;
        self.restore(inn)?;
        check(self.game.snapshot().place == Place::interior(INN), "wrong inn for breakfast")?;
        self.game.npc_wait(7, 30)?;
        let mut bite = false;
        for _ in 0..900 {
            self.game.resident_tick();
            let r = self.game.trip_resident()?;
            if r.life.pose(r.life.schedule.sample(r.tick)).2.at_bite() { bite = true; break; }
        }
        check(bite, "seated meal never reached its bite event")?;
        println!("PASS the inn rematerialized a seated meal at its installed bite event");
        if let Some(path) = &self.shot_path {
            let path = Path::new(path);
            let second = path.with_file_name(format!("{}-breakfast.png", path.file_stem().ok_or("invalid shot path")?.to_string_lossy()));
            self.game.resident_shot(&mut self.state.as_mut().unwrap().gpu, &second)?;
        }
        Ok(())
    }
}

impl Game {
    fn npc_wait(&mut self, hour: u8, minute: u8) -> Result<()> {
        let r = self.resident.as_mut().ok_or("trip requires the Riverwood resident")?;
        let target = tick_at(hour, minute).unwrap();
        let delta = (target + DAILY_TICKS - r.tick % DAILY_TICKS) % DAILY_TICKS;
        r.advance(delta, self.visits.as_ref().ok_or("trip requires active visits")?.save.place, self.body.feet(1.0), None);
        Ok(())
    }

    fn resident_shot(&self, gpu: &mut Gpu, out: &Path) -> Result<()> {
        let r = self.trip_resident()?;
        check(r.active, "cannot photograph an absent resident")?;
        let (feet, yaw, activity) = r.life.pose(r.life.schedule.sample(r.tick));
        let target = feet + Vec3::Y * if activity.is_seated() { 0.80 } else { 1.05 };
        // Pick the nearest frontal three-quarter view with clearance for the camera.
        let mut camera = None;
        for angle in [0.3,-0.3,0.8,-0.8,1.4,-1.4,2.1,-2.1,3.14] {
            let yaw = yaw + angle;
            let dir = Vec3::new(-yaw.sin(),0.12,-yaw.cos()).normalize();
            let distance = self.ground.raycast_distance(target,dir,3.15).map_or(3.0, |d| (d-0.15).max(0.1));
            let pos = target + dir*distance;
            if camera.as_ref().is_none_or(|&(d, _)| distance > d) {
                camera = Some((distance, Camera {pos, yaw: (-dir.x).atan2(-dir.z) + std::f32::consts::PI,
                    pitch: (-dir.y).asin(), fov_y: 45f32.to_radians()}));
            }
            if distance >= 3.0 { break; }
        }

        // The detached proof camera has no first-person arms. The resident uses
        // the same GPU parts and draw call used in ordinary play.
        let visibility = gpu.dynamic_visibility();
        for i in 0..visibility.len() { gpu.set_dynamic_visible(i,false); }
        r.draw(gpu, 1.0);
        let result = gpu.screenshot(&camera.unwrap().1, 1600, 900, out);
        for (i,v) in visibility.into_iter().enumerate() { gpu.set_dynamic_visible(i,v); }
        result?;
        println!("PASS photographed {} at {}", r.life.person.editor_id, out.display());
        Ok(())
    }
}

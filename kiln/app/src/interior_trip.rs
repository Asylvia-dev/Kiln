//! Walk the player's real Riverwood collision and use the ordinary activation handler.
//! The process that writes the save has exited before a second window starts with --load.
use crate::interiors::{Result, REACH};
use crate::save::{Place, Save};
use crate::{player_body, world, App, KeyCode, DT};
use glam::{Vec2, Vec3};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase { Parent, Write, Read }

// Independent installed-data survey, in the source game's units and clockwise radians.
const TAMRIEL: u32 = 0x3c;
const TRADER: u32 = 0x133c9;
const FRONT_DOOR: u32 = 0x1341f;
const RETURN_DOOR: u32 = 0x133e9;
const MACE: u32 = 0x5c002;
const MACE_BASE: u32 = 0x13982;
const ENTRY: [f32; 4] = [-190.7488, -472.0914, 0.0, 0.24159744];
const EXIT: [f32; 4] = [21949.959, -45679.83, -118.272705, -0.7834056];
const SAVE_LINE: &str = "INTERIOR-TRIP-SAVE ";

pub(super) fn launch(data: &Path, shot: Option<&str>) -> Result<()> {
    let exe = std::env::current_exe()?;
    let child = |phase: &str| {
        let mut cmd = Command::new(&exe);
        cmd.args(["--data"]).arg(data).args([phase, "--radius", "1", "--size", "960", "540"]);
        cmd.stderr(Stdio::inherit());
        cmd
    };
    let mut writer = child("--interior-trip-write");
    if let Some(path) = shot { writer.arg("--shot").arg(path); }
    let written = writer.output()?;
    let log = String::from_utf8(written.stdout)?;
    for line in log.lines().filter(|line| !line.starts_with(SAVE_LINE)) { println!("{line}"); }
    if !written.status.success() { return Err(format!("interior trip writer exited {}", written.status).into()); }
    check(log.lines().any(|line| line == "kiln: Taken: Iron Mace"), "pickup feedback did not name the Iron Mace")?;
    let path = PathBuf::from(log.lines().find_map(|line| line.strip_prefix(SAVE_LINE)).ok_or("writer did not report a save")?);
    let status = child("--interior-trip-read").arg("--load").arg(&path).status()?;
    if !status.success() { return Err(format!("fresh --load process exited {status} (save {})", path.display()).into()); }
    if shot.is_some() {
        println!("PASS interior trip across two processes, save {}", path.display());
    } else {
        std::fs::remove_file(path)?;
        println!("PASS interior trip across two processes");
    }
    Ok(())
}

fn check(ok: bool, message: impl Into<String>) -> Result<()> {
    if ok { Ok(()) } else { Err(message.into().into()) }
}

impl App {
    pub(super) fn trip_run(&mut self, phase: Phase) -> Result<()> {
        if phase == Phase::Parent { return Err("parent phase was handed a window".into()); }
        if phase == Phase::Write {
            let start = &crate::road_trip::ROUTE[0];
            let expected = Vec3::new(start.at.x, start.solid, start.at.y);
            check(self.body.feet(1.0).distance(expected) < 0.02, format!("writer did not start on {}", start.what))?;
            let target = self.trip_centre(FRONT_DOOR)?;
            self.trip_aim(target);
            self.visit_key(KeyCode::KeyE);
            check(self.hit_queued.is_some() && self.snapshot().place == Place::world(TAMRIEL),
                "out-of-reach E failed to fall back to shove on the road")?;
            self.walk_waypoint(Vec2::new(312.8, 640.2), "around the bandit on the village road")?;
            self.walk_and_use(FRONT_DOOR, true)?;
            self.check_marker(Place::interior(TRADER), ENTRY)?;
            self.check_room(true)?;
            println!("PASS entered the ground-floor Trader door at its authored interior marker; exterior stream released");
            if let Some(path) = self.shot_path.as_deref() {
                let gpu = &self.state.as_ref().ok_or("missing window renderer")?.gpu;
                self.avatar.as_ref().ok_or("missing first-person avatar")?.draw(gpu, &self.ground, &self.body, &mut self.cam, &self.cut_aim, 1.0);
                gpu.screenshot(&self.cam, 1600, 900, Path::new(path))?;
                println!("kiln: first-person Trader arrival shot {path}");
            }
            self.walk_waypoint(Vec2::new(-2.25, 4.95), "across the shop floor")?;
            self.walk_and_use(MACE, false)?;
            self.check_inventory()?;
            self.check_room(false)?;
            check(self.hud.as_ref().is_some_and(|h| h.rects(1600.0, 900.0).len() > 24), "pickup produced no HUD text")?;
            println!("PASS took the single Iron Mace; its placed and activatable geometry disappeared");
            self.walk_and_use(RETURN_DOOR, false)?;
            self.check_marker(Place::world(TAMRIEL), EXIT)?;
            self.check_outside()?;
            let path = self.snapshot().write_trip()?;
            println!("PASS returned to the authored exterior marker and saved");
            println!("{SAVE_LINE}{}", path.display());
        } else {
            self.check_marker(Place::world(TAMRIEL), EXIT)?;
            self.check_outside()?;
            self.check_inventory()?;
            let line = self.visits.as_mut().ok_or("missing inventory")?.inventory_line();
            check(line == "Inventory 1/1   Iron Mace ×1", format!("unexpected restored inventory display: {line}"))?;
            self.visit_key(KeyCode::KeyI);
            check(self.hud.as_ref().is_some_and(|h| h.rects(1600.0, 900.0).len() > 24), "I did not show the restored inventory")?;
            println!("PASS fresh process restored the exterior door position, yaw and exact inventory entry");
            self.walk_and_use(FRONT_DOOR, false)?;
            self.check_marker(Place::interior(TRADER), ENTRY)?;
            self.check_room(false)?;
            self.check_inventory()?;
            println!("PASS re-entered through the same door; the mace remains in inventory and absent inside");
            // Save away from the arrival marker and with a different heading.
            // Leave before loading so restoring an interior also replaces a live exterior.
            let arrival = self.body.feet(1.0);
            self.cam.yaw -= 0.5;
            for _ in 0..12 { self.trip_step()?; }
            check(self.body.feet(1.0).distance(arrival) > 0.2, "indoor save pose remained on the marker")?;
            let indoors = self.snapshot();
            let slot = indoors.write_trip()?;
            self.walk_and_use(RETURN_DOOR, false)?;
            self.check_outside()?;
            self.restore(Save::read(&slot)?)?;
            check(self.snapshot() == indoors, "restoring the indoor slot changed its pose or inventory")?;
            self.check_room(false)?;
            std::fs::remove_file(slot)?;
            println!("PASS restored an interior save away from the arrival marker, with its own heading and pickup intact");
        }
        Ok(())
    }

    fn check_marker(&self, place: Place, [x, y, z, heading]: [f32; 4]) -> Result<()> {
        let save = self.snapshot();
        let feet = Vec3::from(save.position);
        let unit = kiln_formats::UNIT_M;
        let expected = Vec3::new(x * unit, z * unit, -y * unit);
        check(save.place == place && feet.distance(expected) < 0.002 && (save.yaw + heading).abs() < 0.0001,
            format!("door marker mismatch: expected {place:?} {expected:.4} yaw {:.6}, got {:?} {feet:.4} yaw {:.6}", -heading, save.place, save.yaw))
    }

    fn check_outside(&self) -> Result<()> {
        let feet = self.body.feet(1.0);
        let cell = world::terrain_cell(feet.x, feet.z);
        check(self.stream.as_ref().is_some_and(|s| s.resident().iter().any(|t| t.centre == cell))
            && self.ground.terrain(feet.x, feet.z).is_some(), "Tamriel did not restore the resident door tile and its LAND")
    }

    fn check_room(&self, mace_present: bool) -> Result<()> {
        let w = self.world.as_ref().ok_or("no indoor scene retained")?;
        let feet = self.body.feet(1.0);
        check(w.terrain.is_empty() && w.water.is_empty() && w.land_textures.is_empty() && w.interior_light.is_some()
            && self.stream.is_none() && self.ground.terrain(feet.x, feet.z).is_none(),
            "interior still has exterior terrain, water or a worker, or lacks authored lighting")?;
        check(self.avatar.is_some() && self.ground.triangle_count() > 0 && w.placed.iter().any(|r| r.form == RETURN_DOOR),
            "interior lacks its player, collision or the placed return door")?;
        let count = w.placed.iter().filter(|r| r.form == MACE).count();
        check(count == usize::from(mace_present) && self.trip_centre(MACE).is_ok() == mace_present,
            format!("mace geometry mismatch: {} placed, target expected {mace_present}", count))
    }

    fn check_inventory(&self) -> Result<()> {
        let save = &self.visits.as_ref().ok_or("missing interactions")?.save;
        let id = Place::interior(TRADER).reference(MACE);
        check(save.inventory.len() == 1 && save.inventory.get(&id).is_some_and(|i| i.base.local == MACE_BASE && i.count == 1),
            format!("unexpected inventory {:#?}", save.inventory))
    }

    fn trip_centre(&self, form: u32) -> Result<Vec3> {
        self.visits.as_ref().and_then(|v| v.meshes.centre(form))
            .ok_or_else(|| format!("trip has no selectable mesh for {form:06X}").into())
    }

    fn trip_step(&mut self) -> Result<()> {
        self.keys.insert(KeyCode::KeyW);
        self.update(DT);
        self.keys.remove(&KeyCode::KeyW);
        if let Some(stream) = &mut self.stream {
            let p = self.body.cur;
            stream.update(&mut self.state.as_mut().ok_or("no live GPU")?.gpu, &mut self.ground,
                Vec2::new(p.x, p.z), Vec2::new(p.vx, p.vz))?;
        }
        Ok(())
    }

    // Use the exact first-person eye, including its lean when looking down.
    fn trip_aim(&mut self, target: Vec3) {
        let eye = self.body.eye(1.0);
        self.cam.pos = eye;
        for _ in 0..4 {
            let d = target - self.cam.pos;
            self.cam.yaw = (-d.x).atan2(-d.z);
            self.cam.pitch = d.y.atan2(d.x.hypot(d.z)).clamp(-1.5, 1.5);
            self.cam.pos = player_body::first_eye(eye, self.cam.yaw, self.cam.pitch);
        }
    }

    fn walk_and_use(&mut self, form: u32, check_behind: bool) -> Result<()> {
        let target = self.trip_centre(form)?;
        let start = self.body.feet(1.0);
        for tick in 0..600 {
            self.trip_aim(target);
            let selected = self.visits.as_ref().unwrap().meshes.pick(self.cam.pos, self.cam.dir(), REACH, &self.ground);
            if selected == Some(form) {
                if check_behind {
                    self.cam.yaw += std::f32::consts::PI;
                    self.cam.pos = player_body::first_eye(self.body.eye(1.0), self.cam.yaw, self.cam.pitch);
                    check(!self.activate()?, "activated the door while facing away")?;
                    self.trip_aim(target);
                }
                let feet = self.body.feet(1.0);
                let before = self.snapshot();
                self.visit_key(KeyCode::KeyE);
                let after = self.snapshot();
                check(self.hit_queued.is_none() && (after.place != before.place || after.inventory != before.inventory),
                    format!("E missed selectable form {form:06X}"))?;
                println!("PASS activated {form:06X} after {tick} walking ticks ({:.2} m from {start:.2} to {feet:.2})", feet.distance(start));
                return Ok(());
            }
            // The stick always points forward. Doors and items are activated by the
            // player's ordinary reachable triangle ray, never by their form ID.
            self.trip_step()?;
        }
        Err(format!("could not walk to {form:06X} from {start:.3}; stopped at {:.3}, target {target:.3}, eye {:.3}", self.body.feet(1.0), self.cam.pos).into())
    }

    fn walk_waypoint(&mut self, waypoint: Vec2, leg: &str) -> Result<()> {
        for _ in 0..100 {
            let p = self.body.cur;
            let delta = waypoint - Vec2::new(p.x, p.z);
            if delta.length() < 0.15 { return Ok(()); }
            self.cam.yaw = (-delta.x).atan2(-delta.y);
            self.trip_step()?;
        }
        Err(format!("blocked walking {leg} at {:.3}", self.body.feet(1.0)).into())
    }
}

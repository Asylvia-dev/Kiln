//! Walk the player's real Riverwood collision and use the ordinary activation handler.
//! Separate processes reload outdoor and indoor saves after the writer has exited.
use crate::interiors::{Result, REACH};
use crate::save::{Place, Save};
use crate::{player_body, world, App, Game, Gpu, Camera, KeyCode, DT};
use glam::{Vec2, Vec3};
use kiln_core::player::Ground;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase { Parent, Write, Read, Resume, Resident, CityParent, CityEnter, CityReturn }

// Independent installed-data survey, in the source game's units and clockwise radians.
const TAMRIEL: u32 = 0x3c;
const TRADER: u32 = 0x133c9;
const FRONT_DOOR: u32 = 0x1341f;
const RETURN_DOOR: u32 = 0x133e9;
const MACE: u32 = 0x5c002;
const MACE_BASE: u32 = 0x13982;
const ENTRY: [f32; 4] = [-190.7488, -472.0914, 0.0, 0.24159744];
const EXIT: [f32; 4] = [21949.959, -45679.83, -118.272705, -0.7834056];
pub(super) const SAVE_LINE: &str = "INTERIOR-TRIP-SAVE ";
pub(super) const POSE_LINE: &str = "INTERIOR-TRIP-POSE ";
const EXPECTED: &str = "KILN_INTERIOR_TRIP_EXPECTED_POSE";

const TRIP_SAVES: &str = "KILN_TRIP_SAVES";

// The supervising process owns the directory across cold loads, even if a child
// exits before reporting its slot. Normal play never consults this variable.
pub(super) fn with_temp_saves<T>(run: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let root = std::env::temp_dir();
    let mut seq = 0u64;
    let dir = loop {
        let dir = root.join(format!("kiln-trip-{}-{seq}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => seq += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let result = run(&dir);
    std::fs::remove_dir_all(&dir)?;
    result
}

pub(super) fn supervise() -> Result<Option<std::process::ExitStatus>> {
    if std::env::var_os(TRIP_SAVES).is_some() { return Ok(None); }
    with_temp_saves(|dir| Ok(Some(Command::new(std::env::current_exe()?)
        .args(std::env::args_os().skip(1)).env(TRIP_SAVES, dir).status()?)))
}

pub(super) fn save_dir() -> Result<PathBuf> {
    let dir = std::env::var_os(TRIP_SAVES).map(PathBuf::from)
        .ok_or("trip has no temporary saves directory")?;
    check(dir.is_absolute() && dir.is_dir(), "invalid trip saves directory")?;
    Ok(dir)
}

#[test]
fn trip_slots_are_removed_after_success_or_failure() {
    for success in [true, false] {
        let mut owned = PathBuf::new();
        let result = with_temp_saves(|dir| {
            owned = dir.to_owned();
            std::fs::write(dir.join("unreported.kiln"), b"partial")?;
            check(success, "child exited before reporting its save")
        });
        assert_eq!(result.is_ok(), success);
        assert!(!owned.exists());
    }
}

// Accept only a slot this child created inside the trip directory.
pub(super) fn run_slot(cmd: &mut Command) -> Result<(String, PathBuf)> {
    let child = cmd.stdout(Stdio::piped()).spawn()?;
    let id = child.id();
    let output = child.wait_with_output()?;
    let log = String::from_utf8(output.stdout)?;
    let internal = |line: &str| line.starts_with(SAVE_LINE) || line.starts_with(POSE_LINE);
    for line in log.lines().filter(|line| !internal(line)) { println!("{line}"); }
    let reported = log.lines().find_map(|line| line.strip_prefix(SAVE_LINE));
    if !output.status.success() {
        return Err(format!("trip child {id} exited {} (slot {reported:?})", output.status).into());
    }
    let path = PathBuf::from(reported.ok_or("no save slot reported by child")?);
    let seq = path.file_name().and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix(&format!("interior-trip-{id}-")))
        .and_then(|s| s.strip_suffix(".kiln")).and_then(|n| n.parse::<u64>().ok());
    check(seq.is_some() && path.parent() == Some(save_dir()?.as_path()), "unexpected proof save location")?;
    Ok((log, path))
}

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
    let (log, outside) = run_slot(&mut writer)?;
    check(log.lines().any(|line| line == "kiln: Taken: Iron Mace"), "pickup feedback did not name the Iron Mace")?;
    let (reader, inside) = run_slot(child("--interior-trip-read").arg("--load").arg(&outside))
        .map_err(|e| format!("exterior --load {}: {e}", outside.display()))?;
    let observed = reader.lines().find_map(|s| s.strip_prefix(POSE_LINE)).ok_or("missing indoor pose observation")?;
    let status = child("--interior-trip-resume").env(EXPECTED, observed).arg("--load").arg(&inside).status()?;
    if !status.success() { return Err(format!("interior --load {} exited {status}", inside.display()).into()); }
    println!("PASS interior trip across three processes");
    Ok(())
}

pub(super) fn check(ok: bool, message: impl Into<String>) -> Result<()> {
    if ok { Ok(()) } else { Err(message.into().into()) }
}

impl App {
    pub(super) fn trip_run(&mut self, phase: Phase) -> Result<()> {
        match phase {
            Phase::Parent | Phase::CityParent => Err("parent phase was handed a window".into()),
            Phase::Resident => self.npc_day(),
            Phase::Write => self.write_trip(),
            Phase::Read => self.read_outside(),
            Phase::Resume => self.read_inside(),
            Phase::CityEnter => self.enter_whiterun_trip(),
            Phase::CityReturn => self.resume_whiterun_trip(),
        }
    }

    fn write_trip(&mut self) -> Result<()> {
        let start = &crate::road_trip::ROUTE[0];
        let expected = Vec3::new(start.at.x, start.solid, start.at.y);
        check(self.game.body.feet(1.0).distance(expected) < 0.02, format!("writer did not start on {}", start.what))?;
        let target = self.game.trip_centre(FRONT_DOOR)?;
        self.game.trip_aim(target);
        self.visit_key(KeyCode::KeyE);
        check(self.game.hit_queued.is_some() && self.game.snapshot().place == Place::world(TAMRIEL),
            "out-of-reach E failed to fall back to shove on the road")?;
        self.walk_waypoint(Vec2::new(312.8, 640.2), "around the bandit on the village road")?;
        self.walk_and_use(FRONT_DOOR, true)?;
        self.game.check_marker(Place::interior(TRADER), ENTRY)?;
        self.check_room(true)?;
        println!("PASS entered the ground-floor Trader door at its authored interior marker; exterior stream released");
        if let Some(path) = self.shot_path.as_deref() {
            let gpu = &self.state.as_ref().ok_or("missing window renderer")?.gpu;
            self.game.avatar.as_ref().ok_or("missing first-person avatar")?.draw(gpu, &self.game.ground, &self.game.body, &mut self.game.cam, &self.game.cut_aim, 1.0);
            gpu.screenshot(&self.game.cam, 1600, 900, Path::new(path))?;
            println!("kiln: first-person Trader arrival shot {path}");
        }
        self.walk_waypoint(Vec2::new(-2.25, 4.95), "across the shop floor")?;
        self.walk_and_use(MACE, false)?;
        self.game.check_inventory()?;
        self.check_room(false)?;
        check(self.hud.as_ref().is_some_and(|h| h.notice_showing()), "pickup produced no HUD text")?;
        println!("PASS took the single Iron Mace; its placed and activatable geometry disappeared");
        self.walk_and_use(RETURN_DOOR, false)?;
        self.game.check_marker(Place::world(TAMRIEL), EXIT)?;
        self.game.check_outside(&mut self.state.as_mut().ok_or("missing exterior renderer")?.gpu)?;
        let path = self.game.snapshot().write_trip_in(&crate::interior_trip::save_dir()?, self.game.save_order())?;
        println!("PASS returned to the authored exterior marker and saved");
        println!("{SAVE_LINE}{}", path.display());
        Ok(())
    }

    fn read_outside(&mut self) -> Result<()> {
        self.game.check_marker(Place::world(TAMRIEL), EXIT)?;
        self.game.check_outside(&mut self.state.as_mut().ok_or("missing exterior renderer")?.gpu)?;
        self.game.check_inventory()?;
        // Seed a uniquely owned slot with distinct exterior state. A no-op F5
        // would leave that state behind and fail both following comparisons.
        let slot = self.game.snapshot().write_trip_in(&crate::interior_trip::save_dir()?, self.game.save_order())?;
        println!("{SAVE_LINE}{}", slot.display());
        let line = self.game.visits.as_mut().ok_or("missing inventory")?.inventory_line();
        check(line == "Inventory 1/1   Iron Mace ×1", format!("unexpected restored inventory display: {line}"))?;
        self.visit_key(KeyCode::KeyI);
        check(self.hud.as_ref().is_some_and(|h| h.notice_showing()), "I did not show the restored inventory")?;
        println!("PASS fresh process restored the exterior door position, yaw and exact inventory entry");
        self.walk_and_use(FRONT_DOOR, false)?;
        self.game.check_marker(Place::interior(TRADER), ENTRY)?;
        self.check_room(false)?;
        self.game.check_inventory()?;
        println!("PASS re-entered through the same door; the mace remains in inventory and absent inside");
        // Save away from the arrival marker and with a different heading.
        // Leave before loading so restoring an interior also replaces a live exterior.
        let arrival = self.game.body.feet(1.0);
        self.game.cam.yaw -= 0.5;
        for _ in 0..12 { self.trip_step()?; }
        check(self.game.body.feet(1.0).distance(arrival) > 0.2, "indoor save pose remained on the marker")?;
        let indoors = self.game.snapshot();
        self.visit_slot(KeyCode::F5, &slot)?;
        check(Save::read(&slot, self.game.save_order())? == indoors, "F5 did not write the indoor pose and inventory")?;
        let bits = indoors.position.into_iter().chain([indoors.yaw])
            .map(|v| format!("{:08x}", v.to_bits())).collect::<Vec<_>>().join(" ");
        println!("{POSE_LINE}{bits}");
        self.walk_and_use(RETURN_DOOR, false)?;
        self.game.check_outside(&mut self.state.as_mut().ok_or("missing exterior renderer")?.gpu)?;
        self.visit_slot(KeyCode::F9, &slot)?;
        check(self.game.snapshot() == indoors, "restoring the indoor slot changed its pose or inventory")?;
        self.check_room(false)?;
        println!("PASS F5 and F9 restored the indoor pose and pickup in an isolated slot");
        Ok(())
    }

    fn read_inside(&mut self) -> Result<()> {
        let raw = std::env::var(EXPECTED)?;
        let bits: Vec<_> = raw.split_whitespace().map(|s| u32::from_str_radix(s, 16)).collect::<std::result::Result<_,_>>()?;
        let save = self.game.snapshot();
        let actual: Vec<_> = save.position.into_iter().chain([save.yaw]).map(f32::to_bits).collect();
        check(bits == actual && save.place == Place::interior(TRADER), "cold indoor load disagrees with the live pose observed before F5")?;
        self.check_room(false)?;
        self.game.check_inventory()?;
        let feet = self.game.body.feet(1.0);
        let entry = world::game_to_render().transform_point3(Vec3::new(ENTRY[0], ENTRY[1], ENTRY[2]));
        check(feet.distance(entry) > 0.2 && (save.yaw + ENTRY[3]).abs() > 0.2, "cold indoor pose landed on the entry marker")?;
        for _ in 0..36 {
            self.update(DT);
            let p = self.game.body.feet(1.0);
            let floor = self.game.ground.floor(p.x, p.y, p.z);
            check(self.game.body.cur.on_ground > 0.5 && p.distance(feet) < 0.025 && (p.y-floor).abs() < 0.025,
                format!("unsupported idle tick after cold indoor load at {p:.4}, floor {floor:.4}"))?;
        }
        self.walk_and_use(RETURN_DOOR, false)?;
        self.game.check_marker(Place::world(TAMRIEL), EXIT)?;
        self.game.check_outside(&mut self.state.as_mut().ok_or("missing exterior renderer")?.gpu)?;
        self.game.check_inventory()?;
        println!("PASS cold indoor --load restored the observed pose, stood on its floor for 36 ticks and exited to a rendered, streaming Tamriel");
        Ok(())
    }

    fn check_room(&self, mace_present: bool) -> Result<()> {
        let w = self.game.world.as_ref().ok_or("no indoor scene retained")?;
        let feet = self.game.body.feet(1.0);
        check(w.terrain.is_empty() && w.water.is_empty() && w.land_textures.is_empty() && w.interior_light.is_some()
            && self.game.stream.is_none() && self.game.ground.terrain(feet.x, feet.z).is_none()
            && self.state.as_ref().is_some_and(|s| s.gpu.interior_only()),
            "interior still has exterior terrain, water or a worker, or lacks authored lighting")?;
        check(self.game.avatar.is_some() && self.game.ground.triangle_count() > 0 && w.placed.iter().any(|r| r.form == RETURN_DOOR),
            "interior lacks its player, collision or the placed return door")?;
        let count = w.placed.iter().filter(|r| r.form == MACE).count();
        check(count == usize::from(mace_present) && self.game.trip_centre(MACE).is_ok() == mace_present,
            format!("mace geometry mismatch: {} placed, target expected {mace_present}", count))
    }

    pub(super) fn trip_step(&mut self) -> Result<()> {
        self.keys.insert(KeyCode::KeyW);
        self.update(DT);
        self.keys.remove(&KeyCode::KeyW);
        if let Some(stream) = &mut self.game.stream {
            let p = self.game.body.cur;
            stream.update(&mut self.state.as_mut().ok_or("no live GPU")?.gpu, &mut self.game.ground,
                Vec2::new(p.x, p.z), Vec2::new(p.vx, p.vz))?;
        }
        Ok(())
    }

    pub(super) fn walk_and_use(&mut self, form: u32, check_behind: bool) -> Result<()> {
        let target = self.game.trip_centre(form)?;
        let start = self.game.body.feet(1.0);
        for tick in 0..600 {
            self.game.trip_aim(target);
            let selected = self.game.visits.as_ref().unwrap().meshes.pick(self.game.cam.pos, self.game.cam.dir(), REACH, &self.game.ground);
            if selected == Some(form) {
                if check_behind {
                    self.game.cam.yaw += std::f32::consts::PI;
                    self.game.cam.pos = player_body::first_eye(self.game.body.eye(1.0), self.game.cam.yaw, self.game.cam.pitch);
                    check(!self.activate()?, "activated the door while facing away")?;
                    self.game.trip_aim(target);
                }
                let feet = self.game.body.feet(1.0);
                let before = self.game.snapshot();
                // The prompt names what E is about to act on, from the same pick E uses.
                let prompt = self.prompt();
                let Some((Some(verb), name)) = &prompt else { return Err(format!("no prompt for selectable form {form:06X}: {prompt:?}").into()) };
                check(*verb == if form == MACE { "Take" } else { "Open" } && !name.is_empty() && (form != MACE || name == "Iron Mace"),
                    format!("wrong prompt for {form:06X}: {verb} {name}"))?;
                println!("PASS prompt for {form:06X}: E {verb}, {name}");
                if let (Some(path), true) = (self.shot_path.as_deref().map(Path::new), form == FRONT_DOOR) {
                    let (shown, hud, gpu) = (self.hud_view(), self.hud.as_mut().ok_or("no HUD")?, &self.state.as_ref().ok_or("no renderer")?.gpu);
                    hud.aim(prompt.clone());
                    hud.frame(shown, 1.0);
                    let mut rgba = gpu.capture(&self.game.cam, 1600, 900);
                    hud.stamp_onto(&mut rgba, 1600, 900);
                    let out = path.with_file_name(format!("{}-door-prompt.png", path.file_stem().and_then(|s| s.to_str()).unwrap_or("trip")));
                    crate::gpu::write_png(&out, 1600, 900, &rgba)?;
                    println!("kiln: door prompt shot {}", out.display());
                }
                let pixels = (form == MACE).then(|| PickupPixels::capture(self, target)).transpose()?;
                self.visit_key(KeyCode::KeyE);
                let after = self.game.snapshot();
                check(self.game.hit_queued.is_none() && (after.place != before.place || after.inventory != before.inventory),
                    format!("E missed selectable form {form:06X}"))?;
                if let Some(proof) = pixels { proof.check(self)?; }
                println!("PASS activated {form:06X} after {tick} walking ticks ({:.2} m from {start:.2} to {feet:.2})", feet.distance(start));
                return Ok(());
            }
            // The stick always points forward. Doors and items are activated by the
            // player's ordinary reachable triangle ray, never by their form ID.
            self.trip_step()?;
        }
        Err(format!("could not walk to {form:06X} from {start:.3}; stopped at {:.3}, target {target:.3}, eye {:.3}", self.game.body.feet(1.0), self.game.cam.pos).into())
    }

    pub(super) fn walk_waypoint(&mut self, waypoint: Vec2, leg: &str) -> Result<()> {
        for _ in 0..100 {
            let p = self.game.body.cur;
            let delta = waypoint - Vec2::new(p.x, p.z);
            if delta.length() < 0.15 { return Ok(()); }
            self.game.cam.yaw = (-delta.x).atan2(-delta.y);
            self.trip_step()?;
        }
        Err(format!("blocked walking {leg} at {:.3}", self.game.body.feet(1.0)).into())
    }
}

impl Game {
    pub(super) fn check_marker(&self, place: Place, [x, y, z, heading]: [f32; 4]) -> Result<()> {
        let save = self.snapshot();
        let feet = Vec3::from(save.position);
        let unit = kiln_formats::UNIT_M;
        let expected = Vec3::new(x * unit, z * unit, -y * unit);
        check(save.place == place && feet.distance(expected) < 0.002 && (save.yaw + heading).abs() < 0.0001,
            format!("door marker mismatch: expected {place:?} {expected:.4} yaw {:.6}, got {:?} {feet:.4} yaw {:.6}", -heading, save.place, save.yaw))
    }

    pub(super) fn check_outside(&self, gpu: &mut Gpu) -> Result<()> {
        let feet = self.body.feet(1.0);
        let cell = world::terrain_cell(feet.x, feet.z);
        let stream = self.stream.as_ref().ok_or("Tamriel worker is absent")?;
        stream.wait_for_retire()?;
        check(stream.resident().iter().any(|t| t.centre == cell) && self.ground.terrain(feet.x, feet.z).is_some(),
            "Tamriel did not restore the resident door tile and its LAND")?;

        let b = self.bandit.as_ref().ok_or("Tamriel yard bandit was not restored")?;
        // A fighting bandit owns its animated geometry and weapon; the stationary
        // road bystander has its skinned meshes registered directly on Bandit.
        let ids = if let Some(f) = &b.fight {
            f.draw(&b.rd, gpu, &b.sword_mesh, 1.0);
            &f.foe.sword_ids
        } else {
            let pose = b.rd.bone_world(&b.ch, 1.0);
            for (part, &id) in b.ids.iter().enumerate() {
                gpu.update_dynamic(id, &b.ch.skin(part, &pose), b.rd.model());
            }
            &b.ids
        };
        let visible = gpu.dynamic_visibility();
        check(!gpu.interior_only() && ids.iter().any(|&i| visible.get(i) == Some(&true)),
            "Tamriel did not restore the exterior renderer and visible yard bandit")?;
        let frame = gpu.capture(&self.cam, 320, 180);
        let foreground: HashSet<_> = frame.chunks_exact(4).skip(320 * 90).map(|p| [p[0]/8, p[1]/8, p[2]/8]).collect();
        check(foreground.len() > 12, "rendered exterior foreground is empty")
    }

    fn check_inventory(&self) -> Result<()> {
        let save = &self.visits.as_ref().ok_or("missing interactions")?.save;
        let id = Place::interior(TRADER).reference(MACE);
        check(save.inventory.len() == 1 && save.inventory.get(&id).is_some_and(|i| i.base == MACE_BASE && i.count == 1),
            format!("unexpected inventory {:#?}", save.inventory))
    }

    pub(super) fn trip_centre(&self, form: u32) -> Result<Vec3> {
        self.visits.as_ref().and_then(|v| v.meshes.centre(form))
            .ok_or_else(|| format!("trip has no selectable mesh for {form:06X}").into())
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
}

// The control pair measures same-scene temporal noise. Compare only pixels whose
// camera rays intersect the visible mace; the HUD is a separate pass.
struct PickupPixels {
    cam: Camera,
    mask: Vec<usize>,
    control: Vec<u8>,
    before: Vec<u8>,
}

impl PickupPixels {
    const WIDTH: u32 = 320;
    const HEIGHT: u32 = 180;

    fn capture(app: &App, target: Vec3) -> Result<Self> {
        let gpu = &app.state.as_ref().ok_or("missing indoor renderer")?.gpu;
        let mut cam = Camera { pos: app.game.cam.pos, yaw: app.game.cam.yaw, pitch: app.game.cam.pitch, fov_y: app.game.cam.fov_y };
        app.game.avatar.as_ref().ok_or("missing indoor avatar")?.draw(gpu, &app.game.ground, &app.game.body, &mut cam, &app.game.cut_aim, 1.0);
        let (w, h) = (Self::WIDTH, Self::HEIGHT);
        let forward = cam.dir();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        let tangent = (cam.fov_y * 0.5).tan();
        let ndc = (cam.proj(w as f32/h as f32) * cam.view()).project_point3(target);
        let x = ((1.0 + ndc.x) * 0.5 * w as f32) as i32;
        let y = ((1.0 - ndc.y) * 0.5 * h as f32) as i32;
        let meshes = &app.game.visits.as_ref().ok_or("missing activation meshes")?.meshes;
        let mut mask = Vec::new();
        for row in (y-20).max(0)..(y+21).min(h as i32) {
            for col in (x-20).max(0)..(x+21).min(w as i32) {
                let dx = (2.0 * (col as f32 + 0.5) - w as f32) / h as f32;
                let dy = 1.0 - 2.0 * (row as f32 + 0.5) / h as f32;
                let ray = forward + tangent * (right * dx + up * dy);
                if meshes.pick(cam.pos, ray, REACH, &app.game.ground) == Some(MACE) {
                    mask.push((row as usize * w as usize + col as usize) * 4);
                }
            }
        }
        check(mask.len() >= 8, format!("only {} pixels hit the mace in the pickup frame", mask.len()))?;
        let control = gpu.capture(&cam, w, h);
        let before = gpu.capture(&cam, w, h);
        Ok(Self { cam, mask, control, before })
    }

    fn check(self, app: &App) -> Result<()> {
        let gpu = &app.state.as_ref().ok_or("missing indoor renderer")?.gpu;
        let after = gpu.capture(&self.cam, Self::WIDTH, Self::HEIGHT);
        let delta = |a: &[u8], b: &[u8], i| (0usize..3).map(|c| u8::abs_diff(a[i+c], b[i+c])).max().unwrap();
        let changed = self.mask.iter().filter(|&&i| {
            let noise = delta(&self.control, &self.before, i);
            delta(&self.before, &after, i) >= noise.saturating_add(8)
        }).count();
        check(changed >= 4.max(self.mask.len()/10),
            format!("pickup GPU mismatch: {changed}/{} mace pixels changed beyond control noise", self.mask.len()))?;
        println!("PASS {changed}/{} visible mace pixels changed on the GPU beyond matched control noise", self.mask.len());
        Ok(())
    }
}

//! A live gate crossing and a second process returning from the market.
use crate::interior_trip::{check, run_slot, POSE_LINE, SAVE_LINE};
use crate::interiors::Result;
use crate::save::{Place, Save};
use crate::{world, App, Game, Gpu, Camera, Collision, KeyCode};
use glam::{Vec2, Vec3};
use kiln_core::player::{Ground, RADIUS};
use kiln_formats::UNIT_M;
use std::{
    collections::BTreeMap,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

const TAMRIEL: u32 = 0x3c;
const CITY: u32 = 0x1a26f;
const GATE: u32 = 0x1b1f1;
const RETURN_GATE: u32 = 0x1b1f3;
// Independent Skyrim.esm XTEL observations, in game units and clockwise radians.
const ENTRY: [f32; 4] = [19516.027, -7428.3696, -3639.5596, 1.5707964];
const EXIT: [f32; 4] = [19243.535, -7427.343, -3595.4053, -1.5707828];
pub(super) const START_CELL: (i32, i32) = (4, -2);
const EXPECTED: &str = "KILN_WHITERUN_TRIP_POSE";
const CITY_SLOT: &str = "KILN_WHITERUN_TRIP_SLOT";

// The turns on Skyrim's navigable street from the main gate to
// WhiterunMarketplaceMarker (REFR 02BE1B), in render X/Z metres.
const STREET: &[[f32; 2]] = &[
    [278.835, 106.133],
    [288.88, 105.75],
    [291.94, 108.04],
    [295.50, 109.79],
    [299.47, 107.82],
    [303.59, 107.08],
    [308.21, 106.31],
    [312.68, 106.43],
    [314.35, 104.78],
    [319.61, 106.28],
    [326.87, 106.86],
    [331.63, 108.03],
    [336.07, 109.06],
    [339.99, 107.89],
    [343.55, 106.85],
    [346.37, 105.69],
    [349.14, 106.19],
    [352.54, 105.54],
    [354.748, 106.638],
];

pub(super) fn player_start(ground: &Collision) -> (Vec3, f32) {
    let x = EXIT[0] * UNIT_M - 6.0;
    let z = -EXIT[1] * UNIT_M;
    (Vec3::new(x, ground.floor(x, EXIT[2] * UNIT_M + 0.5, z), z), -ENTRY[3])
}

pub(super) fn launch(data: &Path, shot: Option<&str>) -> Result<()> {
    let exe = std::env::current_exe()?;
    let child = |phase: &str| {
        let mut cmd = Command::new(&exe);
        cmd.arg("--data").arg(data).args([phase, "--size", "960", "540"]);
        if let Some(path) = shot {
            cmd.arg("--shot").arg(path);
        }
        cmd
    };
    let (log, slot) = run_slot(&mut child("--whiterun-trip-enter"))?;
    let pose = log
        .lines()
        .find_map(|line| line.strip_prefix(POSE_LINE))
        .ok_or("missing live market pose")?;
    let status = child("--whiterun-trip-return")
        .arg("--load")
        .arg(&slot)
        .env(EXPECTED, pose)
        .env(CITY_SLOT, &slot)
        .status()?;
    if !status.success() {
        return Err(format!("cold Whiterun --load {} exited {status}", slot.display()).into());
    }
    std::fs::remove_file(slot)?;
    println!("PASS Whiterun gate, market walk, fresh-process restore and return to Tamriel");
    Ok(())
}

fn pose_bits(save: &Save) -> String {
    save.position
        .iter()
        .chain([&save.yaw])
        .map(|v| format!("{:08x}", v.to_bits()))
        .collect::<Vec<_>>()
        .join(" ")
}

impl App {
    pub(super) fn enter_whiterun_trip(&mut self) -> Result<()> {
        let start = self.game.body.feet(1.);
        self.walk_and_use(GATE, true)?;
        self.game.check_marker(Place::world(CITY), ENTRY)?;
        check(
            start.x < EXIT[0] * UNIT_M - 5.,
            "trip started within reach of the outside door",
        )?;
        self.game.settle_whiterun_stream(&mut self.state.as_mut().ok_or("live renderer missing")?.gpu)?;
        self.game.check_city_source()?;
        self.game.check_city_seams()?;
        let launch = self.game.initial;
        for &waypoint in &STREET[1..] {
            self.city_walk(waypoint)?;
        }
        let p = self.game.body.cur;
        let (cx, cy) = world::terrain_cell(p.x, p.z);
        check(
            (cx - launch.centre.0).abs() > launch.radius || (cy - launch.centre.1).abs() > launch.radius,
            "market walk never stepped onto a streamed city tile",
        )?;
        self.game.settle_whiterun_stream(&mut self.state.as_mut().ok_or("live renderer missing")?.gpu)?;
        self.game.check_city_seams()?;
        self.game.city_memory(&mut self.state.as_mut().ok_or("no live renderer")?.gpu, "Whiterun market")?;
        self.market_views(false)?;
        let save = self.game.snapshot();
        let marker = Vec3::new(354.748, -48.467, 106.638);
        check(
            Vec3::from(save.position).distance(marker) < 0.6,
            format!("missed WhiterunMarketplaceMarker: {:?}", save.position),
        )?;
        let path = Save::new(Place::world(TAMRIEL), start.into(), 0.).write_trip(self.game.save_order())?;
        self.visit_slot(KeyCode::F5, &path)?;
        check(Save::read(&path, self.game.save_order())? == save, "F5 did not store the live Whiterun spot")?;
        println!("{POSE_LINE}{}", pose_bits(&save));
        println!("{SAVE_LINE}{}", path.display());
        Ok(())
    }

    pub(super) fn resume_whiterun_trip(&mut self) -> Result<()> {
        let save = self.game.snapshot();
        let full_mana = self.game.magic.as_ref().ok_or("missing city caster")?.cast.caster.magicka;
        check(
            save.place == Place::world(CITY) && pose_bits(&save) == std::env::var(EXPECTED)?,
            "cold --load disagrees with the Whiterun pose observed before F5",
        )?;
        self.game.settle_whiterun_stream(&mut self.state.as_mut().ok_or("live renderer missing")?.gpu)?;
        self.game.check_city_seams()?;
        self.game.check_market_stall()?;
        let feet = Vec3::from(save.position);
        for _ in 0..36 {
            self.update(crate::DT);
            let p = self.game.body.cur;
            check(
                p.on_ground > 0.5
                    && self.game.body.feet(1.).distance(feet) < 0.025
                    && (p.y - self.game.ground.floor(p.x, p.y, p.z)).abs() < 0.025,
                "cold city pose lost support while idle",
            )?;
        }
        println!("PASS fresh process stood on the saved market spot for 36 ticks");
        self.market_views(true)?;
        self.game.city_memory(&mut self.state.as_mut().ok_or("no live renderer")?.gpu, "cold Whiterun market")?;
        for &waypoint in STREET[..STREET.len() - 1].iter().rev() {
            self.city_walk(waypoint)?;
        }
        self.check_closed_gate()?;
        self.cast_and_leave_whiterun()?;
        self.game.check_marker(Place::world(TAMRIEL), EXIT)?;
        self.game.check_outside(&mut self.state.as_mut().ok_or("missing exterior renderer")?.gpu)?;
        self.game.settle_whiterun_stream(&mut self.state.as_mut().ok_or("live renderer missing")?.gpu)?;
        self.game.city_memory(&mut self.state.as_mut().ok_or("no live renderer")?.gpu, "outside the Whiterun gate")?;
        let outside = self.game.snapshot();
        let outside_slot = outside.write_trip(self.game.save_order())?;
        let city_slot = std::env::var_os(CITY_SLOT).ok_or("no original city slot")?;
        self.visit_slot(KeyCode::F9, Path::new(&city_slot))?;
        check(
            self.game.snapshot() == save,
            "F9 from Tamriel did not restore the saved city pose",
        )?;
        self.game.check_market_stall()?;
        self.visit_slot(KeyCode::F9, &outside_slot)?;
        check(
            self.game.snapshot() == outside,
            "F9 from Whiterun did not restore the exterior pose",
        )?;
        self.game.check_outside(&mut self.state.as_mut().ok_or("missing exterior renderer")?.gpu)?;
        let magic = self.game.magic.as_ref().unwrap();
        let spent = magic.cast.caster.magicka;
        let spell = magic.book.composed.clone();
        check(spent < full_mana, "missing magicka cost before fallen reload")?;
        // Replay the same fallen state for both destinations, including when the fight is parked.
        for slot in [outside_slot.as_path(), Path::new(&city_slot)] {
            use kiln_core::magic::Equipped;
            let fight = self.game.bandit.as_mut().and_then(|b| b.fight.as_mut()).ok_or("no fight outside the gate")?;
            let next_round = fight.round + 1;
            fight.you.strike(fight.you.max);
            fight.over = Some((0., true));
            self.game.magic.as_mut().unwrap().cast.caster.magicka = spent;
            self.visit_slot(KeyCode::F9, slot)?;
            let bandit = self.game.bandit.as_ref().or_else(|| self.game.parked.as_ref().map(|(b, _)| b)).unwrap();
            let fight = bandit.fight.as_ref().unwrap();
            let caster = &self.game.magic.as_ref().unwrap().cast.caster;
            check(fight.round == next_round && fight.you.hp == fight.you.max && caster.magicka == full_mana
                && matches!(caster.hands[1].equipped(), Equipped::Sword)
                && matches!(caster.hands[0].equipped(), Equipped::Spell(s) if std::sync::Arc::ptr_eq(s, &spell)),
                "fallen F9 failed to restore round resources and keep the equipped hands")?;
        }
        // A subsequent live return must carry the current pool without starting the round again.
        self.game.magic.as_mut().unwrap().cast.caster.magicka = spent;
        self.visit_slot(KeyCode::F9, &outside_slot)?;
        check(self.game.magic.as_ref().unwrap().cast.caster.magicka == spent, "return from a fallen city reload refilled magicka twice")?;
        println!("PASS fallen F9 to Tamriel or Whiterun starts one fresh round and keeps both equipped hands");
        std::fs::remove_file(outside_slot)?;
        println!("PASS F9 restored the city and exterior slots across a live worldspace change");
        Ok(())
    }

    fn city_grounded_step(&mut self) -> Result<()> {
        self.trip_step()?;
        let p = self.game.body.cur;
        let floor = self.game.ground.floor(p.x, p.y, p.z);
        check(
            p.on_ground > 0.5 && (floor - p.y).abs() < 0.025 && self.game.ground.terrain(p.x, p.z).is_some(),
            format!(
                "city walk lost foot support at ({:.3},{:.3},{:.3}), floor {floor:.3}",
                p.x, p.y, p.z
            ),
        )
    }

    fn city_walk(&mut self, waypoint: [f32; 2]) -> Result<()> {
        let target = Vec2::from(waypoint);
        let start = self.game.body.feet(1.);
        for _ in 0..600 {
            let delta = target - Vec2::new(self.game.body.cur.x, self.game.body.cur.z);
            if delta.length() < 0.15 {
                return Ok(());
            }
            self.game.cam.yaw = (-delta.x).atan2(-delta.y);
            self.city_grounded_step()?;
        }
        Err(format!(
            "Whiterun street blocked from {start:.3} toward {target:.3} at {:.3}",
            self.game.body.feet(1.)
        )
        .into())
    }

    fn check_closed_gate(&mut self) -> Result<()> {
        let start = self.game.body.feet(1.);
        let target = self.game.trip_centre(RETURN_GATE)?;
        let direction = Vec3::new(target.x - start.x, 0., target.z - start.z).normalize();
        let wall = self.game
            .ground
            .raycast_distance(start + Vec3::Y, direction, 12.)
            .ok_or("could not find closed gate face")?;
        self.game.cam.yaw = (-direction.x).atan2(-direction.z);
        for _ in 0..180 {
            self.city_grounded_step()?;
            check(
                (self.game.body.feet(1.) - start).dot(direction) < wall,
                "player crossed the closed city gate",
            )?;
        }
        let clearance = wall - (self.game.body.feet(1.) - start).dot(direction);
        check(
            (0.05..RADIUS + 0.4).contains(&clearance),
            format!("closed gate did not stop player at its face: {clearance:.3} m"),
        )?;
        println!("PASS 180 forward ticks into the closed Whiterun gate, body stopped {clearance:.3} m from its face");
        Ok(())
    }

    fn cast_and_leave_whiterun(&mut self) -> Result<()> {
        use kiln_core::magic::Equipped;
        use std::sync::Arc;
        use winit::event::{ElementState, MouseButton};

        // From the closed gate, fire along the street we just walked.
        self.game.cam.yaw += std::f32::consts::PI;
        self.game.cam.pitch = 0.;
        let magic = self.game.magic.as_ref().ok_or("no live casting in Whiterun")?;
        let spell = magic.book.composed.clone();
        let full = magic.cast.caster.magicka;
        let clock = |app: &App| app.game.resident.as_ref().map(|r| r.snapshot().tick);
        let start_tick = clock(self).ok_or("missing resident clock in Whiterun")?;
        check(self.spell_key(KeyCode::Digit2), "left-hand spell key was ignored in Whiterun")?;
        self.hand_button(MouseButton::Right, ElementState::Pressed);
        for tick in 1..=spell.charge_ticks() {
            self.update(crate::DT);
            let cast = &self.game.magic.as_ref().unwrap().cast;
            check(
                cast.caster.hands[0].charge() == Some(tick) && cast.caster.magicka == full
                    && clock(self) == Some(start_tick + u64::from(tick)),
                format!("Whiterun charge, magicka or resident clock diverged on tick {tick}"),
            )?;
        }
        if let Some(path) = self.shot_path.as_deref().map(Path::new) {
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("invalid city screenshot name")?;
            let gpu = &self.state.as_ref().unwrap().gpu;
            let cast = &self.game.magic.as_ref().unwrap().cast;
            self.game.avatar.as_ref().ok_or("missing city avatar")?.draw_with_cast(
                gpu, &self.game.ground, &self.game.body, &mut self.game.cam, &self.game.cut_aim, 1., Some(cast),
            );
            gpu.screenshot(&self.game.cam, 960, 540, &path.with_file_name(format!("{stem}-charge.png")))?;
        }
        self.hand_button(MouseButton::Right, ElementState::Released);
        self.update(crate::DT);
        let cast = &self.game.magic.as_ref().unwrap().cast;
        let mana = cast.caster.magicka;
        let release_tick = start_tick + u64::from(spell.charge_ticks()) + 1;
        check(clock(self) == Some(release_tick), "Whiterun release advanced the resident clock incorrectly")?;
        check(
            mana == full - spell.cost() && matches!(&cast.bolts[..], [bolt] if Arc::ptr_eq(bolt.spell(), &spell)),
            format!("Whiterun release left {} bolts and {mana} magicka", cast.bolts.len()),
        )?;
        self.walk_and_use(RETURN_GATE, false)?;
        let cast = &self.game.magic.as_ref().ok_or("casting lost on the return to Tamriel")?.cast;
        check(
            clock(self) == Some(release_tick) && cast.bolts.is_empty() && cast.bursts.is_empty()
                && cast.caster.magicka == mana && matches!(cast.caster.hands[1].equipped(), Equipped::Sword)
                && matches!(cast.caster.hands[0].equipped(), Equipped::Spell(s) if Arc::ptr_eq(s, &spell)),
            "return door failed to clear the live bolt and carry both hands and magicka on the release tick",
        )?;
        println!("PASS Whiterun street cast spent {:.2} magicka and the return gate cleared the bolt and preserved the loadout", spell.cost());
        Ok(())
    }

    fn market_views(&mut self, cold: bool) -> Result<()> {
        let Some(path) = self.shot_path.as_deref().map(Path::new) else {
            return Ok(());
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid screenshot filename")?;
        let gpu = &self.state.as_ref().ok_or("no city renderer")?.gpu;
        let avatar = self.game.avatar.as_ref().ok_or("no equipped player")?;
        // Fixed player-height cameras over the street. Both processes photograph
        // the same foreground, including when their original stream tiles differ.
        avatar.hide(gpu);
        for (suffix, street, target, vertical_fov) in [
            (
                "",
                Vec3::new(355.235, -48.5, 115.862),
                Vec3::new(404., -8., -20.),
                48.0_f32,
            ),
            (
                "-market",
                Vec3::new(344.7, -48.5, 106.8),
                Vec3::new(359., -46.8, 105.5),
                70.,
            ),
        ] {
            let floor = self.game.ground.floor(street.x, street.y, street.z);
            check(
                (floor - street.y).abs() < 2.,
                format!("missing street for camera at {street:.3} (floor {floor:.3})"),
            )?;
            let eye = Vec3::new(street.x, floor + crate::EYE, street.z);
            let d = target - eye;
            let yaw = (-d.x).atan2(-d.z);
            let pitch = d.y.atan2(d.x.hypot(d.z));
            let cam = Camera {
                pos: eye,
                yaw,
                pitch,
                fov_y: vertical_fov.to_radians(),
            };
            let cold = if cold { "-cold" } else { "" };
            let out = path.with_file_name(format!("{stem}{suffix}{cold}.png"));
            gpu.screenshot(&cam, 1600, 900, &out)?;
            println!(
                "kiln: Whiterun view {} --cam {:.5} {:.5} {:.5} {:.5} {:.5}, FOV {vertical_fov}",
                out.display(),
                eye.x,
                eye.y,
                eye.z,
                yaw.to_degrees(),
                pitch.to_degrees()
            );
        }
        Ok(())
    }
}

impl Game {
    fn city_memory(&self, gpu: &mut Gpu, place: &str) -> Result<()> {
        let (working, private, peak) =
            crate::road_trip::process_memory().ok_or("process memory counters unavailable")?;

        let tiles = self.stream.as_ref().ok_or("no live exterior stream")?.resident().len();
        println!("kiln: {place}, {tiles} resident tiles, {} collision triangles, {} MiB working set, {} MiB private, {} MiB peak working set, {} MiB tracked GPU",
            self.ground.triangle_count(), working >> 20, private >> 20, peak >> 20, gpu.resident_bytes() >> 20);
        Ok(())
    }

    // An independent ray against WRMarketStand02's selected mesh must hit at
    // the same depth as the live world's first solid face. Tamriel has no stall here.
    fn check_market_stall(&self) -> Result<()> {
        let files = self.files.as_ref().ok_or("no Whiterun source")?;
        let id = 0x5b2e4;
        let stand = files
            .references_at((6, -2), 0)?
            .into_iter()
            .find(|r| r.form == id)
            .ok_or("market stall missing")?;
        let target = files.activation_meshes(&[stand])?;
        let top = target.centre(id).ok_or("market stall mesh missing")? + Vec3::Y * 10.;
        let depth = self
            .ground
            .raycast_distance(top, Vec3::NEG_Y, 18.)
            .ok_or("market stall missing from collision")?;
        check(
            target.pick(top, Vec3::NEG_Y, depth + 0.002, &self.ground) == Some(id)
                && target.pick(top, Vec3::NEG_Y, depth - 0.002, &self.ground).is_none(),
            format!("live surface does not match market stall 05B2E4 under {top:.3} at {depth:.3} m"),
        )?;
        println!("PASS cold city collision hit WRMarketStand02 (05B2E4) at its authored mesh depth");
        Ok(())
    }

    fn settle_whiterun_stream(&mut self, gpu: &mut Gpu) -> Result<()> {
        let stream = self.stream.as_mut().ok_or("exterior stream missing")?;

        let start = Instant::now();
        let pos = Vec2::new(self.body.cur.x, self.body.cur.z);
        loop {
            stream.update(gpu, &mut self.ground, pos, Vec2::ZERO)?;
            if stream.settled() {
                break;
            }
            if start.elapsed() > Duration::from_secs(180) {
                return Err(format!("stream timed out at {pos}").into());
            }
            gpu.device.poll(wgpu::Maintain::Poll);
            std::thread::sleep(Duration::from_millis(5));
        }
        stream.wait_for_retire()?;
        gpu.device.poll(wgpu::Maintain::Wait);
        Ok(())
    }

    fn check_city_seams(&self) -> Result<()> {
        check(
            self.avatar.is_some() && self.bandit.is_none() && self.body.streaming && !self.body.interior,
            "city lacks the player or has the wrong scene mode",
        )?;
        let stream = self.stream.as_ref().ok_or("no city stream")?;
        let mut edges = 0;
        for tile in stream.resident() {
            let (x0, y0) = tile.centre;
            for y in y0 - tile.radius..=y0 + tile.radius {
                for x in x0 - tile.radius..=x0 + tile.radius {
                    let Some(h) = self.ground.land_heights((x, y)) else {
                        continue;
                    };
                    let files = self.files.as_ref().ok_or("no active city source")?;
                    let land = files.source_land((x, y))?.ok_or("resident LAND has no source")?;
                    check(
                        h.len() == land.heights.len()
                            && h.iter()
                                .zip(&land.heights)
                                .all(|(&a, &b)| (a - b * UNIT_M).abs() < 0.001),
                        format!("resident city LAND differs from worldspace source at ({x},{y})"),
                    )?;
                    for (dx, dy) in [(1, 0), (0, 1)] {
                        let Some(n) = self.ground.land_heights((x + dx, y + dy)) else {
                            continue;
                        };
                        check_edge((x, y), (dx, dy), h, n)?;
                        edges += 1;
                    }
                }
            }
        }
        check(edges >= 4, "insufficient resident city LAND for seam checks")?;
        println!("PASS {edges} resident Whiterun LAND seams, 33 vertices per edge");
        Ok(())
    }

    fn check_city_source(&self) -> Result<()> {
        let files = self.files.as_ref().ok_or("no city cell source")?;
        check(files.world_id() == CITY, "stream is reading the wrong worldspace")?;
        let mut terrain = BTreeMap::new();
        for ((w, x, y), _) in files.index().cells() {
            if w == CITY {
                let land = files
                    .source_land((x, y))?
                    .ok_or_else(|| format!("no effective LAND at city CELL ({x},{y})"))?;
                terrain.insert((x, y), land.heights.into_iter().map(|h| h * UNIT_M).collect::<Vec<_>>());
            }
        }
        let mut edges = 0;
        for (&(x, y), heights) in &terrain {
            for (dx, dy) in [(1, 0), (0, 1)] {
                if let Some(neighbor) = terrain.get(&(x + dx, y + dy)) {
                    check_edge((x, y), (dx, dy), heights, neighbor)?;
                    edges += 1;
                }
            }
        }
        check(
            terrain.len() == 113 && edges == 137,
            format!("city coverage changed: {} LAND cells, {edges} edges", terrain.len()),
        )?;
        println!("PASS all 137 effective LAND seams across WhiterunWorld's 113 authored cells");
        Ok(())
    }
}

fn check_edge((x, y): (i32, i32), (dx, dy): (i32, i32), h: &[f32], n: &[f32]) -> Result<()> {
    check(h.len() == 33 * 33 && n.len() == 33 * 33, "invalid city LAND dimensions")?;
    for i in 0..33 {
        let (a, b) = if dx == 1 {
            (33 * i + 32, 33 * i)
        } else {
            (33 * 32 + i, i)
        };
        if (h[a] - n[b]).abs() >= 0.001 || !h[a].is_finite() || !n[b].is_finite() {
            return Err(format!(
                "Whiterun LAND seam from ({x},{y}) to ({},{}) vertex {i}: {} / {}",
                x + dx,
                y + dy,
                h[a],
                n[b]
            )
            .into());
        }
    }
    Ok(())
}

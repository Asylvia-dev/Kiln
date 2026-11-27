//! Kiln: runs the user's own Skyrim install on a new engine.
//!   kiln-app [--data <Skyrim\Data>] [--cell X Y] [--radius N] [--spawn x z]
//!   kiln-app --shot out.png [--top] [--cam x y z yawDeg pitchDeg]   offscreen frame, for checks
//!   kiln-app --world morrowind|oblivion [--cell X Y] [--shot out.png | --check-textures]
//!   kiln-app --npc-day [--shot shots/npc-day.png]                     Embry's full day and the Trader return
//!   kiln-app --start-hour H [--clock]                                start the daily simulation at H (0..23)
//!   kiln-app --interior-trip [--shot shots/trader.png]               Riverwood door, pickup and fresh-process reload
//!   kiln-app --whiterun-trip [--shot shots/whiterun-plains.png]      walk the gate, market and cold-load return
//!   kiln-app --load <file>                                          resume a Kiln save
//!   kiln-app --walk [--shot out.png]                                scripted movement test
//!   kiln-app --seyda-neen-walk | --imperial-sewer-walk [--data DIR]   installed TES3/TES4 walks
//!   kiln-app --road-crossing                                        Riverwood to Honningbrew boundary check
//!   kiln-app --road-play                                            walk the streamed road yourself
//!   kiln-app --whiterun-play                                        walk the approach facing Whiterun
//!   kiln-app --whiterun-check [--shot out.png]                      check the city skyline through streaming transitions
//!   kiln-app --whiterun-view [--shot out.png] [--size W H]          photograph the overlook, river and city wall
//!   kiln-app --whiterun-bench [--size W H]                          time the westward approach and return
//!   kiln-app --road-bench [--size W H]                              time a rendered streaming round trip
//!   kiln-app --road-trip-bench [--size W H]                         time three round trips, Riverwood to Honningbrew
//!   kiln-app --road-trip-views [--shot out.png] [--size W H]        walked vs freshly launched views on that road
//!   kiln-app --road-bench-static [--size W H]                       same trip with the destination preloaded
//!   kiln-app --skyrim-audit | --region-check RX RY                  check Tamriel exterior collision by region
//!   kiln-app --skyrim-routes | --region-route RX RY                 replay a crossing in each selected region
//!   kiln-app --region-play RX RY                                    play at that region's tested crossing
//!   kiln-app --region-bench RX RY | --region-bench-static RX RY     time that crossing in a game window
//!   kiln-app --skyrim-views | --region-view RX RY [--shot out.png]   render representative exterior cells
//!   kiln-app --body [--shot out.png]                                load the bandit, check skinning
//!   kiln-app --magic                                                build and cast a spell at the Riverwood bandit
//!   kiln-app --player [--shot out.png]                              player model, foot plants, grip, camera views
//!   kiln-app --frames N                                             open the window, quit after N frames
//!   kiln-app --whiterun-play --frames N --shot out.png               capture the playable first-person view on exit

mod args;
mod capture;
mod walk_check;
mod arms;
mod player_body;
mod combat_motion;
mod audio;
mod block_check;
mod body_check;
mod carry_check;
mod fight_check;
mod jump_cut_check;
mod magic_check;
mod magic_data;
mod casting;
mod spellmaker;
mod live_magic;
mod cast_check;
mod cast_shots;
mod exterior_walk;
mod province;
mod province_scene;
mod road_crossing;
mod road_trip;
mod whiterun;
mod regions;
mod region_views;
mod region_routes;
mod stream;
#[cfg(test)]
mod stream_stress;
#[cfg(test)]
mod stream_edges;
#[cfg(test)]
mod texture_return;
mod body;
mod collapse;
mod collision;
mod fight;
mod nav;
mod pursuit;
mod gpu;
mod hud;
mod save;
mod interiors;
mod interior_trip;
mod interior_lights;
mod resident;
mod resident_actor;
mod whiterun_trip;
mod ragdoll;
mod sword;
mod tuning;
mod world;
use kiln_core::swing::guard as guard_pose;

pub(crate) use args::{args, Args, RegionCommand};
pub(crate) use capture::{film, film_scene, shot, shot_with};
pub(crate) use walk_check::walk_test;
use collision::Collision;
use glam::Vec3;
use gpu::{Camera, Gpu};
use kiln_core::player::{step_player, Ground, PState, FLAG_JUMP, FLAG_SPRINT};
use kiln_core::tune::{Tune, DEFAULTS};
use std::collections::HashSet;
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

const DT: f32 = 1.0 / 60.0;
const EYE: f32 = 1.62;

type Region = (i32, i32);

/// Step smoothing: a critically damped spring from the eye toward the feet while on the ground,
/// so stairs and kerbs read as a glide with no sudden starts. In the air (jumps, falls) it
/// follows exactly. Never lags more than 0.6 m. Returns (height, velocity).
fn smooth_eye(prev: f32, vel: f32, target: f32, grounded: bool, dt: f32) -> (f32, f32) {
    if !grounded || (target - prev).abs() > 1.0 {
        return (target, 0.0);
    }
    let omega = 13.0;
    let x = prev - target;
    let e = (-omega * dt).exp();
    let t = (vel + omega * x) * dt;
    let v = (vel - omega * t) * e;
    let y = target + (x + t) * e;
    (y.clamp(target - 0.6, target + 0.6), v)
}

/// The player's sword (we don't draw its sheath shape).
const SWORD: &str = r"meshes\weapons\iron\1stpersonlongsword.nif";
pub const SKELETON: &str = r"meshes\actors\character\character assets\skeleton.nif";
/// The bandit, from the player's install. shortcut: fixed mesh list; the NPC record chain
/// (leveled lists, templates, face data) is not resolved yet, so the face is the stock head.
pub const BANDIT: [&str; 5] = [
    r"meshes\armor\bandit\body1m_1.nif",
    r"meshes\armor\bandit\glovesm_1.nif",
    r"meshes\armor\bandit\bootsm_1.nif",
    r"meshes\armor\bandit\hatm_1.nif",
    r"meshes\actors\character\character assets\malehead.nif",
];

/// How much a lean signal (starting at 0, pushed positive) rings: the farthest it swings back
/// past zero after its peak, and how many times it turns around by more than 5 mm.
fn wobble(s: &[f32]) -> (f32, usize) {
    let pk = s.iter().enumerate().fold((0, f32::MIN), |m, (i, &v)| if v > m.1 { (i, v) } else { m }).0;
    let rebound = s[pk..].iter().cloned().fold(0f32, |m, v| m.max(-v));
    let (mut swings, mut dir, mut ext) = (0usize, -1f32, s[pk]);
    for &v in &s[pk..] {
        if (v - ext) * dir > 0.0 {
            ext = v;
        } else if (ext - v) * dir > 0.005 {
            swings += 1;
            dir = -dir;
            ext = v;
        }
    }
    (rebound, swings)
}

/// The way you face at spawn: toward the inn, the heart of the village.
fn start_yaw(w: &world::WorldData, feet: Vec3) -> f32 {
    w.placed.iter().find(|p| p.model.contains("inn01")).map(|p| {
        let c = p.m.transform_point3((p.lo + p.hi) * 0.5);
        let d = c - feet;
        (-d.x).atan2(-d.z)
    }).unwrap_or(0.0)
}

/// Where the bandit stands: about three metres in front of you on level, open ground (both feet
/// on the same surface, not half on a rock), facing you. Shared by the game and `--body`.
fn bandit_spot(ground: &Collision, feet: Vec3, yaw: f32) -> (Vec3, f32) {
    let fwd = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
    let side = Vec3::new(fwd.z, 0.0, -fwd.x);
    let level = |p: Vec3| -> Option<f32> {
        let t = ground.terrain(p.x, p.z)?;
        let f = ground.floor(p.x, t + 0.3, p.z);
        if !f.is_finite() || (f - t).abs() > 0.04 {
            return None; // standing on a rock or a mesh, not open ground
        }
        let mut hs = vec![f];
        for (dx, dz) in [(0.35, 0.0), (-0.35, 0.0), (0.0, 0.35), (0.0, -0.35)] {
            let q = p + side * dx + fwd * dz;
            let fq = ground.floor(q.x, f + 0.3, q.z);
            if !fq.is_finite() || (fq - ground.terrain(q.x, q.z)?).abs() > 0.04 {
                return None;
            }
            hs.push(fq);
        }
        let (lo, hi) = hs.iter().fold((f32::MAX, f32::MIN), |(a, b), &h| (a.min(h), b.max(h)));
        // Open around him: nothing to stand against.
        let clear = ground.collide(p.x, f, p.z, 0.6) == (p.x, p.z);
        (hi - lo < 0.06 && clear).then_some(f)
    };
    for ring in 0..12 {
        let r = ring as f32 * 0.25;
        let steps = (ring * 6).max(1);
        for k in 0..steps {
            let a = k as f32 / steps as f32 * std::f32::consts::TAU;
            let p = feet + fwd * 3.0 + side * (a.cos() * r) + fwd * (a.sin() * r);
            if let Some(y) = level(p) {
                return (Vec3::new(p.x, y, p.z), yaw + std::f32::consts::PI);
            }
        }
    }
    let at = feet + fwd * 3.0;
    let t = ground.terrain(at.x, at.z).unwrap_or(feet.y);
    (Vec3::new(at.x, t, at.z), yaw + std::f32::consts::PI)
}

/// Character placement: game-space feet position and facing (radians, 0 = facing +Y / north).
pub fn char_model(feet_render: Vec3, yaw: f32) -> glam::Mat4 {
    let u = kiln_formats::UNIT_M;
    let g = Vec3::new(feet_render.x / u, -feet_render.z / u, feet_render.y / u);
    world::game_to_render() * glam::Mat4::from_translation(g) * glam::Mat4::from_rotation_z(yaw)
}

/// The player body: the core's movement, ticked at a fixed rate, drawn between ticks.
struct Body {
    prev: PState,
    cur: PState,
    // Smoothed height at each simulation sample; the physical grip and the rendered eye share it.
    eye_prev: f32,
    eye_height: f32,
    eye_velocity: f32,
    jumping: bool,
    acc: f32,
    tune: Tune,
    fly: bool,
    third: bool,
    limits: (f32, f32, f32, f32),
    streaming: bool,
    interior: bool,
}

impl Body {
    fn new(ground: &Collision, x: f32, z: f32) -> Body {
        let y = ground.floor(x, 10_000.0, z);
        Body::at(ground, x, y, z)
    }
    /// Nearest open ground to (x, z): a spot with one surface and nothing overhead.
    fn spawn(ground: &Collision, x: f32, z: f32) -> Body {
        for ring in 0..40 {
            let r = ring as f32 * 0.75;
            let steps = (ring * 6).max(1);
            for k in 0..steps {
                let a = k as f32 / steps as f32 * std::f32::consts::TAU;
                let (px, pz) = (x + a.cos() * r, z + a.sin() * r);
                let s = ground.surfaces_at(px, pz);
                if s.len() == 1 && s[0] > ground.water(px, pz) + 1.5 && ground.collide(px, s[0], pz, 2.0) == (px, pz) {
                    return Body::at(ground, px, s[0], pz);
                }
            }
        }
        // An ocean cell may have no open, dry spawn. Start at swimming depth there.
        let floor = ground.floor(x, 10_000.0, z);
        Body::at(ground, x, floor.max(ground.water(x, z) - kiln_core::player::SWIM_DEPTH), z)
    }
    fn at(ground: &Collision, x: f32, y: f32, z: f32) -> Body {
        let s = PState { x, y, z, on_ground: 1.0, stamina: 100.0, max_stamina: 100.0, ..Default::default() };
        let e = ground.half_extent;
        Body { prev: s, cur: s, eye_prev: y, eye_height: y, eye_velocity: 0.0, jumping: false, acc: 0.0, tune: DEFAULTS, fly: false, third: false, streaming: false, interior: false, limits: (e.0 + 8.0, e.1 - 8.0, e.2 + 8.0, e.3 - 8.0) }
    }
    fn tick(&mut self, ground: &Collision, mx: f32, mz: f32, yaw: f32, flags: u32) -> bool {
        self.prev = self.cur;
        step_player(&mut self.cur, mx, mz, yaw, flags, 1.0, ground, &self.tune, DT);
        if self.streaming || self.interior {
            let supported = if self.interior { ground.floor(self.cur.x, self.cur.y, self.cur.z).is_finite() }
                else { ground.terrain(self.cur.x, self.cur.z).is_some() };
            if !supported || !self.cur.y.is_finite() {
                self.cur = self.prev;
                self.eye_prev = self.eye_height;
                return false;
            }
        } else {
            let l = self.limits;
            self.cur.x = self.cur.x.clamp(l.0, l.1);
            self.cur.z = self.cur.z.clamp(l.2, l.3);
        }
        if !self.cur.y.is_finite() || (!self.streaming && self.cur.y < -500.0) {
            let y = ground.floor(self.cur.x, 10_000.0, self.cur.z);
            self.cur.y = if y.is_finite() { y } else { 0.0 };
            self.cur.vy = 0.0;
        }
        self.eye_prev = self.eye_height;
        // The low vertical speed at the apex is part of the jump. Switching to
        // stair smoothing there made the eye fall behind and snap down on descent.
        let took_off = self.prev.on_ground > 0.5 && flags & FLAG_JUMP != 0;
        self.jumping = self.cur.on_ground < 0.5 && (self.jumping || took_off);
        let smooth_step = self.cur.on_ground > 0.5 || (!self.jumping && self.cur.vy.abs() < 2.5);
        (self.eye_height, self.eye_velocity) = smooth_eye(self.eye_prev, self.eye_velocity, self.cur.y, smooth_step, DT);
        true
    }
    fn eye(&self, alpha: f32) -> Vec3 {
        let mut eye = self.feet(alpha);
        eye.y = self.eye_prev + (self.eye_height - self.eye_prev) * alpha + EYE;
        eye
    }
    fn feet(&self, alpha: f32) -> Vec3 {
        let (a, b) = (self.prev, self.cur);
        Vec3::new(a.x + (b.x - a.x) * alpha, a.y + (b.y - a.y) * alpha, a.z + (b.z - a.z) * alpha)
    }
    fn set(&mut self, p: Vec3) {
        self.cur.x = p.x;
        self.cur.y = p.y;
        self.cur.z = p.z;
        self.cur.vx = 0.0;
        self.cur.vy = 0.0;
        self.cur.vz = 0.0;
        self.eye_prev = p.y;
        self.eye_height = p.y;
        self.jumping = false;
        self.eye_velocity = 0.0;
        self.prev = self.cur;
    }
}

fn main() {
    let started = std::time::Instant::now();
    let mut a: Args = args();
    if let Some(source) = a.exterior {
        if let Err(e) = exterior_walk::run(source, a.data, a.shot) {
            eprintln!("FAIL {} exterior walk: {e}", source.edition());
            std::process::exit(1);
        }
        return;
    }
    let data = match a.world {
        Some(source) => province::data_dir(source, a.data.clone()),
        None => world::find_data_dir(a.data.clone()).expect("Couldn't find Skyrim's Data folder. Pass --data <path> or set SKYRIM_DATA."),
    };
    println!("kiln: reading {}", data.display());
    if a.interior_lights {
        interior_lights::run(&data, a.shot.as_deref(), a.size.unwrap_or((1600, 900)))
            .unwrap_or_else(|e| interiors::start_error("check placed interior lights", e));
        return;
    }
    if a.whiterun_view {
        let out = std::path::Path::new(a.shot.as_deref().unwrap_or("shots/whiterun-view.png"));
        if let Err(e) = whiterun::views(&data, out, a.size.unwrap_or((1600, 900))) {
            eprintln!("FAIL Whiterun views: {e}");
            std::process::exit(1);
        }
        return;
    }
    if a.road_trip_views {
        let out = std::path::Path::new(a.shot.as_deref().unwrap_or("shots/road-trip-views.png"));
        if let Err(e) = road_trip::views(&data, out, a.size.unwrap_or((1280, 720))) {
            eprintln!("FAIL road trip views: {e}");
            std::process::exit(1);
        }
        return;
    }
    if a.whiterun_check {
        let out = std::path::Path::new(a.shot.as_deref().unwrap_or("shots/whiterun-approach.png"));
        if let Err(e) = whiterun::run(&data, out) {
            eprintln!("FAIL Whiterun approach: {e}");
            std::process::exit(1);
        }
        return;
    }
    let region_check = match a.region {
        Some(RegionCommand::Routes(region)) => Some(region_routes::run(&data, region)),
        Some(RegionCommand::Audit(region)) => Some(regions::run(&data, region)),
        Some(RegionCommand::Views(region)) => {
            let out = a.shot.clone().unwrap_or_else(|| match region {
                Some((x, y)) => format!("shots/skyrim-region-{x}-{y}.png"),
                None => "shots/skyrim-regions.png".into(),
            });
            Some(region_views::run(&data, region, std::path::Path::new(&out)))
        }
        _ => None,
    };
    if let Some(result) = region_check {
        if let Err(e) = result {
            eprintln!("FAIL exterior region check: {e}");
            std::process::exit(1);
        }
        return;
    }
    if a.road_crossing {
        if let Err(error) = road_crossing::run(&data) {
            eprintln!("FAIL road crossing: {error}");
            std::process::exit(1);
        }
        return;
    }
    if a.sound {
        // The sound check: the fight's sounds load from the install and the device plays them.
        let arch = kiln_formats::bsa::Archives::open_data_dir(&data).expect("archives");
        let s = audio::Sounds::load(&arch);
        println!("{} the fight's sounds load from your install ({} of 14)", if s.count() == 14 { "PASS" } else { "FAIL" }, s.count());
        let Some(out) = audio::Audio::start() else {
            println!("FAIL no sound device opened");
            std::process::exit(1);
        };
        let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
        out.play(&s.swing[0], 0.8, 1.0, 0.3);
        pause(180);
        out.play(&s.flesh[0], 1.0, 1.0, 0.0);
        pause(600);
        out.play(&s.swing_heavy[0], 0.9, 1.0, -0.3);
        pause(200);
        out.play(&s.armor[0], 1.0, 1.0, 0.0);
        pause(800);
        let n = out.played.load(std::sync::atomic::Ordering::Relaxed);
        // 1.78 s of 20 ms buffers is 89; allow for startup.
        let pass = n >= 70 && s.count() == 14;
        println!("{} the sound device played {n} buffers in 1.8 s (a swing, a flesh hit, a heavy swing, a hit on leather)", if pass { "PASS" } else { "FAIL" });
        std::process::exit(if pass { 0 } else { 1 });
    }
    let region_play = matches!(a.region, Some(RegionCommand::Play(_)));
    if a.trip == Some(interior_trip::Phase::Parent) {
        interior_trip::launch(&data, a.shot.as_deref()).unwrap_or_else(|e| { eprintln!("FAIL interior trip: {e}"); std::process::exit(1) });
        return;
    }
    if a.trip == Some(interior_trip::Phase::CityParent) {
        whiterun_trip::launch(&data, a.shot.as_deref()).unwrap_or_else(|e| interiors::start_error("finish Whiterun trip", e));
        return;
    }
    let loaded = a.load.as_deref().map(save::Save::read).transpose().unwrap_or_else(|e| {
        eprintln!("Could not read Kiln save: {e}"); std::process::exit(1)
    });
    let play_shot = a.trip.is_some() || a.frames.is_some() && (a.whiterun_play || a.road_play || region_play || a.live_shot);
    let live = !(a.body || a.player || a.magic || a.cast || a.walk || (a.shot.is_some() && !a.road_bench && !play_shot));
    let files = (a.world.is_none() && (live || region_play || loaded.is_some())).then(|| Arc::new(world::WorldFiles::open(&data).expect("index Skyrim")));
    let visits = if a.world.is_none() && ((live && !a.road_bench) || loaded.is_some()) {
        let f = files.as_ref().unwrap();
        let save = loaded.clone().unwrap_or_else(|| save::Save::new(save::Place::world(f.world_id()), [0.; 3], 0.));
        match interiors::Visits::open(f, &data, save) {
            Ok(v) => Some(v),
            Err(e) if loaded.is_some() || a.trip.is_some() => interiors::start_error("open saved or required place", e),
            Err(e) => { eprintln!("kiln: Skyrim interactions unavailable: {e}"); None }
        }
    } else { None };
    let files = visits.as_ref().map(|v| v.files_for(v.save.place).clone()).or(files);
    let unopposed = visits.as_ref().is_some_and(|v| v.unopposed(v.save.place));
    let regional_start = if let Some(RegionCommand::Play(region)) = a.region {
        let (centre, feet, yaw) = region_routes::player_start(files.as_ref().unwrap(), region).unwrap_or_else(|e| {
            eprintln!("Could not start a crossing in region {region:?}: {e}");
            std::process::exit(1);
        });
        a.cell = centre;
        a.radius = 1;
        println!("kiln: region {region:?}, starting tile {centre:?}, feet {feet:.2}, heading {:.0} degrees", yaw.to_degrees());
        Some((feet, yaw))
    } else { None };
    let mut replay = if live && a.road_bench {
        let index = files.as_ref().unwrap();
        Some(if let Some(RegionCommand::Bench(region)) = a.region {
            let (centre, replay) = road_crossing::RoadReplay::for_region(index, region).unwrap_or_else(|e| {
                eprintln!("Could not record the crossing in region {region:?}: {e}");
                std::process::exit(1);
            });
            a.cell = centre;
            a.radius = 1;
            replay
        } else if a.whiterun_bench {
            road_crossing::RoadReplay::whiterun(index).expect("record Whiterun gate approach")
        } else if a.road_trip {
            road_crossing::RoadReplay::trip(index, stream::Tile { centre: a.cell, radius: a.radius }).expect("record the whole road")
        } else {
            road_crossing::RoadReplay::new(index).expect("record reference walk")
        })
    } else { None };
    let mut province_start = None;
    let w = if let Some(source) = a.world {
        let (w, start) = province::load(source, &data, a.cell, a.check_textures).unwrap_or_else(|e| {
            eprintln!("FAIL {} at {:?}: {e}", source.edition(), a.cell); std::process::exit(1);
        });
        province_start = Some(start);
        w
    } else if let Some(saved) = &loaded {
        let w = interiors::scene(files.as_ref().unwrap(), saved, a.radius, live).unwrap_or_else(|e| interiors::start_error("load saved place", e));
        a.cell = w.centre;
        w
    } else if live {
        files.as_ref().unwrap().load_start(a.cell.0, a.cell.1, a.radius).expect("load world")
    } else {
        world::load(&data, a.cell.0, a.cell.1, a.radius).expect("load world")
    };
    println!("kiln: {}", w.stats);
    let t = std::time::Instant::now();
    let ground = Collision::build(&w);
    println!("kiln: collision: {} triangles in {:?}", ground.triangle_count(), t.elapsed());
    if let Some(r) = replay.as_mut().filter(|_| a.static_bench) { r.static_baseline(); }
    let route_start = if matches!(a.trip, Some(interior_trip::Phase::Write | interior_trip::Phase::Resident)) {
        let wp = &road_trip::ROUTE[0];
        Some((Vec3::new(wp.at.x, wp.solid, wp.at.y), 0.0))
    } else if a.trip == Some(interior_trip::Phase::CityEnter) { Some(whiterun_trip::player_start(&ground)) }
    else if a.whiterun_play { Some(whiterun::player_start(&ground)) } else { regional_start };
    let mut body = if let Some(saved) = &loaded {
        interiors::restored_body(&ground, saved).unwrap_or_else(|e| interiors::start_error("restore saved pose", e))
    } else if a.road_play || a.road_bench {
        let at = replay.as_ref().map(|r| r.spawn()).unwrap_or_else(road_crossing::road_spawn);
        Body::at(&ground, at.x, at.y, at.z)
    } else if let Some((feet, _)) = route_start {
        Body::at(&ground, feet.x, feet.y, feet.z)
    } else {
        let (x, z) = a.spawn.or_else(|| province_start.as_ref().map(|s| (s.x, s.z))).unwrap_or((328., 665.));
        Body::spawn(&ground, x, z)
    };
    if live && !body.interior && (ground.terrain(body.cur.x, body.cur.z).is_none() || !body.cur.y.is_finite()) {
        eprintln!("Kiln could not find playable Tamriel LAND near X/Z {:.2}/{:.2} in starting block {:?}. Use --region-play RX RY for a verified starting point.", body.cur.x, body.cur.z, a.cell);
        std::process::exit(1);
    }

    if a.cast {
        let shots = a.shot.as_deref().map(|p| (std::path::Path::new(p), a.size.unwrap_or((1600, 900))));
        cast_check::run(&data, &w, &ground, body.feet(1.0), shots).expect("playable casting check");
        return;
    }
    if a.check_textures {
        if let Err(e) = province::walk(a.world.unwrap(), a.cell, &ground, &mut body, province_start.as_ref().unwrap().yaw) {
            eprintln!("FAIL {e}"); std::process::exit(1);
        }
        return;
    }
    if a.magic {
        magic_check::run(&data, &w, &ground, body.feet(1.0)).expect("Riverwood magic check");
        return;
    }
    if a.body || a.player { body_check::run(a, data, w, ground, body); }

    if a.walk {
        let ok = walk_test(&w, &ground, &body);
        if let Some(out) = &a.shot {
            let f = body.feet(1.0);
            let yaw = w.placed.iter().find(|p| p.model.contains("inn01")).map(|p| { let d = p.m.transform_point3((p.lo + p.hi) * 0.5) - f; (-d.x).atan2(-d.z) }).unwrap_or(0.0);
            shot(&w, &Camera { pos: f + Vec3::Y * EYE, yaw, pitch: -0.05, fov_y: 70f32.to_radians() }, out);
        }
        std::process::exit(if ok { 0 } else { 1 });
    }

    let start_yaw = if let Some(start) = &province_start { start.yaw }
        else if let Some(saved) = &loaded { saved.yaw }
        else if let Some(r) = &replay { r.heading() }
        else if let Some((_, yaw)) = route_start { yaw }
        else if a.road_play { road_crossing::road_yaw() }
        else { start_yaw(&w, body.feet(1.0)) };
    let mut cam = Camera { pos: body.feet(1.0) + Vec3::Y * EYE, yaw: start_yaw, pitch: province_start.as_ref().map_or(-0.05, |s| s.pitch), fov_y: 70f32.to_radians() };
    if let Some(c) = a.cam {
        cam.pos = Vec3::new(c[0], c[1], c[2]);
        cam.yaw = c[3].to_radians();
        cam.pitch = c[4].to_radians();
    } else if a.top {
        cam.pos += Vec3::Y * 220.0;
        cam.pitch = -89.9f32.to_radians();
    }
    if let Some(out) = a.shot.as_ref().filter(|_| !a.road_bench && !play_shot) {
        shot(&w, &cam, out);
        return;
    }

    let tune = tuning::TuneFile::open(std::path::Path::new("tune.txt"));
    let mut body = body;
    body.streaming = !body.interior;
    tune.value.apply_to(&mut body.tune);
    if a.road_bench { body.tune = DEFAULTS; }
    let stationary = a.road_play || a.road_bench || route_start.is_some();
    let bandit = files.as_ref().filter(|_| !unopposed).and_then(|f| Bandit::load(f.archives(), &ground, &body, &cam, &tune.value, stationary));
    if a.world.is_none() && !unopposed && bandit.is_none() {
        eprintln!("kiln: couldn't load the bandit; carrying on without him");
    }
    // Skyrim's navigation meshes for the cells around you, so he can walk round a fence to you.
    let mut bandit = bandit;
    if let Some(f) = bandit.as_mut().and_then(|b| b.fight.as_mut()) {
        match nav::Nav::load(&data, a.cell, a.radius.max(3)) {
            Ok(n) => {
                println!("kiln: navigation: {} meshes, {} triangles around the start in {:.1} s", n.kept, n.mesh.tris.len(), n.seconds);
                f.pursuit.nav = Some(Arc::new(n));
            }
            Err(e) => eprintln!("kiln: no navigation meshes, he walks straight at you: {e}"),
        }
    }
    let initial_pose = bandit.as_ref().map_or_else(guard_pose, |b| {
        let (g, q) = b.sword.pose(&b.rd, 1.0);
        sword::unplace(to_local(b.rd.origin, body.eye(1.0)), sword::view_basis(cam.yaw, cam.pitch), g, q)
    });
    let resident = visits.as_ref().map(|v|
        resident::ResidentPlay::open(&v.tamriel, v, a.start_hour, a.show_clock, &tune.value)
    ).transpose().unwrap_or_else(|e| interiors::start_error("load Riverwood resident", e));
    let event_loop = EventLoop::new().expect("event loop");
    let mut app = App {
        files, visits, resident, trip: a.trip, parked: None, avatar: None, stream: None, initial: stream::Tile { centre: a.cell, radius: a.radius },
        replay, static_bench: a.static_bench, failure: None, started,
        window_size: a.size, shot_path: a.shot, world: Some(w), ground, body, cam,
        state: None, keys: HashSet::new(), grabbed: false, last: std::time::Instant::now(),
        input_epoch: std::time::Instant::now(), slash_gesture: Default::default(),
        frames: 0, fps_frames: 0, fps_t: 0.0, max_frames: a.frames, jump_queued: false,
        bandit, tune, tune_poll: 0.0, hit_queued: None, reset_queued: false,
        audio: if a.frames.is_some() || a.road_bench { None } else { audio::Audio::start() },
        sounds: a.world.is_none().then(|| kiln_formats::bsa::Archives::open_data_dir(&data).ok()).flatten().map(|arch| audio::Sounds::load(&arch)),
        noise: 0, swing: kiln_core::swing::Swing::new(), cut_aim: Default::default(),
        last_pose: initial_pose, hitstop: 0.0, kick: (0.0, 0.0), kick_v: (0.0, 0.0), landed: false, hud: None, magic: None,
    };
    app.swing.tune = app.tune.value.swing;
    event_loop.run_app(&mut app).expect("run");
    if let Some(e) = app.failure.take() { eprintln!("FAIL {e}"); drop(app); std::process::exit(1); }
}

struct State {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    depth: wgpu::TextureView,
}

/// The bandit standing in the yard: his look, his ragdoll data, his live body.
struct Bandit {
    ch: body::Character,
    rag: kiln_formats::nif::Ragdoll,
    rd: ragdoll::Ragdoll,
    ids: Vec<usize>,
    home: Vec3,
    yaw: f32,
    /// Your sword lives in his physics world (the only body it can meet yet).
    sword: sword::Sword,
    carry: sword::Carry,
    sword_mesh: body::Prop,
    sword_ids: Vec<usize>,
    player: Option<player_body::PlayerBody>,
    /// He fights back: his mind, moves, sword and both fighters' health (`fight.rs`).
    fight: Option<fight::Fight>,
}

impl Bandit {
    fn load(arch: &kiln_formats::bsa::Archives, ground: &Collision, body: &Body, cam: &Camera, tune: &tuning::Tuning, stationary: bool) -> Option<Self> {
        let ch = body::Character::load(arch, SKELETON, &BANDIT).ok()?;
        let rag = kiln_formats::nif::ragdoll(&arch.read(SKELETON).ok()??).ok()?;
        let opponent_yaw = if stationary { cam.yaw + std::f32::consts::PI } else { cam.yaw };
        let (home, yaw) = bandit_spot(ground, body.feet(1.0), opponent_yaw);
        let mut rd = Bandit::stand_up(&ch, &rag, home, yaw, &tune.stance);
        let sword_mesh = body::Prop::load(arch, SWORD, &["Scb"]).ok()?;
        let mut player = player_body::PlayerBody::load(arch).map_err(|e| eprintln!("kiln: no player model: {e}")).ok();
        let feet = body.feet(1.0);
        let eye = to_local(rd.origin, body.eye(1.0));
        let basis = sword::view_basis(cam.yaw, cam.pitch);
        let ready = guard_pose();
        let hand = if let Some(p) = &mut player {
            p.tick(ground, feet, cam.yaw, true, DT);
            p.motion_target(feet, rd.origin, eye, basis, &kiln_core::swing::Swing::new(), ready, ready, 0.0)
        } else { sword::place(eye, basis, ready) };
        let sword = sword::Sword::attach(&mut rd, hand, &tune.sword);
        // In Riverwood he fights. On the road and route timings he stays a still bystander.
        let fights = !stationary;
        let fight = fights.then(|| fight::Fight::load(arch, ground, home, yaw, tune, 1)).and_then(|f| f.map_err(|e| eprintln!("kiln: the bandit can't fight: {e}")).ok()).map(|mut f| {
            f.install(&mut rd, ground, sword.body, tune);
            f
        });
        Some(Bandit { ch, rag, rd, ids: Vec::new(), home, yaw, sword, carry: sword::Carry::default(), sword_mesh, sword_ids: Vec::new(), player, fight })
    }

    fn upload(&mut self, gpu: &mut Gpu) {
        if let Some(f) = &mut self.fight {
            f.upload(gpu, &self.sword_mesh);
        } else {
            let pose = self.rd.bone_world(&self.ch, 1.0);
            self.ids = self.ch.parts.iter().enumerate().map(|(pi, part)| gpu.add_dynamic(&self.ch.skin(pi, &pose), &part.indices, &part.texture, part.alpha_test, part.two_sided)).collect();
        }
        self.sword_ids = self.sword_mesh.parts.iter().map(|(v, i, t, a, two)| gpu.add_dynamic(v, i, t, *a, *two)).collect();
        if let Some(p) = &mut self.player { p.upload(gpu); }
    }

    fn stand_up(ch: &body::Character, rag: &kiln_formats::nif::Ragdoll, home: Vec3, yaw: f32, st: &ragdoll::Stance) -> ragdoll::Ragdoll {
        let mut rd = ragdoll::Ragdoll::build(ch, rag, home, yaw);
        rd.fix_hinge_signs(kiln_core::m::Q::axis_angle(kiln_core::m::V3::Z, yaw).rotate(kiln_core::m::V3::Y));
        rd.recentre_twists();
        rd.stand(st);
        rd
    }
}

/// Render space to the bandit's local physics frame (game axes, metres, origin at his spawn).
fn to_local(origin: Vec3, p: Vec3) -> kiln_core::m::V3 {
    kiln_core::m::v3(p.x - origin.x, -(p.z - origin.z), p.y - origin.y)
}

struct App {
    files: Option<Arc<world::WorldFiles>>,
    visits: Option<interiors::Visits>,
    resident: Option<resident::ResidentPlay>,
    trip: Option<interior_trip::Phase>,
    parked: Option<(Bandit, Vec<bool>)>,
    avatar: Option<interiors::IndoorAvatar>,
    stream: Option<stream::Stream>,
    initial: stream::Tile,
    replay: Option<road_crossing::RoadReplay>,
    static_bench: bool,
    started: std::time::Instant,
    window_size: Option<(u32,u32)>,
    shot_path: Option<String>,
    failure: Option<String>,
    world: Option<world::WorldData>,
    ground: Collision,
    body: Body,
    cam: Camera,
    state: Option<State>,
    keys: HashSet<KeyCode>,
    grabbed: bool,
    last: std::time::Instant,
    input_epoch: std::time::Instant,
    slash_gesture: kiln_core::swing::SlashGesture,
    frames: u32,
    fps_frames: u32,
    fps_t: f32,
    max_frames: Option<u32>,
    jump_queued: bool,
    bandit: Option<Bandit>,
    tune: tuning::TuneFile,
    tune_poll: f32,
    hit_queued: Option<f32>,
    reset_queued: bool,
    audio: Option<audio::Audio>,
    sounds: Option<audio::Sounds>,
    /// Picks among sound variations and nudges pitch, so repeats don't sound canned.
    noise: u32,
    swing: kiln_core::swing::Swing,
    cut_aim: kiln_core::swing::CutAim,
    last_pose: kiln_core::swing::Pose,
    /// Hit-stop left (s), and the camera kick (yaw, pitch offsets and their rates).
    hitstop: f32,
    kick: (f32, f32),
    kick_v: (f32, f32),
    /// This swing has landed (hit-stop and kick happen once per swing).
    landed: bool,
    /// The fight's health bars, drawn over the finished frame.
    hud: Option<hud::Hud>,
    magic: Option<live_magic::LiveMagic>,
}

impl App {
    fn grab(&mut self, on: bool) {
        if !on {
            if let Some(m) = &mut self.magic { m.cast.queue(casting::Edge::Cancel); }
            self.swing.cancel_input(self.last_pose);
            self.slash_gesture = Default::default();
        }
        let Some(s) = &self.state else { return };
        if on {
            let _ = s.window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| s.window.set_cursor_grab(CursorGrabMode::Confined));
        } else {
            let _ = s.window.set_cursor_grab(CursorGrabMode::None);
        }
        s.window.set_cursor_visible(!on);
        self.grabbed = on;
    }

    /// One of the fight's sounds: 0 swing, 1 heavy swing, 2 flesh, 3 leather and steel.
    fn sound(&mut self, which: u8, gain: f32, pitch: (f32, f32), pan: f32) {
        if let (Some(out), Some(snd)) = (&self.audio, &self.sounds) {
            self.noise = self.noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let set = match which { 0 => &snd.swing, 1 => &snd.swing_heavy, 2 => &snd.flesh, _ => &snd.armor };
            if !set.is_empty() {
                out.play(&set[(self.noise >> 16) as usize % set.len()], gain, pitch.0 + ((self.noise >> 8) & 255) as f32 / pitch.1, pan);
            }
        }
    }

    /// Sound, hit-stop and camera kick for what happened in the fight this tick.
    fn feedback(&mut self, e: fight::Event) {
        use kiln_core::swing::Dir;
        match e {
            fight::Event::Swing { yours, dir, heavy, pan } => {
                let gain = if dir == Dir::Thrust { 0.45 } else if heavy { 0.9 } else { 0.7 };
                self.sound(heavy as u8, if yours { gain } else { gain * 0.85 }, (0.95, 2550.0), pan);
            }
            fight::Event::Landed { strength: s, leather, pan, kick, .. } => {
                self.hitstop = (0.035 + 0.05 * s) * self.tune.value.hitstop;
                let k = self.tune.value.kick;
                self.kick_v = (self.kick_v.0 + kick.0 * k, self.kick_v.1 + kick.1 * k);
                // What the blade met: bracers and boots are leather, the rest is flesh.
                self.sound(if leather { 3 } else { 2 }, (0.35 + 0.65 * s / 1.5).min(1.0), (0.94, 2100.0), pan);
            }
            fight::Event::NoCastingHands => {
                if let Some(hud) = &mut self.hud { hud.notice("Cannot cast: player hand model unavailable"); }
            }
            fight::Event::LowMagicka { cost, available } => {
                if let Some(hud) = &mut self.hud { hud.notice(&format!("Spell needs {cost:.1} magicka   ·   {available:.1} available")); }
            }
            fight::Event::Clash { strength: s, pan } => {
                self.hitstop = (0.02 + 0.03 * s) * self.tune.value.hitstop;
                self.sound(3, (0.45 + 0.55 * s / 1.5).min(1.0), (1.05, 1800.0), pan);
            }
            _ => {}
        }
    }

    fn update(&mut self, dt: f32) {
        if self.magic.as_ref().is_some_and(|m| m.book.open) { return; }
        self.tune_poll -= dt;
        if self.tune_poll <= 0.0 {
            self.tune_poll = 0.5;
            if self.replay.is_none() && self.tune.poll() {
                self.tune.value.apply_to(&mut self.body.tune);
                self.swing.tune = self.tune.value.swing;
                if let Some(b) = &mut self.bandit {
                    b.rd.retune(&self.tune.value.stance);
                }
            }
        }
        let st = self.tune.value.stance;
        if self.reset_queued {
            self.reset_queued = false;
            if let Some(b) = &mut self.bandit {
                if let Some(m) = &mut self.magic { m.cast.reset(); }
                // Reset the opponent (and the fight) in the same local world. Preserve the
                // player's real hilt even when the camera has turned away from a committed cut.
                fight::restart(b, &self.ground, &self.tune.value);
            }
        }
        if let (Some(imp), Some(b)) = (self.hit_queued.take(), &mut self.bandit) {
            let o = b.rd.origin;
            let (from, d) = (to_local(o, self.cam.pos), self.cam.dir());
            let dir = kiln_core::m::v3(d.x, -d.z, d.y);
            if let Some((body, at, _)) = b.rd.raycast(from, dir, 3.5) {
                b.rd.hit(body, at, dir * imp, &st);
            }
        }
        let k = |c| self.keys.contains(&c);
        let axis = |pos: KeyCode, neg: KeyCode| (k(pos) as i32 - k(neg) as i32) as f32;
        let (mx, mz) = (axis(KeyCode::KeyD, KeyCode::KeyA), axis(KeyCode::KeyW, KeyCode::KeyS));
        let (shift_held, space_held) = (k(KeyCode::ShiftLeft), k(KeyCode::Space));
        if self.body.fly {
            let f = self.cam.dir();
            let right = f.cross(Vec3::Y).normalize_or_zero();
            let up = axis(KeyCode::Space, KeyCode::ControlLeft);
            let speed = if k(KeyCode::ShiftLeft) { 40.0 } else { 8.0 };
            let p = self.body.cur;
            let np = Vec3::new(p.x, p.y, p.z) + (f * mz + right * mx + Vec3::Y * up).normalize_or_zero() * speed * dt;
            self.body.set(np);
            self.body.acc += dt;
            while self.body.acc >= DT {
                self.body.acc -= DT;
                self.resident_tick();
            }
        } else {
            // A hit can start or finish its pause in the middle of a render frame.
            // Spend only the paused portion, even when several physics ticks fit in one frame.
            let mut remaining = dt;
            loop {
                let pause = self.hitstop.min(remaining);
                self.hitstop -= pause;
                remaining -= pause;
                let until_tick = DT - self.body.acc;
                if remaining < until_tick {
                    self.body.acc += remaining;
                    break;
                }
                remaining -= until_tick;
                self.body.acc = 0.0;
                let replay_input = self.replay.as_ref().and_then(|r| r.next_input());
                if self.replay.is_some() && replay_input.is_none() { break; }
                let (mx, mz) = if let Some((yaw, _)) = replay_input {
                    self.cam.yaw = yaw;
                    (0.0, 1.0)
                } else { (mx, mz) };
                // A fallen player stays down until the fight restarts.
                let fallen = self.bandit.as_ref().and_then(fight::you_fell).is_some();
                let (mx, mz) = if fallen { (0.0, 0.0) } else { (mx, mz) };
                let mut flags = 0;
                // Let the feet settle toward walking speed as the player sets up and delivers a cut.
                use kiln_core::swing::Phase;
                let attacking = matches!(self.swing.phase, Phase::Prepare | Phase::Windup { .. } | Phase::Strike { .. } | Phase::Rebound);
                if shift_held && !attacking && !fallen { flags |= FLAG_SPRINT; }
                if (self.jump_queued || space_held) && !fallen { flags |= FLAG_JUMP; }
                self.jump_queued = false;
                if let Some((_, recorded)) = replay_input { flags = recorded; }
                let advanced = self.body.tick(&self.ground, mx, mz, self.cam.yaw, flags);
                if !advanced {
                    if let Some(r) = &mut self.replay { r.blocked(); }
                    continue;
                }
                self.resident_tick();
                let mut you = fight::You {
                    body: &mut self.body, swing: &mut self.swing, cut_aim: &mut self.cut_aim, last_pose: &mut self.last_pose,
                    landed: &mut self.landed, cam_yaw: self.cam.yaw, cam_pitch: self.cam.pitch, sprint_held: flags & FLAG_SPRINT != 0,
                };
                let events = if let Some(m) = &mut self.magic {
                    m.tick(self.bandit.as_mut(), self.avatar.as_mut(), &mut you, &self.ground, &self.tune.value, &self.cam)
                } else if let Some(b) = &mut self.bandit {
                    fight::tick(b, &mut you, &self.ground, &self.tune.value, DT)
                } else if let Some(avatar) = self.avatar.as_mut() {
                    avatar.tick(&mut you, &self.ground, &self.tune.value, DT)
                } else { Vec::new() };
                for e in events { self.feedback(e); }
                if let Some(r) = &mut self.replay {
                    if let Err(e) = r.validate(&self.ground, &self.body.cur) { self.failure = Some(e); return; }
                }
            }
        }
        let alpha = if self.body.fly { 1.0 } else { self.body.acc / DT };
        let mut eye = self.body.eye(alpha);
        // Fallen in the fight: the view rides your falling head until the restart.
        if let Some(head) = self.bandit.as_ref().and_then(|b| fight::fallen_eye(b, alpha)) {
            eye = head;
        }
        // Camera kick: a stiff, critically damped spring back to centre, stepped in 4 ms slices so
        // it stays stable at any frame rate.
        let w = 22.0f32;
        let n = (dt / 0.004).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as usize {
            for (x, v) in [(&mut self.kick.0, &mut self.kick_v.0), (&mut self.kick.1, &mut self.kick_v.1)] {
                *v += (-w * w * *x - 2.0 * w * *v) * h;
                *x += *v * h;
            }
        }
        self.kick.1 = self.kick.1.clamp(-1.5 - self.cam.pitch, 1.5 - self.cam.pitch);
        let shoulder = self.magic.as_ref().map_or(0., |m| m.previous_shoulder + (m.shoulder - m.previous_shoulder) * alpha);
        self.cam.pos = if self.body.third { live_magic::chase_eye(&self.ground, eye, &self.cam, shoulder) } else { player_body::first_eye(eye, self.cam.yaw, self.cam.pitch) };
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.state.is_some() { return; }
        let attrs = Window::default_attributes().with_title("Kiln").with_visible(self.trip.is_none());
        let attrs = if let Some((w,h)) = self.window_size {
            attrs.with_inner_size(winit::dpi::PhysicalSize::new(w,h))
        } else { attrs.with_inner_size(winit::dpi::LogicalSize::new(1600,900)) };
        let window = Arc::new(el.create_window(attrs).expect("window"));
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = instance.create_surface(window.clone()).expect("surface");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: Some(&surface), force_fallback_adapter: false })).expect("no GPU adapter");
        let size = window.inner_size();
        let mut config = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).expect("surface config");
        let caps = surface.get_capabilities(&adapter);
        config.format = caps.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(config.format);
        config.present_mode = wgpu::PresentMode::AutoVsync;
        let mut gpu = Gpu::new(&adapter, config.format);
        self.hud = Some(hud::Hud::new(&gpu.device, config.format));
        surface.configure(&gpu.device, &config);
        let files = self.files.clone();
        if let Some(files) = files.as_ref().filter(|_| self.replay.is_none()) {
            match live_magic::LiveMagic::load(&mut gpu, files.plugin(), files.archives(), self.body.feet(1.0)) {
                Ok(magic) => self.magic = Some(magic),
                Err(e) => { self.failure = Some(format!("load spell ingredients: {e}")); el.exit(); return; }
            }
        }
        let mut uploader = gpu.stream_uploader();
        if self.body.interior {
            gpu.upload(self.world.as_ref().expect("initial interior"));
            self.avatar = self.indoor_avatar(&mut gpu);
        } else if files.is_none() {
            gpu.upload(&self.world.take().expect("initial province"));
            self.avatar = province::avatar(&mut gpu, &self.ground, &self.body, &self.cam, &self.tune.value);
        } else {
            let w = self.world.take().expect("initial exterior");
            gpu.set_chunk(self.initial.centre, uploader.prepare(&w));
            if self.visits.as_ref().is_some_and(|v| v.unopposed(v.save.place)) {
                self.avatar = self.indoor_avatar(&mut gpu);
            }
        }
        if self.static_bench {
            let files = files.expect("Skyrim replay needs exterior files");
            let replay = self.replay.as_ref().expect("preloaded replay");
            let mut loaded = vec![self.initial.centre];
            for tile in self.initial.along(replay.path(), stream::spawn_velocity(self.cam.yaw)) {
                let (x, y) = tile.centre;
                if let Some((scene, collision)) = files.load_chunk(x, y, tile.radius).expect("load reference") {
                    gpu.set_chunk(tile.centre, uploader.prepare(&scene));
                    self.ground.add_chunk(tile.centre, collision);
                    loaded.push(tile.centre);
                }
            }
            assert!(loaded.contains(&replay.incoming_tile()), "preloaded route is missing its destination tile");
            println!("kiln: preloaded route tiles {loaded:?}");
        } else if let Some(files) = files.filter(|_| !self.body.interior) {
            let mut stream = stream::Stream::new(files, uploader, self.initial);
            // Let the first neighbouring tile prepare while characters and the first frame upload.
            let p = self.body.cur;
            if let Err(e) = stream.prefetch(glam::Vec2::new(p.x, p.z), stream::spawn_velocity(self.cam.yaw)) {
                self.failure = Some(e);
                el.exit();
                return;
            }
            self.stream = Some(stream);
        }
        if let Some(r) = &self.replay {
            if let Err(e) = r.check_start(&self.ground, &self.body.cur) { self.failure = Some(e); el.exit(); return; }
            println!("kiln: road timing on {}, {}x{}, {:?}, full scene preloaded: {}",
                adapter.get_info().name, config.width, config.height, config.present_mode, self.static_bench);
        }
        if let Some(b) = &mut self.bandit { b.upload(&mut gpu); }
        if let Some(r) = &mut self.resident { r.upload(&mut gpu); }
        let depth = gpu.depth_view(config.width, config.height);
        self.state = Some(State { window, surface, config, gpu, depth });
        if let Some(phase) = self.trip {
            self.failure = self.trip_run(phase).err().map(|e| e.to_string());
            el.exit();
        }
        self.last = std::time::Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => {
                if self.replay.is_some() { self.failure = Some("road benchmark closed before completion".into()); }
                el.exit();
            }
            WindowEvent::Focused(false) => { self.keys.clear(); self.grab(false); }
            WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. } if self.replay.is_some() => {}
            WindowEvent::MouseInput { state, button, .. } => {
                if !self.grabbed && state == ElementState::Pressed { self.grab(true); }
                if self.grabbed && !self.body.fly {
                    self.hand_button(button, state);
                }
            }
            WindowEvent::Resized(sz) => {
                if let Some(s) = &mut self.state {
                    s.config.width = sz.width.max(1);
                    s.config.height = sz.height.max(1);
                    s.surface.configure(&s.gpu.device, &s.config);
                    s.depth = s.gpu.depth_view(s.config.width, s.config.height);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(c) = event.physical_key {
                    match event.state {
                        ElementState::Pressed if !event.repeat => {
                            if self.spell_key(c) { return; }
                            match c {
                                KeyCode::Escape => self.grab(false),
                                KeyCode::KeyF => {
                                    if let Some(m) = &mut self.magic { m.cast.queue(casting::Edge::Cancel); }
                                    self.slash_gesture = Default::default();
                                    self.body.fly = !self.body.fly;
                                    if !self.body.fly {
                                        if let Some(m) = &mut self.magic { m.cast.blade_in_right_guard(); }
                                        // Debug flight can cross solid scenery while weapon physics is paused.
                                        self.swing = kiln_core::swing::Swing::new();
                                        self.swing.tune = self.tune.value.swing;
                                        self.cut_aim = Default::default();
                                        self.last_pose = kiln_core::swing::guard();
                                        if let Some(a) = self.avatar.as_mut().filter(|_| self.bandit.is_none()) {
                                            a.enter(&self.ground, &self.body, &self.cam);
                                        }
                                        if let Some(b) = &mut self.bandit {
                                            b.carry = Default::default();
                                            let eye = to_local(b.rd.origin, self.body.eye(1.0));
                                            let basis = sword::view_basis(self.cam.yaw, self.cam.pitch);
                                            b.sword.teleport(&mut b.rd, sword::place(eye, basis, self.last_pose));
                                        }
                                    }
                                }
                                KeyCode::KeyV => self.body.third = !self.body.third,
                                KeyCode::Space => self.jump_queued = true,
                                KeyCode::KeyE | KeyCode::KeyI | KeyCode::F5 | KeyCode::F9 => self.visit_key(c),
                                KeyCode::KeyR => self.reset_queued = true,
                                _ => {}
                            }
                            self.keys.insert(c);
                        }
                        ElementState::Pressed => {}
                        ElementState::Released => { self.keys.remove(&c); }
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let now = std::time::Instant::now();
                let timing = self.replay.is_some();
                let stamp = || timing.then(std::time::Instant::now);
                let dt = (now - self.last).as_secs_f32().min(0.1);
                self.last = now;
                if self.frames > 0 {
                    if let (Some(stream), Some(s)) = (&mut self.stream, &mut self.state) {
                        let p = self.body.cur;
                        let pos = glam::Vec2::new(p.x,p.z);
                        match stream.update(&mut s.gpu, &mut self.ground, pos, glam::Vec2::new(p.vx,p.vz)) {
                            Ok(Some(event)) => if let Some(r) = &mut self.replay {
                                r.integration(event.tile.centre, event.prepare, event.publish, event.upload);
                            },
                            Ok(None) => {}
                            Err(e) => { self.failure = Some(e); el.exit(); return; }
                        }
                    }
                }
                self.update(dt);
                if let Some(hud) = &mut self.hud { hud.advance(dt); }
                if self.failure.is_some() { el.exit(); return; }
                let Some(s) = &self.state else { return };
                let acquire = stamp();
                let frame = match s.surface.get_current_texture() {
                    Ok(f) => f,
                    Err(_) => { s.surface.configure(&s.gpu.device, &s.config); return; }
                };
                let acquired = stamp();
                let view = frame.texture.create_view(&Default::default());
                if let Some(b) = &self.bandit {
                    let alpha = if self.body.fly { 1.0 } else { self.body.acc / DT };
                    if let Some(f) = &b.fight { f.draw(&b.rd, &s.gpu, &b.sword_mesh, alpha); }
                    let pose = b.rd.bone_world(&b.ch, alpha);
                    let model = b.rd.model();
                    for (pi, id) in b.ids.iter().enumerate() {
                        s.gpu.update_dynamic(*id, &b.ch.skin(pi, &pose), model);
                    }
                    let drawn = fight::you_drawn(b, &self.body, &self.cut_aim, self.cam.yaw, self.cam.pitch, alpha, !self.body.fly);
                    let (g, q) = drawn.as_ref().map_or_else(|| b.sword.pose(&b.rd, alpha), |d| d.sword);
                    let sm = sword::mesh_model(model, g, q);
                    if let Some(m) = &self.magic { live_magic::present(&s.gpu, &m.cast, b, drawn.as_ref(), alpha); }
                    for (k, id) in b.sword_ids.iter().enumerate() {
                        s.gpu.set_dynamic_visible(*id, self.magic.as_ref().is_none_or(|m| m.cast.has_sword()));
                        s.gpu.update_dynamic(*id, &b.sword_mesh.parts[k].0, sm);
                    }
                    if let (Some(player), Some(fight::YouDrawn { pose, feet, yaw, .. })) = (&b.player, drawn) {
                        if !self.body.third && !self.body.fly && fight::you_fell(b).is_none() {
                            self.cam.pos = player.clear_collar(self.cam.pos, self.cam.yaw, &pose, feet, yaw);
                        }
                        player.draw(&s.gpu, &pose, feet, yaw, !self.body.third, self.body.fly);
                    }
                }
                if let Some(avatar) = self.avatar.as_mut().filter(|_| self.bandit.is_none()) {
                    let alpha = if self.body.fly { 1.0 } else { self.body.acc / DT };
                    avatar.draw_with_cast(&s.gpu, &self.ground, &self.body, &mut self.cam, &self.cut_aim, alpha, self.magic.as_ref().map(|m| &m.cast));
                }
                if let Some(r) = &self.resident {
                    r.draw(&s.gpu, self.body.acc / DT);
                    if let Some((time, hud)) = r.clock().zip(self.hud.as_mut()) { hud.clock(time); }
                }
                // Grass bends around your feet, his feet and his body (render space, metres).
                {
                    let mut push = Vec::with_capacity(4);
                    if !self.body.fly {
                        push.push(self.body.feet(if self.body.fly { 1.0 } else { self.body.acc / DT }).extend(0.4));
                    }
                    if let Some(b) = &self.bandit {
                        let o = b.rd.origin;
                        let at = |l: kiln_core::m::V3| o + Vec3::new(l.x, l.z, -l.y);
                        for (i, n) in b.rd.names.iter().enumerate() {
                            if n.contains("Foot") && b.rd.body_bone[i].is_some() {
                                push.push(at(b.rd.phys.bodies[i].x).extend(0.35));
                            }
                        }
                        // His body only reaches the grass when he's low (knocked down, later).
                        let com = b.rd.phys.bodies[b.rd.com_body].x;
                        if com.z < 0.6 {
                            push.push(at(com).extend(0.8));
                        }
                    }
                    push.truncate(4);
                    s.gpu.set_pushers(&push);
                }
                let cam = Camera { pos: self.cam.pos, yaw: self.cam.yaw + self.kick.0, pitch: self.cam.pitch + self.kick.1, fov_y: self.cam.fov_y };
                s.gpu.render(&view, &s.depth, &cam, s.config.width as f32 / s.config.height as f32);
                if let (Some(hud), Some(f)) = (&mut self.hud, self.bandit.as_ref().and_then(|b| b.fight.as_ref())) {
                    let (you, him) = (self.body.feet(1.0), f.foe.walker.feet(1.0));
                    let engaged = (you - him).with_y(0.0).length() < 6.0 || f.over.is_some();
                    hud.bars.update(f.you.fraction(), f.foe.health.fraction(), engaged, dt);
                }
                if let Some(hud) = &mut self.hud {
                    hud.panel = self.magic.as_ref().map(|m| m.book.rects(s.config.width as f32, s.config.height as f32)).unwrap_or_default();
                    hud.draw(&s.gpu.device, &s.gpu.queue, &view, s.config.width, s.config.height);
                }
                let rendered = stamp();
                frame.present();
                let end = stamp();
                if self.frames == 0 && self.replay.is_some() {
                    println!("kiln: first present in {:.3} s", self.started.elapsed().as_secs_f64());
                    s.gpu.begin_travel_profile();
                }
                if let Some(r) = &mut self.replay {
                    let times = road_crossing::PresentTimes {
                        redraw: now, acquire: acquire.unwrap(), acquired: acquired.unwrap(),
                        rendered: rendered.unwrap(), end: end.unwrap(),
                        tiles: self.stream.as_ref().map_or(0, |st| st.resident().len()),
                    };
                    if r.presented(times, s.gpu.resident_bytes()) {
                        self.failure = r.report().err();
                        s.gpu.finish_travel_profile();
                        println!("kiln: resident scene resources {:.1} MiB", s.gpu.resident_bytes() as f64 / 1048576.0);
                        if let Some(path) = &self.shot_path {
                            if let Err(e) = s.gpu.screenshot(&r.capture_view(), s.config.width, s.config.height, std::path::Path::new(path)) {
                                self.failure = Some(e.to_string());
                            }
                        }
                        el.exit();
                    }
                }
                self.frames += 1;
                self.fps_frames += 1;
                self.fps_t += dt;
                if self.fps_t > 0.5 {
                    let p = self.body.cur;
                    let mode = if self.body.fly { "fly" } else if self.body.third { "walk, 3rd person" } else { "walk" };
                    let hands = if self.magic.is_some() { "RMB: guard / left spell  1: sword  2: left spell  3: dual spells  M: spellmaker" } else { "RMB: hold to block" };
                    let interactions = if self.files.is_some() { "  E: activate/shove  I: inventory  Shift+E: hit  F5/F9: save/load  R: reset bandit" } else { "" };
                    s.window.set_title(&format!("Kiln | {:.0} fps | {mode} | {:.1} {:.1} {:.1} | stamina {:.0} | LMB: flick left/right/down to slash, jump + tap to slash down, strafe to cut, advance to thrust, hold for overhead  MMB: jab  {hands}  WASD  Shift: sprint  Space: jump  V: camera  F: fly{interactions}  Esc: free mouse", self.fps_frames as f32 / self.fps_t, p.x, p.y, p.z, p.stamina));
                    self.fps_frames = 0;
                    self.fps_t = 0.0;
                }
                if self.max_frames.is_some_and(|n| self.frames >= n) {
                    if self.replay.is_some() {
                        self.failure = Some("frame limit truncated the road benchmark".into());
                    } else if let Some(path) = &self.shot_path {
                        let (w, h) = (s.config.width, s.config.height);
                        let bars = self.hud.as_ref().map(|hud| hud.rects(w as f32, h as f32)).unwrap_or_default();
                        let written = if bars.is_empty() { s.gpu.screenshot(&cam, w, h, std::path::Path::new(path)) } else {
                            // The health bars are an overlay on the window; stamp them into the capture too.
                            let mut rgba = s.gpu.capture(&cam, w, h);
                            hud::stamp(&mut rgba, w, h, &bars);
                            gpu::write_png(std::path::Path::new(path), w, h, &rgba)
                        };
                        match written {
                            Ok(()) => println!("kiln: playable view written to {path}"),
                            Err(e) => self.failure = Some(e.to_string()),
                        }
                    }
                    if let Some(f) = self.bandit.as_ref().and_then(|b| b.fight.as_ref()) {
                        let (you, him) = (self.body.feet(1.0), f.foe.walker.feet(1.0));
                        println!("kiln: the bandit is {:.2} m away ({:?}), health you {:.0}, him {:.0}", (you - him).with_y(0.0).length(), f.foe.brain.plan, f.you.hp, f.foe.health.hp);
                    }
                    println!("kiln: window ran {} frames, exiting", self.frames);
                    el.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: winit::event::DeviceId, ev: DeviceEvent) {
        if self.replay.is_some() { return; }
        if let DeviceEvent::MouseMotion { delta } = ev {
            if self.grabbed && !self.magic.as_ref().is_some_and(|m| m.book.open) {
                if !self.body.fly {
                    let ms = self.input_epoch.elapsed().as_millis() as u64;
                    if let Some(side) = self.slash_gesture.motion(ms, delta.0 as f32, delta.1 as f32) {
                        if let Some(m) = &mut self.magic { m.cast.queue(casting::Edge::Flick(side)); }
                        else { self.swing.primary_flick(side, self.last_pose); }
                    }
                }
                self.cam.yaw -= delta.0 as f32 * 0.0022;
                self.cam.pitch = (self.cam.pitch - delta.1 as f32 * 0.0022).clamp(-1.5, 1.5);
            }
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(s) = &self.state { s.window.request_redraw(); }
    }
}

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

mod arms;
mod player_body;
mod combat_motion;
mod audio;
mod block_check;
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

#[derive(Clone, Copy)]
enum RegionCommand {
    Audit(Option<Region>),
    Views(Option<Region>),
    Routes(Option<Region>),
    Play(Region),
    Bench(Region),
}

struct Args {
    data: Option<String>,
    load: Option<std::path::PathBuf>,
    start_hour: u8,
    show_clock: bool,
    trip: Option<interior_trip::Phase>,
    interior_lights: bool,
    cell: (i32, i32),
    radius: i32,
    spawn: Option<(f32, f32)>,
    shot: Option<String>,
    top: bool,
    cam: Option<[f32; 5]>,
    walk: bool,
    exterior: Option<kiln_formats::exterior::Source>,
    world: Option<kiln_formats::exterior::Source>,
    check_textures: bool,
    road_crossing: bool,
    road_play: bool,
    whiterun_play: bool,
    whiterun_check: bool,
    whiterun_view: bool,
    whiterun_bench: bool,
    road_bench: bool,
    road_trip: bool,
    road_trip_views: bool,
    static_bench: bool,
    region: Option<RegionCommand>,
    size: Option<(u32, u32)>,
    body: bool,
    magic: bool,
    cast: bool,
    player: bool,
    sound: bool,
    fight: bool,
    live_shot: bool,
    gait: bool,
    frames: Option<u32>,
}

fn args() -> Args {
    let v: Vec<String> = std::env::args().skip(1).collect();
    let mut a = Args {
        cell: (5, -11), radius: 3, spawn: None,
        start_hour: 12, show_clock: false, load: None, trip: None, interior_lights: false, data: None, shot: None, top: false, cam: None, walk: false, exterior: None,
        world: None, check_textures: false,
        road_crossing: false, road_play: false, road_bench: false, road_trip: false, road_trip_views: false, static_bench: false,
        whiterun_play: false, whiterun_check: false, whiterun_view: false, whiterun_bench: false,
        region: None, size: None,
        body: false, magic: false, cast: false, player: false, sound: false, fight: false, live_shot: false, gait: false, frames: None,
    };
    let num = |i: usize| -> f32 { v.get(i).and_then(|s| s.parse().ok()).unwrap_or(0.0) };
    let mut i = 0;
    while i < v.len() {
        match v[i].as_str() {
            "--load" => { a.load = Some(v.get(i + 1).filter(|s| !s.starts_with("--")).unwrap_or_else(|| { eprintln!("--load requires a save file"); std::process::exit(2) }).into()); i += 1; }
            "--npc-day" => a.trip = Some(interior_trip::Phase::Resident),
            "--clock" => a.show_clock = true,
            "--start-hour" => {
                a.start_hour = v.get(i+1).and_then(|s| s.parse().ok()).filter(|&h| h < 24)
                    .unwrap_or_else(|| { eprintln!("--start-hour requires an integer from 0 to 23"); std::process::exit(2) });
                i += 1;
            }
            "--whiterun-trip" => a.trip = Some(interior_trip::Phase::CityParent),
            "--whiterun-trip-enter" => a.trip = Some(interior_trip::Phase::CityEnter),
            "--whiterun-trip-return" => a.trip = Some(interior_trip::Phase::CityReturn),
            "--interior-lights" => a.interior_lights = true,
            "--interior-trip" => a.trip = Some(interior_trip::Phase::Parent),
            "--interior-trip-write" => a.trip = Some(interior_trip::Phase::Write),
            "--interior-trip-read" => a.trip = Some(interior_trip::Phase::Read),
            "--interior-trip-resume" => a.trip = Some(interior_trip::Phase::Resume),
            "--data" => { a.data = v.get(i + 1).cloned(); i += 1; }
            "--cell" => { a.cell = (num(i + 1) as i32, num(i + 2) as i32); i += 2; }
            "--radius" => { a.radius = num(i + 1) as i32; i += 1; }
            "--spawn" => { a.spawn = Some((num(i + 1), num(i + 2))); i += 2; }
            "--shot" => { a.shot = v.get(i + 1).cloned(); i += 1; }
            "--top" => a.top = true,
            "--cam" => { a.cam = Some([num(i + 1), num(i + 2), num(i + 3), num(i + 4), num(i + 5)]); i += 5; }
            "--world" => {
                use kiln_formats::exterior::Source;
                a.world = match v.get(i + 1).map(String::as_str) {
                    Some("morrowind") => Some(Source::Morrowind),
                    Some("oblivion") => Some(Source::Oblivion),
                    Some("skyrim") => None,
                    _ => { eprintln!("--world requires skyrim, morrowind or oblivion"); std::process::exit(2); }
                };
                i += 1;
            }
            "--check-textures" => a.check_textures = true,
            "--walk" => a.walk = true,
            "--seyda-neen-walk" => a.exterior = Some(kiln_formats::exterior::Source::Morrowind),
            "--imperial-sewer-walk" => a.exterior = Some(kiln_formats::exterior::Source::Oblivion),
            "--road-crossing" => a.road_crossing = true,
            "--road-play" => a.road_play = true,
            "--whiterun-play" => a.whiterun_play = true,
            "--whiterun-check" => a.whiterun_check = true,
            "--whiterun-view" => a.whiterun_view = true,
            "--whiterun-bench" => { a.whiterun_bench = true; a.road_bench = true; }
            "--road-bench" => a.road_bench = true,
            "--road-trip-bench" => { a.road_bench = true; a.road_trip = true; }
            "--road-trip-views" => a.road_trip_views = true,
            "--road-bench-static" => { a.road_bench = true; a.static_bench = true; }
            "--skyrim-audit" => a.region = Some(RegionCommand::Audit(None)),
            "--skyrim-views" => a.region = Some(RegionCommand::Views(None)),
            "--skyrim-routes" => a.region = Some(RegionCommand::Routes(None)),
            "--region-check" | "--region-view" | "--region-route" | "--region-play" |
            "--region-bench" | "--region-bench-static" => {
                let coord = |j| v.get(j).and_then(|s: &String| s.parse::<i32>().ok());
                let (Some(x), Some(y)) = (coord(i + 1), coord(i + 2)) else {
                    eprintln!("{} requires two signed integer region coordinates", v[i]);
                    std::process::exit(2);
                };
                a.region = Some(match v[i].as_str() {
                    "--region-view" => RegionCommand::Views(Some((x, y))),
                    "--region-route" => RegionCommand::Routes(Some((x, y))),
                    "--region-play" => RegionCommand::Play((x, y)),
                    "--region-bench" | "--region-bench-static" => {
                        a.road_bench = true;
                        a.static_bench = v[i] == "--region-bench-static";
                        RegionCommand::Bench((x, y))
                    }
                    _ => RegionCommand::Audit(Some((x, y))),
                });
                i += 2;
            }
            "--size" => {
                let dim = |j| v.get(j).and_then(|s: &String| s.parse::<u32>().ok()).filter(|&n| n > 0 && n <= 8192).expect("--size requires width and height in 1..8192");
                a.size = Some((dim(i+1), dim(i+2))); i += 2;
            }
            "--body" => a.body = true,
            "--magic" => a.magic = true,
            "--cast" => a.cast = true,
            "--player" => a.player = true,
            "--sound" => a.sound = true,
            "--fight" => { a.fight = true; a.body = true; }
            "--gait" => { a.gait = true; a.body = true; }
            "--live-shot" => a.live_shot = true,
            "--frames" => { a.frames = Some(num(i + 1) as u32); i += 1; }
            other => eprintln!("kiln: unknown argument {other}"),
        }
        i += 1;
    }
    if let Some(source) = a.world {
        if a.load.is_some() || a.trip.is_some() || a.region.is_some() || a.road_bench || a.road_play ||
            a.road_crossing || a.whiterun_play || a.whiterun_view || a.whiterun_check || a.road_trip_views ||
            a.walk || a.body || a.player || a.magic || a.cast || a.sound || a.exterior.is_some() {
            eprintln!("Choose either a playable province or a separate scripted trip or Skyrim save.");
            std::process::exit(2);
        }
        if !v.iter().any(|s| s == "--cell") { a.cell = province::start_cell(source); }
        if a.shot.is_some() { a.frames.get_or_insert(2); a.live_shot = true; }
    } else if a.check_textures {
        eprintln!("--check-textures requires --world morrowind or oblivion");
        std::process::exit(2);
    } else if a.trip == Some(interior_trip::Phase::CityEnter) { a.cell = whiterun_trip::START_CELL; a.radius = 1; }
    // Cold city restore uses the player's ordinary --load radius.
    else if a.trip.is_some_and(|p| p != interior_trip::Phase::CityReturn) { a.cell = (5, -11); a.radius = 1; }
    else if a.whiterun_play { a.cell = whiterun::START_CELL; a.radius = 1; }
    else if a.whiterun_bench { a.cell = (6, -3); a.radius = 1; }
    else if a.road_trip { a.cell = (5, -11); a.radius = 3; }
    else if a.road_play || a.road_bench { a.cell = (6,-9); a.radius = 1; }
    else if v.iter().any(|s| s == "--cell") && !v.iter().any(|s| s == "--spawn") {
        let unit = 4096.0 * kiln_formats::UNIT_M;
        a.spawn = Some(((a.cell.0 as f32 + 0.5) * unit, -(a.cell.1 as f32 + 0.5) * unit));
    }
    a
}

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
    let mut a = args();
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
    if a.body || a.player {
        let arch = kiln_formats::bsa::Archives::open_data_dir(&data).expect("archives");
        if a.gait {
            let f0 = body.feet(1.0);
            let ok = fight_check::run_smoothness(&arch, &w, &ground, f0, start_yaw(&w, f0), a.shot.as_deref());
            std::process::exit(if ok { 0 } else { 1 });
        }
        if a.fight {
            let f0 = body.feet(1.0);
            let ok = fight_check::run(&data, &arch, &w, &ground, f0, start_yaw(&w, f0), a.shot.as_deref());
            std::process::exit(if ok { 0 } else { 1 });
        }
        let ch = body::Character::load(&arch, SKELETON, &BANDIT).expect("load bandit");
        println!("kiln: bandit: {} skinned parts, {} skeleton bones", ch.parts.len(), ch.skel.names.len());
        let mut ok = true;
        for (pass, msg) in ch.check() {
            println!("{} {msg}", if pass { "PASS" } else { "FAIL" });
            ok &= pass;
        }

        // The physical body, from the skeleton's own ragdoll data.
        let u = kiln_formats::UNIT_M;
        let skel_bytes = arch.read(SKELETON).ok().flatten().expect("skeleton");
        let ragdata = kiln_formats::nif::ragdoll(&skel_bytes).expect("ragdoll");
        let f0 = body.feet(1.0);
        let cam_yaw = start_yaw(&w, f0);
        let (feet0, char_yaw) = bandit_spot(&ground, f0, cam_yaw);
        let player_trial = Bandit::stand_up(&ch, &ragdata, feet0, char_yaw, &Default::default());
        ok &= player_body::check(&arch, &w, &ground, &ch, player_trial, f0, cam_yaw, a.shot.as_deref());
        if a.player { std::process::exit(if ok { 0 } else { 1 }); }
        let mut rd = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
        let forward = kiln_core::m::Q::axis_angle(kiln_core::m::V3::Z, char_yaw).rotate(kiln_core::m::V3::Y);
        for n in rd.fix_hinge_signs(forward).into_iter().chain(rd.recentre_twists()) {
            println!("     {n}");
        }
        let reports = rd.joint_report();
        for r in &reports {
            println!("     {} {:7} {}: {}", if r.inside { "ok " } else { "OUT" }, r.kind, r.name, r.angles);
        }
        let inside = reports.iter().filter(|r| r.inside).count();
        println!("{} at bind, {inside} of {} joints sit inside their limits", if inside == reports.len() { "PASS" } else { "FAIL" }, reports.len());
        ok &= inside == reports.len();
        let bw = rd.bone_world(&ch, 1.0);
        let turn = glam::Mat4::from_rotation_z(char_yaw);
        let bind_w = ch.bind_world();
        let mut rt = 0f32;
        for bone in rd.body_bone.iter().flatten() {
            rt = rt.max((bw[*bone].w_axis.truncate() - (turn * bind_w[*bone]).w_axis.truncate()).length() * u);
        }
        println!("     self-collision: {} body-part pairs", rd.phys.self_pairs.len());
        println!("{} bodies built from bind turn back into the bind skeleton (worst {:.5} m)", if rt < 0.001 { "PASS" } else { "FAIL" }, rt);
        ok &= rt < 0.001;

        // Limp drop: no drives, no root assist. Exercises frames, joints, limits, contacts and skinning.
        let mut frames = Vec::new();
        let mut finite = true;
        let t0 = std::time::Instant::now();
        let ticks = 240;
        // Proof the clipping measure sees clipping: the same fall with self-collision switched off.
        let clip_off = {
            let mut r = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
            let pairs = std::mem::take(&mut r.phys.self_pairs);
            let mut worst = 0f32;
            for _ in 0..ticks {
                r.step(1.0 / 60.0, &ground);
                let saved = std::mem::replace(&mut r.phys.self_pairs, pairs.clone());
                worst = worst.max(r.phys.self_penetration());
                r.phys.self_pairs = saved;
            }
            worst
        };
        let mut clip_on = 0f32;
        for k in 0..=ticks {
            if k % 24 == 0 {
                frames.push(rd.bone_world(&ch, 1.0));
            }
            if k < ticks {
                rd.step(1.0 / 60.0, &ground);
            }
            finite &= rd.phys.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite());
            clip_on = clip_on.max(rd.phys.self_penetration());
        }
        let per_tick = t0.elapsed().as_secs_f64() * 1000.0 / ticks as f64;
        // Every skinned vertex against the terrain right under it.
        let end = rd.bone_world(&ch, 1.0);
        let model = rd.model();
        let (mut sunk, mut sunk_at) = (0f32, String::new());
        for pi in 0..ch.parts.len() {
            for v in ch.skin(pi, &end) {
                let p = model.transform_point3(Vec3::from(v.pos));
                if let Some(t) = ground.terrain(p.x, p.z) {
                    if t - p.y > sunk {
                        sunk = t - p.y;
                        sunk_at = ch.parts[pi].name.clone();
                    }
                }
            }
        }
        let still = rd.phys.bodies.iter().filter(|b| b.inv_mass > 0.0).map(|b| b.v.len()).fold(0.0, f32::max);
        let core_sunk = rd.phys.bodies.iter().enumerate().filter(|(i, _)| rd.body_bone[*i].is_some()).flat_map(|(_, b)| [b.world_point(b.cap_a), b.world_point(b.cap_b)].map(|e| (e, b.radius))).map(|(e, rad)| {
            let p = model.transform_point3(Vec3::new(e.x, e.y, e.z) / u);
            ground.terrain(p.x, p.z).map(|t| t - (p.y - rad)).unwrap_or(0.0)
        }).fold(0.0, f32::max);
        let clip_ok = clip_off > 0.02 && clip_on < 0.01;
        println!("{} limbs falling limp clip into the body {clip_off:.3} m without self-collision, {clip_on:.3} m with it", if clip_ok { "PASS" } else { "FAIL" });
        ok &= clip_ok;
        println!("{} limp drop: finite, rests on the ground (deepest skinned vertex {:.3} m below terrain on {}, deepest body capsule {:.3} m), settles (fastest body {:.2} m/s after 4 s); {:.2} ms per tick", if finite && core_sunk < 0.03 && still < 0.1 { "PASS" } else { "FAIL" }, sunk, sunk_at, core_sunk, still, per_tick);
        if let Some(out) = &a.shot {
            let cam = Camera { pos: f0 + Vec3::Y * 1.7, yaw: cam_yaw, pitch: -0.32, fov_y: 60f32.to_radians() };
            film(&w, &cam, &ch, &frames, rd.model(), &out.replace(".png", "-drop.png"));
        }

        // Standing: pose drives plus root assist. Then a hard shove to the chest.
        let st = ragdoll::Stance::default();
        let mut rs = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
        rs.fix_hinge_signs(forward);
        rs.recentre_twists();
        rs.stand(&st);
        let h0 = rs.com().z;
        let capsule_sunk = |r: &ragdoll::Ragdoll| -> f32 {
            let model = r.model();
            // The lowest point of each capsule (its two end spheres), against the terrain under it.
            r.phys.bodies.iter().enumerate().filter(|(i, _)| r.body_bone[*i].is_some()).flat_map(|(_, b)| [b.world_point(b.cap_a), b.world_point(b.cap_b)].map(|e| (e, b.radius))).map(|(e, rad)| {
                let p = model.transform_point3(Vec3::new(e.x, e.y, e.z) / u);
                ground.terrain(p.x, p.z).map(|t| t - (p.y - rad)).unwrap_or(0.0)
            }).fold(0.0, f32::max)
        };
        let mut sunk_stand = 0f32;
        for _ in 0..180 {
            rs.assist(&st, 1.0 / 60.0);
            rs.step(1.0 / 60.0, &ground);
            sunk_stand = sunk_stand.max(capsule_sunk(&rs));
        }
        let (perr, pworst) = rs.pose_error();
        let dh = rs.com().z - h0;
        let still = rs.phys.bodies.iter().filter(|b| b.inv_mass > 0.0).map(|b| b.v.len()).fold(0.0, f32::max);
        let stand_ok = dh.abs() < 0.03 && perr < 0.1 && sunk_stand < 0.03 && still < 0.1;
        println!("{} standing 3 s: centre of mass {:+.3} m from start, worst pose error {perr:.3} rad ({pworst}), deepest capsule {sunk_stand:.3} m, fastest body {still:.2} m/s", if stand_ok { "PASS" } else { "FAIL" }, dh);
        ok &= stand_ok;

        let chest = rs.names.iter().position(|n| n.contains("Spine2")).unwrap_or(0);
        // Aiming from the player's eye at his chest hits his body (the E key's raycast).
        {
            let eye = f0 + Vec3::Y * EYE;
            let c = rs.phys.bodies[chest].x;
            let target = rs.model().transform_point3(Vec3::new(c.x, c.y, c.z) / u);
            let d = (target - eye).normalize();
            let o = rs.origin;
            let from = kiln_core::m::v3(eye.x - o.x, -(eye.z - o.z), eye.y - o.y);
            let hit = rs.raycast(from, kiln_core::m::v3(d.x, -d.z, d.y), 4.0);
            let name = hit.map(|h| rs.names[h.0].clone()).unwrap_or_default();
            println!("{} aiming at his chest from your eye hits his body ({})", if hit.is_some() { "PASS" } else { "FAIL" }, if name.is_empty() { "missed".into() } else { name });
            ok &= hit.is_some();
        }
        let push_dir = kiln_core::m::v3(-cam_yaw.sin(), cam_yaw.cos(), 0.0);
        let chest_start = rs.phys.bodies[chest].x;
        let cp = rs.phys.bodies[chest].x;
        rs.hit(chest, cp, push_dir * 80.0, &st);
        let mut shove_frames = vec![rs.bone_world(&ch, 1.0)];
        let (mut max_disp, mut recovered_at, mut sunk_shove) = (0f32, None, 0f32);
        let pelvis0 = rs.phys.bodies[rs.com_body].x.z;
        let mut pelvis_drop = 0f32;
        let mut clip = 0f32;
        // Wobble: the chest's lean over the pelvis along the push. A firm body leans and comes back;
        // jello swings back past upright and rings.
        let lean = |r: &ragdoll::Ragdoll| (r.phys.bodies[chest].x - r.phys.bodies[r.com_body].x).dot(push_dir);
        let lean0 = lean(&rs);
        let mut leans = Vec::new();
        for k in 1..=240 {
            rs.assist(&st, 1.0 / 60.0);
            rs.step(1.0 / 60.0, &ground);
            sunk_shove = sunk_shove.max(capsule_sunk(&rs));
            pelvis_drop = pelvis_drop.max(pelvis0 - rs.phys.bodies[rs.com_body].x.z);
            clip = clip.max(rs.phys.self_penetration());
            max_disp = max_disp.max((rs.phys.bodies[chest].x - chest_start).len());
            leans.push(lean(&rs) - lean0);
            if k % 10 == 0 && k <= 110 {
                shove_frames.push(rs.bone_world(&ch, 1.0));
            }
            if recovered_at.is_none() && k > 20 && rs.recovered() {
                recovered_at = Some(k as f32 / 60.0);
            }
        }
        let moved = (rs.com() - kiln_core::m::v3(rs.home.x, rs.home.y, rs.com().z)).len();
        let (rebound, swings) = wobble(&leans);
        let peak = leans.iter().cloned().fold(0f32, f32::max);
        let wobble_ok = rebound < 0.15 * peak && swings <= 1;
        println!("{} after the shove he leans {:.3} m and comes back: swings back past upright {:.3} m ({:.0}% of the lean), {swings} reversals", if wobble_ok { "PASS" } else { "FAIL" }, peak, rebound, 100.0 * rebound / peak.max(1e-6));
        ok &= wobble_ok;
        let shove_ok = max_disp > 0.1 && recovered_at.is_some_and(|t| t < 3.0) && sunk_shove < 0.03 && pelvis_drop < 0.08 && clip < 0.01;
        println!("{} an 80 N·s shove to the chest knocks it {max_disp:.2} m, limbs clip into the body at most {clip:.3} m, the pelvis dips {pelvis_drop:.3} m, it recovers its stance in {}, ends {moved:.2} m from where it stood, deepest capsule {sunk_shove:.3} m", if shove_ok { "PASS" } else { "FAIL" }, recovered_at.map(|t| format!("{t:.2} s")).unwrap_or("more than 4 s".into()));
        ok &= shove_ok;
        if let Some(out) = &a.shot {
            // From the side, so the push (away from the first camera) reads.
            let side = Vec3::new(cam_yaw.cos(), 0.0, -cam_yaw.sin());
            let eye = feet0 + side * 3.2 + Vec3::Y * 1.3;
            let to = feet0 + Vec3::Y * 1.0 - eye;
            let cam = Camera { pos: eye, yaw: (-to.x).atan2(-to.z), pitch: (to.y / to.length()).asin(), fov_y: 55f32.to_radians() };
            film(&w, &cam, &ch, &shove_frames, rs.model(), &out.replace(".png", "-shove.png"));
        }

        let fresh = || {
            let mut r = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
            r.fix_hinge_signs(forward);
            r.recentre_twists();
            r.stand(&st);
            for _ in 0..60 {
                r.assist(&st, 1.0 / 60.0);
                r.step(1.0 / 60.0, &ground);
            }
            r
        };
        let fastest = |r: &ragdoll::Ragdoll| r.phys.bodies.iter().enumerate().filter(|(i, b)| b.inv_mass > 0.0 && r.body_bone[*i].is_some()).map(|(_, b)| b.v.len()).fold(0.0, f32::max);
        let settle = |r: &mut ragdoll::Ragdoll, secs: f32| -> Option<f32> {
            for k in 1..=(secs * 60.0) as usize {
                r.assist(&st, 1.0 / 60.0);
                r.step(1.0 / 60.0, &ground);
                if k > 20 && r.recovered() {
                    return Some(k as f32 / 60.0);
                }
            }
            None
        };

        // Walking into him: you can't pass through, he leans rather than launching, then recovers.
        // Again holding your sword at guard: the raised blade mustn't shove him either.
        for with_sword in [false, true] {
            let tune = tuning::Tuning::default();
            let mut r = fresh();
            let hand = sword::place(to_local(r.origin, f0 + Vec3::Y * EYE), sword::view_basis(cam_yaw, 0.0), guard_pose());
            let sw = with_sword.then(|| sword::Sword::attach(&mut r, hand, &sword::SwordTune::default()));
            let guard_swing = kiln_core::swing::Swing::new();
            let hold = |r: &mut ragdoll::Ragdoll, feet: Vec3| {
                if let Some(sw) = &sw {
                    let eye = to_local(r.origin, feet + Vec3::Y * EYE);
                    sw.set_force(r, &sword::SwordTune::default(), sword::Sword::force_for(&guard_swing, &sword::CombatTune::default()));
                    sw.drive_pose(r, &guard_swing, sword::place(eye, sword::view_basis(cam_yaw, 0.0), guard_pose()), DT);
                }
            };
            let mut player = Body::spawn(&ground, f0.x, f0.z);
            player.set(Vec3::new(f0.x, ground.floor(f0.x, f0.y + 0.5, f0.z), f0.z));
            let (mut closest, mut wild) = (f32::MAX, 0f32);
            let model = r.model();
            let mut blade_push = 0f32;
            for _ in 0..150 {
                player.tick(&ground, 0.0, 1.0, cam_yaw, 0);
                let c = player.cur;
                hold(&mut r, Vec3::new(c.x, c.y, c.z));
                r.assist(&st, 1.0 / 60.0);
                r.step(1.0 / 60.0, &ground);
                let c = player.cur;
                let push = r.push_out(to_local(r.origin, Vec3::new(c.x, c.y, c.z)), 0.4, 1.8, tune.push_nudge);
                player.cur.x += push.x;
                player.cur.z -= push.y;
                let com = r.com();
                let cr = model.transform_point3(Vec3::new(com.x, com.y, com.z) / u);
                closest = closest.min(Vec3::new(player.cur.x - cr.x, 0.0, player.cur.z - cr.z).length());
                wild = wild.max(fastest(&r));
                if let Some(sw) = &sw {
                    blade_push = blade_push.max(sw.contact(&r).map(|c| c.1.len()).unwrap_or(0.0));
                }
            }
            let last = Vec3::new(player.cur.x, player.cur.y, player.cur.z);
            let mut rec = None;
            for k in 1..=240 {
                hold(&mut r, last);
                r.assist(&st, 1.0 / 60.0);
                r.step(1.0 / 60.0, &ground);
                if k > 20 && r.pose_error().0 < 0.1 && fastest(&r) < 0.1 {
                    rec = Some(k as f32 / 60.0);
                    break;
                }
            }
            let pass = closest > 0.3 && wild < 3.0 && rec.is_some() && blade_push < 2.0;
            print!("{}", if with_sword { format!("(sword at guard, strongest blade push {blade_push:.2} N·s per tick) ") } else { String::new() });
            println!("{} walking into him for 2.5 s: you stay {closest:.2} m from his centre, his fastest limb {wild:.2} m/s, he recovers {}", if pass { "PASS" } else { "FAIL" }, rec.map(|t| format!("{t:.2} s after")).unwrap_or("not within 4 s".into()));
            ok &= pass;
        }

        // Hard hits (Shift+E) to the head, a hand and the chest.
        for part in ["Head", "R Hand", "Spine2"] {
            let mut r = fresh();
            let bi = r.names.iter().position(|n| n.contains(part)).unwrap();
            let at = r.phys.bodies[bi].x;
            r.hit(bi, at, push_dir * tuning::Tuning::default().hard_hit, &st);
            let mut sunk = 0f32;
            let mut clip_hit = 0f32;
            let mut finite = true;
            let mut rec = None;
            let lean = |r: &ragdoll::Ragdoll| (r.phys.bodies[chest].x - r.phys.bodies[r.com_body].x).dot(push_dir);
            let lean0 = lean(&r);
            let mut leans = Vec::new();
            for k in 1..=300 {
                r.assist(&st, 1.0 / 60.0);
                r.step(1.0 / 60.0, &ground);
                leans.push(lean(&r) - lean0);
                sunk = sunk.max(capsule_sunk(&r));
                clip_hit = clip_hit.max(r.phys.self_penetration());
                finite &= r.phys.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite());
                if rec.is_none() && k > 20 && r.recovered() {
                    rec = Some(k as f32 / 60.0);
                }
            }
            let inside = r.joint_report().iter().filter(|j| j.inside).count();
            let (rebound, swings) = wobble(&leans);
            let peak = leans.iter().cloned().fold(0f32, f32::max);
            let pass = finite && sunk < 0.03 && inside == r.rag_joints && rec.is_some() && clip_hit < 0.01 && rebound < 0.15 * peak && swings <= 1;
            let (pe, pw) = r.pose_error();
            println!("{} a hard hit to the {part}: finite, deepest capsule {sunk:.3} m, limbs clip at most {clip_hit:.3} m, leans {peak:.2} m and swings back {:.0}% with {swings} reversals, {inside}/{} joints in limits afterwards, recovers {} (end: pose error {pe:.3} on {pw}, fastest {:.3} m/s)", if pass { "PASS" } else { "FAIL" }, 100.0 * rebound / peak.max(1e-6), r.rag_joints, rec.map(|t| format!("in {t:.2} s")).unwrap_or("not within 5 s".into()), fastest(&r));
            ok &= pass;
        }

        // A minute of standing idle: no creep.
        {
            let mut r = fresh();
            let c0 = r.com();
            for _ in 0..3600 {
                r.assist(&st, 1.0 / 60.0);
                r.step(1.0 / 60.0, &ground);
            }
            let drift = (r.com() - c0).len();
            let pass = drift < 0.05 && r.pose_error().0 < 0.1;
            println!("{} standing idle for 60 s: centre of mass drifts {drift:.3} m, pose error {:.3} rad", if pass { "PASS" } else { "FAIL" }, r.pose_error().0);
            ok &= pass;
        }

        // Live tuning: a file edit is picked up, and retuning a standing body keeps it standing.
        {
            let path = std::env::temp_dir().join(format!("kiln-tune-check-{}.txt", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let mut tf = tuning::TuneFile::open(&path);
            let mut text = tf.value.file_text();
            text = text.replace(&format!("stance.spine_hz = {}", tf.value.stance.spine_hz), "stance.spine_hz = 7");
            std::thread::sleep(std::time::Duration::from_millis(20));
            let _ = std::fs::write(&path, text);
            let changed = tf.poll();
            let mut r = fresh();
            r.retune(&tf.value.stance);
            let rec = settle(&mut r, 2.0);
            let pass = changed && (tf.value.stance.spine_hz - 7.0).abs() < 1e-6 && rec.is_some();
            println!("{} live tuning: an edit to the file is picked up (spine {} Hz) and a retuned body stays standing", if pass { "PASS" } else { "FAIL" }, tf.value.stance.spine_hz);
            ok &= pass;
            let _ = std::fs::remove_file(&path);
        }

        // The sword: scripted swings at him from striking distance, exactly as a player makes them.
        let sword_mesh = body::Prop::load(&arch, SWORD, &["Scb"]).expect("sword mesh");
        let arms = arms::Arms::load(&arch).expect("first-person arms");
        let mut avatar = player_body::PlayerBody::load(&arch).expect("equipped player");
        ok &= carry_check::run(&fresh, &sword_mesh, &mut avatar, &ground);
        avatar.tick(&ground, f0, cam_yaw, true, DT);
        {
            let mut frames = Vec::new();
            let mut incoming_frames = Vec::new();
            ok &= block_check::run(&fresh, &ground, &st, f0, cam_yaw, &mut avatar, |avatar, r, weapon, incoming, capture| {
                let (g, q) = weapon.pose(r, 1.0);
                if capture && a.shot.is_some() {
                    let (ap, _) = avatar.pose(f0, cam_yaw, r.origin, g, q, 1.0);
                    frames.push((r.bone_world(&ch, 1.0), sword::mesh_model(r.model(), g, q), ap));
                    incoming_frames.push(incoming.map(|(grip, rot)| sword::mesh_model(r.model(), grip, rot)));
                }
            });
            if let Some(out) = &a.shot {
                let cam = Camera { pos: player_body::first_eye(f0 + Vec3::Y * EYE, cam_yaw, 0.0), yaw: cam_yaw, pitch: 0.0, fov_y: 70f32.to_radians() };
                film_scene(&w, &cam, &ch, &sword_mesh, (&mut avatar, |_| (f0, cam.pos), cam_yaw, true), &frames, &incoming_frames, rs.model(), &out.replace(".png", "-block.png"));
            }
        }
        {
            let missing = &arms.ch.missing_bones;
            println!("{} the first-person arms load ({} parts, {} missing bones)", if missing.is_empty() { "PASS" } else { "FAIL" }, arms.ch.parts.len(), missing.len());
            ok &= missing.is_empty();
            let moved = arms.rest_check();
            println!("{} the first-person arm meshes skinned at their own rest pose stay as authored (worst {moved:.4} m)", if moved < 0.001 { "PASS" } else { "FAIL" });
            ok &= moved < 0.001;
            // Holding the sword where the bind pose holds it must give back the bind pose.
            let (eye, basis) = (kiln_core::m::v3(0.3, -0.2, 1.62), sword::view_basis(0.7, -0.2));
            let ((g, q), bind) = arms.bind_hold(eye, basis);
            let (posed, miss) = arms.pose(eye, basis, g, q);
            let worst = posed.iter().zip(&bind).map(|(a, b)| (a.w_axis - b.w_axis).truncate().length().max((a.x_axis - b.x_axis).length() * 10.0).max((a.y_axis - b.y_axis).length() * 10.0)).fold(0f32, f32::max) * u;
            {
                let g2 = sword::place(eye, basis, guard_pose());
                let (pg, _) = arms.pose(eye, basis, g2.0, g2.1);
                let (worst, at) = arms.pose_check(&pg);
                println!("{} posed at guard, every arm vertex keeps its distance to its main bone (worst change {worst:.3} m at {at})", if worst < 0.06 { "PASS" } else { "FAIL" });
                ok &= worst < 0.06;
            }
            println!("{} the arm IK given the bind grip gives back the bind pose (worst {worst:.4}, short {miss:.3} m)", if worst < 0.002 { "PASS" } else { "FAIL" });
            ok &= worst < 0.002;
        }
        {
            use kiln_core::m::{v3, V3};
            use carry_check::AttackTrial;
            use kiln_core::swing::{guard, CutSide, Swing};
            let stune = sword::SwordTune::default();
            let ctune = sword::CombatTune::default();
            let dt = 1.0 / 60.0;
            #[derive(Debug)]
            struct CutTravel { dir: kiln_core::swing::Dir, heavy: bool, start_tick: usize, first: V3, last: V3 }
            struct Out { cuts: Vec<CutTravel>, first_motion: Option<usize>, hit_tick: Option<usize>, armor: (f32, f32), tip_sweep: f32, hit_scenery: bool, lowest: f32, fastest_tip: f32, end_gap: f32, struck: Option<(usize, kiln_core::m::V3)>, part_move: f32, blow: f32, miss: f32, frames: Vec<(Vec<glam::Mat4>, glam::Mat4, Vec<glam::Mat4>)>, eye: V3, yaw: f32, peak: f32, first: f32, total: f32, part: String, tip: f32, deepest: f32, knock: f32, rec: Option<f32>, rebound: f32, swings: usize, finite: bool, ms: f32 }
            let mesh_tip = carry_check::mesh_tip(&sword_mesh);
            let swing_at = |avatar: &mut player_body::PlayerBody, attack: AttackTrial, dist: f32, pitch: f32,
                            eye_h: f32, taps: Option<[Option<CutSide>; 3]>| -> Out {
                let heavy = attack == AttackTrial::Overhead;
                let mut r = fresh();
                let chest = r.names.iter().position(|n| n.contains("Spine2")).unwrap();
                let c = r.phys.bodies[chest].x;
                // Stand `dist` from his chest along his facing, looking at him.
                let eye = v3(c.x + forward.x * dist, c.y + forward.y * dist, eye_h);
                let d = v3(c.x - eye.x, c.y - eye.y, 0.0);
                let yaw = (-d.x).atan2(d.y);
                let basis = sword::view_basis(yaw, pitch);
                let feet = r.origin + Vec3::new(eye.x, 0.0, -eye.y);
                // Repositioning the test actor between trials must not inherit the
                // previous trial's planted boot. Give both feet a complete stance cycle
                // at this location before taking the initial hand and blade sample.
                for _ in 0..60 { avatar.tick(&ground, feet, yaw, true, dt); }
                let mut s = Swing::new();
                let mut target = avatar.motion_target(feet, r.origin, eye, basis, &s, guard(), guard(), 0.0);
                let sw = sword::Sword::attach(&mut r, target, &stune);
                let tick = |r: &mut ragdoll::Ragdoll, s: &mut Swing, avatar: &mut player_body::PlayerBody| {
                    avatar.tick(&ground, feet, yaw, true, dt);
                    let p = s.tick(dt);
                    let target = avatar.motion_target(feet, r.origin, eye, basis, s, p, p, dt);
                    sw.set_force(r, &stune, sword::Sword::force_for(s, &ctune));
                    sw.drive_pose(r, s, target, dt);
                    r.assist(&st, dt);
                    r.step(dt, &ground);
                    let (g, q) = sw.pose(r, 1.0);
                    avatar.advance_arm(feet, yaw, r.origin, g, q, dt);
                    target
                };
                for _ in 0..20 { target = tick(&mut r, &mut s, avatar); }
                let ready = sword::unplace(eye, basis, target.0, target.1);
                let c0 = r.com();
                let lean = |r: &ragdoll::Ragdoll| (r.phys.bodies[chest].x - r.phys.bodies[r.com_body].x).dot(-forward);
                let lean0 = lean(&r);
                if attack == AttackTrial::Backhand {
                    // This case is the backhand after a prior forehand in open air.
                    s.primary_press(ready);
                    s.release_primary();
                    for _ in 0..80 { s.tick(dt); }
                }
                let (g, q) = sw.pose(&r, 1.0);
                let tip_at_press = g + q.rotate(mesh_tip);
                if let Some(taps) = taps {
                    s.primary_with_flick(ready, kiln_core::swing::Footwork::Standing, taps[0]);
                } else { attack.press(&mut s, ready); }
                // A normal tap takes four simulation ticks. Buffer each next tap
                // just after the preceding strike begins, as in the window.
                let mut next_press = None;
                let mut next_release = taps.map(|_| 4);
                let mut o = Out { cuts: Vec::new(), first_motion: None, hit_tick: None, armor: (0.0, 0.0), tip_sweep: 0.0, hit_scenery: false, lowest: f32::MAX, fastest_tip: 0.0, end_gap: 0.0, struck: None, part_move: 0.0, blow: 0.0, miss: 0.0, frames: Vec::new(), eye, yaw, peak: 0.0, first: 0.0, total: 0.0, part: String::new(), tip: 0.0, deepest: 0.0, knock: 0.0, rec: None, rebound: 0.0, swings: 0, finite: true, ms: 0.0 };
                let mut leans = Vec::new();
                let mut hit_at = None;
                let mut strike_start_x = None;
                let t0 = std::time::Instant::now();
                let n = 300;
                for k in 0..n {
                    if let Some(directions) = taps {
                        if next_press == Some(k) {
                            let pose = sword::unplace(eye, basis, target.0, target.1);
                            s.primary_with_flick(pose, kiln_core::swing::Footwork::Standing, directions[o.cuts.len()]);
                            next_release = Some(k + 4);
                        }
                    }
                    if next_release == Some(k) || (heavy && k == 36) {
                        s.release_primary();
                    }
                    let tip = sw.tip_speed(&r);
                    o.fastest_tip = o.fastest_tip.max(tip);
                    target = tick(&mut r, &mut s, avatar);
                    {
                        let b = &r.phys.bodies[sw.body];
                        let g = ragdoll::Ground { coll: &ground, origin: r.origin };
                        let (a, tip) = (b.world_point(b.cap_a), b.world_point(b.cap_b));
                        if s.striking() {
                            let x = basis.conj().rotate(tip - eye).x;
                            o.tip_sweep = x - *strike_start_x.get_or_insert(x);
                        }
                        for point in [a, (a + tip) * 0.5, tip] {
                            if let Some(floor) = kiln_core::physics::StaticWorld::ground(&g, point.x, point.y) {
                                o.lowest = o.lowest.min(point.z - b.radius - floor);
                            }
                        }
                    }
                    if let Some((body, j, _)) = sw.contact(&r) {
                        o.total += j.len();
                        if hit_at.is_none_or(|h| k < h + 4) && (hit_at.is_some() || (s.striking() && j.len() > ctune.impact_min)) {
                            o.blow += j.len();
                        }
                        if s.striking() && j.len() > ctune.impact_min {
                            if hit_at.is_none() {
                                o.struck = Some((body, r.phys.bodies[body].x));
                                o.first = j.len();
                                o.part = r.names[body].clone();
                                o.tip = tip;
                                hit_at = Some(k);
                            }
                            let at = sw.contact(&r).unwrap().2;
                            sword::Sword::react(&mut r, body, at, j, eye, &ctune);
                            let (g, q) = sw.pose(&r, 1.0);
                            s.impact(sword::unplace(eye, basis, g, q));
                            r.soften(j.len() / ctune.flinch_reference);
                        }
                    }
                    o.deepest = o.deepest.max(sw.penetration(&r));
                    if s.striking() && sw.scenery_impact(&r) {
                        o.hit_scenery = true;
                        let (g, q) = sw.pose(&r, 1.0);
                        s.hit_scenery(sword::unplace(eye, basis, g, q));
                    }
                    if let (Some((sb, x0)), Some(h)) = (o.struck, hit_at) {
                        if k < h + 30 {
                            o.part_move = o.part_move.max((r.phys.bodies[sb].x - x0).len());
                        }
                    }
                    let (g, q) = sw.pose(&r, 1.0);
                    if taps.is_some() {
                        let mesh_point = g + q.rotate(mesh_tip);
                        let tip = basis.conj().rotate(mesh_point - eye);
                        if (mesh_point - tip_at_press).len() > 0.03 { o.first_motion.get_or_insert(k); }
                        if let Some((dir, heavy)) = s.started {
                            o.cuts.push(CutTravel { dir, heavy, start_tick: k, first: tip, last: tip });
                            if o.cuts.len() < 3 { next_press = Some(k + 2); }
                        }
                        if s.striking() || hit_at == Some(k) {
                            if let Some(cut) = o.cuts.last_mut() { cut.last = tip; }
                        }
                    }
                    let (arm_pose, miss) = avatar.pose(feet, yaw, r.origin, g, q, 1.0);
                    o.miss = o.miss.max(miss);
                    if k < 42 && (dist == 1.25 || dist == 3.0) && matches!(attack, AttackTrial::Jab | AttackTrial::Advance) {
                        let (view, center) = avatar.armor_coverage(&arm_pose, yaw, pitch);
                        o.armor.0 = o.armor.0.max(view);
                        o.armor.1 = o.armor.1.max(center);
                    }
                    let capture = if heavy {
                        [0, 4, 8, 12, 16, 20, 24, 32, 36, 38, 40, 42, 44, 47, 51, 57].contains(&k)
                    } else {
                        k % 3 == 0 && k < 48
                    };
                    if capture {
                        o.frames.push((r.bone_world(&ch, 1.0), sword::mesh_model(r.model(), g, q), arm_pose));
                    }
                    o.knock = o.knock.max((r.com() - c0).len());
                    o.finite &= r.phys.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite());
                    if let Some(h) = hit_at {
                        leans.push(lean(&r) - lean0);
                        if o.rec.is_none() && k > h + 20 && r.recovered() {
                            o.rec = Some((k - h) as f32 * dt);
                        }
                    }
                }
                o.hit_tick = hit_at;
                o.ms = t0.elapsed().as_secs_f32() * 1000.0 / n as f32;
                o.end_gap = (sw.pose(&r, 1.0).0 - target.0).len();
                if !leans.is_empty() {
                    let peak = leans.iter().cloned().fold(0f32, f32::max);
                    let (rb, sws) = wobble(&leans);
                    o.peak = peak;
                    o.rebound = if peak > 0.03 { rb / peak } else { 0.0 };
                    o.swings = sws;
                }
                o
            };
            let single = |avatar: &mut player_body::PlayerBody, attack, dist, pitch, eye_h| swing_at(avatar, attack, dist, pitch, eye_h, None);
            let framing = |attack, distance, (view, center): (f32, f32)| {
                let clear = view < 0.08 && center < 0.05;
                println!("{} {attack:?} first-person framing at {distance} m: upper arm or near cuirass covers at most {:.1}% of the view, {:.1}% of its central target area", if clear {"PASS"} else {"FAIL"}, view * 100.0, center * 100.0);
                clear
            };
            let cases = [
                (AttackTrial::Forehand, "a light cut right to left", Some("swing0")),
                (AttackTrial::Overhead, "a heavy overhead chop", Some("swing1")),
                (AttackTrial::Backhand, "a light cut left to right", None),
                (AttackTrial::Jab, "a middle-button jab", Some("jab")),
                (AttackTrial::Advance, "an advancing thrust", Some("advance-thrust")),
            ];
            let mut first_cut = 0.0;
            for (attack, name, film_name) in cases {
                let heavy = attack == AttackTrial::Overhead;
                let o = single(&mut avatar, attack, 1.25, -0.12, EYE);
                if matches!(attack, AttackTrial::Jab | AttackTrial::Advance) {
                    ok &= framing(attack, 1.25, o.armor);
                }
                if let (Some(out), Some(film_name)) = (&a.shot, film_name) {
                    let r = fresh();
                    let eye = r.origin + Vec3::new(o.eye.x, o.eye.z, -o.eye.y);
                    let feet = eye - Vec3::Y * EYE;
                    let cam = Camera { pos: player_body::first_eye(eye, o.yaw, -0.12), yaw: o.yaw, pitch: -0.12, fov_y: 70f32.to_radians() };
                    let mut film = |camera: &Camera, first, frames: &[_], suffix: &str| {
                        film_scene(&w, camera, &ch, &sword_mesh, (&mut avatar, |_| (feet, camera.pos), o.yaw, first), frames, &[], r.model(), &out.replace(".png", suffix));
                    };
                    film(&cam, true, &o.frames, &format!("-{film_name}.png"));
                    let (sy, cy) = o.yaw.sin_cos();
                    let right = Vec3::new(cy, 0.0, -sy);
                    let forward = Vec3::new(-sy, 0.0, -cy);
                    if attack == AttackTrial::Forehand {
                        film(&cam, true, &o.frames[..1], "-guard.png");
                        let hilt = o.frames[0].1.transform_point3(Vec3::ZERO);
                        for (suffix, offset) in [("-grip.png", right * 0.60 + forward * 0.15), ("-hand.png", right * 0.45)] {
                            let pos = hilt + offset + Vec3::Y * 0.06;
                            let dir = (hilt - pos).normalize();
                            let camera = Camera { pos, yaw: (-dir.x).atan2(-dir.z), pitch: dir.y.asin(), fov_y: 50f32.to_radians() };
                            film(&camera, false, &o.frames[..1], suffix);
                        }
                    }
                    // Look across the actors from the sunlit side, including both pairs of
                    // feet and the raised blade. A slight angle shows reach along the sightline.
                    let focus = eye + forward * 0.55 - Vec3::Y * 0.42;
                    let pos = focus - right * 2.27 + forward * 1.37;
                    let look = focus - pos;
                    let side = Camera { pos, yaw: (-look.x).atan2(-look.z), pitch: 0.0, fov_y: 62f32.to_radians() };
                    film(&side, false, &o.frames, &format!("-{film_name}-side.png"));
                }
                if attack == AttackTrial::Forehand { first_cut = o.blow; }
                let stronger = !heavy || o.blow > first_cut * 1.15;
                let reads = o.part_move > 0.04 && (!heavy || o.part_move > 0.1);
                let hand_limit = if matches!(attack, AttackTrial::Jab | AttackTrial::Advance | AttackTrial::Overhead) { 0.015 } else { 0.08 };
                let pass = reads && o.miss < hand_limit && o.finite && o.first > 0.0 && o.deepest < 0.02 && o.rec.is_some_and(|t| t < 3.0) && o.rebound < 0.15 && o.swings <= 1 && stronger;
                println!("{} {name} from 1.25 m: the blade meets his {} at {:.1} m/s tip speed, lands a {:.1} N·s blow ({:.1} N·s in all) that moves his {} {:.2} m, sinks in at most {:.3} m, knocks him {:.2} m, leans {:.2} m and swings back {:.0}% with {} reversals, he recovers {}, the hand reaches the grip within {:.3} m; {:.2} ms per tick", if pass { "PASS" } else { "FAIL" }, if o.part.is_empty() { "nothing".into() } else { o.part.clone() }, o.tip, o.blow, o.total, o.part.trim_start_matches("NPC ").split('[').next().unwrap_or("body").trim().to_lowercase(), o.part_move, o.deepest, o.knock, o.peak, o.rebound * 100.0, o.swings, o.rec.map(|t| format!("in {t:.2} s")).unwrap_or("not within 5 s".into()), o.miss, o.ms);
                ok &= pass;
            }
            for (attack, label) in [(AttackTrial::StepLeft, "left"), (AttackTrial::StepRight, "right")] {
                let o = single(&mut avatar, attack, 1.25, -0.12, EYE);
                let pass = o.struck.is_some() && o.first > ctune.impact_min && o.finite && o.deepest < 0.02 && o.end_gap < 0.05;
                println!("{} {label} sidestep opener contacts the bandit ({:.1} N.s), penetration {:.3} m, returns within {:.3} m of the hand", if pass { "PASS" } else { "FAIL" }, o.first, o.deepest, o.end_gap);
                ok &= pass;
            }
            for (side, sign) in [(CutSide::Left, -1.0), (CutSide::Right, 1.0)] {
                let action = AttackTrial::AdvanceFlick(side);
                let near = single(&mut avatar, action, 1.25, -0.12, EYE);
                let free = single(&mut avatar, action, 3.0, -0.12, EYE);
                let pass = near.first > ctune.impact_min && near.finite && free.finite && free.total == 0.0 && sign * free.tip_sweep > 0.5;
                println!("{} holding W and flicking {side:?}: the equipped blade sweeps {:+.2} m across the view, contacts the bandit at 1.25 m and clears him at 3 m (first impulses {:.1} / {:.1} N·s)", if pass {"PASS"} else {"FAIL"}, free.tip_sweep, near.first, free.first);
                ok &= pass;
            }
            let o = single(&mut avatar, AttackTrial::Overhead, 3.0, -0.9, 1.0);
            let pass = o.hit_scenery && o.lowest > -0.02 && o.finite && o.total == 0.0 && o.knock < 0.02 && o.fastest_tip < 45.0 && o.end_gap < 0.1;
            println!("{} a heavy chop into the ground (kneeling, looking down, 3 m from him): scenery stopped the stroke ({}), minimum blade clearance above the terrain {:.3} m, finite, the tip never passes {:.1} m/s, he's untouched ({:.2} N·s), and the sword ends {:.3} m from the hand's target", if pass { "PASS" } else { "FAIL" }, o.hit_scenery, o.lowest, o.fastest_tip, o.total, o.end_gap);
            ok &= pass;
            let misses = [
                (AttackTrial::Jab, 1.85), (AttackTrial::Advance, 1.85),
                (AttackTrial::Backhand, 3.0), (AttackTrial::Jab, 3.0),
                (AttackTrial::Advance, 3.0), (AttackTrial::Overhead, 3.0),
            ];
            for (attack, distance) in misses {
                let o = single(&mut avatar, attack, distance, -0.12, EYE);
                if distance == 3.0 && matches!(attack, AttackTrial::Jab | AttackTrial::Advance) {
                    ok &= framing(attack, distance, o.armor);
                }
                let pass = o.total == 0.0 && o.knock < 0.02 && o.finite;
                println!("{} {attack:?} from {distance} m misses: impulse {:.2} N·s, he moves {:.3} m", if pass { "PASS" } else { "FAIL" }, o.total, o.knock);
                ok &= pass;
            }
            // These physical paths used to select the plain horizontal take on the third tap.
            // Sample the terminal mesh vertex during the strike, independently of the camera.
            for first in [CutSide::Left, CutSide::Right] {
                let taps = [Some(first), None, None];
                let o = swing_at(&mut avatar, AttackTrial::Forehand, 3.0, -0.12, EYE, Some(taps));
                let sign = if first == CutSide::Left { -1.0 } else { 1.0 };
                let mut pass = false;
                if let [_, _, finish] = o.cuts.as_slice() {
                    let travel = finish.last - finish.first;
                    pass = !finish.heavy && matches!(finish.dir, kiln_core::swing::Dir::Cut(x, y) if x * sign > 0.0 && y < -0.5)
                        && -travel.z > 0.45 && sign * travel.x > 0.30 && o.miss < 0.025 && o.total == 0.0;
                    println!("{} {first:?} opener and two buffered taps: the third cut drops {:.2} m and travels {:+.2} m across the view", if pass {"PASS"} else {"FAIL"}, -travel.z, travel.x);
                } else { println!("FAIL {first:?} opener and two taps produced {} strikes", o.cuts.len()); }
                ok &= pass;
            }
            for distance in [1.25, 3.0] {
                let taps = [Some(CutSide::Down), Some(CutSide::Right), Some(CutSide::Down)];
                let o = swing_at(&mut avatar, AttackTrial::Down, distance, -0.12, EYE, Some(taps));
                let mut pass = false;
                if let [down, side, last] = o.cuts.as_slice() {
                    use kiln_core::swing::Dir::Cut;
                    let travel = down.last - down.first;
                    let path = if distance < 2.0 {
                        // The four-tick press should get a close hit within 200 ms of button-down.
                        o.hit_tick.is_some_and(|k| k + 1 <= 12 && k < side.start_tick) && o.deepest < 0.02
                    } else { -travel.z > 0.55 && o.total == 0.0 };
                    pass = path && o.cuts.iter().all(|c| !c.heavy) && down.dir == Cut(0.0, -1.0) && side.dir == Cut(1.0, 0.0) && last.dir == down.dir
                        && o.first_motion.is_some_and(|k| k < 4) && down.start_tick <= 6 && o.miss < 0.025 && o.end_gap < 0.04;
                    println!("{} 67 ms tap into down/right/down at {distance:.2} m: physical point moves 3 cm on tick {:?}, strikes at {}/{}/{}, first contact {:?}, initial stroke drop {:.2} m", if pass {"PASS"} else {"FAIL"}, o.first_motion, down.start_tick, side.start_tick, last.start_tick, o.hit_tick, -travel.z);
                } else { println!("FAIL down/right/down at {distance:.2} m produced {} strikes", o.cuts.len()); }
                ok &= pass;
            }
        }


        ok &= jump_cut_check::run(&fresh, forward, &ground, &ch, &mut avatar, a.shot.as_deref().map(|out| (&w, &sword_mesh, out)));

        // What you see at spawn: the settled bandit from your eye.
        if let Some(out) = &a.shot {
            let r = fresh();
            let cam = Camera { pos: f0 + Vec3::Y * EYE, yaw: cam_yaw, pitch: -0.05, fov_y: 70f32.to_radians() };
            film(&w, &cam, &ch, &[r.bone_world(&ch, 1.0)], r.model(), &out.replace(".png", "-spawn.png"));
        }

        if let Some(out) = &a.shot {
            let f = body.feet(1.0);
            let yaw = 0.6f32;
            let fwd = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
            let cam = Camera { pos: f + Vec3::Y * 1.4, yaw, pitch: -0.08, fov_y: 60f32.to_radians() };
            let at = f + fwd * 2.6;
            let feet = Vec3::new(at.x, ground.floor(at.x, at.y + 1.0, at.z), at.z);
            let model = char_model(feet, yaw + std::f32::consts::PI);
            let bind = ch.bind_world();
            shot_with(&w, &cam, out, &[(&ch, bind.clone(), model)]);
            // The same with the right elbow bent: proves bones drive the right vertices.
            let mut local = ch.skel.bind_local.clone();
            if let (Some(ua), Some(fa), Some(hd)) = (ch.skel.find("NPC R UpperArm [RUar]"), ch.skel.find("NPC R Forearm [RLar]"), ch.skel.find("NPC R Hand [RHnd]")) {
                // Bend about the axis the arm itself defines, toward the front (+Y), by 80 degrees.
                let p = |i: usize| bind[i].w_axis.truncate();
                let axis = (p(fa) - p(ua)).cross(p(hd) - p(fa)).normalize_or(Vec3::X);
                let wf = bind[fa];
                let bend = |ang: f32| {
                    let r = glam::Mat4::from_axis_angle(axis, ang);
                    let rot_only = |m: glam::Mat4| glam::Mat4::from_mat3(glam::Mat3::from_mat4(m));
                    rot_only(wf).inverse() * r * rot_only(wf)
                };
                let hand_y = |ang: f32| {
                    let mut l = ch.skel.bind_local.clone();
                    l[fa] *= bend(ang);
                    ch.skel.world(&l)[hd].w_axis.y
                };
                let ang = if hand_y(1.4) > hand_y(-1.4) { 1.4 } else { -1.4 };
                local[fa] *= bend(ang);
            }
            let bent = ch.skel.world(&local);
            shot_with(&w, &cam, &out.replace(".png", "-elbow.png"), &[(&ch, bent, model)]);
        }
        // He fights back: scripted fights through the same tick the window runs.
        let f0 = body.feet(1.0);
        ok &= fight_check::run(&data, &arch, &w, &ground, f0, start_yaw(&w, f0), a.shot.as_deref());
        std::process::exit(if ok { 0 } else { 1 });
    }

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

/// Renders a sequence of poses from one camera and tiles them into a film strip.
fn film(w: &world::WorldData, cam: &Camera, ch: &body::Character, poses: &[Vec<glam::Mat4>], model: glam::Mat4, out: &str) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).expect("no GPU adapter");
    let mut g = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    g.upload(w);
    let ids: Vec<usize> = ch.parts.iter().enumerate().map(|(pi, part)| {
        let v = ch.skin(pi, &poses[0]);
        g.add_dynamic(&v, &part.indices, &part.texture, part.alpha_test, part.two_sided)
    }).collect();
    let (fw, fh) = (640, 400);
    let mut frames = Vec::new();
    for pose in poses {
        for (pi, id) in ids.iter().enumerate() {
            g.update_dynamic(*id, &ch.skin(pi, pose), model);
        }
        frames.push(g.capture(cam, fw, fh));
    }
    let (img, tw, th) = gpu::tile(&frames, fw, fh, (frames.len() as u32).min(4));
    gpu::write_png(std::path::Path::new(out), tw, th, &img).expect("write film strip");
    println!("kiln: wrote {out} ({} frames)", poses.len());
}

/// Film the same equipped avatar and physical sword that the game window draws.
fn film_scene(w: &world::WorldData, cam: &Camera, ch: &body::Character, prop: &body::Prop, (avatar, placement, yaw, first): (&mut player_body::PlayerBody, impl Fn(usize) -> (Vec3, Vec3), f32, bool), frames: &[(Vec<glam::Mat4>, glam::Mat4, Vec<glam::Mat4>)], incoming: &[Option<glam::Mat4>], model: glam::Mat4, out: &str) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).expect("no GPU adapter");
    let mut g = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    g.upload(w);
    let ids: Vec<usize> = ch.parts.iter().enumerate().map(|(pi, part)| g.add_dynamic(&ch.skin(pi, &frames[0].0), &part.indices, &part.texture, part.alpha_test, part.two_sided)).collect();
    let pids: Vec<usize> = prop.parts.iter().map(|(v, i, t, a, two)| g.add_dynamic(v, i, t, *a, *two)).collect();
    avatar.upload(&mut g);
    let (fw, fh) = (640, 400);
    let mut shots = Vec::new();
    let mut incoming_ids = Vec::new();
    for (index, (pose, pm, arm_pose)) in frames.iter().enumerate() {
        for (pi, id) in ids.iter().enumerate() {
            g.update_dynamic(*id, &ch.skin(pi, pose), model);
        }
        let (feet, eye) = placement(index);
        avatar.draw(&mut g, arm_pose, feet, yaw, first, false);
        for (k, id) in pids.iter().enumerate() {
            g.update_dynamic(*id, &prop.parts[k].0, *pm);
        }
        if let Some(Some(transform)) = incoming.get(index) {
            if incoming_ids.is_empty() {
                incoming_ids = prop.parts.iter().map(|(v, i, t, a, two)| g.add_dynamic(v, i, t, *a, *two)).collect();
            }
            for (part, id) in prop.parts.iter().zip(&incoming_ids) {
                g.update_dynamic(*id, &part.0, *transform);
            }
        }
        let pos = if first { avatar.clear_collar(eye, cam.yaw, arm_pose, feet, yaw) } else { eye };
        let frame_cam = Camera { pos, yaw: cam.yaw, pitch: cam.pitch, fov_y: cam.fov_y };
        shots.push(g.capture(&frame_cam, fw, fh));
    }
    let columns = if incoming.is_empty() { 4 } else { 3 };
    let (img, tw, th) = gpu::tile(&shots, fw, fh, (shots.len() as u32).min(columns));
    gpu::write_png(std::path::Path::new(out), tw, th, &img).expect("write film strip");
    println!("kiln: wrote {out} ({} frames)", frames.len());
}

fn shot(w: &world::WorldData, cam: &Camera, out: &str) {
    shot_with(w, cam, out, &[]);
}

/// An offscreen frame with characters posed in it.
fn shot_with(w: &world::WorldData, cam: &Camera, out: &str, chars: &[(&body::Character, Vec<glam::Mat4>, glam::Mat4)]) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).expect("no GPU adapter");
    let mut g = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    g.upload(w);
    for (ch, pose, model) in chars {
        for (pi, part) in ch.parts.iter().enumerate() {
            let v = ch.skin(pi, pose);
            let id = g.add_dynamic(&v, &part.indices, &part.texture, part.alpha_test, part.two_sided);
            g.update_dynamic(id, &v, *model);
        }
    }
    g.screenshot(cam, 1600, 900, std::path::Path::new(out)).expect("write screenshot");
    println!("kiln: wrote {out} (camera {:.1} {:.1} {:.1})", cam.pos.x, cam.pos.y, cam.pos.z);
}

/// Scripted movement checks on the real Riverwood geometry. Prints PASS/FAIL per check.
fn walk_test(w: &world::WorldData, g: &Collision, start: &Body) -> bool {
    let mut fails = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        if !ok { fails += 1; }
    };
    // Every scripted step also checks the invariant: feet never sink below the terrain.
    let sunk = std::cell::Cell::new(0f32);
    let run_f = |b: &mut Body, secs: f32, mx: f32, mz: f32, yaw: f32, flags: u32| -> (f32, f32) {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for _ in 0..(secs / DT) as usize {
            b.tick(g, mx, mz, yaw, flags);
            lo = lo.min(b.cur.y);
            hi = hi.max(b.cur.y);
            if let Some(t) = g.terrain(b.cur.x, b.cur.z) {
                sunk.set(sunk.get().max(t - b.cur.y));
            }
        }
        (lo, hi)
    };
    let run = |b: &mut Body, secs: f32, mx: f32, mz: f32, yaw: f32| run_f(b, secs, mx, mz, yaw, 0);
    let yaw_toward = |from: Vec3, to: Vec3| -> f32 { let d = to - from; (-d.x).atan2(-d.z) };

    // 1. Standing still.
    let mut b = Body::new(g, start.cur.x, start.cur.z);
    let y0 = b.cur.y;
    let (lo, hi) = run(&mut b, 3.0, 0.0, 0.0, 0.0);
    check(y0.is_finite() && hi - lo < 0.02 && (b.cur.y - y0).abs() < 0.02, format!("standing still at spawn keeps height {y0:.2} (range {:.3})", hi - lo));

    // 2. Walking around the village stays on the ground.
    let mut b = Body::new(g, start.cur.x, start.cur.z);
    let mut worst = 0f32;
    for k in 0..8 {
        for _ in 0..15 {
            b.tick(g, 0.0, 1.0, k as f32 * 0.8, FLAG_SPRINT);
            let floor = g.floor(b.cur.x, b.cur.y, b.cur.z);
            if b.cur.on_ground > 0.5 { worst = worst.max((b.cur.y - floor).abs()); }
        }
    }
    check(worst < 0.05, format!("walking 4 s around the village stays on the ground (worst gap {worst:.3} m)"));

    // 2b. You can leave the spawn point: sprint out along eight headings.
    let mut open = Vec::new();
    for k in 0..8 {
        let mut b = Body::new(g, start.cur.x, start.cur.z);
        b.set(Vec3::new(start.cur.x, start.cur.y, start.cur.z));
        let yaw = k as f32 * std::f32::consts::TAU / 8.0;
        run_f(&mut b, 4.0, 0.0, 1.0, yaw, FLAG_SPRINT);
        open.push(Vec3::new(b.cur.x - start.cur.x, 0.0, b.cur.z - start.cur.z).length());
    }
    let free = open.iter().filter(|d| **d > 8.0).count();
    check(free >= 3, format!("from spawn, {free} of 8 headings get more than 8 m in 4 s of sprinting (distances {:?})", open.iter().map(|d| d.round() as i32).collect::<Vec<_>>()));

    // 3. A house wall stops you.
    let is_house = |m: &str| m.contains("farmhouse") && !["fence", "stair", "lumber", "plank", "porch", "ramp", "wall", "roof", "door", "post"].iter().any(|k| m.contains(k));
    let house = w.placed.iter().filter(|p| is_house(&p.model)).max_by(|a, b| {
        let fa = (a.hi.x - a.lo.x) * (a.hi.y - a.lo.y);
        let fb = (b.hi.x - b.lo.x) * (b.hi.y - b.lo.y);
        fa.partial_cmp(&fb).unwrap()
    });
    match house {
        Some(h) => {
            let centre = h.m.transform_point3((h.lo + h.hi) * 0.5);
            let half = (h.hi - h.lo).truncate().min_element() * 0.5 * kiln_formats::UNIT_M;
            let half_max = (h.hi - h.lo).truncate().max_element() * 0.5 * kiln_formats::UNIT_M;
            // Approach from eight sides; at least one has a clear path up to the wall.
            let mut best: Option<(f32, f32, f32, Vec3, f32)> = None; // (moved, final distance, drift, where, yaw)
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                let dir = Vec3::new(a.cos(), 0.0, a.sin());
                let from = centre + dir * (half_max + 6.0);
                let Some(ground) = g.terrain(from.x, from.z) else { continue };
                let mut b = Body::new(g, from.x, from.z);
                b.set(Vec3::new(from.x, ground, from.z)); // on the ground, not on whatever is highest
                let start_pos = Vec3::new(from.x, 0.0, from.z);
                let yaw = yaw_toward(start_pos, Vec3::new(centre.x, 0.0, centre.z));
                run(&mut b, 6.0, 0.0, 1.0, yaw);
                let before = Vec3::new(b.cur.x, 0.0, b.cur.z);
                run(&mut b, 1.0, 0.0, 1.0, yaw);
                let drift = (Vec3::new(b.cur.x, 0.0, b.cur.z) - before).length();
                let moved = (before - start_pos).length();
                let d = Vec3::new(b.cur.x - centre.x, 0.0, b.cur.z - centre.z).length();
                if best.is_none_or(|bb| moved > bb.0) {
                    best = Some((moved, d, drift, Vec3::new(b.cur.x, b.cur.y, b.cur.z), yaw));
                }
            }
            let (moved, d, drift, at, ay) = best.unwrap_or((0.0, 0.0, 1.0, Vec3::ZERO, 0.0));
            // Held by a wall: a point half a metre further on gets pushed back.
            let ahead = at + Vec3::new(-ay.sin(), 0.0, -ay.cos()) * 0.5;
            let wall_ahead = g.collide(ahead.x, at.y, ahead.z, 0.4) != (ahead.x, ahead.z);
            let _ = half;
            check(moved > 3.0 && drift < 0.15 && wall_ahead, format!("walking up to {} from its clearest side: moves {moved:.1} m, stops against a wall (wall ahead: {wall_ahead}, {d:.1} m from its box centre, drift {drift:.2} m) at ({:.1}, {:.1}, {:.1}) yaw {:.0}", h.model, at.x, at.y, at.z, ay.to_degrees()));
        }
        None => check(false, "no farmhouse found to walk into".into()),
    }

    // 4 and 5. The bridge: on the deck you stay on it; under it you stay under.
    match w.placed.iter().find(|p| p.model.contains("bridge") && !p.model.contains("rope")) {
        Some(br) => {
            let centre = br.m.transform_point3((br.lo + br.hi) * 0.5);
            let ext = br.hi - br.lo;
            let long = if ext.x >= ext.y { Vec3::X } else { Vec3::Y };
            let along = br.m.transform_vector3(long).with_y(0.0).normalize();
            let surfaces = g.surfaces_at(centre.x, centre.z);
            let deck = surfaces.first().copied().unwrap_or(f32::NAN);
            let bed = surfaces.last().copied().unwrap_or(f32::NAN);
            println!("     {} at ({:.1}, {:.1}): surfaces {:?}", br.model, centre.x, centre.z, surfaces.iter().map(|s| (s * 10.0).round() / 10.0).collect::<Vec<_>>());
            let mut b = Body::new(g, centre.x, centre.z);
            b.set(Vec3::new(centre.x, deck, centre.z));
            let yaw = yaw_toward(Vec3::ZERO, along);
            let (lo, _) = run(&mut b, 2.0, 0.0, 1.0, yaw);
            check(lo > (deck + bed) * 0.5, format!("crossing the bridge deck stays on it, never dropping toward the riverbed (deck {deck:.1}, lowest {lo:.1}, bed {bed:.1})"));
            if deck - bed > 2.5 {
                let mut b = Body::new(g, centre.x, centre.z);
                b.set(Vec3::new(centre.x, bed, centre.z));
                let side = Vec3::new(-along.z, 0.0, along.x);
                let (_, hi) = run(&mut b, 2.0, 0.0, 1.0, yaw_toward(Vec3::ZERO, side));
                check(hi < deck - 1.5, format!("walking under the bridge stays under (bed {bed:.1}, highest {hi:.1}, deck {deck:.1})"));
            } else {
                println!("     (no room under this bridge to test)");
            }
        }
        None => check(false, "no bridge found".into()),
    }

    // 6. Jumping comes back down to the same ground.
    let mut b = Body::new(g, start.cur.x, start.cur.z);
    let y0 = b.cur.y;
    b.tick(g, 0.0, 0.0, 0.0, FLAG_JUMP);
    let (_, hi) = run(&mut b, 1.5, 0.0, 0.0, 0.0);
    check(hi - y0 > 0.6 && (b.cur.y - y0).abs() < 0.02, format!("a jump rises {:.2} m and lands where it started", hi - y0));

    // 6b. Stairs: walking at a staircase takes you up it.
    let stairs: Vec<&world::Placed> = w.placed.iter().filter(|p| p.model.contains("stair")).take(8).collect();
    let mut best_climb = (0f32, String::new(), Vec3::ZERO, 0f32);
    let mut climbed_ok = 0;
    for st in &stairs {
        let mut this_best = 0f32;
        let centre = st.m.transform_point3((st.lo + st.hi) * 0.5);
        let reach = (st.hi - st.lo).truncate().max_element() * 0.5 * kiln_formats::UNIT_M;
        // Approach along the staircase's own axes, the way a player walks up it.
        let lx = st.m.transform_vector3(Vec3::X).with_y(0.0).normalize();
        let ly = st.m.transform_vector3(Vec3::Y).with_y(0.0).normalize();
        let ext = (st.hi - st.lo) * kiln_formats::UNIT_M * 0.5;
        for (axis, half_len) in [(lx, ext.x), (-lx, ext.x), (ly, ext.y), (-ly, ext.y)] {
            let _ = reach;
            let from = centre - axis * (half_len + 1.0);
            let Some(ground) = g.terrain(from.x, from.z) else { continue };
            let mut b = Body::new(g, from.x, from.z);
            b.set(Vec3::new(from.x, ground.max(g.floor(from.x, ground, from.z)), from.z));
            let base = b.cur.y;
            let yaw = yaw_toward(Vec3::new(from.x, 0.0, from.z), Vec3::new(centre.x, 0.0, centre.z));
            let (_, hi) = run(&mut b, 5.0, 0.0, 1.0, yaw);
            this_best = this_best.max(hi - base);
            if hi - base > best_climb.0 {
                best_climb = (hi - base, format!("{} from ({:.1}, {:.1}) yaw {:.0}", st.model, from.x, from.z, yaw.to_degrees()), from, yaw);
            }
        }
        let c = st.m.transform_point3((st.lo + st.hi) * 0.5);
        if this_best >= 0.4 { climbed_ok += 1; }
        println!("     {} at ({:.1}, {:.1}, {:.1}), {:.1} m tall: best climb {this_best:.2} m", st.model, c.x, c.y, c.z, (st.hi.z - st.lo.z) * kiln_formats::UNIT_M);
    }
    check(best_climb.0 > 2.0 && climbed_ok * 4 >= stairs.len() * 3, format!("walking up staircases along their own axes: {climbed_ok} of {} climb at least 0.4 m, best {:.2} m ({})", stairs.len(), best_climb.0, best_climb.1));

    // 6c. Climbing the best staircase, the camera glides: per-frame eye moves stay small.
    {
        let (from, yaw) = (best_climb.2, best_climb.3);
        let mut b = Body::new(g, from.x, from.z);
        let ground = g.terrain(from.x, from.z).unwrap_or(b.cur.y);
        b.set(Vec3::new(from.x, ground.max(g.floor(from.x, ground, from.z)), from.z));
        let (mut feet_jump, mut eye_jump) = (0f32, 0f32);
        let (start_y, mut climb_frames) = (b.cur.y, 0usize);
        for _ in 0..(5.0 / DT) as usize {
            let before = b.cur.y;
            b.tick(g, 0.0, 1.0, yaw, 0);
            feet_jump = feet_jump.max((b.cur.y - before).abs());
            if b.cur.y - start_y < best_climb.0 - 0.05 { climb_frames += 1; }
            eye_jump = eye_jump.max((b.eye(1.0).y - b.eye(0.0).y).abs());
        }
        let steady = best_climb.0 / climb_frames.max(1) as f32;
        check(eye_jump < steady * 1.5 && eye_jump < feet_jump * 0.6, format!("climbing stairs the camera glides: biggest per-frame camera move {eye_jump:.3} m, steady climb {steady:.3} m per frame, feet jump {feet_jump:.3} m"));
    }

    // 7. Sprint 20 s at the nearest steep mountainside.
    let slope = |x: f32, z: f32| -> f32 {
        match (g.terrain(x + 1.0, z), g.terrain(x - 1.0, z), g.terrain(x, z + 1.0), g.terrain(x, z - 1.0)) {
            (Some(a), Some(b), Some(c), Some(d)) => (((a - b) / 2.0).powi(2) + ((c - d) / 2.0).powi(2)).sqrt(),
            _ => 0.0,
        }
    };
    let mut target = None;
    'search: for r in (20..150).step_by(5) {
        for k in 0..36 {
            let a = k as f32 / 36.0 * std::f32::consts::TAU;
            let (x, z) = (start.cur.x + a.cos() * r as f32, start.cur.z + a.sin() * r as f32);
            if slope(x, z) > 1.2 {
                target = Some(Vec3::new(x, 0.0, z));
                break 'search;
            }
        }
    }
    match target {
        Some(t) => {
            // Start on open ground 12 m short of the slope, on the side facing the village.
            let back = (Vec3::new(start.cur.x, 0.0, start.cur.z) - t).normalize_or(Vec3::X);
            let from = t + back * 12.0;
            let ground = g.terrain(from.x, from.z).unwrap_or(0.0);
            let mut b = Body::new(g, from.x, from.z);
            b.set(Vec3::new(from.x, ground, from.z));
            let base = ground;
            let mut climbed = 0f32;
            for _ in 0..20 {
                let yaw = yaw_toward(Vec3::new(b.cur.x, 0.0, b.cur.z), t);
                let (_, hi) = run_f(&mut b, 1.0, 0.0, 1.0, yaw, FLAG_SPRINT | FLAG_JUMP);
                climbed = climbed.max(hi - base);
            }
            let dist = Vec3::new(b.cur.x - t.x, 0.0, b.cur.z - t.z).length();
            check(b.cur.y.is_finite(), format!("20 s sprinting and jumping at the mountainside {:.0} m away: ends {dist:.0} m from the slope, highest {climbed:.1} m above where it started", (t - Vec3::new(start.cur.x, 0.0, start.cur.z)).length()));
        }
        None => check(false, "no steep slope found near spawn".into()),
    }

    check(sunk.get() < 0.05, format!("across every scripted step, feet never sank below the terrain (worst {:.3} m)", sunk.get()));

    println!("{}", if fails == 0 { "ALL PASS" } else { "SOME FAILED" });
    fails == 0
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

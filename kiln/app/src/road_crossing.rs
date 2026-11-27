//! The same recorded cobbled-road walk for the headless check and the game's render loop.
use std::fmt;
use std::path::Path;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use kiln_core::player::{step_player, Ground, PState};
use kiln_core::tune::DEFAULTS;

use crate::{collision::Collision, world, DT};

struct Waypoint {
    at: Vec2,
    land: f32,
    solid: f32,
}

// Reference heights from the full world loader on RoadChunk refs 024B82, 067573,
// 024B83, 067574, 067575 and 067576. The raised cobbles have their own collision.
const ROAD: [Waypoint; 6] = [
    Waypoint { at: Vec2::new(409.588, 416.060), land: -13.605, solid: -13.453 },
    Waypoint { at: Vec2::new(407.286, 412.733), land: -13.992, solid: -13.866 },
    Waypoint { at: Vec2::new(404.479, 411.119), land: -14.107, solid: -14.041 },
    Waypoint { at: Vec2::new(402.380, 407.915), land: -14.836, solid: -14.733 },
    Waypoint { at: Vec2::new(397.011, 407.576), land: -15.665, solid: -15.589 },
    Waypoint { at: Vec2::new(391.622, 405.482), land: -17.046, solid: -17.025 },
];
const NORTH: (i32, i32) = (6, -7);
const TOLERANCE: f32 = 0.02; // metres, well below the player's 0.45 m step
const MISSING_LAND: &str = "missing LAND under the player";

pub(crate) fn road_spawn() -> Vec3 {
    Vec3::new(ROAD[0].at.x, ROAD[0].solid, ROAD[0].at.y)
}

pub(crate) fn road_yaw() -> f32 {
    let first_leg = ROAD[1].at - ROAD[0].at;
    (-first_leg.x).atan2(-first_leg.y)
}

pub(crate) fn northern_view() -> crate::gpu::Camera {
    let end = &ROAD[ROAD.len() - 1];
    let heading = end.at - ROAD[ROAD.len() - 2].at;
    crate::gpu::Camera { pos: Vec3::new(end.at.x, end.solid + crate::EYE, end.at.y),
        yaw: (-heading.x).atan2(-heading.y), pitch: -0.09, fov_y: 70f32.to_radians() }
}

#[derive(Debug)]
struct Failure {
    tick: usize,
    cell: (i32, i32),
    at: Vec2,
    reason: String,
}

impl Failure {
    fn at(tick: usize, at: Vec2, reason: impl Into<String>) -> Self {
        let cell = world::terrain_cell(at.x, at.y);
        Self { tick, at, cell, reason: reason.into() }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tick {}, cell {:?}, X/Z ({:.3}, {:.3}): {}", self.tick, self.cell, self.at.x, self.at.y, self.reason)
    }
}

impl std::error::Error for Failure {}

struct Sample {
    yaw: f32,
    feet: Vec3,
    land: f32,
    solid: f32,
    water: f32,
}

fn start(ground: &Collision) -> Result<PState, Failure> {
    let at = ROAD[0].at;
    let land = ground.terrain(at.x, at.y).ok_or_else(|| Failure::at(0, at, MISSING_LAND))?;
    let y = ground.floor(at.x, land, at.y);
    Ok(PState { x: at.x, y, z: at.y, on_ground: 1.0, stamina: 100.0, max_stamina: 100.0, ..Default::default() })
}

fn observe(ground: &Collision, p: &PState, tick: usize) -> Result<Sample, Failure> {
    let at = Vec2::new(p.x, p.z);
    let fail = |reason| Failure::at(tick, at, reason);
    let land = ground.terrain(p.x, p.z).ok_or_else(|| fail(MISSING_LAND))?;
    let floor = ground.floor(p.x, p.y, p.z);
    let (solid, _) = ground.floor_normal(p.x, p.y, p.z)
        .ok_or_else(|| fail("no supporting collision triangle"))?;
    let feet = Vec3::new(p.x, p.y, p.z);
    if !feet.is_finite() || !land.is_finite() || !floor.is_finite() || !solid.is_finite() {
        return Err(fail("non-finite position or ground height"));
    }
    if p.on_ground < 0.5 || (p.y - floor).abs() > TOLERANCE || (p.y - solid).abs() > TOLERANCE {
        return Err(Failure::at(tick, at, format!("feet {:.3}, floor {floor:.3}, solid {solid:.3}, grounded {}", p.y, p.on_ground)));
    }
    let water = ground.water(p.x, p.z);
    if !water.is_finite() || (water - (-200.025)).abs() > TOLERANCE {
        return Err(Failure::at(tick, at, format!("water {water:.3} m, expected -200.025 m")));
    }
    Ok(Sample { yaw: p.yaw, feet, land, solid, water })
}

fn step(ground: &Collision, p: &mut PState, yaw: f32) {
    step_player(p, 0.0, 1.0, yaw, 0, 1.0, ground, &DEFAULTS, DT);
}

fn record(ground: &Collision) -> Result<Vec<Sample>, Failure> {
    let mut p = start(ground)?;
    let mut trace = vec![observe(ground, &p, 0)?];
    for waypoint in ROAD[1..].iter().chain(ROAD[..ROAD.len() - 1].iter().rev()) {
        let target = waypoint.at;
        let start_tick = trace.len();
        loop {
            let at = Vec2::new(p.x, p.z);
            let delta = target - at;
            if delta.length() < 0.15 { break; }
            if trace.len() - start_tick >= 240 {
                return Err(Failure::at(trace.len(), at, format!("did not reach waypoint {target:.3} within four seconds")));
            }
            step(ground, &mut p, (-delta.x).atan2(-delta.y));
            trace.push(observe(ground, &p, trace.len())?);
        }
    }
    Ok(trace)
}

// Replay the inputs recorded on the reference block. Steering again on the candidate
// could hide drift or a wrong collision response on the way back.
fn replay(ground: &Collision, reference: &[Sample]) -> Result<f32, Failure> {
    let mut p = start(ground)?;
    let mut worst: f32 = 0.0;
    for (tick, expected) in reference.iter().enumerate() {
        if tick > 0 { step(ground, &mut p, expected.yaw); }
        worst = worst.max(compare(ground, &p, tick, expected)?);
    }
    Ok(worst)
}

fn compare(ground: &Collision, p: &PState, tick: usize, expected: &Sample) -> Result<f32, Failure> {
    let got = observe(ground, p, tick)?;
    let error = got.feet.distance(expected.feet)
        .max((got.land - expected.land).abs())
        .max((got.solid - expected.solid).abs())
        .max((got.water - expected.water).abs());
    if error > TOLERANCE {
        return Err(Failure::at(tick, Vec2::new(p.x, p.z), format!(
            "difference {error:.3} m: feet {} vs {}, LAND {:.3} vs {:.3}, solid {:.3} vs {:.3}, water {:.3} vs {:.3}",
            got.feet, expected.feet, got.land, expected.land, got.solid, expected.solid, got.water, expected.water
        )));
    }
    Ok(error)
}

fn check_waypoints(ground: &Collision) -> Result<(), String> {
    for point in &ROAD {
        let at = point.at;
        let land = ground.terrain(at.x, at.y);
        let solid = ground.floor_normal(at.x, point.solid, at.y).map(|s| s.0);
        if !land.is_some_and(|h| (h - point.land).abs() <= TOLERANCE)
            || !solid.is_some_and(|h| (h - point.solid).abs() <= TOLERANCE)
        {
            return Err(format!("waypoint {at:.3}: LAND {land:?}, expected {:.3}; solid {solid:?}, expected {:.3}", point.land, point.solid));
        }
    }
    Ok(())
}

// Sample one millimetre into each cell, on the line the player actually walked.
fn check_seam(ground: &Collision, trace: &[Sample], tick: usize) -> Result<(), Failure> {
    let (a, b) = (trace[tick - 1].feet, trace[tick].feet);
    let edge = -NORTH.1 as f32 * 4096.0 * kiln_formats::UNIT_M;
    let at = a.lerp(b, (edge - a.z) / (b.z - a.z));
    let side = |z| {
        let point = Vec2::new(at.x, z);
        let land = ground.terrain(at.x, z).ok_or_else(|| Failure::at(tick, point, MISSING_LAND))?;
        let (solid, _) = ground.floor_normal(at.x, at.y, z)
            .ok_or_else(|| Failure::at(tick, point, "no collision triangle at the seam"))?;
        Ok::<_, Failure>((land, solid))
    };
    let (south_land, south_solid) = side(edge + 0.001)?;
    let (north_land, north_solid) = side(edge - 0.001)?;
    let land_gap = (north_land - south_land).abs();
    let solid_gap = (north_solid - south_solid).abs();
    if !(land_gap <= TOLERANCE && solid_gap <= TOLERANCE) {
        return Err(Failure::at(tick, Vec2::new(at.x, edge), format!("LAND seam {land_gap:.4} m, solid seam {solid_gap:.4} m")));
    }
    Ok(())
}

fn reference(files: &world::WorldFiles) -> Result<(Vec<Sample>, usize, usize), Box<dyn std::error::Error>> {
    let ground = files.load_collision(6, -8, 1)?;
    check_waypoints(&ground)?;
    let trace = record(&ground)?;
    let in_north = |s: &Sample| world::terrain_cell(s.feet.x, s.feet.z) == NORTH;
    let entry = trace.iter().position(in_north).filter(|&tick| tick > 0)
        .ok_or("reference walk never crossed into the northern cell")?;
    let back = trace.iter().rposition(in_north).unwrap() + 1;
    if back >= trace.len() { return Err("reference walk never crossed back".into()); }
    check_seam(&ground, &trace, entry)?;
    check_seam(&ground, &trace, back)?;
    Ok((trace, entry, back))
}

pub(crate) struct PresentTimes {
    pub redraw: Instant,
    pub acquire: Instant,
    pub acquired: Instant,
    pub rendered: Instant,
    pub end: Instant,
    /// Streamed tiles resident when the frame was drawn.
    pub tiles: usize,
}

struct Frame {
    number: usize,
    duration: Duration,
    tick_before: usize,
    tick_after: usize,
    blocked: usize,
    before_redraw: Duration,
    update: Duration,
    acquire: Duration,
    draw_submit: Duration,
    present: Duration,
    tiles: usize,
    scene_bytes: u64,
}

struct Integration {
    frame: usize,
    tick: usize,
    tile: (i32,i32),
    prepare: Duration,
    publish: Duration,
    upload: u64,
}

enum Recording {
    Cobbles(Vec<Sample>),
    Regional(Vec<crate::region_routes::Sample>),
    Trip(crate::road_trip::Recording),
}

impl Recording {
    fn len(&self) -> usize {
        match self { Self::Cobbles(v) => v.len(), Self::Regional(v) => v.len(), Self::Trip(r) => r.trace.len() }
    }

    fn pose(&self, tick: usize) -> (Vec3, f32) {
        match self {
            Self::Cobbles(v) => (v[tick].feet, v[tick].yaw),
            Self::Regional(v) => {
                let p = v[tick].p;
                (Vec3::new(p.x,p.y,p.z),p.yaw)
            }
            Self::Trip(r) => (r.trace[tick].feet(), r.trace[tick].yaw),
        }
    }

    fn flags(&self, tick: usize) -> u32 {
        match self { Self::Trip(r) => r.trace[tick].flags, _ => 0 }
    }

    fn validate(&self, ground: &Collision, p: &PState, tick: usize) -> Result<f32,String> {
        match self {
            Self::Cobbles(v) => compare(ground,p,tick,&v[tick]).map_err(|e| e.to_string()),
            Self::Regional(v) => v[tick].validate(ground,*p,tick),
            Self::Trip(r) => {
                let expected = &r.trace[tick];
                let got = crate::road_trip::observe(ground, *p, expected.yaw, expected.flags)
                    .ok_or_else(|| format!("tick {tick}: no streamed ground under the feet at {:?}", (p.x, p.z)))?;
                let error = expected.difference(&got);
                if error > crate::road_trip::LIMIT || !expected.state_matches(p) {
                    return Err(format!("tick {tick}: {error:.4} m from the direct load, expected {expected:?}, got {got:?}"));
                }
                Ok(error)
            }
        }
    }
}

/// Drive ordinary fixed ticks from the direct-load recording. Holding for streaming keeps
/// the same input pending, so a delayed frame cannot skip a contact or change the route.
pub(crate) struct RoadReplay {
    trace: Recording,
    incoming: (i32,i32),
    route: String,
    outbound: usize,
    returning: usize,
    tick: usize,
    worst: f32,
    static_baseline: bool,
    first_present: Option<Instant>,
    last_present: Option<Instant>,
    finish: Option<Instant>,
    last_tick: usize,
    presents: usize,
    peak_scene_bytes: u64,
    blocked: usize,
    frames: Vec<Frame>,
    integrations: Vec<Integration>,
}

impl RoadReplay {
    pub(crate) fn new(files: &world::WorldFiles) -> Result<Self, String> {
        let (trace, north, south) = reference(files).map_err(|e| e.to_string())?;
        Ok(Self::recorded(Recording::Cobbles(trace), north, south, (6,-6), "road".into()))
    }

    pub(crate) fn for_region(files: &world::WorldFiles, region: (i32,i32)) -> Result<((i32,i32),Self),String> {
        let trip = crate::region_routes::select(files,region)?;
        let (source, incoming) = trip.tiles();
        let label = format!("regional {} {region:?}", trip.mode);
        Ok((source,Self::recorded(Recording::Regional(trip.trace),trip.entry,trip.back,incoming,label)))
    }

    /// The whole road: three round trips from Riverwood's block to the meadery and back.
    /// The outbound crossing is the first step out of the starting block; the return is the
    /// first step back into it on the way home from the first trip.
    pub(crate) fn trip(files: &world::WorldFiles, start: crate::stream::Tile) -> Result<Self, String> {
        let t = Instant::now();
        let (lo, hi) = crate::road_trip::route_cells();
        let direct = files.load_collision_rect(lo, hi).map_err(|e| e.to_string())?;
        let rec = crate::road_trip::record(&direct)?;
        let inside = |s: &crate::road_trip::Sample| {
            let (x, y) = crate::road_trip::cell(s);
            (x - start.centre.0).abs() <= start.radius && (y - start.centre.1).abs() <= start.radius
        };
        let outbound = rec.trace.iter().position(|s| !inside(s)).ok_or("the road never leaves the starting block")?;
        let returning = outbound + rec.trace[outbound..].iter().position(inside).ok_or("the road never returns to the starting block")?;
        let first = crate::road_trip::cell(&rec.trace[outbound]);
        println!("kiln: recorded the whole road on a direct load in {:.2} s: {} ticks, {} cell crossings, leaving block {:?} at tick {outbound} into {first:?}",
            t.elapsed().as_secs_f64(), rec.trace.len() - 1, rec.crossings().len(), start.centre);
        Ok(Self::recorded(Recording::Trip(rec), outbound, returning, first, "whole road".into()))
    }

    pub(crate) fn whiterun(files: &world::WorldFiles) -> Result<Self, String> {
        // RoadChunk references 03AB2C, 03AB2D and 03AB2E below the city wall.
        let start = Vec2::new(317.56, 212.17);
        let bend = Vec2::new(305.76, 214.85);
        let west = Vec2::new(270.61, 204.84);
        let ground = files.load_collision_rect((2, -4), (7, -2)).map_err(|e| e.to_string())?;
        let trace = crate::region_routes::record_walk(&ground, start, &[bend, west, bend, start])
            .ok_or("unable to walk the Whiterun approach on its preloaded road")?;
        let across = |s: &crate::region_routes::Sample| world::terrain_cell(s.p.x, s.p.z).0 < 5;
        let entry = trace.iter().position(across).ok_or("Whiterun route missed the western tile")?;
        let back = trace.iter().rposition(across).unwrap() + 1;
        if back == trace.len() { return Err("Whiterun route did not return to its starting tile".into()); }
        Ok(Self::recorded(Recording::Regional(trace), entry, back, (3, -3), "Whiterun gate approach".into()))
    }

    fn recorded(trace: Recording, outbound: usize, returning: usize, incoming: (i32,i32), route: String) -> Self {
        Self { trace, incoming, route, outbound, returning, tick: 0, worst: 0.0, static_baseline: false, first_present: None, last_present: None,
            finish: None, last_tick: 0, presents: 0, peak_scene_bytes: 0, blocked: 0, frames: Vec::new(), integrations: Vec::new() }
    }

    pub(crate) fn spawn(&self) -> Vec3 { self.trace.pose(0).0 }
    pub(crate) fn heading(&self) -> f32 { self.trace.pose(1).1 }
    pub(crate) fn incoming_tile(&self) -> (i32,i32) { self.incoming }
    pub(crate) fn path(&self) -> impl Iterator<Item = Vec2> + '_ {
        (0..self.trace.len()).map(|tick| {
            let (feet, _) = self.trace.pose(tick);
            Vec2::new(feet.x, feet.z)
        })
    }
    pub(crate) fn capture_view(&self) -> crate::gpu::Camera {
        if matches!(self.trace, Recording::Cobbles(_)) { return northern_view(); }
        let (feet,yaw) = self.trace.pose(self.outbound + (self.returning - self.outbound) / 4);
        crate::gpu::Camera { pos:feet+Vec3::Y*crate::EYE, yaw, pitch:-0.09, fov_y:70f32.to_radians() }
    }

    pub(crate) fn static_baseline(&mut self) { self.static_baseline = true; }

    pub(crate) fn check_start(&self, ground: &Collision, p: &PState) -> Result<(), String> {
        self.trace.validate(ground,p,0)?;
        let entry = self.trace.pose(self.outbound).0;
        let loaded = ground.terrain(entry.x, entry.z).is_some();
        if loaded != self.static_baseline {
            return Err(format!("unexpected starting destination LAND: present={loaded}, static baseline={}", self.static_baseline));
        }
        Ok(())
    }

    /// The next recorded heading and movement flags (sprint), once the first frame is up.
    pub(crate) fn next_input(&self) -> Option<(f32, u32)> {
        self.first_present?;
        (self.tick + 1 < self.trace.len()).then(|| (self.trace.pose(self.tick + 1).1, self.trace.flags(self.tick + 1)))
    }

    pub(crate) fn blocked(&mut self) { self.blocked += 1; }

    pub(crate) fn integration(&mut self, tile: (i32,i32), prepare: Duration, publish: Duration, upload: u64) {
        self.integrations.push(Integration { frame: self.presents + 1, tick: self.tick, tile, prepare, publish, upload });
    }

    pub(crate) fn validate(&mut self, ground: &Collision, p: &PState) -> Result<(), String> {
        let tick = self.tick + 1;
        if tick >= self.trace.len() { return Err("extra tick after recorded route".into()); }
        let error = self.trace.validate(ground,p,tick)?;
        let cell = world::terrain_cell(p.x, p.z);
        let feet = self.trace.pose(tick).0;
        let wanted = world::terrain_cell(feet.x, feet.z);
        if cell != wanted { return Err(format!("tick {tick}: entered {cell:?}, expected {wanted:?}")); }
        if tick == self.outbound || tick == self.returning {
            if let Recording::Cobbles(trace) = &self.trace {
                check_seam(ground, trace, tick).map_err(|e| e.to_string())?;
                check_waypoints(ground)?;
            }
        }
        if let Recording::Trip(r) = &self.trace {
            let (before, now) = (&r.trace[tick - 1], &r.trace[tick]);
            if crate::road_trip::cell(before) != crate::road_trip::cell(now) {
                crate::road_trip::check_seam(ground, before.feet(), Vec3::new(p.x, p.y, p.z)).map_err(|e| format!("tick {tick}: {e}"))?;
            }
            if let Some(i) = now.waypoint {
                crate::road_trip::check_waypoint(ground, i as usize).map_err(|e| format!("tick {tick}: {e}"))?;
            }
        }
        self.worst = self.worst.max(error);
        self.tick = tick;
        Ok(())
    }

    /// The *unclamped* interval between consecutive successful presents includes surface waits,
    /// worker integration, simulation and drawing. Failed acquisitions keep the interval open.
    pub(crate) fn presented(&mut self, times: PresentTimes, scene_bytes: u64) -> bool {
        let now = times.end;
        self.peak_scene_bytes = self.peak_scene_bytes.max(scene_bytes);
        self.presents += 1;
        if let Some(before) = self.last_present.replace(now) {
            self.frames.push(Frame { number: self.presents, duration: now - before, tick_before: self.last_tick,
                tick_after: self.tick, blocked: std::mem::take(&mut self.blocked),
                before_redraw: times.redraw - before, update: times.acquire - times.redraw,
                acquire: times.acquired - times.acquire, draw_submit: times.rendered - times.acquired,
                present: times.end - times.rendered, tiles: times.tiles, scene_bytes });
        }
        self.last_tick = self.tick;
        let start = *self.first_present.get_or_insert(now);
        if self.tick + 1 == self.trace.len() {
            // Include queued GPU work and the stationary view after the return.
            return now - *self.finish.get_or_insert(now) >= Duration::from_secs(1);
        }
        // End a broken worker/gate case with a diagnostic instead of an endless scripted run.
        now - start >= Duration::from_secs(120) + Duration::from_secs_f64(self.trace.len() as f64 / 60.0)
    }

    pub(crate) fn report(&self) -> Result<(), String> {
        let ms = |t: Duration| t.as_secs_f64() * 1000.0;
        let blocked: usize = self.frames.iter().map(|f| f.blocked).sum();
        for event in &self.integrations {
            println!("road load: frame {}, after tick {}, tile {:?}, worker {:.2} ms, main-thread publish {:.2} ms",
                event.frame, event.tick, event.tile, ms(event.prepare), ms(event.publish));
            let mut elapsed = Duration::ZERO;
            let mut worst = Duration::ZERO;
            let mut transition = self.frames.iter().filter(|f| f.number >= event.frame);
            if let Some(first) = transition.next().filter(|f| f.number == event.frame) {
                for f in transition {
                    elapsed += f.duration;
                    worst = worst.max(f.duration);
                    if elapsed >= Duration::from_secs(1) { break; }
                }
                println!("  present interval {:.2} ms, worst through the next second {:.2} ms",
                    ms(first.duration), ms(worst.max(first.duration)));
            }
        }
        println!("kiln: peak tracked scene resources at present {:.1} MiB", self.peak_scene_bytes as f64 / 1048576.0);
        let times = |label: &str, frames: Vec<&Frame>| {
            let mut durations: Vec<_> = frames.iter().map(|f| f.duration).collect();
            durations.sort_unstable();
            let n = durations.len();
            if n == 0 {
                println!("road frames {label}: no samples");
                return;
            }
            let percentile = |p: usize| ms(durations[(p * n).div_ceil(100) - 1]);
            let over = durations.iter().filter(|&&d| d > Duration::from_micros(33300)).count();
            println!("road frames {label}: {n} present intervals, p50 {:.2} p95 {:.2} p99 {:.2} max {:.2} ms, over 33.3 ms {over}",
                percentile(50), percentile(95), percentile(99), ms(durations[n - 1]));
        };
        times("whole run incl. 1 s tail", self.frames.iter().collect());
        if let Recording::Trip(r) = &self.trace {
            let last = r.trace.len() - 1;
            let travel: Vec<&Frame> = self.frames.iter().filter(|f| f.tick_before < last).collect();
            let fast = travel.iter().filter(|f| f.duration <= Duration::from_micros(16700)).count();
            println!("road travel frames within 16.7 ms: {fast} of {} ({:.2}%)", travel.len(), 100.0 * fast as f64 / travel.len().max(1) as f64);
            let mut first = 0;
            // Per leg, so first and repeat visits can be compared at the same gait (legs 1 and 5 walk out).
            for (k, &end) in r.leg_ends.iter().enumerate() {
                let leg = crate::road_trip::TRIPS[k / 2][k % 2];
                let gait = match (leg.gait, leg.reversal) {
                    (crate::road_trip::Gait::Sprint, _) => "sprint",
                    (_, true) => "walk with a reversal",
                    _ => "walk",
                };
                let visit = if k / 2 == 0 { "first visit" } else { "repeat" };
                times(&format!("leg {} (trip {} {}, {gait}, {visit}, ticks {first}..={end})", k + 1, k / 2 + 1, if leg.outbound { "out" } else { "home" }),
                    self.frames.iter().filter(|f| f.tick_after >= first && f.tick_before <= end).collect());
                first = end + 1;
            }
            if let Ok(path) = std::env::var("KILN_FRAME_LOG") {
                let mut csv = String::from("frame,tick_before,tick_after,ms,before_redraw_ms,update_ms,acquire_ms,draw_submit_ms,present_ms,tiles,scene_mib,x,z\n");
                for f in &self.frames {
                    let feet = self.trace.pose(f.tick_after.min(last)).0;
                    csv += &format!("{},{},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{},{:.1},{:.2},{:.2}\n", f.number, f.tick_before, f.tick_after, ms(f.duration),
                        ms(f.before_redraw), ms(f.update), ms(f.acquire), ms(f.draw_submit), ms(f.present), f.tiles, f.scene_bytes as f64 / 1048576.0, feet.x, feet.z);
                }
                match std::fs::write(&path, csv) {
                    Ok(()) => println!("road frames written to {path}"),
                    Err(e) => println!("road frames: could not write {path}: {e}"),
                }
            }
            let crossings = r.crossings();
            let mut windows = std::collections::BTreeSet::new();
            for &t in &crossings {
                let (lo, hi) = (t.saturating_sub(30), t + 30);
                let window: Vec<&Frame> = self.frames.iter().filter(|f| f.tick_after >= lo && f.tick_before <= hi).collect();
                windows.extend(window.iter().map(|f| f.number));
                if let Some(worst) = window.iter().map(|f| f.duration).max().filter(|&d| d > Duration::from_micros(16700)) {
                    println!("road crossing at tick {t}, {:?} -> {:?}: worst present interval {:.2} ms",
                        crate::road_trip::cell(&r.trace[t - 1]), crate::road_trip::cell(&r.trace[t]), ms(worst));
                }
            }
            times(&format!("at {} cell crossings (ticks within 30 of each)", crossings.len()),
                self.frames.iter().filter(|f| windows.contains(&f.number)).collect());
            let mut by_tiles = std::collections::BTreeMap::<usize, Vec<&Frame>>::new();
            for f in &travel { by_tiles.entry(f.tiles).or_default().push(f); }
            for (tiles, frames) in by_tiles {
                times(&format!("with {tiles} streamed tiles resident"), frames);
            }
            let prepare: Duration = self.integrations.iter().map(|e| e.prepare).sum();
            let slowest = self.integrations.iter().map(|e| e.prepare).max().unwrap_or_default();
            let upload: u64 = self.integrations.iter().map(|e| e.upload).sum();
            let largest = self.integrations.iter().map(|e| e.upload).max().unwrap_or_default();
            println!("road worker: {} tiles published, CPU preparation {:.1} s in all, slowest {:.0} ms; uploads {:.0} MiB in all, largest {:.0} MiB",
                self.integrations.len(), prepare.as_secs_f64(), ms(slowest), upload as f64 / 1048576.0, largest as f64 / 1048576.0);
            if let Some((working, private, peak)) = crate::road_trip::process_memory() {
                println!("road process memory at finish: working set {:.0} MiB, private {:.0} MiB, peak working set {:.0} MiB",
                    working as f64 / 1048576.0, private as f64 / 1048576.0, peak as f64 / 1048576.0);
            }
        }
        let labels =if matches!(self.trace,Recording::Cobbles(_)) { ["north","south"] } else { ["outbound","return"] };
        for (label, tick) in [(labels[0], self.outbound), (labels[1], self.returning)] {
            let (lo, hi) = (tick.saturating_sub(30), tick + 30);
            times(&format!("{label} crossing tick {tick} (ticks {lo}..{hi})"),
                self.frames.iter().filter(|f| f.tick_after >= lo && f.tick_before <= hi).collect());
        }
        for frame in self.frames.iter().filter(|f| f.duration > Duration::from_micros(33300)) {
            let publish: Duration = self.integrations.iter().filter(|e| e.frame == frame.number).map(|e| e.publish).sum();
            let feet = self.trace.pose(frame.tick_after.min(self.trace.len() - 1)).0;
            println!("road frame {}: {:.2} ms, ticks {}..{}, blocked steps {}, CPU ms: before redraw {:.2}, update/stream {:.2} (publish {:.2}), surface acquire {:.2}, draw+submit {:.2}, present {:.2}; {} tiles, {:.0} MiB tracked, feet X/Z ({:.1}, {:.1})",
                frame.number, ms(frame.duration), frame.tick_before, frame.tick_after, frame.blocked,
                ms(frame.before_redraw), ms(frame.update), ms(publish), ms(frame.acquire), ms(frame.draw_submit), ms(frame.present),
                frame.tiles, frame.scene_bytes as f64 / 1048576.0, feet.x, feet.z);
        }
        if self.tick + 1 != self.trace.len() {
            return Err(format!("route stopped at tick {} of {}, {blocked} blocked steps", self.tick, self.trace.len() - 1));
        }
        if !self.static_baseline && !self.integrations.iter().any(|e| e.tile == self.incoming && e.tick < self.outbound && e.frame > 1) {
            return Err(format!("no timed load for tile {:?} before the outbound crossing on tick {}", self.incoming, self.outbound));
        }
        if blocked != 0 { return Err(format!("streaming held {blocked} movement steps on the recorded road")); }
        let landmarks = if matches!(self.trace,Recording::Cobbles(_)) { "six cobbles, both seams, " } else { "" };
        println!("PASS rendered {} round trip: {} fixed ticks, {landmarks}{} at {}, {} at {}, largest direct-load difference {:.4} m, {blocked} blocked steps",
            self.route, self.tick, labels[0], self.outbound, labels[1], self.returning, self.worst);
        Ok(())
    }
}

pub fn run(data: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let files = crate::modes::open_check_world(data);
    let (trace, north_entry, south_return) = reference(&files)?;
    let worst = {
        let ground = files.load_collision(6, -7, 1)?;
        check_waypoints(&ground)?;
        check_seam(&ground, &trace, north_entry)?;
        check_seam(&ground, &trace, south_return)?;
        replay(&ground, &trace)?
    };
    println!("PASS six road landmarks, terrain and cobble seams, and {} movement ticks: north at {north_entry}, south at {south_return}, largest overlap difference {worst:.4} m (limit {TOLERANCE} m)", trace.len() - 1);

    // A real truncated load ends at row -8. Even a rock or a road mesh extending
    // over the edge cannot stand in for the destination cell's missing terrain.
    match replay(&files.load_collision(6, -9, 1)?, &trace) {
        Err(e) if e.tick == north_entry && e.cell == NORTH && e.reason == MISSING_LAND => {
            println!("PASS withheld northern cell rejected at {e}");
            Ok(())
        }
        Err(e) => Err(format!("withheld cell should first fail on tick {north_entry} in {NORTH:?}; got {e}").into()),
        Ok(_) => Err("walk succeeded with the destination cell withheld".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads the installed Skyrim SE world and render assets"]
    fn road_collision_matches_full_scene() {
        let data = world::find_data_dir(None).expect("Skyrim SE Data directory");
        let reference = {
            let scene = world::load(&data, 6, -8, 1).unwrap();
            let ground = Collision::build(&scene);
            check_waypoints(&ground).unwrap();
            record(&ground).unwrap()
        };
        let files = world::WorldFiles::open(&data).unwrap();
        let ground = files.load_collision(6, -8, 1).unwrap();
        replay(&ground, &reference).unwrap();
    }
}

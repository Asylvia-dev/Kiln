//! The whole road: from Riverwood's bridge to Honningbrew Meadery's door and home, three times.
//! The route is recorded once on a direct collision load. The gate replays the same inputs
//! through the game's streaming worker and compares every tick with that load.
use crate::gpu::{tile, write_png, Camera, Gpu};
use crate::stream::{Stream, Tile};
use crate::{collision::Collision, world, Body, DT, EYE, FLAG_SPRINT};
use glam::{Vec2, Vec3};
use kiln_core::player::{Ground, PState};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(test)]
pub(crate) mod memory;

/// Streamed and direct ground must agree within 2 cm, well below the 0.45 m step.
pub(crate) const LIMIT: f32 = 0.02;
const CELL_M: f32 = 4096.0 * kiln_formats::UNIT_M;

pub(crate) struct Waypoint {
    pub at: Vec2,
    /// Expected LAND and supporting-surface heights, surveyed on the direct load.
    pub land: f32,
    pub solid: f32,
    pub what: &'static str,
}

const fn wp(x: f32, z: f32, land: f32, solid: f32, what: &'static str) -> Waypoint {
    Waypoint { at: Vec2::new(x, z), land, solid, what }
}

/// Riverwood to the meadery stairs. Form IDs name the installed `Skyrim.esm` placements: the
/// placed road surfaces (Road*), the cobbles (RoadChunk*), the bridge deck and the stairs.
/// "Painted road" points follow the centre of the `landscape\dirt02.dds` LAND paint where the
/// road has no placed surface.
pub(crate) const ROUTE: &[Waypoint] = &[
    wp(315.948, 638.439, -2.346, -1.939, "Riverwood, Road3Way 01CD88"),
    wp(328.897, 624.411, -1.654, -1.042, "RoadStraightLongRamp 01CD8B"),
    wp(348.745, 603.696, -2.479, -1.984, "RoadSCurveRamp 027009"),
    wp(359.886, 588.908, -2.857, -1.970, "RoadCurve90R 027008"),
    wp(357.650, 582.780, -1.741, -1.611, "bridge 022469, south-east end of the deck"),
    wp(346.940, 564.600, -6.039, 0.451, "bridge 022469, centre over the White River"),
    wp(336.230, 546.420, -1.911, -1.888, "bridge 022469, north-west end of the deck"),
    wp(335.103, 540.514, -2.400, -1.967, "RoadCurve90R 02700C at the crossroads"),
    wp(338.511, 531.396, -2.149, -1.889, "RoadStraight 02B8E4"),
    wp(352.246, 519.675, -1.730, -1.393, "RoadCurveLong45R 02B8E2"),
    wp(371.412, 512.055, -1.724, -1.474, "RoadStraight 02700D"),
    wp(386.812, 499.716, -2.202, -1.556, "RoadCurveLong45R 02B8E5"),
    wp(395.665, 478.826, -1.876, -1.265, "RoadStraight 02BAF4"),
    wp(399.132, 461.741, -2.086, -1.504, "RoadStraightDown 02BAF6"),
    wp(400.748, 449.244, -4.950, -4.305, "RoadStraightEnd 02C697"),
    wp(395.020, 438.910, -6.973, -6.973, "painted road"),
    wp(395.020, 429.770, -9.029, -8.886, "painted road"),
    wp(398.680, 426.110, -10.058, -9.713, "painted road"),
    wp(409.650, 429.770, -11.658, -11.131, "painted road"),
    wp(413.310, 426.110, -12.459, -12.410, "painted road"),
    wp(413.310, 420.620, -13.259, -13.128, "painted road"),
    wp(409.588, 416.060, -13.605, -13.453, "RoadChunk 024B82"),
    wp(407.286, 412.733, -13.992, -13.866, "RoadChunk 067573"),
    wp(404.479, 411.119, -14.107, -14.041, "RoadChunk 024B83"),
    wp(402.380, 407.915, -14.836, -14.733, "RoadChunk 067574"),
    wp(397.011, 407.576, -15.665, -15.589, "RoadChunk 067575"),
    wp(391.622, 405.482, -17.046, -17.025, "RoadChunk 067576"),
    wp(385.034, 405.615, -18.241, -18.138, "RoadChunk 067577"),
    wp(379.350, 404.024, -19.072, -19.002, "RoadChunk 067578"),
    wp(374.470, 404.853, -19.628, -19.597, "RoadChunk 067579"),
    wp(369.805, 402.516, -20.492, -20.468, "RoadChunk 067585"),
    wp(368.831, 398.405, -21.438, -21.384, "RoadChunk 067598"),
    wp(363.222, 394.109, -23.558, -22.957, "RoadCurve90R 067572"),
    wp(361.956, 385.840, -25.162, -25.110, "RoadChunk 067605"),
    wp(365.157, 381.948, -25.654, -25.577, "RoadChunk 067622"),
    wp(366.012, 377.252, -26.206, -26.108, "RoadChunk 067623"),
    wp(378.125, 365.276, -28.353, -28.108, "RoadStraightLong 067571"),
    wp(389.210, 351.384, -30.441, -30.264, "RoadChunk 067624"),
    wp(401.360, 340.050, -33.328, -33.057, "RoadStraightLong 067570"),
    wp(412.484, 329.238, -36.588, -36.458, "RoadChunk 067626"),
    wp(417.028, 326.897, -37.963, -37.876, "RoadChunk 067625"),
    wp(423.279, 321.328, -40.313, -40.281, "RoadChunk 03AB38"),
    wp(437.516, 316.994, -44.108, -43.852, "RoadStraightLong 067CA1"),
    wp(451.908, 309.452, -47.808, -47.666, "RoadChunk 03AB1A"),
    wp(458.685, 305.953, -49.360, -49.301, "RoadChunk 03AB19"),
    wp(464.467, 299.282, -51.824, -51.267, "RoadStraightEnd 03AB17"),
    wp(477.242, 289.186, -54.363, -53.939, "RoadCurveLong45R 03AAFB"),
    wp(488.112, 270.529, -58.399, -57.953, "RoadStraight 03AAFC"),
    wp(489.935, 260.349, -60.288, -59.815, "RoadStraightEnd 03AAFF"),
    wp(487.895, 242.227, -62.621, -62.295, "Road3Way 03AAE9 by signpost 0D99F3"),
    wp(467.372, 239.579, -63.386, -62.941, "RoadSCurveR 03AB0A"),
    wp(440.019, 237.662, -63.854, -63.517, "RoadStraightLong 03AB0D"),
    wp(442.400, 243.790, -62.749, -62.749, "meadery path between signposts 0BFB0C and 0BFB12"),
    wp(441.911, 253.043, -62.325, -62.325, "meadery yard at map marker 038593"),
    wp(439.976, 257.845, -62.018, -62.018, "dirt stairs 07CE46 at the meadery door 03CF65"),
];

/// The direct load covers every cell the route crosses plus a one-cell ring, so a placement
/// whose geometry reaches the road from a neighbouring cell is present.
pub(crate) fn route_cells() -> ((i32, i32), (i32, i32)) {
    let mut lo = (i32::MAX, i32::MAX);
    let mut hi = (i32::MIN, i32::MIN);
    for w in ROUTE {
        let c = world::terrain_cell(w.at.x, w.at.y);
        lo = (lo.0.min(c.0 - 1), lo.1.min(c.1 - 1));
        hi = (hi.0.max(c.0 + 1), hi.1.max(c.1 + 1));
    }
    (lo, hi)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Gait {
    Walk,
    /// Shift held while stamina lasts, released when spent and pressed again when full.
    Sprint,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Leg {
    pub outbound: bool,
    pub gait: Gait,
    /// Turn back across the first tile seam on the way, then carry on.
    pub reversal: bool,
}

/// Round trip 1 warms up. Trip 2 sprints both ways. Trip 3 reverses across a seam, then sprints home.
pub(crate) const TRIPS: [[Leg; 2]; 3] = [
    [Leg { outbound: true, gait: Gait::Walk, reversal: false }, Leg { outbound: false, gait: Gait::Walk, reversal: false }],
    [Leg { outbound: true, gait: Gait::Sprint, reversal: false }, Leg { outbound: false, gait: Gait::Sprint, reversal: false }],
    [Leg { outbound: true, gait: Gait::Walk, reversal: true }, Leg { outbound: false, gait: Gait::Sprint, reversal: false }],
];

/// The first tile seam north of the starting block: the row-(-8)/(-7) cell edge at Z 409.6 m.
const REVERSAL_EDGE_Z: f32 = 7.0 * CELL_M;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub p: PState,
    /// The input that produced this state.
    pub yaw: f32,
    pub flags: u32,
    pub land: f32,
    pub floor: f32,
    pub water: f32,
    pub support: Option<f32>,
    /// The route index this tick passed, if any.
    pub waypoint: Option<u16>,
}

pub(crate) fn observe(ground: &Collision, p: PState, yaw: f32, flags: u32) -> Option<Sample> {
    let land = ground.terrain(p.x, p.z)?;
    let floor = ground.floor(p.x, p.y, p.z);
    let water = ground.water(p.x, p.z);
    let support = ground.floor_normal(p.x, p.y, p.z).map(|(h, _)| h);
    let finite = land.is_finite() && floor.is_finite() && p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    finite.then_some(Sample { p, yaw, flags, land, floor, water, support, waypoint: None })
}

impl Sample {
    pub(crate) fn feet(&self) -> Vec3 {
        Vec3::new(self.p.x, self.p.y, self.p.z)
    }

    /// Largest difference between two observations of the same tick, in metres.
    pub(crate) fn difference(&self, other: &Sample) -> f32 {
        let support = match (self.support, other.support) {
            (Some(a), Some(b)) => (a - b).abs(),
            (None, None) => 0.0,
            _ => f32::INFINITY,
        };
        let water = if self.water == other.water { 0.0 } else { (self.water - other.water).abs() };
        self.feet().distance(other.feet())
            .max((self.land - other.land).abs())
            .max((self.floor - other.floor).abs())
            .max(water)
            .max(support)
    }

    /// Movement state that a contact change would disturb: velocity, grounding and stamina.
    pub(crate) fn state_matches(&self, p: &PState) -> bool {
        let v = |p: &PState| Vec3::new(p.vx, p.vy, p.vz);
        v(&self.p).distance(v(p)) <= LIMIT && self.p.on_ground == p.on_ground && (self.p.stamina - p.stamina).abs() <= 1e-3
    }
}

/// One recorded trip set: every tick's input and expected state, plus where each leg ends.
pub(crate) struct Recording {
    pub trace: Vec<Sample>,
    /// Tick at which each leg ends (the last tick of the leg).
    pub leg_ends: Vec<usize>,
}

impl Recording {
    /// Ticks where the feet change cell. Each entry is the first tick in the new cell.
    pub(crate) fn crossings(&self) -> Vec<usize> {
        (1..self.trace.len())
            .filter(|&t| cell(&self.trace[t - 1]) != cell(&self.trace[t]))
            .collect()
    }
}

/// On the ground and within 2 cm of the supporting surface under the feet.
pub(crate) fn grounded(s: &Sample) -> bool {
    s.p.on_ground > 0.5 && s.support.is_some_and(|h| (s.p.y - h).abs() <= LIMIT)
}

pub(crate) fn cell(s: &Sample) -> (i32, i32) {
    world::terrain_cell(s.p.x, s.p.z)
}

pub(crate) fn body_at(ground: &Collision, p: PState) -> Body {
    let mut b = Body::at(ground, p.x, p.y, p.z);
    b.cur = p;
    b.prev = p;
    b.streaming = true;
    b
}

fn start_state(ground: &Collision) -> Result<PState, String> {
    let at = ROUTE[0].at;
    let land = ground.terrain(at.x, at.y).ok_or("no LAND at the Riverwood start")?;
    let y = ground.floor(at.x, land + 0.45, at.y);
    Ok(PState { x: at.x, y, z: at.y, on_ground: 1.0, stamina: 100.0, max_stamina: 100.0, ..Default::default() })
}

/// Walk all three round trips on one ground, steering at each waypoint in turn.
/// A waypoint counts as reached when the feet pass the plane through it, perpendicular
/// to the leg arriving there, so a 16 cm sprint step cannot circle it.
pub(crate) fn record(ground: &Collision) -> Result<Recording, String> {
    let p = start_state(ground)?;
    let mut b = body_at(ground, p);
    let mut trace = vec![observe(ground, b.cur, 0.0, 0).ok_or("no ground at the start")?];
    trace[0].waypoint = Some(0);
    let mut leg_ends = Vec::new();
    let mut sprinting = false;
    let trips = TRIPS.iter();
    #[cfg(test)]
    let trips = trips.chain(std::iter::repeat_n(&TRIPS[2], memory::extra_trips()));
    for (trip, legs) in trips.enumerate() {
        for leg in legs {
            let order: Vec<usize> = if leg.outbound { (1..ROUTE.len()).collect() } else { (0..ROUTE.len() - 1).rev().collect() };
            let mut reversal: Option<usize> = None;
            let mut reversed = !leg.reversal;
            for (k, &i) in order.iter().enumerate() {
                let target = ROUTE[i].at;
                let from = if k == 0 { Vec2::new(b.cur.x, b.cur.z) } else { ROUTE[order[k - 1]].at };
                let normal = (target - from).normalize_or_zero();
                let leg_start = trace.len();
                let mut best = f32::INFINITY;
                let mut best_tick = leg_start;
                loop {
                    let at = Vec2::new(b.cur.x, b.cur.z);
                    let to = target - at;
                    if to.dot(normal) <= 0.0 || to.length() < 0.05 { break; }
                    if to.length() < best - 0.25 { best = to.length(); best_tick = trace.len(); }
                    if trace.len() - best_tick > 360 {
                        return Err(format!("trip {} {}: stalled {:.2} m from waypoint {i} ({}) at X/Z ({:.3}, {:.3}), tick {}",
                            trip + 1, if leg.outbound { "out" } else { "back" }, to.length(), ROUTE[i].what, at.x, at.y, trace.len()));
                    }
                    let mut yaw = (-to.x).atan2(-to.y);
                    // Quick reversal: 20 ticks past the seam, turn round for a second, then resume.
                    if !reversed {
                        let tick = trace.len();
                        match reversal {
                            None if b.cur.z < REVERSAL_EDGE_Z => reversal = Some(tick),
                            Some(t0) if tick - t0 >= 20 && tick - t0 < 80 => yaw += std::f32::consts::PI,
                            Some(t0) if tick - t0 >= 80 => reversed = true,
                            _ => {}
                        }
                    }
                    if leg.gait == Gait::Sprint {
                        if b.cur.stamina <= 1.0 { sprinting = false; }
                        if b.cur.stamina >= b.cur.max_stamina { sprinting = true; }
                    } else {
                        sprinting = false;
                    }
                    let flags = if sprinting { FLAG_SPRINT } else { 0 };
                    if !b.tick(ground, 0.0, 1.0, yaw, flags) {
                        return Err(format!("left LAND at tick {} near waypoint {i} ({})", trace.len(), ROUTE[i].what));
                    }
                    let s = observe(ground, b.cur, yaw, flags)
                        .ok_or_else(|| format!("lost ground at tick {} near waypoint {i}", trace.len()))?;
                    trace.push(s);
                }
                let tick = trace.len() - 1;
                if let Some(last) = trace.last_mut() {
                    last.waypoint = Some(i as u16);
                    if std::env::var_os("KILN_TRIP_TRACE").is_some() {
                        println!("trip {} {} waypoint {i} ({}) at tick {}, feet {:.3}, stamina {:.0}", trip + 1,
                            if leg.outbound { "out" } else { "back" }, ROUTE[i].what, tick, last.feet(), last.p.stamina);
                    }
                }
            }
            if !reversed { return Err(format!("trip {}: the reversal never crossed its seam", trip + 1)); }
            leg_ends.push(trace.len() - 1);
        }
    }
    Ok(Recording { trace, leg_ends })
}

/// One waypoint's LAND and supporting surface against the surveyed heights.
pub(crate) fn check_waypoint(ground: &Collision, i: usize) -> Result<(), String> {
    let w = &ROUTE[i];
    let land = ground.terrain(w.at.x, w.at.y);
    let solid = ground.floor_normal(w.at.x, w.solid, w.at.y).map(|s| s.0);
    if !land.is_some_and(|h| (h - w.land).abs() <= LIMIT) || !solid.is_some_and(|h| (h - w.solid).abs() <= LIMIT) {
        return Err(format!("waypoint {i} ({}) at X/Z ({:.3}, {:.3}): LAND {land:?}, expected {:.3}; solid {solid:?}, expected {:.3}",
            w.what, w.at.x, w.at.y, w.land, w.solid));
    }
    Ok(())
}

/// One side of a cell edge: LAND and the supporting surface 1 mm from the edge.
pub(crate) type SeamSide = (f32, Option<f32>);

/// Probe both sides of each cell edge the step a→b crossed, one millimetre out, on the line walked.
/// Returns the probes so a second ground can be compared with the first.
pub(crate) fn check_seam(ground: &Collision, a: Vec3, b: Vec3) -> Result<Vec<(SeamSide, SeamSide)>, String> {
    let (ca, cb) = (world::terrain_cell(a.x, a.z), world::terrain_cell(b.x, b.z));
    let mut probes = Vec::new();
    if ca.0 != cb.0 {
        let edge = ca.0.max(cb.0) as f32 * CELL_M;
        let t = (edge - a.x) / (b.x - a.x);
        let at = a.lerp(b, t);
        probes.push((Vec3::new(edge - 0.001, at.y, at.z), Vec3::new(edge + 0.001, at.y, at.z)));
    }
    if ca.1 != cb.1 {
        // Cell row y spans Z from -(y+1)·cell to -y·cell.
        let edge = -(ca.1.max(cb.1) as f32) * CELL_M;
        let t = (edge - a.z) / (b.z - a.z);
        let at = a.lerp(b, t);
        probes.push((Vec3::new(at.x, at.y, edge - 0.001), Vec3::new(at.x, at.y, edge + 0.001)));
    }
    let mut out = Vec::new();
    for (p, q) in probes {
        let side = |v: Vec3| -> Result<SeamSide, String> {
            let land = ground.terrain(v.x, v.z).ok_or_else(|| format!("no LAND at the seam, X/Z ({:.3}, {:.3})", v.x, v.z))?;
            Ok((land, ground.floor_normal(v.x, v.y, v.z).map(|s| s.0)))
        };
        let (la, sa) = side(p)?;
        let (lb, sb) = side(q)?;
        if (la - lb).abs() > LIMIT || gap(sa, sb) > LIMIT {
            return Err(format!("seam {ca:?}->{cb:?} at X/Z ({:.3}, {:.3}): LAND {la:.4}/{lb:.4}, solid {sa:?}/{sb:?}", p.x, p.z));
        }
        out.push(((la, sa), (lb, sb)));
    }
    Ok(out)
}

fn gap(a: Option<f32>, b: Option<f32>) -> f32 {
    match (a, b) { (Some(x), Some(y)) => (x - y).abs(), (None, None) => 0.0, _ => f32::INFINITY }
}

/// The largest difference between the same seam probed on two grounds.
pub(crate) fn seam_difference(a: &[(SeamSide, SeamSide)], b: &[(SeamSide, SeamSide)]) -> f32 {
    if a.len() != b.len() { return f32::INFINITY; }
    a.iter().zip(b).map(|(x, y)| {
        let side = |p: SeamSide, q: SeamSide| (p.0 - q.0).abs().max(gap(p.1, q.1));
        side(x.0, y.0).max(side(x.1, y.1))
    }).fold(0.0, f32::max)
}

/// Process memory from the OS: (working set, private commit, peak working set) in bytes.
#[cfg(windows)]
pub(crate) fn process_memory() -> Option<(u64, u64, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        private: usize,
        peak_private: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
    // SAFETY: the pseudo-handle needs no closing, and the struct matches PROCESS_MEMORY_COUNTERS.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (ok != 0).then_some((c.working_set as u64, c.private as u64, c.peak_working_set as u64))
}

#[cfg(not(windows))]
pub(crate) fn process_memory() -> Option<(u64, u64, u64)> {
    None
}

const MIB: f64 = 1048576.0;

/// Normal play's first block around Riverwood.
pub(crate) const START: Tile = Tile { centre: (5, -11), radius: 3 };

pub(crate) fn offscreen_gpu() -> Result<Gpu, String> {
    let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    })).ok_or("no offscreen GPU adapter")?;
    #[cfg(test)]
    memory::backend(adapter.get_info().backend);
    Ok(Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb))
}

/// The recorded road replayed through the game's streaming worker on an offscreen GPU, from
/// normal play's Riverwood block. Before each tick the worker gets every tile it wants at
/// that position, and the fade clock follows simulated time, so a run does not depend on how
/// fast this machine is. Whether the worker keeps up in real time is the window bench's job.
pub(crate) struct Replayer {
    pub rec: Recording,
    direct_seams: BTreeMap<usize, Vec<(SeamSide, SeamSide)>>,
    pub gpu: Gpu,
    pub ground: Collision,
    pub stream: Stream,
    pub body: Body,
    clock: f32,
    /// (tick, tile, worker preparation time) for every published tile.
    pub loads: Vec<(usize, Tile, Duration)>,
    pub worst: f32,
    pub worst_seam: f32,
}

impl Replayer {
    pub(crate) fn new(files: world::WorldFiles) -> Result<Self, String> {
        let (lo, hi) = route_cells();
        let direct = files.load_collision_rect(lo, hi).map_err(|e| e.to_string())?;
        for i in 0..ROUTE.len() {
            check_waypoint(&direct, i).map_err(|e| format!("direct load: {e}"))?;
        }
        let rec = record(&direct)?;
        let mut direct_seams = BTreeMap::new();
        for t in rec.crossings() {
            let seam = check_seam(&direct, rec.trace[t - 1].feet(), rec.trace[t].feet()).map_err(|e| format!("direct load, tick {t}: {e}"))?;
            direct_seams.insert(t, seam);
        }
        // At every crossing and waypoint pass, grounded feet stand within 2 cm of their support.
        // A downhill step can lift them for a tick; then they must be above the floor by less
        // than the 0.45 m step, never under it.
        let (mut airborne, mut checked) = (0, 0);
        for (t, s) in rec.trace.iter().enumerate() {
            if s.waypoint.is_none() && !direct_seams.contains_key(&t) { continue; }
            checked += 1;
            if grounded(s) { continue; }
            let lift = s.p.y - s.floor;
            if s.p.on_ground > 0.5 || !(-LIMIT..=kiln_core::player::STEP).contains(&lift) {
                return Err(format!("tick {t}: feet {:.3}, support {:?}, floor {:.3}, grounded {}", s.p.y, s.support, s.floor, s.p.on_ground));
            }
            airborne += 1;
        }
        println!("road trip: {} waypoints, {} ticks, {} cell crossings; feet on their support at {} of {checked} crossings and waypoint passes, the rest lifted by a downhill step; legs end at {:?}; direct load {lo:?}..{hi:?}, {} triangles",
            ROUTE.len(), rec.trace.len() - 1, direct_seams.len(), checked - airborne, rec.leg_ends, direct.triangle_count());
        drop(direct);
        let mut gpu = offscreen_gpu()?;
        let mut uploader = gpu.stream_uploader();
        let scene = files.load_start(START.centre.0, START.centre.1, START.radius).map_err(|e| e.to_string())?;
        gpu.set_chunk(START.centre, uploader.prepare(&scene));
        let ground = Collision::build(&scene);
        drop(scene);
        let stream = Stream::new(files, uploader, START);
        let body = body_at(&ground, rec.trace[0].p);
        let mut r = Self { rec, direct_seams, gpu, ground, stream, body, clock: 0.0, loads: Vec::new(), worst: 0.0, worst_seam: 0.0 };
        r.pump(crate::stream::spawn_velocity(r.rec.trace[1].yaw), 0)?;
        Ok(r)
    }

    fn pump(&mut self, velocity: Vec2, tick: usize) -> Result<(), String> {
        let pos = Vec2::new(self.body.cur.x, self.body.cur.z);
        self.gpu.set_transition_time(self.clock);
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            if let Some(p) = self.stream.update(&mut self.gpu, &mut self.ground, pos, velocity)? {
                self.loads.push((tick, p.tile, p.prepare));
            }
            if !self.stream.loading() { return Ok(()); }
            if Instant::now() > deadline { return Err("the exterior worker took over 180 s".into()); }
            self.gpu.device.poll(wgpu::Maintain::Poll);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Advance one recorded tick and compare it with the direct load.
    pub(crate) fn step(&mut self, tick: usize) -> Result<(), String> {
        let expected = self.rec.trace[tick];
        let fail = |why: String| format!("tick {tick}, cell {:?}, X/Z ({:.3}, {:.3}): {why}", cell(&expected), expected.p.x, expected.p.z);
        self.clock += DT;
        self.pump(Vec2::new(self.body.cur.vx, self.body.cur.vz), tick).map_err(fail)?;
        if !self.body.tick(&self.ground, 0.0, 1.0, expected.yaw, expected.flags) {
            return Err(fail("held: no LAND under the next step after the worker finished".into()));
        }
        let got = observe(&self.ground, self.body.cur, expected.yaw, expected.flags)
            .ok_or_else(|| fail("no streamed ground under the feet".into()))?;
        let error = expected.difference(&got);
        if error > LIMIT || !expected.state_matches(&self.body.cur) {
            return Err(fail(format!("streamed vs direct {error:.4} m: expected {expected:?}, got {got:?}")));
        }
        self.worst = self.worst.max(error);
        if let Some(direct) = self.direct_seams.get(&tick) {
            let seam = check_seam(&self.ground, self.rec.trace[tick - 1].feet(), got.feet()).map_err(fail)?;
            let d = seam_difference(&seam, direct);
            if d > LIMIT { return Err(fail(format!("seam differs from the direct load by {d:.4} m: {seam:?} vs {direct:?}"))); }
            self.worst_seam = self.worst_seam.max(d);
        }
        if let Some(i) = expected.waypoint {
            check_waypoint(&self.ground, i as usize).map_err(fail)?;
        }
        Ok(())
    }

    /// Stand still until loads and fades finish, the worker has dropped retired tiles and the
    /// device is idle.
    pub(crate) fn settle(&mut self, tick: usize) -> Result<(), String> {
        for _ in 0..600 {
            self.clock += 0.1;
            self.pump(Vec2::ZERO, tick)?;
            if self.stream.settled() { break; }
        }
        if !self.stream.settled() { return Err(format!("tick {tick}: residency never settled at the stop")); }
        self.stream.wait_for_retire()?;
        self.gpu.device.poll(wgpu::Maintain::Wait);
        Ok(())
    }
}

/// Dragonsreach, WRCastleMainBuilding01LOD ref 05D2BE.
const CASTLE: Vec2 = Vec2::new(404.52, -24.78);

/// 8×8 pixel blocks whose mean RGB differs by over six display levels, as the Whiterun check
/// counts them. Returns the percentage per horizontal band (upper half, lower half, whole frame)
/// and the mask of changed blocks.
fn changed_blocks(a: &[u8], b: &[u8], w: u32, h: u32) -> ([f32; 3], Vec<bool>) {
    let (bw, bh) = (w / 8, h / 8);
    let mut mask = vec![false; (bw * bh) as usize];
    let mut count = [0u32; 3];
    for by in 0..bh {
        for bx in 0..bw {
            let mut delta = [0i32; 3];
            for y in by * 8..by * 8 + 8 {
                for x in bx * 8..bx * 8 + 8 {
                    let i = ((y * w + x) * 4) as usize;
                    for c in 0..3 { delta[c] += i32::from(a[i + c]) - i32::from(b[i + c]); }
                }
            }
            let changed = delta.iter().map(|v| v.abs()).sum::<i32>() > 6 * 64 * 3;
            mask[(by * bw + bx) as usize] = changed;
            if changed {
                count[if by < bh / 2 { 0 } else { 1 }] += 1;
                count[2] += 1;
            }
        }
    }
    let half = (bw * (bh / 2)) as f32;
    let all = (bw * bh) as f32;
    ([100.0 * count[0] as f32 / half, 100.0 * count[1] as f32 / (all - half), 100.0 * count[2] as f32 / all], mask)
}

/// The direct frame dimmed, with every changed block tinted red.
fn difference_image(direct: &[u8], mask: &[bool], w: u32, h: u32) -> Vec<u8> {
    let mut out = direct.to_vec();
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let changed = mask.get(((y / 8) * (w / 8) + x / 8) as usize).copied().unwrap_or(false) && x < w / 8 * 8 && y < h / 8 * 8;
            let grey = (u32::from(out[i]) + u32::from(out[i + 1]) + u32::from(out[i + 2])) / 6;
            if changed {
                out[i] = (128 + grey).min(255) as u8;
                out[i + 1] = (grey / 2) as u8;
                out[i + 2] = (grey / 2) as u8;
            } else {
                for c in 0..3 { out[i + c] = grey as u8; }
            }
        }
    }
    out
}

/// Walk the first two round trips through the streaming worker, photograph the Whiterun
/// skyline from the meadery path, and the White River from the bridge on each way home (the
/// first return and a repeat return reload Riverwood at different texture budgets), then
/// photograph the same cameras after a fresh launch at each place. Writes one image: rows
/// are the views; columns are walked, fresh launch and the blocks that differ.
pub(crate) fn views(data: &Path, out: &Path, (w, h): (u32, u32)) -> Result<(), Box<dyn std::error::Error>> {
    let mut r = Replayer::new(crate::modes::open_check_world(data))?;
    let first_out = r.rec.leg_ends[0];
    let pass = |r: &Replayer, wp: u16, range: std::ops::RangeInclusive<usize>| {
        range.clone().find(|&t| r.rec.trace[t].waypoint == Some(wp)).ok_or(format!("waypoint {wp} not passed in ticks {range:?}"))
    };
    let skyline = pass(&r, 52, 1..=first_out)?;
    let river = pass(&r, 5, first_out + 1..=r.rec.leg_ends[1])?;
    let river_again = pass(&r, 5, r.rec.leg_ends[2] + 1..=r.rec.leg_ends[3])?;
    // Look along the White River, square to the bridge deck (deck axis X/Z 0.51, 0.86).
    let downstream = Vec2::new(0.8616, -0.5075);
    let river_camera = move |feet: Vec3| Camera { pos: feet + EYE * Vec3::Y, yaw: (-downstream.x).atan2(-downstream.y), pitch: -0.04, fov_y: 70f32.to_radians() };
    let cameras = [
        ("Whiterun skyline from the meadery path", skyline, Box::new(|feet: Vec3| {
            let d = Vec2::new(feet.x, feet.z) - CASTLE;
            Camera { pos: feet + EYE * Vec3::Y, yaw: d.x.atan2(d.y), pitch: 0.03, fov_y: 70f32.to_radians() }
        }) as Box<dyn Fn(Vec3) -> Camera>),
        ("White River from the bridge, walking home", river, Box::new(river_camera)),
        ("White River from the bridge, after the sprint trip", river_again, Box::new(river_camera)),
    ];
    let mut walked = Vec::new();
    let mut cams = Vec::new();
    let t = Instant::now();
    for tick in 1..=river_again {
        r.step(tick)?;
        for (name, at, camera) in &cameras {
            if *at != tick { continue; }
            r.settle(tick)?;
            let cam = camera(r.rec.trace[tick].feet());
            walked.push(r.gpu.capture(&cam, w, h));
            println!("road views: {name}, walked to tick {tick} in {:.1} s, {} tiles resident, {:.0} MiB tracked GPU",
                t.elapsed().as_secs_f64(), r.stream.resident().len(), r.gpu.resident_bytes() as f64 / MIB);
            cams.push(cam);
        }
    }
    drop(r);
    let mut frames = Vec::new();
    for (k, cam) in cams.iter().enumerate() {
        let launch = world::terrain_cell(cam.pos.x, cam.pos.z);
        let files = crate::modes::open_check_world(data);
        let mut gpu = offscreen_gpu()?;
        let mut uploader = gpu.stream_uploader();
        let scene = files.load_start(launch.0, launch.1, START.radius)?;
        gpu.set_chunk(launch, uploader.prepare(&scene));
        drop(scene);
        gpu.set_transition_time(10.0);
        let direct = gpu.capture(cam, w, h);
        let (bands, mask) = changed_blocks(&walked[k], &direct, w, h);
        println!("road views: {}: fresh launch at {launch:?} radius {}, {:.0} MiB tracked GPU; 8x8 blocks differing by over 6 levels: upper half {:.2}%, lower half {:.2}%, whole frame {:.2}%",
            cameras[k].0, START.radius, gpu.resident_bytes() as f64 / MIB, bands[0], bands[1], bands[2]);
        let diff = difference_image(&direct, &mask, w, h);
        frames.extend([walked[k].clone(), direct, diff]);
    }
    let (pixels, width, height) = tile(&frames, w, h, 3);
    if let Some(dir) = out.parent() { std::fs::create_dir_all(dir)?; }
    write_png(out, width, height, &pixels)?;
    println!("road views: wrote {} ({width}x{height}): columns walked, fresh launch, differing blocks", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install() -> world::WorldFiles {
        world::WorldFiles::open(&world::find_data_dir(None).expect("Skyrim SE Data directory")).unwrap()
    }

    /// Print each waypoint's LAND and supporting height on the direct load, and walk the trips.
    #[test]
    #[ignore = "reads the installed Skyrim SE exterior along the whole road"]
    fn survey_route() {
        let files = install();
        let (lo, hi) = route_cells();
        let t = std::time::Instant::now();
        let ground = files.load_collision_rect(lo, hi).unwrap();
        println!("direct load {lo:?}..{hi:?}: {} triangles in {:.2?}", ground.triangle_count(), t.elapsed());
        let rec = record(&ground);
        let rec = match rec {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        };
        for (i, w) in ROUTE.iter().enumerate() {
            let pass = rec.trace.iter().find(|s| s.waypoint == Some(i as u16)).unwrap();
            let land = ground.terrain(w.at.x, w.at.y).unwrap();
            let solid = ground.floor_normal(w.at.x, pass.p.y + 0.2, w.at.y).map(|s| s.0).unwrap_or(f32::NAN);
            let water = ground.water(w.at.x, w.at.y);
            println!("    wp({:.3}, {:.3}, {land:.3}, {solid:.3}, \"{}\"), // feet {:.3}, water {water:.3}", w.at.x, w.at.y, w.what, pass.p.y);
        }
        let length: f32 = rec.trace.windows(2).map(|p| Vec2::new(p[0].p.x - p[1].p.x, p[0].p.z - p[1].p.z).length()).sum();
        println!("{} ticks, {:.0} m, leg ends {:?}, {} cell crossings", rec.trace.len() - 1, length, rec.leg_ends, rec.crossings().len());
    }

    #[derive(Debug, Clone, PartialEq)]
    struct Residency {
        tiles: Vec<Tile>,
        land_cells: usize,
        triangles: usize,
        /// Draw parts and instances per resident GPU tile.
        draws: BTreeMap<(i32, i32), (usize, u64)>,
        gpu_bytes: u64,
        working_set: u64,
        private: u64,
        live_heap: usize,
        barriers: usize,
        encoders: usize,
        peak_submissions: usize,
        resources: memory::Resources,
    }

    fn residency(r: &mut Replayer, tick: usize) -> Residency {
        // A retirement can make an upgrade affordable *after* the last stream update.
        // Recheck with the worker fenced, then submit any final staged queue writes.
        r.settle(tick).unwrap();
        if std::env::var_os("KILN_ROAD_TRIPS").is_some() {
            let (ws, private, _) = process_memory().unwrap_or_default();
            println!("road memory: before final drain: working set {:.1}, private {:.1}, live Rust {:.3}, tracked GPU {:.1} MiB",
                ws as f64 / MIB, private as f64 / MIB, memory::live_bytes() as f64 / MIB, r.gpu.resident_bytes() as f64 / MIB);
        }
        let deadline = Instant::now() + Duration::from_secs(180);
        while r.gpu.texture_upgrade(r.stream.resident().iter().map(|t| t.centre)).is_some() {
            assert!(Instant::now() < deadline, "tick {tick}: texture upgrades did not settle after retirement");
            r.settle(tick).unwrap();
        }
        memory::submit(&r.gpu.queue, []);
        r.gpu.device.poll(wgpu::Maintain::Wait);
        let tiles: Vec<Tile> = r.stream.resident().iter().copied().collect();
        let land_cells = tiles.iter().map(|t| {
            let k = t.radius;
            (-k..=k).flat_map(|dy| (-k..=k).map(move |dx| (t.centre.0 + dx, t.centre.1 + dy)))
                .filter(|&c| r.ground.land_heights(c).is_some()).count()
        }).sum();
        let live_heap = memory::live_bytes();
        let (barriers, arrays) = memory::barrier_usage();
        let encoders = r.gpu.device.get_internal_counters().hal.command_encoders.read() as usize;
        println!("road memory: {barriers} bytes of Vulkan barrier growth in {arrays} arrays, {encoders} encoders, {} peak submissions",
            memory::peak_submissions());
        assert!(arrays <= encoders && barriers <= encoders * 56 * 4096,
            "barrier storage exceeds one 4,096-element array per encoder: {arrays} arrays, {barriers} bytes, {encoders} encoders");
        let (working_set, private, _) = process_memory().unwrap_or_default();
        println!("road memory: live Rust {:.3} MiB, collision buffers {:.3} MiB",
            live_heap as f64 / MIB, r.ground.buffer_bytes() as f64 / MIB);
        Residency { tiles, land_cells, triangles: r.ground.triangle_count(), draws: r.gpu.tile_counts(),
            gpu_bytes: r.gpu.resident_bytes(), working_set, private, live_heap, barriers, encoders, peak_submissions: memory::peak_submissions(),
            resources: memory::Resources::sample(&r.gpu.device) }
    }

    /// The gate: three recorded round trips replayed through the game's streaming worker on a
    /// real GPU, compared tick by tick with one direct load of the whole road.
    #[test]
    #[ignore = "reads the installed Skyrim SE exterior and uploads the whole road to a GPU"]
    fn whole_road_three_round_trips() {
        let entry_heap = memory::live_bytes();
        #[cfg(windows)]
        let private = || process_memory().expect("Windows process memory counters").1;
        #[cfg(windows)]
        let entry_private = private();
        replay_whole_road();
        let end_heap = memory::live_bytes();
        assert!(end_heap <= entry_heap + (1 << 20), "live Rust after teardown: {end_heap} bytes, entered at {entry_heap}");
        #[cfg(windows)]
        {
            let end = private();
            println!("road memory: private at entry and after teardown {:.1} / {:.1} MiB, live Rust {entry_heap} / {end_heap} bytes",
                entry_private as f64 / MIB, end as f64 / MIB);
            assert!(end <= entry_private + (384 << 20),
                "private commit after fixture teardown grew by {:.1} MiB (limit 384 MiB)", end.saturating_sub(entry_private) as f64 / MIB);
        }
    }

    fn replay_whole_road() {
        let run = Instant::now();
        let data = world::find_data_dir(None).expect("Skyrim SE Data directory");
        let mut r = Replayer::new(world::WorldFiles::open(&data).unwrap()).unwrap_or_else(|e| panic!("{e}"));

        // Negative control: withhold the meadery's rows from a direct load. The same inputs
        // must be held on exactly the first step onto the missing LAND.
        {
            let files = world::WorldFiles::open(&data).unwrap();
            let (lo, hi) = route_cells();
            let short = files.load_collision_rect(lo, (hi.0, -6)).unwrap();
            let first = (1..r.rec.trace.len()).find(|&t| cell(&r.rec.trace[t]).1 >= -5).expect("the road reaches row -5");
            let mut b = body_at(&short, r.rec.trace[0].p);
            let held = (1..r.rec.trace.len()).find(|&t| !b.tick(&short, 0.0, 1.0, r.rec.trace[t].yaw, r.rec.trace[t].flags));
            assert_eq!(held, Some(first), "withheld meadery rows should hold the first step into them");
            println!("PASS withheld meadery rows hold tick {first}, cell {:?}", cell(&r.rec.trace[first]));
        }

        let launch = residency(&mut r, 0);
        println!("road trip: Riverwood at launch: {} tiles, {} LAND cells, {} collision triangles, {:.1} MiB tracked GPU, working set {:.1} MiB, private {:.1} MiB",
            launch.tiles.len(), launch.land_cells, launch.triangles, launch.gpu_bytes as f64 / MIB, launch.working_set as f64 / MIB, launch.private as f64 / MIB);
        let mut control = memory::Control::default();
        let mut stops = Vec::new();
        for tick in 1..r.rec.trace.len() {
            r.step(tick).unwrap_or_else(|e| panic!("{e}"));
            let Some(leg) = r.rec.leg_ends.iter().position(|&t| t == tick) else { continue };
            if leg % 2 == 0 { continue; }
            control.on_return(&r.gpu.device, leg / 2 + 1);
            let s = residency(&mut r, tick);
            println!("road trip {}: back at Riverwood after tick {tick}: {} tiles, {} LAND cells, {} collision triangles, {} GPU tiles, {:.1} MiB tracked GPU, working set {:.1} MiB, private {:.1} MiB, {:.1} s",
                leg / 2 + 1, s.tiles.len(), s.land_cells, s.triangles, s.draws.len(), s.gpu_bytes as f64 / MIB,
                s.working_set as f64 / MIB, s.private as f64 / MIB, run.elapsed().as_secs_f64());
            stops.push(s);
        }
        for (tick, tile, prepare) in &r.loads {
            println!("  tick {tick}: tile {:?} r{} prepared in {:.0} ms", tile.centre, tile.radius, prepare.as_secs_f64() * 1000.0);
        }
        let reloads = r.loads.iter().filter(|(_, t, _)| *t == START).count();
        assert!(reloads >= 3, "the Riverwood block should retire and come back on every trip, reloaded {reloads} times");
        // Limits at the stop, recorded in docs/EXTERIORS.md. Geometry must return exactly.
        // Texture mips for a reloaded tile are chosen against the memory live at its arrival,
        // so the warm-up return may hold more; later returns may not grow past it, and repeat
        // returns must agree closely. Count owned RAM at this same stop on every trip.
        let warm = &stops[0];
        let bounded = std::env::var_os("KILN_ROAD_IDLE_UPLOADS").is_some();
        for (k, s) in stops.iter().enumerate().skip(1) {
            assert_eq!(s.tiles, warm.tiles, "trip {}: resident tiles differ at the stop", k + 1);
            assert_eq!(s.land_cells, warm.land_cells, "trip {}: resident LAND cells differ", k + 1);
            assert_eq!(s.triangles, warm.triangles, "trip {}: collision triangles differ", k + 1);
            assert_eq!(s.draws, warm.draws, "trip {}: GPU draw parts or instances differ", k + 1);
            assert!(s.gpu_bytes <= warm.gpu_bytes, "trip {}: tracked GPU bytes grew from {} to {}", k + 1, warm.gpu_bytes, s.gpu_bytes);
            let reference_index = if bounded { 0 } else { k.saturating_sub(3) };
            let reference = &stops[reference_index];
            assert!(s.live_heap <= reference.live_heap + (4 << 20),
                "trip {}: live Rust grew {:.3} MiB since return {} (limit 4 MiB)", k + 1,
                s.live_heap.saturating_sub(reference.live_heap) as f64 / MIB, reference_index + 1);
            assert!(s.encoders <= launch.encoders + s.peak_submissions,
                "trip {}: {} encoders exceeds launch {} plus {} peak outstanding submissions",
                k + 1, s.encoders, launch.encoders, s.peak_submissions);
            assert!(s.live_heap - s.barriers <= warm.live_heap - warm.barriers + (4 << 20),
                "trip {}: live Rust outside measured Vulkan barrier growth exceeded return one by over 4 MiB", k + 1);
            // Equal residency must reproduce the HAL objects. A lower mip budget can use
            // fewer resources, but still cannot exceed the first return's allocations.
            let prior = stops[..k].iter().find(|p| p.gpu_bytes == s.gpu_bytes);
            s.resources.check(&prior.unwrap_or(warm).resources, prior.is_some(), k + 1);
        }
        // Compare equivalent ownership in late windows. The independent raw three-trip
        // ceiling above still sees every byte, including capacity added inside submit.
        let ordinary_sum = |three: &[Residency]| three.iter().map(|s| s.live_heap - s.barriers).sum::<usize>();
        for tail in stops.windows(6).skip(6) {
            assert!(ordinary_sum(&tail[3..]) <= ordinary_sum(&tail[..3]) + 3 * (1 << 20),
                "late three-trip mean Rust outside measured Vulkan barriers grew over 1 MiB");
        }
        if stops.len() >= 30 {
            let reference = ordinary_sum(&stops[24..27]);
            for three in stops[27..].windows(3) {
                assert!(ordinary_sum(three) <= reference + 3 * (1 << 20),
                    "late mean Rust outside measured Vulkan barriers grew over 1 MiB since returns 25-27");
            }
        }
        // Repeat returns agree within 1% of the first return (measured: 0 bytes at default
        // budgets, 3 MiB with KILN_GPU_MB=3072 and KILN_MAX_TEX=2048).
        for pair in stops[1..].windows(2) {
            assert!(pair[0].gpu_bytes.abs_diff(pair[1].gpu_bytes) * 100 <= warm.gpu_bytes,
                "repeat returns hold {} and {} tracked GPU bytes", pair[0].gpu_bytes, pair[1].gpu_bytes);
        }
        // Floor: Riverwood comes home at reduced texture mips (measured: 59% of launch bytes on a
        // repeat return), but not with most of them gone. Repeat returns keep three quarters of
        // the first return and half of launch.
        for (k, s) in stops.iter().enumerate() {
            assert!(s.gpu_bytes * 2 >= launch.gpu_bytes, "trip {}: tracked GPU bytes fell from {} at launch to {}", k + 1, launch.gpu_bytes, s.gpu_bytes);
            assert!(s.gpu_bytes * 4 >= warm.gpu_bytes * 3, "trip {}: tracked GPU bytes fell from {} on the first return to {}", k + 1, warm.gpu_bytes, s.gpu_bytes);
        }
        println!("PASS whole road: {} round trips, {} ticks, {} cell crossings, {} tile loads ({reloads} of the Riverwood block), largest streamed/direct difference {:.4} m, seams {:.4} m (limit {LIMIT} m), {:.1} s",
            stops.len(), r.rec.trace.len() - 1, r.rec.crossings().len(), r.loads.len(), r.worst, r.worst_seam, run.elapsed().as_secs_f64());
    }
}

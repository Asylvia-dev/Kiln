//! One real out-and-back crossing of a streamed collision-tile boundary in each atlas region.
use crate::{
    collision::Collision,
    regions,
    world::{self, WorldFiles},
    Body,
};
use glam::{Vec2, Vec3};
use kiln_core::player::{Ground, PState, SWIM_DEPTH};
use kiln_formats::UNIT_M;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use std::time::Instant;

type Cell = (i32, i32);
const CELL_M: f32 = 4096.0 * UNIT_M;
const LIMIT: f32 = 0.02;

fn tile((x, y): Cell) -> Cell {
    (3 * x.div_euclid(3) + 1, 3 * y.div_euclid(3) + 1)
}

#[derive(Clone, Copy)]
struct Seam {
    from: Cell,
    to: Cell,
    source_tile: Cell,
    incoming_tile: Cell,
    edge: Vec2,
    direction: Vec2,
}

fn candidates(files: &WorldFiles, owner: Cell, cells: &[Cell]) -> Result<Vec<Seam>, String> {
    let mut heights = BTreeMap::new();
    for &cell in cells {
        let land = files
            .source_land(cell)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing indexed LAND {cell:?}"))?;
        heights.insert(cell, land.heights);
    }
    let mut ranked = Vec::new();
    for &(x, y) in cells {
        for (east, to) in [(true, (x + 1, y)), (false, (x, y + 1))] {
            // A sparse corner can fit in one atlas-aligned 3x3. Starting Kiln one cell
            // over gives two disjoint 3x3 owners at that seam just as it does in play.
            let alternate = tile((x, y)) == tile(to);
            let (source_tile, incoming_tile) = if alternate && east {
                ((x - 1, y), (x + 2, y))
            } else if alternate {
                ((x, y - 1), (x, y + 2))
            } else {
                (tile((x, y)), tile(to))
            };
            let Some(other) = heights.get(&to) else {
                continue;
            };
            let h = &heights[&(x, y)];
            let water_from = files.cell_water_m((x, y)).unwrap_or(f32::NEG_INFINITY);
            let water_to = files.cell_water_m(to).unwrap_or(f32::NEG_INFINITY);
            for i in [16usize, 8, 24] {
                let (edge, direction, inside, outside) = if east {
                    (
                        Vec2::new(x as f32 + 1.0, -(y as f32 + i as f32 / 32.0)),
                        Vec2::X,
                        h[33 * i + 30],
                        other[33 * i + 2],
                    )
                } else {
                    (
                        Vec2::new(x as f32 + i as f32 / 32.0, -(y as f32 + 1.0)),
                        -Vec2::Y,
                        h[33 * 30 + i],
                        other[33 * 2 + i],
                    )
                };
                let wet = water_from > inside * UNIT_M + 0.1 || water_to > outside * UNIT_M + 0.1;
                let slope = ((inside - outside).abs() * UNIT_M * 10.0) as i32;
                let dx = 2 * (x - owner.0 * regions::REGION) + 1 - regions::REGION;
                let dy = 2 * (y - owner.1 * regions::REGION) + 1 - regions::REGION;
                ranked.push((
                    (wet, alternate, slope > 20, dx * dx + dy * dy, slope),
                    Seam {
                        from: (x, y),
                        to,
                        source_tile,
                        incoming_tile,
                        edge: edge * CELL_M,
                        direction,
                    },
                ));
            }
        }
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    Ok(ranked.into_iter().map(|(_, seam)| seam).collect())
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub(crate) p: PState,
    land: f32,
    floor: f32,
    water: f32,
    support: Option<f32>,
    swim: bool,
}

fn observe(ground: &Collision, p: PState) -> Option<Sample> {
    let land = ground.terrain(p.x, p.z)?;
    let floor = ground.floor(p.x, p.y, p.z);
    let water = ground.water(p.x, p.z);
    let support = ground.floor_normal(p.x, p.y, p.z).map(|(height, _)| height);
    let swim = floor < water - SWIM_DEPTH;
    let surface = if swim { water - SWIM_DEPTH } else { support? };
    (land.is_finite()
        && floor.is_finite()
        && p.y.is_finite()
        && p.on_ground > 0.5
        && (p.y - surface).abs() <= LIMIT)
        .then_some(Sample {
            p,
            land,
            floor,
            water,
            support,
            swim,
        })
}

fn body(ground: &Collision, p: PState) -> Body {
    let mut b = Body::at(ground, p.x, p.y, p.z);
    b.cur = p;
    b.prev = p;
    b.streaming = true;
    b
}

pub(crate) fn record_walk(ground: &Collision, start: Vec2, targets: &[Vec2]) -> Option<Vec<Sample>> {
    let land = ground.terrain(start.x, start.y)?;
    let y = ground
        .floor(start.x, land, start.y)
        .max(ground.water(start.x, start.y) - SWIM_DEPTH);
    let mut b = Body::at(ground, start.x, y, start.y);
    b.streaming = true;
    let mut trace = vec![observe(ground, b.cur)?];
    for &target in targets {
        let mut steps = 0;
        let mut last_distance = f32::INFINITY;
        loop {
            let d = target - Vec2::new(b.cur.x, b.cur.z);
            if d.length() < 0.12 {
                break;
            }
            if steps % 60 == 0 {
                if d.length() > last_distance - 0.15 {
                    return None;
                }
                last_distance = d.length();
            }
            if steps == 2400 || !b.tick(ground, 0.0, 1.0, (-d.x).atan2(-d.y), 0) {
                return None;
            }
            trace.push(observe(ground, b.cur)?);
            steps += 1;
        }
    }
    Some(trace)
}

fn record(ground: &Collision, seam: Seam) -> Option<Vec<Sample>> {
    let start = seam.edge - seam.direction * (crate::stream::PREFETCH_M + 4.0);
    let trace = record_walk(ground, start, &[seam.edge + seam.direction * 3.0, start])?;
    let mut visits = Vec::new();
    for s in &trace {
        let cell = world::terrain_cell(s.p.x, s.p.z);
        if visits.last() != Some(&cell) {
            visits.push(cell);
        }
    }
    (visits == [seam.from, seam.to, seam.from]).then_some(trace)
}

fn difference(a: Sample, b: Sample) -> f32 {
    let feet = |p: PState| Vec3::new(p.x, p.y, p.z);
    let water = if a.water == b.water {
        0.0
    } else {
        (a.water - b.water).abs()
    };
    let support = match (a.support, b.support) {
        (Some(x), Some(y)) => (x - y).abs(),
        (None, None) => 0.0,
        _ => f32::INFINITY,
    };
    if a.swim != b.swim || world::terrain_cell(a.p.x, a.p.z) != world::terrain_cell(b.p.x, b.p.z) {
        return f32::INFINITY;
    }
    feet(a.p)
        .distance(feet(b.p))
        .max((a.land - b.land).abs())
        .max((a.floor - b.floor).abs())
        .max(water)
        .max(support)
}

impl Sample {
    pub(crate) fn validate(
        self,
        ground: &Collision,
        p: PState,
        tick: usize,
    ) -> Result<f32, String> {
        let got = observe(ground, p).ok_or_else(|| {
            format!("lost LAND, contact or swimming support at tick {tick}, feet {p:?}")
        })?;
        let err = difference(self, got);
        if err > LIMIT {
            return Err(format!(
                "tick {tick}: {err:.4} m difference, expected {self:?}, got {got:?}"
            ));
        }
        let velocity = |p: PState| Vec3::new(p.vx, p.vy, p.vz);
        if velocity(self.p).distance(velocity(p)) > 0.02
            || self.p.yaw != p.yaw
            || self.p.on_ground != p.on_ground
            || self.p.stamina != p.stamina
        {
            return Err(format!(
                "movement state differs at tick {tick}: expected {:?}, got {p:?}",
                self.p
            ));
        }
        Ok(err)
    }
}

pub(crate) struct Trip {
    seam: Seam,
    ticks: usize,
    pub(crate) entry: usize,
    pub(crate) back: usize,
    first: Sample,
    heading: f32,
    across: Sample,
    pub(crate) mode: &'static str,
    worst: f32,
    pub(crate) trace: Vec<Sample>,
}

impl Trip {
    pub(crate) fn tiles(&self) -> (Cell, Cell) {
        (self.seam.source_tile, self.seam.incoming_tile)
    }
}

fn replay(files: &WorldFiles, seam: Seam, trace: Vec<Sample>) -> Result<Trip, String> {
    let from = seam.source_tile;
    let to = seam.incoming_tile;
    let mut ground = files
        .load_collision(from.0, from.1, 1)
        .map_err(|e| e.to_string())?;
    let incoming = files
        .load_collision(to.0, to.1, 1)
        .map_err(|e| e.to_string())?;
    let dest = |s: &Sample| world::terrain_cell(s.p.x, s.p.z) == seam.to;
    let entry = trace.iter().position(dest).unwrap();
    let back = trace.iter().rposition(dest).unwrap() + 1;
    let before = trace[entry - 1].p;
    let mut held = body(&ground, before);
    if ground.land_heights(seam.to).is_some()
        || held.tick(&ground, 0.0, 1.0, trace[entry].p.yaw, 0)
        || held.cur != before
    {
        return Err(format!(
            "withheld destination did not hold the complete player state at tick {entry}"
        ));
    }
    let mut incoming = Some(incoming);
    let mut b = body(&ground, trace[0].p);
    let mut worst = 0.0f32;
    for (tick, &expected) in trace.iter().enumerate() {
        if (seam.edge - Vec2::new(b.cur.x, b.cur.z)).dot(seam.direction)
            <= crate::stream::PREFETCH_M
        {
            if let Some(prepared) = incoming.take() {
                ground.add_chunk(to, prepared);
            }
        }
        if tick != 0 && !b.tick(&ground, 0.0, 1.0, expected.p.yaw, 0) {
            return Err(format!("committed tile held tick {tick}"));
        }
        worst = worst.max(expected.validate(&ground, b.cur, tick)?);
    }
    let removed = ground
        .remove_chunk(to)
        .ok_or("destination tile missing on removal")?;
    if ground.land_heights(seam.to).is_some()
        || removed.land_heights(seam.to).is_none()
        || ground.land_heights(seam.from).is_none()
    {
        return Err(
            "removal did not preserve independent source/destination LAND ownership".into(),
        );
    }
    let restored = observe(&ground, b.cur).ok_or("source contact lost after retirement")?;
    if difference(restored, *trace.last().unwrap()) > LIMIT {
        return Err("source contact changed on retirement".into());
    }
    let mode = if trace.iter().all(|s| s.swim) {
        "swim"
    } else if trace.iter().any(|s| s.swim) {
        "mixed swim/walk"
    } else if trace.iter().any(|s| s.water > s.p.y + 0.1) {
        "wade"
    } else {
        "walk"
    };
    Ok(Trip {
        seam,
        ticks: trace.len() - 1,
        entry,
        back,
        first: trace[0],
        heading: trace[1].p.yaw,
        across: trace[entry],
        mode,
        worst,
        trace,
    })
}

fn check(files: &WorldFiles, owner: Cell, cells: &[Cell]) -> Result<Trip, String> {
    let candidates = candidates(files, owner, cells)?;
    let n = candidates.len();
    for seam in candidates {
        // The direct load sees exactly the same reference owners as the two streamed tiles,
        // including distant placements whose geometry extends onto the player's path.
        let a = seam.source_tile;
        let b = seam.incoming_tile;
        let lo = (a.0.min(b.0) - 1, a.1.min(b.1) - 1);
        let hi = (a.0.max(b.0) + 1, a.1.max(b.1) + 1);
        let direct = files
            .load_collision_rect(lo, hi)
            .map_err(|e| e.to_string())?;
        if let Some(trace) = record(&direct, seam) {
            return replay(files, seam, trace)
                .map_err(|e| format!("{:?} -> {:?}: {e}", seam.from, seam.to));
        }
    }
    Err(format!(
        "no supported round trip across {n} candidate seam locations"
    ))
}

pub(crate) fn select(files: &WorldFiles, owner: Cell) -> Result<Trip, String> {
    let cells: Vec<_> = files
        .land_cells()
        .into_iter()
        .filter(|&cell| regions::region(cell) == owner)
        .collect();
    if cells.is_empty() {
        return Err(format!("no authored Tamriel LAND in region {owner:?}"));
    }
    let trip = check(files, owner, &cells)?;
    Ok(trip)
}

pub(crate) fn player_start(files: &WorldFiles, owner: Cell) -> Result<(Cell, Vec3, f32), String> {
    let trip = select(files, owner)?;
    let p = trip.first.p;
    println!(
        "regional start {:?}: {} {:?} -> {:?}, tile centers {:?} -> {:?}, seam X/Z {:.2}/{:.2}",
        owner,
        trip.mode,
        trip.seam.from,
        trip.seam.to,
        trip.seam.source_tile,
        trip.seam.incoming_tile,
        trip.seam.edge.x,
        trip.seam.edge.y
    );
    Ok((
        trip.seam.source_tile,
        Vec3::new(p.x, p.y, p.z),
        trip.heading,
    ))
}

pub(crate) fn run(data: &Path, selected: Option<Cell>) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let files = crate::modes::open_check_world(data);
    let mut regions = BTreeMap::<Cell, Vec<Cell>>::new();
    for cell in files.land_cells() {
        let owner = regions::region(cell);
        if selected.is_none_or(|r| r == owner) {
            regions.entry(owner).or_default().push(cell);
        }
    }
    if regions.is_empty() {
        return Err(format!("no authored Tamriel LAND for selection {selected:?}").into());
    }
    let jobs: Vec<_> = regions.into_iter().collect();
    let results: BTreeMap<_, _> = regions::check_parallel(&jobs, |(owner, cells)| {
        (*owner, check(&files, *owner, cells))
    })?
    .into_iter()
    .collect();
    let mut ticks = 0;
    let mut modes = BTreeMap::new();
    let mut failed = 0;
    let mut worst = 0.0f32;
    for ((rx, ry), result) in results {
        match result {
            Ok(t) => {
                ticks += t.ticks;
                *modes.entry(t.mode).or_insert(0usize) += 1;
                worst = worst.max(t.worst);
                println!("region ({rx},{ry}) {} {:?} -> {:?} and back, tile centers {:?} -> {:?}, X/Z {:.2}/{:.2}: {} ticks, out {} back {}, LAND {:.2}/{:.2}, water {:.2}/{:.2} m, largest difference {:.4} m; --region-route {rx} {ry}, --region-play {rx} {ry}",
                    t.mode,t.seam.from,t.seam.to,t.seam.source_tile,t.seam.incoming_tile,t.seam.edge.x,t.seam.edge.y,t.ticks,t.entry,t.back,t.first.land,t.across.land,t.first.water,t.across.water,t.worst);
            }
            Err(e) => {
                failed += 1;
                println!("FAIL region ({rx},{ry}): {e}; --region-route {rx} {ry}");
            }
        }
    }
    println!("Tamriel CPU routes: {}/{} round trips, {modes:?}, {ticks} fixed ticks, largest difference {worst:.4} m, {:.2} s, 0 rendered frames",
        jobs.len()-failed,jobs.len(),start.elapsed().as_secs_f64());
    if failed > 0 {
        return Err(format!("{failed} regions without a verified two-way route").into());
    }
    println!("PASS Tamriel two-way exterior routes");
    Ok(())
}

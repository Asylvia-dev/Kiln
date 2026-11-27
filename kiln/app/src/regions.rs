//! Bounded, headless collision audit over the installed the active load order Tamriel LAND records.
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use crate::{collision::Collision, world::WorldFiles};
use kiln_core::player::{Ground, STEP};
use kiln_formats::UNIT_M;

type Cell = (i32, i32);
pub(crate) const REGION: i32 = 12;
const SEAM_LIMIT: f32 = 0.01 * UNIT_M; // Same tolerance as the install's format probe.
const PROBES: [(usize, usize); 5] = [(7, 7), (24, 7), (16, 16), (7, 24), (24, 24)];

pub(crate) fn region((x, y): Cell) -> Cell {
    (x.div_euclid(REGION), y.div_euclid(REGION))
}

pub(crate) fn worker_count(jobs: usize) -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(3)
        .min(jobs)
}

pub(crate) fn check_parallel<T: Sync, R: Send>(
    jobs: &[T],
    check: impl Fn(&T) -> R + Sync,
) -> Result<Vec<R>, &'static str> {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count(jobs.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut results = Vec::new();
                    while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        results.push(check(job));
                    }
                    results
                })
            })
            .collect();
        let mut results = Vec::with_capacity(jobs.len());
        for handle in handles {
            results.extend(handle.join().map_err(|_| "region worker panicked")?);
        }
        Ok(results)
    })
}

struct CellSample {
    // West, east, south, north. Retain only the boundary vertices after dropping a chunk.
    edge: [[f32; 33]; 4],
    walkable: usize,
}

fn sample(files: &WorldFiles, ground: &Collision, (x, y): Cell) -> Result<CellSample, String> {
    let heights = ground
        .land_heights((x, y))
        .ok_or("indexed LAND missing from collision")?;
    if heights.len() != 33 * 33 || !heights.iter().all(|h| h.is_finite()) {
        return Err("invalid LAND height grid".into());
    }
    let source = files
        .source_land((x, y))
        .map_err(|e| e.to_string())?
        .ok_or("source LAND missing on direct read")?;
    for (i, (&actual, &units)) in heights.iter().zip(&source.heights).enumerate() {
        let expected = units * UNIT_M;
        if !expected.is_finite() || (actual - expected).abs() > SEAM_LIMIT {
            return Err(format!(
                "vertex {i}: collision {actual:.5} m, the active load order {expected:.5} m"
            ));
        }
    }
    let h = |i: usize, j: usize| heights[33 * j + i];
    let edge = [
        std::array::from_fn(|j| h(0, j)),
        std::array::from_fn(|j| h(32, j)),
        std::array::from_fn(|i| h(i, 0)),
        std::array::from_fn(|i| h(i, 32)),
    ];
    let mut walkable = 0;
    for (i, j) in PROBES {
        // Strictly inside one drawn triangle, clear of its diagonal and cell borders.
        let px = (x as f32 * 4096.0 + (i as f32 + 0.75) * 128.0) * UNIT_M;
        let pz = -(y as f32 * 4096.0 + (j as f32 + 0.25) * 128.0) * UNIT_M;
        let dx = h(i + 1, j) - h(i, j);
        let dy = h(i + 1, j + 1) - h(i + 1, j);
        let expected = h(i, j) + 0.75 * dx + 0.25 * dy;
        let land = ground
            .terrain(px, pz)
            .ok_or("LAND query missed an interior point")?;
        let floor = ground.floor(px, land, pz);
        let water = ground.water(px, pz);
        if !land.is_finite()
            || (land - expected).abs() > 0.02
            || !floor.is_finite()
            || floor < land
            || floor > land + STEP + 0.02
            || !(water.is_finite() || water == f32::NEG_INFINITY)
        {
            return Err(format!("sample ({i},{j}): expected LAND {expected:.3}, queried {land:.3}, floor {floor:.3}, water {water:.3}"));
        }
        let spacing = 128.0 * UNIT_M;
        let normal_y = spacing / (spacing * spacing + dx * dx + dy * dy).sqrt();
        // A cliff legitimately gets its floor from the heightfield. On walkable slopes
        // also demand the supporting physics triangle, even if a backstop would hide it.
        if normal_y > 0.451 {
            let support = ground.floor_normal(px, land, pz);
            if !support.is_some_and(|(height, normal)| {
                normal.is_finite() && height >= land - 0.02 && height <= land + STEP + 0.02
            }) {
                return Err(format!(
                    "sample ({i},{j}): no walkable triangle at LAND {land:.3}, support {support:?}"
                ));
            }
            walkable += 1;
        }
    }
    Ok(CellSample { edge, walkable })
}

fn check_region(files: &WorldFiles, cells: &[Cell]) -> Vec<(Cell, Result<CellSample, String>)> {
    // A 12x12 worker region contains sixteen independently loaded 3x3 production blocks.
    let mut chunks = BTreeMap::<Cell, Vec<Cell>>::new();
    for &(x, y) in cells {
        let center = (x.div_euclid(3) * 3 + 1, y.div_euclid(3) * 3 + 1);
        chunks.entry(center).or_default().push((x, y));
    }
    let mut results = Vec::with_capacity(cells.len());
    for ((cx, cy), cells) in chunks {
        match files.load_collision(cx, cy, 1) {
            Ok(ground) => results.extend(
                cells
                    .into_iter()
                    .map(|cell| (cell, sample(files, &ground, cell))),
            ),
            Err(e) => {
                let message = format!("collision load at ({cx},{cy}): {e}");
                results.extend(cells.into_iter().map(|c| (c, Err(message.clone()))));
            }
        }
    }
    results
}

pub(crate) fn run(data: &Path, selected: Option<Cell>) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let files = WorldFiles::open(data)?;
    let authored: BTreeSet<_> = files.land_cells().into_iter().collect();
    let mut regions = BTreeMap::<Cell, Vec<Cell>>::new();
    let mut needed = BTreeSet::new();
    for &(x, y) in &authored {
        let owner = region((x, y));
        if selected.is_some_and(|key| key != owner) {
            continue;
        }
        regions.entry(owner).or_default().push((x, y));
        needed.insert((x, y));
        // East/north ownership tests each authored seam once. Include these neighbors on
        // single-region reruns so a border failure reproduces with the printed command.
        for adjacent in [(x + 1, y), (x, y + 1)] {
            if authored.contains(&adjacent) {
                needed.insert(adjacent);
            }
        }
    }
    if regions.is_empty() {
        return Err(format!("no authored Tamriel LAND for selection {selected:?}").into());
    }
    let mut jobs = BTreeMap::<Cell, Vec<Cell>>::new();
    for cell in needed {
        jobs.entry(region(cell)).or_default().push(cell);
    }
    let jobs: Vec<_> = jobs.into_values().collect();
    let workers = worker_count(jobs.len());
    println!("Tamriel collision audit: {} authored cells indexed, {} selected regions, {workers} workers, 3x3 collision loads", authored.len(), regions.len());
    let results: BTreeMap<_, _> = check_parallel(&jobs, |cells| check_region(&files, cells))?
        .into_iter()
        .flatten()
        .collect();
    let mut checked = 0;
    let mut failed = 0;
    let mut seams = 0;
    let mut largest_gap = 0.0f32;
    let mut worst_edge = None;
    let mut source_gaps = 0;
    let mut absent = 0;
    let mut walkable = 0;
    for ((rx, ry), cells) in &regions {
        let mut problems = Vec::new();
        let mut authored_gaps = Vec::new();
        let mut region_seams = 0;
        let mut passed = 0;
        for &cell @ (x, y) in cells {
            let a = match &results[&cell] {
                Ok(a) => a,
                Err(e) => {
                    problems.push(format!("cell {cell:?}: {e}"));
                    continue;
                }
            };
            passed += 1;
            walkable += a.walkable;
            for (neighbor, this, other) in [((x + 1, y), 1, 0), ((x, y + 1), 3, 2)] {
                if !authored.contains(&neighbor) {
                    continue;
                }
                let Ok(b) = &results[&neighbor] else {
                    problems.push(format!(
                        "neighbor {neighbor:?} of {cell:?} failed collision checks"
                    ));
                    continue;
                };
                let gap = a.edge[this]
                    .iter()
                    .zip(b.edge[other])
                    .map(|(h, n)| (h - n).abs())
                    .fold(0.0f32, f32::max);
                if gap > largest_gap {
                    largest_gap = gap;
                    worst_edge = Some((cell, neighbor));
                }
                region_seams += 1;
                if gap > SEAM_LIMIT {
                    // Both cells passed the independent comparison with every the active load order vertex.
                    authored_gaps
                        .push(format!("LAND seam {cell:?} -> {neighbor:?} gap {gap:.5} m"));
                }
            }
        }
        let empty = (REGION * REGION) as usize - cells.len();
        absent += empty;
        checked += passed;
        seams += region_seams;
        failed += problems.len();
        source_gaps += authored_gaps.len();
        println!("region ({rx},{ry}): {passed}/{} collision cells, {empty} slots without authored LAND, {region_seams} shared edges, {} source gaps, {} engine failures; rerun --region-check {rx} {ry}",
            cells.len(), authored_gaps.len(), problems.len());
        if selected.is_some() {
            for detail in authored_gaps {
                println!("  the active load order {detail}");
            }
        }
        for problem in problems
            .iter()
            .take(if selected.is_some() { usize::MAX } else { 3 })
        {
            println!("  {problem}");
        }
    }
    println!("Tamriel audit: {checked} collision cells, {} interior samples ({walkable} on walkable slopes), {seams} seams x 33 vertices, {source_gaps} gaps present in the active load order, {absent} unauthored slots in selected regions, {failed} engine failures, {:.2} s. Rendered cells 0, walked cells 0.",
        checked * PROBES.len(), start.elapsed().as_secs_f64());
    if let Some((a, b)) = worst_edge {
        println!("Largest LAND gap {largest_gap:.5} m at {a:?} -> {b:?}");
    }
    if failed > 0 {
        return Err(format!("Tamriel collision audit found {failed} failures").into());
    }
    println!("PASS Tamriel exterior collision audit");
    Ok(())
}

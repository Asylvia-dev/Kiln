//! A single worker prepares nearby exterior tiles. Only a ready GPU scene and its
//! matching collision grid can be published, together, before the next player tick.
use crate::collision::Collision;
use crate::gpu::{Gpu, GpuChunk, StreamUploader};
use crate::world::{terrain_cell, WorldFiles};
use glam::Vec2;
use std::collections::{BTreeSet, HashSet};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const CELL_M: f32 = 4096.0 * kiln_formats::UNIT_M;
pub(crate) const PREFETCH_M: f32 = 50.0;
// Start visual work before the near/distant handoff. A moving player gets
// additional lead in their direction of travel. Ground within 50 m goes first.
const VISUAL_PREFETCH_M: f32 = 112.0;
const MAX_LEAD_M: f32 = 30.0;
const KEEP_M: f32 = 170.0;

// Before the first player tick, break ties between nearby tiles using the initial heading.
pub(crate) fn spawn_velocity(yaw: f32) -> Vec2 {
    let (sin, cos) = yaw.sin_cos();
    -Vec2::new(sin, cos) * kiln_core::tune::DEFAULTS[kiln_core::tune::WALK_SPEED]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Tile {
    pub centre: (i32, i32),
    pub radius: i32,
}

impl Tile {
    fn contains(self, (x, y): (i32, i32)) -> bool {
        (x - self.centre.0).abs() <= self.radius && (y - self.centre.1).abs() <= self.radius
    }

    // Keep the original launch scene intact. Most tiles beyond it are 3×3.
    // Split only those straddling the launch rectangle so every cell has one owner.
    fn owner(self, cell: (i32, i32)) -> Tile {
        if self.contains(cell) {
            return self;
        }
        let (ox, oy) = (self.centre.0 - self.radius, self.centre.1 - self.radius);
        let cx = ox + 3 * (cell.0 - ox).div_euclid(3) + 1;
        let cy = oy + 3 * (cell.1 - oy).div_euclid(3) + 1;
        if (cx - self.centre.0).abs() <= self.radius + 1
            && (cy - self.centre.1).abs() <= self.radius + 1
        {
            Tile {
                centre: cell,
                radius: 0,
            }
        } else {
            Tile {
                centre: (cx, cy),
                radius: 1,
            }
        }
    }

    fn distance(self, xz: Vec2) -> f32 {
        let (x, y) = self.centre;
        let r = self.radius;
        let lo = Vec2::new((x - r) as f32, -(y + r + 1) as f32) * CELL_M;
        let hi = Vec2::new((x + r + 1) as f32, -(y - r) as f32) * CELL_M;
        xz.distance(xz.clamp(lo, hi))
    }

    fn source_owner(self, cell: (i32, i32), files: &WorldFiles) -> Tile {
        let tile = self.owner(cell);
        if tile.radius > files.stream_radius(tile.centre, tile.radius) {
            Tile { centre: cell, radius: 0 }
        } else { tile }
    }

    fn next_tile(self, pos: Vec2, velocity: Vec2, skip: impl Fn(Tile) -> bool) -> Option<Tile> {
        Self::select_tile(pos, velocity, |cell| self.owner(cell), skip)
    }

    fn select_tile(pos: Vec2, velocity: Vec2, owner: impl Fn((i32, i32)) -> Tile, skip: impl Fn(Tile) -> bool) -> Option<Tile> {
        let (cx, cy) = terrain_cell(pos.x, pos.y);
        let ahead = pos + (velocity * 3.0).clamp_length_max(MAX_LEAD_M);
        let reach = ((VISUAL_PREFETCH_M + MAX_LEAD_M) / CELL_M).ceil() as i32;
        let mut nearest = None;
        for y in cy - reach..=cy + reach {
            for x in cx - reach..=cx + reach {
                let tile = owner((x, y));
                if skip(tile) {
                    continue;
                }
                let distance = tile.distance(pos);
                let predicted = tile.distance(ahead);
                if distance.min(predicted) > VISUAL_PREFETCH_M {
                    continue;
                }
                let rank = (distance > PREFETCH_M, distance + predicted);
                if nearest.is_none_or(|(best, _)| rank < best) {
                    nearest = Some((rank, tile));
                }
            }
        }
        nearest.map(|(_, tile)| tile)
    }

    /// Build the preloaded control with all scenery the live route can request,
    /// including side tiles near a corner. Preserve first-interest order for mip allocation.
    pub fn along(self, path: impl Iterator<Item = Vec2>, spawn_velocity: Vec2) -> Vec<Tile> {
        let mut seen = BTreeSet::from([self]);
        let mut tiles = Vec::new();
        let mut previous = None;
        for pos in path {
            let velocity = previous.map_or(spawn_velocity, |prior| (pos - prior) / crate::DT);
            previous = Some(pos);
            while let Some(tile) = self.next_tile(pos, velocity, |tile| seen.contains(&tile)) {
                seen.insert(tile);
                tiles.push(tile);
            }
        }
        tiles
    }
}

enum Job {
    Load(Tile),
    /// Re-prepare a shown tile whose textures arrived reduced (see `Gpu::texture_upgrade`).
    Upgrade(Tile),
    Retire(Option<GpuChunk>, Option<Collision>),
    /// Answers once every earlier job, including retirements, has finished.
    Fence(mpsc::SyncSender<()>),
}

struct Prepared {
    tile: Tile,
    data: Result<Option<(GpuChunk, Option<Collision>)>, String>,
    read: Duration,
    upload: Duration,
}

pub(crate) struct Published {
    pub tile: Tile,
    pub prepare: Duration,
    pub publish: Duration,
    /// Bytes this tile uploaded, not counting textures shared with live tiles.
    pub upload: u64,
}

pub(crate) struct Stream {
    files: std::sync::Arc<WorldFiles>,
    initial: Tile,
    resident: BTreeSet<Tile>,
    unavailable: HashSet<Tile>,
    loading: Option<Tile>,
    retiring: bool,
    tx: Option<Sender<Job>>,
    rx: Receiver<Prepared>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Stream {
    pub fn new(files: impl Into<std::sync::Arc<WorldFiles>>, mut uploader: StreamUploader, initial: Tile) -> Self {
        let files = files.into();
        let initial = Tile { radius: files.stream_radius(initial.centre, initial.radius), ..initial };
        let source = files.clone();
        let (jobs, worker_rx) = mpsc::channel();
        let (worker_tx, ready) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("kiln-exterior".into())
            .spawn(move || {
                while let Ok(job) = worker_rx.recv() {
                    match job {
                        Job::Fence(done) => {
                            #[cfg(test)]
                            if std::env::var_os("KILN_ROAD_TRIPS").is_some() {
                                let (entries, bytes) = files.texture_cache_usage();
                                println!("road memory: worker fenced, decoded cache {entries} entries, {bytes} bytes");
                            }
                            let _ = done.send(());
                        }
                        Job::Retire(graphics, ground) => drop((graphics, ground)),
                        Job::Load(tile) | Job::Upgrade(tile) => {
                            let upgrade = matches!(job, Job::Upgrade(_));
                            let start = Instant::now();
                            #[cfg(test)]
                            crate::road_trip::memory::set_owner(1);
                            let cpu = files.load_chunk_scene(tile.centre.0, tile.centre.1, tile.radius).map(|chunk| {
                                chunk.map(|scene| {
                                    // A material refresh keeps the resident tile's collision grid.
                                    let ground = (!upgrade).then(|| Collision::build(&scene));
                                    (scene, ground)
                                })
                            });
                            let read = start.elapsed();
                            let upload = Instant::now();
                            #[cfg(test)]
                            crate::road_trip::memory::set_owner(2);
                            let data = cpu.map_err(|e| e.to_string()).map(|chunk| {
                                chunk.map(|(scene, ground)| {
                                    (if upgrade { uploader.prepare_upgrade(&scene) } else { uploader.prepare(&scene) }, ground)
                                })
                            });
                            if worker_tx
                                .send(Prepared {
                                    tile,
                                    data,
                                    read,
                                    upload: upload.elapsed(),
                                })
                                .is_err()
                            {
                                break;
                            }
                            #[cfg(test)]
                            crate::road_trip::memory::set_owner(0);
                        }
                    }
                }
            })
            .expect("start exterior worker");
        Self {
            files: source,
            initial,
            resident: BTreeSet::from([initial]),
            unavailable: HashSet::new(),
            loading: None,
            retiring: false,
            tx: Some(jobs),
            rx: ready,
            worker: Some(worker),
        }
    }

    fn send(&self, job: Job) -> Result<(), String> {
        self.tx
            .as_ref()
            .unwrap()
            .send(job)
            .map_err(|_| "exterior worker stopped".to_string())
    }

    pub(crate) fn settled(&self) -> bool {
        self.loading.is_none() && !self.retiring
    }

    /// A tile is with the worker. Unlike `settled`, this ignores tiles still fading out.
    pub(crate) fn loading(&self) -> bool {
        self.loading.is_some()
    }

    pub(crate) fn resident(&self) -> &BTreeSet<Tile> {
        &self.resident
    }

    pub(crate) fn wait_for_retire(&self) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(Job::Fence(tx))?;
        rx.recv_timeout(Duration::from_secs(30))
            .map_err(|e| e.to_string())
    }

    pub fn update(
        &mut self,
        gpu: &mut Gpu,
        ground: &mut Collision,
        pos: Vec2,
        velocity: Vec2,
    ) -> Result<Option<Published>, String> {
        let mut published = None;
        match self.rx.try_recv() {
            Ok(ready) => {
                self.loading = None;
                let tile = ready.tile;
                match ready.data {
                    // A texture upgrade of a tile already shown: the geometry is the same.
                    Ok(Some((chunk, collision))) if self.resident.contains(&tile) => {
                        let edge = chunk.texture_edge();
                        #[cfg(test)]
                        if std::env::var_os("KILN_ROAD_TRIPS").is_some() {
                            println!("road memory: upgrade {:?} uploaded {} bytes, {} tracked GPU bytes before swap",
                                tile.centre, chunk.upload_bytes(), gpu.resident_bytes());
                        }
                        let spare = gpu.upgrade_chunk(tile.centre, chunk);
                        println!("kiln: exterior {:?} textures re-prepared at {edge} px, {}", tile.centre,
                            if spare.as_ref().is_some_and(|s| s.texture_edge() == edge) { "kept the live copy" } else { "swapped in" });
                        self.send(Job::Retire(spare, collision))?
                    }
                    Ok(Some((chunk, Some(collision)))) if tile.distance(pos) <= KEEP_M => {
                        let bytes = chunk.upload_bytes();
                        let start = Instant::now();
                        gpu.publish_chunk(tile.centre, chunk);
                        ground.add_chunk(tile.centre, collision);
                        self.resident.insert(tile);
                        let publish = start.elapsed();
                        println!("kiln: exterior {:?} ready at {:.1} m, CPU {:.1} ms, GPU preparation {:.1} ms, publish {:.2} ms, {} MiB uploaded, {} tiles resident",
                            tile.centre, tile.distance(pos), ready.read.as_secs_f64()*1000., ready.upload.as_secs_f64()*1000.,
                            publish.as_secs_f64()*1000., bytes >> 20, self.resident.len());
                        published = Some(Published {
                            tile,
                            prepare: ready.read + ready.upload,
                            publish,
                            upload: bytes,
                        });
                    }
                    Ok(Some((chunk, collision))) => {
                        self.send(Job::Retire(Some(chunk), collision))?
                    }
                    Ok(None) => {
                        self.unavailable.insert(tile);
                    }
                    Err(e) => {
                        return Err(format!("exterior {:?}: {e}", tile.centre));
                    }
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Err("exterior worker disconnected".into()),
        }
        self.retiring = false;
        let retire: Vec<_> = self
            .resident
            .iter()
            .copied()
            .filter(|t| {
                let wanted = t.distance(pos) <= KEEP_M;
                let visible = gpu.keep_chunk(t.centre, wanted);
                self.retiring |= !wanted && visible;
                !wanted && !visible
            })
            .collect();
        for tile in retire {
            self.send(Job::Retire(
                gpu.remove_chunk(tile.centre),
                ground.remove_chunk(tile.centre),
            ))?;
            self.resident.remove(&tile);
        }
        self.unavailable.retain(|t| t.distance(pos) <= KEEP_M);
        self.prefetch(pos, velocity)?;
        // With nothing else to load and the player standing still, bring back a tile whose
        // textures arrived reduced. An upgrade occupies the worker for seconds, so never while
        // travelling, when the next tile must not wait behind it.
        if self.loading.is_none() && !self.retiring && velocity.length() < 0.5 {
            let tile = gpu.texture_upgrade(self.resident.iter().map(|t| t.centre))
                .and_then(|c| self.resident.iter().copied().find(|t| t.centre == c));
            if let Some(tile) = tile {
                self.send(Job::Upgrade(tile))?;
                self.loading = Some(tile);
            }
        }
        Ok(published)
    }

    pub fn prefetch(&mut self, pos: Vec2, velocity: Vec2) -> Result<(), String> {
        if self.loading.is_none() {
            let next = Tile::select_tile(pos, velocity, |cell| self.initial.source_owner(cell, &self.files), |tile| {
                self.resident.contains(&tile) || self.unavailable.contains(&tile)
            });
            if let Some(tile) = next {
                self.send(Job::Load(tile))?;
                self.loading = Some(tile);
            }
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "checks streamed city cell ownership against the installed Whiterun footprint"]
    fn sparse_city_tiles_mark_only_their_own_cells_ready() {
        let parent = std::sync::Arc::new(WorldFiles::open(&crate::world::find_data_dir(None).unwrap()).unwrap());
        let city = parent.child_world("WhiterunWorld").unwrap();
        let centre = (4, -5);
        let requested = 3;
        assert_eq!(parent.stream_radius(centre, requested), requested);
        let radius = city.stream_radius(centre, requested);
        let initial = Tile { centre, radius };
        assert_eq!(radius, 0);
        let launch = city.load_start(centre.0, centre.1, requested).unwrap();
        assert_eq!(launch.water_look.flow_size, 4096.0, "GPU object readiness radius disagrees with stream");
        assert_eq!(launch.terrain.len(), 1);
        drop(launch);

        let mut dense = 0;
        let mut split = 0;
        for cell in city.land_cells() {
            let tile = initial.source_owner(cell, &city);
            dense += usize::from(tile.radius == 1);
            split += usize::from(tile.radius == 0 && initial.owner(cell).radius == 1);
            assert!(tile.contains(cell));
            for y in tile.centre.1 - tile.radius..=tile.centre.1 + tile.radius {
                for x in tile.centre.0 - tile.radius..=tile.centre.0 + tile.radius {
                    assert!(city.has_land((x, y)), "missing child ({x},{y}) marked ready by {tile:?}");
                    assert_eq!(initial.source_owner((x, y), &city), tile);
                }
            }
        }
        assert!(dense > 0 && split > 0);
    }

    #[test]
    fn prefetch_looks_ahead_and_prioritizes_approaching_ground() {
        let start = Tile { centre: (0, 0), radius: 1 };
        let east = Tile { centre: (3, 0), radius: 1 };
        let pos = Vec2::new(2.0 * CELL_M - VISUAL_PREFETCH_M - 10.0, -0.5 * CELL_M);
        let skip = |t| t != east;
        assert_eq!(start.next_tile(pos, Vec2::ZERO, skip), None);
        assert_eq!(start.next_tile(pos, 9.0 * Vec2::X, skip), Some(east));
        assert_eq!(start.next_tile(pos, -9.0 * Vec2::X, skip), None);
        let road = Tile { centre: (6, -9), radius: 1 };
        let north = Tile { centre: (6, -6), radius: 1 };
        assert_eq!(road.next_tile(Vec2::new(409.588, 416.060), 9.0 * Vec2::X, |t| t == road), Some(north));
        let gate = Tile { centre: (6, -3), radius: 1 };
        let west = Tile { centre: (3, -3), radius: 1 };
        let from = Vec2::new(317.56, 212.17);
        let heading = (from - Vec2::new(305.76, 214.85)).normalize();
        assert_eq!(gate.next_tile(from, spawn_velocity(heading.x.atan2(heading.y)), |t| t == gate), Some(west));
    }

    #[test]
    fn neighboring_tiles_agree_on_ownership_even_at_negative_coordinates() {
        for radius in [0, 1, 2, 3, 4] {
            let start = Tile {
                centre: (-5, -9),
                radius,
            };
            for y in -24..8 {
                for x in -22..11 {
                    let tile = start.owner((x, y));
                    assert!(tile.contains((x, y)));
                    for ty in tile.centre.1 - tile.radius..=tile.centre.1 + tile.radius {
                        for tx in tile.centre.0 - tile.radius..=tile.centre.0 + tile.radius {
                            assert_eq!(start.owner((tx, ty)), tile);
                        }
                    }
                }
            }
        }
    }
}

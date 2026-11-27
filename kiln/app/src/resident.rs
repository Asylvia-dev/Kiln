//! Embry's installed destinations, joined to the inn's reciprocal door markers.
mod play;
mod day;
mod doors;

use crate::interiors::{Result, Visits};
use crate::nav;
use crate::resident_actor::{Activity, ChairMotion};
use crate::save::{Place, ResidentState};
use crate::world::WorldFiles;
use kiln_core::m::{v3, V3};
use kiln_core::nav::NavMesh;
use kiln_core::schedule::{self, Sample, Schedule, Stop, Waypoint, Window};
use kiln_formats::esm::resident::{self, Marker, Package, Resident};
use kiln_formats::navmesh::Navmesh;
use kiln_formats::UNIT_M;
use std::collections::BTreeMap;

pub(super) use play::ResidentPlay;

const BODY_RADIUS: f32 = 0.4;

fn native(p: [f32; 3]) -> V3 {
    v3(p[0], p[1], p[2]) * UNIT_M
}


// The archive-only furniture reader needs just the model of each package target.
pub(crate) fn seat_models(files: &WorldFiles, person: &Resident) -> kiln_formats::esm::Index {
    let mut models = kiln_formats::esm::Index::default();
    for marker in person.packages.iter().filter_map(|p| p.interaction) {
        if let Some(path) = files.index().models().get(&marker.base) {
            models.models.insert(marker.base, path.clone());
        }
    }
    models
}

struct Life {
    person: Resident,
    schedule: Schedule,
    walk_speed: f32,
    markers: BTreeMap<u32, Marker>,
    seats: BTreeMap<u32, Marker>,
    chair_motion: ChairMotion,
    meshes: BTreeMap<u32, NavMesh>,
}

#[derive(Clone, Copy)]
struct GroundPoint {
    place: u32,
    tri: u32,
    pos: V3,
}

impl Life {
    fn read(files: &WorldFiles, visits: &Visits) -> Result<Self> {
        let person = resident::embry_merged(files.index())?;
        let inn = person.home.cell;
        let world = files.world_id();
        let (outside_ref, inside_ref) = visits.passage(Place::world(world), Place::interior(inn))?;
        let outer = inside_ref.teleport.ok_or("missing exterior arrival")?.pos;
        let inner = outside_ref.teleport.ok_or("missing interior arrival")?.pos;
        let interior = Navmesh::in_merged_cell(files.index(), inn)?;
        let mut exterior = Vec::new();
        // Only the nine cells around this door and the inside of the inn are needed.
        let cell = |v: f32| (v / 4096.0).floor() as i32;
        for y in cell(outer[1])-1..=cell(outer[1])+1 {
            for x in cell(outer[0])-1..=cell(outer[0])+1 {
                if let Some(cell) = files.index().cell_at(world, x, y) {
                    exterior.extend(Navmesh::in_merged_cell(files.index(), cell.form)?);
                }
            }
        }
        let join = |meshes: &[Navmesh]| nav::assemble(&meshes.iter().collect::<Vec<_>>()).0;
        let meshes = BTreeMap::from([(world, join(&exterior)), (inn, join(&interior))]);
        let project = |place, point| -> Result<GroundPoint> {
            let (tri,pos) = meshes.get(&place).ok_or("unsupported package place")?
                .project(native(point), 1.5).ok_or_else(|| format!("no walkable surface at {place:06X} {point:?}"))?;
            Ok(GroundPoint { place, tri, pos })
        };
        let departure = BTreeMap::from([(world, doors::departure(&exterior, outside_ref.form, world, outside_ref.pos)?),
            (inn, doors::departure(&interior, inside_ref.form, inn, inside_ref.pos)?)]);
        let arrival = BTreeMap::from([(world, project(world, outer)?), (inn, project(inn, inner)?)]);
        let walk = |a: GroundPoint, b: GroundPoint| -> Result<Vec<Waypoint>> {
            let mesh = &meshes[&a.place];
            let pts = mesh.grounded_path(a.pos, a.tri, b.pos, b.tri, BODY_RADIUS, mesh.tris.len()*2)
                .ok_or_else(|| format!("no walk from {:?} to {:?} in {:06X}", a.pos, b.pos, a.place))?;
            Ok(pts.into_iter().map(|pos| Waypoint { place: a.place, pos }).collect())
        };
        let mut windows = Vec::new();
        for p in &person.packages {
            let start = u16::from(p.hour.unwrap_or(0))*60 + u16::from(p.minute);
            let duration = if p.hour.is_none() { 1440 } else { u16::try_from(p.duration_minutes)? };
            windows.push(Window { package: p.form, start, duration });
        }
        let switches = schedule::switches(&windows)?;
        let mut destinations = Vec::new();
        let mut markers = BTreeMap::new();
        let mut seats = BTreeMap::new();
        let furniture = seat_models(files, &person);
        for &(minute, id) in &switches {
            let p = person.packages.iter().find(|p| p.form == id).unwrap();
            if let Some(seat) = p.seat(files.archives(), &furniture)? {
                seats.insert(id, seat);
            }
            // Stand clear of the furniture on an allowed entry side of its selected slot.
            let m = p.seat_approach(files.archives(), &furniture, BODY_RADIUS / UNIT_M)?
                .or(p.interaction).unwrap_or(p.anchor);
            markers.insert(id, m);
            let goal = project(m.world.unwrap_or(m.cell), m.pos)?;
            destinations.push((minute, id, goal));
        }
        let mut prev = destinations.last().ok_or("no daily destinations")?.2;
        let mut stops = Vec::new();
        for (minute, package, goal) in destinations {
            let route = if prev.place == goal.place { walk(prev, goal)? } else {
                let mut path = walk(prev, departure[&prev.place])?;
                path.extend(walk(arrival[&goal.place], goal)?);
                path
            };
            stops.push(Stop { minute, package, route });
            prev = goal;
        }
        let (stride, duration) = crate::resident_actor::walk_cycle(files.archives(), person.female)?;
        let walk_speed = stride / duration;
        let chair_motion = ChairMotion::load(files.archives(), person.female)?;
        Ok(Self { person, meshes, schedule: Schedule::new(stops, walk_speed)?, walk_speed, markers, seats, chair_motion })
    }

    fn package(&self, id: u32) -> &Package {
        self.person.packages.iter().find(|p| p.form == id).unwrap()
    }

    fn pose(&self, s: Sample) -> (glam::Vec3, f32, Activity) {
        let p = self.package(s.package);
        let feet = nav::from_nav(s.waypoint.pos);
        if let Some(seat) = self.seats.get(&p.form).filter(|_| !s.travelling) {
            let meal = p.procedures.iter().any(|name| name == "Eat") && p.template == "Eat";
            return self.chair_motion.pose_at(feet, nav::from_nav(native(seat.pos)), -seat.rot[2],
                -self.markers[&p.form].rot[2], s.settled_ticks, s.until_switch, meal);
        }
        let (yaw, activity) = if s.travelling {
            ((-s.direction.x).atan2(s.direction.y), Activity::Stand)
        } else {
            let activity = if p.idle_events.iter().any(|s| s == "idle_A_sway_fastTrans") {
                Activity::Sway
            } else { Activity::Stand };
            (-self.markers[&p.form].rot[2], activity)
        };
        (feet, yaw, activity)
    }

    fn read_tick(&self, saved: Option<ResidentState>, start: u64) -> Result<u64> {
        let Some(s) = saved else { return Ok(start) };
        if s.actor != self.person.home.form || self.schedule.sample(s.tick).package != s.package {
            return Err("saved resident no longer matches the installed schedule".into());
        }
        Ok(s.tick)
    }
}

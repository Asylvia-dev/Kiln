//! Published and missing playable collision at exterior coordinates where ownership changes sign.
use crate::{
    collision::Collision,
    world::{self, WorldFiles},
    Body, FLAG_SPRINT,
};
use glam::Vec2;
use kiln_core::player::{Ground, RADIUS};
use kiln_core::tune::{SPRINT_MULT, WALK_SPEED};

fn install() -> WorldFiles {
    WorldFiles::open(&world::find_data_dir(None).expect("Skyrim SE Data directory")).unwrap()
}

fn walking_body(ground: &Collision, start: Vec2) -> Body {
    let surface = ground.terrain(start.x, start.y).expect("fixture has LAND");
    let feet = ground.floor(start.x, surface + 0.5, start.y);
    let mut body = Body::at(ground, start.x, feet, start.y);
    body.streaming = true;
    body
}

fn compare(a: &Body, b: &Body, a_ground: &Collision, b_ground: &Collision) -> f32 {
    let feet = a.feet(1.0);
    let other = b.feet(1.0);
    let error = feet
        .distance(other)
        .max(a.eye(1.0).distance(b.eye(1.0)))
        .max(
            (a_ground.floor(feet.x, feet.y, feet.z) - b_ground.floor(other.x, other.y, other.z))
                .abs(),
        );
    assert!(
        error <= 0.002,
        "streamed {feet:?}, direct {other:?}, difference {error}"
    );
    assert_eq!(a.cur.on_ground, b.cur.on_ground);
    assert_eq!(a.cur.stamina, b.cur.stamina);
    assert_eq!(a.cur.vx, b.cur.vx);
    assert_eq!(a.cur.vz, b.cur.vz);
    error
}

#[test]
#[ignore = "reads four real Skyrim SE exterior tiles"]
fn both_diagonals_cross_four_tiles_at_world_origin() {
    let files = install();
    let direct = files.load_collision_rect((-3, -3), (2, 2)).unwrap();
    let mut tiled = files.load_collision(-2, -2, 1).unwrap();
    for key in [(-2, 1), (1, -2), (1, 1)] {
        tiled.add_chunk(key, files.load_collision(key.0, key.1, 1).unwrap());
    }
    let mut visited = std::collections::BTreeSet::new();
    let mut largest = 0.0f32;
    for start in [Vec2::new(-0.8, 0.8), Vec2::new(0.8, 0.8)] {
        let direction = -start.normalize();
        let yaw = (-direction.x).atan2(-direction.y);
        let mut candidate = walking_body(&tiled, start);
        let mut reference = walking_body(&direct, start);
        let expected = world::terrain_cell(-start.x, -start.y);
        visited.insert(world::terrain_cell(start.x, start.y));
        let mut closest = f32::MAX;
        for _ in 0..200 {
            assert!(candidate.tick(&tiled, 0., 1., yaw, 0));
            assert!(reference.tick(&direct, 0., 1., yaw, 0));
            largest = largest.max(compare(&candidate, &reference, &tiled, &direct));
            let pos = Vec2::new(candidate.cur.x, candidate.cur.z);
            closest = closest.min(pos.length());
            if world::terrain_cell(pos.x, pos.y) == expected && pos.dot(direction) > 0.6 {
                visited.insert(expected);
                break;
            }
        }
        assert!(
            visited.contains(&expected) && closest < RADIUS,
            "missed corner from {start} at {:?}, nearest {closest}",
            candidate.cur
        );
    }
    assert_eq!(visited.len(), 4);
    println!("origin diagonals: {visited:?}, max direct difference {largest:.5} m");
}

#[test]
#[ignore = "reads the installed Skyrim SE road"]
fn full_sprint_holds_at_missing_land_and_replays_after_publication() {
    let files = install();
    let direct = files.load_collision_rect((5, -10), (7, -5)).unwrap();
    let mut tiled = files.load_collision(6, -9, 1).unwrap();
    let start = Vec2::new(409.588, 416.060);
    let mut candidate = walking_body(&tiled, start);
    let mut reference = walking_body(&direct, start);
    let target = Vec2::new(402.380, 407.915);
    let direction = (target - start).normalize();
    let yaw = (-direction.x).atan2(-direction.y);
    let mut blocked = None;
    let mut largest = 0.0f32;
    for tick in 1..=240 {
        let safe = candidate.cur;
        if !candidate.tick(&tiled, 0., 1., yaw, FLAG_SPRINT) {
            let speed = Vec2::new(safe.vx, safe.vz).length();
            let max_speed = candidate.tune[WALK_SPEED] * candidate.tune[SPRINT_MULT];
            assert!(
                speed >= 0.995 * max_speed,
                "frontier approached at {speed}/{max_speed} m/s"
            );
            assert_eq!(world::terrain_cell(safe.x, safe.z), (6, -8));
            let safe_eye = candidate.eye(1.0);
            for _ in 0..60 {
                assert_eq!(candidate.cur, safe);
                assert!(candidate.feet(1.0).is_finite() && candidate.eye(1.0) == safe_eye);
                assert!(!candidate.tick(&tiled, 0., 1., yaw, FLAG_SPRINT));
            }
            assert_eq!(candidate.cur, safe);
            blocked = Some((tick, speed));
            break;
        }
        assert!(reference.tick(&direct, 0., 1., yaw, FLAG_SPRINT));
        largest = largest.max(compare(&candidate, &reference, &tiled, &direct));
    }
    let (tick, speed) = blocked.expect("sprint never reached missing LAND");
    tiled.add_chunk((6, -6), files.load_collision(6, -6, 1).unwrap());
    for _ in 0..30 {
        assert!(candidate.tick(&tiled, 0., 1., yaw, FLAG_SPRINT));
        assert!(reference.tick(&direct, 0., 1., yaw, FLAG_SPRINT));
        largest = largest.max(compare(&candidate, &reference, &tiled, &direct));
    }
    assert_eq!(
        world::terrain_cell(candidate.cur.x, candidate.cur.z),
        (6, -7)
    );
    println!("sprint: held from tick {tick} at {speed:.3} m/s for 60 retries, 30 supported steps after publish, max direct difference {largest:.5} m");
}

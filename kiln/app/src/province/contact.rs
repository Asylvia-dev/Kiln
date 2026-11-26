//! Independent native survey of the lighthouse's southwest wall and sewer's northwest wall.
//! The standalone walk tests a landmark in isolation. This replay uses every placed collider.
use crate::collision::Collision;
use glam::{Vec2, Vec3};
use kiln_core::player::{step_player, Ground, PState, RADIUS, STEP};
use kiln_core::tune::DEFAULTS;
use kiln_formats::exterior::Source;
use std::error::Error;

pub(super) fn verify(source: Source, ground: &Collision) -> Result<(), Box<dyn Error>> {
    if source == Source::Morrowind {
        // FRMR 0001BD76, RootCollisionNode vertex 0 of the three-axis tilted shack door.
        // Computed separately from installed NIF and ESM bytes in native Z/Y/X order.
        let corner = Vec3::new(-174.59403, 4.148014, 1064.2058);
        let mut error = f32::INFINITY;
        ground.tris_in_box(corner - 0.01, corner + 0.01, |tri| {
            for p in tri {
                error = error.min(p.distance(corner));
            }
        });
        if error > 0.002 {
            return Err(format!("tilted shack door misses surveyed corner by {error:.4} m").into());
        }
    }
    let (name, start, wall, native_height) = match source {
        Source::Morrowind => (
            "lighthouse",
            [-12850.719, -74637.684],
            [-12550.057, -74422.041],
            297.107,
        ),
        Source::Oblivion => (
            "sewer",
            [46604.573, 83313.985],
            [46901.558, 83017.000],
            338.203,
        ),
    };
    // Both installations use 64 units per yard. East/north is +X/-Z in render space.
    let metres = |[x, y]: [f32; 2]| Vec2::new(x, -y) * kiln_formats::UNIT_M;
    let (start, wall) = (metres(start), metres(wall));
    let direction = (wall - start).normalize();
    let yaw = (-direction.x).atan2(-direction.y);
    let land = ground
        .terrain(start.x, start.y)
        .ok_or("no LAND at wall approach")?;
    if (land - native_height * kiln_formats::UNIT_M).abs() > 0.02 {
        return Err(format!("{name} approach LAND at {land:.3} m misses native survey").into());
    }
    let mut body = PState {
        x: start.x,
        y: ground.floor(start.x, land, start.y),
        z: start.y,
        on_ground: 1.,
        ..Default::default()
    };
    let mut held = 0;
    for tick in 1..=160 {
        step_player(&mut body, 0., 1., yaw, 0, 1., ground, &DEFAULTS, crate::DT);
        let offset = wall - Vec2::new(body.x, body.z);
        let clearance = offset.dot(direction);
        let lateral = offset.perp_dot(direction).abs();
        let feet_gap = (body.y - ground.floor(body.x, body.y, body.z)).abs();
        if !clearance.is_finite()
            || clearance < RADIUS - 0.025
            || body.on_ground != 1.
            || !(feet_gap <= 0.02)
        {
            return Err(format!("{name} tick {tick}: clearance {clearance:.3} m, feet gap {feet_gap:.3} m, grounded {}", body.on_ground).into());
        }
        // The surveyed lighthouse panel spans -3.072..3.129 m along its tangent and
        // 1.306..8.481 m vertically. Nearby scenery nudges the player 0.44 m sideways.
        let on_panel = match source {
            Source::Morrowind => {
                lateral <= 3.07 && (1.306..=8.481).contains(&(body.y + STEP + RADIUS))
            }
            Source::Oblivion => lateral <= 0.1,
        };
        held = if (clearance - RADIUS).abs() <= 0.025 && on_panel {
            held + 1
        } else {
            0
        };
        if held == 34 {
            println!("PASS textured {name} wall: {tick} grounded ticks, {held} held, {clearance:.3} m clearance, {lateral:.3} m lateral offset");
            return Ok(());
        }
        if tick == 160 {
            return Err(format!("{name} full region: {held} held ticks, clearance {clearance:.3} m, lateral offset {lateral:.3} m").into());
        }
    }
    unreachable!()
}

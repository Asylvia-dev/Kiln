//! Installed TES3/TES4 walk proofs. Withhold only the landmark on the first trip:
//! the same inputs must carry a body sphere through a real face on that trip.

use crate::collision::Collision;
use crate::world::{ref_rotation, Part, Pbr, Surface, Vertex};
use glam::{Mat4, Vec2, Vec3};
use kiln_core::player::{step_player, PState, RADIUS, STEP};
use kiln_core::tune::DEFAULTS;
use kiln_formats::exterior::{Exterior, Land, Source};
use std::error::Error;
use std::path::PathBuf;
mod shot;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn solid(points: Vec<[f32; 3]>, indices: Vec<u32>) -> Part {
    let vertices = points
        .into_iter()
        .map(|pos| Vertex {
            pos,
            normal: [0., 1., 0.],
            uv: [0.; 2],
            color: [255; 4],
        })
        .collect();
    Part {
        vertices,
        indices,
        instances: vec![Mat4::IDENTITY],
        solid: true,
        mesh_key: None,
        lod_cells: vec![],
        texture: 0,
        normal: None,
        tangents: vec![],
        surface: Surface::PLAIN,
        alpha_test: None,
        two_sided: false,
        water: false,
        land: None,
        pbr: Pbr::NONE,
    }
}

fn metres(xyz: Vec3, unit: f32) -> Vec3 {
    Vec3::new(xyz.x, xyz.z, -xyz.y) * unit
}

fn terrain(scene: &Exterior, land: &Land) -> Part {
    let n = land.side;
    let span = scene.cell_units as f32;
    let spacing = span / (n - 1) as f32;
    let mut points = Vec::with_capacity(n * n);
    let mut indices = Vec::with_capacity(6 * (n - 1) * (n - 1));
    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            let pos = Vec3::new(
                land.cell.0 as f32 * span + x as f32 * spacing,
                land.cell.1 as f32 * span + y as f32 * spacing,
                land.heights[i],
            );
            points.push(metres(pos, scene.metres_per_unit).into());
            if x + 1 < n && y + 1 < n {
                let (sw, se, nw, ne) = (i as u32, (i + 1) as u32, (i + n) as u32, (i + n + 1) as u32);
                if (x + y) % 2 == 0 {
                    indices.extend([sw, se, ne, sw, ne, nw]);
                } else {
                    indices.extend([sw, se, nw, se, ne, nw]);
                }
            }
        }
    }
    solid(points, indices)
}

/// The installed face crossed by the terrain-only player. Keep its normal pointing
/// toward the start, independent of the artist's winding and the collision solver.
struct Crossing {
    point: Vec3,
    normal: Vec3,
    centre_height: f32,
    triangle: [Vec3; 3],
}

fn inside(p: Vec3, [a, b, c]: [Vec3; 3], n: Vec3) -> bool {
    [(a, b), (b, c), (c, a)]
        .iter()
        .all(|&(v, w)| (w - v).cross(p - v).dot(n) >= -1e-5)
}

fn first_crossing(from: Vec3, to: Vec3, faces: &[[Vec3; 3]]) -> Option<Crossing> {
    let mut first = None;
    let mut earliest = f32::INFINITY;
    for &[a, b, c] in faces {
        let winding = (b - a).cross(c - a).normalize_or_zero();
        if winding == Vec3::ZERO || winding.y.abs() > 0.65 {
            continue;
        }
        let delta = to - from;
        let approach = delta.dot(winding);
        if approach.abs() < 1e-7 {
            continue;
        }
        for height in [STEP + RADIUS, STEP + 3.0 * RADIUS] {
            let start = from + height * Vec3::Y;
            let t = (a - start).dot(winding) / approach;
            if !(0.0..=1.0).contains(&t) || t >= earliest {
                continue;
            }
            let p = start + delta * t;
            if inside(p, [a, b, c], winding) {
                earliest = t;
                first = Some(Crossing {
                    point: p,
                    normal: -approach.signum() * winding,
                    centre_height: height,
                    triangle: [a, b, c],
                });
            }
        }
    }
    first
}

fn feet(p: &PState) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn tick(p: &mut PState, yaw: f32, ground: &Collision, number: usize) -> Result<f32> {
    step_player(p, 0.0, 1.0, yaw, 0, 1.0, ground, &DEFAULTS, crate::DT);
    let support = ground
        .floor_normal(p.x, p.y, p.z)
        .ok_or_else(|| format!("tick {number}: no walkable triangle at {:?}", feet(p)))?
        .0;
    let gap = (p.y - support).abs();
    if !feet(p).is_finite() || p.on_ground != 1.0 || gap > 0.02 {
        return Err(format!(
            "tick {number}: feet {:?}, floor {support}, grounded {}",
            feet(p),
            p.on_ground
        )
        .into());
    }
    Ok(gap)
}

struct Survey {
    start: Vec2,
    wall: Vec2,
    start_height: f32,
}

fn walk(scene: &Exterior, survey: Survey, shot_path: Option<String>) -> Result<()> {
    let unit = scene.metres_per_unit;
    let to_sim = |v: Vec2| Vec2::new(v.x, -v.y) * unit;
    let start = to_sim(survey.start);
    let wall = to_sim(survey.wall);
    let forward = (wall - start).normalize();
    let through = wall + 2.5 * forward;
    let yaw = (-forward.x).atan2(-forward.y);
    let lands: Vec<_> = scene.lands.iter().map(|l| terrain(scene, l)).collect();
    let mut ground = Collision::from_parts((0, 0), &lands, vec![], Default::default());
    let y = ground
        .floor_normal(start.x, f32::MAX, start.y)
        .ok_or("no LAND at start")?
        .0;
    if (y - survey.start_height * unit).abs() > 0.01 {
        return Err(format!(
            "start LAND height {y:.4} m differs from the surveyed {:.4} m",
            survey.start_height * unit
        )
        .into());
    }
    let spawn = PState {
        x: start.x,
        y,
        z: start.y,
        on_ground: 1.0,
        ..PState::default()
    };

    let m = &scene.landmark;
    let rotation = ref_rotation(m.rotation);
    let place = |v| {
        metres(
            Vec3::from(m.position) + rotation * (Vec3::from(v) * m.scale),
            unit,
        )
    };
    let faces: Vec<_> = m.collision.iter().map(|f| f.map(place)).collect();
    let mut control = spawn;
    let mut crossing = None;
    let mut trace = Vec::new();
    while Vec2::new(control.x - start.x, control.z - start.y).dot(forward) < through.distance(start) {
        if trace.len() == 600 {
            return Err("LAND-only player could not complete the approach in ten seconds".into());
        }
        let previous = feet(&control);
        tick(&mut control, yaw, &ground, trace.len() + 1)?;
        if previous.distance(feet(&control)) >= RADIUS {
            return Err("control step exceeds body radius".into());
        }
        trace.push(control);
        if crossing.is_none() {
            crossing = first_crossing(previous, feet(&control), &faces);
        }
    }
    let hit = crossing.ok_or("LAND-only approach missed all landmark wall faces")?;
    if Vec2::new(hit.point.x, hit.point.z).distance(wall) > 0.10 {
        return Err(format!("landmark crossing {:?} missed surveyed wall {wall:?}", hit.point).into());
    }
    let clearance = |p: &PState| (feet(p) + hit.centre_height * Vec3::Y - hit.point).dot(hit.normal);
    if clearance(&control) > -1.0 {
        return Err("control did not clear the landmark face by one metre".into());
    }
    let points: Vec<_> = faces.into_iter().flatten().map(|p| p.to_array()).collect();
    let indices = (0..points.len() as u32).collect();
    ground.add_chunk(
        (1, 0),
        Collision::from_parts((1, 0), &[solid(points, indices)], vec![], Default::default()),
    );

    let mut p = spawn;
    let mut max_gap = 0f32;
    let mut at_wall = 0;
    let ticks = trace.len();
    for (i, control) in trace.iter().enumerate() {
        let t = i + 1;
        max_gap = max_gap.max(tick(&mut p, yaw, &ground, t)?);
        let gap = clearance(&p);
        if clearance(control) > RADIUS + 0.06 && p != *control {
            return Err(format!("tick {t}: player {:?} diverged from terrain-only control {:?} before reaching the wall; clearance {gap:.4} m", feet(&p), feet(control)).into());
        }
        if gap < RADIUS - 0.03 {
            return Err(format!(
                "tick {t}: body penetrated landmark plane, clearance {gap:.3} m at {:?}",
                feet(&p)
            )
            .into());
        }
        if gap <= RADIUS + 0.06 {
            at_wall += 1;
        } else {
            at_wall = 0;
        }
    }
    let progress = Vec2::new(p.x - start.x, p.z - start.y).dot(forward);
    if progress < 2.0 || at_wall < 20 {
        return Err(format!("walked {progress:.2} m, held against landmark for {at_wall} ticks, final clearance {:.3} m at {:?}", clearance(&p), feet(&p)).into());
    }
    let [a, b, c] = hit.triangle;
    let projected = feet(&p) + hit.centre_height * Vec3::Y - clearance(&p) * hit.normal;
    if !inside(projected, hit.triangle, (b - a).cross(c - a).normalize()) {
        return Err("final body centre projects outside the surveyed wall triangle".into());
    }
    // The visible wall and the authored collision hull are separate NIF shapes.
    // Compare their actual faces at the player's final contact, in world space.
    let visible_gap = m
        .visual
        .iter()
        .filter_map(|face| {
            let tri @ [a, b, c] = face.map(place);
            let normal = (b - a).cross(c - a).normalize_or_zero();
            if normal.dot(hit.normal).abs() < 0.9 {
                return None;
            }
            let offset = (projected - a).dot(normal);
            inside(projected - offset * normal, tri, normal).then_some(offset.abs())
        })
        .min_by(f32::total_cmp)
        .ok_or("no visible wall at the player's final contact")?;
    if visible_gap > 0.05 {
        return Err(format!("visible wall is {visible_gap:.3} m from the authored contact face").into());
    }
    println!("PASS visible wall at contact differs from its collision face by {visible_gap:.4} m");
    println!("PASS {ticks} grounded ticks, {progress:.2} m walked, {at_wall} final ticks pressing the face, body centre clearance {:.3} m, largest foot gap {max_gap:.4} m; LAND-only control passed {:.2} m behind the face",
        clearance(&p), -clearance(&control));
    if let Some(path) = shot_path {
        let points: Vec<_> = m.visual.iter().flatten().map(|&v| place(v).to_array()).collect();
        let indices = (0..points.len() as u32).collect();
        shot::render(
            std::path::Path::new(&path),
            lands,
            solid(points, indices),
            scene.source,
        )?;
    }
    Ok(())
}

pub fn run(source: Source, data: Option<String>, shot: Option<String>) -> Result<()> {
    // Native east/north survey points, independent of the reader's placement transform.
    let (variable, default, survey) = match source {
        Source::Morrowind => ("MORROWIND_DATA", "E:/SteamLibrary/steamapps/common/Morrowind/Data Files", Survey {
            start: Vec2::new(-12850.719, -74637.684), wall: Vec2::new(-12550.057, -74422.041),
            start_height: 297.107,
        }),
        Source::Oblivion => ("OBLIVION_DATA", "E:/SteamLibrary/steamapps/common/Oblivion Remastered/OblivionRemastered/Content/Dev/ObvData/Data", Survey {
            start: Vec2::new(46604.573, 83313.985), wall: Vec2::new(46901.558, 83017.000),
            start_height: 338.203,
        }),
    };
    let data = data
        .map(PathBuf::from)
        .or_else(|| std::env::var_os(variable).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(default));
    println!("Reading {}", data.display());
    let scene = match source {
        Source::Morrowind => kiln_formats::tes3::exterior(&data)?,
        Source::Oblivion => kiln_formats::tes4::exterior(&data)?,
    };
    scene.report()?;
    walk(&scene, survey, shot)
}

//! Select a classic install, validate its start cell and enter the ordinary Kiln window.
mod contact;
use crate::{province_scene, world::WorldData, Body, Collision};
use kiln_core::player::Ground;
use kiln_formats::exterior::{Region, Source};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub fn data_dir(source: Source, arg: Option<String>) -> PathBuf {
    let (variable, default) = match source {
        Source::Morrowind => ("MORROWIND_DATA", "E:/SteamLibrary/steamapps/common/Morrowind/Data Files"),
        Source::Oblivion => ("OBLIVION_DATA", "E:/SteamLibrary/steamapps/common/Oblivion Remastered/OblivionRemastered/Content/Dev/ObvData/Data"),
    };
    arg.map(PathBuf::from)
        .or_else(|| std::env::var_os(variable).map(PathBuf::from))
        .unwrap_or_else(|| default.into())
}

pub fn start_cell(source: Source) -> (i32, i32) {
    match source {
        Source::Morrowind => (-2, -10),
        Source::Oblivion => (11, 20),
    }
}

/// Bring the equipped Kiln player from the user's Skyrim install. This needs only
/// the avatar archives; indexing Skyrim's world would load an unrelated province.
pub fn avatar(
    gpu: &mut crate::Gpu,
    ground: &Collision,
    body: &Body,
    cam: &crate::Camera,
    tune: &crate::tuning::Tuning,
) -> Option<crate::interiors::IndoorAvatar> {
    let path = crate::world::find_data_dir(None)?;
    let order = kiln_formats::loadorder::LoadOrder::open(&path).ok()?;
    let archives = crate::world::open_assets(&order).ok()?;
    let mut avatar = crate::interiors::IndoorAvatar::load(&archives, ground, body, cam, tune)
        .map_err(|e| eprintln!("kiln: could not load equipped player: {e}"))
        .ok()?;
    avatar.upload(gpu);
    Some(avatar)
}

pub struct Start {
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub pitch: f32,
}

fn start(region: &Region) -> Start {
    // East/north in the game's units. Frame the lighthouse from the town side and
    // the sewer mouth from the lakeshore; a custom cell starts near its centre.
    let coord = region.centre;
    let (x, y, target_x, target_y, pitch) = if coord == start_cell(region.source) {
        match region.source {
            Source::Morrowind => (-11070., -75520., -12286., -74342., 12.0_f32),
            Source::Oblivion => (47580., 83200., 46957., 82844., 5.0_f32),
        }
    } else {
        let x = (coord.0 as f32 + 0.5) * region.cell_units as f32;
        let y = (coord.1 as f32 + 0.5) * region.cell_units as f32;
        (x, y, x, y + 100., 0.)
    };
    Start {
        x: x * region.metres_per_unit,
        z: -y * region.metres_per_unit,
        yaw: (x - target_x).atan2(target_y - y),
        pitch: pitch.to_radians(),
    }
}

fn survey_land(region: &Region) -> Result<()> {
    let cells: BTreeMap<_, _> = region
        .lands
        .iter()
        .map(|l| (l.grid.cell, &l.grid))
        .collect();
    let mut seams = 0;
    let mut max_gap = 0.0_f32;
    let mut weight_error = 0.0_f32;
    for land in &region.lands {
        let grid = &land.grid;
        let (x, y) = grid.cell;
        let n = grid.side;
        for (cell, east) in [((x + 1, y), true), ((x, y + 1), false)] {
            if let Some(neighbor) = cells.get(&cell) {
                if n != neighbor.side {
                    return Err("adjacent LANDs use different grids".into());
                }
                for i in 0..n {
                    let (a, b) = if east {
                        (i * n + n - 1, i * n)
                    } else {
                        ((n - 1) * n + i, i)
                    };
                    max_gap = max_gap.max((grid.heights[a] - neighbor.heights[b]).abs());
                }
                seams += 1;
            }
        }
        for p in &land.patches {
            let mut sums = vec![0.0; p.side * p.side];
            for layer in &p.layers {
                if layer.weights.len() != sums.len() {
                    return Err("incomplete paint patch".into());
                }
                for (sum, &weight) in sums.iter_mut().zip(&layer.weights) {
                    if !(0.0..=1.0).contains(&weight) {
                        return Err("invalid paint weight".into());
                    }
                    *sum += weight;
                }
            }
            for sum in sums {
                weight_error = weight_error.max((sum - 1.).abs());
            }
        }
    }
    println!("{seams} LAND edges, largest height gap {max_gap:.5} native units, largest paint weight sum error {weight_error:.6}");
    if max_gap > 0.01 || weight_error > 0.001 {
        return Err("installed LAND seam or paint contribution check failed".into());
    }
    Ok(())
}

/// Check the dependencies of actual placements, including placements whose model failed.
/// Counting textures in an archive would also pass if the loader stopped reading the cell.
fn audit(region: &Region) -> Result<()> {
    survey_land(region)?;
    let centre = region.centre;
    let cell = region
        .lands
        .iter()
        .find(|l| l.grid.cell == centre)
        .ok_or("no central LAND")?;
    let lands: BTreeSet<_> = region.lands.iter().map(|l| l.grid.cell).collect();
    let mut missing = BTreeSet::new();
    let mut land_paths = BTreeSet::new();
    for patch in &cell.patches {
        for layer in &patch.layers {
            land_paths.insert(layer.texture.as_str());
            if !region.textures.contains_key(&layer.texture) {
                missing.insert(format!(
                    "LAND patch {:?} -> {}",
                    patch.origin, layer.texture
                ));
            }
        }
    }
    let mut models = BTreeMap::<&str, Vec<u32>>::new();
    for p in region.placements.iter().filter(|p| p.cell == centre) {
        models.entry(&p.model).or_default().push(p.reference);
    }
    let references: usize = models.values().map(Vec::len).sum();
    let mut base_paths = BTreeSet::new();
    let mut untextured = 0;
    for (&path, refs) in &models {
        let Some(model) = region.models.get(path) else {
            missing.insert(format!("{path}, refs {refs:08X?}: model unavailable"));
            continue;
        };
        for shape in &model.shapes {
            if let Some(key) = &shape.texture {
                base_paths.insert(key.as_str());
                if !region.textures.contains_key(key) {
                    missing.insert(format!(
                        "{path} / {} -> {key}, refs {refs:08X?}",
                        shape.name
                    ));
                }
            } else {
                untextured += 1;
            }
        }
    }
    for problem in region.issues.iter().filter(|p| p.cell == centre) {
        println!("  {:?} {}: {}", problem.cell, problem.asset, problem.reason);
    }
    for item in &missing {
        println!("  missing {item}");
    }
    println!("{} {:?}: {} LANDs, {} central LAND textures, {} central refs, {} models, {} mesh base textures, {} shapes without a base slot, {} missing dependencies",
        region.source.edition(), centre, lands.len(), land_paths.len(), references, models.len(), base_paths.len(), untextured, missing.len());
    if centre == start_cell(region.source) {
        for dy in -2..=2 {
            for dx in -2..=2 {
                if !lands.contains(&(centre.0 + dx, centre.1 + dy)) {
                    return Err(format!("missing LAND at offset ({dx}, {dy})").into());
                }
            }
        }
        let landmark = match region.source {
            Source::Morrowind => 0x0001bd6a,
            Source::Oblivion => 0x00181cba,
        };
        let placed = region
            .placements
            .iter()
            .find(|p| p.reference == landmark && p.cell == centre)
            .ok_or("landmark absent from central placements")?;
        let model = region
            .models
            .get(&placed.model)
            .ok_or("missing landmark mesh")?;
        if model.collision.is_empty()
            || !model.shapes.iter().any(|s| {
                s.texture
                    .as_ref()
                    .is_some_and(|t| region.textures.contains_key(t))
            })
        {
            return Err("landmark needs installed collision and a decoded base map".into());
        }
        // Independent ESM inventories include local and persistent references and exclude
        // editor-only markers, levelled lists and bases with no directly placed model.
        let expected = match region.source {
            Source::Morrowind => (193, 64, 4, 76, 1),
            Source::Oblivion => (170, 47, 11, 44, 1),
        };
        let actual = (
            references,
            models.len(),
            land_paths.len(),
            base_paths.len(),
            untextured,
        );
        if actual != expected {
            return Err(format!("central refs, models, LAND maps, mesh base maps and untextured shapes: expected {expected:?}, found {actual:?}").into());
        }
    }
    if !missing.is_empty() {
        return Err("central texture or geometry dependencies failed".into());
    }
    Ok(())
}

pub fn load(
    source: Source,
    data: &Path,
    cell: (i32, i32),
    check: bool,
) -> Result<(WorldData, Start)> {
    let region = match source {
        Source::Morrowind => kiln_formats::tes3::region(data, cell, 2)?,
        Source::Oblivion => kiln_formats::tes4::region(data, cell, 2)?,
    };
    if check {
        audit(&region)?;
    }
    let start = start(&region);
    Ok((province_scene::build(region)?, start))
}

pub fn walk(
    source: Source,
    cell: (i32, i32),
    ground: &Collision,
    body: &mut Body,
    heading: f32,
) -> Result<()> {
    if cell == start_cell(source) {
        contact::verify(source, ground)?;
    }
    let from = body.feet(1.);
    let mut grounded = 0;
    body.streaming = true;
    for _ in 0..60 {
        if !body.tick(ground, 0., 1., heading, 0) {
            return Err("player left decoded LAND".into());
        }
        grounded += (body.cur.on_ground > 0.5) as usize;
    }
    let end = body.feet(1.);
    let distance = (end - from).with_y(0.).length();
    let support = ground.floor(end.x, end.y, end.z);
    if distance < 1. || grounded < 45 || !support.is_finite() || (support - end.y).abs() > 0.1 {
        return Err(format!(
            "window spawn walk: {from:.2} to {end:.2}, grounded {grounded}/60, floor {support:.2}"
        )
        .into());
    }
    println!("PASS playable spawn {from:.2}, walked {distance:.2} m, {grounded}/60 grounded ticks on the textured scene");
    Ok(())
}

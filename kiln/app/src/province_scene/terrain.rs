use super::{normal_map, part, Result};
use crate::world::{surf, LandPart, LandTexture, Pbr, Vertex, WorldData, LAND_SLOTS};
use glam::Vec3;
use kiln_formats::exterior::{PaintPatch, PaintedLand, Source};
use std::collections::HashMap;

type Cell = (i32, i32);

/// Read a height on either side of the cell edge for a seamless centred-difference normal.
/// At the outside of the loaded region use a one-sided derivative.
fn sample(lands: &HashMap<Cell, &PaintedLand>, land: &PaintedLand, x: i32, y: i32) -> Option<f32> {
    let last = land.grid.side as i32 - 1;
    let offset = |i| {
        if i < 0 {
            -1
        } else if i > last {
            1
        } else {
            0
        }
    };
    let (dx, dy) = (offset(x), offset(y));
    let grid = if (dx, dy) == (0, 0) {
        &land.grid
    } else {
        &lands
            .get(&(land.grid.cell.0 + dx, land.grid.cell.1 + dy))?
            .grid
    };
    grid.heights
        .get((y - dy * last) as usize * grid.side + (x - dx * last) as usize)
        .copied()
}

fn slope(lo: Option<f32>, mid: f32, hi: Option<f32>, step: f32) -> f32 {
    match (lo, hi) {
        (Some(a), Some(b)) => (b - a) / (2.0 * step),
        (Some(a), None) => (mid - a) / step,
        (None, Some(b)) => (b - mid) / step,
        _ => 0.,
    }
}

fn water(world: &mut WorldData, cell: Cell, width: f32, level: f32) {
    let (x0, x1) = (cell.0 as f32 * width, (cell.0 + 1) as f32 * width);
    let (z0, z1) = (-(cell.1 + 1) as f32 * width, -cell.1 as f32 * width);
    world.water.push((x0, x1, z0, z1, level));
    let vertices = [
        [x0, level, z1],
        [x1, level, z1],
        [x1, level, z0],
        [x0, level, z0],
    ]
    .into_iter()
    .map(|pos| Vertex {
        pos,
        normal: [0., 1., 0.],
        uv: [0.; 2],
        color: [255; 4],
    })
    .collect();
    let mut p = part(vertices, vec![0, 1, 2, 0, 2, 3]);
    p.water = true;
    p.two_sided = true;
    p.surface.flags = surf::WATER | surf::TWO_SIDED;
    world.parts.push(p);
}

/// Keep every material even if the whole patch exceeds the GPU palette. Smaller
/// rectangles share the same original weight samples and the same triangle diagonals.
fn draw_patch(
    world: &mut WorldData,
    patch: &PaintPatch,
    vertices: &[Vertex],
    slots: &[usize],
    lo: [usize; 2],
    hi: [usize; 2],
) -> Result<()> {
    let n = patch.side;
    let samples = || (lo[1]..=hi[1]).flat_map(|y| (lo[0]..=hi[0]).map(move |x| y * n + x));
    let active: Vec<_> = patch
        .layers
        .iter()
        .enumerate()
        .filter(|(_, layer)| samples().any(|v| layer.weights[v] > 0.))
        .collect();
    if active.len() > LAND_SLOTS {
        let axis = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
        let mid = (lo[axis] + hi[axis]) / 2;
        if mid == lo[axis] {
            return Err(format!("{} painted layers overlap one LAND quad", active.len()).into());
        }
        let (mut end, mut begin) = (hi, lo);
        end[axis] = mid;
        begin[axis] = mid;
        draw_patch(world, patch, vertices, slots, lo, end)?;
        return draw_patch(world, patch, vertices, slots, begin, hi);
    }
    let width = hi[0] - lo[0] + 1;
    let mut indices = Vec::with_capacity(6 * (width - 1) * (hi[1] - lo[1]));
    for y in lo[1]..hi[1] {
        for x in lo[0]..hi[0] {
            let sw = ((y - lo[1]) * width + x - lo[0]) as u32;
            let (se, nw, ne) = (sw + 1, sw + width as u32, sw + width as u32 + 1);
            if (x + y + patch.origin[0] + patch.origin[1]) % 2 == 0 {
                indices.extend([sw, se, ne, sw, ne, nw]);
            } else {
                indices.extend([sw, se, nw, se, ne, nw]);
            }
        }
    }
    let palette = active.iter().map(|(i, _)| slots[*i]).collect();
    let mut weights = Vec::with_capacity(width * (hi[1] - lo[1] + 1));
    for v in samples() {
        let mut packed = [0u8; LAND_SLOTS];
        for (index, (_, layer)) in active.iter().enumerate() {
            packed[index] = (255.0 * layer.weights[v].clamp(0., 1.)).round() as u8;
        }
        if packed.iter().all(|&w| w == 0) {
            return Err(format!(
                "LAND paint has no contribution at patch {:?}, sample {v}",
                patch.origin
            )
            .into());
        }
        weights.push(packed);
    }
    let mut p = part(samples().map(|i| vertices[i]).collect(), indices);
    p.land = Some(LandPart { weights, palette });
    p.solid = true;
    world.parts.push(p);
    Ok(())
}

pub(super) fn add(
    world: &mut WorldData,
    lands: &[PaintedLand],
    source: Source,
    cell: f32,
    unit: f32,
    textures: &HashMap<String, usize>,
) -> Result<()> {
    let neighbours: HashMap<_, _> = lands.iter().map(|l| (l.grid.cell, l)).collect();
    let mut materials = HashMap::new();
    // OpenMW's getTextureTileCount: TES3 has 16 tiles per CELL, TES4 six per quadrant side.
    let repeats = match source {
        Source::Morrowind => 16.,
        Source::Oblivion => 12.,
    };
    for land in lands {
        let grid = &land.grid;
        let step = cell / (grid.side - 1) as f32;
        let grid_vertices: Vec<_> = grid
            .heights
            .iter()
            .enumerate()
            .map(|(i, &h)| {
                let (x, y) = ((i % grid.side) as i32, (i / grid.side) as i32);
                let dx = slope(
                    sample(&neighbours, land, x - 1, y),
                    h,
                    sample(&neighbours, land, x + 1, y),
                    step,
                );
                let dy = slope(
                    sample(&neighbours, land, x, y - 1),
                    h,
                    sample(&neighbours, land, x, y + 1),
                    step,
                );
                let gx = grid.cell.0 as f32 * cell + x as f32 * step;
                let gy = grid.cell.1 as f32 * cell + y as f32 * step;
                let [r, g, b] = land.colors.get(i).copied().unwrap_or([255; 3]);
                Vertex {
                    pos: [gx * unit, h * unit, -gy * unit],
                    normal: Vec3::new(-dx, 1., dy).normalize().to_array(),
                    uv: [gx / cell * repeats, -gy / cell * repeats],
                    color: [r, g, b, 255],
                }
            })
            .collect();
        for patch in &land.patches {
            let n = patch.side;
            if n < 2
                || patch
                    .origin
                    .iter()
                    .any(|&v| v.checked_add(n).is_none_or(|end| end > grid.side))
                || patch.layers.iter().any(|l| l.weights.len() != n * n)
            {
                return Err(format!(
                    "invalid LAND paint grid at {:?} {:?}",
                    grid.cell, patch.origin
                )
                .into());
            }
            let mut palette = Vec::with_capacity(patch.layers.len());
            for layer in &patch.layers {
                let id = materials.entry(&layer.texture).or_insert_with(|| {
                    let id = world.land_textures.len();
                    world.land_textures.push(LandTexture {
                        diffuse: textures.get(&layer.texture).copied().unwrap_or(0),
                        normal: normal_map(&layer.texture, textures),
                        pbr: Pbr::NONE,
                        grass: 0.,
                        stones: 0.,
                        snow: 0,
                    });
                    id
                });
                palette.push(*id);
            }
            let local: Vec<_> = (0..n * n)
                .map(|i| {
                    grid_vertices[(patch.origin[1] + i / n) * grid.side + patch.origin[0] + i % n]
                })
                .collect();
            draw_patch(world, patch, &local, &palette, [0, 0], [n - 1, n - 1])?;
        }
        if let Some(level) = land.water {
            water(world, grid.cell, cell * unit, level * unit);
        }
    }
    Ok(())
}

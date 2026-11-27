//! A spatial contact sheet of real exterior views, one production-rendered 3x3 neighborhood
//! per authored 12x12 region. Empty squares have no authored LAND.
use crate::collision::Collision;
use crate::gpu::{write_png, Camera, Gpu};
use crate::regions::{self, REGION};
use crate::world::WorldFiles;
use glam::{Vec2, Vec3};
use kiln_core::player::Ground;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

type Coord = (i32, i32);
const CELL: f32 = 4096.0 * kiln_formats::UNIT_M;
const TILE: (u32, u32) = (320, 180);
const CAPTION: u32 = 16;

fn representatives(files: &WorldFiles, selected: Option<Coord>) -> BTreeMap<Coord, Coord> {
    let mut regions = BTreeMap::<Coord, Coord>::new();
    for cell in files.land_cells() {
        let region = regions::region(cell);
        if selected.is_some_and(|r| r != region) {
            continue;
        }
        // Cell centres nearest the centre of the region; coordinate order settles ties.
        let rank = |(x, y): Coord| {
            let dx = 2 * (x - region.0 * REGION) + 1 - REGION;
            let dy = 2 * (y - region.1 * REGION) + 1 - REGION;
            (dx * dx + dy * dy, x, y)
        };
        let nearest = regions.entry(region).or_insert(cell);
        if rank(cell) < rank(*nearest) {
            *nearest = cell;
        }
    }
    regions
}

/// The highest solid face above this point, including downward-facing ceilings and steep
/// cliff faces that the walking floor deliberately excludes.
fn overhead(ground: &Collision, eye: Vec3) -> bool {
    let p = Vec2::new(eye.x, eye.z);
    let mut hit = false;
    ground.tris_in_box(eye, eye + Vec3::Y * 1000.0, |[a, b, c]| {
        let xz = |v: Vec3| Vec2::new(v.x, v.z);
        let (ab, ac, ap) = (xz(b - a), xz(c - a), p - xz(a));
        let det = ab.perp_dot(ac);
        if det.abs() < 1e-7 {
            return;
        }
        let (u, v) = (ap.perp_dot(ac) / det, ab.perp_dot(ap) / det);
        let y = a.y + u * (b.y - a.y) + v * (c.y - a.y);
        hit |= u >= 0.0 && v >= 0.0 && u + v <= 1.0 && y > eye.y;
    });
    hit
}

struct View {
    camera: Camera,
    feet: f32,
    wet: bool,
}

fn viewpoints(ground: &Collision, cell: Coord) -> Result<Vec<View>, Box<dyn Error>> {
    let mut candidates = Vec::new();
    for iz in 1i32..=9 {
        for ix in 1i32..=9 {
            let x = (cell.0 as f32 + ix as f32 / 10.0) * CELL;
            let z = -(cell.1 as f32 + iz as f32 / 10.0) * CELL;
            let Some(land) = ground.terrain(x, z) else {
                continue;
            };
            let water = ground.water(x, z);
            if !land.is_finite() || water.is_nan() {
                continue;
            }
            let triangle = ground
                .surfaces_at(x, z)
                .into_iter()
                .find(|y| y.is_finite() && *y >= land - 0.02);
            let feet = ground.floor(x, triangle.unwrap_or(land), z);
            if !feet.is_finite() {
                continue;
            }
            let wet = water > feet + 0.1;
            let eye = Vec3::new(x, feet.max(water) + 1.7, z);
            let rank = (
                overhead(ground, eye),
                wet,
                triangle.is_none(),
                (ix - 5).pow(2) + (iz - 5).pow(2),
                iz,
                ix,
            );
            candidates.push((rank, eye, feet, wet));
        }
    }
    candidates.sort_by_key(|c| c.0);
    let mut views: Vec<View> = Vec::new();
    for (_, eye, feet, wet) in candidates {
        if views
            .iter()
            .any(|v| v.camera.pos.distance(eye) < CELL * 0.25)
        {
            continue;
        }
        let mut best_view = None;
        // Open sea photographs face inland. On dry ground prefer a clear view over the
        // neighborhood. Test nearby ceilings as well as the walkable floor.
        let inward = eye.x.atan2(eye.z);
        for i in 0..8 {
            let yaw = inward + i as f32 * std::f32::consts::FRAC_PI_4;
            let dir = Vec2::new(-yaw.sin(), -yaw.cos());
            let mut obstruction = -1.0f32;
            let mut covered = 0;
            for d in [3.0, 8.0, 16.0, 32.0, 48.0] {
                let (x, z) = (eye.x + dir.x * d, eye.z + dir.y * d);
                let floor = ground.terrain(x, z).unwrap_or(eye.y);
                let top = ground.surfaces_at(x, z).first().copied().unwrap_or(floor);
                obstruction = obstruction.max((top.max(floor).max(ground.water(x, z)) - eye.y) / d);
                if d <= 16.0 && overhead(ground, Vec3::new(x, eye.y, z)) {
                    covered += 1;
                }
            }
            let score = covered as f32 * 3.0 + obstruction.clamp(-1.0, 2.0);
            if best_view.is_none_or(|(best, _)| score < best) {
                best_view = Some((score, yaw));
            }
        }
        let camera = Camera {
            pos: eye,
            yaw: best_view.unwrap().1,
            pitch: -0.10,
            fov_y: 68f32.to_radians(),
        };
        views.push(View { camera, feet, wet });
        if views.len() == 6 {
            break;
        }
    }
    if views.is_empty() {
        return Err(format!("no supported camera position in LAND {cell:?}").into());
    }
    Ok(views)
}

// A camera inside a rock can still produce a nonuniform image. For a daylight outdoor
// view demand some lit pixels near the horizon; try another supported point in the same cell.
fn daylight(pixels: &[u8], w: u32, h: u32) -> usize {
    pixels[..(w * h / 2 * 4) as usize]
        .chunks_exact(4)
        .filter(|p| u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2]) >= 300)
        .count()
}

// Only signed integer coordinates are printed on the sheet. Three by five pixel glyphs.
fn label(canvas: &mut [u8], width: u32, x: u32, y: u32, region: Coord) {
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    for (column, ch) in format!("{},{}", region.0, region.1).bytes().enumerate() {
        let glyph = match ch {
            b'-' => [0, 0, 7, 0, 0],
            b',' => [0, 0, 0, 2, 4],
            _ => DIGITS[(ch - b'0') as usize],
        };
        for (row, bits) in glyph.iter().enumerate() {
            for bit in 0..3 {
                if bits & (4 >> bit) == 0 {
                    continue;
                }
                for dy in 0..2 {
                    for dx in 0..2 {
                        let px = x + column as u32 * 8 + bit * 2 + dx;
                        let py = y + row as u32 * 2 + dy;
                        let p = (py * width + px) as usize * 4;
                        canvas[p..p + 4].copy_from_slice(&[225, 228, 230, 255]);
                    }
                }
            }
        }
    }
}

pub(crate) fn run(data: &Path, selected: Option<Coord>, out: &Path) -> Result<(), Box<dyn Error>> {
    let files = crate::modes::open_check_world(data);
    let regions = representatives(&files, selected);
    if regions.is_empty() {
        return Err(format!("no authored LAND for region selection {selected:?}").into());
    }
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or("no offscreen GPU adapter")?;
    let mut gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    let mut uploader = gpu.stream_uploader();
    let (tw, th) = if selected.is_some() {
        (1600, 900)
    } else {
        TILE
    };
    let (min_x, max_x, min_y, max_y) = regions
        .keys()
        .fold((i32::MAX, i32::MIN, i32::MAX, i32::MIN), |a, &(x, y)| {
            (a.0.min(x), a.1.max(x), a.2.min(y), a.3.max(y))
        });
    let row_height = if selected.is_some() { th } else { th + CAPTION };
    let (width, height) = (
        (max_x - min_x + 1) as u32 * tw,
        (max_y - min_y + 1) as u32 * row_height,
    );
    let mut sheet = vec![0u8; (width * height * 4) as usize];
    for p in sheet.chunks_exact_mut(4) {
        p.copy_from_slice(&[21, 24, 27, 255]);
    }

    // Seed the same complete province backdrop the player carries. Its coarse LOD stays
    // resident as the one detailed neighborhood moves. Start near the map's centre.
    let mut samples: Vec<_> = regions.into_iter().collect();
    let first = samples
        .iter()
        .enumerate()
        .min_by_key(|(_, (_, (x, y)))| x * x + y * y)
        .unwrap()
        .0;
    samples.swap(0, first);
    let total = samples.len();
    println!("kiln: {total} region views, {tw}x{th} per sample, north up, labels are 12x12 region coordinates");
    let mut previous = None;
    let mut failed = Vec::new();
    let mut backdrop = false;
    for (i, (region, cell)) in samples.into_iter().enumerate() {
        if let Some(key) = previous.take() {
            drop(gpu.remove_chunk(key));
        }
        let x = (region.0 - min_x) as u32 * tw;
        let y = (max_y - region.1) as u32 * row_height;
        if selected.is_none() {
            label(&mut sheet, width, x + 5, y + th + 3, region);
        }
        let mut render = || -> Result<(), Box<dyn Error>> {
            let (world, ground) = if backdrop {
                files
                    .load_chunk(cell.0, cell.1, 1)?
                    .ok_or("authored 3x3 neighborhood missing from near loader")?
            } else {
                let w = files.load_start(cell.0, cell.1, 1)?;
                let g = Collision::build(&w);
                (w, g)
            };
            if !world.terrain.contains_key(&cell) || !world.parts.iter().any(|p| p.land.is_some()) {
                return Err("sample missing indexed LAND or terrain draw parts".into());
            }
            let cameras = viewpoints(&ground, cell)?;
            drop(ground);
            let tile = uploader.prepare(&world);
            drop(world);
            gpu.set_chunk(cell, tile);
            backdrop = true;
            previous = Some(cell);
            let mut best = None;
            for view in cameras {
                let pixels = gpu.capture(&view.camera, tw, th);
                let score = daylight(&pixels, tw, th);
                if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    best = Some((score, view, pixels));
                }
                if score >= (tw * th / 20) as usize {
                    break;
                }
            }
            let (score, View { camera, feet, wet }, pixels) = best.unwrap();
            if score < (tw * th / 100) as usize {
                eprintln!(
                    "kiln: region {region:?}, LAND {cell:?}: daylight view remains obstructed"
                );
            }
            if pixels.len() != (tw * th * 4) as usize
                || pixels.chunks_exact(4).all(|p| p[..3] == pixels[..3])
            {
                return Err("offscreen renderer returned an empty or uniform frame".into());
            }
            for (row, src) in pixels.chunks_exact(tw as usize * 4).enumerate() {
                let start = ((y + row as u32) * width + x) as usize * 4;
                sheet[start..start + src.len()].copy_from_slice(src);
            }
            println!("kiln: region view {}/{} {:?}, LAND {:?}, eye ({:.2}, {:.2}, {:.2}), floor {:.2} m, {}, live world {} MiB",
                i+1, total, region, cell, camera.pos.x, camera.pos.y, camera.pos.z, feet,
                if wet { "above water" } else { "dry" }, gpu.resident_bytes() >> 20);
            Ok(())
        };
        if let Err(error) = render() {
            eprintln!("kiln: region {region:?}, LAND {cell:?} failed: {error}");
            failed.push(region);
        }
    }
    write_png(out, width, height, &sheet)?;
    println!(
        "kiln: rendered {}/{} representative regions, {}x{} -> {}",
        total - failed.len(),
        total,
        width,
        height,
        out.display()
    );
    if !failed.is_empty() {
        return Err(format!("rendered region failures: {failed:?}").into());
    }
    Ok(())
}

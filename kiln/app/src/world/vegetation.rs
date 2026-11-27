//! Low, broken tussocks for open tundra. The backdrop owns them once, so a worker
//! publishing or retiring a playable tile never removes a whole field at once.
use super::*;

/// A strip represents several adjacent crowns of the same installed grass. Its root
/// stores the coarse LAND height and the correction to the detailed triangle.
pub(super) struct Clump {
    form: u32,
    batch: (i32, i32),
    root: Vec3,
    fine_delta: f32,
    normal: [i8; 4],
    half_width: f32,
    height: f32,
    variation: f32,
}

fn tundra_list(ix: &esm::MergedIndex, ltex: u32) -> Option<&[u32]> {
    let list = ix.ltex_grass().get(&ltex)?;
    let txst = ix.ltex_txst().get(&ltex)?;
    let texture = ix.txst_diffuse().get(txst)?.rsplit(['\\', '/']).next()?;
    (texture.eq_ignore_ascii_case("tundra01.dds")
        || texture.eq_ignore_ascii_case("tundra02.dds")
        || texture.eq_ignore_ascii_case("fieldgrass01.dds")
        || texture.eq_ignore_ascii_case("fieldgrass02.dds"))
    .then_some(list)
}

// Evaluate the same diagonal and vertex heights as the corresponding LAND mesh.
fn ground(heights: &[f32], x: f32, y: f32, stride: usize) -> (f32, Vec3) {
    let step = stride as f32;
    let (i, j) = ((x / step) as usize * stride, (y / step) as usize * stride);
    let (fx, fy) = ((x - i as f32) / step, (y - j as f32) / step);
    let at = |dx, dy| heights[(j + dy) * 33 + i + dx];
    let (a, b, c, d) = (at(0, 0), at(stride, 0), at(0, stride), at(stride, stride));
    let (dx, dy) = if fx >= fy { (b - a, d - b) } else { (d - c, c - a) };
    let normal = Vec3::new(-dx, step * 128.0, dy).normalize();
    ((a + dx * fx + dy * fy) * UNIT_M, normal)
}

/// Smooth changes in the number and height of seed heads across a meadow. The
/// actual LTEX grass list, its paint opacity, water and GRAS slopes still gate every root.
fn patch(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let smooth = |s: f32| s * s * (3.0 - 2.0 * s);
    let (tx, ty) = (smooth(x - x.floor()), smooth(y - y.floor()));
    let row = |j| hash(ix, j, 31) * (1.0 - tx) + hash(ix + 1, j, 31) * tx;
    row(iy) * (1.0 - ty) + row(iy + 1) * ty
}

pub(super) fn sample(files: &WorldFiles, cell: (i32, i32), land: &esm::Land, stride: usize) -> Vec<Clump> {
    let ix = files.index();
    let mut result = Vec::new();
    let water = files.cell_water_m(cell).unwrap_or(f32::NEG_INFINITY);
    const SIDE: i32 = 13; // about 2.25 metres between candidate groups
    for q in 0..4 {
        let mut layers: Vec<_> = land.layers.iter().filter(|l| l.quadrant as usize == q).collect();
        if tundra_list(ix, land.base_tex[q]).is_none() && !layers.iter().any(|l| tundra_list(ix, l.ltex).is_some())
        {
            continue;
        }
        layers.sort_by_key(|l| std::cmp::Reverse(l.layer));
        for j in 0..SIDE {
            for i in 0..SIDE {
                let (kx, ky) =
                    (cell.0 * 2 * SIDE + (q as i32 % 2) * SIDE + i, cell.1 * 2 * SIDE + (q as i32 / 2) * SIDE + j);
                let (u, v) = (
                    ((i as f32 + hash(kx, ky, 1)) * 16.0 / SIDE as f32).min(15.9999),
                    ((j as f32 + hash(kx, ky, 2)) * 16.0 / SIDE as f32).min(15.9999),
                );
                let x = (q % 2 * 16) as f32 + u;
                let y = (q / 2 * 16) as f32 + v;
                let (tx, ty) = (u.fract(), v.fract());
                let k = v as usize * 17 + u as usize;
                let mut pick = hash(kx, ky, 3);
                let mut ltex = land.base_tex[q];
                for layer in &layers {
                    let a = &layer.opacity;
                    let alpha = (a[k] * (1.0 - tx) + a[k + 1] * tx) * (1.0 - ty)
                        + (a[k + 17] * (1.0 - tx) + a[k + 18] * tx) * ty;
                    if alpha >= 1.0 || pick < alpha {
                        ltex = layer.ltex;
                        break;
                    }
                    pick = (pick - alpha) / (1.0 - alpha);
                }
                let Some(list) = tundra_list(ix, ltex) else { continue };
                let form = list[(hash(kx, ky, 4) * list.len() as f32) as usize];
                let Some(grass) = ix.grass().get(&form) else { continue };
                let (east, north) =
                    ((cell.0 as f32 * 32.0 + x) * 128.0 * UNIT_M, (cell.1 as f32 * 32.0 + y) * 128.0 * UNIT_M);
                let meadow = patch(east / 14.0 + north / 48.0, north / 8.5);
                // Represent the aggregate of a number of native stands within each footprint.
                let cover = (meadow * 2.3 - 0.55).clamp(0.0, 1.0) * (grass.density as f32 / 25.0).min(1.0);
                if hash(kx, ky, 5) >= cover {
                    continue;
                }
                let (fine, normal) = ground(&land.heights, x, y, 1);
                let (coarse, _) = ground(&land.heights, x, y, stride);
                let slope = normal.y.acos().to_degrees();
                if fine.min(coarse) < water + 0.15
                    || slope < grass.min_slope as f32
                    || slope > grass.max_slope as f32
                {
                    continue;
                }
                let variation = hash(kx, ky, 8);
                let scale = 1.0 + (variation * 2.0 - 1.0) * grass.height_range.clamp(0.0, 0.65);
                result.push(Clump {
                    form,
                    batch: (cell.0.div_euclid(3), cell.1.div_euclid(3)),
                    root: Vec3::new(east, coarse, -north),
                    fine_delta: fine - coarse,
                    normal: [(normal.x * 127.0) as i8, (normal.y * 127.0) as i8, (normal.z * 127.0) as i8, 127],
                    half_width: 0.72 + meadow * 0.85 + variation * 0.65,
                    height: scale * (0.63 + meadow * 0.47),
                    variation,
                });
            }
        }
    }
    result
}

pub(super) fn append(ld: &mut Loader, ix: &esm::MergedIndex, plants: Vec<Clump>) -> usize {
    if std::env::var("KILN_DEBUG").is_ok_and(|v| v.split(',').any(|s| s.trim() == "nomeadow")) {
        return 0;
    }
    // Resolve the source NIF once per species. Its cutout and physical height supply
    // the silhouette, and many strips share one draw per species per 3 x 3 cells.
    let mut batches: BTreeMap<(u32, (i32, i32)), Vec<Clump>> = BTreeMap::new();
    for p in plants {
        batches.entry((p.form, p.batch)).or_default().push(p);
    }
    let mut art = HashMap::new();
    let mut count = 0;
    for ((form, _), plants) in batches {
        let source = art.entry(form).or_insert_with(|| {
            let model = &ix.grass().get(&form)?.model;
            let path = format!(r"meshes\{}", kiln_formats::norm_path(model));
            let mesh = nif::parse(&ld.arch.read(&path).ok()??).ok()?;
            let shape = mesh.shapes.iter().find(|s| s.diffuse.is_some() && !s.positions.is_empty())?;
            let texture = ld.texture_at(shape.diffuse.as_deref(), 128);
            let height = shape.positions.iter().map(|p| p[2]).fold(0.0f32, f32::max) * UNIT_M;
            (texture != 0 && height > 0.0).then_some((texture, height))
        });
        let Some((texture, native_height)) = *source else { continue };
        let mut vertices = Vec::with_capacity(plants.len() * 6);
        let mut indices = Vec::with_capacity(plants.len() * 12);
        let mut tangents = Vec::with_capacity(plants.len() * 6);
        count += plants.len();
        for p in plants {
            let base = vertices.len() as u32;
            for (x, crown) in [(-1.0, 0.64 + 0.3 * p.variation), (0.05, 1.0), (1.0, 0.87 - 0.3 * p.variation)] {
                let u = x + p.variation;
                // Leave air between the outer stalks and sink the shaded thatch into the ground.
                let edge = if x == 0.05 { 255 } else { (120.0 + 40.0 * p.variation) as u8 };
                let top = (148.0 + 38.0 * p.variation) as u8;
                for (h, v, color) in [
                    (-0.06, 1.0, [35, 38, 34, edge]),
                    (p.height * native_height * crown, 0.0, [top, top, top - 8, edge]),
                ] {
                    vertices.push(Vertex {
                        pos: p.root.into(),
                        normal: [x * p.half_width, h, p.fine_delta],
                        uv: [u, v],
                        color,
                    });
                    tangents.push(p.normal);
                }
            }
            indices.extend([0, 1, 2, 2, 1, 3, 2, 3, 4, 4, 3, 5].map(|i| base + i));
        }
        ld.parts.push(Part {
            lod_cells: Vec::new(),
            mesh_key: None,
            vertices,
            indices,
            texture,
            normal: None,
            tangents,
            surface: Surface {
                flags: surf::MEADOW | surf::DISTANT | surf::VERTEX_COLORS | surf::FOLIAGE,
                ..Surface::PLAIN
            },
            alpha_test: Some(0.32),
            two_sided: true,
            instances: vec![Mat4::IDENTITY],
            solid: false,
            water: false,
            land: None,
            pbr: Pbr::NONE,
        });
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads the installed GRAS and LTEX records"]
    fn native_grass_lists_keep_bare_tundra_snow_and_steep_banks_clear() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let cell = (7, -5);
        let grassy = files.index().ltex_txst().keys().copied().find(|&t| tundra_list(&files.session.index, t).is_some()).unwrap();
        let txst = files.index().ltex_txst()[&grassy];
        let diffuse = &files.index().txst_diffuse()[&txst];
        let bare = files
            .index()
            .ltex_txst()
            .iter()
            .find_map(|(&t, &s)| {
                (files
                    .index()
                    .txst_diffuse()
                    .get(&s)
                    .is_some_and(|p| p.eq_ignore_ascii_case(diffuse))
                    && !files.index().ltex_grass().contains_key(&t))
                .then_some(t)
            })
            .expect("bare and vegetated versions of the same native diffuse");
        let mut land =
            esm::Land { base_tex: [grassy; 4], heights: vec![32768.0; 33 * 33], colors: vec![], layers: vec![] };
        let plants = sample(&files, cell, &land, 4);
        assert!(!plants.is_empty());
        assert!(plants.iter().all(|p| p.root.y == 32768.0 * UNIT_M && p.fine_delta == 0.0));
        for q in 0..4 {
            land.layers.push(esm::LandLayer { quadrant: q, layer: 1, ltex: bare, opacity: vec![1.0; 17 * 17] });
        }
        assert!(sample(&files, cell, &land, 4).is_empty());
        land.layers.clear();
        let (wet, level) = files.land_cells().into_iter()
            .find_map(|c| files.cell_water_m(c).map(|level| (c, level))).unwrap();
        land.heights.fill((level - 1.0) / UNIT_M);
        assert!(sample(&files, wet, &land, 4).is_empty());
        land.heights.fill(32768.0);
        for (i, h) in land.heights.iter_mut().enumerate() {
            *h += (i % 33) as f32 * 1024.0;
        }
        assert!(sample(&files, cell, &land, 4).is_empty());
        assert!(files.index().ltex_txst().iter().all(|(&t, s)| files
            .index()
            .txst_diffuse()
            .get(s)
            .is_none_or(
                |path| !path.to_ascii_lowercase().contains("snow") || tundra_list(&files.session.index, t).is_none()
            )));
    }
}

//! A compact copy of Tamriel's paint for the ground between the detailed cells and the horizon.
//! Each control point keeps its two strongest painted materials and the original vertex colour.
//! All blocks share small native compressed diffuse and normal tiles. Moving the eye selects
//! the middle distance in the shader, including when walking far from the starting area.
use super::*;

// 128 texels per 7.3 m tile matches the screen's texel density from 100 m at 4K.
const TILE: u32 = 128;
const MIPS: usize = 5;
const MISSING: u8 = 255;

pub(super) struct Tiles {
    ids: HashMap<u32, u8>,
    /// How thickly Kiln's dense grass grows on each LTEX (`land_grass`), for the canopy shading.
    grass: HashMap<u32, f32>,
    maps: [usize; 2],
    side: usize,
}

impl Tiles {
    pub(super) fn load(ld: &mut Loader, ix: &esm::MergedIndex) -> Self {
        let mut forms: Vec<_> = ix.ltex_txst().keys().copied().chain([0]).collect();
        forms.sort_unstable();
        forms.dedup();
        let mut ids = HashMap::new();
        let mut grass = HashMap::new();
        let mut sources = Vec::new();
        for form in forms {
            let paths = land_texture_paths(ix, form);
            grass.insert(form, land_grass(paths.0.as_deref()));
            let id = sources.iter().position(|p| *p == paths).unwrap_or_else(|| {
                sources.push(paths);
                sources.len() - 1
            });
            ids.insert(form, id.min(MISSING as usize) as u8);
        }
        sources.truncate(MISSING as usize);
        let side = (sources.len() as f64).sqrt().ceil() as usize;
        let maps = [0, 1].map(|role| {
            let width = side as u32 * TILE * 2;
            let mut levels: Vec<_> = (0..MIPS).map(|m| vec![0; ((width >> m).pow(2)) as usize]).collect();
            for (id, (diffuse, normal)) in sources.iter().enumerate() {
                let path = if role == 0 { diffuse } else { normal };
                let index = ld.texture_at(path.as_deref(), TILE);
                let source = (index != 0).then(|| &*ld.textures[index]);
                let snow = land_snow(diffuse.as_deref());
                let layer_alpha = if role == 0 && snow != 0 {
                    let mean = source.and_then(mean_luminance).unwrap_or(0.1);
                    (if snow == 1 { 2 } else { 128 }) + (mean.sqrt() * 120.0).round() as u8
                } else {
                    255
                };
                for (m, level) in levels.iter_mut().enumerate() {
                    let edge = TILE as usize >> m;
                    let bytes = source.and_then(|t| {
                        if t.width != t.height
                            || !matches!(t.format, dds::Format::Bc1 | dds::Format::Bc2 | dds::Format::Bc3)
                        {
                            return None;
                        }
                        let lod = (t.width / edge as u32).checked_ilog2()? as usize;
                        if t.width >> lod != edge as u32 {
                            return None;
                        }
                        Some((t.format.block_bytes(), t.levels.get(lod)?))
                    });
                    // One whole block of repeat padding even in the coarsest supplied mip.
                    // Alpha distinguishes source snow and missing diffuse from ordinary layers.
                    let alpha = if bytes.is_none() { 0 } else { layer_alpha };
                    let inner = edge / 4;
                    let pitch = (width as usize >> m) / 4;
                    for y in 0..2 * inner {
                        for x in 0..2 * inner {
                            let dst = ((id / side * inner * 2 + y) * pitch + id % side * inner * 2 + x) * 16;
                            let block = &mut level[dst..dst + 16];
                            block[0] = alpha;
                            block[1] = alpha;
                            if let Some((stride, data)) = bytes {
                                let k =
                                    ((y + inner / 2) % inner * inner + (x + inner / 2) % inner) * stride + stride - 8;
                                block[8..16].copy_from_slice(&data[k..k + 8]);
                            } else if role == 1 {
                                // Flat tangent-space normal in RGB565.
                                block[8..12].copy_from_slice(&[0x1f, 0x84, 0x1f, 0x84]);
                            }
                        }
                    }
                }
            }
            ld.push_tex(
                format!("land:middle-tiles:{role}"),
                TexData { format: dds::Format::Bc3, width, height: width, levels },
            )
        });
        Self { ids, grass, maps, side }
    }

    pub(super) fn cell(&self, land: &esm::Land, steps: usize) -> CellPaint {
        let mut points = vec![[0; 7]; (steps + 1).pow(2)];
        let jump = 32 / steps;
        let layers: [Vec<_>; 4] = std::array::from_fn(|q| {
            let mut layers: Vec<_> = land.layers.iter().filter(|l| l.quadrant == q as u8).collect();
            layers.sort_by_key(|l| l.layer);
            layers
        });
        let mut blend = Vec::<(u32, f32)>::new();
        for y in (0usize..=32).step_by(jump) {
            for x in (0usize..=32).step_by(jump) {
                blend.clear();
                // At a quadrant edge (or its centre corner) both paints describe this vertex.
                for qy in y.saturating_sub(1) / 16..=(y / 16).min(1) {
                    for qx in x.saturating_sub(1) / 16..=(x / 16).min(1) {
                        let q = qy * 2 + qx;
                        let v = (y - qy * 16) * 17 + x - qx * 16;
                        let mut remaining = 1.0;
                        for layer in layers[q].iter().rev() {
                            let opacity = layer.opacity[v];
                            if opacity > 0.0 {
                                add_weight(&mut blend, layer.ltex, remaining * opacity);
                                remaining *= 1.0 - opacity;
                                if remaining < 0.001 {
                                    break;
                                }
                            }
                        }
                        add_weight(&mut blend, land.base_tex[q], remaining);
                    }
                }
                blend.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                let total: f32 = blend.iter().map(|e| e.1).sum();
                let grass = blend.iter().map(|&(t, w)| w * self.grass.get(&t).or_else(|| self.grass.get(&0)).copied().unwrap_or(0.0)).sum::<f32>()
                    / total.max(1e-6);
                let (first, a) = blend[0];
                let (second, b) = blend.get(1).copied().unwrap_or((first, 0.0));
                let [r, g, blue] = land.colors[y * 33 + x];
                let id = |t: u32| self.ids.get(&t).or_else(|| self.ids.get(&0)).copied().unwrap_or(MISSING);
                points[y / jump * (steps + 1) + x / jump] =
                    [id(first), id(second), (255.0 * b / (a + b)).round() as u8, r, g, blue, (255.0 * grass).round() as u8];
            }
        }
        CellPaint { points, steps }
    }

    pub(super) fn block(&self, ld: &mut Loader, cells: &HashMap<(i32, i32), CellPaint>, l: i32, x: i32, y: i32) -> Pbr {
        let steps = steps(l);
        let n = steps * l as usize + 1;
        // The left half stores two tile IDs, their mixing weight and the grass cover. The right stores linear
        // LAND vertex colour, which the shader can bilinearly interpolate in a single sample.
        let mut bytes = vec![0; 8 * n * n];
        for cy in y..y + l {
            for cx in x..x + l {
                let Some(paint) = cells.get(&(cx, cy)) else { continue };
                let (ox, oy) = ((cx - x) as usize * steps, (cy - y) as usize * steps);
                // Use the same owner at a shared edge on both sides of a block boundary.
                let east = cells.get(&(cx + 1, cy));
                let north = cells.get(&(cx, cy + 1));
                let northeast = cells.get(&(cx + 1, cy + 1));
                for j in 0..=steps {
                    for i in 0..=steps {
                        let (source, sx, sy) = match (i == steps, j == steps, northeast, north, east) {
                            (true, true, Some(next), _, _) => (next, 0, 0),
                            (_, true, _, Some(next), _) => (next, i, 0),
                            (true, _, _, _, Some(next)) => (next, 0, j),
                            _ => (paint, i, j),
                        };
                        let p =
                            source.points[(sy * source.steps / steps) * (source.steps + 1) + sx * source.steps / steps];
                        let offset = ((oy + j) * n * 2 + ox + i) * 4;
                        bytes[offset..offset + 3].copy_from_slice(&p[..3]);
                        bytes[offset + 3] = p[6];
                        bytes[offset + n * 4..offset + n * 4 + 3].copy_from_slice(&p[3..6]);
                    }
                }
            }
        }
        let control = ld.push_tex(
            format!("land:middle-paint:{l}:{x}:{y}"),
            TexData { format: dds::Format::Rgba8, width: (2 * n) as u32, height: n as u32, levels: vec![bytes] },
        );
        let cell_m = 4096.0 * UNIT_M;
        Pbr {
            orm: Some(control),
            detail: [Some(self.maps[0]), Some(self.maps[1]), None],
            detail_scale: steps as f32 / cell_m,
            detail_albedo: x as f32 * cell_m,
            detail_normal: y as f32 * cell_m,
            detail_far: self.side as f32,
            ..Pbr::NONE
        }
    }
}

// A BC1/2/3 colour block encodes its first texel with two bits. The 1x1 mip
// supplies exactly the mean the near shader samples to set the snow brightness.
fn mean_luminance(t: &TexData) -> Option<f32> {
    if !matches!(t.format, dds::Format::Bc1 | dds::Format::Bc2 | dds::Format::Bc3) {
        return None;
    }
    let bytes = t.levels.last()?.get(t.format.block_bytes() - 8..)?;
    let ends = [u16::from_le_bytes([bytes[0], bytes[1]]), u16::from_le_bytes([bytes[2], bytes[3]])];
    let rgb =
        ends.map(|n| Vec3::new(((n >> 11) & 31) as f32 / 31.0, ((n >> 5) & 63) as f32 / 63.0, (n & 31) as f32 / 31.0));
    let c = match bytes[4] & 3 {
        0 => rgb[0],
        1 => rgb[1],
        k if t.format == dds::Format::Bc1 && ends[0] <= ends[1] => {
            if k == 2 {
                (rgb[0] + rgb[1]) * 0.5
            } else {
                Vec3::ZERO
            }
        }
        2 => (2.0 * rgb[0] + rgb[1]) / 3.0,
        _ => (rgb[0] + 2.0 * rgb[1]) / 3.0,
    };
    let linear = |x: f32| if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
    Some(Vec3::from_array(c.to_array().map(linear)).dot(Vec3::new(0.2126, 0.7152, 0.0722)))
}

fn add_weight(weights: &mut Vec<(u32, f32)>, id: u32, weight: f32) {
    if let Some(layer) = weights.iter_mut().find(|e| e.0 == id) {
        layer.1 += weight;
    } else {
        weights.push((id, weight));
    }
}

pub(super) fn steps(l: i32) -> usize {
    if l <= 8 {
        32
    } else {
        16
    }
}
pub(super) struct CellPaint {
    points: Vec<[u8; 7]>,
    steps: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_keeps_layer_order_colour_and_shared_quadrant_paint() {
        let tile = Tiles {
            ids: [(10, 0), (20, 1), (30, 2)].into(),
            grass: [(10, 0.0), (20, 1.0), (30, 0.5)].into(),
            maps: [0; 2],
            side: 2,
        };
        let layer = |ltex, layer, a| esm::LandLayer { ltex, layer, quadrant: 0, opacity: vec![a; 17 * 17] };
        let land = esm::Land {
            heights: vec![],
            colors: vec![[70, 110, 150]; 33 * 33],
            base_tex: [10, 20, 10, 20],
            layers: vec![layer(30, 1, 0.25), layer(20, 0, 1.0)],
        };
        let p = tile.cell(&land, 32);
        // The last byte is the blended grass cover: every painted layer counts, not just the two kept.
        assert_eq!(p.points[0], [1, 2, 64, 70, 110, 150, 223]);
        assert_eq!(p.points[16], [1, 2, 32, 70, 110, 150, 239]);
        assert_eq!(p.points[32 * 33 + 16], [0, 1, 128, 70, 110, 150, 128]);
    }
}

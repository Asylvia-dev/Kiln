//! TES4 paints each quadrant in layer order. Store normalized final contributions at its own vertices.
use super::Result;
use crate::bin::Cur;
use crate::exterior::{Land, PaintLayer, PaintPatch, PaintedLand};
use std::collections::{BTreeMap, HashMap};

pub(super) fn land(
    grid: Land,
    data: &[u8],
    textures: &HashMap<u32, String>,
    water: Option<f32>,
) -> Result<PaintedLand> {
    // Form ID zero selects TES4's built-in default (OpenMW esm4/loadland.cpp).
    const DEFAULT: &str = "textures\\landscape\\terrainhddirt01.dds";
    let mut colors = Vec::new();
    let mut quadrants: [BTreeMap<i16, PaintLayer>; 4] = Default::default();
    let mut current = None;
    for item in super::records::fields(data) {
        let (tag, body) = item?;
        let mut c = Cur::new(body);
        match &tag {
            b"VCLR" => {
                if body.len() != 33 * 33 * 3 {
                    return Err("bad TES4 LAND color array".into());
                }
                colors = body.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
            }
            b"BTXT" | b"ATXT" => {
                let id = c.u32()?;
                let q = usize::from(c.u8()?);
                c.skip(1)?;
                let order = c.i16()?;
                if q >= 4 {
                    return Err("invalid TES4 LAND quadrant".into());
                }
                let base = &tag == b"BTXT";
                let texture = if id == 0 {
                    DEFAULT.to_owned()
                } else {
                    textures
                        .get(&id)
                        .ok_or_else(|| format!("LAND {:?} missing LTEX {id:08X}", grid.cell))?
                        .clone()
                };
                let order = if base { -1 } else { order };
                let layer = PaintLayer {
                    texture,
                    weights: vec![if base { 1. } else { 0. }; 17 * 17],
                };
                if quadrants[q].insert(order, layer).is_some() {
                    return Err("duplicate TES4 LAND layer".into());
                }
                current = (!base).then_some((q, order));
            }
            b"VTXT" => {
                let (q, order) = current.take().ok_or("VTXT without ATXT")?;
                let layer = quadrants[q].get_mut(&order).unwrap();
                while c.left() != 0 {
                    let index = usize::from(c.u16()?);
                    c.skip(2)?;
                    let alpha = c.f32()?;
                    if !alpha.is_finite() {
                        return Err("non-finite TES4 LAND opacity".into());
                    }
                    *layer.weights.get_mut(index).ok_or("VTXT outside quadrant")? = alpha.clamp(0., 1.);
                }
            }
            _ => {}
        }
    }
    let mut patches = Vec::new();
    for (q, mut ordered) in quadrants.into_iter().enumerate() {
        ordered.entry(-1).or_insert_with(|| PaintLayer {
            texture: DEFAULT.to_owned(),
            weights: vec![1.; 289],
        });
        let mut free = [1.; 289];
        for layer in ordered.values_mut().rev() {
            for (alpha, free) in layer.weights.iter_mut().zip(&mut free) {
                let weight = *alpha * *free;
                *free -= weight;
                *alpha = weight;
            }
        }
        let mut merged: Vec<PaintLayer> = Vec::new();
        for layer in ordered.into_values() {
            if let Some(existing) = merged.iter_mut().find(|l| l.texture == layer.texture) {
                for (weight, other) in existing.weights.iter_mut().zip(layer.weights) {
                    *weight += other;
                }
            } else {
                merged.push(layer);
            }
        }
        patches.push(PaintPatch {
            origin: [(q % 2) * 16, (q / 2) * 16],
            side: 17,
            layers: merged,
        });
    }
    Ok(PaintedLand {
        grid,
        colors,
        water,
        patches,
    })
}

/// TES4's grid repeats every patch border. The game's neighbours can paint these
/// copies differently. Use the east and south copies when present, as OpenMW's
/// ESM4 blendmap sampler does (components/esmterrain/storage.cpp).
pub(super) fn share_edges(lands: &mut [PaintedLand]) {
    type Sample = (u8, Vec<(String, f32)>);
    let mut borders: HashMap<(i64, i64), Sample> = HashMap::new();
    let key = |cell: (i32, i32), origin: [usize; 2], i: usize| {
        (
            i64::from(cell.0) * 32 + (origin[0] + i % 17) as i64,
            i64::from(cell.1) * 32 + (origin[1] + i / 17) as i64,
        )
    };
    let edge = |i: usize| matches!(i % 17, 0 | 16) || matches!(i / 17, 0 | 16);
    let priority = |i: usize| u8::from(i % 17 < 16) * 2 + u8::from(i / 17 > 0);
    for land in lands.iter() {
        for patch in &land.patches {
            for i in (0..289).filter(|&i| edge(i)) {
                let priority = priority(i);
                let point = key(land.grid.cell, patch.origin, i);
                if borders.get(&point).is_some_and(|(p, _)| *p >= priority) {
                    continue;
                }
                let mut colors = BTreeMap::new();
                for layer in &patch.layers {
                    if layer.weights[i] > 0. {
                        *colors.entry(layer.texture.clone()).or_insert(0.) += layer.weights[i];
                    }
                }
                borders.insert(point, (priority, colors.into_iter().collect()));
            }
        }
    }
    for land in lands {
        for patch in &mut land.patches {
            for i in (0..289).filter(|&i| edge(i)) {
                let (owner, sample) = &borders[&key(land.grid.cell, patch.origin, i)];
                if priority(i) == *owner {
                    continue;
                }
                for layer in &mut patch.layers {
                    layer.weights[i] = 0.;
                }
                for (path, weight) in sample {
                    if let Some(layer) = patch.layers.iter_mut().find(|layer| layer.texture == *path) {
                        layer.weights[i] = *weight;
                    } else {
                        let mut weights = vec![0.; 289];
                        weights[i] = *weight;
                        patch.layers.push(PaintLayer {
                            texture: path.clone(),
                            weights,
                        });
                    }
                }
            }
        }
    }
}

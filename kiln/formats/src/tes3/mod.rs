//! Morrowind's base-master exterior, loose resources and TES3 archive.
mod animation;
mod archive;
mod image;
pub use image::water_heights;
mod mesh;
mod records;

use crate::exterior::{Exterior, Image, Issue, Landmark, Placement, Region, Source};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MASTER: &str = "Morrowind.esm";
const ARCHIVE: &str = "Morrowind.bsa";
pub const WATER_SURFACE: &str = r"textures\water\water00.dds";
const METRES_PER_UNIT: f32 = 0.9144 / 64.0;

pub fn exterior(data: &Path) -> Result<Exterior> {
    let survey = records::survey(&std::fs::read(data.join(MASTER))?, records::CENTER, 1)?;
    let mut matches = survey
        .refs
        .iter()
        .filter(|p| p.cell == records::CENTER && p.base == records::LIGHTHOUSE);
    let p = matches.next().ok_or("missing lighthouse FRMR")?;
    if matches.next().is_some() {
        return Err("ambiguous lighthouse placement".into());
    }
    let path = survey
        .models
        .get(&p.base)
        .ok_or("missing lighthouse STAT/MODL")?;
    let mut assets = archive::Assets::open(data)?;
    let model =
        mesh::decode(&assets.archived(path)?).map_err(|e| format!("{ARCHIVE} / {path}: {e}"))?;
    let mut visual = Vec::new();
    for s in model.shapes {
        visual.extend(s.indices.chunks_exact(3).map(|t| {
            [
                s.vertices[t[0] as usize].position,
                s.vertices[t[1] as usize].position,
                s.vertices[t[2] as usize].position,
            ]
        }));
    }
    Ok(Exterior {
        source: Source::Morrowind,
        world: "Vvardenfell".into(),
        plugin: MASTER,
        archive: ARCHIVE,
        metres_per_unit: METRES_PER_UNIT,
        cell_units: 8192,
        reference_count: survey.refs.len(),
        lands: survey.lands.into_iter().map(|l| l.grid).collect(),
        landmark: Landmark {
            reference: p.id,
            base: p.base.clone(),
            model: path.clone(),
            position: p.position,
            rotation: p.rotation,
            scale: p.scale,
            visual,
            collision_source: "RootCollisionNode",
            collision: model.collision,
        },
    })
}

pub fn region(data: &Path, centre: (i32, i32), radius: i32) -> Result<Region> {
    let mut survey = records::survey(&std::fs::read(data.join(MASTER))?, centre, radius)?;
    let mut assets = archive::Assets::open(data)?;
    for name in survey.textures.values_mut() {
        *name = assets.texture_key(name);
    }
    survey.paint()?;
    let placements: Vec<_> = survey
        .refs
        .into_iter()
        .filter_map(|p| {
            let model = survey.models.get(&p.base)?.clone();
            Some(Placement {
                reference: p.id,
                model,
                cell: p.cell,
                position: p.position,
                rotation: p.rotation,
                scale: p.scale,
            })
        })
        .collect();

    let mut models = BTreeMap::new();
    let mut mesh_errors = BTreeMap::new();
    let mut textures = BTreeMap::<String, Image>::new();
    let mut texture_errors = BTreeMap::new();
    let mut texture_keys = BTreeSet::from([WATER_SURFACE.to_owned()]);
    for land in &survey.lands {
        for patch in &land.patches {
            for layer in &patch.layers {
                texture_keys.insert(layer.texture.clone());
            }
        }
    }
    for model in placements.iter().map(|p| &p.model).collect::<BTreeSet<_>>() {
        match assets.read(model).and_then(|b| mesh::decode(&b)) {
            Ok(mut m) => {
                for shape in &mut m.shapes {
                    if let Some(key) = &mut shape.texture {
                        *key = assets.texture_key(key);
                        texture_keys.insert(key.clone());
                    }
                }
                models.insert(model.clone(), m);
            }
            Err(e) => {
                mesh_errors.insert(model.clone(), e.to_string());
            }
        }
    }
    for key in texture_keys {
        match assets.read(&key).and_then(|b| image::decode(&key, &b)) {
            Ok(d) => {
                textures.insert(key, d);
            }
            Err(e) => {
                texture_errors.insert(key, e.to_string());
            }
        }
    }

    let mut issues = Vec::new();
    if let Some(e) = texture_errors.get(WATER_SURFACE) {
        issues.push(Issue {
            cell: centre,
            asset: WATER_SURFACE.into(),
            reason: format!("Morrowind water surface: {e}"),
        });
    }
    for land in &survey.lands {
        let layers = land
            .patches
            .iter()
            .flat_map(|p| &p.layers)
            .map(|l| &l.texture)
            .collect::<BTreeSet<_>>();
        for asset in layers {
            if let Some(e) = texture_errors.get(asset) {
                issues.push(Issue {
                    cell: land.grid.cell,
                    asset: asset.clone(),
                    reason: format!("LAND VTEX: {e}"),
                });
            }
        }
    }
    for p in &placements {
        if let Some(e) = mesh_errors.get(&p.model) {
            issues.push(Issue {
                cell: p.cell,
                asset: p.model.clone(),
                reason: format!("FRMR {:08X}: {e}", p.reference),
            });
        } else if let Some(m) = models.get(&p.model) {
            for shape in &m.shapes {
                if let Some((key, e)) = shape
                    .texture
                    .as_ref()
                    .and_then(|k| texture_errors.get(k).map(|e| (k, e)))
                {
                    issues.push(Issue {
                        cell: p.cell,
                        asset: key.clone(),
                        reason: format!(
                            "FRMR {:08X}, {}, shape {}: {e}",
                            p.reference, p.model, shape.name
                        ),
                    });
                }
            }
        }
    }
    Ok(Region {
        source: Source::Morrowind,
        centre,
        metres_per_unit: METRES_PER_UNIT,
        cell_units: 8192,
        lands: survey.lands,
        placements,
        models,
        textures,
        issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires MORROWIND_DATA pointing to the installed Steam base game"]
    fn installed_region() -> Result<()> {
        let data = std::env::var_os("MORROWIND_DATA").ok_or("set MORROWIND_DATA")?;
        let r = region(Path::new(&data), records::CENTER, 2)?;
        for e in &r.issues {
            eprintln!("{:?}: {}: {}", e.cell, e.asset, e.reason);
        }
        assert!(r.issues.is_empty());
        // Independent base-master inventory. Model-less lights, NPC bases and
        // levelled lists account for the other 267 regional CELL references.
        assert_eq!(
            (r.lands.len(), r.placements.len(), r.models.len()),
            (25, 3337, 231)
        );
        let center: Vec<_> = r
            .placements
            .iter()
            .filter(|p| p.cell == records::CENTER)
            .collect();
        assert_eq!(center.len(), 193);
        assert_eq!(
            center
                .iter()
                .map(|p| &p.model)
                .collect::<BTreeSet<_>>()
                .len(),
            64
        );
        let rock = center.iter().find(|p| p.reference == 0x0004_128b).unwrap();
        let mesh = &r.models[&rock.model];
        assert_eq!(mesh.shapes[0].indices.len(), 70 * 3);
        assert_eq!(mesh.collision.len(), 70); // this NIF lacks a RootCollisionNode
        let water = &r.textures[WATER_SURFACE];
        assert_eq!((water.width, water.height), (128, 128));
        Ok(())
    }
}

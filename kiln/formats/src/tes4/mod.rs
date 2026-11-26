//! Classic-format base master, meshes and textures shipped with Oblivion Remastered.
mod archive;
mod mesh;
mod paint;
mod records;
mod tree;

use crate::bin::Cur;
use crate::exterior::{Exterior, Image, Issue, Landmark, Region, Source};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const PLUGIN: &str = "Oblivion.esm";
const MESHES: &str = "Oblivion - Meshes.bsa";
const TEXTURES: &str = "Oblivion - Textures - Compressed.bsa";

fn inflate(stored: &[u8]) -> Result<Vec<u8>> {
    let mut c = Cur::new(stored);
    let len = c.u32()? as usize;
    let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(c.bytes(c.left())?, len)
        .map_err(|e| format!("invalid Oblivion zlib payload: {:?}", e.status))?;
    if out.len() != len {
        return Err("Oblivion zlib payload length mismatch".into());
    }
    Ok(out)
}

/// Original headless survey of the sewer exit and its authored Havok wall.
pub fn exterior(data: &Path) -> Result<Exterior> {
    let (site, index) = records::landmark(&data.join(PLUGIN))?;
    let r = &site.placements[index];
    let nif = archive::Archive::open(&data.join(MESHES))?.read(&r.model)?;
    let (model, _) = mesh::decode(&nif)?;
    let visual = model
        .shapes
        .iter()
        .flat_map(|s| {
            s.indices
                .chunks_exact(3)
                .map(|t| std::array::from_fn(|i| s.vertices[t[i] as usize].position))
        })
        .collect();
    Ok(Exterior {
        source: Source::Oblivion,
        world: site.world,
        plugin: PLUGIN,
        archive: MESHES,
        metres_per_unit: crate::UNIT_M,
        cell_units: records::CELL_UNITS,
        lands: site.lands.into_iter().map(|l| l.grid).collect(),
        reference_count: site.count,
        landmark: Landmark {
            reference: r.reference,
            base: site.landmark_name.ok_or("unresolved sewer exit base")?,
            model: r.model.clone(),
            position: r.position,
            rotation: r.rotation,
            scale: r.scale,
            visual,
            collision_source: mesh::COLLISION_SOURCE,
            collision: model.collision,
        },
    })
}

fn image(archive: &mut archive::Archive, path: &str) -> Result<Image> {
    let bytes = archive.read(path)?;
    let dds = crate::dds::parse(&bytes).ok_or("unsupported or incomplete TES4 DDS")?;
    Ok(Image {
        format: dds.format,
        width: dds.width,
        height: dds.height,
        levels: dds.levels.into_iter().map(<[u8]>::to_vec).collect(),
    })
}

/// Read the requested Tamriel cells and only the referenced entries in the named classic BSAs.
pub fn region(data: &Path, centre: (i32, i32), radius: i32) -> Result<Region> {
    let mut site = records::survey(&data.join(PLUGIN), centre, radius)?;
    paint::share_edges(&mut site.lands);
    let mut meshes = archive::Archive::open(&data.join(MESHES))?;
    let mut archive = archive::Archive::open(&data.join(TEXTURES))?;
    let mut models = BTreeMap::new();
    let mut failures = BTreeMap::new();
    let mut particles = BTreeMap::new();
    let mut textures = BTreeMap::new();
    let mut requests = BTreeSet::new();
    let mut issues = site.issues;
    for l in &site.lands {
        for patch in &l.patches {
            for layer in &patch.layers {
                requests.insert((
                    layer.texture.clone(),
                    l.grid.cell,
                    format!("LAND {:?}", l.grid.cell),
                ));
            }
        }
    }
    for p in &site.placements {
        if !models.contains_key(&p.model) && !failures.contains_key(&p.model) {
            let result = if let Some((path, dimensions)) = site.trees.get(&p.model) {
                tree::model(path, *dimensions).map(|model| (model, mesh::Effects::default()))
            } else {
                meshes.read(&p.model).and_then(|b| mesh::decode(&b))
            };
            match result {
                Ok((model, effects)) => {
                    if !effects.systems.is_empty() {
                        particles.insert(p.model.clone(), effects);
                    }
                    models.insert(p.model.clone(), model);
                }
                Err(e) => {
                    failures.insert(p.model.clone(), e.to_string());
                }
            }
        }
        if let Some(why) = failures.get(&p.model) {
            issues.push(Issue {
                cell: p.cell,
                asset: p.model.clone(),
                reason: format!("REFR {:08X}: {why}", p.reference),
            });
        } else {
            if let Some(effect) = particles.get(&p.model) {
                let context = format!("REFR {:08X} {} particles", p.reference, p.model);
                for path in &effect.textures {
                    requests.insert((path.clone(), p.cell, context.clone()));
                }
                issues.push(Issue {
                    cell: p.cell,
                    asset: p.model.clone(),
                    reason: format!(
                        "{context}: particle simulation unavailable ({} authored base/flip textures; {})",
                        effect.textures.len(),
                        effect.systems.join(", ")
                    ),
                });
            }
            for shape in &models[&p.model].shapes {
                if let Some(path) = &shape.texture {
                    requests.insert((
                        path.clone(),
                        p.cell,
                        format!("REFR {:08X} {} / {}", p.reference, p.model, shape.name),
                    ));
                }
            }
        }
    }
    let mut missing = BTreeMap::new();
    for (path, cell, context) in requests {
        if !textures.contains_key(&path) && !missing.contains_key(&path) {
            match image(&mut archive, &path) {
                Ok(img) => {
                    textures.insert(path.clone(), img);
                }
                Err(e) => {
                    missing.insert(path.clone(), e.to_string());
                }
            }
            if let Some(stem) = path.strip_suffix(".dds") {
                let normal = format!("{stem}_n.dds");
                if archive.contains(&normal) && !textures.contains_key(&normal) {
                    match image(&mut archive, &normal) {
                        Ok(img) => {
                            textures.insert(normal, img);
                        }
                        Err(e) => issues.push(Issue {
                            cell,
                            asset: normal,
                            reason: format!("{context}: {e}"),
                        }),
                    }
                }
            }
        }
        if let Some(error) = missing.get(&path) {
            issues.push(Issue {
                cell,
                asset: path,
                reason: format!("{context}: {error}"),
            });
        }
    }
    Ok(Region {
        source: Source::Oblivion,
        centre,
        cell_units: records::CELL_UNITS,
        metres_per_unit: crate::UNIT_M,
        placements: site.placements,
        lands: site.lands,
        models,
        textures,
        issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed Oblivion Remastered classic Data directory"]
    fn installed_sewer_materials() {
        let path = std::env::var_os("OBLIVION_DATA")
            .expect("set OBLIVION_DATA to the installed classic Data directory");
        let centre = (11, 20);
        let region = region(Path::new(&path), centre, 2).unwrap();
        assert_eq!(region.lands.len(), 25);
        assert_eq!(region.placements.len(), 2495);
        assert_eq!(region.models.len(), 163);
        assert_eq!(region.issues.len(), 4);
        assert!(region
            .issues
            .iter()
            .all(|issue| issue.reason.contains("particle simulation unavailable")));
        // Well and fire controllers share each file with ordinary static surfaces.
        let well = &region.models[r"meshes\dungeons\ayleidruins\exterior\arwellgrate01.nif"];
        assert_eq!((well.shapes.len(), well.collision.len()), (2, 30));
        assert!(region
            .textures
            .contains_key(r"textures\fire\fireopenmedium\fireopenmedium17.dds"));
        // Independent base-master inventory: 176 references, with 170 model
        // placements after initial enable state, editor markers and model-less bases.
        let central: Vec<_> = region.placements.iter().filter(|p| p.cell == centre).collect();
        assert_eq!(central.len(), 170);
        assert_eq!(
            central.iter().map(|p| &p.model).collect::<BTreeSet<_>>().len(),
            47
        );
        if let Some(issue) = region.issues.iter().find(|issue| issue.cell == centre) {
            panic!("{}: {}", issue.asset, issue.reason);
        }
        let butterfly = &region.models["meshes\\landscape\\miscbutterfly01.nif"];
        assert!(!butterfly.shapes.is_empty());
        assert!(butterfly
            .shapes
            .iter()
            .all(|shape| !shape.name.starts_with("EditorMarker")));
        let gate = &region.models["meshes\\dungeons\\sewers\\sewerexitgateexterior01.nif"];
        assert!(gate
            .shapes
            .iter()
            .any(|s| s.texture.is_none() && s.vertices.iter().all(|v| v.color == [0, 0, 0, 255])));
        // These rocks are the mutually-exclusive normal landscape at the Oblivion
        // gate site. They enable opposite to the initially disabled gate.
        for id in [0x623f2, 0x623f3, 0x623f4, 0x623f5, 0x12c891] {
            assert!(region.placements.iter().any(|p| p.reference == id));
        }
        assert!(!region.placements.iter().any(|p| p.reference == 0x623bc));
    }
}

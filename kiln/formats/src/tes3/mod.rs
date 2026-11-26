//! The Seyda Neen exterior in the Steam GOTY base master and its matching archive.
//! TES3 has one exterior space. FRMR numbers are scoped to their source master.

mod archive;
mod mesh;
mod records;

use crate::exterior::{Exterior, Landmark, Source};
use std::{error::Error, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MASTER: &str = "Morrowind.esm";
const ARCHIVE: &str = "Morrowind.bsa";

pub fn exterior(data: &Path) -> Result<Exterior> {
    let region = records::seyda_neen(&std::fs::read(data.join(MASTER))?)?;
    let model = format!("meshes\\{}", crate::norm_path(&region.model));
    let bytes = archive::read(&data.join(ARCHIVE), &model)?;
    let mesh = mesh::decode(&bytes).map_err(|e| format!("{ARCHIVE} / {model}: {e}"))?;
    let placed = region.lighthouse;
    Ok(Exterior {
        source: Source::Morrowind,
        world: "Vvardenfell".into(),
        plugin: MASTER,
        archive: ARCHIVE,
        metres_per_unit: 0.9144 / 64.0, // 64 game units per yard (OpenMW).
        cell_units: 8192,
        lands: region.lands,
        reference_count: region.references,
        landmark: Landmark {
            reference: placed.id,
            base: placed.base,
            model,
            position: placed.position,
            rotation: placed.rotation,
            scale: placed.scale,
            visual: mesh.visual,
            collision_source: "RootCollisionNode",
            collision: mesh.collision,
        },
    })
}

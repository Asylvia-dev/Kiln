//! Classic-format base master and mesh archive shipped with Oblivion Remastered.

mod archive;
mod mesh;
mod records;

use crate::bin::Cur;
use crate::exterior::{Exterior, Landmark, Source};
use std::error::Error;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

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

/// Tamriel, on the shore outside the Imperial Prison where the tutorial sewer opens.
pub fn exterior(data: &Path) -> Result<Exterior> {
    let plugin = "Oblivion.esm";
    let archive = "Oblivion - Meshes.bsa";
    let site = records::load(&data.join(plugin))?;
    let nif = archive::read(&data.join(archive), &site.model)?;
    let (visual, collision) = mesh::decode(&nif)?;
    Ok(Exterior {
        source: Source::Oblivion,
        world: site.world,
        plugin,
        archive,
        metres_per_unit: 0.014_287_5, // Construction Set: 128 units span six feet.
        cell_units: records::CELL_UNITS,
        lands: site.lands,
        reference_count: site.count,
        landmark: Landmark {
            reference: site.reference.reference,
            base: site.base_name,
            model: site.model,
            position: site.reference.position,
            rotation: site.reference.rotation,
            scale: site.reference.scale,
            visual,
            collision_source: mesh::COLLISION_SOURCE,
            collision,
        },
    })
}

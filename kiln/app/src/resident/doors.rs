//! A door's NAVM entry supplies the triangle to approach on this side of the passage.

use super::{native, GroundPoint};
use crate::interiors::Result;
use kiln_core::nav::{NavMesh, NONE};
use kiln_formats::navmesh::{Navmesh, Parent};

/// `marker` is the departing door REFR's own DATA origin. The reciprocal XTEL places the
/// resident on the other side. Records must be in the same order passed to nav::assemble.
pub(super) fn departure(records: &[Navmesh], form: u32, place: u32, marker: [f32; 3]) -> Result<GroundPoint> {
    let mut base = 0;
    let mut found = None;
    for record in records {
        let owner = match record.parent {
            Parent::Grid { world, .. } => world,
            Parent::Cell(cell) => cell,
        };
        if owner == place {
            for door in record.doors.iter().filter(|d| d.door == form) {
                if found.is_some() {
                    return Err(format!("multiple NAVM triangles for door {form:08X}").into());
                }
                // All 1,703 door entries in Skyrim.esm have this source CRC.
                if door.crc != 0xE48B_73F3 {
                    return Err(format!("unexpected NAVM source CRC {:08X} for door {form:08X}", door.crc).into());
                }
                let tri = record.tris[usize::from(door.tri)];
                let corners = tri.v.map(|i| native(record.verts[usize::from(i)]));
                let face = NavMesh::new(corners.to_vec(), vec![[0, 1, 2]], vec![[NONE; 3]]);
                let (_, pos) = face.project(native(marker), 1.5)
                    .ok_or_else(|| format!("door {form:08X} lies beyond its NAVM triangle"))?;
                found = Some(GroundPoint { place, tri: base + u32::from(door.tri), pos });
            }
        }
        base += record.tris.len() as u32;
    }
    found.ok_or_else(|| format!("missing NAVM door triangle for {form:08X} in {place:08X}").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_formats::esm::{Index, Plugin};
    use std::path::PathBuf;

    #[test]
    #[ignore = "requires the player's Skyrim.esm"]
    fn installed_inn_approaches_use_the_doors_xndp_faces() {
        let data = std::env::var_os("SKYRIM_DATA").map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("E:/SteamLibrary/steamapps/common/Skyrim Special Edition/Data"));
        let plugin = Plugin::open(&data.join("Skyrim.esm")).unwrap();
        let index = Index::build(&plugin).unwrap();
        let inside = index.interiors[&0x133c6].children.unwrap();
        let outside = index.cells[&(0x3c, 5, -11)].children.unwrap();
        // Each REFR's independent XNDP names its own NAVM and triangle within that record.
        for (group, place, door, origin, mesh, local, distance) in [
            (inside, 0x133c6, 0x13419, [-255.7761, -422.4723, 0.0], 0x539f3, 176, 0.429),
            (outside, 0x3c, 0x13424, [23320.47, -44530.21, -8.2548], 0x5c3b1, 441, 0.450),
        ] {
            let records = Navmesh::in_cell(&plugin, group).unwrap();
            let face = departure(&records, door, place, origin).unwrap();
            let base: usize = records.iter().take_while(|r| r.form != mesh).map(|r| r.tris.len()).sum();
            assert_eq!(face.tri as usize, base + local);
            assert!(((face.pos - native(origin)).len() - distance).abs() < 0.002);
        }
    }
}

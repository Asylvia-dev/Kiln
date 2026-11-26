use super::*;
use crate::{collision::Collision, province};
use kiln_core::player::Ground;
use kiln_formats::exterior::Source;
use std::collections::BTreeSet;

#[test]
#[ignore = "reads the player's TES3 and TES4 installs"]
fn installed_painted_regions() {
    for source in [Source::Morrowind, Source::Oblivion] {
        let data = province::data_dir(source, None);
        let centre = province::start_cell(source);
        let region = match source {
            Source::Morrowind => kiln_formats::tes3::region(&data, centre, 2),
            Source::Oblivion => kiln_formats::tes4::region(&data, centre, 2),
        }
        .unwrap();
        let repeats = if source == Source::Morrowind {
            16.
        } else {
            12.
        };
        let span = region.cell_units as f32 * region.metres_per_unit;
        let triangles: usize = region
            .lands
            .iter()
            .map(|l| 2 * (l.grid.side - 1).pow(2))
            .sum();
        let world = build(region).unwrap();
        let ground = Collision::build(&world);
        let mut edges = HashMap::new();
        let mut discontinuities = 0;
        let mut shared = 0;
        let mut actual = 0;
        let mut classes = BTreeSet::new();
        let mut slots = 0;
        for p in &world.parts {
            if let Some(land) = &p.land {
                slots = slots.max(land.palette.len());
                assert!(land.palette.len() <= crate::world::LAND_SLOTS);
                actual += p.indices.len() / 3;
                for (v, w) in p.vertices.iter().zip(&land.weights) {
                    let [x, y, z] = v.pos;
                    assert!(
                        (v.uv[0] - x / span * repeats).abs() < 1e-4
                            && (v.uv[1] - z / span * repeats).abs() < 1e-4
                    );
                    let mut blend = BTreeMap::new();
                    for (&weight, &mat) in w.iter().zip(&land.palette) {
                        if weight != 0 {
                            *blend.entry(mat).or_insert(0u16) += weight as u16;
                        }
                        let tex = &world.textures[world.land_textures[mat].diffuse];
                        assert!(tex.width.is_power_of_two() && tex.width == tex.height);
                        classes.insert((tex.format as u8, tex.width));
                    }
                    let entry = edges.entry((x.to_bits(), z.to_bits())).or_insert((
                        y,
                        v.normal,
                        blend.clone(),
                        false,
                    ));
                    if entry.3 {
                        assert_eq!((entry.0, entry.1), (y, v.normal));
                        shared += 1;
                        if entry.2 != blend {
                            discontinuities += 1;
                        }
                    }
                    entry.3 = true;
                }
            } else if p.normal.is_some() {
                assert_eq!(p.vertices.len(), p.tangents.len());
                for (v, t) in p.vertices.iter().zip(&p.tangents) {
                    let tangent = Vec3::new(t[0] as f32, t[1] as f32, t[2] as f32) / 127.;
                    assert!(Vec3::from(v.normal).dot(tangent).abs() < 0.012);
                    assert!(matches!(t[3], -127 | 127));
                }
            }
        }
        assert_eq!(actual, triangles);
        assert!(shared > 1000);
        for &(x0, x1, z0, z1, level) in &world.water {
            let (x, z) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
            assert_eq!(ground.water(x, z), level);
            assert!(ground.terrain(x, z).is_some());
        }
        let norms = &world.textures[world.water_look.still];
        assert!(norms.levels[0]
            .chunks_exact(4)
            .any(|p| p[0].abs_diff(128) > 8));
        assert_eq!(norms.levels.last().unwrap().len(), 4);
        println!("{source:?}: {actual} LAND triangles, {shared} shared vertices, {discontinuities} paint mismatches, palette max {slots}, {} albedo formats/sizes, {} water cells", classes.len(), world.water.len());
        assert_eq!(discontinuities, 0, "edge paint differs");
    }
}

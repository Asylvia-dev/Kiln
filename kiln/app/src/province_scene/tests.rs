use super::*;
use crate::{collision::Collision, province};
use kiln_core::player::Ground;
use kiln_formats::exterior::Source;
use std::collections::hash_map::Entry;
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
        let unit = region.metres_per_unit;
        let tree_count = region
            .placements
            .iter()
            .filter(|p| p.model.starts_with(r"trees\"))
            .count();
        let triangles: usize = region
            .lands
            .iter()
            .map(|l| 2 * (l.grid.side - 1).pow(2))
            .sum();
        let world = build(region).unwrap();
        if source == Source::Morrowind {
            // Chargen-era shack door with rotation on multiple axes. Its first root-local
            // vertex and placed XYZ were independently surveyed in the base master/NIF.
            let door = world.placed.iter().find(|p| p.form == 0x1bd76).unwrap();
            let point = door
                .m
                .transform_point3(Vec3::new(-35.38178, -2.80606, -75.73219));
            let surveyed = Vec3::new(-12213.228, 290.96866, 74468.42) * unit;
            assert!(point.distance(surveyed) < 0.001);
        }
        let ground = Collision::build(&world);
        let mut edges = HashMap::new();
        let mut discontinuities = 0;
        let mut shared = 0;
        let mut actual = 0;
        let mut cards = 0;
        let mut classes = [BTreeSet::new(), BTreeSet::new()];
        for material in &world.land_textures {
            for (role, id) in [Some(material.diffuse), material.normal]
                .into_iter()
                .enumerate()
            {
                if let Some(id) = id {
                    let tex = &world.textures[id];
                    assert!(tex.width.is_power_of_two() && tex.width == tex.height);
                    classes[role].insert((tex.format as u8, tex.width));
                }
            }
        }
        assert!(classes.iter().all(|keys| keys.len() <= 6)); // GPU terrain arrays per role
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
                    }
                    match edges.entry((x.to_bits(), z.to_bits())) {
                        Entry::Vacant(slot) => {
                            slot.insert((y, v.normal, blend));
                        }
                        Entry::Occupied(slot) => {
                            let (height, normal, previous) = slot.get();
                            assert_eq!((*height, *normal), (y, v.normal));
                            shared += 1;
                            if previous != &blend {
                                discontinuities += 1;
                            }
                        }
                    }
                }
            } else if p.surface.flags & surf::BILLBOARD != 0 {
                cards += p.vertices.len() / 4;
                assert_eq!(p.vertices.len() / 4 * 6, p.indices.len());
                for card in p.vertices.chunks_exact(4) {
                    assert!(card.iter().all(|v| v.pos == card[0].pos));
                    assert!(card[0].normal[0] < 0. && card[1].normal[0] > 0.);
                    assert!(card[0].normal[1] == 0. && card[2].normal[1] > 0.);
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
        assert_eq!(cards, tree_count);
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
        println!("{source:?}: {actual} LAND triangles, {shared} shared vertices, {discontinuities} paint mismatches, palette max {slots}, {}/{} colour/normal array classes, {} water cells", classes[0].len(), classes[1].len(), world.water.len());
        assert_eq!(discontinuities, 0, "edge paint differs");
    }
}

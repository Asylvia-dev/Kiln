//! Adapt the older games' painted LANDs, local NIF geometry and placements to Kiln's
//! static GPU scene. Render-space positions are metres, with east +X and north -Z.

mod terrain;
#[cfg(test)]
mod tests;
mod water;

use crate::world::{
    pack_tangent, ref_rotation, surf, Part, Pbr, Placed, Surface, TexData, Vertex, WaterLook,
    WorldData,
};
use glam::{Mat4, Vec2, Vec3};
use kiln_formats::dds::Format;
use kiln_formats::exterior::{MeshShape, Region};
use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::sync::Arc;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn part(vertices: Vec<Vertex>, indices: Vec<u32>) -> Part {
    Part {
        vertices,
        indices,
        mesh_key: None,
        lod_cells: Vec::new(),
        texture: 0,
        normal: None,
        tangents: Vec::new(),
        surface: Surface::PLAIN,
        alpha_test: None,
        two_sided: false,
        instances: vec![Mat4::IDENTITY],
        solid: false,
        water: false,
        land: None,
        pbr: Pbr::NONE,
    }
}

fn pixel(color: [u8; 4]) -> TexData {
    TexData {
        format: Format::Rgba8,
        width: 1,
        height: 1,
        levels: vec![color.to_vec()],
    }
}

fn normal_map(diffuse: &str, textures: &HashMap<String, usize>) -> Option<usize> {
    let (base, _) = diffuse.rsplit_once('.')?;
    textures.get(&format!("{base}_n.dds")).copied()
}

/// Some classic NIFs omit normals. Rebuild those from the indexed faces. Normal-mapped
/// shapes also need the tangent directions of the artist's UVs, including mirrored islands.
fn mesh_frames(part: &mut Part) {
    let missing = part
        .vertices
        .iter()
        .any(|v| Vec3::from(v.normal).try_normalize().is_none());
    if !missing && part.normal.is_none() {
        return;
    }
    let mut normals = vec![Vec3::ZERO; if missing { part.vertices.len() } else { 0 }];
    let mut frames = vec![
        (Vec3::ZERO, Vec3::ZERO);
        if part.normal.is_some() {
            part.vertices.len()
        } else {
            0
        }
    ];
    for tri in part.indices.chunks_exact(3) {
        let ids = [tri[0], tri[1], tri[2]].map(|i| i as usize);
        let [a, b, c] = ids.map(|i| Vec3::from(part.vertices[i].pos));
        let (ab, ac) = (b - a, c - a);
        if missing {
            let area = ab.cross(ac);
            for id in ids {
                normals[id] += area;
            }
        }
        if !frames.is_empty() {
            let [a, b, c] = ids.map(|i| Vec2::from(part.vertices[i].uv));
            let (du, dv) = (b - a, c - a);
            let det = du.perp_dot(dv);
            if det.abs() > 1e-8 {
                let tangent = (ab * dv.y - ac * du.y) / det;
                let bitangent = (ac * du.x - ab * dv.x) / det;
                for id in ids {
                    frames[id].0 += tangent;
                    frames[id].1 += bitangent;
                }
            }
        }
    }
    for (i, v) in part.vertices.iter_mut().enumerate() {
        let n = Vec3::from(v.normal)
            .try_normalize()
            .unwrap_or_else(|| normals[i].normalize_or(Vec3::Z));
        v.normal = n.to_array();
        if !frames.is_empty() {
            let (t, b) = frames[i];
            let t = (t - n * n.dot(t)).normalize_or(n.any_orthonormal_vector());
            part.tangents
                .push(pack_tangent(v.normal, t.to_array(), b.to_array()));
        }
    }
}

fn mesh_part(shape: MeshShape, textures: &HashMap<String, usize>, vegetation: bool) -> Part {
    let vertices = shape
        .vertices
        .into_iter()
        .map(|v| Vertex {
            pos: v.position,
            normal: v.normal,
            uv: v.uv,
            color: v.color,
        })
        .collect();
    let mut p = part(vertices, shape.indices);
    if let Some(path) = shape.texture {
        p.texture = textures.get(&path).copied().unwrap_or(0);
        p.normal = normal_map(&path, textures);
        if p.normal.is_some() {
            p.surface.flags |= surf::NORMAL_MAP;
        }
    }
    p.alpha_test = shape.alpha_test;
    p.two_sided = shape.two_sided;
    if p.alpha_test.is_some() {
        p.surface.flags |= surf::VERTEX_ALPHA;
        if vegetation {
            p.surface.flags |= surf::FOLIAGE;
            p.two_sided = true;
        }
    }
    mesh_frames(&mut p);
    p
}

fn collision_part(triangles: Vec<[[f32; 3]; 3]>, instances: Vec<Mat4>) -> Part {
    let vertices: Vec<_> = triangles
        .into_iter()
        .flatten()
        .map(|pos| Vertex {
            pos,
            normal: [0., 0., 1.],
            uv: [0.; 2],
            color: [255; 4],
        })
        .collect();
    let indices = (0..vertices.len() as u32).collect();
    let mut p = part(vertices, indices);
    p.instances = instances;
    p.solid = true;
    p.surface.flags = surf::COLLISION_ONLY;
    p
}

/// The GPU turns one card toward the camera in the colour pass and toward the sun in
/// the shadow pass. Its vertex format stores the world-space tree root and corner offsets.
fn tree_cards(p: &mut Part, placements: &[Mat4]) {
    let corners = std::mem::take(&mut p.vertices);
    let face = std::mem::take(&mut p.indices);
    for transform in placements {
        let first = p.vertices.len() as u32;
        let scale = transform.x_axis.truncate().length();
        for corner in &corners {
            let mut uv = corner.uv;
            if transform.x_axis.x < 0. {
                uv[0] = 1. - uv[0];
            }
            p.vertices.push(Vertex {
                pos: transform.w_axis.truncate().to_array(),
                normal: [corner.pos[0] * scale, corner.pos[2] * scale, 0.],
                uv,
                color: corner.color,
            });
        }
        p.indices.extend(face.iter().map(|&i| first + i));
    }
    p.tangents.clear();
    p.surface.flags |= surf::BILLBOARD;
}

pub(crate) fn build(region: Region) -> Result<WorldData> {
    let cell = region.cell_units as f32;
    let unit = region.metres_per_unit;
    let native_to_metres = Mat4::from_cols_array(&[
        unit, 0., 0., 0., 0., 0., -unit, 0., 0., unit, 0., 0., 0., 0., 0., 1.,
    ]);
    let mut world = WorldData {
        point_lights: Vec::new(),
        interior_light: None,
        interior_instances: Vec::new(),
        centre: region.centre,
        water: Vec::new(),
        placed: Vec::new(),
        parts: Vec::new(),
        texture_keys: vec![
            "plain:white".into(),
            format!("{:?}/water-normal", region.source),
        ],
        textures: vec![
            Arc::new(pixel([255; 4])),
            Arc::new(water::normal(
                region.textures.get(kiln_formats::tes3::WATER_SURFACE),
            )),
        ],
        land_textures: Vec::new(),
        terrain: HashMap::new(),
        snow_maps: [None; 4],
        cloud_maps: None,
        stats: String::new(),
        water_look: WaterLook {
            flow: pixel([128, 128, 0, 0]),
            flow_origin: [0.; 2],
            flow_size: cell,
            still: 1,
            flowing: 1,
        },
    };
    let mut textures = HashMap::new();
    for (path, image) in region.textures {
        textures.insert(path.clone(), world.textures.len());
        world
            .texture_keys
            .push(format!("{:?}/{path}", region.source));
        world.textures.push(Arc::new(TexData {
            format: image.format,
            width: image.width,
            height: image.height,
            levels: image.levels,
        }));
    }
    terrain::add(
        &mut world,
        &region.lands,
        region.source,
        cell,
        unit,
        &textures,
    )?;

    let mut instances = BTreeMap::<String, (Vec<u32>, Vec<Mat4>)>::new();
    for p in region.placements {
        let translation = Mat4::from_translation(Vec3::from(p.position));
        let rotation = Mat4::from_mat3(ref_rotation(p.rotation));
        let (references, placements) = instances.entry(p.model).or_default();
        references.push(p.reference);
        placements.push(
            native_to_metres * translation * rotation * Mat4::from_scale(Vec3::splat(p.scale)),
        );
    }
    for (path, model) in region.models {
        let Some((references, placements)) = instances.remove(&path) else {
            continue;
        };
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        let billboard = path
            .split('#')
            .next()
            .is_some_and(|file| file.ends_with(".spt"));
        let vegetation = path.contains(r"\flora_")
            || path.contains(r"\plants\")
            || path.contains(r"\trees\")
            || billboard;
        for (index, shape) in model.shapes.into_iter().enumerate() {
            if shape.indices.is_empty() {
                continue;
            }
            let mut p = mesh_part(shape, &textures, vegetation);
            for v in &p.vertices {
                lo = lo.min(Vec3::from(v.pos));
                hi = hi.max(Vec3::from(v.pos));
            }
            if billboard {
                tree_cards(&mut p, &placements);
            } else {
                p.mesh_key = Some((format!("{:?}/{path}", region.source), index));
                p.instances.clone_from(&placements);
            }
            world.parts.push(p);
        }
        if lo.is_finite() {
            world.placed.extend(
                references
                    .into_iter()
                    .zip(&placements)
                    .map(|(form, &m)| Placed {
                        form,
                        model: path.clone(),
                        m,
                        lo,
                        hi,
                    }),
            );
        }
        if !model.collision.is_empty() {
            world
                .parts
                .push(collision_part(model.collision, placements));
        }
    }
    world.stats = format!("{} | {} LANDs, {} placed objects, {} land materials, {} installed textures, {} diagnosed assets",
        region.source.edition(), region.lands.len(), world.placed.len(), world.land_textures.len(), textures.len(), region.issues.len());
    Ok(world)
}

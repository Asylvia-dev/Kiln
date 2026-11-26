//! TES4 Havok shape graph. Strip vertices are in NIF units already. Rigid-bodyT
//! translations, box half extents, hull vertices and shape transforms use the 7:1 scale.
use super::{get, refs, Block, Cur, Result, Triangle, Xf};

const HK: f32 = 7.0;
type Point = [f32; 3];
fn solid(filter: i32) -> bool {
    matches!(filter & 0xff, 1..=6 | 9 | 10 | 13 | 14 | 17 | 19)
}
fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn hull(c: &mut Cur) -> Result<Vec<Triangle>> {
    c.skip(32)?; // material, radius, vertex and normal properties
    let count = c.u32()? as usize;
    let mut vertices = Vec::new();
    for _ in 0..count {
        let v = c.vec3()?;
        c.skip(4)?;
        if !vertices.contains(&v) {
            vertices.push(v);
        }
    }
    let mut triangles = Vec::new();
    // Havok stores the boundary planes. Walk each plane's incident vertices in circular order.
    for _ in 0..c.u32()? {
        let normal = c.vec3()?;
        let d = c.f32()?;
        let mut ring: Vec<_> = vertices
            .iter()
            .copied()
            .filter(|&v| (dot(normal, v) + d).abs() < 0.002)
            .collect();
        // Some source hulls include bevel planes that touch only one vertex or one
        // edge. Those constrain the hull without forming a polygon of their own.
        if ring.len() < 3 {
            continue;
        }
        let center = std::array::from_fn(|i| ring.iter().map(|p| p[i]).sum::<f32>() / ring.len() as f32);
        let x = sub(ring[0], center);
        let y = cross(normal, x);
        ring.sort_by(|&a, &b| {
            let angle = |p| {
                let v = sub(p, center);
                dot(v, y).atan2(dot(v, x))
            };
            angle(a).total_cmp(&angle(b))
        });
        for i in 1..ring.len() - 1 {
            triangles.push([ring[0], ring[i], ring[i + 1]].map(|p| p.map(|v| v * HK)));
        }
    }
    if triangles.is_empty() {
        return Err("no faces on bhkConvexVerticesShape planes".into());
    }
    Ok(triangles)
}

fn capsule(c: &mut Cur) -> Result<Vec<Triangle>> {
    c.skip(4)?; // material
    let radius = c.f32()? * HK;
    c.skip(8)?;
    let a = c.vec3()?.map(|x| x * HK);
    c.skip(4)?;
    let b = c.vec3()?.map(|x| x * HK);
    c.skip(4)?;
    let delta = sub(b, a);
    let length = dot(delta, delta).sqrt();
    if length <= 0. || radius <= 0. {
        return Err("invalid bhkCapsuleShape dimensions".into());
    }
    let axis = delta.map(|v| v / length);
    let side = cross(
        axis,
        if axis[2].abs() < 0.8 {
            [0., 0., 1.]
        } else {
            [0., 1., 0.]
        },
    );
    let x = side.map(|v| v / dot(side, side).sqrt());
    let y = cross(axis, x);
    let mut faces = Vec::new();
    let mut previous = None;
    // Two hemispheres meet the cylindrical segment at the authored endpoints.
    for (end, base) in [a, b].into_iter().enumerate() {
        for step in 0..=4 {
            let phi = ((end * 4 + step) as f32 / 8. - 0.5) * std::f32::consts::PI;
            let ring: [Point; 12] = std::array::from_fn(|i| {
                let theta = std::f32::consts::TAU * i as f32 / 12.;
                std::array::from_fn(|j| {
                    base[j]
                        + radius
                            * (axis[j] * phi.sin() + phi.cos() * (x[j] * theta.cos() + y[j] * theta.sin()))
                })
            });
            if let Some(last) = previous {
                let last: [Point; 12] = last;
                for i in 0..12 {
                    let j = (i + 1) % 12;
                    if end != 0 || step != 1 {
                        faces.push([last[i], last[j], ring[i]]);
                    }
                    if end != 1 || step != 4 {
                        faces.push([last[j], ring[j], ring[i]]);
                    }
                }
            }
            previous = Some(ring);
        }
    }
    Ok(faces)
}

pub(super) fn block(c: &mut Cur, kind: &str) -> Result<Block> {
    Ok(match kind {
        "bhkSimpleShapePhantom" => {
            let shape = c.i32()?;
            c.skip(24 + 8 + 64)?; // world filter/info, padding and phantom transform
            Block::Body(shape, Xf::ID, false)
        }
        "bhkCollisionObject" | "bhkSPCollisionObject" => {
            let target = c.i32()?;
            c.skip(2)?;
            Block::Collision(target, c.i32()?)
        }
        "bhkRigidBody" | "bhkRigidBodyT" => {
            let shape = c.i32()?;
            let layer = c.i32()?;
            c.skip(44)?; // world info, entity info, rigid-body parameters
            let t = c.vec3()?.map(|v| v * HK);
            c.skip(4)?;
            let [x, y, z] = c.vec3()?;
            let w = c.f32()?;
            let m = [
                [
                    1. - 2. * (y * y + z * z),
                    2. * (x * y - z * w),
                    2. * (x * z + y * w),
                ],
                [
                    2. * (x * y + z * w),
                    1. - 2. * (x * x + z * z),
                    2. * (y * z - x * w),
                ],
                [
                    2. * (x * z - y * w),
                    2. * (y * z + x * w),
                    1. - 2. * (x * x + y * y),
                ],
            ];
            c.skip(144)?;
            refs(c)?;
            c.skip(4)?;
            Block::Body(
                shape,
                if kind == "bhkRigidBodyT" {
                    Xf { t, m, s: 1. }
                } else {
                    Xf::ID
                },
                solid(layer),
            )
        }
        "bhkMoppBvTreeShape" => {
            let child = c.i32()?;
            c.skip(16)?;
            let size = c.u32()? as usize;
            c.skip(16 + size)?;
            Block::Link(child, Xf::ID)
        }
        "bhkNiTriStripsShape" => {
            c.skip(32)?;
            let scale = c.vec3()?;
            c.skip(4)?;
            let strips = refs(c)?;
            let filters = refs(c)?;
            if filters.len() != strips.len() {
                return Err("collision strip/filter count mismatch".into());
            }
            Block::Strips(
                strips
                    .into_iter()
                    .zip(filters)
                    .filter_map(|(id, f)| solid(f).then_some(id))
                    .collect(),
                scale,
            )
        }
        "bhkConvexVerticesShape" => Block::Faces(hull(c)?),
        "bhkCapsuleShape" => Block::Faces(capsule(c)?),
        "bhkBoxShape" => {
            c.skip(16)?;
            let extent = c.vec3()?.map(|e| e * HK);
            c.skip(4)?;
            let p: [Point; 8] = std::array::from_fn(|i| {
                std::array::from_fn(|j| if i & (1 << j) == 0 { -extent[j] } else { extent[j] })
            });
            let mut faces = Vec::new();
            for [a, b, c, d] in [
                [0, 2, 3, 1],
                [4, 5, 7, 6],
                [0, 1, 5, 4],
                [2, 6, 7, 3],
                [0, 4, 6, 2],
                [1, 3, 7, 5],
            ] {
                faces.extend([[p[a], p[b], p[c]], [p[a], p[c], p[d]]]);
            }
            Block::Faces(faces)
        }
        "bhkConvexTransformShape" | "bhkTransformShape" => {
            let child = c.i32()?;
            c.skip(16)?;
            let mut m = [[0.; 3]; 3];
            for col in 0..3 {
                for row in &mut m {
                    row[col] = c.f32()?;
                }
                c.skip(4)?;
            }
            let t = c.vec3()?.map(|v| v * HK);
            c.skip(4)?;
            Block::Link(child, Xf { m, t, s: 1. })
        }
        "bhkListShape" => {
            let children = refs(c)?;
            c.skip(28)?;
            refs(c)?;
            Block::Children(children)
        }
        "bhkPrismaticConstraint" => {
            c.skip(16 + 8 * 16 + 12)?;
            Block::Other
        }
        _ => return Err(format!("unsupported TES4 NIF block {kind}").into()),
    })
}

pub(super) fn collect(
    blocks: &[Block],
    id: i32,
    xf: &Xf,
    faces: &mut Vec<Triangle>,
    depth: usize,
) -> Result<()> {
    if depth > 64 {
        return Err("cyclic or excessively deep Havok graph".into());
    }
    match get(blocks, id)? {
        Block::Body(child, local, enabled) => {
            if *enabled {
                collect(blocks, *child, &xf.then(local), faces, depth + 1)?;
            }
        }
        Block::Link(child, local) => collect(blocks, *child, &xf.then(local), faces, depth + 1)?,
        Block::Children(children) => {
            for &child in children {
                collect(blocks, child, xf, faces, depth + 1)?;
            }
        }
        Block::Faces(tris) => faces.extend(tris.iter().map(|t| t.map(|p| xf.apply(p)))),
        Block::Strips(strips, scale) => {
            for &id in strips {
                let Block::Data(mesh) = get(blocks, id)? else {
                    return Err("invalid collision strip link".into());
                };
                for tri in mesh.indices.chunks_exact(3) {
                    faces.push(std::array::from_fn(|i| {
                        let p = mesh.vertices[tri[i] as usize].position;
                        xf.apply(std::array::from_fn(|j| p[j] * scale[j]))
                    }));
                }
            }
        }
        _ => return Err("invalid Havok shape graph".into()),
    }
    Ok(())
}

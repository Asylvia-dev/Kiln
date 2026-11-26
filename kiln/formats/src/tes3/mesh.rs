//! NIF 4.0.0.2 scene graph (niftools' nif.xml). Old NIF booleans occupy four
//! bytes and any nonzero value is true. Every block has to be consumed in full.
use super::Result;
use crate::{
    bin::Cur,
    exterior::{MeshShape, MeshVertex, Model},
    nif::Xf,
};

struct Av {
    name: String,
    extra: i32,
    flags: u16,
    local: Xf,
    properties: Vec<i32>,
}
struct Geometry {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    uvs: Vec<Vec<[f32; 2]>>,
    indices: Vec<u32>,
}
enum Block {
    Node(Av, Vec<i32>, bool),
    Shape(Av, i32),
    Particle(Av),
    Geometry(Geometry),
    Material([f32; 4]),
    Texture(Option<(i32, usize)>),
    Source(String),
    Alpha(Option<f32>),
    Extra(i32, String),
    Other,
}

fn links(c: &mut Cur) -> Result<Vec<i32>> {
    let count = c.u32()? as usize;
    let mut items = Cur::new(c.bytes(4 * count)?);
    Ok((0..count)
        .map(|_| items.i32())
        .collect::<std::result::Result<_, _>>()?)
}
fn object_net(c: &mut Cur) -> Result<(String, i32)> {
    let name = c.sized_string()?;
    let extra = c.i32()?;
    c.skip(4)?;
    Ok((name, extra))
}
fn av(c: &mut Cur) -> Result<Av> {
    let (name, extra) = object_net(c)?;
    let flags = c.u16()?;
    let t = c.vec3()?;
    let m = [c.vec3()?, c.vec3()?, c.vec3()?];
    let s = c.f32()?;
    c.skip(12)?;
    let properties = links(c)?;
    if c.u32()? != 0 {
        let bytes = match c.u32()? {
            0 => 16,
            1 => 60,
            2 => 32,
            5 => 28,
            other => return Err(format!("unsupported bound volume {other}").into()),
        };
        c.skip(bytes)?;
    }
    Ok(Av {
        name,
        extra,
        flags,
        local: Xf { t, m, s },
        properties,
    })
}

fn geometry(c: &mut Cur, particles: bool) -> Result<Geometry> {
    let n = c.u16()? as usize;
    let mut positions = Vec::new();
    if c.u32()? != 0 {
        for _ in 0..n {
            positions.push(c.vec3()?);
        }
    } else if !particles {
        return Err("NiTriShapeData lacks vertices".into());
    }
    let mut normals = Vec::new();
    if c.u32()? != 0 {
        for _ in 0..n {
            normals.push(c.vec3()?);
        }
    }
    c.skip(16)?;
    let mut colors = Vec::new();
    if c.u32()? != 0 {
        for _ in 0..n {
            colors.push([c.f32()?, c.f32()?, c.f32()?, c.f32()?]);
        }
    }
    let sets = c.u16()? as usize & 63;
    let mut uvs = Vec::new();
    if c.u32()? != 0 {
        for _ in 0..sets {
            let mut set = Vec::with_capacity(n);
            for _ in 0..n {
                set.push([c.f32()?, c.f32()?]);
            }
            uvs.push(set);
        }
    }
    let mut indices = Vec::new();
    if particles {
        c.skip(8)?; // maximum count, radius, active count
        if c.u32()? != 0 {
            c.skip(n * 4)?;
        }
        if c.u32()? != 0 {
            c.skip(n * 16)?;
        }
    } else {
        let triangles = c.u16()? as usize;
        if c.u32()? as usize != triangles * 3 {
            return Err("NiTriShapeData index count mismatch".into());
        }
        for _ in 0..3 * triangles {
            let idx = c.u16()? as usize;
            if idx >= n {
                return Err("TES3 triangle vertex out of bounds".into());
            }
            indices.push(idx as u32);
        }
        for _ in 0..c.u16()? {
            let matches = c.u16()? as usize;
            c.skip(matches * 2)?;
        }
    }
    Ok(Geometry {
        positions,
        normals,
        colors,
        uvs,
        indices,
    })
}

fn block(kind: &str, c: &mut Cur) -> Result<Block> {
    match kind {
        "NiNode" | "RootCollisionNode" | "NiBSParticleNode" => {
            let av = av(c)?;
            let children = links(c)?;
            let effects = c.u32()? as usize;
            c.skip(4 * effects)?;
            Ok(Block::Node(av, children, kind == "RootCollisionNode"))
        }
        "NiTriShape" | "NiRotatingParticles" => {
            let av = av(c)?;
            let data = c.i32()?;
            c.skip(4)?; // skin instance: rest shape is in geometry space
            Ok(if kind == "NiTriShape" {
                Block::Shape(av, data)
            } else {
                Block::Particle(av)
            })
        }
        "NiTriShapeData" => Ok(Block::Geometry(geometry(c, false)?)),
        "NiRotatingParticlesData" => {
            geometry(c, true)?;
            Ok(Block::Other)
        }
        "NiStringExtraData" => {
            let next = c.i32()?;
            c.skip(4)?;
            Ok(Block::Extra(next, c.sized_string()?))
        }
        "NiTextKeyExtraData" => {
            let next = c.i32()?;
            c.skip(4)?;
            for _ in 0..c.u32()? {
                c.skip(4)?;
                c.sized_string()?;
            }
            Ok(Block::Extra(next, String::new()))
        }
        "NiMaterialProperty" => {
            object_net(c)?;
            c.skip(2 + 12)?;
            let rgb = c.vec3()?;
            c.skip(12 + 12 + 4)?;
            let alpha = c.f32()?;
            Ok(Block::Material([rgb[0], rgb[1], rgb[2], alpha]))
        }
        "NiTexturingProperty" => {
            object_net(c)?;
            c.skip(2 + 4)?;
            let slots = c.u32()?;
            if !(5..=10).contains(&slots) {
                return Err("unsupported TES3 texture slot layout".into());
            }
            let mut base = None;
            for i in 0..slots {
                if c.u32()? != 0 {
                    let source = c.i32()?;
                    c.skip(8)?;
                    let uv = c.u32()? as usize;
                    c.skip(6)?;
                    if i == 0 {
                        base = Some((source, uv));
                    }
                    if i == 5 {
                        c.skip(24)?;
                    }
                }
            }
            Ok(Block::Texture(base))
        }
        "NiSourceTexture" => {
            object_net(c)?;
            if c.u8()? != 1 {
                return Err("embedded TES3 NIF texture".into());
            }
            let path = c.sized_string()?;
            c.skip(13)?;
            Ok(Block::Source(path))
        }
        "NiAlphaProperty" => {
            object_net(c)?;
            let flags = c.u16()?;
            let cutoff = c.u8()?;
            // Alpha-blended foliage without an explicit test still has transparent texels.
            let cut = if flags & 512 != 0 {
                Some(cutoff as f32 / 255.)
            } else if flags & 1 != 0 {
                Some(0.5)
            } else {
                None
            };
            Ok(Block::Alpha(cut))
        }
        "NiZBufferProperty" | "NiVertexColorProperty" => {
            object_net(c)?;
            c.skip(if kind == "NiZBufferProperty" { 2 } else { 10 })?;
            Ok(Block::Other)
        }
        _ => {
            super::animation::skip(kind, c)?;
            Ok(Block::Other)
        }
    }
}

fn linked(blocks: &[Block], i: i32) -> Result<&Block> {
    blocks
        .get(i as usize)
        .ok_or_else(|| format!("invalid TES3 NIF link {i}").into())
}

#[derive(Clone, Copy)]
struct State {
    world: Xf,
    hidden: bool,
    solid_branch: bool,
    no_collision: bool,
    marker: bool,
    texture: Option<(i32, usize)>,
    alpha_test: Option<f32>,
    color: [f32; 4],
}
impl State {
    fn child(mut self, av: &Av, blocks: &[Block]) -> Result<Self> {
        self.world = self.world.then(&av.local);
        self.hidden |= av.flags & 1 != 0;
        let mut extra = av.extra;
        let mut remaining = blocks.len();
        while extra != -1 {
            if remaining == 0 {
                return Err("cycle in NIF extra data".into());
            }
            remaining -= 1;
            let Block::Extra(next, s) = linked(blocks, extra)? else {
                return Err("invalid NIF extra-data link".into());
            };
            self.no_collision |= s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("NC"));
            self.marker |= s == "MRK";
            extra = *next;
        }
        for &p in &av.properties {
            match linked(blocks, p)? {
                Block::Texture(t) => self.texture = *t,
                Block::Alpha(t) => self.alpha_test = *t,
                Block::Material(c) => self.color = *c,
                _ => {}
            }
        }
        Ok(self)
    }
}

fn face_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut sums = vec![[0.; 3]; positions.len()];
    for tri in indices.chunks_exact(3) {
        let a = positions[tri[0] as usize];
        let b = positions[tri[1] as usize];
        let c = positions[tri[2] as usize];
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let normal = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        for &idx in tri {
            for (n, add) in sums[idx as usize].iter_mut().zip(normal) {
                *n += add;
            }
        }
    }
    sums
}

pub(super) fn decode(bytes: &[u8]) -> Result<Model> {
    let mut c = Cur::new(
        bytes
            .strip_prefix(b"NetImmerse File Format, Version 4.0.0.2\n")
            .ok_or("expected TES3 NIF 4.0.0.2")?,
    );
    if c.u32()? != 0x0400_0002 {
        return Err("unexpected TES3 NIF binary version".into());
    }
    let count = c.u32()? as usize;
    if count > c.left() / 4 {
        return Err("invalid TES3 NIF block count".into());
    }
    let mut blocks = Vec::with_capacity(count);
    for i in 0..count {
        let kind = c.sized_string()?;
        blocks.push(block(&kind, &mut c).map_err(|e| format!("block {i} ({kind}): {e}"))?);
    }
    let roots = links(&mut c)?;
    if c.left() != 0 {
        return Err("trailing bytes in TES3 NIF".into());
    }
    let authored = blocks.iter().any(|b| matches!(b, Block::Node(_, _, true)));
    let initial = State {
        world: Xf::ID,
        hidden: false,
        solid_branch: false,
        no_collision: false,
        marker: false,
        texture: None,
        alpha_test: None,
        color: [1.; 4],
    };
    let mut stack: Vec<_> = roots.into_iter().map(|id| (id, initial)).collect();
    let mut seen = vec![false; count];
    let mut model = Model {
        shapes: Vec::new(),
        collision: Vec::new(),
    };
    while let Some((id, parent)) = stack.pop() {
        let obj = linked(&blocks, id)?;
        if std::mem::replace(&mut seen[id as usize], true) {
            return Err("cycle or shared TES3 scene node".into());
        }
        match obj {
            Block::Node(av, children, collision) => {
                let mut state = parent.child(av, &blocks)?;
                state.solid_branch |= *collision;
                stack.extend(children.iter().filter(|&&i| i != -1).map(|&i| (i, state)));
            }
            Block::Particle(av) => {
                parent.child(av, &blocks)?;
            } // transient emitter, no static triangle surface
            Block::Shape(av, data) => {
                let state = parent.child(av, &blocks)?;
                let Block::Geometry(g) = linked(&blocks, *data)? else {
                    return Err("shape links to non-geometry".into());
                };
                if state.marker && av.name.to_ascii_lowercase().starts_with("tri editormarker") {
                    continue;
                }
                let positions: Vec<_> = g.positions.iter().map(|&v| state.world.apply(v)).collect();
                if !state.no_collision && (state.solid_branch || !authored) {
                    model.collision.extend(g.indices.chunks_exact(3).map(|t| {
                        [
                            positions[t[0] as usize],
                            positions[t[1] as usize],
                            positions[t[2] as usize],
                        ]
                    }));
                }
                if state.solid_branch || state.hidden || g.indices.is_empty() {
                    continue;
                }
                let (texture, uvs) = if let Some((id, set)) = state.texture {
                    let Block::Source(path) = linked(&blocks, id)? else {
                        return Err("texture source link invalid".into());
                    };
                    let uv = g.uvs.get(set).ok_or_else(|| {
                        format!("{} diffuse map {path} needs UV set {set}", av.name)
                    })?;
                    (Some(path.clone()), Some(uv))
                } else {
                    (None, None)
                };
                let normals = if g.normals.is_empty() {
                    face_normals(&positions, &g.indices)
                } else {
                    g.normals.iter().map(|&n| state.world.rotate(n)).collect()
                };
                let vertices = positions
                    .into_iter()
                    .enumerate()
                    .map(|(i, position)| {
                        let raw = normals[i];
                        let len = raw.iter().map(|v| v * v).sum::<f32>().sqrt();
                        let normal = if len > 0.00001 {
                            raw.map(|v| v / len)
                        } else {
                            [0., 0., 1.]
                        };
                        let rgba = g.colors.get(i).copied().unwrap_or([1.; 4]);
                        let color = std::array::from_fn(|k| {
                            (rgba[k] * state.color[k] * 255.).round().clamp(0., 255.) as u8
                        });
                        MeshVertex {
                            position,
                            normal,
                            uv: uvs.map_or([0.; 2], |u| u[i]),
                            color,
                        }
                    })
                    .collect();
                model.shapes.push(MeshShape {
                    name: av.name.clone(),
                    vertices,
                    indices: g.indices.clone(),
                    texture,
                    alpha_test: state.alpha_test,
                    two_sided: false,
                });
            }
            _ => return Err("TES3 scene child is not an AV object".into()),
        }
    }
    Ok(model)
}

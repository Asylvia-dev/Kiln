//! The static NIF 4.0.0.2 blocks used by the lighthouse (niftools' nif.xml).
//! These files have no block-size table. An unknown block must stop parsing.

use super::Result;
use crate::{bin::Cur, nif::Xf};

type Triangle = [[f32; 3]; 3];
pub(super) struct Mesh {
    pub visual: Vec<Triangle>,
    pub collision: Vec<Triangle>,
}

enum Block {
    Node {
        local: Xf,
        children: Vec<i32>,
        collision: bool,
    },
    Shape {
        local: Xf,
        data: i32,
    },
    Triangles(Vec<Triangle>),
    Property,
}

fn links(c: &mut Cur) -> Result<Vec<i32>> {
    let count = c.u32()? as usize;
    let mut items = Cur::new(c.bytes(count * 4)?);
    Ok((0..count)
        .map(|_| items.i32())
        .collect::<std::result::Result<_, _>>()?)
}

fn object_net(c: &mut Cur) -> Result<()> {
    let len = c.u32()? as usize; // inline object name, extra-data link, controller link
    c.skip(len + 8)?;
    Ok(())
}

fn transform(c: &mut Cur) -> Result<Xf> {
    object_net(c)?;
    c.skip(2)?; // flags
    let t = c.vec3()?;
    let m = [c.vec3()?, c.vec3()?, c.vec3()?];
    let s = c.f32()?;
    c.skip(12)?; // velocity
    let properties = c.u32()? as usize;
    c.skip(properties * 4)?;
    if c.u32()? != 0 {
        return Err("unsupported TES3 NIF bounding volume".into());
    }
    Ok(Xf { t, m, s })
}

fn geometry(c: &mut Cur) -> Result<Vec<Triangle>> {
    let vertices = c.u16()? as usize;
    if c.u32()? == 0 {
        return Err("NiTriShapeData lacks vertices".into());
    }
    let positions = (0..vertices)
        .map(|_| c.vec3())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if c.u32()? != 0 {
        c.skip(12 * vertices)?;
    } // normals
    c.skip(16)?; // bounding sphere
    if c.u32()? != 0 {
        c.skip(16 * vertices)?;
    } // colours
    let uv_sets = c.u16()? as usize & 63;
    if c.u32()? != 0 {
        c.skip(8 * vertices * uv_sets)?;
    }
    let count = c.u16()? as usize;
    if c.u32()? as usize != 3 * count {
        return Err("NiTriShapeData index count mismatch".into());
    }
    let mut triangles = Vec::with_capacity(count);
    for _ in 0..count {
        let mut triangle = [[0.0; 3]; 3];
        for point in &mut triangle {
            *point = *positions
                .get(c.u16()? as usize)
                .ok_or("NiTriShapeData vertex out of bounds")?;
        }
        triangles.push(triangle);
    }
    for _ in 0..c.u16()? {
        let matches = c.u16()? as usize;
        c.skip(2 * matches)?;
    }
    Ok(triangles)
}

fn block(kind: &str, c: &mut Cur) -> Result<Block> {
    match kind {
        "NiNode" | "RootCollisionNode" => {
            let local = transform(c)?;
            let children = links(c)?;
            let effects = c.u32()? as usize;
            c.skip(effects * 4)?;
            Ok(Block::Node {
                local,
                children,
                collision: kind == "RootCollisionNode",
            })
        }
        "NiTriShape" => {
            let local = transform(c)?;
            let data = c.i32()?;
            if c.i32()? != -1 {
                return Err("skinned TES3 shape in static landmark".into());
            }
            Ok(Block::Shape { local, data })
        }
        "NiTriShapeData" => Ok(Block::Triangles(geometry(c)?)),
        "NiMaterialProperty" => {
            object_net(c)?;
            c.skip(2 + 4 * 12 + 2 * 4)?; // flags, four colours, gloss and alpha
            Ok(Block::Property)
        }
        "NiTexturingProperty" => {
            object_net(c)?;
            c.skip(2 + 4)?; // flags and apply mode
            let slots = c.u32()?;
            if !(5..=10).contains(&slots) {
                return Err("unknown TES3 NIF texture slot layout".into());
            }
            for slot in 0..slots {
                // Old NIF booleans occupy four bytes and any nonzero value is true.
                if c.u32()? != 0 {
                    c.skip(22)?; // source, clamp and filter modes, UV set and PS2 fields
                    if slot == 5 {
                        c.skip(24)?;
                    } // bump-map scale, offset, 2x2 matrix
                }
            }
            Ok(Block::Property)
        }
        "NiSourceTexture" => {
            object_net(c)?;
            if c.u8()? != 1 {
                return Err("embedded TES3 NIF texture not supported".into());
            }
            let len = c.u32()? as usize;
            c.skip(len + 13)?; // filename, format preferences, static flag
            Ok(Block::Property)
        }
        _ => Err(format!("unsupported TES3 NIF block {kind}").into()),
    }
}

fn linked(blocks: &[Block], id: i32) -> Result<&Block> {
    blocks
        .get(id as usize)
        .ok_or_else(|| format!("invalid TES3 NIF link {id}").into())
}

pub(super) fn decode(bytes: &[u8]) -> Result<Mesh> {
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
    let mut stack: Vec<_> = roots.into_iter().map(|id| (id, Xf::ID, false)).collect();
    let mut seen = vec![false; count];
    let mut mesh = Mesh {
        visual: Vec::new(),
        collision: Vec::new(),
    };
    while let Some((id, parent, colliding)) = stack.pop() {
        let child = linked(&blocks, id)?;
        if std::mem::replace(&mut seen[id as usize], true) {
            return Err("cycle or shared AV node in static TES3 NIF".into());
        }
        match child {
            Block::Node {
                local,
                children,
                collision,
            } => {
                let world = parent.then(local);
                stack.extend(
                    children
                        .iter()
                        .filter(|&&id| id != -1)
                        .map(|&id| (id, world, colliding || *collision)),
                );
            }
            Block::Shape { local, data } => {
                let Block::Triangles(faces) = linked(&blocks, *data)? else {
                    return Err("NiTriShape links to non-geometry".into());
                };
                let world = parent.then(local);
                let output = if colliding {
                    &mut mesh.collision
                } else {
                    &mut mesh.visual
                };
                output.extend(faces.iter().map(|face| face.map(|p| world.apply(p))));
            }
            _ => return Err("TES3 NIF child is not a scene object".into()),
        }
    }
    if mesh.visual.is_empty() || mesh.collision.is_empty() {
        return Err("landmark needs visible shapes and an authored RootCollisionNode".into());
    }
    Ok(mesh)
}

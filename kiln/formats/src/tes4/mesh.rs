//! Gamebryo 20.0.0.4 static meshes with Oblivion's strip-based Havok collision.
//! Blocks have no byte sizes in this version. Walk their fields in nif.xml order and
//! follow the root's references separately for the visible mesh and collision.

use super::Result;
use crate::bin::Cur;
use crate::nif::Xf;

pub(super) const COLLISION_SOURCE: &str = "bhkMoppBvTreeShape / bhkNiTriStripsShape";
type Triangle = [[f32; 3]; 3];

enum Block {
    Node {
        xf: Xf,
        children: Vec<i32>,
        collision: i32,
    },
    Geometry {
        data: i32,
        xf: Xf,
    },
    Strips(Vec<Triangle>),
    Collision {
        target: i32,
        body: i32,
    },
    Body(i32),
    Mopp(i32),
    Shape {
        strips: Vec<i32>,
        scale: [f32; 3],
    },
    Property,
}

fn refs(c: &mut Cur) -> Result<Vec<i32>> {
    let n = c.u32()? as usize;
    Ok(c.bytes(n * 4)?
        .chunks_exact(4)
        .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
        .collect())
}

fn sized_bytes(c: &mut Cur) -> Result<()> {
    let len = c.u32()? as usize;
    Ok(c.skip(len)?)
}

fn object_net(c: &mut Cur) -> Result<()> {
    sized_bytes(c)?; // name
    let extras = c.u32()? as usize;
    Ok(c.skip(extras * 4 + 4)?) // extra data and controller
}

fn av(c: &mut Cur) -> Result<(Xf, i32)> {
    object_net(c)?;
    c.u16()?; // flags
    let xf = Xf {
        t: c.vec3()?,
        m: [c.vec3()?, c.vec3()?, c.vec3()?],
        s: c.f32()?,
    };
    let properties = c.u32()? as usize;
    c.skip(properties * 4)?;
    Ok((xf, c.i32()?))
}

fn strips(c: &mut Cur) -> Result<Vec<Triangle>> {
    c.skip(4)?; // group
    let n = c.u16()? as usize;
    c.skip(2)?; // keep and compress flags
    if c.u8()? == 0 {
        return Err("NiTriStripsData has no vertex positions".into());
    }
    let vertices = (0..n).map(|_| c.vec3()).collect::<crate::bin::R<Vec<_>>>()?;
    let flags = c.u16()?;
    if c.u8()? != 0 {
        c.skip(12 * n)?; // normals
        if flags & 4096 != 0 {
            c.skip(24 * n)?;
        } // tangents + bitangents
    }
    c.skip(16)?; // bounding sphere
    if c.u8()? != 0 {
        c.skip(16 * n)?;
    } // colours
    c.skip(8 * n * usize::from(flags & 63) + 6)?; // UVs, consistency, additional data
    let declared = c.u16()? as usize;
    let count = c.u16()?;
    let lengths = (0..count).map(|_| c.u16()).collect::<crate::bin::R<Vec<_>>>()?;
    if c.u8()? == 0 {
        return Err("NiTriStripsData has no indices".into());
    }
    if lengths
        .iter()
        .map(|n| usize::from(n.saturating_sub(2)))
        .sum::<usize>()
        != declared
    {
        return Err("NiTriStripsData length/triangle count mismatch".into());
    }
    let mut faces = Vec::new();
    for len in lengths {
        let (mut a, mut b) = (0, 0);
        for corner in 0..len {
            let d = c.u16()? as usize;
            if d >= n {
                return Err("NiTriStripsData index outside vertices".into());
            }
            if corner >= 2 && a != b && a != d && b != d {
                let face = if corner % 2 == 0 { [a, b, d] } else { [b, a, d] };
                faces.push(face.map(|i| vertices[i]));
            }
            (a, b) = (b, d);
        }
    }
    Ok(faces)
}

fn texture_slot(c: &mut Cur) -> Result<bool> {
    let present = c.u8()? != 0;
    if present {
        c.skip(16)?; // source, clamp/filter, UV set
        if c.u8()? != 0 {
            c.skip(32)?;
        } // UV transform
    }
    Ok(present)
}

fn block(c: &mut Cur, kind: &str) -> Result<Block> {
    match kind {
        "NiNode" => {
            let (xf, collision) = av(c)?;
            let children = refs(c)?;
            refs(c)?; // effects
            return Ok(Block::Node {
                xf,
                children,
                collision,
            });
        }
        "NiTriStrips" => {
            let (xf, collision) = av(c)?;
            let data = c.i32()?;
            if c.i32()? != -1 || collision != -1 {
                return Err("expected static NiTriStrips under the colliding root".into());
            }
            if c.u8()? != 0 {
                sized_bytes(c)?;
                c.skip(4)?;
            } // shader
            return Ok(Block::Geometry { data, xf });
        }
        "NiTriStripsData" => return Ok(Block::Strips(strips(c)?)),
        "bhkNiTriStripsShape" => {
            c.skip(32)?; // material, radius, unused bytes, grow-by
            let scale = c.vec3()?;
            c.skip(4)?;
            let strips = refs(c)?;
            let filters = refs(c)?; // one HavokFilter per strip block
            if filters.len() != strips.len() || filters.iter().any(|f| f & 0xff != 1) {
                return Err("expected static collision layers in bhkNiTriStripsShape".into());
            }
            return Ok(Block::Shape { strips, scale });
        }
        "bhkMoppBvTreeShape" => {
            let shape = c.i32()?;
            c.skip(16)?; // unused bytes and MOPP scale
            let size = c.u32()? as usize;
            c.skip(16 + size)?; // offset and acceleration bytecode
            return Ok(Block::Mopp(shape));
        }
        "bhkRigidBody" => {
            let shape = c.i32()?;
            // WorldObjectCInfo, EntityCInfo, RigidBodyCInfo550_660. Only bhkRigidBodyT
            // applies the serialized body transform. This non-T body uses node space.
            c.skip(224)?;
            refs(c)?; // constraints
            c.skip(4)?; // body flags
            return Ok(Block::Body(shape));
        }
        "bhkCollisionObject" => {
            let target = c.i32()?;
            c.skip(2)?;
            return Ok(Block::Collision {
                target,
                body: c.i32()?,
            });
        }
        "BSXFlags" => {
            sized_bytes(c)?;
            c.skip(4)?;
        }
        "NiStringExtraData" | "NiBinaryExtraData" => {
            sized_bytes(c)?;
            sized_bytes(c)?;
        }
        "NiMaterialProperty" => {
            object_net(c)?;
            c.skip(56)?;
        }
        "NiVertexColorProperty" => {
            object_net(c)?;
            c.skip(10)?;
        }
        "NiTexturingProperty" => {
            object_net(c)?;
            c.skip(4)?; // apply mode
            let slots = c.u32()?;
            if !(5..=10).contains(&slots) {
                return Err("unexpected TES4 texture slot count".into());
            }
            for i in 0..slots {
                if texture_slot(c)? && i == 5 {
                    c.skip(24)?;
                } // bump map parameters
            }
            for _ in 0..c.u32()? {
                if texture_slot(c)? {
                    c.skip(4)?;
                } // shader map ID
            }
        }
        "NiSourceTexture" => {
            object_net(c)?;
            c.skip(1)?;
            sized_bytes(c)?; // file path
            c.skip(18)?; // pixel data ref, preferences, static/direct render flags
        }
        _ => return Err(format!("unsupported TES4 NIF block {kind}").into()),
    }
    Ok(Block::Property)
}

fn static_mesh(blocks: &[Block], root: i32) -> Result<(Vec<Triangle>, Vec<Triangle>)> {
    let get = |id: i32| blocks.get(id as usize);
    let Some(Block::Node {
        xf,
        children,
        collision,
    }) = get(root)
    else {
        return Err("expected a NiNode root".into());
    };
    let mut visual = Vec::new();
    for &child in children {
        if child == -1 {
            continue;
        }
        let Some(Block::Geometry { data, xf: local }) = get(child) else {
            return Err("expected static NiTriStrips child".into());
        };
        let Some(Block::Strips(tris)) = get(*data) else {
            return Err("missing visual strips".into());
        };
        let transform = xf.then(local);
        visual.extend(tris.iter().map(|t| t.map(|p| transform.apply(p))));
    }
    let Some(Block::Collision { target, body }) = get(*collision) else {
        return Err("missing root collision".into());
    };
    if *target != root {
        return Err("collision target differs from root".into());
    }
    let Some(Block::Body(mopp)) = get(*body) else {
        return Err("missing static rigid body".into());
    };
    let Some(Block::Mopp(shape)) = get(*mopp) else {
        return Err("missing collision tree".into());
    };
    let Some(Block::Shape { strips, scale }) = get(*shape) else {
        return Err("missing collision strips shape".into());
    };
    let mut faces = Vec::new();
    for &id in strips {
        let Some(Block::Strips(tris)) = get(id) else {
            return Err("missing collision strip data".into());
        };
        faces.extend(
            tris.iter()
                .map(|t| t.map(|p| xf.apply([p[0] * scale[0], p[1] * scale[1], p[2] * scale[2]]))),
        );
    }
    Ok((visual, faces))
}

pub(super) fn decode(bytes: &[u8]) -> Result<(Vec<Triangle>, Vec<Triangle>)> {
    let header = b"Gamebryo File Format, Version 20.0.0.4\n";
    let mut c = Cur::new(bytes.strip_prefix(header).ok_or("expected TES4 NIF 20.0.0.4")?);
    if c.u32()? != 0x1400_0004 || c.u8()? != 1 || c.u32()? != 11 {
        return Err("unsupported TES4 NIF version, endianness or user version".into());
    }
    let count = c.u32()? as usize;
    if c.u32()? != 11 {
        return Err("expected Bethesda stream version 11".into());
    }
    for _ in 0..3 {
        c.export_string()?;
    } // author and export info
    let ntypes = c.u16()?;
    let types = (0..ntypes)
        .map(|_| c.sized_string())
        .collect::<crate::bin::R<Vec<_>>>()?;
    let indices = c.bytes(count * 2)?;
    if c.u32()? != 0 {
        return Err("unsupported TES4 NIF groups".into());
    }
    let mut blocks = Vec::new();
    for (i, index) in indices.chunks_exact(2).enumerate() {
        let index = u16::from_le_bytes(index.try_into().unwrap());
        let kind = types
            .get(index as usize)
            .ok_or("TES4 NIF type index out of bounds")?;
        blocks.push(block(&mut c, kind).map_err(|e| format!("TES4 NIF block {i} ({kind}): {e}"))?);
    }
    let roots = refs(&mut c)?;
    if roots.len() != 1 || c.left() != 0 {
        return Err("unexpected static TES4 NIF footer".into());
    }
    static_mesh(&blocks, roots[0])
}

//! Oblivion Gamebryo meshes have no per-block sizes. Read their declared version's
//! fields (niftools/nifxml), then follow scene and Havok references from the roots.
#[path = "effects.rs"]
mod effects;
#[path = "havok.rs"]
mod havok;

use super::Result;
use crate::bin::Cur;
use crate::exterior::{MeshShape, MeshVertex, Model};
use crate::nif::Xf;

pub(super) const COLLISION_SOURCE: &str = "bhkMoppBvTreeShape / bhkNiTriStripsShape";
type Triangle = [[f32; 3]; 3];

struct Av {
    name: String,
    xf: Xf,
    props: Vec<i32>,
    collision: i32,
    hidden: bool,
}
struct Data {
    vertices: Vec<MeshVertex>,
    uvs: Vec<Vec<[f32; 2]>>,
    indices: Vec<u32>,
}
struct Slot {
    source: i32,
    uv_set: usize,
    transform: Option<UvTransform>,
}

#[derive(Clone, Copy)]
struct UvTransform {
    offset: [f32; 2],
    scale: [f32; 2],
    rotation: f32,
    method: u32,
    center: [f32; 2],
}

impl UvTransform {
    fn apply(self, uv: [f32; 2]) -> [f32; 2] {
        let add = |a: [f32; 2], b: [f32; 2]| [a[0] + b[0], a[1] + b[1]];
        let back = self.center.map(|x| -x);
        let scale = |p: [f32; 2]| [p[0] * self.scale[0], p[1] * self.scale[1]];
        let rotate = |[u, v]: [f32; 2]| {
            let (sin, cos) = self.rotation.sin_cos();
            [u * cos - v * sin, u * sin + v * cos]
        };
        // nif.xml TransformMethod describes the three column-vector products.
        if self.method == 1 {
            add(self.center, scale(rotate(add(self.offset, add(back, uv)))))
        } else {
            let mut p = add(self.offset, scale(uv));
            if self.method == 2 {
                p[1] = 1. - p[1];
            }
            add(self.center, rotate(add(back, p)))
        }
    }
}
enum Block {
    Node(Av, Vec<i32>),
    Geometry(Av, i32),
    Data(Data),
    Particle(Av),
    Flip(Vec<i32>),
    Texture(Option<Slot>),
    Source(String),
    Material([f32; 4]),
    Alpha(Option<f32>),
    Stencil(bool),
    Collision(i32, i32),
    Body(i32, Xf, bool),
    Link(i32, Xf),
    Children(Vec<i32>),
    Strips(Vec<i32>, [f32; 3]),
    Faces(Vec<Triangle>),
    Other,
}

fn refs(c: &mut Cur) -> Result<Vec<i32>> {
    let n = c.u32()? as usize;
    Ok(c.bytes(n * 4)?
        .chunks_exact(4)
        .map(|v| i32::from_le_bytes(v.try_into().unwrap()))
        .collect())
}
fn sized(c: &mut Cur) -> Result<()> {
    let n = c.u32()? as usize;
    Ok(c.skip(n)?)
}
fn object(c: &mut Cur) -> Result<String> {
    let name = c.sized_string()?;
    let n = c.u32()? as usize;
    c.skip(n * 4 + 4)?;
    Ok(name)
}
fn av(c: &mut Cur) -> Result<Av> {
    let name = object(c)?;
    let flags = c.u16()?;
    let xf = Xf {
        t: c.vec3()?,
        m: [c.vec3()?, c.vec3()?, c.vec3()?],
        s: c.f32()?,
    };
    Ok(Av {
        name,
        xf,
        props: refs(c)?,
        collision: c.i32()?,
        hidden: flags & 1 != 0,
    })
}
fn data(c: &mut Cur, version: u32, strip: bool) -> Result<Data> {
    if version >= 0x0a01_0072 {
        c.skip(4)?;
    } // group ID
    let n = c.u16()? as usize;
    c.skip(2)?;
    if c.u8()? == 0 {
        return Err("geometry has no positions".into());
    }
    let mut vertices = Vec::with_capacity(n);
    for _ in 0..n {
        vertices.push(MeshVertex {
            position: c.vec3()?,
            normal: [0.; 3],
            uv: [0.; 2],
            color: [255; 4],
        });
    }
    let flags = c.u16()?;
    if c.u8()? != 0 {
        for v in &mut vertices {
            v.normal = c.vec3()?;
        }
        if flags & 4096 != 0 {
            c.skip(24 * n)?;
        }
    }
    c.skip(16)?; // bounding sphere
    if c.u8()? != 0 {
        for v in &mut vertices {
            for channel in &mut v.color {
                *channel = (c.f32()?.clamp(0., 1.) * 255.).round() as u8;
            }
        }
    }
    let mut uvs = Vec::new();
    for _ in 0..flags & 63 {
        uvs.push(
            (0..n)
                .map(|_| Ok([c.f32()?, c.f32()?]))
                .collect::<Result<Vec<_>>>()?,
        );
    }
    c.skip(2)?; // consistency flags
    if version >= 0x1400_0004 {
        c.skip(4)?;
    } // additional data
    let declared = usize::from(c.u16()?);
    let mut indices = Vec::with_capacity(declared * 3);
    if strip {
        let count = c.u16()?;
        let lengths = (0..count).map(|_| c.u16()).collect::<crate::bin::R<Vec<_>>>()?;
        if c.u8()? != 0 {
            for len in lengths {
                let (mut a, mut b) = (0, 0);
                for i in 0..len {
                    let d = u32::from(c.u16()?);
                    if i >= 2 && a != b && a != d && b != d {
                        indices.extend(if i % 2 == 0 { [a, b, d] } else { [b, a, d] });
                    }
                    (a, b) = (b, d);
                }
            }
        }
    } else {
        let points = c.u32()? as usize;
        if c.u8()? != 0 {
            if points != declared * 3 {
                return Err("inconsistent NiTriShapeData triangle count".into());
            }
            for _ in 0..points {
                indices.push(u32::from(c.u16()?));
            }
        }
        for _ in 0..c.u16()? {
            let k = usize::from(c.u16()?);
            c.skip(k * 2)?;
        }
    }
    if indices.iter().any(|&i| i as usize >= n) {
        return Err("triangle index outside geometry".into());
    }
    Ok(Data {
        vertices,
        uvs,
        indices,
    })
}

fn slot(c: &mut Cur, version: u32) -> Result<Option<Slot>> {
    if c.u8()? == 0 {
        return Ok(None);
    }
    let source = c.i32()?;
    c.skip(8)?;
    let uv_set = c.u32()? as usize;
    if version < 0x1400_0004 {
        c.skip(4)?;
    }
    let transform = if c.u8()? != 0 {
        let t = UvTransform {
            offset: [c.f32()?, c.f32()?],
            scale: [c.f32()?, c.f32()?],
            rotation: c.f32()?,
            method: c.u32()?,
            center: [c.f32()?, c.f32()?],
        };
        if t.method > 2 {
            return Err("unknown NIF texture transform method".into());
        }
        Some(t)
    } else {
        None
    };
    Ok(Some(Slot {
        source,
        uv_set,
        transform,
    }))
}

// Static regional scenery uses the installed bind transform. Consume animation keys so
// siblings after a controller keep their proper block boundaries.
fn keys(c: &mut Cur, value_bytes: usize) -> Result<()> {
    let n = c.u32()? as usize;
    if n != 0 {
        let key = c.u32()?;
        let bytes = match key {
            1 | 5 => 4 + value_bytes,
            2 => 4 + 3 * value_bytes,
            3 => 16 + value_bytes,
            _ => return Err("unknown NIF key interpolation".into()),
        };
        c.skip(n * bytes)?;
    }
    Ok(())
}

fn block(c: &mut Cur, kind: &str, version: u32) -> Result<Block> {
    match kind {
        "NiNode" | "NiBillboardNode" => {
            let av = av(c)?;
            let children = refs(c)?;
            refs(c)?;
            if kind == "NiBillboardNode" {
                c.skip(2)?;
            }
            return Ok(Block::Node(av, children));
        }
        "NiTriShape" | "NiTriStrips" => {
            let av = av(c)?;
            let data = c.i32()?;
            if c.i32()? != -1 {
                return Err("unsupported skinned geometry".into());
            }
            if c.u8()? != 0 {
                sized(c)?;
                c.skip(4)?;
            }
            return Ok(Block::Geometry(av, data));
        }
        "NiTriShapeData" | "NiTriStripsData" => {
            return Ok(Block::Data(data(c, version, kind == "NiTriStripsData")?))
        }
        "NiTransformController" => {
            c.skip(30 + usize::from(version == 0x0a01_006a))?;
        }
        "NiPathInterpolator" => {
            c.skip(24)?;
        }
        "NiTransformInterpolator" => {
            c.skip(36 + 3 * usize::from(version == 0x0a01_006a))?;
        }
        "NiFloatData" => keys(c, 4)?,
        "NiPosData" => keys(c, 12)?,
        "NiTransformData" => {
            let n = c.u32()? as usize;
            if n > 0 {
                match c.u32()? {
                    4 => {
                        for _ in 0..3 {
                            keys(c, 4)?;
                        }
                    }
                    1 | 2 => c.skip(n * 20)?,
                    3 => c.skip(n * 32)?,
                    _ => return Err("unknown NIF quaternion key interpolation".into()),
                }
            }
            keys(c, 12)?;
            keys(c, 4)?;
        }
        "BSXFlags" => {
            sized(c)?;
            c.skip(4)?;
        }
        "BSFurnitureMarker" => {
            sized(c)?;
            let n = c.u32()? as usize;
            c.skip(16 * n)?;
        }
        "NiBinaryExtraData" | "NiStringExtraData" => {
            sized(c)?;
            sized(c)?;
        }
        "NiMaterialProperty" => {
            object(c)?;
            c.skip(12)?;
            let [r, g, b] = c.vec3()?;
            c.skip(28)?; // specular, emissive, glossiness
            let alpha = c.f32()?;
            return Ok(Block::Material([r, g, b, alpha]));
        }
        "NiVertexColorProperty" => {
            object(c)?;
            c.skip(10)?;
        }
        "NiSpecularProperty" => {
            object(c)?;
            c.skip(2)?;
        }
        "NiStencilProperty" => {
            object(c)?;
            c.skip(25)?;
            return Ok(Block::Stencil(c.u32()? == 3));
        }
        "NiAlphaProperty" => {
            object(c)?;
            let flags = c.u16()?;
            let threshold = c.u8()?;
            return Ok(Block::Alpha(
                (flags & 0x201 != 0).then_some(f32::from(threshold) / 255.),
            ));
        }
        "NiTexturingProperty" => {
            object(c)?;
            c.skip(4)?;
            let n = c.u32()?;
            if !(5..=10).contains(&n) {
                return Err("invalid texture slot count".into());
            }
            let mut base = None;
            for i in 0..n {
                let current = slot(c, version)?;
                if i == 0 {
                    base = current;
                } else if i == 5 && current.is_some() {
                    c.skip(24)?;
                }
            }
            for _ in 0..c.u32()? {
                if slot(c, version)?.is_some() {
                    c.skip(4)?;
                }
            }
            return Ok(Block::Texture(base));
        }
        "NiSourceTexture" => {
            object(c)?;
            let external = c.u8()? != 0;
            let path = c.sized_string()?;
            c.skip(18)?;
            if !external {
                return Err("embedded NiSourceTexture".into());
            }
            return Ok(Block::Source(crate::texture_path(&path)));
        }
        _ if version == 0x1400_0004 && !kind.starts_with("bhk") => return effects::block(c, kind),
        _ if kind.starts_with("bhk") => return havok::block(c, kind),
        _ => return Err(format!("unsupported TES4 NIF block {kind}").into()),
    }
    Ok(Block::Other)
}

fn get(blocks: &[Block], id: i32) -> Result<&Block> {
    blocks
        .get(id as usize)
        .ok_or_else(|| format!("NIF reference {id} outside blocks").into())
}

fn visit(
    blocks: &[Block],
    id: i32,
    parent: &Xf,
    props: &[i32],
    hidden: bool,
    model: &mut Model,
    depth: usize,
) -> Result<()> {
    if depth > 96 {
        return Err("cyclic or excessively deep NIF graph".into());
    }
    let b = get(blocks, id)?;
    let av = match b {
        Block::Node(a, _) | Block::Geometry(a, _) | Block::Particle(a) => a,
        _ => return Err("invalid NiAVObject reference".into()),
    };
    let xf = parent.then(&av.xf);
    let props = [props, &av.props].concat();
    // EditorMarker geometry is visible in the Construction Set, including the
    // wire cage around animated butterflies. Runtime geometry can share the same root.
    let hidden = hidden || av.hidden || av.name.to_ascii_lowercase().starts_with("editormarker");
    if av.collision >= 0 {
        let Block::Collision(target, body) = get(blocks, av.collision)? else {
            return Err("invalid collision reference".into());
        };
        if *target != id {
            return Err("collision target differs from owning NiAVObject".into());
        }
        havok::collect(blocks, *body, &xf, &mut model.collision, 0)?;
    }
    match b {
        Block::Node(_, children) => {
            for &child in children {
                if child >= 0 {
                    visit(blocks, child, &xf, &props, hidden, model, depth + 1)?;
                }
            }
        }
        Block::Geometry(_, data) if !hidden => {
            let Block::Data(d) = get(blocks, *data)? else {
                return Err("missing visual geometry".into());
            };
            let (mut texture, mut tc, mut alpha_test, mut two_sided) = (None, 0, None, false);
            let mut material = [1.; 4];
            let mut uv_transform = None;
            for p in props {
                match get(blocks, p)? {
                    Block::Texture(Some(slot)) => {
                        let Block::Source(path) = get(blocks, slot.source)? else {
                            return Err("missing NiSourceTexture".into());
                        };
                        texture = Some(path.clone());
                        tc = slot.uv_set;
                        uv_transform = slot.transform;
                    }
                    Block::Material(color) => material = *color,
                    Block::Alpha(alpha) => alpha_test = *alpha,
                    Block::Stencil(both) => two_sided = *both,
                    _ => {}
                }
            }
            let uv = d.uvs.get(tc);
            if texture.is_some() && uv.is_none() {
                return Err(format!("{} has no UV set {tc}", av.name).into());
            }
            let vertices = d
                .vertices
                .iter()
                .enumerate()
                .map(|(i, v)| MeshVertex {
                    position: xf.apply(v.position),
                    normal: xf.rotate(v.normal),
                    uv: uv.map_or([0.; 2], |u| uv_transform.map_or(u[i], |t| t.apply(u[i]))),
                    color: std::array::from_fn(|j| {
                        (f32::from(v.color[j]) * material[j].clamp(0., 1.)).round() as u8
                    }),
                })
                .collect();
            model.shapes.push(MeshShape {
                name: av.name.clone(),
                vertices,
                indices: d.indices.clone(),
                texture,
                alpha_test,
                two_sided,
            });
        }
        _ => {}
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Effects {
    pub systems: Vec<String>,
    pub textures: std::collections::BTreeSet<String>,
}

pub(super) fn decode(bytes: &[u8]) -> Result<(Model, Effects)> {
    let end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("missing NIF header line")?;
    if !bytes.starts_with(b"Gamebryo File Format, Version ") {
        return Err("not Gamebryo NIF".into());
    }
    let mut c = Cur::new(&bytes[end + 1..]);
    let version = c.u32()?;
    if !matches!(version, 0x1400_0004 | 0x0a02_0000 | 0x0a01_006a) {
        return Err(format!("unsupported NIF version {version:08X}").into());
    }
    if version >= 0x1400_0004 && c.u8()? != 1 {
        return Err("expected little endian NIF".into());
    }
    let user = c.u32()?;
    let count = c.u32()? as usize;
    let stream = c.u32()?;
    if !matches!(user, 10 | 11) || !(5..=11).contains(&stream) {
        return Err(format!("unsupported TES4 NIF user/stream {user}/{stream}").into());
    }
    for _ in 0..3 {
        c.export_string()?;
    }
    let ntypes = c.u16()?;
    let types = (0..ntypes)
        .map(|_| c.sized_string())
        .collect::<crate::bin::R<Vec<_>>>()?;
    let indices = c.bytes(count * 2)?;
    if c.u32()? != 0 {
        return Err("unsupported NIF groups".into());
    }
    let mut blocks = Vec::new();
    for (i, index) in indices.chunks_exact(2).enumerate() {
        let index = u16::from_le_bytes(index.try_into().unwrap());
        let kind = types.get(index as usize).ok_or("invalid NIF block type")?;
        // Gamebryo 10.1 prefixes each ordinary block with a zero link sentinel.
        if version == 0x0a01_006a && !kind.starts_with("bhk") && c.u32()? != 0 {
            return Err("invalid 10.1 block separator".into());
        }
        blocks.push(block(&mut c, kind, version).map_err(|e| format!("block {i} {kind}: {e}"))?);
    }
    let roots = refs(&mut c)?;
    if roots.is_empty() || c.left() != 0 {
        return Err("invalid TES4 NIF footer".into());
    }
    let mut model = Model {
        shapes: Vec::new(),
        collision: Vec::new(),
    };
    for id in roots {
        visit(&blocks, id, &Xf::ID, &[], false, &mut model, 0)?;
    }
    let mut effects = Effects::default();
    for block in &blocks {
        match block {
            Block::Particle(av) => {
                let mut base = None;
                for &prop in &av.props {
                    if let Block::Texture(Some(slot)) = get(&blocks, prop)? {
                        let Block::Source(path) = get(&blocks, slot.source)? else {
                            return Err("invalid particle base texture source".into());
                        };
                        effects.textures.insert(path.clone());
                        base = Some(path.as_str());
                    }
                }
                effects
                    .systems
                    .push(format!("{} -> {}", av.name, base.unwrap_or("untextured")));
            }
            Block::Flip(sources) => {
                for &source in sources {
                    let Block::Source(path) = get(&blocks, source)? else {
                        return Err("invalid texture flip controller source".into());
                    };
                    effects.textures.insert(path.clone());
                }
            }
            _ => {}
        }
    }
    Ok((model, effects))
}

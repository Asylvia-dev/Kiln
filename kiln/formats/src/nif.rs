//! NIF meshes, Skyrim SE flavour (20.2.0.7, BS versions 83 and 100). Reads the node tree and BSTriShape
//! geometry with its diffuse texture and alpha settings. Unknown blocks are skipped by size.

use crate::bin::{half, latin1, Cur, Eof, R};
use std::{collections::HashMap, rc::Rc};

#[derive(Debug, Default, Clone)]
pub struct Shape {
    /// Positions in the mesh's root space (node transforms applied), game units.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[u8; 4]>,
    pub indices: Vec<u32>,
    /// Pivot and orientation for camera-facing effect art, in mesh root space.
    pub billboard: Option<(Xf, u16)>,
    /// An animated effect material can be transparent in its dormant bind pose.
    pub effect_controller: bool,
    /// SSE BSSubIndexTriShape segments, in index offsets. Empty segments keep their slot.
    pub segments: Vec<std::ops::Range<usize>>,
    pub diffuse: Option<String>,
    /// Texture set slot 1: tangent-space normal map (_n), specular mask in alpha. Model-space
    /// (_msn) when the material says so.
    pub normal_map: Option<String>,
    /// Texture set slot 2: glow map, used when the material's glow-map flag is set.
    pub glow: Option<String>,
    /// Per-vertex tangent frame (game space, node transforms applied). Empty if absent.
    /// Tangents follow +U and bitangents +V (see decode_vertices).
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    pub mat: Material,
    /// Alpha-test threshold (0..=255) when the shape cuts out (leaves, grass, fences).
    pub alpha_test: Option<u8>,
    pub alpha_blend: bool,
    /// FaceGen shader slots 3 and 6 (complexion detail and the NPC's baked tint).
    pub face_maps: Option<[String; 2]>,
    pub hair_tint: Option<[f32; 3]>,
    pub two_sided: bool,
    pub name: String,
    /// Present for skinned shapes (characters, armour, swaying trees).
    pub skin: Option<Skin>,
}

/// BSLightingShaderProperty scalars that feed shading.
#[derive(Debug, Clone, Copy)]
pub struct Material {
    pub flags1: u32,
    pub flags2: u32,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub emissive: [f32; 3],
    pub emissive_mult: f32,
    pub alpha: f32,
    /// Blinn-Phong exponent.
    pub glossiness: f32,
    pub specular: [f32; 3],
    pub specular_strength: f32,
    /// Shader type (0 default, 1 env map, 2 glow, 3 parallax, 4 face tint, 6 hair, 11 multilayer, 16 eye...).
    pub shader_type: u32,
}
impl Default for Material {
    fn default() -> Self {
        Material { flags1: 0, flags2: 0, uv_offset: [0.0; 2], uv_scale: [1.0; 2], emissive: [0.0; 3], emissive_mult: 0.0, alpha: 1.0, glossiness: 20.0, specular: [1.0; 3], specular_strength: 0.0, shader_type: 0 }
    }
}
impl Material {
    pub fn specular_on(&self) -> bool { self.flags1 & 1 != 0 }
    pub fn model_space_normals(&self) -> bool { self.flags1 & (1 << 12) != 0 }
    pub fn vertex_colors(&self) -> bool { self.flags2 & (1 << 5) != 0 }
    pub fn glow_map(&self) -> bool { self.flags2 & (1 << 6) != 0 }
    pub fn own_emit(&self) -> bool { self.flags1 & (1 << 22) != 0 }
    pub fn soft_lighting(&self) -> bool { self.flags2 & (1 << 25) != 0 }
    pub fn back_lighting(&self) -> bool { self.flags2 & (1 << 27) != 0 }
    pub fn tree_anim(&self) -> bool { self.flags2 & (1 << 29) != 0 }
}

/// Skinning data of a shape, in the mesh's own (bind) space.
#[derive(Debug, Default, Clone)]
pub struct Skin {
    /// Bone node names, indexed by the per-vertex bone indices.
    pub bones: Vec<String>,
    /// Per bone (NiSkinData): mesh space to that bone's space at bind time.
    pub bone_xf: Vec<Xf>,
    /// NiSkinData's overall skin transform.
    pub skin_xf: Xf,
    /// Raw vertex positions and normals, before any node transform.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Texture +U and +V in the same mesh bind space as the skin normals.
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    pub weights: Vec<[f32; 4]>,
    pub indices: Vec<[u8; 4]>,
}

/// A skeleton bone: its name, parent and local (bind) transform.
#[derive(Debug, Clone)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub local: Xf,
}

#[derive(Debug, Default)]
pub struct Mesh {
    pub shapes: Vec<Shape>,
    /// Block type name -> count, for the probe's histogram.
    pub block_types: HashMap<String, usize>,
    /// Shapes skipped and why.
    pub skipped: HashMap<&'static str, usize>,
    /// Inconsistent sizes, invalid block types and incomplete optional fields.
    pub size_mismatches: Vec<String>,
    /// Largest off-diagonal rotation term of any node or shape: how much the mesh relies on rotated sub-nodes.
    pub max_node_rotation: f32,
}

/// A node transform: p' = m * p * s + t (m row-major, column-vector convention).
#[derive(Clone, Copy, Debug)]
pub struct Xf {
    pub m: [[f32; 3]; 3],
    pub t: [f32; 3],
    pub s: f32,
}
impl Xf {
    pub const ID: Xf = Xf { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3], s: 1.0 };
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        [
            (m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2]) * self.s + self.t[0],
            (m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2]) * self.s + self.t[1],
            (m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2]) * self.s + self.t[2],
        ]
    }
    pub fn rotate(&self, n: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        [m[0][0] * n[0] + m[0][1] * n[1] + m[0][2] * n[2], m[1][0] * n[0] + m[1][1] * n[1] + m[1][2] * n[2], m[2][0] * n[0] + m[2][1] * n[1] + m[2][2] * n[2]]
    }
    /// self ∘ child
    pub fn then(&self, c: &Xf) -> Xf {
        let mut m = [[0.0f32; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = (0..3).map(|k| self.m[i][k] * c.m[k][j]).sum();
            }
        }
        Xf { m, t: self.apply(c.t), s: self.s * c.s }
    }
}

struct Block<'a> {
    kind: Rc<str>,
    data: &'a [u8],
}

// First use of every referenced block or name is covered by its storage in the file.
// Charge repeat visits before copying. A partition or classic data block expands its
// own bounded arrays by a fixed factor; charging its source bytes bounds all copies.
struct Copies {
    seen: Vec<bool>,
    names_start: usize,
    remaining: usize,
    omitted: usize,
}

impl Copies {
    fn new(file_bytes: usize, blocks: usize, names: usize) -> Self {
        Self { seen: vec![false; blocks + names], names_start: blocks, remaining: file_bytes.saturating_mul(8), omitted: 0 }
    }

    fn allow(&mut self, key: usize, bytes: usize) -> bool {
        if !std::mem::replace(&mut self.seen[key], true) { return true; }
        if let Some(left) = self.remaining.checked_sub(bytes.max(1)) {
            self.remaining = left;
            true
        } else {
            self.omitted += 1;
            false
        }
    }

    fn name(&mut self, strings: &[String], index: i32) -> Option<String> {
        let Some(s) = strings.get(index as usize) else { return Some(String::new()) };
        self.allow(self.names_start + index as usize, s.len()).then(|| s.clone())
    }
}

struct Av {
    name: i32,
    flags: u32,
    xf: Xf,
    collision: i32,
}


fn read_av(c: &mut Cur) -> R<Av> {
    let name = c.i32()?;
    let n = c.u32()? as usize;
    c.entries(n, 4)?;
    c.i32()?; // controller
    let flags = c.u32()?;
    let t = c.vec3()?;
    let mut f = [0f32; 9];
    for v in f.iter_mut() {
        *v = c.f32()?;
    }
    let s = c.f32()?;
    let collision = c.i32()?;
    // The nine floats are rows (OpenMW's reading). Verified on Riverwood's mill: reading them as
    // columns scatters its stairs and log pile.
    let m = [[f[0], f[1], f[2]], [f[3], f[4], f[5]], [f[6], f[7], f[8]]];
    Ok(Av { name, flags, xf: Xf { m, t, s }, collision })
}

fn is_node(kind: &str) -> bool {
    matches!(kind, "NiNode" | "BSFadeNode" | "BSLeafAnimNode" | "BSMultiBoundNode" | "BSOrderedNode" | "BSTreeNode" | "BSValueNode" | "NiBillboardNode" | "NiSwitchNode" | "NiLODNode" | "BSBlastNode" | "BSDamageStage" | "BSMasterParticleSystem" | "NiSortAdjustNode")
}

fn sized_string(c: &mut Cur) -> R<String> {
    let len = c.u32_count(1)?;
    Ok(latin1(c.bytes(len)?))
}

enum HeaderError {
    Short(Eof),
    Unsupported(usize, String),
}

impl From<Eof> for HeaderError {
    fn from(e: Eof) -> Self { Self::Short(e) }
}

fn version(c: &mut Cur) -> Result<(usize, u32), HeaderError> {
    const PREFIX: &[u8] = b"Gamebryo File Format";
    if c.bytes(PREFIX.len())? != PREFIX {
        return Err(HeaderError::Unsupported(0, "unsupported NIF file signature".into()));
    }
    let nl = c.b[c.p..].iter().position(|&b| b == b'\n').ok_or(Eof(c.p))?;
    c.skip(nl + 1)?;
    let version = c.u32()?;
    if version != 0x1402_0007 {
        return Err(HeaderError::Unsupported(c.p - 4, format!("unsupported NIF version {version:#010x}")));
    }
    let endian = c.u8()?;
    if endian != 1 {
        return Err(HeaderError::Unsupported(c.p - 1, format!("unsupported NIF endianness {endian}")));
    }
    let user = c.u32()?;
    if user != 12 {
        return Err(HeaderError::Unsupported(c.p - 4, format!("unsupported NIF user version {user}")));
    }
    let blocks = c.u32()? as usize;
    let bs = c.u32()?;
    if !matches!(bs, 83 | 100) {
        return Err(HeaderError::Unsupported(c.p - 4, format!("unsupported NIF BS version {bs}")));
    }
    Ok((blocks, bs))
}

/// Describe a failure from a NIF reader, including unsupported header layouts.
/// The public readers retain their original byte-offset error type.
pub fn explain(bytes: &[u8], error: &Eof) -> String {
    match version(&mut Cur::new(bytes)) {
        Err(HeaderError::Unsupported(_, reason)) => reason,
        _ => error.to_string(),
    }
}

struct Header<'a> {
    blocks: Vec<Block<'a>>,
    strings: Vec<String>,
    bs: u32,
    invalid_types: usize,
}

fn read_header(bytes: &[u8]) -> R<Header<'_>> {
    let mut c = Cur::new(bytes);
    let (num_blocks, bs) = version(&mut c).map_err(|e| match e {
        HeaderError::Short(e) => e,
        HeaderError::Unsupported(at, _) => Eof(at),
    })?;
    c.export_string()?; // author
    c.export_string()?; // process script
    c.export_string()?; // export script
    let ntypes = c.u16()? as usize;
    c.check_count(ntypes, 4)?;
    let mut types = Vec::with_capacity(ntypes);
    for _ in 0..ntypes {
        types.push(Rc::<str>::from(sized_string(&mut c)?));
    }
    let mut indices = Cur::new(c.entries(num_blocks, 2)?);
    let mut sizes = Cur::new(c.entries(num_blocks, 4)?);
    let nstrings = c.u32()? as usize;
    c.u32()?; // max length
    c.check_count(nstrings, 4)?;
    let mut strings = Vec::with_capacity(nstrings);
    for _ in 0..nstrings {
        strings.push(sized_string(&mut c)?);
    }
    let ngroups = c.u32()? as usize;
    c.entries(ngroups, 4)?;
    let mut blocks = Vec::with_capacity(num_blocks);
    let invalid_kind = Rc::<str>::from("<invalid block type index>");
    let mut invalid_types = 0;
    for _ in 0..num_blocks {
        let index = (indices.u16()? & 0x7fff) as usize;
        // Preserve block numbers and advance by the declared size even for an unknown type.
        let kind = types.get(index).unwrap_or_else(|| {
            invalid_types += 1;
            &invalid_kind
        }).clone();
        blocks.push(Block { kind, data: c.entries(sizes.u32()? as usize, 1)? });
    }
    Ok(Header { blocks, strings, bs, invalid_types })
}

/// An SSE BSFurnitureMarkerNode slot, in model coordinates (niftools/nifxml FurniturePosition).
pub struct FurnitureSlot {
    pub offset: [f32; 3],
    pub heading: f32,
    pub animation: u16,
    pub entries: u16,
}

pub fn furniture_slots(bytes: &[u8]) -> Result<Vec<FurnitureSlot>, Eof> {
    let Header { blocks, .. } = read_header(bytes)?;
    let mut slots = Vec::new();
    for block in blocks.iter().filter(|b| b.kind.as_ref() == "BSFurnitureMarkerNode") {
        let mut c = Cur::new(block.data);
        c.i32()?; // extra data name
        let count = c.u32()? as usize;
        if count != c.left() / 20 || c.left() % 20 != 0 { return Err(Eof(c.p)); }
        for _ in 0..count {
            slots.push(FurnitureSlot { offset: c.vec3()?, heading: c.f32()?, animation: c.u16()?, entries: c.u16()? });
        }
    }
    Ok(slots)
}

/// A rigid animation object replaces its exported root placement with this parent
/// bone on the actor. Child shapes retain their transforms relative to the root.
pub fn attachment(bytes: &[u8]) -> Result<Option<(String, Xf)>, Eof> {
    let Header { blocks, strings, .. } = read_header(bytes)?;
    let root = blocks.first().ok_or(Eof(0))?;
    let mut c = Cur::new(root.data);
    let xf = read_av(&mut c)?.xf;
    let mut extra = Cur::new(root.data);
    extra.i32()?; // root name
    let count = extra.u32()?;
    for _ in 0..count {
        let index = extra.i32()?;
        let Some(block) = blocks.get(index as usize).filter(|b| b.kind.as_ref() == "NiStringExtraData") else { continue };
        let mut data = Cur::new(block.data);
        let name = data.i32()? as usize;
        if strings.get(name).is_some_and(|s| s == "Prn") {
            let bone = strings.get(data.i32()? as usize).ok_or(Eof(data.p))?;
            return Ok(Some((bone.clone(), xf)));
        }
    }
    Ok(None)
}

/// The node tree of a skeleton file: every node with its parent and bind transform.
pub fn skeleton(bytes: &[u8]) -> Result<Vec<Bone>, Eof> {
    let Header { blocks, strings, .. } = read_header(bytes)?;
    let mut copies = Copies::new(bytes.len(), blocks.len(), strings.len());
    let mut bones: Vec<Bone> = Vec::new();
    let mut stack: Vec<(usize, Option<usize>)> = vec![(0, None)];
    let mut seen = vec![false; blocks.len()];
    while let Some((bi, parent)) = stack.pop() {
        if bi >= blocks.len() || seen[bi] || !is_node(&blocks[bi].kind) {
            continue;
        }
        seen[bi] = true;
        let mut c = Cur::new(blocks[bi].data);
        let av = read_av(&mut c)?;
        let name = copies.name(&strings, av.name).ok_or(Eof(c.p))?;
        bones.push(Bone { name, parent, local: av.xf });
        let me = bones.len() - 1;
        let n = c.u32()? as usize;
        for _ in 0..n {
            let ch = c.i32()?;
            if ch >= 0 {
                stack.push((ch as usize, Some(me)));
            }
        }
    }
    Ok(bones)
}

pub fn parse(bytes: &[u8]) -> Result<Mesh, Eof> {
    parse_shapes(bytes, false)
}

/// Include translucent effect-shader triangles for the world-space spell pass.
/// Opaque world loading continues to skip them.
pub fn parse_effect(bytes: &[u8]) -> Result<Mesh, Eof> {
    parse_shapes(bytes, true)
}

fn parse_shapes(bytes: &[u8], effect_art: bool) -> Result<Mesh, Eof> {
    let Header { blocks, strings, bs, invalid_types } = read_header(bytes)?;
    let mut mesh = Mesh::default();
    if invalid_types != 0 {
        mesh.size_mismatches.push(format!("{invalid_types} blocks with an out-of-range type index"));
    }
    for b in &blocks {
        if let Some(count) = mesh.block_types.get_mut(b.kind.as_ref()) {
            *count += 1;
        } else {
            mesh.block_types.insert(b.kind.to_string(), 1);
        }
    }
    let mut copies = Copies::new(bytes.len(), blocks.len(), strings.len());

    // Walk from block 0 (the root node).
    let mut stack = vec![(0, Xf::ID, None)];
    let mut seen = vec![false; blocks.len()];
    while let Some((bi, parent, billboard)) = stack.pop() {
        if bi >= blocks.len() || seen[bi] {
            continue;
        }
        seen[bi] = true;
        let b = &blocks[bi];
        let mut c = Cur::new(b.data);
        if is_node(&b.kind) {
            let av = read_av(&mut c)?;
            let m = av.xf.m;
            mesh.max_node_rotation = mesh.max_node_rotation.max(m[0][1].abs().max(m[0][2].abs()).max(m[1][2].abs()));
            if av.flags & 1 != 0 {
                continue; // hidden
            }
            let xf = parent.then(&av.xf);
            let n = c.u32_count(4)?;
            let mut children = Vec::with_capacity(n);
            for _ in 0..n {
                children.push(c.i32()?);
            }
            // Switch nodes hold alternatives (states, LODs): draw only the active one.
            if b.kind.as_ref() == "NiSwitchNode" || b.kind.as_ref() == "NiLODNode" {
                let ne = c.u32()? as usize;
                c.entries(ne, 4)?;
                c.u16()?; // switch flags
                let active = if b.kind.as_ref() == "NiLODNode" { 0 } else { c.u32()? as usize };
                children = children.get(active).copied().into_iter().collect();
            }
            let facing = if effect_art && b.kind.as_ref() == "NiBillboardNode" {
                let effects = c.u32()? as usize;
                c.entries(effects, 4)?;
                Some((xf, c.u16()?)) // BillboardMode follows NiNode children and effects.
            } else { billboard };
            if matches!(b.kind.as_ref(), "NiNode" | "BSFadeNode") {
                if c.u32().and_then(|n| c.entries(n as usize, 4)).is_err() {
                    mesh.size_mismatches.push(format!("short effects list in block {bi}"));
                }
            }
            // Derived nodes can have additional fields after the NiNode prefix.
            if matches!(b.kind.as_ref(), "NiNode" | "BSFadeNode" | "NiSwitchNode") ||
                (effect_art && b.kind.as_ref() == "NiBillboardNode") {
                check_block_end(&mut mesh, b, &c);
            }
            for ch in children {
                if ch >= 0 {
                    stack.push((ch as usize, xf, facing));
                }
            }
        } else if matches!(b.kind.as_ref(), "BSTriShape" | "BSSubIndexTriShape" | "BSMeshLODTriShape" | "BSDynamicTriShape") {
            let av = read_av(&mut c)?;
            if av.flags & 1 != 0 {
                bump(&mut mesh.skipped, "hidden");
                continue;
            }
            let xf = parent.then(&av.xf);
            c.skip(16)?; // bounding sphere
            let skin = c.i32()?;
            let shader = c.i32()?;
            let alpha = c.i32()?;
            let desc = c.u64()?;
            let ntri = c.u16()? as usize;
            let nvert = c.u16()? as usize;
            let data_size = c.u32()? as usize;
            let name = copies.name(&strings, av.name).unwrap_or_default();
            let mut shape = Shape { name, billboard, ..Default::default() };
            if data_size > 0 {
                let stride = ((desc & 0xf) * 4) as usize;
                let geometry_bytes = nvert * stride + ntri * 6;
                if data_size != geometry_bytes {
                    mesh.size_mismatches.push(format!("{} geometry size {data_size} differs from vertex and triangle sizes", b.kind));
                    if geometry_bytes > c.left() { continue; }
                }
                let vdata = c.entries(nvert, stride)?;
                if !decode_vertices(vdata, nvert, desc, &xf, &mut shape)? {
                    mesh.size_mismatches.push(format!("invalid vertex layout: stride {stride}, descriptor {desc:#x}"));
                    continue;
                }
                for _ in 0..ntri {
                    shape.indices.extend_from_slice(&[c.u16()? as u32, c.u16()? as u32, c.u16()? as u32]);
                }
            } else if skin >= 0 && bs == 100 {
                // Skyrim SE keeps a skinned shape's geometry in its NiSkinPartition. Drawn in its
                // bind pose for now: fine for trees swaying on wind bones, not for characters.
                if !skinned_geometry(&blocks, &strings, skin as usize, &xf, &mut shape, &mut copies)? {
                    bump(&mut mesh.skipped, "skin without readable geometry");
                    continue;
                }
            } else {
                bump(&mut mesh.skipped, "no geometry");
                continue;
            }
            // niftools/nifxml BSTriShape: nonzero enables two HalfVector3s per vertex
            // and three ushort indices per triangle. Those counts locate the next field.
            let particle_end = if bs == 100 {
                c.u32().and_then(|stored| {
                    if stored == 0 { return Ok(()); }
                    let words = nvert * 6 + ntri * 3;
                    if stored as usize != words {
                        mesh.size_mismatches.push(format!("particle size {stored} differs from {words} words in block {bi}"));
                    }
                    c.entries(words, 2).map(|_| ())
                })
            } else { Ok(()) };
            if particle_end.is_err() {
                mesh.size_mismatches.push(format!("unreadable particle data in block {bi}"));
                // A dynamic shape needs its trailing positions; other shapes already have geometry.
                if b.kind.as_ref() == "BSDynamicTriShape" { continue; }
            } else if b.kind.as_ref() == "BSSubIndexTriShape" {
                // Object LOD keeps a segment slot per source cell, omitting trailing empty slots.
                match subindex_segments(&mut c, shape.indices.len()) {
                    Ok(segments) => shape.segments = segments,
                    Err(_) => mesh.size_mismatches.push(format!("short segment list in block {bi}")),
                }
            } else if b.kind.as_ref() == "BSMeshLODTriShape" {
                if c.skip(3 * 4).is_err() {
                    mesh.size_mismatches.push(format!("short LOD triangle counts in block {bi}"));
                }
            } else if b.kind.as_ref() == "BSDynamicTriShape" {
                // Positions live in a trailing array of Vector4s (heads, so faces can morph).
                let dsize = c.u32()? as usize;
                if dsize % 16 != 0 {
                    mesh.size_mismatches.push(format!("dynamic position size {dsize} is not a multiple of 16"));
                    continue;
                }
                let dynamic: Vec<_> = c.entries(dsize, 1)?.chunks_exact(16)
                    .map(|v| Cur::new(v).vec3()).collect::<R<_>>()?;
                if dynamic.len() == shape.positions.len() {
                    shape.positions = dynamic.iter().map(|&p| xf.apply(p)).collect();
                    if let Some(sk) = shape.skin.as_mut() {
                        sk.positions = dynamic;
                    }
                } else {
                    bump(&mut mesh.skipped, "dynamic positions don't match vertex count");
                    continue;
                }
            }
            check_block_end(&mut mesh, b, &c);
            if !material(&blocks, shader, alpha, &mut shape, &mut mesh, effect_art, &mut copies)? {
                continue;
            }
            finish(&mut shape);
            mesh.shapes.push(shape);
        } else if b.kind.as_ref() == "NiTriShape" {
            let av = read_av(&mut c)?;
            if av.flags & 1 != 0 {
                bump(&mut mesh.skipped, "hidden");
                continue;
            }
            let xf = parent.then(&av.xf);
            let data = c.i32()?;
            let _skin = c.i32()?;
            let nmat = c.u32()? as usize;
            c.entries(nmat, 8)?;
            c.i32()?; // active material
            c.u8()?; // material needs update
            let shader = c.i32()?;
            let alpha = c.i32()?;
            let name = copies.name(&strings, av.name).unwrap_or_default();
            let mut shape = Shape { name, billboard, ..Default::default() };
            if !tri_shape_data(&blocks, data, &xf, &mut shape, &mut copies)? {
                bump(&mut mesh.skipped, "NiTriShape without data");
                continue;
            }
            check_block_end(&mut mesh, b, &c);
            if !material(&blocks, shader, alpha, &mut shape, &mut mesh, effect_art, &mut copies)? {
                continue;
            }
            finish(&mut shape);
            mesh.shapes.push(shape);
        } else if b.kind.as_ref() == "NiTriStrips" {
            bump(&mut mesh.skipped, "NiTriStrips (not read yet)");
        }
    }
    if copies.omitted != 0 {
        mesh.size_mismatches.push(format!("{} shared references exceeded the copy budget", copies.omitted));
    }
    Ok(mesh)
}

fn check_block_end(mesh: &mut Mesh, block: &Block, c: &Cur) {
    if c.left() != 0 {
        mesh.size_mismatches.push(format!("{} consumed {} of {} bytes", block.kind, c.p, block.data.len()));
    }
}

fn expected_stride(a: u32) -> usize {
    let mut s = 0;
    if a & 0x1 != 0 {
        s += 16; // position + bitangent X (or unused W)
    }
    if a & 0x2 != 0 {
        s += 4;
    }
    if a & 0x8 != 0 {
        s += 4;
    }
    if a & 0x18 == 0x18 {
        s += 4;
    }
    if a & 0x20 != 0 {
        s += 4;
    }
    if a & 0x40 != 0 {
        s += 12;
    }
    if a & 0x100 != 0 {
        s += 4;
    }
    s
}

fn bump(m: &mut HashMap<&'static str, usize>, k: &'static str) {
    *m.entry(k).or_default() += 1;
}

fn subindex_segments(c: &mut Cur<'_>, indices: usize) -> R<Vec<std::ops::Range<usize>>> {
    let n = c.u32()? as usize;
    let mut records = Cur::new(c.entries(n, 9)?);
    let mut segments = Vec::with_capacity(n);
    let mut next = 0;
    for _ in 0..n {
        records.u8()?;
        let first = records.u32()? as usize;
        let triangles = records.u32()? as usize;
        // An unusable segment map still leaves the underlying shape drawable.
        if triangles != 0 && (first != next || triangles > (indices - next) / 3) {
            return Ok(Vec::new());
        }
        let count = triangles * 3;
        segments.push(next..next + count);
        next += count;
    }
    if next != indices { segments.clear(); }
    Ok(segments)
}

fn finish(shape: &mut Shape) {
    let n = shape.positions.len();
    if shape.normals.len() != n {
        shape.normals = vec![[0.0, 0.0, 1.0]; n];
    }
    if shape.uvs.len() != n {
        shape.uvs = vec![[0.0, 0.0]; n];
    }
    if !shape.colors.is_empty() && shape.colors.len() != n {
        shape.colors.clear();
    }
    if shape.tangents.len() != n || shape.bitangents.len() != n {
        shape.tangents.clear();
        shape.bitangents.clear();
    }
    let before = shape.indices.len();
    shape.indices.retain(|&i| (i as usize) < n);
    if shape.indices.len() != before { shape.segments.clear(); }
    shape.indices.truncate(shape.indices.len() / 3 * 3);
}

/// SSE packed vertices. Returns false when the descriptor's stride doesn't match its attributes.
fn decode_vertices(vdata: &[u8], nvert: usize, desc: u64, xf: &Xf, shape: &mut Shape) -> R<bool> {
    let stride = ((desc & 0xf) * 4) as usize;
    let attrs = (desc >> 44) as u32;
    if (stride == 0 && nvert != 0) || (expected_stride(attrs) != stride && expected_stride(attrs | 1) - 16 != stride)
        || nvert.checked_mul(stride).is_none_or(|n| n > vdata.len()) {
        return Ok(false);
    }
    let uv_off = (((desc >> 8) & 0xf) * 4) as usize;
    let n_off = (((desc >> 16) & 0xf) * 4) as usize;
    let t_off = (((desc >> 20) & 0xf) * 4) as usize;
    let col_off = (((desc >> 24) & 0xf) * 4) as usize;
    let skin_off = (((desc >> 28) & 0xf) * 4) as usize;
    for (flag, offset, width) in [
        (1, 0, 16), (2, uv_off, 4), (8, n_off, 4), (16, t_off, 4),
        (32, col_off, 4), (64, skin_off, 12),
    ] {
        if attrs & flag != 0 && offset + width > stride { return Ok(false); }
    }
    if attrs & 0x40 != 0 {
        shape.skin.get_or_insert_with(Skin::default);
    }
    for v in 0..nvert {
        let vb = &vdata[v * stride..(v + 1) * stride];
        // Dynamic shapes may leave positions out of the packed vertex; they come later.
        let p = if attrs & 1 != 0 { Cur::new(vb).vec3()? } else { [0.0; 3] };
        shape.positions.push(xf.apply(p));
        if attrs & 0x2 != 0 {
            let mut uc = Cur::at(vb, uv_off);
            shape.uvs.push([half(uc.u16()?), half(uc.u16()?)]);
        }
        if attrs & 0x8 != 0 {
            let nb = &vb[n_off..n_off + 4];
            let b = |x: u8| x as f32 / 127.5 - 1.0;
            let n = [b(nb[0]), b(nb[1]), b(nb[2])];
            shape.normals.push(xf.rotate(n));
            // BSVertexDataSSE: "bitangent" X/Y/Z ride in the position W, normal W and tangent W.
            // nif.xml's "tangent" bytes follow +V and its "bitangent" follows +U (checked against
            // UV gradients by the probe), so they're stored swapped here: tangents = +U.
            if attrs & 0x10 != 0 && attrs & 1 != 0 {
                let tb = &vb[t_off..t_off + 4];
                let bx = Cur::at(vb, 12).f32()?;
                shape.tangents.push(xf.rotate([bx, b(nb[3]), b(tb[3])]));
                shape.bitangents.push(xf.rotate([b(tb[0]), b(tb[1]), b(tb[2])]));
            }
        }
        if attrs & 0x20 != 0 {
            let cb = &vb[col_off..col_off + 4];
            shape.colors.push([cb[0], cb[1], cb[2], cb[3]]);
        }
        if attrs & 0x40 != 0 {
            let mut sc = Cur::at(vb, skin_off);
            let w = [half(sc.u16()?), half(sc.u16()?), half(sc.u16()?), half(sc.u16()?)];
            let i = [sc.u8()?, sc.u8()?, sc.u8()?, sc.u8()?];
            if let Some(sk) = shape.skin.as_mut() {
                sk.weights.push(w);
                sk.indices.push(i);
            }
        }
    }
    Ok(true)
}

fn read_transform(c: &mut Cur) -> R<Xf> {
    let mut f = [0f32; 9];
    for v in f.iter_mut() {
        *v = c.f32()?;
    }
    let t = c.vec3()?;
    let s = c.f32()?;
    Ok(Xf { m: [[f[0], f[1], f[2]], [f[3], f[4], f[5]], [f[6], f[7], f[8]]], t, s })
}

fn skinned_geometry(blocks: &[Block], strings: &[String], skin: usize, xf: &Xf, shape: &mut Shape, copies: &mut Copies) -> R<bool> {
    // BSDismemberSkinInstance is NiSkinInstance plus body-part data at the end.
    let Some(si) = blocks.get(skin).filter(|b| b.kind.as_ref() == "NiSkinInstance" || b.kind.as_ref() == "BSDismemberSkinInstance") else { return Ok(false) };
    if !copies.allow(skin, si.data.len()) { return Ok(false); }
    let mut c = Cur::new(si.data);
    let data = c.i32()?;
    let part = c.i32()?;
    c.i32()?; // skeleton root
    let nb = c.u32_count(4)?;
    let mut bones = Vec::with_capacity(nb);
    for _ in 0..nb {
        let r = c.i32()?;
        let name = blocks.get(r as usize).and_then(|b| Cur::new(b.data).i32().ok()).unwrap_or(-1);
        let Some(name) = copies.name(strings, name) else { return Ok(false) };
        bones.push(name);
    }
    let mut skin_data = Skin { bones, skin_xf: Xf::ID, ..Default::default() };
    if let Some(db) = usize::try_from(data).ok().and_then(|i| blocks.get(i)).filter(|b| b.kind.as_ref() == "NiSkinData") {
        if !copies.allow(data as usize, db.data.len()) { return Ok(false); }
        let mut d = Cur::new(db.data);
        skin_data.skin_xf = read_transform(&mut d)?;
        let n = d.u32()? as usize;
        let has_weights = d.u8()? != 0;
        for _ in 0..n {
            skin_data.bone_xf.push(read_transform(&mut d)?);
            d.skip(16)?; // bounding sphere
            let nv = d.u16()? as usize;
            if has_weights {
                d.skip(nv * 6)?;
            }
        }
    }
    let Some(pb) = usize::try_from(part).ok().and_then(|i| blocks.get(i)).filter(|b| b.kind.as_ref() == "NiSkinPartition") else { return Ok(false) };
    if !copies.allow(part as usize, pb.data.len()) { return Ok(false); }
    let mut c = Cur::new(pb.data);
    let np = c.u32()? as usize;
    let dsize = c.u32()? as usize;
    let vsize = c.u32()? as usize;
    let desc = c.u64()?;
    if dsize == 0 || vsize == 0 || dsize % vsize != 0 || vsize != (desc as usize & 15) * 4 {
        return Ok(false);
    }
    let nglob = dsize / vsize;
    let vdata = c.entries(dsize, 1)?;
    if !decode_vertices(vdata, nglob, desc, xf, shape)? {
        return Ok(false);
    }
    // The same vertices untransformed, with their bone weights, for skinning.
    let mut raw = Shape::default();
    decode_vertices(vdata, nglob, desc, &Xf::ID, &mut raw)?;
    skin_data.positions = raw.positions;
    skin_data.normals = raw.normals;
    skin_data.tangents = raw.tangents;
    skin_data.bitangents = raw.bitangents;
    if let Some(s) = raw.skin {
        skin_data.weights = s.weights;
        skin_data.indices = s.indices;
    }
    for _ in 0..np {
        let nv = c.u16()? as usize;
        let ntri = c.u16()? as usize;
        let nb = c.u16()? as usize;
        let ns = c.u16()? as usize;
        let wpv = c.u16()? as usize;
        c.entries(nb, 2)?; // shared SSE vertex-buffer bone indices are already global
        let mut vmap = Vec::new();
        if c.u8()? != 0 {
            for _ in 0..nv {
                vmap.push(c.u16()? as u32);
            }
        }
        if c.u8()? != 0 {
            c.entries(nv, wpv * 4)?;
        }
        let mut strip_total = 0usize;
        for _ in 0..ns {
            strip_total += c.u16()? as usize;
        }
        let mut local = Vec::new();
        if c.u8()? != 0 {
            if ns != 0 {
                c.entries(strip_total, 2)?;
            } else {
                for _ in 0..ntri * 3 {
                    local.push(c.u16()? as u32);
                }
            }
        }
        if c.u8()? != 0 {
            c.entries(nv, wpv)?;
        }
        c.u8()?; // LOD level
        c.u8()?; // global VB
        c.u64()?; // vertex desc
        c.check_count(ntri, 6)?;
        let mut copy = Vec::with_capacity(ntri * 3);
        for _ in 0..ntri * 3 {
            copy.push(c.u16()? as u32);
        }
        let mapped: Option<Vec<u32>> = if !local.is_empty() && !vmap.is_empty() { local.iter().map(|&i| vmap.get(i as usize).copied()).collect() } else { None };
        let ok = |v: &[u32]| !v.is_empty() && v.iter().all(|&i| (i as usize) < nglob);
        // SSE's "triangles copy" indexes the shared vertex buffer directly and is the one to trust:
        // on the first-person arm meshes the partition triangles mapped through the vertex map join
        // the wrong vertices (edges five times too long), while on the third-person meshes every
        // reading agrees.
        if ok(&copy) {
            shape.indices.extend(copy);
        } else if let Some(m) = mapped.filter(|m| ok(m)) {
            shape.indices.extend(m);
        } else if ok(&local) {
            shape.indices.extend(local);
        }
    }
    if skin_data.weights.len() == skin_data.positions.len() && !skin_data.bones.is_empty() {
        shape.skin = Some(skin_data);
    }
    Ok(!shape.indices.is_empty())
}

fn tri_shape_data(blocks: &[Block], data: i32, xf: &Xf, shape: &mut Shape, copies: &mut Copies) -> R<bool> {
    let Some(db) = usize::try_from(data).ok().and_then(|i| blocks.get(i)).filter(|b| b.kind.as_ref() == "NiTriShapeData") else { return Ok(false) };
    if !copies.allow(data as usize, db.data.len()) { return Ok(false); }
    let mut c = Cur::new(db.data);
    c.i32()?; // group id
    let nv = c.u16()? as usize;
    c.u8()?; // keep flags
    c.u8()?; // compress flags
    if c.u8()? != 0 {
        for _ in 0..nv {
            let p = c.vec3()?;
            shape.positions.push(xf.apply(p));
        }
    }
    let bs_flags = c.u16()?;
    c.u32()?; // material CRC
    if c.u8()? != 0 {
        for _ in 0..nv {
            let n = c.vec3()?;
            shape.normals.push(xf.rotate(n));
        }
        if bs_flags & 0x1000 != 0 {
            // NiTriShapeData's arrays are named the other way round too: "bitangents" follow +U.
            c.check_count(nv, 24)?;
            let mut a = Vec::with_capacity(nv);
            for _ in 0..nv {
                a.push(xf.rotate(c.vec3()?));
            }
            for _ in 0..nv {
                shape.tangents.push(xf.rotate(c.vec3()?));
            }
            shape.bitangents = a;
        }
    }
    c.skip(16)?; // bounding sphere
    if c.u8()? != 0 {
        for _ in 0..nv {
            let col = [c.f32()?, c.f32()?, c.f32()?, c.f32()?];
            shape.colors.push(col.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
        }
    }
    if bs_flags & 1 != 0 {
        for _ in 0..nv {
            shape.uvs.push([c.f32()?, c.f32()?]);
        }
    }
    c.u16()?; // consistency
    c.i32()?; // additional data
    let ntri = c.u16()? as usize;
    c.u32()?; // triangle points
    if c.u8()? != 0 {
        for _ in 0..ntri * 3 {
            shape.indices.push(c.u16()? as u32);
        }
    }
    Ok(!shape.positions.is_empty() && !shape.indices.is_empty())
}

fn texture_set(blocks: &[Block], index: i32, mesh: &mut Mesh, copies: &mut Copies) -> Vec<String> {
    let Some(b) = blocks.get(index as usize).filter(|b| b.kind.as_ref() == "BSShaderTextureSet") else { return Vec::new() };
    if !copies.allow(index as usize, b.data.len()) {
        mesh.size_mismatches.push(format!("copy budget omitted texture set in block {index}"));
        return Vec::new();
    }
    let mut c = Cur::new(b.data);
    let count = c.u32();
    let n = count.as_ref().copied().unwrap_or(0) as usize;
    let max_slots = c.left() / 4;
    // Each slot has its own bounded length. Only the first seven affect the material.
    let slots: Vec<_> = (0..n.min(7)).map_while(|_| sized_string(&mut c).ok()).collect();
    if count.is_err() || n > max_slots || slots.len() < n.min(7) {
        mesh.size_mismatches.push(format!("short texture set in block {index}: read {} used slots", slots.len()));
    }
    slots
}

/// Reads the shader (diffuse texture, two-sidedness) and alpha settings. False = don't draw this shape.
fn material(blocks: &[Block], shader: i32, alpha: i32, shape: &mut Shape, mesh: &mut Mesh, effect_art: bool, copies: &mut Copies) -> R<bool> {
    match usize::try_from(shader).ok().and_then(|i| blocks.get(i)) {
        Some(sb) if sb.kind.as_ref() == "BSLightingShaderProperty" => {
            let mut sc = Cur::new(sb.data);
            let shader_type = sc.u32()?;
            sc.i32()?; // name
            let n = sc.u32()? as usize;
            sc.entries(n, 4)?;
            sc.i32()?; // controller
            let f1 = sc.u32()?;
            let f2 = sc.u32()?;
            let uv_offset = [sc.f32()?, sc.f32()?];
            let uv_scale = [sc.f32()?, sc.f32()?];
            let ts = sc.i32()?;
            let slots = texture_set(blocks, ts, mesh, copies);
            let slot = |i: usize| slots.get(i).filter(|s| !s.is_empty()).cloned();
            shape.diffuse = slot(0);
            shape.normal_map = slot(1);
            shape.glow = slot(2);
            if shader_type == 4 {
                shape.face_maps = slot(3).zip(slot(6)).map(|(detail, tint)| [detail, tint]);
            }
            shape.two_sided = f2 & 0x10 != 0;
            // nif.xml, BS version 100: emissive colour and multiple, clamp mode, alpha, refraction,
            // glossiness, specular colour and strength, then two lighting-effect floats.
            let emissive = sc.vec3()?;
            let emissive_mult = sc.f32()?;
            sc.u32()?; // texture clamp mode
            let alpha = sc.f32()?;
            sc.f32()?; // refraction strength
            let glossiness = sc.f32()?;
            let specular = sc.vec3()?;
            let specular_strength = sc.f32()?;
            if shader_type == 6 {
                sc.skip(8)?; // lighting-effect scalars precede the hair tint RGB
                shape.hair_tint = Some(sc.vec3()?);
            }
            shape.mat = Material { flags1: f1, flags2: f2, uv_offset, uv_scale, emissive, emissive_mult, alpha, glossiness, specular, specular_strength, shader_type };
        }
        Some(sb) if sb.kind.as_ref() == "BSEffectShaderProperty" => {
            if !effect_art {
                bump(&mut mesh.skipped, "effect shader");
                return Ok(false);
            }
            // nif.xml BSEffectShaderProperty, SSE. Animated controllers are separate blocks.
            let mut sc = Cur::new(sb.data);
            sc.i32()?; // name
            let extra = sc.u32()? as usize;
            sc.entries(extra, 4)?;
            shape.effect_controller = sc.i32()? >= 0;
            shape.mat.flags1 = sc.u32()?;
            shape.mat.flags2 = sc.u32()?;
            shape.mat.uv_offset = [sc.f32()?, sc.f32()?];
            shape.mat.uv_scale = [sc.f32()?, sc.f32()?];
            let len = sc.u32_count(1)?;
            let bytes = sc.bytes(len)?;
            if copies.allow(shader as usize, len) {
                let source = latin1(bytes);
                shape.diffuse = (!source.is_empty()).then_some(source);
            } else {
                mesh.size_mismatches.push(format!("copy budget omitted effect source in block {shader}"));
            }
            sc.skip(4 + 16)?; // clamp, lighting influence, angle and opacity falloff
            shape.mat.emissive = sc.vec3()?;
            shape.mat.alpha = sc.f32()?;
            shape.mat.emissive_mult = sc.f32()?;
            shape.two_sided = true;
        }
        _ => {
            bump(&mut mesh.skipped, "no lighting shader");
            return Ok(false);
        }
    }
    if let Some(ab) = usize::try_from(alpha).ok().and_then(|i| blocks.get(i)).filter(|b| b.kind.as_ref() == "NiAlphaProperty") {
        let mut ac = Cur::new(ab.data);
        ac.i32()?;
        let n = ac.u32()? as usize;
        ac.entries(n, 4)?;
        ac.i32()?;
        let flags = ac.u16()?;
        let thr = ac.u8()?;
        if flags & 0x200 != 0 {
            shape.alpha_test = Some(thr);
        }
        shape.alpha_blend = flags & 1 != 0 && flags & 0x200 == 0;
    }
    Ok(true)
}

impl Default for Xf {
    fn default() -> Self {
        Xf::ID
    }
}

/// One rigid body of a skeleton's ragdoll, in Havok units (1 unit = 1 m in Skyrim).
#[derive(Debug, Clone)]
pub struct RagBody {
    /// Index into `skeleton()`'s bone list.
    pub bone: usize,
    pub mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Capsule end points and radius, in the body's frame (Havok units).
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub radius: f32,
    /// Body frame relative to the bone (bhkRigidBodyT); identity for bhkRigidBody.
    pub translation: [f32; 3],
    pub rotation: [f32; 4], // x, y, z, w
    pub constraints: Vec<usize>,
}

#[derive(Debug, Clone)]
pub enum RagJoint {
    /// Cone + plane + twist limits. Vectors in each body's own frame.
    Ragdoll { twist_a: [f32; 3], plane_a: [f32; 3], pivot_a: [f32; 3], twist_b: [f32; 3], plane_b: [f32; 3], pivot_b: [f32; 3], cone_max: f32, plane_min: f32, plane_max: f32, twist_min: f32, twist_max: f32 },
    /// A hinge with angle limits.
    Hinge { axis_a: [f32; 3], perp_a: [f32; 3], pivot_a: [f32; 3], axis_b: [f32; 3], perp_b: [f32; 3], pivot_b: [f32; 3], min: f32, max: f32 },
}

#[derive(Debug, Clone)]
pub struct RagConstraint {
    /// Indices into `Ragdoll::bodies`.
    pub a: usize,
    pub b: usize,
    pub joint: RagJoint,
}

#[derive(Debug, Default, Clone)]
pub struct Ragdoll {
    pub bodies: Vec<RagBody>,
    pub constraints: Vec<RagConstraint>,
}

fn v4(c: &mut Cur) -> R<[f32; 3]> {
    let v = c.vec3()?;
    c.f32()?;
    Ok(v)
}

/// The ragdoll of a skeleton file: rigid bodies (capsules) on bones, and the joints between them.
pub fn ragdoll(bytes: &[u8]) -> Result<Ragdoll, Eof> {
    let Header { blocks, .. } = read_header(bytes)?;
    // Bones in the same order as `skeleton()`, remembering each node's collision ref.
    let mut order: Vec<i32> = Vec::new();
    let mut stack: Vec<usize> = vec![0];
    let mut seen = vec![false; blocks.len()];
    while let Some(bi) = stack.pop() {
        if bi >= blocks.len() || seen[bi] || !is_node(&blocks[bi].kind) {
            continue;
        }
        seen[bi] = true;
        let mut c = Cur::new(blocks[bi].data);
        let av = read_av(&mut c)?;
        order.push(av.collision);
        let n = c.u32()? as usize;
        for _ in 0..n {
            let ch = c.i32()?;
            if ch >= 0 {
                stack.push(ch as usize);
            }
        }
    }
    let mut copies = Copies::new(bytes.len(), blocks.len(), 0);
    let mut rag = Ragdoll::default();
    let mut body_of_block: HashMap<usize, usize> = HashMap::new();
    let mut constraint_blocks: Vec<usize> = Vec::new();
    for (bone, &col) in order.iter().enumerate() {
        let Some(cb) = usize::try_from(col).ok().and_then(|i| blocks.get(i)) else { continue };
        if !cb.kind.ends_with("CollisionObject") {
            continue;
        }
        let mut c = Cur::new(cb.data);
        c.i32()?; // target
        c.u16()?; // flags
        let body_ref = c.i32()?;
        let Some(bb_idx) = usize::try_from(body_ref).ok() else { continue };
        let Some(bb) = blocks.get(bb_idx).filter(|b| b.kind.as_ref() == "bhkRigidBody" || b.kind.as_ref() == "bhkRigidBodyT") else { continue };
        if !copies.allow(bb_idx, bb.data.len()) { return Err(Eof(c.p - 4)); }
        let mut c = Cur::new(bb.data);
        let shape = c.i32()?;
        c.skip(4 + 20 + 4)?; // havok filter, world object info, entity info
        c.skip(20)?; // CInfo2010 head: unused, filter, unused, uint, response, unused, delay
        let translation = v4(&mut c)?;
        let rotation = [c.f32()?, c.f32()?, c.f32()?, c.f32()?];
        c.skip(16 + 16 + 48 + 16)?; // velocities, inertia, centre
        let mass = c.f32()?;
        let linear_damping = c.f32()?;
        let angular_damping = c.f32()?;
        c.f32()?; // time factor
        c.f32()?; // gravity factor
        let friction = c.f32()?;
        c.f32()?; // rolling friction
        let restitution = c.f32()?;
        c.skip(3 * 4 + 8 + 12)?; // max velocities, penetration, motion bytes, unused
        let nc = c.u32()? as usize;
        let mut cons = Vec::new();
        for _ in 0..nc {
            let r = c.i32()?;
            if r >= 0 {
                cons.push(r as usize);
                constraint_blocks.push(r as usize);
            }
        }
        let (mut a, mut b, mut radius) = ([0.0; 3], [0.0; 3], 0.0);
        if let Some(sb) = usize::try_from(shape).ok().and_then(|i| blocks.get(i)).filter(|b| b.kind.as_ref() == "bhkCapsuleShape") {
            let mut s = Cur::new(sb.data);
            s.u32()?; // material
            radius = s.f32()?;
            s.skip(8)?;
            a = s.vec3()?;
            s.f32()?;
            b = s.vec3()?;
        }
        let is_t = bb.kind.as_ref() == "bhkRigidBodyT";
        body_of_block.insert(bb_idx, rag.bodies.len());
        rag.bodies.push(RagBody {
            bone,
            mass,
            friction,
            restitution,
            linear_damping,
            angular_damping,
            a,
            b,
            radius,
            translation: if is_t { translation } else { [0.0; 3] },
            rotation: if is_t { rotation } else { [0.0, 0.0, 0.0, 1.0] },
            constraints: cons,
        });
    }
    constraint_blocks.sort_unstable();
    constraint_blocks.dedup();
    for cbi in constraint_blocks {
        let Some(cb) = blocks.get(cbi) else { continue };
        let mut c = Cur::new(cb.data);
        if c.u32()? != 2 {
            continue;
        }
        let ea = c.i32()?;
        let eb = c.i32()?;
        c.u32()?; // priority
        let (Some(&a), Some(&b)) = (usize::try_from(ea).ok().and_then(|i| body_of_block.get(&i)), usize::try_from(eb).ok().and_then(|i| body_of_block.get(&i))) else { continue };
        let joint = match cb.kind.as_ref() {
            "bhkRagdollConstraint" => {
                let twist_a = v4(&mut c)?;
                let plane_a = v4(&mut c)?;
                v4(&mut c)?; // motor A
                let pivot_a = v4(&mut c)?;
                let twist_b = v4(&mut c)?;
                let plane_b = v4(&mut c)?;
                v4(&mut c)?; // motor B
                let pivot_b = v4(&mut c)?;
                RagJoint::Ragdoll { twist_a, plane_a, pivot_a, twist_b, plane_b, pivot_b, cone_max: c.f32()?, plane_min: c.f32()?, plane_max: c.f32()?, twist_min: c.f32()?, twist_max: c.f32()? }
            }
            "bhkLimitedHingeConstraint" => {
                let axis_a = v4(&mut c)?;
                let perp_a = v4(&mut c)?;
                v4(&mut c)?; // perp A2
                let pivot_a = v4(&mut c)?;
                let axis_b = v4(&mut c)?;
                let perp_b = v4(&mut c)?;
                v4(&mut c)?; // perp B2
                let pivot_b = v4(&mut c)?;
                RagJoint::Hinge { axis_a, perp_a, pivot_a, axis_b, perp_b, pivot_b, min: c.f32()?, max: c.f32()? }
            }
            _ => continue,
        };
        rag.constraints.push(RagConstraint { a, b, joint });
    }
    Ok(rag)
}

#[cfg(test)]
#[test]
#[ignore = "surveys particle arrays in the installed Skyrim archives"]
fn installed_particle_sizes() {
    use crate::bsa::Archives;
    use std::path::PathBuf;
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let mut files = 0;
    let mut arrays = 0;
    let mut with_particles = 0;
    for archive in Archives::open_data_dir(&data).unwrap().list {
        for path in archive.names().filter(|p| [".nif", ".bto", ".btr"].iter().any(|e| p.ends_with(e))) {
            let bytes = archive.read(path).unwrap().unwrap();
            let h = read_header(&bytes).unwrap();
            files += 1;
            if h.bs != 100 { continue; }
            let before = arrays;
            for block in h.blocks {
                if !matches!(&*block.kind, "BSTriShape" | "BSDynamicTriShape" | "BSSubIndexTriShape" | "BSMeshLODTriShape") { continue; }
                let mut c = Cur::new(block.data);
                read_av(&mut c).unwrap();
                c.skip(16 + 12).unwrap();
                let stride = (c.u64().unwrap() as usize & 15) * 4;
                let triangles = usize::from(c.u16().unwrap());
                let vertices = usize::from(c.u16().unwrap());
                if c.u32().unwrap() != 0 {
                    c.entries(vertices, stride).unwrap();
                    c.entries(triangles, 6).unwrap();
                }
                let words = c.u32().unwrap() as usize;
                if words == 0 { continue; }
                arrays += 1;
                assert_eq!(words, vertices * 6 + triangles * 3, "{path}");
                c.entries(words, 2).unwrap();
                if &*block.kind == "BSTriShape" { assert_eq!(c.left(), 0, "{path}"); }
            }
            if arrays > before { with_particles += 1; }
        }
    }
    eprintln!("{arrays} nonempty particle arrays in {with_particles} of {files} mesh files");
}

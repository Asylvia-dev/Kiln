//! Loads a block of exterior cells from the user's install into render-ready data.
//! Game space: X east, Y north, Z up, game units. Render space: X east, Y up, Z south, metres.

#[path = "city.rs"]
mod city;
mod surface;
mod vegetation;
mod tree;
mod interior;
mod space;
pub(crate) use interior::ActivationMeshes;

use crate::collision::Collision;
use glam::{Mat3, Mat4, Vec3};
use kiln_formats::{bsa::Assets, dds, esm, lod, nif, texture_path, UNIT_M};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::path::Path;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

pub struct Part {
    /// Source geometry, shared by all placements and chunks using this NIF shape.
    pub mesh_key: Option<(String, usize)>,
    /// Native BTO index ranges and the cells whose detail replaces them, including overhangs.
    pub lod_cells: Vec<(std::ops::Range<usize>, (i32, i32))>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub texture: usize,
    /// Normal map (tangent space, specular mask in alpha), uploaded as linear data.
    pub normal: Option<usize>,
    /// Per-vertex tangent along +U, snorm8, w = handedness of the bitangent. Empty without one.
    pub tangents: Vec<[i8; 4]>,
    pub surface: Surface,
    pub alpha_test: Option<f32>,
    pub two_sided: bool,
    pub instances: Vec<Mat4>,
    pub solid: bool,
    pub water: bool,
    /// Terrain: per-vertex blend weights over a palette of land textures.
    pub land: Option<LandPart>,
    /// Extra maps from a material override.
    pub pbr: Pbr,
}

/// Blend slots per terrain quadrant.
pub const LAND_SLOTS: usize = 16;

pub struct LandPart {
    /// Per vertex, the weight of each palette slot (0..255).
    pub weights: Vec<[u8; LAND_SLOTS]>,
    /// Indices into `WorldData::land_textures`.
    pub palette: Vec<usize>,
}

/// What water draws with: Skyrim's per-cell flow maps over the loaded cells, packed into one
/// texture, and its two water normal maps.
pub struct WaterLook {
    /// RGBA8, rows from the north edge. rg = direction (x east, y north, 0.5 = still), a = strength.
    pub flow: TexData,
    /// Game-space south-west corner of the flow map, and its width in game units.
    pub flow_origin: [f32; 2],
    pub flow_size: f32,
    /// Texture indices: the still-water and flowing-water normal maps.
    pub still: usize,
    pub flowing: usize,
}

/// A land texture: diffuse and normal map, indices into `WorldData::textures`.
pub struct LandTexture {
    pub diffuse: usize,
    pub normal: Option<usize>,
    pub pbr: Pbr,
    /// How thickly dense grass grows on it, 0..1.
    pub grass: f32,
    /// How stony it is (loose pebbles and stones scattered on it), 0..1.
    pub stones: f32,
    /// A snow texture: the terrain shader lifts its snow to the brightness of the distant land's.
    /// 0 none, 1 all snow, 2 snow mixed with rock, grass or dirt (only its snow is lifted).
    pub snow: u8,
}

/// What kind of snow texture a land texture is (`LandTexture::snow`), from its name.
pub fn land_snow(diffuse: Option<&str>) -> u8 {
    let p = diffuse.unwrap_or("").to_ascii_lowercase();
    if !p.contains("snow") {
        0
    } else if ["rock", "grass", "dirt", "path", "road", "mud"].iter().any(|w| p.contains(w)) {
        2
    } else {
        1
    }
}

/// How many loose stones lie on a land texture, from what it shows. Our call, like `land_grass`.
pub fn land_stones(diffuse: Option<&str>) -> f32 {
    let p = diffuse.unwrap_or("").to_ascii_lowercase();
    let has = |w: &str| p.contains(w);
    if has("snow") && !has("rock") {
        0.0
    } else if has("rocks") || has("riverbededge") {
        1.0
    } else if has("river") || has("cliff") {
        0.7
    } else if has("path") || has("road") {
        0.55
    } else if has("dirt") || has("mud") {
        0.3
    } else if has("forest") {
        0.1
    } else {
        0.0
    }
}

/// How thickly Kiln's dense grass grows on a land texture, from what the texture shows. Skyrim's
/// own GRAS lists are too sparse for the look we want (Riverwood's main field texture lists none),
/// so this is our call; the GRAS tufts, flowers and ferns still grow on top.
pub fn land_grass(diffuse: Option<&str>) -> f32 {
    let p = diffuse.unwrap_or("").to_ascii_lowercase();
    let has = |w: &str| p.contains(w);
    if has("snow") || has("road") || has("path") || has("river") || has("mud") || has("rock") || has("cliff") || has("cobble") || has("stone") {
        if has("grasssnow") { 0.25 } else { 0.0 }
    } else if has("fieldgrass") || has("tundra") || has("grass") {
        1.0
    } else if has("pineforest") || has("forest") {
        0.85
    } else if has("dirt") {
        0.3
    } else {
        0.0
    }
}

/// What a material override adds beyond albedo and normal. `Pbr::NONE` for Skyrim's own pairs.
#[derive(Clone, Copy, Debug)]
pub struct Pbr {
    /// ORM texture (R = AO, G = roughness, B = metalness, A = height; 0.5 = the surface).
    pub orm: Option<usize>,
    /// `surf` bits: ORM_* channels present, FLIP_GREEN.
    pub flags: u32,
    /// UV scale on meshes, and on terrain (relative to its 512-unit tile).
    pub uv_scale: [f32; 2],
    pub terrain_uv_scale: [f32; 2],
    /// Linear multiplier on albedo.
    pub tint: [f32; 3],
    /// Which override set this came from (the loader's own bookkeeping).
    pub set: Option<u32>,
    /// Detail mode: albedo, normal and ORM maps added over Skyrim's own.
    pub detail: [Option<usize>; 3],
    /// Detail tiles per world metre (1 / real width of the scan).
    pub detail_scale: f32,
    /// Detail strength on albedo and on the normal, and the distance it fades out by (m).
    pub detail_albedo: f32,
    pub detail_normal: f32,
    pub detail_far: f32,
}
impl Pbr {
    pub const NONE: Pbr = Pbr { orm: None, flags: 0, uv_scale: [1.0, 1.0], terrain_uv_scale: [1.0, 1.0], tint: [1.0; 3], set: None, detail: [None; 3], detail_scale: 0.5, detail_albedo: 1.0, detail_normal: 1.0, detail_far: 60.0 };
}

/// The files of an override set, in role order: albedo, normal, ORM.
const ROLES: [&str; 3] = ["albedo.dds", "normal.dds", "orm.dds"];

/// An override set whose textures are reserved but not loaded yet.
struct Pending {
    dir: std::path::PathBuf,
    /// Reserved texture slots per role.
    slots: [Option<usize>; 3],
    bytes: [u64; 3],
    pbr: Pbr,
    /// Skyrim's own diffuse and normal paths, for the fallback.
    skyrim: [Option<String>; 2],
    /// Square metres it covers in this world, for priority.
    area: f64,
    /// Serves land layers only; meshes keep Skyrim's texture.
    terrain_only: bool,
}
impl Pending {
    fn handle(&self) -> Override {
        if self.pbr.flags & surf::DETAIL != 0 {
            // Detail keeps Skyrim's albedo and normal; the set's maps ride along as detail.
            Override { albedo: None, normal: None, pbr: self.pbr }
        } else {
            Override { albedo: self.slots[0], normal: self.slots[1], pbr: self.pbr }
        }
    }
}

/// Keeps recently decoded texture mips for adjacent chunks without retaining a visited province.
#[derive(Default)]
struct TextureCache {
    entries: HashMap<String, (Arc<TexData>, usize, u64)>,
    bytes: usize,
    clock: u64,
}

fn cached_texture(cache: &Mutex<TextureCache>, key: &str, read: impl FnOnce() -> Option<TexData>) -> Option<Arc<TexData>> {
    const LIMIT: usize = 384 << 20;
    {
        let mut cache = cache.lock().unwrap();
        cache.clock += 1;
        let now = cache.clock;
        if let Some((tex, _, last)) = cache.entries.get_mut(key) {
            *last = now;
            return Some(tex.clone());
        }
    }
    let tex = Arc::new(read()?);
    let size = tex.levels.iter().map(Vec::len).sum::<usize>();
    if size <= LIMIT {
        let mut cache = cache.lock().unwrap();
        if let Some((old, _, _)) = cache.entries.get(key) {
            return Some(old.clone());
        }
        while cache.bytes + size > LIMIT {
            let oldest = cache.entries.iter().min_by_key(|(_, (_, _, last))| last).unwrap().0.clone();
            let (_, bytes, _) = cache.entries.remove(&oldest).unwrap();
            cache.bytes -= bytes;
        }
        let now = cache.clock;
        cache.entries.insert(key.to_owned(), (tex.clone(), size, now));
        cache.bytes += size;
    }
    Some(tex)
}

/// A higher-resolution material standing in for a Skyrim texture path, from the override
/// folder (`KILN_MATERIALS`, default `%USERPROFILE%\\Kiln-data\\materials`; never in the repo).
/// Layout per key folder: `albedo.dds`, `normal.dds`, `orm.dds`, `material.json`; any may be
/// missing, and whatever is missing falls back to Skyrim's own texture for that role.
pub struct Override {
    pub albedo: Option<usize>,
    pub normal: Option<usize>,
    pub pbr: Pbr,
}

/// The override key of a texture path: lowercase, forward slashes, no `textures/`, no `.dds`,
/// and the `_n` / `_s` / `_m` suffix folded into its base.
pub fn material_key(p: &str) -> String {
    let t = texture_path(p);
    let mut k = t.strip_prefix("textures\\").unwrap_or(&t).replace('\\', "/");
    if let Some(s) = k.strip_suffix(".dds") {
        k = s.to_string();
    }
    for suffix in ["_n", "_s", "_m"] {
        if let Some(s) = k.strip_suffix(suffix) {
            return s.to_string();
        }
    }
    k
}

/// The override folder and what its index says it holds.
struct Overrides {
    root: std::path::PathBuf,
    /// Key -> files, from `index.json`. None: no index, so folders are probed.
    index: Option<HashMap<String, Vec<String>>>,
    /// Largest texture edge kept (`KILN_MAX_TEX`, default 4096): bigger ones skip their top mips.
    max_edge: u32,
}

impl Overrides {
    fn open() -> Option<Overrides> {
        let root = match std::env::var_os("KILN_MATERIALS") {
            Some(r) => std::path::PathBuf::from(r),
            // Not under AppData: packaged apps get their AppData writes redirected, and the game
            // run from a plain terminal then can't see the folder.
            None => std::path::PathBuf::from(std::env::var_os("USERPROFILE")?).join("Kiln-data").join("materials"),
        };
        if !root.is_dir() {
            return None;
        }
        let max_edge = std::env::var("KILN_MAX_TEX").ok().and_then(|v| v.parse().ok()).unwrap_or(4096);
        // "files" may be a list of file names or an object of role -> file name.
        let index = std::fs::read_to_string(root.join("index.json")).ok().and_then(|s| json::parse(&s)).and_then(|j| {
            let mats = j.get("materials")?.as_obj()?;
            let names = |f: &json::J| -> Vec<String> {
                match f {
                    json::J::Arr(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                    json::J::Obj(o) => o.iter().filter_map(|(_, x)| x.as_str().map(str::to_string)).collect(),
                    _ => Vec::new(),
                }
            };
            Some(mats.iter().map(|(k, v)| (k.clone(), v.get("files").map(names).unwrap_or_default())).collect())
        });
        Some(Overrides { root, index, max_edge })
    }

    fn has(&self, key: &str, file: &str) -> bool {
        match &self.index {
            Some(ix) => ix.get(key).is_some_and(|f| f.iter().any(|x| x == file)),
            None => self.root.join(key).join(file).is_file(),
        }
    }
}

/// A DDS file from disk, keeping at most `max_edge` texels on a side by skipping top mips.
fn dds_file(path: &std::path::Path, max_edge: u32) -> Option<TexData> {
    let bytes = std::fs::read(path).ok()?;
    dds_texture(&bytes, max_edge)
}

fn dds_texture(bytes: &[u8], max_edge: u32) -> Option<TexData> {
    let d = dds::parse(bytes)?;
    if d.format.compressed() && (d.width % 4 != 0 || d.height % 4 != 0) {
        return None;
    }
    let mut skip = 0;
    let (mut w, mut h) = (d.width, d.height);
    while (w > max_edge || h > max_edge) && skip + 1 < d.levels.len() {
        skip += 1;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    if d.format.compressed() && (w % 4 != 0 || h % 4 != 0) {
        return None;
    }
    let mut levels: Vec<Vec<u8>> = d.levels[skip..].iter().map(|l| l.to_vec()).collect();
    if !d.format.compressed() && levels.len() == 1 {
        mip_chain(&mut levels, w, h);
    }
    Some(TexData { format: d.format, width: w, height: h, levels })
}

/// A DDS file's larger edge, from its header.
fn dds_edge(path: &std::path::Path) -> Option<u32> {
    use std::io::Read;
    let mut h = [0u8; 20];
    std::fs::File::open(path).ok()?.read_exact(&mut h).ok()?;
    (&h[..4] == b"DDS ").then(|| u32::from_le_bytes(h[12..16].try_into().unwrap()).max(u32::from_le_bytes(h[16..20].try_into().unwrap())))
}

/// Just enough JSON for `index.json` and `material.json`.
mod json {
    #[derive(Debug, Clone)]
    pub enum J {
        Null,
        Bool(bool),
        Num(f64),
        Str(String),
        Arr(Vec<J>),
        Obj(Vec<(String, J)>),
    }
    impl J {
        pub fn get(&self, k: &str) -> Option<&J> {
            match self {
                J::Obj(v) => v.iter().find(|(a, _)| a == k).map(|(_, b)| b),
                _ => None,
            }
        }
        pub fn as_obj(&self) -> Option<&Vec<(String, J)>> {
            if let J::Obj(v) = self { Some(v) } else { None }
        }
        pub fn as_arr(&self) -> Option<&Vec<J>> {
            if let J::Arr(v) = self { Some(v) } else { None }
        }
        pub fn as_str(&self) -> Option<&str> {
            if let J::Str(s) = self { Some(s) } else { None }
        }
        pub fn as_f32(&self) -> Option<f32> {
            if let J::Num(n) = self { Some(*n as f32) } else { None }
        }
        pub fn as_bool(&self) -> Option<bool> {
            if let J::Bool(b) = self { Some(*b) } else { None }
        }
    }
    pub fn parse(s: &str) -> Option<J> {
        let b = s.as_bytes();
        let mut i = 0;
        let v = value(b, &mut i)?;
        ws(b, &mut i);
        (i == b.len()).then_some(v)
    }
    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    }
    fn value(b: &[u8], i: &mut usize) -> Option<J> {
        ws(b, i);
        match *b.get(*i)? {
            b'{' => {
                *i += 1;
                let mut v = Vec::new();
                loop {
                    ws(b, i);
                    if *b.get(*i)? == b'}' {
                        *i += 1;
                        return Some(J::Obj(v));
                    }
                    let J::Str(k) = value(b, i)? else { return None };
                    ws(b, i);
                    if *b.get(*i)? != b':' {
                        return None;
                    }
                    *i += 1;
                    v.push((k, value(b, i)?));
                    ws(b, i);
                    if *b.get(*i)? == b',' {
                        *i += 1;
                    }
                }
            }
            b'[' => {
                *i += 1;
                let mut v = Vec::new();
                loop {
                    ws(b, i);
                    if *b.get(*i)? == b']' {
                        *i += 1;
                        return Some(J::Arr(v));
                    }
                    v.push(value(b, i)?);
                    ws(b, i);
                    if *b.get(*i)? == b',' {
                        *i += 1;
                    }
                }
            }
            b'"' => {
                *i += 1;
                let mut s = Vec::new();
                while *b.get(*i)? != b'"' {
                    if b[*i] == b'\\' {
                        *i += 1;
                        s.push(match *b.get(*i)? {
                            b'n' => b'\n',
                            b't' => b'\t',
                            c => c,
                        });
                    } else {
                        s.push(b[*i]);
                    }
                    *i += 1;
                }
                *i += 1;
                Some(J::Str(String::from_utf8(s).ok()?))
            }
            b't' if b[*i..].starts_with(b"true") => { *i += 4; Some(J::Bool(true)) }
            b'f' if b[*i..].starts_with(b"false") => { *i += 5; Some(J::Bool(false)) }
            b'n' if b[*i..].starts_with(b"null") => { *i += 4; Some(J::Null) }
            _ => {
                let st = *i;
                while *i < b.len() && (b[*i].is_ascii_digit() || b"+-.eE".contains(&b[*i])) {
                    *i += 1;
                }
                std::str::from_utf8(&b[st..*i]).ok()?.parse().ok().map(J::Num)
            }
        }
    }
}

/// One LAND quadrant's blend on its 17x17 vertices: the base texture, then each painted layer
/// laid over it in layer order with its opacity. LTEX 0 is the default land texture.
fn quadrant_blend(land: &esm::Land, q: usize) -> Vec<Vec<(u32, f32)>> {
    let mut layers: Vec<&esm::LandLayer> = land.layers.iter().filter(|l| l.quadrant as usize == q).collect();
    layers.sort_by_key(|l| l.layer);
    (0..17 * 17)
        .map(|v| {
            let mut w: Vec<(u32, f32)> = vec![(land.base_tex[q], 1.0)];
            for l in &layers {
                let a = l.opacity[v];
                if a <= 0.0 {
                    continue;
                }
                for e in w.iter_mut() {
                    e.1 *= 1.0 - a;
                }
                match w.iter_mut().find(|e| e.0 == l.ltex) {
                    Some(e) => e.1 += a,
                    None => w.push((l.ltex, a)),
                }
            }
            w.retain(|e| e.1 > 1.0 / 512.0);
            w
        })
        .collect()
}

fn land_texture_paths(ix: &esm::MergedIndex, ltex: u32) -> (Option<String>, Option<String>) {
    match ix.ltex_txst().get(&ltex) {
        Some(t) => (ix.txst_diffuse().get(t).cloned(), ix.txst_normal().get(t).cloned()),
        None => (Some("landscape\\dirt02.dds".into()), Some("landscape\\dirt02_n.dds".into())),
    }
}

/// How a part shades. Flags are in `surf`.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    /// Perceptual roughness and normal-incidence reflectance where the specular mask is 1.
    pub rough: f32,
    pub f0: f32,
    pub flags: u32,
    /// UV offset xy, scale zw.
    pub uv: [f32; 4],
    pub emissive: [f32; 3],
    pub native_specular_mask: bool,
    /// Snow projected onto upward faces (Skyrim's directional material), if any.
    pub snow: Option<Snow>,
}

/// Skyrim's directional material (MATO) as its lighting shader applies it: a face gets snow
/// where `dot(normal, dir) * vertex alpha - falloff_bias - falloff_scale * noise` is above zero,
/// eased in over +-0.1. Distant "HD" objects use vertex alpha as an offset instead.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snow {
    /// Unit vector in render space: faces turned this way get snow.
    pub dir: [f32; 3],
    pub falloff_scale: f32,
    pub falloff_bias: f32,
    /// Period of the breakup noise and of the snow textures, metres.
    pub noise_m: f32,
    pub tex_m: f32,
    /// The record's colour (sRGB), and how much it flattens the rock's own relief.
    pub color: [f32; 3],
    pub dampener: f32,
    /// Distant "HD" objects: vertex alpha shifts the weight (Skyrim's LODOBJECTSHD).
    pub lod_offset: bool,
}

impl Snow {
    /// From a MATO's DATA (falloff scale, falloff bias, noise UV scale, material UV scale,
    /// projection xyz, normal dampener, colour rgb, flags). The STAT's max angle isn't used: no
    /// source says what it limits, and Skyrim's shader has no angle term. Only single-pass
    /// materials: the others take their textures from their own model, which Riverwood doesn't use.
    pub fn from_mato(d: &[f32]) -> Option<Snow> {
        if d.len() < 12 || d[11].to_bits() & 1 == 0 {
            return None;
        }
        // Inferred: Skyrim's vectors point down for snow (0,0,-1) and a few point up; both mean
        // snow on top, so the upward sense is taken either way.
        let v = Vec3::new(d[4], d[5], d[6]);
        let v = if v.z < 0.0 { -v } else { v };
        let r = Vec3::new(v.x, v.z, -v.y).try_normalize().unwrap_or(Vec3::Y);
        Some(Snow {
            dir: r.into(),
            falloff_scale: d[0],
            falloff_bias: d[1],
            noise_m: d[2].max(1.0) * UNIT_M,
            tex_m: d[3].max(1.0) * UNIT_M,
            color: [d[8], d[9], d[10]],
            dampener: d[7],
            lod_offset: false,
        })
    }

    /// Distant land's snowy objects (shapes named "objsnow"), with the most common rock values.
    pub fn lod(hd: bool) -> Snow {
        Snow { dir: [0.0, 1.0, 0.0], falloff_scale: 0.35, falloff_bias: 0.4, noise_m: 48.0 * UNIT_M, tex_m: 170.0 * UNIT_M, color: [0.42, 0.455, 0.494], dampener: 0.4, lod_offset: hd }
    }
}

pub mod surf {
    /// CPU tag for ordinary statics that have a reduced-material visual representation.
    pub const SCENERY: u32 = 1 << 29;
    pub const TWO_SIDED: u32 = 1;
    pub const WATER: u32 = 2;
    pub const NORMAL_MAP: u32 = 4;
    pub const VERTEX_COLORS: u32 = 8;
    pub const FOLIAGE: u32 = 16;
    pub const SPECULAR: u32 = 32;
    /// A camera-facing card: `pos` is its base, `normal` holds the corner offset (x across, y up).
    pub const BILLBOARD: u32 = 64;
    /// Grass: sways in the wind, fades out with distance, drawn only near the camera.
    pub const GRASS: u32 = 128;
    /// Grouped middle-distance grass. The renderer converts this CPU flag into a material mode.
    pub const MEADOW: u32 = 1 << 30;
    /// A BTT placement backed by its native tree mesh. Converted to a material mode.
    pub const TREE_STAND: u32 = 1 << 28;
    /// Distant land (LOD): casts shadows only from the farthest cascade.
    pub const DISTANT: u32 = 256;
    pub const CITY_DETAIL: u32 = 1 << 9;
    pub const CITY_PROXY: u32 = 1 << 23;
    pub const COLLISION_ONLY: u32 = 1 << 31;
    /// A material override supplies an ORM map (R = AO, G = roughness, B = metalness, A = height);
    /// these bits say which channels it really carries.
    pub const ORM_AO: u32 = 1 << 10;
    pub const ORM_ROUGH: u32 = 1 << 11;
    pub const ORM_METAL: u32 = 1 << 12;
    pub const ORM_HEIGHT: u32 = 1 << 13;
    /// The normal map's green points along -V (OpenGL style): flip it to Skyrim's +V.
    pub const FLIP_GREEN: u32 = 1 << 14;
    /// The normal map stores only X and Y (BC5): rebuild Z. Set by the renderer from the format.
    pub const NORMAL_XY: u32 = 1 << 15;
    /// A detail set: Skyrim's albedo and normal stay, and the set's maps add fine detail at
    /// their real size, projected in world space. ORM_* and FLIP_GREEN then refer to the detail maps.
    pub const DETAIL: u32 = 1 << 16;
    /// The detail normal map stores only X and Y (BC5). Set by the renderer from the format.
    pub const DETAIL_NORMAL_XY: u32 = 1 << 17;
    /// The vertex colour's alpha multiplies the texture's alpha before the cut-out test, as
    /// Skyrim does for shapes with the Vertex_Alpha shader flag (hay, rock overlay layers).
    pub const VERTEX_ALPHA: u32 = 1 << 18;
    /// Directional snow (`Surface::snow`), and its distant-object variant. Set by the renderer.
    pub const SNOW: u32 = 1 << 19;
    pub const SNOW_LOD: u32 = 1 << 20;
    /// On a land layer: snow mixed with rock, grass or dirt. Set by the renderer.
    pub const SNOW_MIXED: u32 = 1 << 21;
    /// In the ordinary mesh pipeline this bit marks a distant LAND control texture.
    pub const LAND_PAINT: u32 = 1 << 21;
    /// All shapes of a placed TREE, including its opaque trunk, transition at the BTT root.
    pub const TREE_LOD_ROOT: u32 = 1 << 22;
}

impl Surface {
    pub const PLAIN: Surface = Surface { rough: 0.85, f0: 0.03, flags: surf::VERTEX_COLORS, uv: [0.0, 0.0, 1.0, 1.0], emissive: [0.0; 3], native_specular_mask: false, snow: None };

    /// Opaque, standard-lit exterior statics use the normal map's alpha as a highlight
    /// intensity. The material gloss exponent separately determines its width.
    fn placed(s: &nif::Shape, foliage: bool, has_normal: bool, snow: Option<Snow>) -> Surface {
        let mut surface = Surface::from_nif(s, foliage, has_normal);
        surface.snow = snow;
        surface.native_specular_mask = has_normal && s.normal_map.is_some() && s.mat.shader_type == 0
            && s.skin.is_none() && !foliage && surface.flags & (surf::FOLIAGE | surf::SPECULAR) == surf::SPECULAR
            && s.alpha_test.is_none() && !s.alpha_blend && s.mat.alpha >= 1.0 && snow.is_none();
        surface
    }

    /// From a NIF material. Skyrim's specular is Blinn-Phong: exponent `glossiness`, scaled by
    /// `specular strength` and the normal map's alpha. Roughness comes from the exponent
    /// (alpha = sqrt(2 / (n + 2))); the mask then blends toward a dull base in the shader.
    pub fn from_nif(s: &nif::Shape, foliage: bool, has_normal: bool) -> Surface {
        let m = &s.mat;
        let alpha = (2.0 / (m.glossiness.max(1.0) + 2.0)).sqrt();
        let mut flags = 0;
        if s.two_sided || s.alpha_test.is_some() { flags |= surf::TWO_SIDED; }
        if has_normal { flags |= surf::NORMAL_MAP; }
        if m.vertex_colors() { flags |= surf::VERTEX_COLORS; }
        // With Tree_Anim the vertex alpha is wind weight, not opacity.
        if m.flags1 & 8 != 0 && !m.tree_anim() { flags |= surf::VERTEX_ALPHA; }
        if (foliage && s.alpha_test.is_some()) || m.soft_lighting() { flags |= surf::FOLIAGE; }
        if m.specular_on() && m.specular_strength > 0.0 { flags |= surf::SPECULAR; }
        let e = if m.glow_map() || m.own_emit() { m.emissive.map(|c| c * m.emissive_mult) } else { [0.0; 3] };
        Surface {
            rough: alpha.sqrt().clamp(0.2, 0.95),
            f0: (0.04 * m.specular_strength.clamp(0.25, 2.0)).clamp(0.02, 0.08),
            flags,
            uv: [m.uv_offset[0], m.uv_offset[1], m.uv_scale[0], m.uv_scale[1]],
            emissive: e,
            native_specular_mask: false,
            snow: None,
        }
    }
}

/// Box-filtered mips for an uncompressed 4-byte texture that ships without them (the object LOD
/// atlas), so it doesn't shimmer at a distance.
pub(crate) fn mip_chain(levels: &mut Vec<Vec<u8>>, w: u32, h: u32) {
    let (mut w, mut h) = (w as usize, h as usize);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = levels.last().unwrap();
        let mut dst = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for k in 0..4 {
                    let at = |xx: usize, yy: usize| src[((yy.min(h - 1)) * w + xx.min(w - 1)) * 4 + k] as u32;
                    dst[(y * nw + x) * 4 + k] = ((at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1) + 2) / 4) as u8;
                }
            }
        }
        levels.push(dst);
        w = nw;
        h = nh;
    }
}

/// Packs a tangent frame: +U tangent as snorm8, w = sign of the bitangent against N x T.
pub fn pack_tangent(n: [f32; 3], t: [f32; 3], b: [f32; 3]) -> [i8; 4] {
    let (n, t, b) = (Vec3::from(n), Vec3::from(t).normalize_or_zero(), Vec3::from(b));
    let q = |x: f32| (x.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [q(t.x), q(t.y), q(t.z), if n.cross(t).dot(b) < 0.0 { -127 } else { 127 }]
}

pub struct TexData {
    pub format: dds::Format,
    pub width: u32,
    pub height: u32,
    pub levels: Vec<Vec<u8>>,
}

pub struct Placed {
    pub form: u32,
    pub model: String,
    pub m: Mat4,
    pub lo: Vec3,
    pub hi: Vec3,
}

/// A placed light in render coordinates. Distances are metres, colour is authored RGB.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlacedLight {
    pub form: u32,
    pub pos: Vec3,
    pub radius: f32,
    pub color: [u8; 3],
    pub fade: f32,
    pub flags: u32,
    pub period: f32,
    pub intensity_amplitude: f32,
    pub movement_amplitude: f32,
    pub near_clip: f32,
    pub shadow_bias: f32,
}

pub struct WorldData {
    pub point_lights: Vec<PlacedLight>,
    pub interior_light: Option<esm::interior::Lighting>,
    /// Local reference IDs aligned with the indoor mesh instances. Empty outside.
    pub(crate) interior_instances: Vec<Vec<u32>>,
    pub centre: (i32, i32),
    /// Source paths aligned with textures. Format, dimensions and sampling role complete a GPU key.
    pub texture_keys: Vec<String>,
    /// Water rectangles in render space: (min x, max x, min z, max z, surface y).
    pub water: Vec<(f32, f32, f32, f32, f32)>,
    pub placed: Vec<Placed>,
    pub parts: Vec<Part>,
    pub textures: Vec<Arc<TexData>>,
    pub land_textures: Vec<LandTexture>,
    pub water_look: WaterLook,
    /// Terrain heights per cell, metres: 33x33, row-major from the south-west corner.
    pub terrain: HashMap<(i32, i32), Vec<f32>>,
    /// Skyrim's global snow textures for directional materials: diffuse, normal, noise, detail normal.
    pub snow_maps: [Option<usize>; 4],
    /// SkyrimClear_A cloud banks, high wisps and broken high clouds, owned by the backdrop.
    pub cloud_maps: Option<[Option<usize>; 4]>,
    pub stats: String,
}

/// Game space to render space.
pub fn game_to_render() -> Mat4 {
    let u = UNIT_M;
    Mat4::from_cols_array(&[u, 0.0, 0.0, 0.0, 0.0, 0.0, -u, 0.0, 0.0, u, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0])
}

/// A reference's rotation. Angles are radians, clockwise-positive about each game axis.
pub fn ref_rotation(r: [f32; 3]) -> Mat3 {
    // Verified against stacked logs in Riverwood (the Z-Y-X order scatters them).
    Mat3::from_rotation_x(-r[0]) * Mat3::from_rotation_y(-r[1]) * Mat3::from_rotation_z(-r[2])
}

pub fn find_data_dir(arg: Option<String>) -> Option<std::path::PathBuf> {
    if let Some(a) = arg.or_else(|| std::env::var("SKYRIM_DATA").ok()) {
        return Some(a.into());
    }
    for d in b'C'..=b'Z' {
        for rel in ["SteamLibrary/steamapps/common/Skyrim Special Edition/Data", "Program Files (x86)/Steam/steamapps/common/Skyrim Special Edition/Data", "Steam/steamapps/common/Skyrim Special Edition/Data"] {
            let p = std::path::PathBuf::from(format!("{}:/{rel}", d as char));
            if p.join("Skyrim.esm").exists() {
                return Some(p);
            }
        }
    }
    None
}

struct Loader<'a> {
    render: bool,
    interior: bool,
    arch: &'a Assets,
    textures: Vec<Arc<TexData>>,
    texture_keys: Vec<String>,
    cache: &'a Mutex<TextureCache>,
    tex_ids: HashMap<String, usize>,
    parts: Vec<Part>,
    meshes: HashMap<(String, bool, bool, bool, u32), Option<Vec<usize>>>,
    bounds: HashMap<String, (Vec3, Vec3)>,
    missing_tex: usize,
    overrides: Option<&'a Overrides>,
    override_ids: HashMap<String, Option<usize>>,
    sets: Vec<Pending>,
    overridden: usize,
}

impl<'a> Loader<'a> {
    fn texture(&mut self, path: Option<&str>) -> usize {
        self.texture_at(path, u32::MAX)
    }

    fn texture_at(&mut self, path: Option<&str>, max_edge: u32) -> usize {
        if !self.render { return 0; }
        let Some(p) = path else { return 0 };
        let archive_key = texture_path(p);
        let key = if max_edge == u32::MAX { archive_key.clone() } else { format!("{archive_key}@{max_edge}") };
        if let Some(&i) = self.tex_ids.get(&key) { return i; }
        let cached = cached_texture(self.cache, &key, || {
            let bytes = self.arch.read(&archive_key).ok()??;
            dds_texture(&bytes, max_edge)
        });
        let id = if let Some(texture) = cached {
            self.textures.push(texture);
            self.texture_keys.push(key.clone());
            self.textures.len() - 1
        } else {
            self.missing_tex += 1;
            0
        };
        self.tex_ids.insert(key, id);
        id
    }

    fn push_tex(&mut self, key: String, t: TexData) -> usize {
        self.texture_keys.push(key);
        self.textures.push(Arc::new(t));
        self.textures.len() - 1
    }

    /// The override for a Skyrim texture path, if the override folder has one. Its textures are
    /// only reserved here; `resolve_overrides` loads them under the budget once the whole world
    /// is known. `normal` is Skyrim's own normal map for this surface, kept for the fallback.
    /// `terrain` says whether a land layer asks; a set marked `"terrain_only": true` (a tiled
    /// scan without the alpha a mesh decal needs) serves land layers only.
    fn material(&mut self, path: Option<&str>, normal: Option<&str>, terrain: bool) -> Option<Override> {
        if !self.render { return None; }
        let key = material_key(path?);
        if let Some(&id) = self.override_ids.get(&key) {
            return id.filter(|&id| terrain || !self.sets[id].terrain_only).map(|id| self.sets[id].handle());
        }
        let found = self.overrides.as_ref().and_then(|ov| {
            let files = ROLES.map(|f| ov.has(&key, f));
            if !files.iter().any(|&f| f) {
                return None;
            }
            let dir = ov.root.join(&key);
            let meta = std::fs::read_to_string(dir.join("material.json")).ok().and_then(|s| json::parse(&s));
            Some((dir, files, meta))
        });
        let id = found.map(|(dir, files, meta)| {
            let mut pbr = Pbr::NONE;
            let ch = |k: &str| meta.as_ref().and_then(|m| m.get("channels")).and_then(|c| c.get(k)).and_then(|v| v.as_bool());
            if files[2] {
                // Without a channel list, an ORM map is taken to carry AO and roughness.
                for (k, bit, default) in [("ao", surf::ORM_AO, true), ("roughness", surf::ORM_ROUGH, true), ("metal", surf::ORM_METAL, false), ("height", surf::ORM_HEIGHT, false)] {
                    if ch(k).unwrap_or(default) {
                        pbr.flags |= bit;
                    }
                }
            }
            if let Some(m) = &meta {
                // "mode": "detail": a scan layered over Skyrim's texture at its real width.
                if m.get("mode").and_then(|v| v.as_str()) == Some("detail") {
                    pbr.flags |= surf::DETAIL;
                    let num = |k: &str| m.get(k).and_then(|v| v.as_f32());
                    pbr.detail_scale = 1.0 / num("real_width_m").filter(|&w| w > 0.01).unwrap_or(2.0);
                    pbr.detail_albedo = num("detail_albedo").unwrap_or(1.0);
                    pbr.detail_normal = num("detail_normal").unwrap_or(1.0);
                    pbr.detail_far = num("detail_far_m").unwrap_or(60.0);
                }
                if m.get("normal_y").and_then(|v| v.as_str()) == Some("+y") {
                    pbr.flags |= surf::FLIP_GREEN;
                }
                let arr = |k: &str| m.get(k).and_then(|v| v.as_arr()).map(|a| a.iter().filter_map(|x| x.as_f32()).collect::<Vec<f32>>()).unwrap_or_default();
                if let [x, y] = arr("uv_scale")[..] {
                    pbr.uv_scale = [x, y];
                }
                pbr.terrain_uv_scale = match arr("terrain_uv_scale")[..] {
                    [x, y] => [x, y],
                    _ => pbr.uv_scale,
                };
                if let [r, g, b] = arr("tint")[..] {
                    pbr.tint = [r, g, b];
                }
            }
            if pbr.flags & surf::DETAIL != 0 {
                // Detail keeps Skyrim's own maps on Skyrim's own UVs; only real_width_m scales
                // the detail, in world space. A uv_scale meant for replace mode must not touch them.
                pbr.uv_scale = [1.0, 1.0];
                pbr.terrain_uv_scale = [1.0, 1.0];
            }
            let id = self.sets.len();
            pbr.set = Some(id as u32);
            let placeholder = [[255u8, 255, 255, 255], [128, 128, 255, 255], [255, 217, 0, 128]];
            let mut slots = [None; 3];
            let mut bytes = [0u64; 3];
            for r in 0..3 {
                if files[r] {
                    slots[r] = Some(self.push_tex(format!("placeholder:{}", ROLES[r]), TexData { format: dds::Format::Rgba8, width: 1, height: 1, levels: vec![placeholder[r].to_vec()] }));
                    bytes[r] = std::fs::metadata(dir.join(ROLES[r])).map(|m| m.len()).unwrap_or(0);
                }
            }
            if pbr.flags & surf::DETAIL != 0 {
                pbr.detail = slots;
            } else {
                pbr.orm = slots[2];
            }
            let terrain_only = meta.as_ref().and_then(|m| m.get("terrain_only")).and_then(|v| v.as_bool()).unwrap_or(false);
            self.sets.push(Pending { dir, slots, bytes, pbr, skyrim: [path.map(str::to_string), normal.map(str::to_string)], area: 0.0, terrain_only });
            id
        });
        self.override_ids.insert(key, id);
        id.filter(|&id| terrain || !self.sets[id].terrain_only).map(|id| self.sets[id].handle())
    }

    /// Loads the reserved overrides under the texture budget: 60% of a GPU budget
    /// (`KILN_GPU_MB`, default 6144), after SNARK's tiers. Sets are ranked by the surface they
    /// cover in this world. Every set first gets a floor of 1024 texels a side, largest surface
    /// first; then, in the same order, sets grow toward full size while the budget lasts. A set
    /// that can't get its floor falls back to Skyrim's own textures, never a hole. Returns the
    /// sets that fell back, and a summary.
    fn resolve_overrides(&mut self) -> (Vec<u32>, String) {
        let Some(ov) = &self.overrides else { return (Vec::new(), "none".into()) };
        let gpu_mb: f64 = std::env::var("KILN_GPU_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(6144.0);
        let mut left = (gpu_mb * 0.6 * 1024.0 * 1024.0) as u64;
        let max_edge = ov.max_edge;
        let mut order: Vec<usize> = (0..self.sets.len()).collect();
        order.sort_by(|&a, &b| self.sets[b].area.total_cmp(&self.sets[a].area));
        // A set's size is its largest file's edge, read from the DDS header alone.
        // Each role's own edge, from its DDS header (albedo may be 4K while ORM is 2K).
        let role_edges: Vec<[u32; 3]> = self.sets.iter().map(|p| [0, 1, 2].map(|r| if p.slots[r].is_some() { dds_edge(&p.dir.join(ROLES[r])).unwrap_or(0) } else { 0 })).collect();
        let edges: Vec<u32> = role_edges.iter().map(|e| e.iter().copied().max().unwrap_or(0).max(4)).collect();
        // Bytes of a set when its largest edge is cut by `skip` halvings: each role drops only
        // the mips above the resulting edge cap, about a quarter of its size per mip.
        let cost = |i: usize, skip: u32| -> u64 {
            let cap = (edges[i] >> skip).max(4);
            (0..3).map(|r| { let mut b = self.sets[i].bytes[r]; let mut e = role_edges[i][r]; while e > cap { e /= 2; b /= 4; } b }).sum()
        };
        let mut skip: Vec<Option<u32>> = vec![None; self.sets.len()];
        let skip_for = |edge: u32, cap: u32| -> u32 { let mut s = 0; while (edge >> s) > cap && s < 6 { s += 1; } s };
        for &i in &order {
            let s = skip_for(edges[i], 1024.min(max_edge));
            if cost(i, s) <= left {
                left -= cost(i, s);
                skip[i] = Some(s);
            }
        }
        for &i in &order {
            let Some(s) = skip[i] else { continue };
            let best = skip_for(edges[i], max_edge);
            let mut t = s;
            while t > best && cost(i, t - 1) - cost(i, s) <= left {
                t -= 1;
            }
            left -= cost(i, t) - cost(i, s);
            skip[i] = Some(t);
        }
        let (mut used, mut reduced, mut fell) = (0u64, 0, Vec::new());
        for i in 0..self.sets.len() {
            let p = &self.sets[i];
            let (slots, dir, skyrim) = (p.slots, p.dir.clone(), p.skyrim.clone());
            let loaded: Option<[Option<Arc<TexData>>; 3]> = skip[i].and_then(|s| {
                let edge = (edges[i] >> s).max(4);
                let t = [0, 1, 2].map(|r| {
                    slots[r]?;
                    let file = dir.join(ROLES[r]);
                    let key = format!("{}@{}", file.display(), edge.min(role_edges[i][r]));
                    cached_texture(self.cache, &key, || dds_file(&file, edge))
                });
                // A role that won't read sends the whole set back to Skyrim's textures.
                (0..3).all(|r| slots[r].is_none() || t[r].is_some()).then_some(t)
            });
            match loaded {
                Some(t) => {
                    if skip[i].unwrap_or(0) > skip_for(edges[i], max_edge) {
                        reduced += 1;
                    }
                    for (r, tex) in t.into_iter().enumerate() {
                        if let (Some(slot), Some(tex)) = (slots[r], tex) {
                            used += tex.levels.iter().map(|l| l.len() as u64).sum::<u64>();
                            self.texture_keys[slot] = dir.join(ROLES[r]).to_string_lossy().into_owned();
                            self.textures[slot] = tex;
                        }
                    }
                    self.overridden += 1;
                }
                None if self.sets[i].pbr.flags & surf::DETAIL != 0 => fell.push(i as u32),
                None => {
                    // Skyrim's own diffuse and normal go into the reserved slots.
                    let fetch = |ld: &mut Loader, path: &Option<String>| path.as_deref().map(|p| ld.texture(Some(p))).filter(|&i| i != 0).map(|i| (ld.texture_keys[i].clone(), ld.textures[i].clone()));
                    if let Some(slot) = slots[0] {
                        if let Some((key, t)) = fetch(self, &skyrim[0]) {
                            self.texture_keys[slot] = key;
                            self.textures[slot] = t;
                        }
                    }
                    if let Some(slot) = slots[1] {
                        if let Some((key, t)) = fetch(self, &skyrim[1]) {
                            self.texture_keys[slot] = key;
                            self.textures[slot] = t;
                        }
                    }
                    fell.push(i as u32);
                }
            }
        }
        let summary = format!("{} of {} sets, {} MB of a {} MB budget, {reduced} at reduced size, {} on Skyrim's textures", self.overridden, self.sets.len(), used >> 20, (gpu_mb * 0.6) as u64, fell.len());
        (fell, summary)
    }

    /// Part indices for a model, loading it on first use.
    /// With snow, the mesh gets parts of its own: other bases share the NIF without it.
    fn model(&mut self, model: &str, solid_kind: bool, foliage: bool, tree_lod: bool, snow: Option<Snow>, role: u32) -> Option<Vec<usize>> {
        let path = format!("meshes\\{}", kiln_formats::norm_path(model));
        let key = match &snow {
            Some(s) => format!("{path}|{s:?}"),
            None => path.clone(),
        };
        let key = (key, solid_kind, foliage, tree_lod, role);
        if let Some(m) = self.meshes.get(&key) {
            return m.clone();
        }
        let parts = self.arch.read(&path).ok().flatten().and_then(|b| nif::parse(&b).ok()).map(|mesh| {

            let mut ids = Vec::new();
            for (si, s) in mesh.shapes.iter().enumerate() {
                if self.interior && fire_refraction(s) { continue; }
                // Cut-out shapes are solid (walkway planks, fences) except foliage (leaves, grass).
                let solid = solid_kind && !s.alpha_blend && !(foliage && s.alpha_test.is_some());
                if !self.render && !solid { continue; }
                let visible = self.render && role != surf::COLLISION_ONLY;
                let ov = if visible && role == 0 { self.material(s.diffuse.as_deref(), s.normal_map.as_deref(), false) } else { None };
                let max_edge = if role == surf::TREE_STAND { 256 } else if role == surf::CITY_DETAIL { 1024 } else { u32::MAX };
                let texture = match ov.as_ref().and_then(|o| o.albedo) {
                    Some(a) => a,
                    None if visible => self.texture_at(s.diffuse.as_deref(), max_edge),
                    None => 0,
                };
                let n = s.positions.len();
                let has_frame = visible && s.tangents.len() == n && !s.mat.model_space_normals();
                let normal = if !has_frame {
                    None
                } else if let Some(nm) = ov.as_ref().and_then(|o| o.normal) {
                    Some(nm)
                } else {
                    s.normal_map.as_deref().map(|p| self.texture_at(Some(p), max_edge)).filter(|&i| i != 0)
                };
                let pbr = ov.map(|o| o.pbr).unwrap_or(Pbr::NONE);
                let tangents = if has_frame { (0..n).map(|i| pack_tangent(s.normals[i], s.tangents[i], s.bitangents[i])).collect() } else { Vec::new() };
                let vertices = (0..s.positions.len())
                    .map(|i| Vertex {
                        pos: s.positions[i],
                        normal: s.normals[i],
                        uv: s.uvs[i],
                        color: s.colors.get(i).copied().unwrap_or([255; 4]),
                    })
                    .collect();
                let mut surface = Surface::placed(s, foliage, normal.is_some(), snow);
                surface.flags |= role;
                if role == surf::CITY_DETAIL || role == surf::TREE_STAND { surface.flags |= surf::DISTANT; }
                if tree_lod { surface.flags |= surf::TREE_LOD_ROOT; }
                self.parts.push(Part {
                    lod_cells: Vec::new(),
                    mesh_key: Some((path.clone(), si)),
                    vertices,
                    indices: s.indices.clone(),
                    texture,
                    normal,
                    tangents,
                    surface,
                    pbr,
                    alpha_test: s.alpha_test.map(|t| (t as f32 / 255.0).max(0.05)),
                    two_sided: s.two_sided || s.alpha_test.is_some(),
                    instances: Vec::new(),
                    solid,
                    water: false,
                    land: None,
                });
                let id = self.parts.len() - 1;
                ids.push(id);
            }
            ids
        });
        if let Some(ids) = parts.as_ref().filter(|_| self.render) {
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for &i in ids {
                for v in &self.parts[i].vertices {
                    lo = lo.min(Vec3::from(v.pos));
                    hi = hi.max(Vec3::from(v.pos));
                }
            }
            self.bounds.insert(path.clone(), (lo, hi));
        }
        self.meshes.insert(key, parts.clone());
        parts
    }
}

fn shared_land_blends(lands: &HashMap<(i32, i32), esm::Land>) -> LandBlends {
    let mut shared: LandBlends = HashMap::new();
    let mut cells: Vec<_> = lands.keys().copied().collect();
    cells.sort_unstable();
    for (x, y) in cells {
        let land = &lands[&(x, y)];
        for q in 0..4 {
            let (i0, j0) = ((q % 2) * 16, (q / 2) * 16);
            for (v, w) in quadrant_blend(land, q).into_iter().enumerate() {
                let key = (x * 32 + (i0 + v % 17) as i32, y * 32 + (j0 + v / 17) as i32);
                let e = shared.entry(key).or_default();
                for (t, a) in w {
                    match e.0.iter_mut().find(|p| p.0 == t) {
                        Some(p) => p.1 += a,
                        None => e.0.push((t, a)),
                    }
                }
                e.1 += 1.0;
            }
        }
    }
    shared
}

/// The same vertices, diagonal and winding feed the rendered terrain and character collision.
fn land_quadrant(lands: &HashMap<(i32, i32), esm::Land>, x: i32, y: i32, i0: usize, j0: usize) -> Part {
    let land = &lands[&(x, y)];
    let west = lands.get(&(x - 1, y));
    let east = lands.get(&(x + 1, y));
    let south = lands.get(&(x, y - 1));
    let north = lands.get(&(x, y + 1));
    let cell = 4096.0;
    let c = game_to_render();
    let ox = x as f32 * cell;
    let oy = y as f32 * cell;
    let h = |i: usize, j: usize| land.heights[j.min(32) * 33 + i.min(32)];
    let mut vertices = Vec::with_capacity(17 * 17);
    for j in j0..=j0 + 16 {
        for i in i0..=i0 + 16 {
            let gx = ox + i as f32 * 128.0;
            let gy = oy + j as f32 * 128.0;
            let gp = Vec3::new(gx, gy, h(i, j));
            let west_h = if i == 0 { west.map(|l| l.heights[j * 33 + 31]) } else { Some(h(i - 1, j)) };
            let east_h = if i == 32 { east.map(|l| l.heights[j * 33 + 1]) } else { Some(h(i + 1, j)) };
            let south_h = if j == 0 { south.map(|l| l.heights[31 * 33 + i]) } else { Some(h(i, j - 1)) };
            let north_h = if j == 32 { north.map(|l| l.heights[33 + i]) } else { Some(h(i, j + 1)) };
            let slope = |a: Option<f32>, b: Option<f32>| (b.unwrap_or(gp.z) - a.unwrap_or(gp.z)) /
                (if a.is_some() && b.is_some() { 256.0 } else { 128.0 });
            let dzdx = slope(west_h, east_h);
            let dzdy = slope(south_h, north_h);
            let gn = Vec3::new(-dzdx, -dzdy, 1.0).normalize();
            let rp = c.transform_point3(gp);
            let rn = Vec3::new(gn.x, gn.z, -gn.y);
            let col = land.colors[j * 33 + i];
            vertices.push(Vertex { pos: rp.into(), normal: rn.into(), uv: [gx / 512.0, -gy / 512.0], color: [col[0], col[1], col[2], 255] });
        }
    }
    let mut indices = Vec::with_capacity(16 * 16 * 6);
    for j in 0..16u32 {
        for i in 0..16u32 {
            let a = j * 17 + i;
            indices.extend_from_slice(&[a, a + 1, a + 18, a, a + 18, a + 17]);
        }
    }
    Part { lod_cells: Vec::new(), mesh_key: None, vertices, indices, texture: 0, normal: None, tangents: Vec::new(), surface: Surface::PLAIN, alpha_test: None, two_sided: false, instances: vec![Mat4::IDENTITY], solid: true, water: false, land: None, pbr: Pbr::NONE }
}

#[derive(Clone, Copy)]
struct CellRect {
    lo: (i32, i32),
    hi: (i32, i32),
}

impl CellRect {
    fn square(x: i32, y: i32, radius: i32) -> Self {
        Self { lo: (x - radius, y - radius), hi: (x + radius, y + radius) }
    }
    fn contains(self, (x, y): (i32, i32)) -> bool {
        x >= self.lo.0 && x <= self.hi.0 && y >= self.lo.1 && y <= self.hi.1
    }
}

pub(crate) struct SkyrimFiles {
    pub index: esm::MergedIndex,
    pub assets: Arc<Assets>,
}

pub(crate) struct WorldFiles {
    session: Arc<SkyrimFiles>,
    city: city::Architecture,
    world: u32,
    landscape: space::Landscape,
    parent: Option<Arc<WorldFiles>>,
    persistent: HashMap<(i32, i32), Vec<esm::Reference>>,
    persistent_ids: HashSet<u32>,
    disabled: Arc<HashSet<u32>>,
    overrides: Option<Arc<Overrides>>,
    texture_cache: Arc<Mutex<TextureCache>>,
}

pub(crate) fn open_assets(order: &kiln_formats::loadorder::LoadOrder) -> std::io::Result<Assets> {
    if !order.absent_plugins().is_empty() {
        eprintln!("kiln: listed plugins missing from Data (skipped): {}", order.absent_plugins().join(", "));
    }
    let assets = kiln_formats::bsa::Archives::from_load_order(order)?;
    for issue in &assets.issues { eprintln!("kiln: skipping {issue}"); }
    Ok(assets)
}

impl SkyrimFiles {
    /// Concurrent readers share the session snapshot. The last owner releases the plugin bytes.
    pub(crate) fn open(data: &Path) -> Result<Arc<Self>, Box<dyn std::error::Error>> {
        static INSTALLS: Mutex<Vec<Weak<SkyrimFiles>>> = Mutex::new(Vec::new());
        let data = data.canonicalize()?;
        let mut installs = INSTALLS.lock().map_err(|_| "record snapshot lock poisoned")?;
        installs.retain(|session| session.strong_count() > 0);
        if let Some(session) = installs.iter().filter_map(Weak::upgrade).find(|s| s.index.order().data_dir() == data) {
            return Ok(session);
        }
        let order = kiln_formats::loadorder::LoadOrder::open(&data)?;
        let start = std::time::Instant::now();
        let index = esm::MergedIndex::build(&order)?;
        eprintln!("kiln: indexed {} active plugins in {:.3} s, {} record issues",
            order.plugins().len(), start.elapsed().as_secs_f64(), index.issues.len());
        for issue in index.issues.iter().take(3) {
            eprintln!("kiln: {issue}");
        }
        if index.issues.len() > 3 { eprintln!("kiln: {} more record issues", index.issues.len() - 3); }
        let assets = Arc::new(open_assets(index.order())?);
        let session = Arc::new(Self { index, assets });
        installs.push(Arc::downgrade(&session));
        Ok(session)
    }
}

impl WorldFiles {
    #[cfg(test)]
    pub(crate) fn texture_cache_usage(&self) -> (usize, usize) {
        let cache = self.texture_cache.lock().unwrap();
        (cache.entries.len(), cache.bytes)
    }

    pub(crate) fn open(data: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let session = SkyrimFiles::open(data)?;
        let ix = &session.index;
        let world = *ix.world_by_edid().get("Tamriel").ok_or("no Tamriel worldspace")?;
        // Enable parents may be in another cell, including outside the current near area.
        let disabled = ix.records().filter_map(|(id, rec)| {
            (rec.header.flags & esm::REC_DISABLED != 0 && rec.header.flags & esm::REC_DELETED == 0).then_some(id)
        }).collect();
        let landscape = space::Landscape::read(ix, world, None)?;
        let mut files = Self {
            session, world,
            parent: None, landscape, city: Default::default(), persistent: Default::default(),
            persistent_ids: Default::default(), disabled: Arc::new(disabled),
            overrides: Overrides::open().map(Arc::new), texture_cache: Default::default(),
        };
        files.index_persistent()?;
        files.city = city::Architecture::read(&files)?;
        Ok(files)
    }

    pub(crate) fn visible(&self, r: &esm::Reference) -> bool {
        r.flags & esm::REC_DISABLED == 0 &&
            (r.enable_parent == 0 || self.disabled.contains(&r.enable_parent) == r.parent_inverted)
    }

    /// Temporary refs belong to the source CELL. Persistent refs belong to the cell containing
    /// their position, even when their parent record or their geometry lies in another cell.
    fn references(&self, area: CellRect) -> Result<Vec<esm::Reference>, esm::EsmError> {
        let mut refs = Vec::new();
        for y in area.lo.1..=area.hi.1 {
            for x in area.lo.0..=area.hi.0 {
                if let Some(cell) = self.session.index.cell_at(self.world, x, y) {
                    refs.extend(self.session.index.placements(cell.form)?.into_iter().filter(|r| !self.persistent_ids.contains(&r.form)));
                }
                if let Some(placed) = self.persistent.get(&(x, y)) { refs.extend_from_slice(placed); }
            }
        }
        Ok(refs)
    }

    fn cell_water(&self, (x, y): (i32, i32)) -> Option<f32> {
        let cell = self.session.index.cell_at(self.world, x, y)?;
        cell.water.or_else(|| self.default_water().filter(|_| cell.has_water))
    }

    pub(crate) fn cell_water_m(&self, cell: (i32, i32)) -> Option<f32> {
        self.cell_water(cell).map(|h| h * UNIT_M)
    }

    pub(crate) fn source_land(&self, cell: (i32, i32)) -> Result<Option<esm::Land>, Box<dyn std::error::Error>> {
        Ok(self.landscape.land(&self.session.index, cell)?)
    }

    pub(crate) fn land_cells(&self) -> Vec<(i32, i32)> {
        let mut cells: Vec<_> = self.landscape.cells.keys().copied().collect();
        cells.sort_unstable();
        cells
    }

    /// The interactive start includes the far backdrop under the detailed area, so it can be revealed on eviction.
    pub(crate) fn load_start(&self, cx: i32, cy: i32, radius: i32) -> Result<WorldData, Box<dyn std::error::Error>> {
        load_scene(self, cx, cy, self.stream_radius((cx, cy), radius), Backdrop::Full)
    }

    pub(crate) fn load_chunk(&self, cx: i32, cy: i32, radius: i32) -> Result<Option<(WorldData, Collision)>, Box<dyn std::error::Error>> {
        Ok(self.load_chunk_scene(cx, cy, radius)?.map(|scene| {
            let collision = Collision::build(&scene);
            (scene, collision)
        }))
    }

    pub(crate) fn load_chunk_scene(&self, cx: i32, cy: i32, radius: i32) -> Result<Option<WorldData>, Box<dyn std::error::Error>> {
        let has_land = (cy - radius..=cy + radius).any(|y| (cx - radius..=cx + radius).any(|x| self.has_land((x, y))));
        if !has_land { return Ok(None); }
        let w = load_scene(self, cx, cy, radius, Backdrop::None)?;
        if w.terrain.is_empty() { return Ok(None); }
        Ok(Some(w))
    }

    /// Load one playable block's solids and water using the already-open install.
    pub(crate) fn load_collision(&self, cx: i32, cy: i32, radius: i32) -> Result<Collision, Box<dyn std::error::Error>> {
        let area = CellRect::square(cx, cy, radius);
        self.load_collision_rect(area.lo, area.hi)
    }

    pub(crate) fn load_collision_rect(&self, lo: (i32, i32), hi: (i32, i32)) -> Result<Collision, Box<dyn std::error::Error>> {
        let block = load_near(self, CellRect { lo, hi }, false)?;
        let centre = (lo.0 + (hi.0 - lo.0) / 2, lo.1 + (hi.1 - lo.1) / 2);
        Ok(Collision::from_parts(centre, &block.ld.parts, block.water, block.terrain))
    }
}

type LandBlends = HashMap<(i32, i32), (Vec<(u32, f32)>, f32)>;

struct NearBlock<'a> {
    ld: Loader<'a>,
    terrain: HashMap<(i32, i32), Vec<f32>>,
    water: Vec<(f32, f32, f32, f32, f32)>,
    lands: HashMap<(i32, i32), esm::Land>,
    shared: LandBlends,
    land_textures: Vec<LandTexture>,
    max_palette: usize,
    placed_list: Vec<Placed>,
    placed: usize,
    hidden: usize,
    no_model: usize,
}

fn placement(r: &esm::Reference) -> Mat4 {
    game_to_render() * Mat4::from_translation(Vec3::from(r.pos)) * Mat4::from_mat3(ref_rotation(r.rot)) * Mat4::from_scale(Vec3::splat(r.scale))
}

/// SLSF1_Fire_Refraction shapes carry distortion vectors in the diffuse slot. The indoor
/// opaque pass cannot refract the lit scene. Heat haze has no solid or selectable surface.
fn fire_refraction(shape: &nif::Shape) -> bool { shape.mat.flags1 & (1 << 16) != 0 }

fn hidden_model(path: &str) -> bool {
    path.contains("marker") || path.starts_with("effects\\") || path.contains("\\fx")
}

/// Place the same native meshes in a terrain block or an isolated interior cell.
fn place_references<'a>(files: &'a WorldFiles, refs: &[esm::Reference], render: bool, mut interior_instances: Option<&mut Vec<Vec<u32>>>) -> (Loader<'a>, Vec<Placed>, usize, usize, usize) {
    let SkyrimFiles { assets: arch, index: ix } = &*files.session;
    let mut ld = Loader { render, interior: interior_instances.is_some(), arch, textures: Vec::new(), texture_keys: Vec::new(), cache: &files.texture_cache, tex_ids: HashMap::new(), parts: Vec::new(), meshes: HashMap::new(), bounds: HashMap::new(), missing_tex: 0, overrides: files.overrides.as_deref().filter(|_| render), override_ids: HashMap::new(), sets: Vec::new(), overridden: 0 };
    let mut placed_list = Vec::new();
    // Texture 0: plain white.
    if render {
        ld.push_tex("plain:white".into(), TexData { format: dds::Format::Rgba8, width: 1, height: 1, levels: vec![vec![255; 4]] });
    }

    let (mut placed, mut hidden, mut no_model) = (0, 0, 0);
    for r in refs {
        if !files.visible(r) { hidden += 1; continue; }
        let Some(model) = ix.models().get(&r.base) else { no_model += 1; continue };
        let lm = model.to_ascii_lowercase();
        if hidden_model(&lm) { continue; }
        let tag = ix.base_tag().get(&r.base).copied().unwrap_or(*b"STAT");
        let solid_kind = matches!(&tag, b"STAT" | b"TREE" | b"FURN" | b"DOOR" | b"CONT" | b"ACTI" | b"MSTT")
            || (interior_instances.is_some() && esm::interior::takeable(&tag));
        let foliage = &tag == b"TREE" || [r"landscape\plants", r"landscape\grass", r"landscape\trees"].iter().any(|p| lm.starts_with(p)) || lm.contains(r"plants\");
        let snow = ix.dir_material().get(&r.base).and_then(|&(_, mato)| ix.materials().get(&mato).and_then(|m| Snow::from_mato(&m.data)));
        let role = if files.city.proxies.contains(&r.form) { surf::COLLISION_ONLY } else { 0 };
        let Some(parts) = ld.model(model, solid_kind, foliage, &tag == b"TREE", snow, role) else { continue };
        let m = placement(r);
        if let Some(ids) = interior_instances.as_mut() {
            if parts.is_empty() { continue; }
            ids.resize_with(ld.parts.len(), Vec::new);
            for &p in &parts { ids[p].push(r.form); }
        }
        for p in parts {
            ld.parts[p].instances.push(m);
        }
        if !render { continue; }
        if let Some(&(lo, hi)) = ld.bounds.get(&format!("meshes\\{}", kiln_formats::norm_path(model))) {
            placed_list.push(Placed { form: r.form, model: lm.clone(), m, lo, hi });
        }
        placed += 1;
    }

    (ld, placed_list, placed, hidden, no_model)
}

fn load_near<'a>(files: &'a WorldFiles, area: CellRect, render: bool) -> Result<NearBlock<'a>, Box<dyn std::error::Error>> {
    let ix = files.index();
    let refs = files.references(area)?;
    let (mut ld, placed_list, placed, hidden, no_model) = place_references(files, &refs, render, None);
    let cell = 4096.0f32;
    // Terrain: one part per cell quadrant. Each vertex blends the quadrant's base texture and its
    // painted layers (ATXT/VTXT, alpha over in layer order). Vertices on a quadrant or cell edge
    // average the blends of every quadrant that shares them, so neighbours meet without a seam.
    let mut terrain = HashMap::new();
    let mut lands = HashMap::new();
    // Import a one-cell ring for shared edge weights, including diagonal corners. These cells
    // supply paint only; their geometry and objects belong exclusively to their own chunks.
    let halo = i32::from(render);
    for y in area.lo.1 - halo..=area.hi.1 + halo {
        for x in area.lo.0 - halo..=area.hi.0 + halo {
            if !files.has_land((x, y)) { continue; }
            if let Some(land) = files.source_land((x, y))? { lands.insert((x, y), land); }
        }
    }
    let shared = if render { shared_land_blends(&lands) } else { HashMap::new() };
    let mut land_ids: HashMap<u32, usize> = HashMap::new();
    let mut land_textures: Vec<LandTexture> = Vec::new();
    let mut max_palette = 0;
    let mut keys: Vec<_> = lands.keys().copied().filter(|&cell| area.contains(cell)).collect();
    keys.sort();
    for (x, y) in keys {
        let land = &lands[&(x, y)];
        terrain.insert((x, y), land.heights.iter().map(|h| h * UNIT_M).collect::<Vec<f32>>());
        for q in 0..4 {
            let (i0, j0) = ((q % 2) * 16, (q / 2) * 16);
            let mut part = land_quadrant(&lands, x, y, i0, j0);
            if !render {
                ld.parts.push(part);
                continue;
            }
            // This quadrant's palette: every texture any of its vertices uses, strongest first.
            let blends: Vec<Vec<(u32, f32)>> = (0..17 * 17)
                .map(|v| {
                    let (w, n) = &shared[&(x * 32 + (i0 + v % 17) as i32, y * 32 + (j0 + v / 17) as i32)];
                    w.iter().map(|&(t, a)| (t, a / n)).collect()
                })
                .collect();
            let mut totals: Vec<(u32, f32)> = Vec::new();
            for w in &blends {
                for &(t, a) in w {
                    match totals.iter_mut().find(|p| p.0 == t) {
                        Some(p) => p.1 += a,
                        None => totals.push((t, a)),
                    }
                }
            }
            totals.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            max_palette = max_palette.max(totals.len());
            totals.truncate(LAND_SLOTS);
            let palette: Vec<usize> = totals
                .iter()
                .map(|&(t, _)| {
                    *land_ids.entry(t).or_insert_with(|| {
                        let (d, n) = land_texture_paths(ix, t);
                        let ov = ld.material(d.as_deref(), n.as_deref(), true);
                        let diffuse = match ov.as_ref().and_then(|o| o.albedo) {
                            Some(a) => a,
                            None => ld.texture(d.as_deref()),
                        };
                        let normal = ov.as_ref().and_then(|o| o.normal).or_else(|| n.map(|p| ld.texture(Some(&p))).filter(|&i| i != 0));
                        let pbr = ov.map(|o| o.pbr).unwrap_or(Pbr::NONE);
                        if std::env::var("KILN_LAND_LIST").is_ok() {
                            println!("kiln: land texture {t:08x} {:?}: grass {}", d, land_grass(d.as_deref()));
                        }
                        land_textures.push(LandTexture { diffuse, normal, pbr, grass: land_grass(d.as_deref()), stones: land_stones(d.as_deref()), snow: land_snow(d.as_deref()) });
                        land_textures.len() - 1
                    })
                })
                .collect();
            let mut weights = Vec::with_capacity(17 * 17);
            for blend in &blends {
                let mut wv = [0u8; LAND_SLOTS];
                for (slot, &(t, _)) in totals.iter().enumerate() {
                    let a = blend.iter().find(|p| p.0 == t).map(|p| p.1).unwrap_or(0.0);
                    wv[slot] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                weights.push(wv);
            }
            // Tangent along +U (east); +V runs south, so the bitangent is -(N x T).
            part.tangents = vec![[127, 0, 0, -127]; part.vertices.len()];
            part.land = Some(LandPart { weights, palette });
            ld.parts.push(part);
        }
    }

    // Water: each cell's own height, or the worldspace default when the cell says it has water.
    let mut water = Vec::new();
    for y in area.lo.1..=area.hi.1 {
        for x in area.lo.0..=area.hi.0 {
            let Some(wy) = files.cell_water_m((x, y)) else { continue };
            let (wx0, wx1) = (x as f32 * cell * UNIT_M, (x + 1) as f32 * cell * UNIT_M);
            let (wz0, wz1) = (-(y + 1) as f32 * cell * UNIT_M, -(y as f32) * cell * UNIT_M);
            water.push((wx0, wx1, wz0, wz1, wy));
            if !render { continue; }
            let col = [255, 255, 255, 150];
            let n = [0.0, 1.0, 0.0];
            let vertices = vec![
                Vertex { pos: [wx0, wy, wz0], normal: n, uv: [0.0, 0.0], color: col },
                Vertex { pos: [wx1, wy, wz0], normal: n, uv: [1.0, 0.0], color: col },
                Vertex { pos: [wx1, wy, wz1], normal: n, uv: [1.0, 1.0], color: col },
                Vertex { pos: [wx0, wy, wz1], normal: n, uv: [0.0, 1.0], color: col },
            ];
            let surface = Surface { flags: surf::WATER | surf::TWO_SIDED, ..Surface::PLAIN };
            ld.parts.push(Part { lod_cells: Vec::new(), mesh_key: None, vertices, indices: vec![0, 1, 2, 0, 2, 3], texture: 0, normal: None, tangents: Vec::new(), surface, alpha_test: None, two_sided: true, instances: vec![Mat4::IDENTITY], solid: false, water: true, land: None, pbr: Pbr::NONE });
        }
    }

    Ok(NearBlock { ld, terrain, water, lands, shared, land_textures, max_palette, placed_list, placed, hidden, no_model })
}

pub fn load(data: &Path, cx: i32, cy: i32, radius: i32) -> Result<WorldData, Box<dyn std::error::Error>> {
    WorldFiles::open(data)?.load_static(cx, cy, radius)
}

impl WorldFiles {
    pub(crate) fn load_static(&self, cx: i32, cy: i32, radius: i32) -> Result<WorldData, Box<dyn std::error::Error>> {
        load_scene(self, cx, cy, radius, Backdrop::Cutout)
    }
}

enum Backdrop { None, Cutout, Full }

fn load_scene(files: &WorldFiles, cx: i32, cy: i32, radius: i32, backdrop: Backdrop) -> Result<WorldData, Box<dyn std::error::Error>> {
    let t0 = std::time::Instant::now();
    let NearBlock { mut ld, terrain, water, lands, shared, mut land_textures, max_palette, placed_list, placed, hidden, no_model } = load_near(files, CellRect::square(cx, cy, radius), true)?;
    let SkyrimFiles { assets: arch, index: ix } = &*files.session;
    let cells_with_land = terrain.len();
    let cell = 4096.0;

    // Grass, the way Skyrim grows it: each land texture lists its grasses (LTEX GNAM) with a
    // density and slope limits (GRAS). A jittered grid covers the loaded cells; at each point a
    // land texture is drawn by its blend weight there, then one of its grasses by chance.
    let t_grass = std::time::Instant::now();
    let grass = if files.flags() & space::NO_GRASS == 0 {
        grow_grass(&mut ld, ix, &lands, &shared, (cx, cy), radius)
    } else {
        for texture in &mut land_textures { texture.grass = 0.0; }
        "disabled by worldspace".into()
    };
    let grass = format!("{grass} in {:?}", t_grass.elapsed());

    // Water's flow maps (64x64 per cell, BGRA) packed north-up, and its normal maps.
    let n = (2 * radius + 1) as usize;
    let mut flow = vec![0u8; n * 64 * n * 64 * 4];
    for k in (0..flow.len()).step_by(4) {
        flow[k..k + 4].copy_from_slice(&[128, 128, 255, 0]);
    }
    let mut flow_cells = 0;
    for j in 0..n {
        for i in 0..n {
            let (x, y) = (cx - radius + i as i32, cy - radius + j as i32);
            let Some(b) = arch.read(&format!("textures\\water\\skyrim.esm\\flow.{x}.{y}.dds")).ok().flatten() else { continue };
            let Some(d) = dds::parse(&b).filter(|d| d.width == 64 && d.height == 64 && !d.format.compressed()) else { continue };
            let bgra = d.format == dds::Format::Bgra8;
            for py in 0..64 {
                for px in 0..64 {
                    let s = &d.levels[0][(py * 64 + px) * 4..(py * 64 + px) * 4 + 4];
                    let o = (((n - 1 - j) * 64 + py) * n * 64 + i * 64 + px) * 4;
                    flow[o..o + 4].copy_from_slice(&if bgra { [s[2], s[1], s[0], s[3]] } else { [s[0], s[1], s[2], s[3]] });
                }
            }
            flow_cells += 1;
        }
    }
    let water_look = WaterLook {
        flow: TexData { format: dds::Format::Rgba8, width: (n * 64) as u32, height: (n * 64) as u32, levels: vec![flow] },
        flow_origin: [(cx - radius) as f32 * cell, (cy - radius) as f32 * cell],
        flow_size: n as f32 * cell,
        still: ld.texture(Some("water\\defaultwater.dds")),
        flowing: ld.texture(Some("water\\riverflow.dds")),
    };

    let cloud_maps = (!matches!(backdrop, Backdrop::None)).then(|| {
        ["Horizon01", "Upper01", "Upper02", "Upper04"].map(|name| {
            let id = ld.texture_at(Some(&format!(r"sky\SkyrimClouds{name}.dds")), 1024);
            (id != 0).then_some(id)
        })
    });
    let t_lod = std::time::Instant::now();
    let lod = match backdrop {
        Backdrop::None => "none".into(),
        Backdrop::Cutout => distant(&mut ld, files, (cx, cy), Some(radius))?,
        Backdrop::Full => distant(&mut ld, files, (cx, cy), None)?,
    };
    let lod = format!("{lod} in {:?}", t_lod.elapsed());

    ld.parts.retain(|p| !p.instances.is_empty());

    let t_mat = std::time::Instant::now();
    let overrides = finish_materials(&mut ld, &mut land_textures);
    let overrides = format!("{overrides} in {:?}", t_mat.elapsed());
    let instances: usize = ld.parts.iter().map(|p| p.instances.len()).sum();
    let stats = format!(
        "{} cells ({cells_with_land} with terrain), {placed} objects placed ({hidden} hidden by enable state, {no_model} without a model), {} meshes, {} parts, {instances} instances, {} textures ({} missing), material overrides: {overrides}; {} water cells ({flow_cells} with flow), {} land textures (up to {max_palette} per quadrant); distant land: {lod}; grass: {grass}; loaded in {:?}",
        (2 * radius + 1).pow(2), ld.meshes.len(), ld.parts.len(), ld.textures.len(), ld.missing_tex, water.len(), land_textures.len(), t0.elapsed()
    );
    let snow_maps = ["projecteddiffuse", "projectednormal", "projectednoise", "projectednormaldetail"].map(|t| Some(ld.texture(Some(&format!(r"textures\effects\{t}.dds")))).filter(|&i| i != 0));
    Ok(WorldData { point_lights: vec![], interior_light: None, interior_instances: vec![], centre: (cx, cy), texture_keys: ld.texture_keys, water, placed: placed_list, parts: ld.parts, textures: ld.textures, land_textures, water_look, terrain, snow_maps, cloud_maps, stats })
}

fn finish_materials(ld: &mut Loader, land_textures: &mut [LandTexture]) -> String {
    // Material overrides: rank by covered area, load under the budget, fall back where it's short.
    for p in &ld.parts {
        if let Some(set) = p.pbr.set {
            let mut a = 0.0f64;
            for t in p.indices.chunks_exact(3) {
                let [x, y, z] = [t[0], t[1], t[2]].map(|i| Vec3::from(p.vertices[i as usize].pos));
                a += (y - x).cross(z - x).length() as f64 * 0.5;
            }
            let scale: f64 = p.instances.iter().map(|m| m.x_axis.truncate().length_squared() as f64).sum();
            ld.sets[set as usize].area += a * scale;
        }
        if let Some(l) = &p.land {
            // Each terrain vertex stands for one 128-unit square.
            let cell = (128.0 * UNIT_M as f64).powi(2);
            for w in &l.weights {
                for (k, &t) in l.palette.iter().enumerate() {
                    if let Some(set) = land_textures[t].pbr.set {
                        ld.sets[set as usize].area += w[k] as f64 / 255.0 * cell;
                    }
                }
            }
        }
    }
    let (fell, overrides) = ld.resolve_overrides();
    for p in ld.parts.iter_mut() {
        if p.pbr.set.is_some_and(|s| fell.contains(&s)) {
            p.pbr = Pbr::NONE;
        }
    }
    for l in land_textures.iter_mut() {
        if l.pbr.set.is_some_and(|s| fell.contains(&s)) {
            l.pbr = Pbr::NONE;
        }
    }
    overrides
}

// SAFETY: plain repr(C) floats and bytes, no padding (36 bytes).
unsafe impl bytemuck::Zeroable for Vertex {}
unsafe impl bytemuck::Pod for Vertex {}

/// Grass grid spacing, game units (about 0.29 m; Skyrim's own iMinGrassSize).
const GRASS_STEP: f32 = 20.0;

fn hash(x: i32, y: i32, k: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ k.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn grow_grass(ld: &mut Loader, ix: &esm::MergedIndex, lands: &HashMap<(i32, i32), esm::Land>, shared: &LandBlends, centre: (i32, i32), radius: i32) -> String {
    let c = game_to_render();
    let cell = 4096.0f32;
    let mut placed: HashMap<u32, Vec<Mat4>> = HashMap::new();
    let blend_at = |key: (i32, i32)| shared.get(&key).map(|(w, n)| w.iter().map(|&(t, a)| (t, a / n)).collect::<Vec<_>>()).unwrap_or_default();
    let steps = (cell / GRASS_STEP) as i32;
    for (&(x, y), land) in lands {
        if (x - centre.0).abs() > radius || (y - centre.1).abs() > radius {
            continue;
        }
        let h = |i: usize, j: usize| land.heights[j.min(32) * 33 + i.min(32)];
        for gj in 0..steps {
            for gi in 0..steps {
                let (kx, ky) = (x * steps + gi, y * steps + gj);
                let gx = x as f32 * cell + (gi as f32 + hash(kx, ky, 1)) * GRASS_STEP;
                let gy = y as f32 * cell + (gj as f32 + hash(kx, ky, 2)) * GRASS_STEP;
                // The land blend here: bilinear between the four surrounding vertices.
                let (fx, fy) = ((gx - x as f32 * cell) / 128.0, (gy - y as f32 * cell) / 128.0);
                let (i, j) = ((fx.floor() as i32).clamp(0, 31), (fy.floor() as i32).clamp(0, 31));
                let (tx, ty) = (fx - i as f32, fy - j as f32);
                let mut w: Vec<(u32, f32)> = Vec::new();
                for (di, dj, f) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
                    for (t, a) in blend_at((x * 32 + i + di, y * 32 + j + dj)) {
                        match w.iter_mut().find(|p| p.0 == t) {
                            Some(p) => p.1 += a * f,
                            None => w.push((t, a * f)),
                        }
                    }
                }
                let total: f32 = w.iter().map(|p| p.1).sum();
                let mut pick = hash(kx, ky, 3) * total;
                let Some(&(ltex, _)) = w.iter().find(|p| { pick -= p.1; pick <= 0.0 }) else { continue };
                let Some(list) = ix.ltex_grass().get(&ltex) else { continue };
                let gform = list[((hash(kx, ky, 4) * list.len() as f32) as usize).min(list.len() - 1)];
                let Some(gr) = ix.grass().get(&gform) else { continue };
                if hash(kx, ky, 5) * 100.0 >= gr.density as f32 {
                    continue;
                }
                let px = gx + (hash(kx, ky, 6) - 0.5) * gr.position_range;
                let py = gy + (hash(kx, ky, 7) - 0.5) * gr.position_range;
                // Jitter can carry the tuft into the neighbouring tile. Its source cell owns
                // the instance, while the halo supplies its actual ground elevation.
                let cell_x = (px / cell).floor() as i32;
                let cell_y = (py / cell).floor() as i32;
                let Some(target) = lands.get(&(cell_x, cell_y)) else { continue };
                let z = cell_height(&target.heights, px - cell_x as f32 * cell, py - cell_y as f32 * cell);
                // Slope from the height grid, in degrees.
                let (ii, jj) = ((fx.round() as usize).min(32), (fy.round() as usize).min(32));
                let n = Vec3::new(-(h(ii + 1, jj) - h(ii.saturating_sub(1), jj)) / 256.0, -(h(ii, jj + 1) - h(ii, jj.saturating_sub(1))) / 256.0, 1.0).normalize();
                let slope = n.z.acos().to_degrees();
                if slope < gr.min_slope as f32 || slope > gr.max_slope as f32 {
                    continue;
                }
                let scale = 1.0 + (hash(kx, ky, 8) * 2.0 - 1.0) * gr.height_range;
                let spin = Mat4::from_rotation_z(hash(kx, ky, 9) * std::f32::consts::TAU);
                // Fit to slope (GRAS flag 4): lean the grass's up axis onto the ground's normal.
                let tilt = if gr.flags & 4 != 0 { Mat4::from_quat(glam::Quat::from_rotation_arc(Vec3::Z, n)) } else { Mat4::IDENTITY };
                let m = c * Mat4::from_translation(Vec3::new(px, py, z)) * tilt * spin * Mat4::from_scale(Vec3::splat(scale));
                placed.entry(gform).or_default().push(m);
            }
        }
    }
    let mut count = 0;
    let mut kinds: Vec<u32> = placed.keys().copied().collect();
    kinds.sort();
    for g in &kinds {
        let model = ix.grass()[g].model.clone();
        let Some(ids) = ld.model(&model, false, true, false, None, 0) else { continue };
        let inst = &placed[g];
        count += inst.len();
        for id in ids {
            let p = &ld.parts[id];
            let mut surface = p.surface;
            surface.flags |= surf::GRASS | surf::FOLIAGE | surf::TWO_SIDED;
            let part = Part { lod_cells: Vec::new(), mesh_key: p.mesh_key.clone(), vertices: p.vertices.clone(), indices: p.indices.clone(), texture: p.texture, normal: p.normal, tangents: p.tangents.clone(), surface, alpha_test: p.alpha_test.or(Some(0.3)), two_sided: true, instances: inst.clone(), solid: false, water: false, land: None, pbr: p.pbr };
            ld.parts.push(part);
        }
    }
    format!("{count} tufts of {} kinds", kinds.len())
}

/// Native static architecture large enough to read from the next cell. Exclude pieces for
/// which the base game already supplies object LOD; those keep their own atlas and geometry.
fn substantial(dimensions: [f32; 3], scale: f32) -> bool {
    let mut span = dimensions.map(|v| v * scale.abs());
    let height = span[2];
    span.sort_by(|a, b| b.total_cmp(a));
    span[0] >= 512.0 && span[1] >= 256.0 && height >= 128.0
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SceneryKind { Building, Roadside, Rock, Plant }

fn scenery_kind(path: &str) -> Option<SceneryKind> {
    if path.contains("marker") || path.contains("glow") || path.contains("collpiece") || path.contains(r"\fx") { return None; }
    if path.starts_with(r"landscape\roads\") || path.starts_with(r"landscape\bridges\")
        || (path.starts_with(r"architecture\") && path.contains("fence")) {
        return Some(SceneryKind::Roadside);
    }
    if path.starts_with(r"architecture\") { return Some(SceneryKind::Building); }
    if path.starts_with(r"landscape\rocks\") || path.starts_with(r"landscape\tundra\rock")
        || path.starts_with(r"landscape\dirtcliffs\") { return Some(SceneryKind::Rock); }
    let scrub = path.starts_with(r"landscape\plants\") && ["shrub","scrub","thicket"].iter().any(|k| path.contains(k));
    let crop = path.strip_prefix(r"plants\flora").is_some_and(|name|
        ["cabbage","leek","wheat","potato","gourd"].iter().any(|k| name.starts_with(k)));
    (scrub || crop).then_some(SceneryKind::Plant)
}

/// Use authored positions for the lines and masses visible across a valley. Province-wide
/// instances of a shape share mesh and material buffers; the GPU submits only nearby batches.
fn settlement_landmarks(ld: &mut Loader, files: &WorldFiles, trees: &mut tree::Stands, loaded: impl Fn(i32, i32) -> bool) -> Result<(usize, usize, HashSet<(i32, i32)>), esm::EsmError> {
    let mut models: BTreeMap<u32, Vec<Mat4>> = BTreeMap::new();
    let candidates: HashMap<_,_> = files.index().scenery_without_lod().iter().filter_map(|(&id,&dims)| {
        let path = kiln_formats::norm_path(&files.index().models()[&id]);
        Some((id, (scenery_kind(&path)?,dims)))
    }).collect();
    let city_stand_ins: HashSet<u32> = files.index().models().iter().filter_map(|(&id, model)| {
        let path = kiln_formats::norm_path(model);
        (path.starts_with(r"architecture\") && path.ends_with("lod.nif")).then_some(id)
    }).collect();
    let mut districts = HashSet::new();
    let mut cells: Vec<_> = files.index().cells()
        .filter_map(|((w, x, y), _)| (w == files.world).then_some((x, y))).chain(files.persistent.keys().copied()).collect();
    cells.sort_unstable();
    cells.dedup();
    for (x, y) in cells {
        if loaded(x, y) { continue; }
        for r in files.references(CellRect::square(x, y, 0))? {
            if trees.observe(files, &r) { continue; }
            if city_stand_ins.contains(&r.base) && files.visible(&r) {
                districts.insert((x.div_euclid(4) * 4, y.div_euclid(4) * 4));
            }
            let Some(&(kind, dims)) = candidates.get(&r.base) else { continue };
            let wide = dims.into_iter().fold(0.0,f32::max) * r.scale.abs();
            let readable = match kind {
                SceneryKind::Building => substantial(dims,r.scale),
                SceneryKind::Rock => wide >= 300.0,
                SceneryKind::Roadside | SceneryKind::Plant => wide >= 64.0,
            };
            if readable && files.visible(&r) {
                models.entry(r.base).or_default().push(placement(&r));
            }
        }
    }
    let (mut landmarks, mut scenery) = (0,0);
    for (base, instances) in models {
        let (kind,_) = candidates[&base];
        let path = format!(r"meshes\{}", kiln_formats::norm_path(&files.index().models()[&base]));
        let Some(mesh) = ld.arch.read(&path).ok().flatten().and_then(|b| nif::parse(&b).ok()) else { continue };
        if kind == SceneryKind::Building { landmarks += instances.len(); } else { scenery += instances.len(); }
        let plant = kind == SceneryKind::Plant;
        let tree = files.index().base_tag().get(&base) == Some(b"TREE");
        let snow = files.index().dir_material().get(&base).and_then(|&(_, mato)| files.index().materials().get(&mato).and_then(|m| Snow::from_mato(&m.data)));
        for (si, sh) in mesh.shapes.iter().enumerate() {
            if sh.alpha_blend || sh.indices.is_empty() { continue; }
            let edge = if kind == SceneryKind::Building { 128 } else { 256 };
            let texture = ld.texture_at(sh.diffuse.as_deref(), edge);
            let n = sh.positions.len();
            let normal = if !plant && kind != SceneryKind::Building && sh.tangents.len() == n && !sh.mat.model_space_normals() {
                sh.normal_map.as_deref().map(|p| ld.texture_at(Some(p),128)).filter(|&i| i != 0)
            } else { None };
            let tangents = if normal.is_some() {
                (0..n).map(|i| pack_tangent(sh.normals[i], sh.tangents[i], sh.bitangents[i])).collect()
            } else { Vec::new() };
            let vertices = (0..n).map(|i| Vertex {
                pos: sh.positions[i], normal: sh.normals[i], uv: sh.uvs[i], color: sh.colors.get(i).copied().unwrap_or([255; 4])
            }).collect();
            let mut surface = Surface::placed(sh, plant, normal.is_some(), snow);
            surface.flags |= surf::DISTANT;
            if kind != SceneryKind::Building { surface.flags |= surf::SCENERY; }
            if tree { surface.flags |= surf::TREE_LOD_ROOT; }
            ld.parts.push(Part {
                mesh_key: Some((format!("{path}|distant"), si)), lod_cells: Vec::new(),
                vertices, indices: sh.indices.clone(), texture, normal, tangents, surface,
                pbr: Pbr::NONE, alpha_test: sh.alpha_test.map(|a| (f32::from(a) / 255.0).max(0.05)),
                two_sided: sh.two_sided || sh.alpha_test.is_some(), instances: instances.clone(), solid: false, water: false, land: None,
            });
        }
    }
    Ok((landmarks, scenery, districts))
}

/// How far distant land reaches from the starting cell (58.5 metres per cell).
const LOD_RADIUS: i32 = 96;

/// Distant land around the loaded block, from Skyrim's own LOD: blocks of 4 to 32 cells, finer
/// near the camera. Terrain comes from LAND heights (exact, so it meets the loaded terrain) with
/// the LOD terrain texture of its block. Objects (mountains, cliffs, large buildings) come from the
/// block's BTO mesh with the loaded area cut out. Cells with water get a water plane.
fn distant(ld: &mut Loader, active: &WorldFiles, centre: (i32, i32), cutout: Option<i32>) -> Result<String, esm::EsmError> {
    let files = active.lod_source();
    let ix = files.index();
    let own_lod = files.world == active.world;
    let grass = active.flags() & space::NO_GRASS == 0;
    let draw_water = active.flags() & space::NO_LOD_WATER == 0;
    let (cx, cy) = centre;
    let rect = cutout.map(|r| CellRect::square(cx, cy, r));
    let loaded = |x, y| rect.is_some_and(|r| r.contains((x, y))) && (own_lod || active.has_land((x, y)));
    // Leaves of a quadtree over 32-cell blocks: subdivide while the block is closer than its size.
    let mut leaves: Vec<(i32, i32, i32)> = Vec::new();
    let mut stack: Vec<(i32, i32, i32)> = Vec::new();
    let mut bounds = (cx - LOD_RADIUS, cx + LOD_RADIUS, cy - LOD_RADIUS, cy + LOD_RADIUS);
    if cutout.is_none() {
        // A walk can start at any edge. Include every authored LAND and its neighbouring LOD,
        // even if it is farther from the initial camera than the static screenshot horizon.
        for &(x, y) in files.landscape.cells.keys() {
            bounds = (bounds.0.min(x - 8), bounds.1.max(x + 8), bounds.2.min(y - 8), bounds.3.max(y + 8));
        }
    }
    let in_range = |x, y| x >= bounds.0 && x <= bounds.1 && y >= bounds.2 && y <= bounds.3;
    let first = |v: i32| v.div_euclid(32) * 32;
    let mut by = first(bounds.2);
    while by <= bounds.3 {
        let mut bx = first(bounds.0);
        while bx <= bounds.1 {
            stack.push((32, bx, by));
            bx += 32;
        }
        by += 32;
    }
    while let Some((l, x0, y0)) = stack.pop() {
        let dx = (x0 - cx).max(cx - (x0 + l - 1)).max(0);
        let dy = (y0 - cy).max(cy - (y0 + l - 1)).max(0);
        let d = dx.max(dy);
        if x0 > bounds.1 || x0 + l <= bounds.0 || y0 > bounds.3 || y0 + l <= bounds.2 || (y0..y0 + l).all(|y| (x0..x0 + l).all(|x| loaded(x, y))) {
            continue;
        }
        if l > 4 && d < l {
            let h = l / 2;
            stack.extend([(h, x0, y0), (h, x0 + h, y0), (h, x0, y0 + h), (h, x0 + h, y0 + h)]);
        } else {
            leaves.push((l, x0, y0));
        }
    }
    // One parallel decode supplies ground heights, painted materials and vegetation roots.
    let tiles = surface::Tiles::load(ld, ix);
    let mut cells: Vec<_> = leaves.iter().flat_map(|&(l, x0, y0)| (0..l * l).map(move |k| (x0 + k % l, y0 + k / l, l)))
        .filter(|&(x, y, _)| !loaded(x, y) && in_range(x, y) && files.has_land((x, y))).collect();
    if let Some(radius) = cutout {
        for y in cy - radius..=cy + radius {
            for x in cx - radius..=cx + radius {
                if loaded(x, y) && files.has_land((x, y)) { cells.push((x, y, 0)); }
            }
        }
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
    let decoded = std::thread::scope(|sc| {
        let tiles = &tiles;
        let chunks: Vec<_> = cells.chunks(cells.len().div_ceil(threads).max(1)).map(|ch| {
            sc.spawn(move || ch.iter().filter_map(|&(x, y, l)| {
                let land = files.landscape.land(ix, (x, y)).ok()??;
                let plants = if grass { vegetation::sample(files, (x, y), &land, l.clamp(1, 8) as usize) } else { Vec::new() };
                let paint = (l > 0).then(|| tiles.cell(&land, surface::steps(l)));
                Some(((x, y), land.heights, paint, plants))
            }).collect::<Vec<_>>())
        }).collect();
        chunks.into_iter().flat_map(|h| h.join().expect("distant LAND worker")).collect::<Vec<_>>()
    });
    let (mut heights, mut paints, mut plants) = (HashMap::new(), HashMap::new(), Vec::new());
    for (cell, h, paint, clumps) in decoded {
        plants.extend(clumps);
        if let Some(paint) = paint {
            heights.insert(cell, h);
            paints.insert(cell, paint);
        }
    }
    let clumps = vegetation::append(ld, ix, plants);

    let c = game_to_render();
    let cell = 4096.0f32;
    let (mut tris, mut objects, mut water_cells) = (0usize, 0usize, 0usize);
    for &(l, x0, y0) in &leaves {
        // Terrain: a grid per cell at a stride that grows with the block, plus skirts that hide
        // the cracks where it meets finer terrain.
        // The block's LOD texture, or the nearest coarser level's where the install has none.
        let (mut tl, mut tx0, mut ty0) = (l, x0, y0);
        while tl < 32 && !ld.arch.contains(&format!("textures\\terrain\\tamriel\\tamriel.{tl}.{tx0}.{ty0}.dds")).map_err(|e| esm::EsmError(e.to_string()))? {
            tl *= 2;
            (tx0, ty0) = (x0.div_euclid(tl) * tl, y0.div_euclid(tl) * tl);
        }
        let texture = ld.texture(Some(&format!("terrain\\tamriel\\tamriel.{tl}.{tx0}.{ty0}.dds")));
        // Its model-space normal map (green up) carries relief finer than the LOD mesh.
        let normal = Some(ld.texture(Some(&format!("terrain\\tamriel\\tamriel.{tl}.{tx0}.{ty0}_n.dds")))).filter(|&n| n != 0);
        let stride = (l as usize).min(8);
        let n = 32 / stride + 1;
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        let span = tl as f32 * cell;
        for cyy in y0..y0 + l {
            for cxx in x0..x0 + l {
                let Some(h) = heights.get(&(cxx, cyy)) else { continue };
                let hat = |i: usize, j: usize| h[j.min(32) * 33 + i.min(32)];
                let (ox, oy) = (cxx as f32 * cell, cyy as f32 * cell);
                let vert = |i: usize, j: usize, drop: f32| {
                    let (gx, gy) = (ox + i as f32 * 128.0, oy + j as f32 * 128.0);
                    let s = stride.min(16);
                    let (il, ir, jl, jr) = (i.saturating_sub(s), (i + s).min(32), j.saturating_sub(s), (j + s).min(32));
                    let dzdx = (hat(ir, j) - hat(il, j)) / ((ir - il).max(1) as f32 * 128.0);
                    let dzdy = (hat(i, jr) - hat(i, jl)) / ((jr - jl).max(1) as f32 * 128.0);
                    let gn = Vec3::new(-dzdx, -dzdy, 1.0).normalize();
                    let rp = c.transform_point3(Vec3::new(gx, gy, hat(i, j) - drop));
                    let uv = [(gx - tx0 as f32 * cell) / span, 1.0 - (gy - ty0 as f32 * cell) / span];
                    Vertex { pos: rp.into(), normal: [gn.x, gn.z, -gn.y], uv, color: [255; 4] }
                };
                let base = vertices.len() as u32;
                for j in 0..n {
                    for i in 0..n {
                        vertices.push(vert(i * stride, j * stride, 0.0));
                    }
                }
                for j in 0..n as u32 - 1 {
                    for i in 0..n as u32 - 1 {
                        let a = base + j * n as u32 + i;
                        let nn = n as u32;
                        indices.extend_from_slice(&[a, a + 1, a + nn + 1, a, a + nn + 1, a + nn]);
                    }
                }
                // Skirts along the four edges.
                let drop = stride as f32 * 128.0 * 0.35 + 64.0;
                let edges: [Vec<(usize, usize)>; 4] = [
                    (0..n).map(|i| (i, 0)).collect(),
                    (0..n).map(|i| (n - 1, i)).collect(),
                    (0..n).map(|i| (n - 1 - i, n - 1)).collect(),
                    (0..n).map(|i| (0, n - 1 - i)).collect(),
                ];
                for e in &edges {
                    let top = vertices.len() as u32;
                    for &(i, j) in e {
                        vertices.push(vert(i * stride, j * stride, 0.0));
                        vertices.push(vert(i * stride, j * stride, drop));
                    }
                    for k in 0..e.len() as u32 - 1 {
                        let a = top + 2 * k;
                        indices.extend_from_slice(&[a, a + 2, a + 1, a + 1, a + 2, a + 3]);
                    }
                }
            }
        }
        if !indices.is_empty() && texture != 0 {
            tris += indices.len() / 3;
            let pbr = tiles.block(ld, &paints, l, x0, y0);
            let flags = surf::DISTANT | surf::LAND_PAINT | if normal.is_some() { surf::NORMAL_MAP } else { 0 };
            let surface = Surface { rough: 0.9, f0: 0.03, flags, ..Surface::PLAIN };
            ld.parts.push(Part { lod_cells: Vec::new(), mesh_key: None, vertices, indices, texture, normal, tangents: Vec::new(), surface, alpha_test: None, two_sided: false, instances: vec![Mat4::IDENTITY], solid: false, water: false, land: None, pbr });
        }

        // Water: one plane per wet cell, merged per block.
        let mut wv: Vec<Vertex> = Vec::new();
        let mut wi: Vec<u32> = Vec::new();
        for cyy in y0..y0 + l {
            for cxx in x0..x0 + l {
                if !draw_water || loaded(cxx, cyy) || !in_range(cxx, cyy) {
                    continue;
                }
                let Some(h) = files.cell_water((cxx, cyy)) else { continue };
                // The world's default water lies under most land: skip cells where it can't show.
                if heights.get(&(cxx, cyy)).is_some_and(|t| t.iter().all(|&z| z > h)) {
                    continue;
                }
                let (wx0, wx1) = (cxx as f32 * cell * UNIT_M, (cxx + 1) as f32 * cell * UNIT_M);
                let (wz0, wz1) = (-(cyy + 1) as f32 * cell * UNIT_M, -(cyy as f32) * cell * UNIT_M);
                let wy = h * UNIT_M;
                let b = wv.len() as u32;
                let nrm = [0.0, 1.0, 0.0];
                for (x, z) in [(wx0, wz0), (wx1, wz0), (wx1, wz1), (wx0, wz1)] {
                    wv.push(Vertex { pos: [x, wy, z], normal: nrm, uv: [0.0, 0.0], color: [255; 4] });
                }
                wi.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
                water_cells += 1;
            }
        }
        if !wi.is_empty() {
            let surface = Surface { flags: surf::WATER | surf::TWO_SIDED | surf::DISTANT, ..Surface::PLAIN };
            ld.parts.push(Part { lod_cells: Vec::new(), mesh_key: None, vertices: wv, indices: wi, texture: 0, normal: None, tangents: Vec::new(), surface, alpha_test: None, two_sided: true, instances: vec![Mat4::IDENTITY], solid: false, water: true, land: None, pbr: Pbr::NONE });
        }
    }
    let first4 = |v: i32| v.div_euclid(4) * 4;
    let mut tree_refs = Vec::new();
    let mut by = first4(bounds.2);
    while by <= bounds.3 {
        let mut bx = first4(bounds.0);
        while bx <= bounds.1 {
            let btt = format!("meshes\\terrain\\tamriel\\trees\\tamriel.4.{bx}.{by}.btt");
            if let Some(refs) = ld.arch.read(&btt).ok().flatten().and_then(|b| lod::tree_refs(&b).ok()) { tree_refs.extend(refs); }
            bx += 4;
        }
        by += 4;
    }
    let mut stands = tree::Stands::new(&tree_refs, ix);
    let (landmarks, scenery, districts) = settlement_landmarks(ld, files, &mut stands, loaded)?;
    let matched_trees = stands.upload(ld, files);
    let mut districts = districts;
    districts.extend(files.city.blocks.keys().copied());
    // The parent BTO yields to resident child cells. The extra approach geometry
    // replaces that BTO only while the player is in the parent worldspace.
    if own_lod { files.city.place(ld, files); }
    let mut object_blocks = leaves.clone();
    while let Some((l, x0, y0)) = object_blocks.pop() {
        if l > 4 && districts.iter().any(|&(x, y)| (x0..x0 + l).contains(&x) && (y0..y0 + l).contains(&y)) {
            let half = l / 2;
            object_blocks.extend([(half, x0, y0), (half, x0 + half, y0), (half, x0, y0 + half), (half, x0 + half, y0 + half)]);
            continue;
        }
        // Objects: the block's BTO, minus whatever stands inside the loaded cells.
        let bto = format!("meshes\\terrain\\tamriel\\objects\\tamriel.{l}.{x0}.{y0}.bto");
        if let Some(mesh) = ld.arch.read(&bto).ok().flatten().and_then(|b| nif::parse(&b).ok()) {
            for (si, sh) in mesh.shapes.iter().enumerate() {
                let split = files.city.blocks.get(&(x0, y0)).filter(|_| own_lod && l == 4).and_then(|b| b.get(&si));
                let (mut keep, mut lod_cells) = (Vec::new(), Vec::new());
                if l == 4 && !sh.segments.is_empty() && sh.segments.len() <= 16 {
                    for (slot, indices) in sh.segments.iter().enumerate() {
                        let owner = (x0 + slot as i32 / 4, y0 + slot as i32 % 4);
                        if indices.is_empty() || loaded(owner.0, owner.1) { continue; }
                        let first = keep.len();
                        if let Some(split) = split {
                            for start in indices.clone().step_by(3) {
                                if !split.contains_key(&start) { keep.extend_from_slice(&sh.indices[start..start + 3]); }
                            }
                        } else { keep.extend_from_slice(&sh.indices[indices.clone()]); }
                        if keep.len() > first { lod_cells.push((first..keep.len(), owner)); }
                    }
                } else if cutout.is_none() {
                    keep = sh.indices.clone();
                } else {
                    // Coarser aggregate BTOs have no per-cell segments.
                    keep.extend(sh.indices.chunks_exact(3).filter(|t| {
                        let (mx, my) = t.iter().fold((0.0, 0.0), |a, &i| (a.0 + sh.positions[i as usize][0] / 3.0, a.1 + sh.positions[i as usize][1] / 3.0));
                        !loaded((mx / cell).floor() as i32, (my / cell).floor() as i32)
                    }).flatten().copied());
                }
                if let Some(split) = split {
                    objects += split.len();
                    city::add_proxy_parts(ld, sh, split, c);
                }
                if keep.is_empty() {
                    continue;
                }
                objects += keep.len() / 3;
                let texture = ld.texture(sh.diffuse.as_deref());
                let nv = sh.positions.len();
                let has_frame = sh.tangents.len() == nv;
                let normal = if has_frame { sh.normal_map.as_deref().map(|p| ld.texture(Some(p))).filter(|&i| i != 0) } else { None };
                let tangents = if has_frame { (0..nv).map(|i| pack_tangent(sh.normals[i], sh.tangents[i], sh.bitangents[i])).collect() } else { Vec::new() };
                let vertices = (0..nv).map(|i| Vertex { pos: sh.positions[i], normal: sh.normals[i], uv: sh.uvs[i], color: sh.colors.get(i).copied().unwrap_or([255; 4]) }).collect();
                let mut surface = Surface::from_nif(sh, false, normal.is_some());
                surface.emissive = [0.0; 3];
                surface.flags |= surf::DISTANT;
                let name = sh.name.to_ascii_lowercase();
                if name.starts_with("objsnow") {
                    surface.snow = Some(Snow::lod(name.contains("hd")));
                }
                ld.parts.push(Part { lod_cells, mesh_key: None, vertices, indices: keep, texture, normal, tangents, surface, alpha_test: None, two_sided: false, instances: vec![c], solid: false, water: false, land: None, pbr: Pbr::NONE });
            }
        }
    }
    // The sea: the worldspace's default water as one plane past everything, as the game draws it.
    // Land hides it wherever land stands higher.
    if let Some(h) = files.default_water().filter(|_| draw_water) {
        let sea_radius = (cx - bounds.0).max(bounds.1 - cx).max(cy - bounds.2).max(bounds.3 - cy) + 64;
        let half = sea_radius as f32 * cell * UNIT_M;
        let (mx, mz) = ((cx as f32 + 0.5) * cell * UNIT_M, -(cy as f32 + 0.5) * cell * UNIT_M);
        let y = h * UNIT_M;
        let nrm = [0.0, 1.0, 0.0];
        let vertices = [(-half, -half), (half, -half), (half, half), (-half, half)].iter().map(|&(dx, dz)| Vertex { pos: [mx + dx, y, mz + dz], normal: nrm, uv: [0.0, 0.0], color: [255; 4] }).collect();
        let surface = Surface { flags: surf::WATER | surf::TWO_SIDED | surf::DISTANT, ..Surface::PLAIN };
        ld.parts.push(Part { lod_cells: Vec::new(), mesh_key: None, vertices, indices: vec![0, 1, 2, 0, 2, 3], texture: 0, normal: None, tangents: Vec::new(), surface, alpha_test: None, two_sided: true, instances: vec![Mat4::IDENTITY], solid: false, water: true, land: None, pbr: Pbr::NONE });
    }

    // Trees: Skyrim's billboard LOD, from every 4-cell block in range, minus the loaded cells.
    let types = ld.arch.read("meshes\\terrain\\tamriel\\trees\\tamriel.lst").ok().flatten().and_then(|b| lod::tree_types(&b).ok()).unwrap_or_default();
    let atlas = ld.texture(Some("terrain\\tamriel\\trees\\tamrieltreelod.dds"));
    let mut tree_patches: BTreeMap<(i32, i32, bool), (Vec<Vertex>, Vec<u32>)> = BTreeMap::new();
    for t in tree_refs {
        let (tx, ty) = ((t.pos[0] / cell).floor() as i32, (t.pos[1] / cell).floor() as i32);
        if loaded(tx, ty) || !in_range(tx, ty) || stands.hidden.contains(&t.form) {
            continue;
        }
        let Some(kind) = types.iter().find(|k| k.index == t.kind) else { continue };
        let base: [f32; 3] = c.transform_point3(Vec3::from(t.pos)).into();
        let (w, h) = (kind.width * t.scale * UNIT_M * 0.5, kind.height * t.scale * UNIT_M);
        let [u0, v0, u1, v1] = kind.uv;
        // One profile per species. Preserve left/right variation from the BTT rotation.
        let (u0, u1) = if t.rot.cos() < 0.0 { (u1, u0) } else { (u0, u1) };
        let patch = if cutout.is_none() { (tx.div_euclid(16), ty.div_euclid(16)) } else { (0, 0) };
        let (tv, ti) = tree_patches.entry((patch.0, patch.1, matched_trees.contains(&t.form))).or_default();
        let b = tv.len() as u32;
        for (ox, oy, u, v) in [(-w, 0.0, u0, v1), (w, 0.0, u1, v1), (w, h, u1, v0), (-w, h, u0, v0)] {
            tv.push(Vertex { pos: base, normal: [ox, oy, 0.0], uv: [u, v], color: [255; 4] });
        }
        ti.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    let native_stands = matched_trees.len();
    let trees = tree_patches.values().map(|(_, indices)| indices.len() / 6).sum::<usize>();
    if atlas != 0 {
        for ((_,_,matched), (tv, ti)) in tree_patches {
            let stand = if matched { surf::TREE_STAND } else { 0 };
            let surface = Surface { rough: 0.9, f0: 0.03, flags: stand | surf::BILLBOARD | surf::FOLIAGE | surf::TWO_SIDED | surf::DISTANT, ..Surface::PLAIN };
            ld.parts.push(Part { lod_cells: Vec::new(), mesh_key: None, vertices: tv, indices: ti, texture: atlas, normal: None, tangents: Vec::new(), surface, alpha_test: Some(0.5), two_sided: true, instances: vec![Mat4::IDENTITY], solid: false, water: false, land: None, pbr: Pbr::NONE });
        }
    }
    let paint_bytes: usize = ld.texture_keys.iter().zip(&ld.textures)
        .filter(|(key, _)| key.starts_with("land:middle-"))
        .map(|(_, tex)| tex.levels.iter().map(Vec::len).sum::<usize>()).sum();
    Ok(format!("{} blocks, {} cells, {tris} terrain and {objects} object triangles, {} MiB LAND paint, {landmarks} supplemental landmark placements, {scenery} middle-distance statics, {trees} tree cards ({native_stands} with native middle meshes), {clumps} middle-distance vegetation groups, {water_cells} water cells", leaves.len(), heights.len(), paint_bytes >> 20))
}

/// Skyrim exterior cell containing a render-space point (metres, +Z south).
pub fn terrain_cell(x: f32, z: f32) -> (i32, i32) {
    ((x / UNIT_M / 4096.0).floor() as i32, (-z / UNIT_M / 4096.0).floor() as i32)
}

/// Terrain height at a render-space point, matching the drawn triangles exactly.
pub fn terrain_height(terrain: &HashMap<(i32, i32), Vec<f32>>, x: f32, z: f32) -> Option<f32> {
    let (gx, gy) = (x / UNIT_M, -z / UNIT_M);
    let (cx, cy) = terrain_cell(x, z);
    let h = terrain.get(&(cx, cy))?;
    Some(cell_height(h, gx - cx as f32 * 4096.0, gy - cy as f32 * 4096.0))
}

// X/Y within the cell in source game units. Returned height uses the grid's own units.
fn cell_height(h: &[f32], x: f32, y: f32) -> f32 {
    let (fi, fj) = (x / 128.0, y / 128.0);
    let (i, j) = ((fi.floor() as usize).min(31), (fj.floor() as usize).min(31));
    let (fx, fy) = (fi - i as f32, fj - j as f32);
    let at = |i: usize, j: usize| h[j * 33 + i];
    let (h00, h10, h01, h11) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
    // Each quad is split along its (i, j) -> (i+1, j+1) diagonal, as the mesh is.
    if fx >= fy { h00 + fx * (h10 - h00) + fy * (h11 - h10) } else { h00 + fy * (h01 - h00) + fx * (h11 - h01) }
}

#[cfg(test)]
mod streaming_tests {
    #[test]
    fn readers_share_one_snapshot_until_the_session_exits() {
        use crate::test_install::{group, record, Profile};
        let install = Profile::new();
        let data = install.0.join("Data");
        install.plugin("Skyrim.esm", 1, &[], &[]);
        let first = SkyrimFiles::open(&data).unwrap();
        let old = Arc::downgrade(&first);
        let edited = group(u32::from_le_bytes(*b"KYWD"), 0, &record(b"KYWD", 0, 0x800, &[]));
        install.plugin("Skyrim.esm", 1, &[], &edited);
        let second = SkyrimFiles::open(&data.join(".")).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(second.index.get(0x800).is_none());
        drop((first, second));
        assert!(old.upgrade().is_none());
        assert!(SkyrimFiles::open(&data).unwrap().index.get(0x800).is_some());
    }

    use super::*;

    #[test]
    fn native_specular_mask_is_for_opaque_placed_statics() {
        let mut shape = nif::Shape::default();
        shape.mat.flags1 = 1;
        shape.mat.specular_strength = 1.0;
        shape.normal_map = Some("rock_n.dds".into());
        let masked = |s: &nif::Shape| Surface::placed(s, false, true, None).native_specular_mask;
        assert!(masked(&shape));
        assert!(!Surface::from_nif(&shape, false, true).native_specular_mask); // actor import
        assert!(!Surface::placed(&shape, true, true, None).native_specular_mask);
        assert!(!Surface::placed(&shape, false, false, None).native_specular_mask);
        assert!(!Surface::placed(&shape, false, true, Some(Snow::lod(false))).native_specular_mask);
        shape.alpha_test = Some(128);
        assert!(!masked(&shape));
        shape.alpha_test = None;
        shape.skin = Some(nif::Skin::default());
        assert!(!masked(&shape));
    }

    #[test]
    #[ignore = "checks the installed Whiterun exterior and object LOD"]
    fn whiterun_backdrop_preserves_city_placements_from_a_distant_start() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let scene = files.load_start(-53, 19, 0).unwrap();
        let far = |p: &&Part| p.surface.flags & surf::DISTANT != 0;
        // Gate, bridge, farm fence, crop, outcrop, road and shrub must survive a start far across Skyrim.
        for (cell, form, edge) in [
            ((4, -2), 0x069822, 128), ((4, -2), 0x069823, 128), ((6, 0), 0x05d2bc, 128),
            ((7, -3), 0x0a8953, 256), ((5, -4), 0x06eb0d, 256), ((6, -5), 0x03acd9, 256),
            ((6, -4), 0x03ab29, 256), ((7, -5), 0x0d9a07, 256),
        ] {
            let refs = files.references(CellRect::square(cell.0, cell.1, 0)).unwrap();
            let r = refs.iter().find(|r| r.form == form).expect("native Whiterun placement");
            let path = format!(r"meshes\{}|distant", kiln_formats::norm_path(&files.index().models()[&r.base]));
            let mut matched = HashSet::new();
            for part in scene.parts.iter().filter(far) {
                let Some((mesh, shape)) = &part.mesh_key else { continue };
                if *mesh != path { continue; }
                for m in &part.instances {
                    if *m != placement(r) { continue; }
                    assert!(matched.insert(*shape), "duplicate shape on {form:06x}");
                    assert!(!part.solid && !part.water);
                    let tex = &scene.textures[part.texture];
                    assert!(part.texture != 0 && tex.width.max(tex.height) <= edge);
                }
            }
            assert!(!matched.is_empty(), "missing landmark {form:06x}");
        }
        // The Plains District's BTO stands across cell boundaries. Sampling triangle positions
        // to choose the near owner would punch holes in this part before its actual cell arrives.
        let owner = (5, -2);
        let mut overhangs = 0;
        for part in scene.parts.iter().filter(far) {
            for (indices, cell) in &part.lod_cells {
                if *cell != owner { continue; }
                for tri in part.indices[indices.clone()].chunks_exact(3) {
                    let p = tri.iter().map(|&i| Vec3::from(part.vertices[i as usize].pos)).sum::<Vec3>() / 3.0;
                    if ((p.x / 4096.).floor() as i32, (p.y / 4096.).floor() as i32) != owner { overhangs += 1; }
                }
            }
        }
        assert!(overhangs > 0, "lost the Whiterun BTO owner on a walk from the west");
    }

    #[test]
    #[ignore = "audits reference ownership in the installed Skyrim load order"]
    fn tamriel_reference_ownership() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let cells: HashSet<_> = files.index().cells()
            .filter_map(|((w, x, y), _)| (w == files.world).then_some((x, y))).chain(files.persistent.keys().copied()).collect();
        let mut seen = HashSet::new();
        for (x, y) in cells {
            for r in files.references(CellRect::square(x, y, 0)).unwrap() {
                assert!(seen.insert(r.form), "reference {:08x} repeated in ({x},{y})", r.form);
            }
        }
        assert!(files.persistent_ids.is_subset(&seen));
        let mut tiled = HashSet::new();
        for (cx, cy) in [(5, -11), (5, -8), (8, -11), (8, -8)] {
            let block: HashSet<_> = files.references(CellRect::square(cx, cy, 1)).unwrap().into_iter().map(|r| r.form).collect();
            let mut singles = HashSet::new();
            for y in cy-1..=cy+1 {
                for x in cx-1..=cx+1 {
                    singles.extend(files.references(CellRect::square(x, y, 0)).unwrap().into_iter().map(|r| r.form));
                }
            }
            assert_eq!(block, singles);
            assert!(tiled.is_disjoint(&block));
            tiled.extend(block);
        }
        println!("{} distinct exterior refs, {} persistent; {} on the four road tiles", seen.len(), files.persistent_ids.len(), tiled.len());
    }
}

//! Plugin files (.esm/.esp/.esl), Skyrim layout: records, groups, subrecords.
//! Plus an index of what the engine needs: base-object models, worldspaces, exterior cells,
//! references, terrain.

pub mod actor;
pub mod condition;
pub mod interior;
pub mod lights;
pub mod loot;
pub mod quest;
pub mod resident;
pub mod script;
pub mod sound;
pub mod strings;
mod merged_records;
pub use merged_records::{MergedIndex, MergedRecord};
mod merged;
pub use merged::MergedCell;

use crate::bin::{latin1, Cur};
use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::path::Path;

pub const REC_DELETED: u32 = 0x20;
pub const REC_PERSISTENT: u32 = 0x400;
pub const REC_DISABLED: u32 = 0x800;
pub const REC_IGNORED: u32 = 0x1000;
pub const REC_COMPRESSED: u32 = 0x4_0000;

pub const G_TOP: i32 = 0;
pub const G_WORLD_CHILDREN: i32 = 1;
pub const G_EXT_BLOCK: i32 = 4;
pub const G_EXT_SUBBLOCK: i32 = 5;
pub const G_CELL_CHILDREN: i32 = 6;

#[derive(Clone, Copy, Debug)]
pub struct RecHeader {
    pub tag: [u8; 4],
    pub size: u32,
    pub flags: u32,
    pub form: u32,
    pub offset: usize,
}
impl RecHeader {
    pub fn data_start(&self) -> usize {
        self.offset + 24
    }
    pub fn end(&self) -> usize {
        self.offset + 24 + self.size as usize
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Item {
    Group { label: [u8; 4], kind: i32, start: usize, end: usize },
    Record(RecHeader),
}

#[derive(Debug)]
pub struct EsmError(pub String);
impl std::fmt::Display for EsmError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for EsmError {}
fn err<T>(m: String) -> Result<T, EsmError> {
    Err(EsmError(m))
}

pub struct Plugin {
    pub name: String,
    pub data: Vec<u8>,
}

impl Plugin {
    pub fn open(path: &Path) -> io::Result<Plugin> {
        Ok(Plugin { name: path.file_name().unwrap_or_default().to_string_lossy().to_string(), data: std::fs::read(path)? })
    }

    pub fn item_at(&self, off: usize) -> Result<Item, EsmError> {
        let mut c = Cur::at(&self.data, off);
        let tag = c.tag().map_err(|e| EsmError(e.to_string()))?;
        let size = c.u32().map_err(|e| EsmError(e.to_string()))?;
        if &tag == b"GRUP" {
            let label = c.tag().map_err(|e| EsmError(e.to_string()))?;
            let kind = c.i32().map_err(|e| EsmError(e.to_string()))?;
            if size < 24 {
                return err(format!("group at {off} has size {size}"));
            }
            Ok(Item::Group { label, kind, start: off + 24, end: off + size as usize })
        } else {
            let flags = c.u32().map_err(|e| EsmError(e.to_string()))?;
            let form = c.u32().map_err(|e| EsmError(e.to_string()))?;
            Ok(Item::Record(RecHeader { tag, size, flags, form, offset: off }))
        }
    }

    /// Visits every item between start and end, recursing into groups when `f` returns true.
    /// Checks that every size adds up exactly; that check is the format test.
    pub fn walk(&self, start: usize, end: usize, f: &mut dyn FnMut(&Item) -> bool) -> Result<(), EsmError> {
        let mut p = start;
        while p < end {
            let it = self.item_at(p)?;
            let next = match it {
                Item::Group { start, end: gend, .. } => {
                    if gend > end {
                        return err(format!("group at {p} ends at {gend}, past its parent's end {end}"));
                    }
                    if f(&it) {
                        self.walk(start, gend, f)?;
                    }
                    gend
                }
                Item::Record(h) => {
                    if h.end() > end {
                        return err(format!("record {:?} at {p} runs past its group", latin1(&h.tag)));
                    }
                    f(&it);
                    h.end()
                }
            };
            p = next;
        }
        if p != end {
            return err(format!("items overran their group: ended at {p}, expected {end}"));
        }
        Ok(())
    }

    pub fn record_data(&self, h: &RecHeader) -> Result<Cow<'_, [u8]>, EsmError> {
        decode_record(h.flags, &self.data[h.data_start()..h.end()], format_args!("record {:08x}", h.form))
    }
}

fn decode_record<'a>(flags: u32, raw: &'a [u8], record: impl std::fmt::Display) -> Result<Cow<'a, [u8]>, EsmError> {
    if flags & REC_COMPRESSED == 0 {
        return Ok(Cow::Borrowed(raw));
    }
    if raw.len() < 4 {
        return err("compressed record too short".into());
    }
    let n = u32::from_le_bytes(raw[..4].try_into().unwrap()) as usize;
    let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&raw[4..], n)
        .map_err(|e| EsmError(format!("zlib: {:?}", e.status)))?;
    if out.len() != n {
        return err(format!("{record}: inflated {} bytes, expected {n}", out.len()));
    }
    Ok(Cow::Owned(out))
}

/// Subrecords of a record's data, with XXXX extended sizes applied.
pub fn subrecords(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut c = Cur::new(data);
    let mut ext: Option<usize> = None;
    while c.left() >= 6 {
        let (Ok(tag), Ok(n)) = (c.tag(), c.u16()) else { break };
        let n = ext.take().unwrap_or(n as usize);
        let Ok(body) = c.bytes(n) else { break };
        if &tag == b"XXXX" && body.len() >= 4 {
            ext = Some(u32::from_le_bytes(body[..4].try_into().unwrap()) as usize);
            continue;
        }
        out.push((tag, body));
    }
    out
}

fn sub<'a>(subs: &'a [([u8; 4], &'a [u8])], tag: &[u8; 4]) -> Option<&'a [u8]> {
    subs.iter().find(|(t, _)| t == tag).map(|(_, b)| *b)
}
fn u32_of(b: &[u8]) -> Option<u32> {
    b.get(..4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}
fn f32_of(b: &[u8], i: usize) -> f32 {
    b.get(i * 4..i * 4 + 4).map(|s| f32::from_le_bytes(s.try_into().unwrap())).unwrap_or(0.0)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CellLoc {
    pub form: u32,
    pub flags: u32,
    pub rec: usize,
    pub children: Option<(usize, usize)>,
    pub location: u32,
    /// Cell water height in game units: XCLW if the cell has water, else None (the world default applies).
    pub water: Option<f32>,
    pub has_water: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    pub form: u32,
    pub base: u32,
    pub flags: u32,
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub scale: f32,
    pub enable_parent: u32,
    pub parent_inverted: bool,
    /// Destination door and arrival transform in the destination cell.
    pub teleport: Option<interior::Teleport>,
    /// Number of objects represented by this placement (XCNT).
    pub count: u32,
}

impl Reference {
    fn read(id: u32, h: &RecHeader, subs: &[([u8; 4], &[u8])],
        resolve: impl Fn(u32) -> Result<u32, EsmError>,
    ) -> Result<Self, EsmError> {
        let base = sub(subs, b"NAME").and_then(u32_of).unwrap_or(0);
        let dt = sub(subs, b"DATA").unwrap_or(&[]);
        let scale = sub(subs, b"XSCL").map(|b| f32_of(b, 0)).unwrap_or(1.0);
        let (enable_parent, parent_inverted) = sub(subs, b"XESP").map(|b| (u32_of(b).unwrap_or(0), b.get(4).is_some_and(|f| f & 1 != 0))).unwrap_or((0, false));
        let mut teleport = sub(subs, b"XTEL").map(interior::Teleport::read).transpose()?;
        if let Some(t) = &mut teleport { t.door = resolve(t.door)?; }
        let count = sub(subs, b"XCNT").and_then(u32_of).map(|n| (n as i32).max(1) as u32).unwrap_or(1);
        Ok(Self {
            form: id, base: resolve(base)?, flags: h.flags,
            pos: [f32_of(dt, 0), f32_of(dt, 1), f32_of(dt, 2)],
            rot: [f32_of(dt, 3), f32_of(dt, 4), f32_of(dt, 5)],
            scale, enable_parent: resolve(enable_parent)?, parent_inverted, teleport, count,
        })
    }
}

#[derive(Debug, PartialEq)]
pub struct Land {
    /// 33x33 heights in game units, row-major from the south-west corner.
    pub heights: Vec<f32>,
    /// 33x33 RGB vertex colours.
    pub colors: Vec<[u8; 3]>,
    /// Base land texture per quadrant (0 SW, 1 SE, 2 NW, 3 NE); 0 = default.
    pub base_tex: [u32; 4],
    /// Additional layers (ATXT + VTXT), in record order.
    pub layers: Vec<LandLayer>,
}

/// One painted texture layer of a LAND quadrant.
#[derive(Clone, Debug, PartialEq)]
pub struct LandLayer {
    pub quadrant: u8,
    /// Draw order within the quadrant: higher layers go over lower ones.
    pub layer: u16,
    /// LTEX form id.
    pub ltex: u32,
    /// Opacity on the quadrant's 17x17 vertex grid, row-major from its south-west corner.
    pub opacity: Vec<f32>,
}

/// A grass type (GRAS): its mesh and how it scatters.
#[derive(Clone, Debug, PartialEq)]
pub struct Grass {
    pub model: String,
    /// 0..100.
    pub density: u8,
    /// Slope limits in degrees.
    pub min_slope: u8,
    pub max_slope: u8,
    /// Random position offset (game units), height scale range and colour range (0..1).
    pub position_range: f32,
    pub height_range: f32,
    pub color_range: f32,
    pub flags: u8,
}

/// A material object (MATO): a texture projected onto statics from above, like snow on rock.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialObject {
    /// The NIF whose shader carries the projected textures.
    pub model: String,
    /// DATA as floats: falloff scale, falloff bias, noise UV scale, material UV scale,
    /// projection vector xyz, normal dampener, single-pass colour rgb, then flags and more.
    pub data: Vec<f32>,
}

/// Base object types whose MODL is a static, drawable mesh.
const MODEL_TYPES: [&[u8; 4]; 22] = [
    b"STAT", b"TREE", b"MSTT", b"FURN", b"DOOR", b"CONT", b"ACTI", b"FLOR", b"LIGH", b"MISC", b"BOOK", b"ALCH", b"INGR", b"KEYM", b"SCRL",
    b"AMMO", b"SLGM", b"TACT", b"WEAP", b"IDLM", b"MOVS", b"ADDN",
];

#[derive(Default)]
pub struct Index {
    pub models: HashMap<u32, String>,
    pub base_tag: HashMap<u32, [u8; 4]>,
    /// Object-space dimensions of exterior scenery without an authored object LOD.
    pub scenery_without_lod: HashMap<u32, [f32; 3]>,
    pub ltex_txst: HashMap<u32, u32>,
    pub txst_diffuse: HashMap<u32, String>,
    /// TXST normal map (TX01).
    pub txst_normal: HashMap<u32, String>,
    /// The grasses a land texture grows (LTEX GNAM).
    pub ltex_grass: HashMap<u32, Vec<u32>>,
    pub grass: HashMap<u32, Grass>,
    /// A static's directional material (STAT DNAM): the most a face may tilt from straight up
    /// and still get it (degrees), and the MATO it projects (snow on rocks, moss).
    pub dir_material: HashMap<u32, (f32, u32)>,
    pub materials: HashMap<u32, MaterialObject>,
    pub location_by_edid: HashMap<String, u32>,
    pub world_by_edid: HashMap<String, u32>,
    pub world_parent: HashMap<u32, u32>,
    /// WRLD PNAM selects which data a child inherits from WNAM.
    pub world_parent_flags: HashMap<u32, u16>,
    /// WRLD DATA, including small-world, no LOD water and no grass.
    pub world_flags: HashMap<u32, u8>,
    pub interiors: HashMap<u32, CellLoc>,
    pub interior_by_edid: HashMap<String, u32>,
    lighting_templates: HashMap<u32, RecHeader>,
    lights: HashMap<u32, lights::PointLight>,
    item_records: HashMap<u32, RecHeader>,
    /// Default water height of each worldspace (WRLD DNAM), game units.
    pub world_water: HashMap<u32, f32>,
    pub cells: HashMap<(u32, i32, i32), CellLoc>,
    pub persistent: HashMap<u32, (usize, usize)>,
    pub records: usize,
    pub groups: usize,
}

impl Index {
    fn wants_fields(tag: &[u8; 4]) -> bool {
        MODEL_TYPES.contains(&tag) || matches!(tag, b"LTEX" | b"TXST" | b"LCTN" | b"WRLD" | b"CELL" | b"GRAS" | b"MATO")
    }

    fn index_cell(&mut self, id: u32, h: RecHeader, top: [u8; 4], subs: &[([u8; 4], &[u8])],
        resolve: impl Fn(u32) -> Result<u32, EsmError>,
    ) -> Result<(CellLoc, Option<(i32, i32)>), EsmError> {
        let xy = sub(subs, b"XCLC").filter(|b| b.len() >= 8)
            .map(|b| (i32::from_le_bytes(b[..4].try_into().unwrap()), i32::from_le_bytes(b[4..8].try_into().unwrap())));
        let location = resolve(sub(subs, b"XLCN").and_then(u32_of).unwrap_or(0))?;
        let cell_flags = sub(subs, b"DATA").and_then(|d| d.first()).copied().unwrap_or(0);
        let water = sub(subs, b"XCLW").map(|b| f32_of(b, 0)).filter(|h| h.abs() < 1.0e6);
        let cell = CellLoc { form: id, flags: h.flags, rec: h.offset, children: None, location, water, has_water: cell_flags & 2 != 0 };
        if &top == b"CELL" && cell_flags & 1 != 0 && h.flags & (REC_DELETED | REC_IGNORED) == 0 {
            self.interiors.insert(id, cell);
            if let Some(edid) = sub(subs, b"EDID") { self.interior_by_edid.insert(latin1(edid), id); }
        }
        Ok((cell, xy))
    }

    fn index_base(&mut self, id: u32, h: RecHeader, subs: &[([u8; 4], &[u8])],
        resolve: impl Fn(u32) -> Result<u32, EsmError>,
    ) -> Result<(), EsmError> {
        let tag = h.tag;
        match &tag {
            b"LTEX" => {
                let txst = sub(subs, b"TNAM").and_then(u32_of).map(&resolve).transpose()?;
                let grass = subs.iter().filter(|(t, _)| t == b"GNAM").filter_map(|(_, b)| u32_of(b))
                    .map(&resolve).collect::<Result<Vec<_>, _>>()?;
                if let Some(txst) = txst { self.ltex_txst.insert(id, txst); }
                if !grass.is_empty() { self.ltex_grass.insert(id, grass); }
            }
            b"GRAS" => {
                // DATA: density, min slope, max slope, unknown, units from water (u16), unknown (u16),
                // water type (u32), position range, height range, colour range, wave period, flags.
                if let (Some(m), Some(d)) = (sub(subs, b"MODL"), sub(subs, b"DATA").filter(|d| d.len() >= 29)) {
                    self.grass.insert(id, Grass { model: latin1(m), density: d[0], min_slope: d[1], max_slope: d[2], position_range: f32_of(d, 3), height_range: f32_of(d, 4), color_range: f32_of(d, 5), flags: d[28] });
                }
            }
            b"TXST" => {
                if let Some(t) = sub(subs, b"TX00") { self.txst_diffuse.insert(id, latin1(t)); }
                if let Some(t) = sub(subs, b"TX01") { self.txst_normal.insert(id, latin1(t)); }
            }
            b"LCTN" => { if let Some(e) = sub(subs, b"EDID") { self.location_by_edid.insert(latin1(e), id); } }
            b"WRLD" => {
                if let Some(parent) = sub(subs, b"WNAM").and_then(u32_of) { self.world_parent.insert(id, resolve(parent)?); }
                if let Some(raw) = sub(subs, b"PNAM").and_then(|b| b.get(..2)) {
                    self.world_parent_flags.insert(id, u16::from_le_bytes([raw[0], raw[1]]));
                }
                if let Some(&flags) = sub(subs, b"DATA").and_then(|b| b.first()) {
                    self.world_flags.insert(id, flags);
                }
                if let Some(e) = sub(subs, b"EDID") { self.world_by_edid.insert(latin1(e), id); }
                if let Some(d) = sub(subs, b"DNAM").filter(|d| d.len() >= 8) { self.world_water.insert(id, f32_of(d, 1)); }
            }
            b"MATO" => {
                if let Some(m) = sub(subs, b"MODL") {
                    let data = sub(subs, b"DATA").map(|d| (0..d.len() / 4).map(|i| f32_of(d, i)).collect()).unwrap_or_default();
                    self.materials.insert(id, MaterialObject { model: latin1(m), data });
                }
            }
            _ => {
                if &tag == b"LIGH" && h.flags & (REC_DELETED | REC_IGNORED) == 0 {
                    let light = lights::PointLight::read(subs).map_err(|e| EsmError(format!("LIGH {id:08x}: {e}")))?;
                    self.lights.insert(id, light);
                }
                if &tag == b"STAT" {
                    if let Some(d) = sub(subs, b"DNAM").filter(|d| d.len() >= 8) {
                        let mato = resolve(u32_of(&d[4..]).unwrap_or(0))?;
                        if mato != 0 { self.dir_material.insert(id, (f32_of(d, 0), mato)); }
                    }
                }
                if let Some(m) = sub(subs, b"MODL") { self.models.insert(id, latin1(m)); }
                self.base_tag.insert(id, tag);
                if interior::takeable(&tag) && h.flags & (REC_DELETED | REC_IGNORED) == 0 && sub(subs, b"FULL").is_some() {
                    self.item_records.insert(id, h);
                }
                if matches!(&tag, b"STAT" | b"MSTT" | b"TREE" | b"FLOR") {
                    if h.flags & 0x8000 == 0 && sub(subs, b"MNAM").is_none() && self.models.contains_key(&id) {
                        if let Some(d) = sub(subs, b"OBND").filter(|d| d.len() == 12) {
                            let v = |i: usize| i16::from_le_bytes([d[2 * i], d[2 * i + 1]]) as f32;
                            self.scenery_without_lod.insert(id, [v(3) - v(0), v(4) - v(1), v(5) - v(2)]);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn build(p: &Plugin) -> Result<Index, EsmError> {
        let mut ix = Index::default();
        let mut world_stack: Vec<(u32, usize)> = Vec::new(); // (world form, group end)
        let mut last_cell: Option<CellLoc> = None;
        let mut last_cell_xy: Option<(i32, i32)> = None;
        let mut in_block = 0usize; // depth of exterior block groups
        let mut failures: Vec<String> = Vec::new();
        let mut cur_top = [0u8; 4];
        let mut block_end: Vec<usize> = Vec::new();
        p.walk(0, p.data.len(), &mut |it| {
            match *it {
                Item::Group { label, kind, start, end } => {
                    ix.groups += 1;
                    while world_stack.last().is_some_and(|w| start >= w.1) { world_stack.pop(); }
                    while block_end.last().is_some_and(|&e| start >= e) { block_end.pop(); in_block -= 1; }
                    match kind {
                        G_TOP => { cur_top = label; true }
                        G_WORLD_CHILDREN => { world_stack.push((u32::from_le_bytes(label), end)); last_cell = None; true }
                        G_EXT_BLOCK | G_EXT_SUBBLOCK => { block_end.push(end); in_block += 1; true }
                        G_CELL_CHILDREN => {
                            let form = u32::from_le_bytes(label);
                            if let Some(c) = ix.interiors.get_mut(&form) {
                                c.children = Some((start - 24, end));
                            } else if let (Some(mut c), Some(&(w, _))) = (last_cell, world_stack.last()) {
                                if c.form == form {
                                    c.children = Some((start - 24, end));
                                    match last_cell_xy {
                                        Some((x, y)) if in_block > 0 => { ix.cells.insert((w, x, y), c); }
                                        _ => { ix.persistent.insert(w, (start - 24, end)); }
                                    }
                                }
                            }
                            false // references are read on demand
                        }
                        _ => true,
                    }
                }
                Item::Record(h) => {
                    ix.records += 1;
                    let tag = h.tag;
                    if &tag == b"LGTM" {
                        ix.lighting_templates.insert(h.form, h);
                        return false;
                    }
                    if !Self::wants_fields(&tag) { return false; }
                    let data = match p.record_data(&h) { Ok(d) => d, Err(e) => { failures.push(e.0); return false; } };
                    let subs = subrecords(&data);
                    if &tag == b"CELL" {
                        // A spatial CELL can carry water or location without a child group.
                        let (cell, xy) = match ix.index_cell(h.form, h, cur_top, &subs, Ok) {
                            Ok(c) => c,
                            Err(e) => { failures.push(e.0); return false; }
                        };
                        last_cell = Some(cell);
                        last_cell_xy = xy;
                        if block_end.last().is_some_and(|&end| h.offset < end) {
                            if let (Some(&(world, _)), Some((x, y))) = (world_stack.last(), xy) {
                                ix.cells.insert((world, x, y), cell);
                            }
                        }
                    } else if let Err(e) = ix.index_base(h.form, h, &subs, Ok) {
                        failures.push(e.0);
                    }
                    false
                }
            }
        })?;
        if !failures.is_empty() {
            return err(format!("{} records failed to read; first: {}", failures.len(), failures[0]));
        }
        Ok(ix)
    }

    /// References of a cell-children group, skipping deleted and ignored ones.
    pub fn references(p: &Plugin, group: (usize, usize)) -> Result<Vec<Reference>, EsmError> {
        Self::read_references(p, group, |_, _| Ok(()))
    }

    fn read_references(
        p: &Plugin, group: (usize, usize),
        mut extra: impl FnMut(&Reference, &[([u8; 4], &[u8])]) -> Result<(), EsmError>,
    ) -> Result<Vec<Reference>, EsmError> {
        let mut out = Vec::new();
        let mut fail = None;
        p.walk(group.0 + 24, group.1, &mut |it| {
            if let Item::Record(h) = it {
                if &h.tag == b"REFR" && h.flags & (REC_DELETED | REC_IGNORED) == 0 {
                    match p.record_data(h) {
                        Ok(d) => {
                            let subs = subrecords(&d);
                            let reference = match Reference::read(h.form, h, &subs, Ok) {
                                Ok(r) => r,
                                Err(e) => { fail = Some(EsmError(format!("REFR {:08x}: {e}", h.form))); return false; }
                            };
                            if let Err(e) = extra(&reference, &subs) {
                                fail = Some(EsmError(format!("REFR {:08x}: {e}", h.form)));
                            }
                            out.push(reference);
                        }
                        Err(e) => fail = Some(e),
                    }
                }
            }
            true
        })?;
        if let Some(e) = fail { return Err(e); }
        Ok(out)
    }

    pub fn land(p: &Plugin, group: (usize, usize)) -> Result<Option<Land>, EsmError> {
        let mut found: Option<RecHeader> = None;
        p.walk(group.0 + 24, group.1, &mut |it| {
            if let Item::Record(h) = it {
                if &h.tag == b"LAND" && h.flags & REC_DELETED == 0 { found = Some(*h); }
            }
            true
        })?;
        let Some(h) = found else { return Ok(None) };
        let d = p.record_data(&h)?;
        Land::read(&subrecords(&d), Ok)
    }
}

impl Land {
    fn read(subs: &[([u8; 4], &[u8])], resolve: impl Fn(u32) -> Result<u32, EsmError>) -> Result<Option<Self>, EsmError> {
        let Some(v) = sub(subs, b"VHGT").filter(|b| b.len() >= 4 + 33 * 33) else { return Ok(None) };
        let mut heights = vec![0.0f32; 33 * 33];
        let mut row = f32_of(v, 0);
        let g = &v[4..];
        for y in 0..33 {
            row += g[y * 33] as i8 as f32;
            heights[y * 33] = row * 8.0;
            let mut col = row;
            for x in 1..33 {
                col += g[y * 33 + x] as i8 as f32;
                heights[y * 33 + x] = col * 8.0;
            }
        }
        let colors = match sub(subs, b"VCLR") {
            Some(c) if c.len() >= 33 * 33 * 3 => c.chunks_exact(3).take(33 * 33).map(|t| [t[0], t[1], t[2]]).collect(),
            _ => vec![[255, 255, 255]; 33 * 33],
        };
        let mut base_tex = [0u32; 4];
        let mut layers: Vec<LandLayer> = Vec::new();
        for (t, b) in subs {
            if t == b"BTXT" && b.len() >= 5 {
                let q = b[4] as usize;
                if q < 4 { base_tex[q] = resolve(u32_of(b).unwrap_or(0))?; }
            } else if t == b"ATXT" && b.len() >= 8 {
                // ATXT: LTEX, quadrant, unused byte, layer. Its VTXT follows.
                layers.push(LandLayer { quadrant: b[4], layer: u16::from_le_bytes([b[6], b[7]]), ltex: resolve(u32_of(b).unwrap_or(0))?, opacity: vec![0.0; 17 * 17] });
            } else if t == b"VTXT" {
                // VTXT: (position on the 17x17 grid u16, unused u16, opacity f32) per painted vertex.
                if let Some(l) = layers.last_mut() {
                    for e in b.chunks_exact(8) {
                        let pos = u16::from_le_bytes([e[0], e[1]]) as usize;
                        if pos < 17 * 17 { l.opacity[pos] = f32_of(e, 1).clamp(0.0, 1.0); }
                    }
                }
            }
        }
        Ok(Some(Land { heights, colors, base_tex, layers }))
    }
}

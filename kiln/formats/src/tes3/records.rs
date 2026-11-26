use super::Result;
use crate::{
    bin::{latin1, Cur},
    exterior::{Land, PaintLayer, PaintPatch, PaintedLand},
};
use std::collections::BTreeMap;

pub(super) const LIGHTHOUSE: &str = "ex_common_lighthouse";
pub(super) const CENTER: (i32, i32) = (-2, -10);
const SIDE: usize = 65;
type Cell = (i32, i32);

pub(super) struct Reference {
    pub cell: Cell,
    pub id: u32,
    pub base: String,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
}
pub(super) struct Survey {
    pub lands: Vec<PaintedLand>,
    pub refs: Vec<Reference>,
    pub models: BTreeMap<String, String>,
    pub textures: BTreeMap<u16, String>,
    tiles: BTreeMap<Cell, [u16; 256]>,
}

fn field<'a>(c: &mut Cur<'a>) -> Result<([u8; 4], &'a [u8])> {
    let tag = c.tag()?;
    let size = c.u32()? as usize;
    Ok((tag, c.bytes(size)?))
}
fn record<'a>(c: &mut Cur<'a>) -> Result<([u8; 4], &'a [u8])> {
    let tag = c.tag()?;
    let size = c.u32()? as usize;
    c.skip(8)?;
    Ok((tag, c.bytes(size)?))
}

fn heights(bytes: &[u8]) -> Result<Vec<f32>> {
    let mut v = Cur::new(bytes);
    let mut west = v.f32()?;
    let mut heights = Vec::with_capacity(SIDE * SIDE);
    for _ in 0..SIDE {
        west += v.i8()? as f32;
        let mut row = west;
        heights.push(8.0 * row);
        for _ in 1..SIDE {
            row += v.i8()? as f32;
            heights.push(8.0 * row);
        }
    }
    if v.left() != 3 {
        return Err("wrong TES3 VHGT length".into());
    }
    Ok(heights)
}

fn in_region(cell: Cell, centre: Cell, radius: u32) -> bool {
    cell.0.abs_diff(centre.0) <= radius && cell.1.abs_diff(centre.1) <= radius
}

impl Survey {
    fn land(&mut self, data: &[u8], centre: Cell, radius: u32) -> Result<()> {
        let mut c = Cur::new(data);
        let mut cell = None;
        let (mut vhgt, mut vtex, mut vclr) = (None, None, None);
        while c.left() != 0 {
            let (tag, b) = field(&mut c)?;
            match &tag {
                b"DELE" => return Ok(()),
                b"INTV" => {
                    let mut v = Cur::new(b);
                    let p = (v.i32()?, v.i32()?);
                    if !in_region(p, centre, radius + 1) {
                        return Ok(());
                    }
                    cell = Some(p);
                }
                b"VHGT" => vhgt = Some(b),
                b"VTEX" => vtex = Some(b),
                b"VCLR" => vclr = Some(b),
                _ => {}
            }
        }
        let cell = cell.ok_or("TES3 LAND lacks INTV")?;
        let mut tiles = [0; 256];
        if let Some(b) = vtex {
            if b.len() != 512 {
                return Err("bad TES3 VTEX length".into());
            }
            // Sixteen 4x4 subtiles, laid out west to east, then south to north.
            for (i, word) in b.chunks_exact(2).enumerate() {
                let x = i / 16 % 4 * 4 + i % 4;
                let y = i / 64 * 4 + i / 4 % 4;
                tiles[y * 16 + x] = u16::from_le_bytes([word[0], word[1]]);
            }
        }
        self.tiles.insert(cell, tiles);
        if in_region(cell, centre, radius) {
            let colors = match vclr {
                Some(b) if b.len() == 3 * SIDE * SIDE => {
                    b.chunks_exact(3).map(|v| [v[0], v[1], v[2]]).collect()
                }
                Some(_) => return Err("bad TES3 VCLR length".into()),
                None => vec![[255; 3]; SIDE * SIDE],
            };
            self.lands.push(PaintedLand {
                grid: Land {
                    cell,
                    side: SIDE,
                    heights: heights(vhgt.ok_or("TES3 LAND lacks VHGT")?)?,
                },
                colors,
                water: Some(0.0),
                patches: Vec::new(),
            });
        }
        Ok(())
    }

    /// OpenMW's gridsampling.hpp maps the SW control sample to (x-1,y).
    /// Duplicate paint texels have a solid center and a two LAND-vertex transition.
    pub fn paint(&mut self) -> Result<()> {
        for land in &mut self.lands {
            let (cx, cy) = land.grid.cell;
            for y0 in (0..64).step_by(16) {
                for x0 in (0..64).step_by(16) {
                    let mut layers = BTreeMap::<u16, Vec<f32>>::new();
                    for y in 0..17 {
                        for x in 0..17 {
                            let axis = |v: usize| -> (i32, f32) {
                                ((v / 4) as i32, ((v % 4) as f32 * 0.5 - 0.5).clamp(0.0, 1.0))
                            };
                            let (tx, fx) = axis(x0 + x);
                            let (ty, fy) = axis(y0 + y);
                            for (j, wy) in [(ty, 1. - fy), (ty + 1, fy)] {
                                for (i, wx) in [(tx - 1, 1. - fx), (tx, fx)] {
                                    let weight = wx * wy;
                                    if weight == 0. {
                                        continue;
                                    }
                                    let cell = (cx + i.div_euclid(16), cy + j.div_euclid(16));
                                    let index = (j.rem_euclid(16) * 16 + i.rem_euclid(16)) as usize;
                                    let id = self.tiles.get(&cell).map_or(0, |tiles| tiles[index]);
                                    layers.entry(id).or_insert_with(|| vec![0.; 289])
                                        [17 * y + x] += weight;
                                }
                            }
                        }
                    }
                    let layers = layers
                        .into_iter()
                        .map(|(id, weights)| {
                            let texture = self
                                .textures
                                .get(&id)
                                .ok_or_else(|| {
                                    format!("cell {:?} VTEX {} lacks LTEX", land.grid.cell, id)
                                })?
                                .clone();
                            Ok(PaintLayer { texture, weights })
                        })
                        .collect::<Result<Vec<_>>>()?;
                    land.patches.push(PaintPatch {
                        origin: [x0, y0],
                        side: 17,
                        layers,
                    });
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct RefFields<'a> {
    id: Option<u32>,
    name: Option<&'a [u8]>,
    transform: Option<&'a [u8]>,
    scale: Option<f32>,
    deleted: bool,
}
impl RefFields<'_> {
    fn append(&self, cell: Cell, refs: &mut Vec<Reference>) -> Result<()> {
        if let Some(id) = self.id.filter(|_| !self.deleted) {
            let base = latin1(self.name.ok_or("TES3 FRMR lacks NAME")?).to_ascii_lowercase();
            let mut xf = Cur::new(self.transform.ok_or("TES3 FRMR lacks DATA")?);
            refs.push(Reference {
                cell,
                id,
                base,
                position: xf.vec3()?,
                rotation: xf.vec3()?,
                scale: self.scale.unwrap_or(1.),
            });
        }
        Ok(())
    }
}

fn cell(data: &[u8], centre: Cell, radius: u32, refs: &mut Vec<Reference>) -> Result<()> {
    let mut c = Cur::new(data);
    let mut xy = None;
    let mut entry = RefFields::default();
    while c.left() != 0 {
        let (tag, b) = field(&mut c)?;
        let mut v = Cur::new(b);
        match &tag {
            b"FRMR" => {
                entry.append(xy.ok_or("TES3 FRMR before cell coordinates")?, refs)?;
                entry = RefFields {
                    id: Some(v.u32()?),
                    ..Default::default()
                };
            }
            b"DELE" if entry.id.is_none() => return Ok(()),
            b"DATA" if entry.id.is_none() => {
                let flags = v.u32()?;
                let pos = (v.i32()?, v.i32()?);
                if flags & 1 != 0 || !in_region(pos, centre, radius) {
                    return Ok(());
                }
                xy = Some(pos);
            }
            b"NAME" => entry.name = Some(b),
            b"DATA" => entry.transform = Some(b),
            b"XSCL" => entry.scale = Some(v.f32()?),
            b"DELE" => entry.deleted = true,
            b"MVRF" => return Err("moved refs unsupported in this TES3 base-master region".into()),
            _ => {}
        }
    }
    if let Some(p) = xy {
        entry.append(p, refs)?;
    }
    Ok(())
}

fn definition(survey: &mut Survey, tag: &[u8; 4], data: &[u8]) -> Result<()> {
    let mut c = Cur::new(data);
    let (mut name, mut model, mut texture, mut index) = (None, None, None, None);
    while c.left() != 0 {
        let (k, b) = field(&mut c)?;
        match &k {
            b"DELE" => return Ok(()),
            b"NAME" if name.is_none() => name = Some(latin1(b).to_ascii_lowercase()),
            b"MODL" if model.is_none() => model = Some(latin1(b)),
            b"DATA" if tag == b"LTEX" => texture = Some(latin1(b)),
            b"INTV" if tag == b"LTEX" => {
                index = Some(u16::try_from(
                    Cur::new(b)
                        .u32()?
                        .checked_add(1)
                        .ok_or("LTEX index overflow")?,
                )?)
            }
            _ => {}
        }
    }
    if tag == b"LTEX" {
        survey.textures.insert(
            index.ok_or("LTEX lacks INTV")?,
            texture.ok_or("LTEX lacks DATA")?,
        );
    } else if let Some(path) = model.filter(|s| !s.is_empty()) {
        survey.models.insert(
            name.ok_or("object base lacks NAME")?,
            format!("meshes\\{}", crate::norm_path(&path)),
        );
    }
    Ok(())
}

pub(super) fn survey(data: &[u8], centre: Cell, radius: i32) -> Result<Survey> {
    let radius = u32::try_from(radius)?;
    let mut survey = Survey {
        lands: Vec::new(),
        refs: Vec::new(),
        models: BTreeMap::new(),
        textures: BTreeMap::from([(0, "_land_default.dds".into())]),
        tiles: BTreeMap::new(),
    };
    let mut c = Cur::new(data);
    let (tag, header) = record(&mut c)?;
    if &tag != b"TES3" {
        return Err("expected TES3 master".into());
    }
    let (tag, hedr) = field(&mut Cur::new(header))?;
    if &tag != b"HEDR" || hedr.len() != 300 {
        return Err("missing TES3 master HEDR".into());
    }
    let count = Cur::at(hedr, 296).u32()?;
    for _ in 0..count {
        let (tag, payload) = record(&mut c)?;
        match &tag {
            b"LAND" => survey.land(payload, centre, radius)?,
            b"CELL" => cell(payload, centre, radius, &mut survey.refs)?,
            b"LTEX" | b"STAT" | b"DOOR" | b"ACTI" | b"CONT" | b"LIGH" | b"CREA" | b"NPC_"
            | b"WEAP" | b"MISC" | b"BOOK" | b"ARMO" | b"CLOT" | b"APPA" | b"ALCH" | b"INGR"
            | b"LOCK" | b"PROB" | b"REPA" => definition(&mut survey, &tag, payload)?,
            _ => {}
        }
    }
    if c.left() != 0 {
        return Err("records after TES3 HEDR count".into());
    }
    Ok(survey)
}

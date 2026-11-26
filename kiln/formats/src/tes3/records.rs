use super::Result;
use crate::{
    bin::{latin1, Cur},
    exterior::Land,
};

const LIGHTHOUSE: &str = "ex_common_lighthouse";
const CENTER: (i32, i32) = (-2, -10);
const SIDE: usize = 65;

pub(super) struct Placement {
    pub id: u32,
    pub base: String,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
}

pub(super) struct Region {
    pub lands: Vec<Land>,
    pub references: usize,
    pub lighthouse: Placement,
    pub model: String,
}

fn in_region((x, y): (i32, i32)) -> bool {
    CENTER.0.abs_diff(x) <= 1 && CENTER.1.abs_diff(y) <= 1
}

fn field<'a>(c: &mut Cur<'a>) -> Result<([u8; 4], &'a [u8])> {
    let tag = c.tag()?;
    let len = c.u32()? as usize;
    Ok((tag, c.bytes(len)?))
}

fn record<'a>(c: &mut Cur<'a>) -> Result<([u8; 4], &'a [u8])> {
    let tag = c.tag()?;
    let size = c.u32()? as usize;
    c.skip(8)?; // reserved word and record flags
    Ok((tag, c.bytes(size)?))
}

fn land(data: &[u8]) -> Result<Option<Land>> {
    let mut c = Cur::new(data);
    let mut cell = None;
    let mut vhgt = None;
    while c.left() != 0 {
        let (tag, bytes) = field(&mut c)?;
        match &tag {
            b"DELE" => return Ok(None),
            b"INTV" => {
                let mut xy = Cur::new(bytes);
                let pos = (xy.i32()?, xy.i32()?);
                if !in_region(pos) {
                    return Ok(None);
                }
                cell = Some(pos);
            }
            b"VHGT" => vhgt = Some(bytes),
            _ => {}
        }
    }
    let cell = cell.ok_or("TES3 LAND lacks INTV")?;
    let mut v = Cur::new(vhgt.ok_or("TES3 LAND lacks VHGT")?);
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
    Ok(Some(Land {
        cell,
        side: SIDE,
        heights,
    }))
}

fn model(data: &[u8]) -> Result<Option<String>> {
    let mut c = Cur::new(data);
    let (mut name, mut path) = (None, None);
    while c.left() != 0 {
        let (tag, bytes) = field(&mut c)?;
        match &tag {
            b"DELE" => return Ok(None),
            b"NAME" => name = Some(latin1(bytes)),
            b"MODL" => path = Some(latin1(bytes)),
            _ => {}
        }
    }
    Ok(path.filter(|_| name.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(LIGHTHOUSE))))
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
    fn placement(&self) -> Result<Option<Placement>> {
        let Some(id) = self.id.filter(|_| !self.deleted) else {
            return Ok(None);
        };
        let base = latin1(self.name.ok_or("TES3 FRMR lacks NAME")?);
        let mut xf = Cur::new(self.transform.ok_or("TES3 FRMR lacks DATA")?);
        Ok(Some(Placement {
            id,
            base,
            position: xf.vec3()?,
            rotation: xf.vec3()?,
            scale: self.scale.unwrap_or(1.0),
        }))
    }
}

fn cell(data: &[u8], references: &mut usize, lighthouse: &mut Option<Placement>) -> Result<()> {
    let mut c = Cur::new(data);
    let mut xy = None;
    let mut cell_name = None;
    let mut entry = RefFields::default();
    let mut record = |entry: &RefFields, xy, name: &Option<String>| -> Result<()> {
        if let Some(p) = entry.placement()? {
            *references += 1;
            if xy == Some(CENTER) && p.base.eq_ignore_ascii_case(LIGHTHOUSE) {
                if name.as_deref() != Some("Seyda Neen") || lighthouse.replace(p).is_some() {
                    return Err("ambiguous Seyda Neen lighthouse placement".into());
                }
            }
        }
        Ok(())
    };
    while c.left() != 0 {
        let (tag, bytes) = field(&mut c)?;
        let mut v = Cur::new(bytes);
        match &tag {
            b"FRMR" => {
                if xy.is_none() {
                    return Err("TES3 FRMR before cell coordinates".into());
                }
                record(&entry, xy, &cell_name)?;
                entry = RefFields {
                    id: Some(v.u32()?),
                    ..Default::default()
                };
            }
            b"DELE" if entry.id.is_none() => return Ok(()),
            b"NAME" if entry.id.is_none() => cell_name = Some(latin1(bytes)),
            b"DATA" if entry.id.is_none() => {
                let flags = v.u32()?;
                let pos = (v.i32()?, v.i32()?);
                if flags & 1 != 0 || !in_region(pos) {
                    return Ok(());
                }
                xy = Some(pos);
            }
            b"NAME" => entry.name = Some(bytes),
            b"DATA" => entry.transform = Some(bytes),
            b"XSCL" => entry.scale = Some(v.f32()?),
            b"DELE" => entry.deleted = true,
            b"MVRF" => return Err("moved refs unsupported in the base-master probe region".into()),
            _ => {}
        }
    }
    record(&entry, xy, &cell_name)
}

pub(super) fn seyda_neen(data: &[u8]) -> Result<Region> {
    let mut c = Cur::new(data);
    let mut lands = Vec::new();
    let mut references = 0;
    let (mut lighthouse, mut model_path) = (None, None);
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
            b"LAND" => lands.extend(land(payload)?),
            b"CELL" => cell(payload, &mut references, &mut lighthouse)?,
            b"STAT" => {
                if let Some(m) = model(payload)? {
                    if model_path.replace(m).is_some() {
                        return Err("duplicate lighthouse STAT".into());
                    }
                }
            }
            _ => {}
        }
    }
    if c.left() != 0 {
        return Err("records after TES3 HEDR count".into());
    }
    Ok(Region {
        lands,
        references,
        lighthouse: lighthouse.ok_or("missing lighthouse FRMR")?,
        model: model_path.ok_or("missing lighthouse STAT/MODL")?,
    })
}

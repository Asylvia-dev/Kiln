//! Read the base master's Tamriel exterior. TES4 records and groups have 20-byte headers.

use crate::bin::{latin1, Cur};
use crate::exterior::Land;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use super::Result;

const CENTRE: (i32, i32) = (11, 20); // ICPrisonSewerExit01
const LANDMARK: u32 = 0x0018_1CBA;
pub(super) const CELL_UNITS: u32 = 4096;

struct Item<'a> {
    tag: [u8; 4],
    flags: u32, // group label for GRUP
    id: u32,    // group type for GRUP
    body: &'a [u8],
}

fn next<'a>(items: &mut Cur<'a>) -> Result<Item<'a>> {
    let tag = items.tag()?;
    let size = items.u32()? as usize;
    let flags = items.u32()?;
    let id = items.u32()?;
    items.skip(4)?;
    let len = if &tag == b"GRUP" {
        size.checked_sub(20).ok_or("TES4 group shorter than its header")?
    } else {
        size
    };
    Ok(Item {
        tag,
        flags,
        id,
        body: items.bytes(len)?,
    })
}

impl<'a> Item<'a> {
    fn data(&self) -> Result<Cow<'a, [u8]>> {
        if self.flags & 0x4_0000 != 0 {
            Ok(Cow::Owned(super::inflate(self.body)?))
        } else {
            Ok(Cow::Borrowed(self.body))
        }
    }
}

fn field<'a>(data: &'a [u8], wanted: &[u8; 4]) -> Result<Option<&'a [u8]>> {
    let mut c = Cur::new(data);
    let mut extended = None;
    while c.left() != 0 {
        let tag = c.tag()?;
        let len = extended.take().unwrap_or(usize::from(c.u16()?));
        let body = c.bytes(len)?;
        if &tag == b"XXXX" {
            extended = Some(u32::from_le_bytes(body.try_into()?) as usize);
        } else if &tag == wanted {
            return Ok(Some(body));
        }
    }
    if extended.is_some() {
        return Err("dangling XXXX in TES4 record".into());
    }
    Ok(None)
}

fn required<'a>(data: &'a [u8], tag: &[u8; 4]) -> Result<&'a [u8]> {
    field(data, tag)?.ok_or_else(|| format!("missing TES4 subrecord {}", latin1(tag)).into())
}

fn nearby((x, y): (i32, i32)) -> bool {
    x.abs_diff(CENTRE.0) <= 1 && y.abs_diff(CENTRE.1) <= 1
}

pub(super) struct Reference {
    pub base: u32,
    pub reference: u32,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
}

#[derive(Default)]
struct Region {
    lands: Vec<Land>,
    count: usize,
    landmark: Option<Reference>,
}

fn read_land(data: &[u8], cell: (i32, i32)) -> Result<Land> {
    let mut c = Cur::new(required(data, b"VHGT")?);
    let mut row = c.f32()?;
    let mut heights = Vec::with_capacity(33 * 33);
    for _ in 0..33 {
        row += f32::from(c.i8()?);
        let mut h = row;
        heights.push(h * 8.);
        for _ in 1..33 {
            h += f32::from(c.i8()?);
            heights.push(h * 8.);
        }
    }
    if c.left() != 3 || !row.is_finite() {
        return Err("invalid Oblivion VHGT".into());
    }
    Ok(Land {
        cell,
        side: 33,
        heights,
    })
}

impl Region {
    fn references_and_land(&mut self, children: &[u8], cell: Option<(i32, i32)>) -> Result<()> {
        let mut items = Cur::new(children);
        while items.left() != 0 {
            let group = next(&mut items)?;
            if &group.tag != b"GRUP" || !matches!(group.id, 8..=10) {
                continue;
            }
            let mut records = Cur::new(group.body);
            while records.left() != 0 {
                let r = next(&mut records)?;
                if r.flags & 0x20 != 0 {
                    continue;
                } // deleted
                if &r.tag == b"LAND" {
                    self.lands
                        .push(read_land(&r.data()?, cell.ok_or("LAND in persistent cell")?)?);
                } else if &r.tag == b"REFR" {
                    let data = r.data()?;
                    let mut transform = Cur::new(required(&data, b"DATA")?);
                    let position = transform.vec3()?;
                    // Persistent refs live under one world cell. Locate them by their DATA position.
                    let grid = |p: f32| (p / CELL_UNITS as f32).floor() as i32;
                    if !nearby((grid(position[0]), grid(position[1]))) {
                        continue;
                    }
                    self.count += 1;
                    if r.id == LANDMARK {
                        if r.flags & 0x800 != 0 || field(&data, b"XESP")?.is_some() {
                            return Err("sewer exit reference disabled or conditionally enabled".into());
                        }
                        self.landmark = Some(Reference {
                            base: Cur::new(required(&data, b"NAME")?).u32()?,
                            reference: r.id,
                            position,
                            rotation: transform.vec3()?,
                            scale: field(&data, b"XSCL")?
                                .map(|v| Cur::new(v).f32())
                                .transpose()?
                                .unwrap_or(1.),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn cells(&mut self, children: &[u8], level: u32) -> Result<()> {
        let mut selected = HashMap::new();
        let mut items = Cur::new(children);
        while items.left() != 0 {
            let r = next(&mut items)?;
            match &r.tag {
                b"CELL" if level == 1 => {
                    selected.insert(r.id, None);
                } // persistent cell
                b"CELL" if level == 5 => {
                    let data = r.data()?;
                    let mut xy = Cur::new(required(&data, b"XCLC")?);
                    let cell = (xy.i32()?, xy.i32()?);
                    if nearby(cell) {
                        selected.insert(r.id, Some(cell));
                    }
                }
                b"GRUP" if matches!((level, r.id), (1, 4) | (4, 5)) => {
                    self.cells(r.body, r.id)?;
                }
                b"GRUP" if r.id == 6 => {
                    if let Some(cell) = selected.get(&r.flags) {
                        self.references_and_land(r.body, *cell)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

pub(super) struct Site {
    pub world: String,
    pub lands: Vec<Land>,
    pub count: usize,
    pub reference: Reference,
    pub base_name: String,
    pub model: String,
}

pub(super) fn load(path: &Path) -> Result<Site> {
    let esm = std::fs::read(path)?;
    let mut root = Cur::new(&esm);
    if &next(&mut root)?.tag != b"TES4" {
        return Err("expected TES4 master header".into());
    }
    let mut statics = None;
    let mut region = Region::default();
    let mut world = None;
    while root.left() != 0 {
        let group = next(&mut root)?;
        if &group.tag != b"GRUP" || group.id != 0 {
            continue;
        }
        match &group.flags.to_le_bytes() {
            b"STAT" => statics = Some(group.body),
            b"WRLD" => {
                let mut items = Cur::new(group.body);
                while items.left() != 0 {
                    let r = next(&mut items)?;
                    if &r.tag == b"WRLD" {
                        let edid = latin1(required(&r.data()?, b"EDID")?);
                        if edid == "Tamriel" {
                            world = Some((r.id, edid));
                        }
                    } else if &r.tag == b"GRUP" && r.id == 1 && world.as_ref().is_some_and(|w| w.0 == r.flags)
                    {
                        region.cells(r.body, 1)?;
                    }
                }
            }
            _ => {}
        }
    }
    let (_, world) = world.ok_or("Tamriel not found in Oblivion.esm")?;
    if region.lands.len() != 9 {
        return Err(format!(
            "expected nine LAND around the sewer exit, found {}",
            region.lands.len()
        )
        .into());
    }
    let reference = region.landmark.ok_or("Imperial Prison sewer exit REFR absent")?;
    let mut items = Cur::new(statics.ok_or("Oblivion.esm has no STAT group")?);
    while items.left() != 0 {
        let r = next(&mut items)?;
        if &r.tag == b"STAT" && r.id == reference.base {
            let data = r.data()?;
            let base_name = format!("{:08X} {}", r.id, latin1(required(&data, b"EDID")?));
            let model = crate::norm_path(&format!("meshes\\{}", latin1(required(&data, b"MODL")?)));
            return Ok(Site {
                world,
                lands: region.lands,
                count: region.count,
                reference,
                base_name,
                model,
            });
        }
    }
    Err(format!("missing sewer exit STAT {:08X}", reference.base).into())
}

//! Read the base master's Tamriel exterior. TES4 records and groups have 20-byte headers.

use crate::bin::{latin1, Cur};
use crate::exterior::{Issue, Land, PaintedLand, Placement};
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

pub(super) fn fields(data: &[u8]) -> impl Iterator<Item = Result<([u8; 4], &[u8])>> {
    let mut c = Cur::new(data);
    std::iter::from_fn(move || {
        if c.left() == 0 {
            return None;
        }
        let item = (|| {
            let mut tag = c.tag()?;
            let mut size = usize::from(c.u16()?);
            if &tag == b"XXXX" {
                if size != 4 {
                    return Err("invalid XXXX length".into());
                }
                size = c.u32()? as usize;
                tag = c.tag()?;
                c.skip(2)?;
            }
            Ok((tag, c.bytes(size)?))
        })();
        if item.is_err() {
            c.p = c.b.len();
        }
        Some(item)
    })
}

fn field<'a>(data: &'a [u8], wanted: &[u8; 4]) -> Result<Option<&'a [u8]>> {
    for item in fields(data) {
        let (tag, body) = item?;
        if &tag == wanted {
            return Ok(Some(body));
        }
    }
    Ok(None)
}

fn required<'a>(data: &'a [u8], tag: &[u8; 4]) -> Result<&'a [u8]> {
    field(data, tag)?.ok_or_else(|| format!("missing TES4 subrecord {}", latin1(tag)).into())
}

pub(super) struct Reference {
    pub base: u32,
    pub cell: (i32, i32),
    pub reference: u32,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
}

pub(super) struct RegionRecords {
    pub lands: Vec<PaintedLand>,
    pub placements: Vec<Placement>,
    pub issues: Vec<Issue>,
    pub trees: HashMap<String, (String, [f32; 2])>,
    pub count: usize,
    pub world: String,
    pub landmark_name: Option<String>,
}

#[derive(Clone, Copy)]
enum EnableState {
    Initial(bool),
    Parent(u32, bool),
}

fn enable_state(flags: u32, data: &[u8]) -> Result<EnableState> {
    if flags & 0x20 != 0 {
        return Ok(EnableState::Initial(false));
    }
    if let Some(bytes) = field(data, b"XESP")? {
        let mut parent = Cur::new(bytes);
        Ok(EnableState::Parent(parent.u32()?, parent.u8()? & 1 != 0))
    } else {
        Ok(EnableState::Initial(flags & 0x800 == 0))
    }
}

// A persistent parent can live in another worldspace or an interior. Scan the
// master's group headers only when a local chain first crosses the survey.
fn index_references<'a>(bytes: &'a [u8], depth: usize, index: &mut HashMap<u32, Item<'a>>) -> Result<()> {
    if depth > 10 {
        return Err("excessive TES4 group nesting".into());
    }
    let mut c = Cur::new(bytes);
    while c.left() != 0 {
        let r = next(&mut c)?;
        if &r.tag == b"GRUP" {
            if depth != 0 || matches!(&r.flags.to_le_bytes(), b"WRLD" | b"CELL") {
                index_references(r.body, depth + 1, index)?;
            }
        } else if matches!(&r.tag, b"REFR" | b"ACHR" | b"ACRE") {
            index.insert(r.id, r);
        }
    }
    Ok(())
}

fn enabled(mut state: impl FnMut(u32) -> Result<EnableState>, mut id: u32) -> Result<bool> {
    let mut opposite = false;
    let mut chain = Vec::new();
    loop {
        match state(id)? {
            EnableState::Initial(on) => return Ok(on != opposite),
            EnableState::Parent(parent, invert) => {
                if chain.contains(&id) {
                    return Err(format!("cyclic TES4 enable parent {id:08X} -> {parent:08X}").into());
                }
                chain.push(id);
                id = parent;
                opposite ^= invert;
            }
        }
    }
}

impl Reference {
    fn initially_visible(
        &self,
        name: &str,
        model: &str,
        state: impl FnMut(u32) -> Result<EnableState>,
        issues: &mut Vec<Issue>,
    ) -> bool {
        match enabled(state, self.reference) {
            Ok(visible) => visible,
            Err(error) => {
                issues.push(Issue {
                    cell: self.cell,
                    asset: model.to_owned(),
                    reason: format!(
                        "REFR {:08X} base {:08X} {name}: {error}",
                        self.reference, self.base
                    ),
                });
                false
            }
        }
    }
}

struct Survey {
    centre: (i32, i32),
    radius: u32,
    lands: Vec<PaintedLand>,
    water: HashMap<(i32, i32), f32>,
    textures: HashMap<u32, String>,
    references: Vec<Reference>,
    states: HashMap<u32, EnableState>,
    count: usize,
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

impl Survey {
    fn nearby(&self, (x, y): (i32, i32)) -> bool {
        x.abs_diff(self.centre.0) <= self.radius && y.abs_diff(self.centre.1) <= self.radius
    }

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
                    self.states.insert(r.id, EnableState::Initial(false));
                    continue;
                } // deleted
                if &r.tag == b"LAND" {
                    let cell = cell.ok_or("LAND in persistent cell")?;
                    let data = r.data()?;
                    self.lands.push(super::paint::land(
                        read_land(&data, cell)?,
                        &data,
                        &self.textures,
                        self.water.get(&cell).copied(),
                    )?);
                } else if matches!(&r.tag, b"REFR" | b"ACHR" | b"ACRE") {
                    let data = r.data()?;
                    self.states.insert(r.id, enable_state(r.flags, &data)?);
                    if &r.tag != b"REFR" {
                        continue;
                    }
                    let mut transform = Cur::new(required(&data, b"DATA")?);
                    let position = transform.vec3()?;
                    // Persistent refs live under one world cell. Locate them by their DATA position.
                    let grid = |p: f32| (p / CELL_UNITS as f32).floor() as i32;
                    let cell = (grid(position[0]), grid(position[1]));
                    if !self.nearby(cell) {
                        continue;
                    }
                    self.count += 1;
                    self.references.push(Reference {
                        cell,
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
                    if self.nearby(cell) {
                        if required(&data, b"DATA")?
                            .first()
                            .is_some_and(|flags| flags & 2 != 0)
                        {
                            let level = field(&data, b"XCLW")?.map(|b| Cur::new(b).f32()).transpose()?;
                            self.water.insert(
                                cell,
                                level.filter(|z| z.is_finite() && z.abs() < 1e9).unwrap_or(0.),
                            );
                        }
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

pub(super) fn survey(path: &Path, centre: (i32, i32), radius: i32) -> Result<RegionRecords> {
    let esm = std::fs::read(path)?;
    let mut root = Cur::new(&esm);
    if &next(&mut root)?.tag != b"TES4" {
        return Err("expected TES4 master header".into());
    }
    let mut region = Survey {
        centre,
        radius: radius.try_into()?,
        lands: Vec::new(),
        water: HashMap::new(),
        count: 0,
        references: Vec::new(),
        textures: HashMap::new(),
        states: HashMap::new(),
    };
    let mut bases = HashMap::new();
    let mut trees = HashMap::new();
    let mut worlds = None;
    while root.left() != 0 {
        let group = next(&mut root)?;
        if &group.tag != b"GRUP" || group.id != 0 {
            continue;
        }
        let class = group.flags.to_le_bytes();
        if &class == b"WRLD" {
            worlds = Some(group.body);
            continue;
        }
        if !matches!(
            &class,
            b"STAT"
                | b"DOOR"
                | b"CONT"
                | b"FURN"
                | b"ACTI"
                | b"FLOR"
                | b"TREE"
                | b"LTEX"
                | b"ALCH"
                | b"AMMO"
                | b"APPA"
                | b"BOOK"
                | b"INGR"
                | b"KEYM"
                | b"LIGH"
                | b"MISC"
                | b"SGST"
                | b"SLGM"
                | b"WEAP"
                | b"ARMO"
                | b"CLOT"
        ) {
            continue;
        }
        let mut items = Cur::new(group.body);
        while items.left() != 0 {
            let r = next(&mut items)?;
            if r.tag != class || r.flags & 0x20 != 0 {
                continue;
            }
            let data = r.data()?;
            if &class == b"LTEX" {
                if let Some(icon) = field(&data, b"ICON")? {
                    region.textures.insert(
                        r.id,
                        crate::norm_path(&format!("textures\\landscape\\{}", latin1(icon))),
                    );
                }
            } else {
                let model = if matches!(&class, b"ARMO" | b"CLOT") {
                    field(&data, b"MOD2")?
                } else {
                    field(&data, b"MODL")?
                };
                let Some(model) = model else {
                    continue;
                };
                let name = latin1(required(&data, b"EDID")?);
                // MapMarker, XMarker and XMarkerHeading appear in the Construction Set only.
                if matches!(name.as_str(), "MapMarker" | "XMarker" | "XMarkerHeading") {
                    continue;
                }
                let name_in_archive = crate::norm_path(&latin1(model));
                let mut model = format!("meshes\\{name_in_archive}");
                if &class == b"TREE" {
                    let mut b = Cur::new(required(&data, b"BNAM")?);
                    let path = format!("trees\\{name_in_archive}");
                    let dimensions = [b.f32()?, b.f32()?];
                    model = path.clone();
                    if trees.get(&model).is_some_and(|(_, size)| *size != dimensions) {
                        model = format!("{model}#{:08X}", r.id);
                    }
                    trees.insert(model.clone(), (path, dimensions));
                }
                bases.insert(r.id, (name, model));
            }
        }
    }
    let mut world = None;
    let mut items = Cur::new(worlds.ok_or("no TES4 worldspaces")?);
    while items.left() != 0 {
        let r = next(&mut items)?;
        if &r.tag == b"WRLD" {
            let edid = latin1(required(&r.data()?, b"EDID")?);
            if edid == "Tamriel" {
                world = Some((r.id, edid));
            }
        } else if &r.tag == b"GRUP" && r.id == 1 && world.as_ref().is_some_and(|w| w.0 == r.flags) {
            region.cells(r.body, 1)?;
        }
    }
    let (_, world) = world.ok_or("Tamriel missing")?;
    let mut landmark_name = None;
    let mut placements = Vec::new();
    let mut issues = Vec::new();
    let mut outside = None;
    let mut state = |id| -> Result<EnableState> {
        if let Some(&known) = region.states.get(&id) {
            return Ok(known);
        }
        if outside.is_none() {
            let mut index = HashMap::new();
            index_references(&esm, 0, &mut index)?;
            outside = Some(index);
        }
        let record = outside
            .as_ref()
            .and_then(|entries| entries.get(&id))
            .ok_or_else(|| format!("enable parent {id:08X} absent from Oblivion.esm"))?;
        let known = enable_state(record.flags, &record.data()?)
            .map_err(|e| format!("invalid enable parent {id:08X}: {e}"))?;
        region.states.insert(id, known);
        Ok(known)
    };
    for r in region.references {
        if let Some((name, model)) = bases.get(&r.base) {
            if !r.initially_visible(name, model, &mut state, &mut issues) {
                continue;
            }
            if r.reference == LANDMARK {
                landmark_name = Some(format!("{:08X} {name}", r.base));
            }
            placements.push(Placement {
                reference: r.reference,
                model: model.clone(),
                cell: r.cell,
                position: r.position,
                rotation: r.rotation,
                scale: r.scale,
            });
        }
    }
    Ok(RegionRecords {
        lands: region.lands,
        placements,
        issues,
        count: region.count,
        world,
        landmark_name,
        trees,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_enable_parent_only_skips_its_placement() {
        let mut issues = Vec::new();
        let state = |id| -> Result<EnableState> {
            Ok(match id {
                1 => EnableState::Parent(8, false),
                2 => EnableState::Parent(2, false),
                3 => EnableState::Initial(true),
                _ => return Err(format!("enable parent {id:08X} absent from Oblivion.esm").into()),
            })
        };
        let visible: Vec<_> = (1..=3)
            .filter(|&reference| {
                let r = Reference {
                    reference,
                    base: 10,
                    cell: (9, 20),
                    position: [0.; 3],
                    rotation: [0.; 3],
                    scale: 1.,
                };
                r.initially_visible("Rock", "meshes\\rock.nif", state, &mut issues)
            })
            .collect();
        assert_eq!(visible, [3]);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].cell, (9, 20));
        assert_eq!(issues[0].asset, "meshes\\rock.nif");
        assert!(issues[0]
            .reason
            .contains("REFR 00000001 base 0000000A Rock: enable parent 00000008 absent"));
        assert!(issues[1]
            .reason
            .contains("cyclic TES4 enable parent 00000002 -> 00000002"));
    }
}

pub(super) fn landmark(path: &Path) -> Result<(RegionRecords, usize)> {
    let survey = survey(path, CENTRE, 1)?;
    let index = survey
        .placements
        .iter()
        .position(|p| p.reference == LANDMARK)
        .ok_or("active Imperial Prison sewer exit absent")?;
    Ok((survey, index))
}

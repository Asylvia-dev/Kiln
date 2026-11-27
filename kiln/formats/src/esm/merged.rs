//! Typed queries over winning Skyrim records. The record supplier determines how
//! each embedded FormID and localized FULL string is interpreted.
use super::interior::{english_strings, item_name, string_table, Lighting};
use super::lights::PointLight;
use super::merged_records::checked_subrecords;
use super::*;
use crate::{bsa::Assets, loadorder::LoadOrder};
use std::error::Error;

fn global(order: &LoadOrder, contributor: usize, raw: u32) -> Result<u32, EsmError> {
    Ok(order.resolve(contributor, raw)?.map_or(0, |form| form.global))
}

/// Winning CELL metadata. Child records and payload reads are keyed by the global form.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergedCell {
    pub form: u32,
    pub flags: u32,
    pub location: u32,
    pub water: Option<f32>,
    pub has_water: bool,
}

impl From<&CellLoc> for MergedCell {
    fn from(cell: &CellLoc) -> Self {
        Self { form: cell.form, flags: cell.flags, location: cell.location, water: cell.water, has_water: cell.has_water }
    }
}

// Only decoded values and resolved FormIDs can be exposed from the single-file index.
macro_rules! metadata_maps {
    ($($name:ident: $key:ty => $value:ty),+ $(,)?) => {
        $(pub fn $name(&self) -> &HashMap<$key, $value> { &self.index.$name })+
    };
}

impl MergedIndex {
    metadata_maps! {
        models: u32 => String,
        base_tag: u32 => [u8; 4],
        scenery_without_lod: u32 => [f32; 3],
        ltex_txst: u32 => u32,
        txst_diffuse: u32 => String,
        txst_normal: u32 => String,
        ltex_grass: u32 => Vec<u32>,
        grass: u32 => Grass,
        dir_material: u32 => (f32, u32),
        materials: u32 => MaterialObject,
        location_by_edid: String => u32,
        world_by_edid: String => u32,
        world_parent: u32 => u32,
        world_parent_flags: u32 => u16,
        world_flags: u32 => u8,
        world_water: u32 => f32,
        interior_by_edid: String => u32,
    }

    /// The winning ARTO or EXPL model for a magic effect's art link.
    pub fn art_model(&self, id: u32) -> Result<Option<String>, EsmError> {
        let Some(rec) = self.get(id).filter(|r| matches!(&r.header.tag, b"ARTO" | b"EXPL")
            && r.header.flags & REC_DELETED == 0) else { return Ok(None) };
        let data = self.data(rec)?;
        Ok(sub(&checked_subrecords(&data)?, b"MODL").map(latin1))
    }

    pub fn cell_at(&self, world: u32, x: i32, y: i32) -> Option<MergedCell> {
        self.index.cells.get(&(world, x, y)).map(MergedCell::from)
    }

    pub fn cells(&self) -> impl Iterator<Item = ((u32, i32, i32), MergedCell)> + '_ {
        self.index.cells.iter().map(|(&key, cell)| (key, cell.into()))
    }

    pub fn interior(&self, id: u32) -> Option<MergedCell> {
        self.index.interiors.get(&id).map(MergedCell::from)
    }

    pub fn interiors(&self) -> impl Iterator<Item = MergedCell> + '_ {
        self.index.interiors.values().map(MergedCell::from)
    }

    pub(super) fn index_winner(
        &mut self,
        id: u32,
        record: MergedRecord,
        fields: &[([u8; 4], &[u8])],
    ) -> Result<(), EsmError> {
        let order = &self.order;
        let resolve = |raw| global(order, record.contributor, raw);
        let h = record.header;
        match &h.tag {
            b"CELL" => {
                if let Some(raw) = sub(fields, b"LTMP").and_then(u32_of) {
                    resolve(raw)?;
                }
                let (cell, xy) = self.index.index_cell(id, h, record.top, fields, resolve)?;
                if let Some(world) = record.world {
                    if record.exterior_block {
                        if let Some((x, y)) = xy {
                            self.index.cells.insert((world, x, y), cell);
                        }
                    } else {
                        self.persistent_cells.insert(world, id);
                    }
                }
            }
            b"LGTM" => {
                Lighting::template(id, fields)?;
                self.index.lighting_templates.insert(id, h);
            }
            b"REFR" | b"ACHR" => {
                Reference::read(id, &h, fields, resolve)?;
                if &h.tag == b"REFR" {
                    lights::placement_fields(fields)?;
                }
            }
            b"LAND" => {
                for (_, b) in fields.iter().filter(|(tag, _)| matches!(tag, b"BTXT" | b"ATXT")) {
                    resolve(u32_of(b).ok_or_else(|| EsmError("short LAND texture link".into()))?)?;
                }
            }
            tag if Index::wants_fields(tag) => {
                if interior::takeable(tag) && order.plugins()[record.contributor].header.flags & 0x80 != 0 {
                    if sub(fields, b"FULL").is_some_and(|b| b.len() != 4) {
                        return err("localized FULL must contain one string ID".into());
                    }
                }
                self.index.index_base(id, h, fields, resolve)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The surviving REFRs and ACHRs under this cell, in contributor and file order.
    pub fn placements(&self, cell: u32) -> Result<Vec<Reference>, EsmError> {
        self.read_placements(cell, |_, _| Ok(()))
    }

    fn read_placements(
        &self,
        cell: u32,
        mut visit: impl FnMut(&Reference, &[([u8; 4], &[u8])]) -> Result<(), EsmError>,
    ) -> Result<Vec<Reference>, EsmError> {
        let mut out = Vec::new();
        for &id in self.children(cell) {
            let rec = self.get(id).expect("indexed child");
            if !matches!(&rec.header.tag, b"REFR" | b"ACHR") {
                continue;
            }
            let data = self.data(rec)?;
            let fields = checked_subrecords(&data)?;
            let reference = Reference::read(id, &rec.header, &fields, |raw| {
                global(self.order(), rec.contributor, raw)
            })?;
            if &rec.header.tag == b"REFR" {
                visit(&reference, &fields)?;
            }
            out.push(reference);
        }
        Ok(out)
    }

    /// Applies each light placement's radius, scale and lighting adjustments to its winning LIGH.
    pub fn placements_with_lights(
        &self,
        cell: u32,
        mut light: impl FnMut(&Reference, PointLight),
    ) -> Result<Vec<Reference>, EsmError> {
        self.read_placements(cell, |r, fields| {
            if let Some(base) = self.index.lights.get(&r.base) {
                light(r, base.placed(fields, r.scale)?);
            }
            Ok(())
        })
    }

    pub fn land(&self, cell: u32) -> Result<Option<Land>, EsmError> {
        for &id in self.children(cell).iter().rev() {
            let rec = self.get(id).expect("indexed child");
            if &rec.header.tag == b"LAND" {
                let data = self.data(rec)?;
                return Land::read(&checked_subrecords(&data)?, |raw| {
                    global(self.order(), rec.contributor, raw)
                });
            }
        }
        Ok(None)
    }

    pub fn interior_lighting(&self, cell: u32) -> Result<Lighting, EsmError> {
        let rec = self
            .get(cell)
            .filter(|_| self.index.interiors.contains_key(&cell))
            .ok_or_else(|| EsmError(format!("unknown interior {cell:08x}")))?;
        let bytes = self.data(rec)?;
        let fields = checked_subrecords(&bytes)?;
        let template = sub(&fields, b"LTMP")
            .and_then(u32_of)
            .filter(|&id| id != 0)
            .map(|raw| global(self.order(), rec.contributor, raw))
            .transpose()?;
        let parent = template
            .map(|id| {
                let rec = self
                    .get(id)
                    .filter(|_| self.index.lighting_templates.contains_key(&id))
                    .ok_or_else(|| EsmError(format!("missing LGTM {id:08x}")))?;
                let data = self.data(rec)?;
                Lighting::template(id, &checked_subrecords(&data)?)
            })
            .transpose()?;
        Lighting::cell(cell, sub(&fields, b"XCLL"), template, parent)
    }

    /// English display names. A localized override uses its own plugin's string table
    /// even when the overridden item belongs to a master.
    pub fn item_names(&self, assets: &Assets) -> Result<HashMap<u32, String>, Box<dyn Error>> {
        let mut result = HashMap::new();
        let mut tables = HashMap::new();
        for &id in self.index.item_records.keys() {
            let rec = self.get(id).expect("indexed item");
            let data = self.data(rec)?;
            let fields = checked_subrecords(&data)?;
            let Some(full) = sub(&fields, b"FULL") else { continue };
            let plugin = &self.order().plugins()[rec.contributor].header;
            let table = if plugin.flags & 0x80 != 0 {
                if u32_of(full) == Some(0) {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(slot) = tables.entry(rec.contributor) {
                    let name = english_strings(&plugin.name)?;
                    let bytes = assets
                        .read(&format!(r"Strings\{name}"))?
                        .ok_or_else(|| format!("missing {name}"))?;
                    slot.insert(string_table(&bytes)?);
                }
                tables.get(&rec.contributor)
            } else {
                None
            };
            if let Some(name) = item_name(id, full, table)? {
                result.insert(id, name);
            }
        }
        Ok(result)
    }
}

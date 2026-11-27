//! Spell ingredients and their delivery records, in Skyrim's native units.
//! Layouts follow Mutagen.Bethesda.Skyrim's Spell, Effect, MagicEffect and Projectile schemas.

use crate::bin::{latin1, Cur};
use crate::esm::{subrecords, EsmError, Item, Plugin, MergedIndex, G_TOP, REC_DELETED, REC_IGNORED};
use std::collections::BTreeMap;

#[derive(Debug, PartialEq)]
pub struct SpellEffect {
    pub effect: u32,
    pub magnitude: f32,
    pub area_ft: u32,
    pub duration_s: u32,
    pub conditional: bool,
}

#[derive(Debug, PartialEq)]
pub struct Spell {
    pub editor_id: String,
    pub stored_cost: u32,
    pub flags: u32,
    pub spell_type: u32,
    pub charge_s: f32,
    pub cast_type: u32,
    pub delivery: u32,
    pub effects: Vec<SpellEffect>,
}

#[derive(Debug, PartialEq)]
pub struct MagicEffect {
    pub editor_id: String,
    pub flags: u32,
    pub base_cost: f32,
    pub school: i32,
    pub resist: i32,
    pub archetype: u32,
    pub actor_value: i32,
    pub projectile: u32,
    pub explosion: u32,
    pub cast_type: u32,
    pub delivery: u32,
    pub casting_art: u32,
    pub hit_art: u32,
    pub conditional: bool,
}

#[derive(Debug, PartialEq)]
pub struct Projectile {
    pub editor_id: String,
    pub model: Option<String>,
    pub kind: u16,
    pub gravity: f32,
    pub speed_units_s: f32,
    pub range_units: f32,
    pub impact_force: f32,
    pub collision_radius_units: f32,
}

#[derive(Default)]
pub struct MagicRecords {
    pub spells: BTreeMap<u32, Spell>,
    pub effects: BTreeMap<u32, MagicEffect>,
    pub projectiles: BTreeMap<u32, Projectile>,
}

impl MagicRecords {
    pub fn read(plugin: &Plugin) -> Result<Self, EsmError> {
        let mut records = Self::default();
        let mut result = Ok(());
        plugin.walk(0, plugin.data.len(), &mut |item| match *item {
            Item::Group { kind: G_TOP, label, .. } => matches!(&label, b"SPEL" | b"MGEF" | b"PROJ"),
            Item::Record(h) if matches!(&h.tag, b"SPEL" | b"MGEF" | b"PROJ")
                && h.flags & (REC_DELETED | REC_IGNORED) == 0 && result.is_ok() => {
                result = plugin.record_data(&h).and_then(|data| records.read_one(h.form, &h.tag, &data, Ok)
                    .map_err(|e| EsmError(format!("{} {:08x}: {e}", latin1(&h.tag), h.form))));
                false
            }
            _ => false,
        })?;
        result.map(|()| records)
    }

    /// Decode live winners. Each effect or art link uses the MAST table of its supplier.
    pub fn read_merged(index: &MergedIndex) -> Result<Self, EsmError> {
        let mut records = Self::default();
        for (id, rec) in index.records() {
            if matches!(&rec.header.tag, b"SPEL" | b"MGEF" | b"PROJ") && rec.header.flags & REC_DELETED == 0 {
                let tag = &rec.header.tag;
                index.data(rec).and_then(|data| records.read_one(id, tag, &data, |raw| index.link(rec, raw)))
                    .map_err(|e| {
                        let supplier = &index.order().plugins()[rec.contributor].header.name;
                        EsmError(format!("{supplier} {} {id:08x}: {e}", latin1(tag)))
                    })?;
            }
        }
        Ok(records)
    }

    fn read_one(&mut self, id: u32, tag: &[u8; 4], data: &[u8],
        link: impl Fn(u32) -> Result<u32, EsmError>,
    ) -> Result<(), EsmError> {
        let subs = subrecords(data);
        let field = |tag: &[u8; 4]| subs.iter().find(|(t, _)| t == tag).map(|(_, v)| *v);
        let editor_id = latin1(field(b"EDID").unwrap_or_default());
        let data_tag = if tag == b"SPEL" { b"SPIT" } else { b"DATA" };
        let mut c = Cur::new(field(data_tag).ok_or_else(|| EsmError("missing record data".into()))?);
        let read = || -> Result<(), Box<dyn std::error::Error>> {
            match tag {
                b"SPEL" => {
                    let mut spell = Spell {
                        editor_id, stored_cost: c.u32()?, flags: c.u32()?, spell_type: c.u32()?,
                        charge_s: c.f32()?, cast_type: c.u32()?, delivery: c.u32()?, effects: Vec::new(),
                    };
                    let mut effect_id = None;
                    for (tag, bytes) in &subs {
                        let mut e = Cur::new(bytes);
                        match tag {
                            b"EFID" if effect_id.is_none() => effect_id = Some(link(e.u32()?)?),
                            b"EFIT" if effect_id.is_some() => spell.effects.push(SpellEffect {
                                effect: effect_id.take().unwrap(), magnitude: e.f32()?, area_ft: e.u32()?,
                                duration_s: e.u32()?, conditional: false,
                            }),
                            b"EFID" => return Err("second EFID before EFIT".into()),
                            b"EFIT" => return Err("EFIT without preceding EFID".into()),
                            b"CTDA" => {
                                if let Some(last) = spell.effects.last_mut() { last.conditional = true; }
                            }
                            _ => {}
                        }
                    }
                    if effect_id.is_some() { return Err("missing EFIT after EFID".into()); }
                    self.spells.insert(id, spell);
                }
                b"MGEF" => {
                    let flags = c.u32()?;
                    let base_cost = c.f32()?;
                    c.skip(4)?; // associated item
                    let school = c.i32()?;
                    let resist = c.i32()?;
                    c.skip(44)?; // to the archetype at byte 64
                    let mut effect = MagicEffect {
                        editor_id, flags, base_cost, school, resist, archetype: c.u32()?, actor_value: c.i32()?,
                        projectile: link(c.u32()?)?, explosion: link(c.u32()?)?, cast_type: c.u32()?, delivery: c.u32()?,
                        casting_art: 0, hit_art: 0, conditional: field(b"CTDA").is_some(),
                    };
                    c.skip(4)?; // secondary actor value
                    effect.casting_art = link(c.u32()?)?;
                    effect.hit_art = link(c.u32()?)?;
                    self.effects.insert(id, effect);
                }
                _ => {
                    c.skip(2)?; // flags
                    let kind = c.u16()?;
                    let gravity = c.f32()?;
                    let speed_units_s = c.f32()?;
                    let range_units = c.f32()?;
                    c.skip(36)?;
                    let impact_force = c.f32()?;
                    c.skip(16)?;
                    self.projectiles.insert(id, Projectile {
                        editor_id, model: field(b"MODL").map(latin1), kind, gravity, speed_units_s,
                        range_units, impact_force, collision_radius_units: c.f32()?,
                    });
                }
            }
            Ok(())
        };
        read().map_err(|e| EsmError(e.to_string()))
    }
}

//! Skyrim CELL lighting, teleport destinations and the display names of loose items.

use super::{sub, subrecords, u32_of, EsmError, Index, Item, Plugin};
use crate::{bin::Cur, bsa::Archives};
use std::{collections::HashMap, error::Error, fs, io, path::Path};

#[derive(Clone, Copy, Debug)]
pub struct Teleport {
    pub door: u32,
    /// Arrival marker in destination cell coordinates. Rotation is in radians.
    pub pos: [f32; 3],
    pub rot: [f32; 3],
}

impl Teleport {
    pub(super) fn read(data: &[u8]) -> Result<Self, EsmError> {
        let mut c = Cur::new(data);
        let mut read = || -> crate::bin::R<Self> {
            Ok(Self { door: c.u32()?, pos: c.vec3()?, rot: c.vec3()? })
        };
        let marker = read().map_err(|e| EsmError(format!("XTEL: {e}")))?;
        if !marker.pos.iter().chain(&marker.rot).all(|v| v.is_finite()) {
            return Err(EsmError("non-finite XTEL transform".into()));
        }
        Ok(marker)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Lighting {
    pub ambient: [u8; 3],
    pub directional: [u8; 3],
    /// Directional XY and Z rotations in degrees, as stored in Skyrim's CELL.
    pub rotation: [i32; 2],
    pub directional_fade: f32,
    pub template: Option<u32>,
}

impl Lighting {
    fn read(b: &[u8]) -> Result<Self, EsmError> {
        let mut c = Cur::new(b);
        let mut read = || -> crate::bin::R<Self> {
            let ambient = c.bytes(4)?[..3].try_into().unwrap();
            let directional = c.bytes(4)?[..3].try_into().unwrap();
            c.skip(12)?; // fog RGB, near, far
            let xy = c.i32()?;
            // The oldest 24-byte XCLL ends immediately after XY rotation.
            let (z, fade) = if b.len() == 24 { (0, 1.0) } else { (c.i32()?, c.f32()?) };
            Ok(Self { ambient, directional, rotation: [xy, z], directional_fade: fade, template: None })
        };
        read().map_err(|e| EsmError(format!("interior lighting: {e}")))
    }

    fn inherit(&mut self, parent: Self, mask: u32) {
        if mask & 0x01 != 0 { self.ambient = parent.ambient; }
        if mask & 0x02 != 0 { self.directional = parent.directional; }
        if mask & 0x20 != 0 { self.rotation = parent.rotation; }
        if mask & 0x40 != 0 { self.directional_fade = parent.directional_fade; }
    }
}

impl Index {
    pub fn interior_lighting(&self, p: &Plugin, cell: u32) -> Result<Lighting, EsmError> {
        let location = self.interiors.get(&cell).ok_or_else(|| EsmError(format!("unknown interior {cell:08x}")))?;
        let Item::Record(h) = p.item_at(location.rec)? else { return Err(EsmError("expected CELL".into())) };
        let data = p.record_data(&h)?;
        let fields = subrecords(&data);
        let local = sub(&fields, b"XCLL");
        let template = sub(&fields, b"LTMP").and_then(u32_of).filter(|&id| id != 0);
        let template_light = template.map(|id| {
            let h = self.lighting_templates.get(&id).ok_or_else(|| EsmError(format!("missing LGTM {id:08x}")))?;
            let bytes = p.record_data(h)?;
            let fields = subrecords(&bytes);
            Lighting::read(sub(&fields, b"DATA").ok_or_else(|| EsmError(format!("LGTM {id:08x} has no DATA")))?)
        }).transpose()?;
        let mut light = match local {
            Some(b) => Lighting::read(b)?,
            None => template_light.ok_or_else(|| EsmError(format!("CELL {cell:08x} has neither XCLL nor LTMP")))?,
        };
        if let (Some(b), Some(parent)) = (local, template_light) {
            // Skyrim XCLL has a per-field inheritance mask after light-fade end.
            let inherit = b.get(88..92).and_then(u32_of).unwrap_or(0);
            light.inherit(parent, inherit);
        }
        light.template = template;
        Ok(light)
    }

    /// Player-facing names by base form. English FULLs in Skyrim.esm are string IDs.
    /// Loose STRINGS win over the copy in Skyrim - Interface.bsa.
    pub fn item_names(&self, arch: &Archives, data: &Path, p: &Plugin) -> Result<HashMap<u32, String>, Box<dyn Error>> {
        let Item::Record(header) = p.item_at(0)? else { return Err("expected a TES4 header".into()) };
        let mut strings = HashMap::new();
        let localized = header.flags & 0x80 != 0;
        if localized {
            let stem = Path::new(&p.name).file_stem().and_then(|s| s.to_str()).ok_or("invalid plugin filename")?;
            let name = format!("{stem}_English.STRINGS");
            let bytes = match fs::read(data.join("Strings").join(&name)) {
                Ok(b) => b,
                Err(e) if e.kind() == io::ErrorKind::NotFound => arch.read(&format!(r"Strings\{name}"))?
                    .ok_or_else(|| format!("missing {name} in Data and archives"))?,
                Err(e) => return Err(e.into()),
            };
            strings = string_table(&bytes)?;
        }
        let mut result = HashMap::new();
        for (&id, h) in &self.item_records {
            let data = p.record_data(h)?;
            let fields = subrecords(&data);
            let Some(full) = sub(&fields, b"FULL") else { continue };
            let name = if localized {
                let key = u32_of(full).ok_or_else(|| format!("short FULL on {id:08x}"))?;
                if key == 0 { continue; }
                let Some(name) = strings.get(&key) else {
                    eprintln!("kiln: missing STRINGS ID {key} for item {id:08x}");
                    continue;
                };
                name.clone()
            } else {
                display_text(full.split(|&v| v == 0).next().unwrap_or_default())
            };
            if !name.is_empty() { result.insert(id, name); }
        }
        Ok(result)
    }
}

pub fn takeable(tag: &[u8; 4]) -> bool {
    matches!(tag, b"MISC" | b"WEAP" | b"INGR" | b"ALCH" | b"BOOK" | b"KEYM" | b"SCRL" | b"SLGM" | b"AMMO")
}

#[cfg(test)]
mod tests {
    use super::Lighting;

    #[test]
    fn cell_inherits_each_lighting_field_independently() {
        let local = Lighting { ambient: [0; 3], directional: [0; 3], rotation: [0; 2], directional_fade: 0.0, template: None };
        let parent = Lighting { ambient: [1; 3], directional: [2; 3], rotation: [3; 2], directional_fade: 4.0, template: None };
        for mask in [0, 1, 2, 32, 64, 0x9f, 0x7ff] {
            let mut result = local;
            result.inherit(parent, mask);
            assert_eq!(result.ambient == parent.ambient, matches!(mask, 1 | 0x9f | 0x7ff));
            assert_eq!(result.directional == parent.directional, matches!(mask, 2 | 0x9f | 0x7ff));
            assert_eq!(result.rotation == parent.rotation, matches!(mask, 32 | 0x7ff));
            assert_eq!(result.directional_fade == parent.directional_fade, matches!(mask, 64 | 0x7ff));
        }
    }
}

fn string_table(bytes: &[u8]) -> Result<HashMap<u32, String>, Box<dyn Error>> {
    let mut c = Cur::new(bytes);
    let count = c.u32()? as usize;
    let size = c.u32()? as usize;
    let mut directory = Cur::new(c.bytes(count.checked_mul(8).ok_or("STRINGS directory overflow")?)?);
    let data = c.bytes(size)?;
    let mut strings = HashMap::with_capacity(count);
    for _ in 0..count {
        let id = directory.u32()?;
        let offset = directory.u32()? as usize;
        let text = data.get(offset..).ok_or("STRINGS offset outside data")?;
        let end = text.iter().position(|&b| b == 0).ok_or("unterminated STRINGS entry")?;
        strings.insert(id, display_text(&text[..end]));
    }
    Ok(strings)
}

fn display_text(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) { return s.to_owned(); }
    // Original English strings use Windows-1252 for punctuation and accented letters.
    const HIGH: [char; 32] = ['€','�','‚','ƒ','„','…','†','‡','ˆ','‰','Š','‹','Œ','�','Ž','�',
        '�','‘','’','“','”','•','–','—','˜','™','š','›','œ','�','ž','Ÿ'];
    bytes.iter().map(|&b| if (0x80..0xa0).contains(&b) { HIGH[(b - 0x80) as usize] } else { b as char }).collect()
}

//! ECZN layout in xEdit dev-4.1.5, [wbRecord(ECZN) in wbDefinitionsTES5.pas](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.5/Core/wbDefinitionsTES5.pas).
use super::*;

pub(super) const CONSUMED: &[Tag] = &[*b"EDID", *b"DATA"];
pub(super) const IGNORED: &[Tag] = &[];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneFlags(pub u8);

impl ZoneFlags {
    pub fn never_resets(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn match_pc_below_minimum_level(self) -> bool {
        self.0 & 2 != 0
    }
    pub fn disable_combat_boundary(self) -> bool {
        self.0 & 4 != 0
    }
}

/// xEdit permits DATA to end after the two links. RiverwoodZone in Skyrim.esm
/// has this eight-byte form. Missing level limits remain absent.
#[derive(Debug, Default)]
pub struct EncounterZone {
    pub form: u32,
    pub editor_id: Option<String>,
    /// NPC_ or FACT.
    pub owner: Link,
    /// LCTN.
    pub location: Link,
    pub rank: Option<i8>,
    pub min_level: Option<i8>,
    pub flags: Option<ZoneFlags>,
    /// A stored zero means no upper level cap. None means the field was absent.
    pub max_level: Option<i8>,
}

pub(super) fn decode(f: &mut Fields<'_>) -> R<EncounterZone> {
    let mut zone = EncounterZone {
        form: f.id,
        ..Default::default()
    };
    let mut has_data = false;
    for (tag, b) in f.all {
        match tag {
            b"EDID" => zone.editor_id = Some(crate::bin::latin1(b)),
            b"DATA" => {
                has_data = true;
                if !(8..=12).contains(&b.len()) {
                    f.audit
                        .damaged(tag, format!("expected 8 to 12 bytes, found {}", b.len()), b);
                    continue;
                }
                for (slot, offset, types) in [
                    (&mut zone.owner, 0, &[b"NPC_", b"FACT"][..]),
                    (&mut zone.location, 4, &[b"LCTN"][..]),
                ] {
                    match f.link(tag, num(b, offset), types) {
                        Ok(link) => *slot = link,
                        Err(err) => f
                            .audit
                            .damaged(tag, err.to_string(), &b[offset..offset + 4]),
                    }
                }
                zone.rank = b.get(8).map(|&v| v as i8);
                zone.min_level = b.get(9).map(|&v| v as i8);
                zone.flags = b.get(10).map(|&v| ZoneFlags(v));
                zone.max_level = b.get(11).map(|&v| v as i8);
                if let Some(unknown) = zone.flags.map(|v| v.0 & !7).filter(|&bits| bits != 0) {
                    f.audit.unknown(tag, "encounter-zone flag bits", &[unknown]);
                }
            }
            _ => {}
        }
    }
    if !has_data {
        f.audit.issues.push("missing ECZN DATA".into());
    }
    Ok(zone)
}

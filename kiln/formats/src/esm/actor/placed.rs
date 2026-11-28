//! ACHR layout: [xEdit dev-4.1.5, wbRefRecord(ACHR)](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.5/Core/wbDefinitionsTES5.pas#L5278-L5373).
use super::*;
use crate::esm::{REC_DISABLED, REC_PERSISTENT};

pub(super) const CONSUMED: &[Tag] = &[
    *b"EDID", *b"VMAD", *b"NAME", *b"DATA", *b"XSCL", *b"XESP", *b"XLKR", *b"XLRT", *b"XLCN",
    *b"XEZN", *b"XLCM", *b"XOWN", *b"XRNK", *b"XMRC", *b"XCNT", *b"INAM", *b"TNAM", *b"PDTO",
    *b"XAPR", *b"XLRL", *b"XHOR", *b"XEMI", *b"XMBR",
];
// Ragdoll, legacy patrol script bytes, patrol timing/markers and rendering hints.
pub(super) const IGNORED: &[Tag] = &[
    *b"XRGD", *b"XRGB", *b"XPRD", *b"XPPA", *b"SCHR", *b"SCDA", *b"SCTX", *b"QNAM", *b"SCRO",
    *b"XRDS", *b"XHLP", *b"XAPD", *b"XCLP", *b"XIS2", *b"XHTW", *b"XFVC", *b"XIBS",
];
const REFS: &[&Tag] = &[
    b"PLYR", b"ACHR", b"REFR", b"PGRE", b"PHZD", b"PMIS", b"PARW", b"PBAR", b"PBEA", b"PCON",
    b"PFLA",
];

#[derive(Debug, PartialEq, Eq)]
pub enum LevelModifier {
    Easy,
    Medium,
    Hard,
    VeryHard,
    Unknown([u8; 4]),
}

#[derive(Debug, PartialEq, Eq)]
pub struct LinkedReference {
    pub keyword: Link,
    pub reference: Link,
}

#[derive(Debug, PartialEq)]
pub struct EnableParent {
    pub reference: Link,
    pub inverted: bool,
    pub pop_in: bool,
}

#[derive(Debug, Default)]
pub struct PlacedActor {
    pub form: u32,
    pub editor_id: Option<String>,
    pub base: Link,
    pub cell: Link,
    pub world: Link,
    /// Game units and radians. An absent or damaged DATA has no pose.
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 3]>,
    pub scale: f32,
    pub record_flags: u32,
    pub persistent: bool,
    pub initially_disabled: bool,
    /// ACHR record-header bit 9. The placed actor begins as a corpse.
    pub starts_dead: bool,
    pub enable_parent: Option<EnableParent>,
    pub linked: Vec<LinkedReference>,
    pub location_types: Vec<Link>,
    pub persistent_location: Link,
    pub encounter_zone: Link,
    pub level_modifier: Option<LevelModifier>,
    pub owner: Link,
    pub owner_rank: Option<i32>,
    pub merchant_container: Link,
    pub scripts: Option<script::Vmad>,
    pub stack_count: Option<i32>,
    /// Other resolved links, e.g. patrol idle/topic, activate parent, horse, and location.
    pub supporting_links: Vec<(Tag, Link)>,
}

fn level(f: &mut Fields<'_>, n: i32) -> LevelModifier {
    match n {
        0 => LevelModifier::Easy,
        1 => LevelModifier::Medium,
        2 => LevelModifier::Hard,
        3 => LevelModifier::VeryHard,
        _ => {
            let bytes = n.to_le_bytes();
            f.audit.unknown(b"XLCM", "level modifier", &bytes);
            LevelModifier::Unknown(bytes)
        }
    }
}

fn linked(f: &mut Fields<'_>, b: &[u8]) -> R<LinkedReference> {
    let (keyword, reference) = match b.len() {
        4 => (None, num(b, 0)), // Older layout stores only the reference.
        8 => (f.link(b"XLKR", num(b, 0), &[b"KYWD"])?, num(b, 4)),
        _ => {
            return Err(EsmError(format!(
                "XLKR has {} bytes, expected 4 or 8",
                b.len()
            )))
        }
    };
    Ok(LinkedReference {
        keyword,
        reference: f.link(b"XLKR", reference, REFS)?,
    })
}

pub(super) fn decode(f: &mut Fields<'_>) -> R<PlacedActor> {
    let flags = f.rec.header.flags;
    let mut a = PlacedActor {
        form: f.id,
        cell: f.rec.cell,
        world: f.rec.world,
        scale: 1.,
        record_flags: flags,
        persistent: flags & REC_PERSISTENT != 0,
        initially_disabled: flags & REC_DISABLED != 0,
        starts_dead: flags & (1 << 9) != 0,
        ..Default::default()
    };
    if let Some(cell) = a.cell {
        f.audit.visit(f.ix, Some(cell));
        f.check_type(b"CELL", Some(cell), &[b"CELL"]);
    }
    if let Some(world) = a.world {
        f.audit.visit(f.ix, Some(world));
        f.check_type(b"WRLD", Some(world), &[b"WRLD"]);
    }
    // Reuse loot's placement projection. Its public API decodes the whole record
    // at once, so recover its small scalar fields individually on a damaged ACHR.
    let projected = match f.loot() {
        Ok(record) => {
            let loot::LootKind::Placed(p) = record.kind else {
                unreachable!()
            };
            a.base = p.base.map(|b| b.id);
            a.level_modifier = p.level_modifier.map(|n| level(f, n));
            a.encounter_zone = p.encounter_zone;
            a.owner = p.owner;
            a.owner_rank = p.faction_rank;
            a.stack_count = p.stack_count;
            f.check_type(b"NAME", a.base, &[b"NPC_"]);
            f.check_type(b"XEZN", a.encounter_zone, &[b"ECZN"]);
            f.check_type(b"XOWN", a.owner, &[b"FACT", b"ACHR", b"NPC_"]);
            true
        }
        Err(_) => false,
    };
    for (tag, b) in f.all {
        let result = (|| -> R<()> {
            let scalar = || exact::<4>(tag, b).map(u32::from_le_bytes);
            match tag {
                b"EDID" => a.editor_id = Some(latin1(b)),
                b"NAME" if !projected => a.base = f.link(tag, scalar()?, &[b"NPC_"])?,
                b"XOWN" if !projected => {
                    a.owner = f.link(tag, scalar()?, &[b"FACT", b"ACHR", b"NPC_"])?
                }
                b"XEZN" if !projected => a.encounter_zone = f.link(tag, scalar()?, &[b"ECZN"])?,
                b"XLCM" if !projected => a.level_modifier = Some(level(f, scalar()? as i32)),
                b"XRNK" if !projected => a.owner_rank = Some(scalar()? as i32),
                b"XCNT" if !projected => a.stack_count = Some(scalar()? as i32),
                b"DATA" => {
                    exact::<24>(tag, b)?;
                    a.position = Some([float(b, 0), float(b, 4), float(b, 8)]);
                    a.rotation = Some([float(b, 12), float(b, 16), float(b, 20)]);
                }
                b"XSCL" => a.scale = f32::from_bits(scalar()?),
                b"XESP" => {
                    exact::<8>(tag, b)?;
                    if b[4] & !3 != 0 {
                        f.audit.unknown(tag, "enable parent flag bits", &b[4..5]);
                    }
                    a.enable_parent = Some(EnableParent {
                        reference: f.link(tag, num(b, 0), REFS)?,
                        inverted: b[4] & 1 != 0,
                        pop_in: b[4] & 2 != 0,
                    });
                }
                b"XLKR" => a.linked.push(linked(f, b)?),
                b"XLRT" => {
                    let mut words = b.chunks_exact(4);
                    for w in &mut words {
                        match f.link(tag, num(w, 0), &[b"LCRT"]) {
                            Ok(id) => a.location_types.push(id),
                            Err(e) => f.audit.damaged(tag, e.to_string(), w),
                        }
                    }
                    if !words.remainder().is_empty() {
                        f.audit.damaged(
                            tag,
                            "truncated location ref type".into(),
                            words.remainder(),
                        );
                    }
                }
                b"XLCN" => a.persistent_location = f.link(tag, scalar()?, &[b"LCTN"])?,
                b"XMRC" => a.merchant_container = f.link(tag, scalar()?, &[b"REFR"])?,
                b"VMAD" => a.scripts = Some(f.vmad(b)?),
                b"XAPR" => {
                    exact::<8>(tag, b)?;
                    a.supporting_links
                        .push((*tag, f.link(tag, num(b, 0), REFS)?));
                }
                b"PDTO" => {
                    exact::<8>(tag, b)?;
                    match num(b, 0) {
                        0 => a
                            .supporting_links
                            .push((*tag, f.link(tag, num(b, 4), &[b"DIAL"])?)),
                        1 => (), // Four-character topic subtype, not a FormID.
                        _ => f.audit.unknown(tag, "patrol topic union", b),
                    }
                }
                b"INAM" | b"TNAM" | b"XLRL" | b"XHOR" | b"XEMI" | b"XMBR" => {
                    let types: &[&Tag] = match tag {
                        b"INAM" => &[b"IDLE"],
                        b"TNAM" => &[b"DIAL"],
                        b"XLRL" => &[b"LCRT", b"LCTN"],
                        b"XHOR" => &[b"ACHR"],
                        b"XEMI" => &[b"LIGH", b"REGN"],
                        _ => &REFS[2..],
                    };
                    a.supporting_links
                        .push((*tag, f.link(tag, scalar()?, types)?));
                }
                b"XPRD" | b"XRDS" | b"XHLP" | b"XHTW" | b"XFVC" => {
                    exact::<4>(tag, b)?;
                }
                b"XAPD" => {
                    exact::<1>(tag, b)?;
                }
                b"XCLP" => {
                    exact::<8>(tag, b)?;
                }
                b"XPPA" | b"XIS2" | b"XIBS" => {
                    exact::<0>(tag, b)?;
                }
                _ => (),
            }
            Ok(())
        })();
        if let Err(e) = result {
            f.audit.damaged(tag, e.to_string(), b);
        }
    }
    Ok(a)
}

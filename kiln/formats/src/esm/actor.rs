//! Actor data from live winners. Form links are session IDs, and an on-disk zero is null.
use super::{
    loot, merged_records::checked_subrecords, script, EsmError, MergedIndex, MergedRecord,
    REC_DELETED,
};
use crate::bin::latin1;
use std::{cell::RefCell, collections::BTreeSet};

mod placed;
pub use placed::{EnableParent, LevelModifier, LinkedReference, PlacedActor};
mod class;
pub use class::{Class, ClassData, Skill, TrainingSkill};
mod npc;
pub use npc::*;
mod zone;
pub use zone::{EncounterZone, ZoneFlags};
mod suppliers;
pub use suppliers::{CategoryChain, RosterIndex, Suppliers, CATEGORIES};

pub type Tag = [u8; 4];
pub use loot::Link;
type R<T> = Result<T, EsmError>;

#[derive(Debug, PartialEq)]
pub struct Preserved {
    pub tag: Tag,
    pub reason: String,
    pub bytes: Vec<u8>,
}

#[derive(Default, Debug)]
pub struct Audit {
    pub links: usize,
    pub nulls: usize,
    pub missing: Vec<u32>,
    pub issues: Vec<String>,
    pub unknown: Vec<Preserved>,
    pub damaged: Vec<Preserved>,
    pub unclassified: Vec<Preserved>,
}
impl Audit {
    fn unknown(&mut self, tag: &Tag, reason: &str, bytes: &[u8]) {
        self.unknown.push(Preserved {
            tag: *tag,
            reason: reason.into(),
            bytes: bytes.into(),
        });
    }
    fn damaged(&mut self, tag: &Tag, reason: String, bytes: &[u8]) {
        self.damaged.push(Preserved {
            tag: *tag,
            reason,
            bytes: bytes.into(),
        });
    }
    fn visit(&mut self, ix: &MergedIndex, form: Link) {
        match form {
            None => self.nulls += 1,
            Some(id)
                if ix
                    .get(id)
                    .is_some_and(|r| r.header.flags & REC_DELETED == 0) =>
            {
                self.links += 1
            }
            Some(id) => self.missing.push(id),
        }
    }
}

#[derive(Debug)]
pub struct Decoded<T> {
    pub value: T,
    pub audit: Audit,
}

pub fn tags(kind: &Tag) -> Option<(&'static [Tag], &'static [Tag])> {
    match kind {
        b"ACHR" => Some((placed::CONSUMED, placed::IGNORED)),
        b"NPC_" => Some((npc::CONSUMED, npc::IGNORED)),
        b"CLAS" => Some((class::CONSUMED, class::IGNORED)),
        b"ECZN" => Some((zone::CONSUMED, zone::IGNORED)),
        _ => None,
    }
}

struct Fields<'a> {
    ix: &'a MergedIndex,
    rec: &'a MergedRecord,
    id: u32,
    all: &'a [(Tag, &'a [u8])],
    audit: Audit,
}
impl Fields<'_> {
    fn text(&self, tag: &Tag, b: &[u8], table: loot::Table) -> R<loot::Text> {
        if self.ix.order().plugins()[self.rec.contributor].header.flags & 0x80 != 0 {
            Ok(loot::Text::Localized {
                contributor: self.rec.contributor,
                table,
                id: u32::from_le_bytes(exact(tag, b)?),
            })
        } else {
            Ok(loot::Text::Inline(b.to_vec()))
        }
    }
    fn check_type(&mut self, tag: &Tag, form: Link, types: &[&Tag]) {
        let Some(id) = form else { return };
        let Some(target) = self
            .ix
            .get(id)
            .filter(|r| r.header.flags & REC_DELETED == 0)
        else {
            return;
        };
        if !types.is_empty() && !types.contains(&&target.header.tag) {
            self.audit.issues.push(format!(
                "{} target {id:08X} has type {}, expected {}",
                latin1(tag),
                latin1(&target.header.tag),
                types
                    .iter()
                    .map(|t| latin1(*t))
                    .collect::<Vec<_>>()
                    .join("/")
            ));
        }
    }
    fn link(&mut self, tag: &Tag, raw: u32, types: &[&Tag]) -> R<Link> {
        let form = self.ix.resolve(self.rec, raw)?.map(|f| f.global);
        self.audit.visit(self.ix, form);
        self.check_type(tag, form, types);
        Ok(form)
    }
    fn loot(&mut self) -> R<loot::LootRecord> {
        let ix = self.ix;
        // Stage the audit with the aggregate. A malformed loot record may have to
        // recover its entries individually and must not count those links twice.
        let counts = RefCell::new(Audit::default());
        let visit = |link| {
            counts.borrow_mut().visit(ix, link);
            Ok(())
        };
        let mut record = if &self.rec.header.tag == b"ACHR" {
            // ACHR permits a placed actor as owner in xEdit. Check its three
            // projected link types in placed::decode using the translated IDs.
            loot::read_with_links(ix, self.id, visit)?
        } else {
            loot::read_audited(ix, self.id, visit, |_| {})?
        };
        let counts = counts.into_inner();
        self.audit.links += counts.links;
        self.audit.nulls += counts.nulls;
        self.audit.missing.extend(counts.missing);
        self.audit.issues.append(&mut record.issues);
        Ok(record)
    }
    fn vmad(&mut self, bytes: &[u8]) -> R<script::Vmad> {
        let vm = self
            .ix
            .vmad(self.rec, bytes)
            .map_err(|e| EsmError(e.to_string()))?;
        for script in &vm.scripts {
            for p in &script.properties {
                for v in &p.values {
                    if let script::Value::Object(o) = v {
                        self.audit.visit(self.ix, o.form);
                    }
                }
            }
        }
        if let Some(issue) = vm.issue() {
            self.audit.unknown(b"VMAD", &issue, bytes);
        }
        Ok(vm)
    }
}

fn exact<const N: usize>(tag: &Tag, b: &[u8]) -> R<[u8; N]> {
    b.try_into().map_err(|_| {
        EsmError(format!(
            "{} has {} bytes, expected {N}",
            latin1(tag),
            b.len()
        ))
    })
}
fn num(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn word(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}
fn float(b: &[u8], at: usize) -> f32 {
    f32::from_bits(num(b, at))
}

fn read<T>(
    ix: &MergedIndex,
    id: u32,
    kind: &Tag,
    decode: impl FnOnce(&mut Fields<'_>) -> R<T>,
) -> R<Decoded<T>> {
    let rec = ix
        .get(id)
        .filter(|r| r.header.tag == *kind && r.header.flags & REC_DELETED == 0)
        .ok_or_else(|| EsmError(format!("no live {} {id:08X}", latin1(kind))))?;
    let data = ix.data(rec)?;
    let all = checked_subrecords(&data)?;
    let mut f = Fields {
        ix,
        rec,
        id,
        all: &all,
        audit: Audit::default(),
    };
    let (consumed, ignored) = tags(kind).expect("supported actor record");
    let mut seen = BTreeSet::new();
    for &(tag, bytes) in &all {
        if !consumed.contains(&tag) && !ignored.contains(&tag) {
            f.audit.unclassified.push(Preserved {
                tag,
                reason: "unclassified tag".into(),
                bytes: bytes.into(),
            });
        } else if !seen.insert(tag) && !repeatable(kind, &tag) {
            f.audit
                .issues
                .push(format!("unexpected repeated {}", latin1(&tag)));
        }
    }
    Ok(Decoded {
        value: decode(&mut f)?,
        audit: f.audit,
    })
}

fn repeatable(kind: &Tag, tag: &Tag) -> bool {
    match kind {
        b"ACHR" => matches!(tag, b"XLKR" | b"XAPR" | b"PDTO"),
        b"NPC_" => matches!(
            tag,
            b"SNAM"
                | b"SPLO"
                | b"DSTD"
                | b"DMDL"
                | b"DMDT"
                | b"DMDS"
                | b"DSTF"
                | b"ATKD"
                | b"ATKE"
                | b"PRKR"
                | b"CNTO"
                | b"COED"
                | b"PKID"
                | b"PNAM"
                | b"CSDT"
                | b"CSDI"
                | b"CSDC"
                | b"TINI"
                | b"TINC"
                | b"TINV"
                | b"TIAS"
        ),
        _ => false,
    }
}

pub fn placed(ix: &MergedIndex, id: u32) -> R<Decoded<PlacedActor>> {
    read(ix, id, b"ACHR", placed::decode)
}
pub fn zone(ix: &MergedIndex, id: u32) -> R<Decoded<EncounterZone>> {
    read(ix, id, b"ECZN", zone::decode)
}
pub fn class(ix: &MergedIndex, id: u32) -> R<Decoded<Class>> {
    read(ix, id, b"CLAS", class::decode)
}
pub fn npc(ix: &MergedIndex, id: u32) -> R<Decoded<Npc>> {
    read(ix, id, b"NPC_", npc::decode)
}

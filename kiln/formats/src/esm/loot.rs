//! Loot fields from winning Skyrim records. Form links are session-global IDs, with
//! on-disk zero represented by None. The supplying record owns its localized strings.
//! Layouts: [xEdit Skyrim definitions](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas).
mod audit;
pub use audit::TagIssue;
mod groups;
pub use groups::*;
mod item_links;
mod items;
pub use items::*;
mod lists;
pub use lists::*;
mod walk;
pub use walk::{actor_sources, outcomes};
mod weapon;
pub use weapon::*;

use super::{
    merged_records::checked_subrecords, sub, EsmError, MergedIndex, MergedRecord, REC_DELETED,
};
use crate::bin::latin1;
use std::cell::RefCell;

pub type Link = Option<u32>;
type R<T> = Result<T, EsmError>;
type TargetTypes = &'static [&'static [u8; 4]];

/// Supplier-local table containing a localized field's string ID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Table {
    Strings,
    DlStrings,
    IlStrings,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    Localized {
        contributor: usize,
        table: Table,
        id: u32,
    },
    Inline(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawField {
    /// Position among subrecords, including those handled by other readers.
    pub index: usize,
    pub tag: [u8; 4],
    pub bytes: Vec<u8>,
}

/// A model, destruction, art, impact or sound link. The subrecord index and byte
/// offset distinguish repeated textures and the two links in a destruction stage.
/// Alternate textures target TXST. DSTD offsets 8/12 target EXPL/DEBR.
/// BIDS and WEAP INAM target IPDS, BAMT targets MATT, EFSD targets EFSH,
/// WEAP WNAM targets STAT and its sound fields target SNDR. SCRL MDOB carries a menu display object.
#[derive(Debug, PartialEq)]
pub struct SupportingLink {
    pub tag: [u8; 4],
    pub subrecord: usize,
    pub offset: usize,
    pub form: Link,
}

#[derive(Debug)]
pub struct LootRecord {
    /// Recoverable problems in this record, in addition to the readable fields.
    pub issues: Vec<String>,
    pub supporting_links: Vec<SupportingLink>,
    pub editor_id: Option<String>,
    pub name: Option<Text>,
    /// KWDA entries target KYWD.
    pub keywords: Vec<Link>,
    /// In file order, so the quest readers can recover script and condition groups.
    pub raw: Vec<RawField>,
    pub kind: LootKind,
}

#[derive(Debug)]
pub enum LootKind {
    Leveled(LeveledList),
    Container(Container),
    Actor {
        /// ACBS inheritance categories. A missing ACBS supplies no category flags.
        template_flags: TemplateFlags,
        /// TPLT points to NPC_ or LVLN.
        template: Link,
        /// INAM points to a death-item LVLI. DOFT and SOFT point to OTFT.
        death_item: Link,
        default_outfit: Link,
        sleep_outfit: Link,
        inventory: Vec<InventoryEntry>,
        factions: Vec<Membership>,
    },
    FormList(Vec<Link>),
    Keyword {
        color: Option<[u8; 4]>,
    },
    Faction(Faction),
    Global(Global),
    Placed(Placed),
    Cell {
        ownership: Ownership,
        /// XEZN points to ECZN.
        encounter_zone: Link,
    },
    Item(Item),
}

pub fn supports(tag: &[u8; 4]) -> bool {
    matches!(
        tag,
        b"LVLI"
            | b"LVLN"
            | b"CONT"
            | b"NPC_"
            | b"FLST"
            | b"KYWD"
            | b"FACT"
            | b"GLOB"
            | b"REFR"
            | b"ACHR"
            | b"CELL"
            | b"KEYM"
            | b"WEAP"
            | b"ARMO"
            | b"AMMO"
            | b"MISC"
            | b"ALCH"
            | b"INGR"
            | b"BOOK"
            | b"SCRL"
            | b"SLGM"
    )
}

struct Fields<'a> {
    ix: &'a MergedIndex,
    rec: &'a MergedRecord,
    all: &'a [([u8; 4], &'a [u8])],
    visit: &'a dyn Fn(Link) -> R<()>,
    audit_types: bool,
    issues: RefCell<Vec<String>>,
}

impl Fields<'_> {
    fn get(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        sub(self.all, tag)
    }
    // An empty type list is an unrestricted FormID in xEdit.
    fn visit_link(&self, tag: &[u8; 4], form: Link, types: TargetTypes) -> R<()> {
        (self.visit)(form)?;
        let Some(id) = form.filter(|_| self.audit_types && !types.is_empty()) else {
            return Ok(());
        };
        let Some(target) = self.ix.get(id) else {
            return Ok(());
        };
        if target.header.flags & REC_DELETED == 0 && !types.contains(&&target.header.tag) {
            self.issues.borrow_mut().push(format!(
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
        Ok(())
    }
    fn link(&self, tag: &[u8; 4], raw: u32, types: TargetTypes) -> R<Link> {
        let form = self.ix.resolve(self.rec, raw)?.map(|f| f.global);
        self.visit_link(tag, form, types)?;
        Ok(form)
    }
    fn form(&self, tag: &[u8; 4], types: TargetTypes) -> R<Link> {
        match self.get(tag) {
            Some(b) => self.link(tag, u32::from_le_bytes(exact(tag, b)?), types),
            None => Ok(None),
        }
    }
    fn integer(&self, tag: &[u8; 4]) -> R<Option<u32>> {
        self.get(tag)
            .map(|b| exact(tag, b).map(u32::from_le_bytes))
            .transpose()
    }
    fn required(&self, tag: &[u8; 4]) -> R<&[u8]> {
        self.get(tag)
            .ok_or_else(|| EsmError(format!("missing {}", latin1(tag))))
    }
    fn byte(&self, tag: &[u8; 4]) -> R<Option<u8>> {
        self.get(tag)
            .map(|b| exact(tag, b).map(|[v]| v))
            .transpose()
    }
    fn text(&self, tag: &[u8; 4], b: &[u8], table: Table) -> R<Text> {
        if self.ix.order().plugins()[self.rec.contributor].header.flags & 0x80 != 0 {
            Ok(Text::Localized {
                contributor: self.rec.contributor,
                table,
                id: u32::from_le_bytes(exact(tag, b)?),
            })
        } else {
            Ok(Text::Inline(b.to_vec()))
        }
    }
}

fn size(tag: &[u8; 4], b: &[u8], allowed: &[usize]) -> R<()> {
    if allowed.contains(&b.len()) {
        Ok(())
    } else {
        Err(EsmError(format!(
            "{} has {} bytes, expected {allowed:?}",
            latin1(tag),
            b.len()
        )))
    }
}
fn exact<const N: usize>(tag: &[u8; 4], b: &[u8]) -> R<[u8; N]> {
    size(tag, b, &[N])?;
    Ok(b.try_into().unwrap())
}
// Callers check the enclosing structure's entire width before reading fixed offsets.
fn word(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}
fn num(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn float(b: &[u8], at: usize) -> f32 {
    f32::from_bits(num(b, at))
}

/// Values recovered from a query, with diagnostics for skipped or inconsistent data.
#[derive(Debug, Default)]
pub struct LootValues<T> {
    pub values: Vec<T>,
    pub issues: Vec<String>,
}

impl Fields<'_> {
    fn check_count(&self, tag: &[u8; 4], declared: Option<usize>, actual: usize) {
        if let Some(n) = declared.filter(|n| *n != actual) {
            self.issues.borrow_mut().push(format!(
                "{} declares {n} entries, found {actual}",
                latin1(tag)
            ));
        }
    }
}

/// Decode one live winning record. Validate subrecord framing through the last byte,
/// including subrecords whose contents belong to another reader.
pub fn read(ix: &MergedIndex, id: u32) -> R<LootRecord> {
    read_with_links(ix, id, |_| Ok(()))
}

/// As read(), also visiting each on-disk form link in the decoded fields, including
/// explicit nulls. An audit can check winner existence independently of translation.
pub fn read_with_links(ix: &MergedIndex, id: u32, visit: impl Fn(Link) -> R<()>) -> R<LootRecord> {
    with_fields(ix, id, &visit, |f| f.decode())
}

/// Visit unknown and unexpected repeated tags before decoding the payload, so a
/// malformed field cannot hide a schema finding elsewhere in the same record.
/// Live targets of the wrong type are recorded in the returned issues. The link
/// visitor counts missing targets, including unresolved owners of COED unions.
pub fn read_audited(
    ix: &MergedIndex,
    id: u32,
    visit: impl Fn(Link) -> R<()>,
    mut report: impl FnMut(TagIssue),
) -> R<LootRecord> {
    with_fields(ix, id, &visit, |f| {
        f.audit_types = true;
        audit::inspect(&f.rec.header.tag, f.all, &mut report);
        f.decode()
    })
}

fn with_fields<T>(
    ix: &MergedIndex,
    id: u32,
    visit: &dyn Fn(Link) -> R<()>,
    decode: impl FnOnce(&mut Fields<'_>) -> R<T>,
) -> R<T> {
    let rec = ix
        .get(id)
        .filter(|r| r.header.flags & REC_DELETED == 0)
        .ok_or_else(|| EsmError(format!("no live record {id:08X}")))?;
    let data = ix.data(rec)?;
    let all = checked_subrecords(&data)?;
    decode(&mut Fields {
        ix,
        rec,
        all: &all,
        issues: RefCell::default(),
        visit,
        audit_types: false,
    })
}

impl Fields<'_> {
    fn decode(&self) -> R<LootRecord> {
        let kind = match &self.rec.header.tag {
            b"LVLI" | b"LVLN" => LootKind::Leveled(self.leveled()?),
            b"CONT" => LootKind::Container(self.container()?),
            b"NPC_" => LootKind::Actor {
                template_flags: self.template_flags()?,
                template: self.form(b"TPLT", &[b"LVLN", b"NPC_"])?,
                death_item: self.form(b"INAM", &[b"LVLI"])?,
                default_outfit: self.form(b"DOFT", &[b"OTFT"])?,
                sleep_outfit: self.form(b"SOFT", &[b"OTFT"])?,
                inventory: self.inventory()?,
                factions: self.memberships()?,
            },
            b"FLST" => LootKind::FormList(self.forms(b"LNAM", &[])?),
            b"KYWD" => LootKind::Keyword {
                color: self.get(b"CNAM").map(|b| exact(b"CNAM", b)).transpose()?,
            },
            b"FACT" => LootKind::Faction(self.faction()?),
            b"GLOB" => LootKind::Global(self.global()?),
            b"CELL" => LootKind::Cell {
                ownership: self.ownership()?,
                encounter_zone: self.form(b"XEZN", &[b"ECZN"])?,
            },
            b"REFR" | b"ACHR" => LootKind::Placed(self.placed()?),
            b"KEYM" | b"WEAP" | b"ARMO" | b"AMMO" | b"MISC" | b"ALCH" | b"INGR" | b"BOOK"
            | b"SCRL" | b"SLGM" => LootKind::Item(self.item()?),
            tag => return Err(EsmError(format!("unsupported loot record {}", latin1(tag)))),
        };
        let raw = self
            .all
            .iter()
            .enumerate()
            .filter(|(_, (tag, _))| matches!(tag, b"VMAD" | b"CITC" | b"CTDA" | b"CIS1" | b"CIS2"))
            .map(|(index, (tag, b))| RawField {
                index,
                tag: *tag,
                bytes: b.to_vec(),
            })
            .collect();
        Ok(LootRecord {
            editor_id: self.get(b"EDID").map(latin1),
            keywords: self.keywords()?,
            supporting_links: self.supporting_links()?,
            name: self
                .get(b"FULL")
                .map(|b| self.text(b"FULL", b, Table::Strings))
                .transpose()?,
            raw,
            kind,
            issues: self.issues.take(),
        })
    }
}

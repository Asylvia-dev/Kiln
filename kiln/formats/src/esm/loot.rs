//! Loot fields from winning Skyrim records. Form links are session-global IDs, with
//! on-disk zero represented by None. The supplying record owns its localized strings.
//! Layouts: [xEdit Skyrim definitions](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas).
mod groups;
pub use groups::*;
mod items;
pub use items::*;
mod lists;
pub use lists::*;

use super::{
    merged_records::checked_subrecords, sub, EsmError, MergedIndex, MergedRecord, REC_DELETED,
};
use crate::bin::latin1;

pub type Link = Option<u32>;
type R<T> = Result<T, EsmError>;

#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    Localized { contributor: usize, id: u32 },
    Inline(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawField {
    /// Position among subrecords, including those handled by other readers.
    pub index: usize,
    pub tag: [u8; 4],
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct LootRecord {
    pub editor_id: Option<String>,
    pub name: Option<Text>,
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
}

impl Fields<'_> {
    fn get(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        sub(self.all, tag)
    }
    fn link(&self, raw: u32) -> R<Link> {
        Ok(self.ix.resolve(self.rec, raw)?.map(|f| f.global))
    }
    fn form(&self, tag: &[u8; 4]) -> R<Link> {
        match self.get(tag) {
            Some(b) => self.link(u32::from_le_bytes(exact(tag, b)?)),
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
    fn text(&self, tag: &[u8; 4], b: &[u8]) -> R<Text> {
        if self.ix.order().plugins()[self.rec.contributor].header.flags & 0x80 != 0 {
            Ok(Text::Localized {
                contributor: self.rec.contributor,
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

fn check_count(tag: &[u8; 4], declared: Option<usize>, actual: usize) -> R<()> {
    if declared.is_some_and(|n| n != actual) {
        return Err(EsmError(format!(
            "{} declares {} entries, found {actual}",
            latin1(tag),
            declared.unwrap()
        )));
    }
    Ok(())
}

/// Decode one live winning record. Validate subrecord framing through the last byte,
/// including subrecords whose contents belong to another reader.
pub fn read(ix: &MergedIndex, id: u32) -> R<LootRecord> {
    let rec = ix
        .get(id)
        .filter(|r| r.header.flags & REC_DELETED == 0)
        .ok_or_else(|| EsmError(format!("no live record {id:08X}")))?;
    let data = ix.data(rec)?;
    let all = checked_subrecords(&data)?;
    let f = Fields { ix, rec, all: &all };
    let kind = match &rec.header.tag {
        b"LVLI" | b"LVLN" => LootKind::Leveled(f.leveled()?),
        b"CONT" => LootKind::Container(f.container()?),
        b"NPC_" => LootKind::Actor {
            inventory: f.inventory()?,
            factions: f.memberships()?,
        },
        b"FLST" => LootKind::FormList(f.forms(b"LNAM")?),
        b"KYWD" => LootKind::Keyword {
            color: f.get(b"CNAM").map(|b| exact(b"CNAM", b)).transpose()?,
        },
        b"FACT" => LootKind::Faction(f.faction()?),
        b"GLOB" => LootKind::Global(f.global()?),
        b"REFR" | b"ACHR" => LootKind::Placed(f.placed()?),
        b"KEYM" | b"WEAP" | b"ARMO" | b"AMMO" | b"MISC" | b"ALCH" | b"INGR" | b"BOOK" | b"SCRL"
        | b"SLGM" => LootKind::Item(f.item()?),
        tag => return Err(EsmError(format!("unsupported loot record {}", latin1(tag)))),
    };
    let raw = all
        .iter()
        .enumerate()
        .filter(|(_, (tag, _))| matches!(tag, b"VMAD" | b"CTDA" | b"CIS1" | b"CIS2"))
        .map(|(index, (tag, b))| RawField {
            index,
            tag: *tag,
            bytes: b.to_vec(),
        })
        .collect();
    Ok(LootRecord {
        editor_id: f.get(b"EDID").map(latin1),
        keywords: f.keywords()?,
        name: f.get(b"FULL").map(|b| f.text(b"FULL", b)).transpose()?,
        raw,
        kind,
    })
}

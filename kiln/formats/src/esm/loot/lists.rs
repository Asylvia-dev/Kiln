use super::*;

/// Inheritance categories in the NPC_ ACBS template word. Preserve unknown bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TemplateFlags(pub u16);
impl TemplateFlags {
    pub const TRAITS: u16 = 1;
    pub const STATS: u16 = 1 << 1;
    pub const FACTIONS: u16 = 1 << 2;
    pub const SPELL_LIST: u16 = 1 << 3;
    pub const AI_DATA: u16 = 1 << 4;
    pub const AI_PACKAGES: u16 = 1 << 5;
    pub const MODEL_ANIMATION: u16 = 1 << 6;
    pub const BASE_DATA: u16 = 1 << 7;
    pub const INVENTORY: u16 = 1 << 8;
    pub const SCRIPT: u16 = 1 << 9;
    pub const DEFAULT_PACKAGE_LIST: u16 = 1 << 10;
    pub const ATTACK_DATA: u16 = 1 << 11;
    pub const KEYWORDS: u16 = 1 << 12;

    pub fn uses(self, category: u16) -> bool {
        self.0 & category == category
    }
}

#[derive(Debug, PartialEq)]
pub enum OwnerRequirement {
    /// GLOB requirement for an NPC_ owner.
    Global(Link),
    Rank(i32),
    /// The union is unused when the owner is null.
    Unused(u32),
    /// Raw union word when the owner cannot determine its interpretation.
    Unknown(u32),
}

#[derive(Debug, PartialEq)]
pub struct EntryExtra {
    /// Normally NPC_ or FACT. Unexpected owner types are reported.
    pub owner: Link,
    pub requirement: OwnerRequirement,
    pub condition: f32,
}

#[derive(Debug, PartialEq)]
pub struct LeveledEntry {
    /// Zero-based LVLO position in the file, including skipped entries.
    pub ordinal: usize,
    pub level: u16,
    /// LVLN entries reference NPC_ or LVLN. LVLI entries reference items or another LVLI.
    pub form: Link,
    pub count: u16,
    pub extra: Option<EntryExtra>,
}

/// LVLF flags. The use-all and special-loot bits are defined for LVLI.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct LeveledFlags(pub u8);
impl LeveledFlags {
    pub fn all_levels_at_or_below_player(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn calculate_for_each_item(self) -> bool {
        self.0 & 2 != 0
    }
    pub fn use_all(self) -> bool {
        self.0 & 4 != 0
    }
    pub fn special_loot(self) -> bool {
        self.0 & 8 != 0
    }
}

#[derive(Debug)]
pub struct LeveledList {
    pub chance_none: u8,
    pub flags: LeveledFlags,
    /// GLOB.
    pub global: Link,
    pub entries: Vec<LeveledEntry>,
}

#[derive(Debug, PartialEq)]
pub struct InventoryEntry {
    pub item: Link,
    pub count: i32,
    pub extra: Option<EntryExtra>,
}

#[derive(Debug)]
pub struct Container {
    pub flags: u8,
    pub weight: f32,
    /// SNDR.
    pub open_sound: Link,
    /// SNDR.
    pub close_sound: Link,
    pub inventory: Vec<InventoryEntry>,
}

impl Fields<'_> {
    pub(super) fn template_flags(&self) -> R<TemplateFlags> {
        let Some(b) = self.get(b"ACBS") else {
            return Ok(TemplateFlags::default());
        };
        size(b"ACBS", b, &[24])?;
        Ok(TemplateFlags(word(b, 18)))
    }

    // CNTO and LVLO each have at most one immediately following COED.
    fn entries<T>(
        &self,
        tag: &[u8; 4],
        widths: &[usize],
        form_at: usize,
        make: impl Fn(usize, &[u8], Link, Option<EntryExtra>) -> T,
    ) -> R<Vec<T>> {
        let mut entries = Vec::new();
        let mut next_ordinal = 0;
        let types: TargetTypes = if &self.rec.header.tag == b"LVLN" {
            &[b"LVLN", b"NPC_"]
        } else {
            // LVLI/LVLO and CNTO both use inventory objects.
            &[
                b"ALCH", b"AMMO", b"APPA", b"ARMO", b"BOOK", b"INGR", b"KEYM", b"LIGH", b"LVLI",
                b"MISC", b"SCRL", b"SLGM", b"WEAP",
            ]
        };
        let mut fields = self.all.iter().enumerate().peekable();
        while let Some((i, (t, b))) = fields.next() {
            if t == b"COED" {
                self.issues.borrow_mut().push(format!(
                    "subrecord {i}: COED without preceding {}",
                    latin1(tag)
                ));
            }
            if t != tag {
                continue;
            }
            let ordinal = next_ordinal;
            next_ordinal += 1;
            let extra = fields.next_if(|(_, (t, _))| t == b"COED");
            if let Err(e) = size(tag, b, widths) {
                self.issues.borrow_mut().push(format!("subrecord {i}: {e}"));
                continue;
            }
            let Some(form) = self.entry_link(tag, i, num(b, form_at), types)? else {
                continue;
            };
            let extra = match extra {
                Some((j, (_, b))) => self.extra(j, b)?,
                None => None,
            };
            entries.push(make(ordinal, b, form, extra));
        }
        Ok(entries)
    }

    // Outer None means untranslatable; Some(None) is an explicit null on disk.
    // Visitor errors still propagate to an auditing caller.
    fn entry_link(
        &self,
        tag: &[u8; 4],
        index: usize,
        raw: u32,
        types: TargetTypes,
    ) -> R<Option<Link>> {
        match self.ix.resolve(self.rec, raw) {
            Ok(form) => {
                let link = form.map(|f| f.global);
                self.visit_link(tag, link, types)?;
                Ok(Some(link))
            }
            Err(e) => {
                self.issues.borrow_mut().push(format!(
                    "{} subrecord {index} form {raw:08X}: {e}",
                    latin1(tag)
                ));
                Ok(None)
            }
        }
    }

    // wbDefinitionsTES5.pas: CONT and NPC_ use the same signed stack layout.
    pub(super) fn inventory(&self) -> R<Vec<InventoryEntry>> {
        self.check_count(
            b"COCT",
            self.integer(b"COCT")?.map(|n| n as usize),
            self.all.iter().filter(|(t, _)| t == b"CNTO").count(),
        );
        self.entries(b"CNTO", &[8], 0, |_, b, item, extra| InventoryEntry {
            item,
            count: num(b, 4) as i32,
            extra,
        })
    }
    pub(super) fn container(&self) -> R<Container> {
        let data = self.required(b"DATA")?;
        size(b"DATA", data, &[5])?;
        Ok(Container {
            flags: data[0],
            weight: float(data, 1),
            open_sound: self.form(b"SNAM", &[b"SNDR"])?,
            close_sound: self.form(b"QNAM", &[b"SNDR"])?,
            inventory: self.inventory()?,
        })
    }
    // wbDefinitionsTES5.pas: wbCOED, shared by LVLO and CNTO.
    fn extra(&self, index: usize, b: &[u8]) -> R<Option<EntryExtra>> {
        if let Err(e) = size(b"COED", b, &[12]) {
            self.issues
                .borrow_mut()
                .push(format!("subrecord {index}: {e}"));
            return Ok(None);
        }
        let Some(owner) = self.entry_link(b"COED", index, num(b, 0), &[b"NPC_", b"FACT"])? else {
            return Ok(None);
        };
        let value = num(b, 4);
        let requirement = match owner {
            None => OwnerRequirement::Unused(value),
            Some(id) => match self
                .ix
                .get(id)
                .filter(|r| r.header.flags & REC_DELETED == 0)
                .map(|r| &r.header.tag)
            {
                Some(b"FACT") => OwnerRequirement::Rank(value as i32),
                Some(b"NPC_") => match self.entry_link(b"COED", index, value, &[b"GLOB"])? {
                    Some(link) => OwnerRequirement::Global(link),
                    None => OwnerRequirement::Unknown(value),
                },
                _ => {
                    // An audit already classified this owner as missing or the wrong type.
                    if !self.audit_types {
                        self.issues.borrow_mut().push(format!(
                            "COED subrecord {index}: owner {id:08X} is not a live NPC or faction"
                        ));
                    }
                    OwnerRequirement::Unknown(value)
                }
            },
        };
        Ok(Some(EntryExtra {
            owner,
            requirement,
            condition: float(b, 8),
        }))
    }

    // LVLI/LVLN both use xEdit's TwbGameDefCommon.wbLeveledListEntry. The count
    // and final padding are optional from member 3, and the default count is one.
    // An eight-byte LVLO ends immediately after its form. A stored zero is distinct.
    // https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsCommon.pas#L9107-L9121
    pub(super) fn leveled(&self) -> R<LeveledList> {
        self.check_count(
            b"LLCT",
            self.byte(b"LLCT")?.map(usize::from),
            self.all.iter().filter(|(t, _)| t == b"LVLO").count(),
        );
        let entries = self.entries(b"LVLO", &[8, 10, 12], 4, |ordinal, b, form, extra| {
            LeveledEntry {
                ordinal,
                level: word(b, 0),
                form,
                count: if b.len() >= 10 { word(b, 8) } else { 1 },
                extra,
            }
        })?;
        Ok(LeveledList {
            chance_none: self.byte(b"LVLD")?.unwrap_or(0),
            flags: LeveledFlags(self.byte(b"LVLF")?.unwrap_or(0)),
            global: self.form(b"LVLG", &[b"GLOB"])?,
            entries,
        })
    }
}

use super::*;

#[derive(Debug, PartialEq)]
pub enum OwnerRequirement {
    Global(Link),
    Rank(i32),
    /// The union is unused when the owner is null.
    Unused(u32),
}

#[derive(Debug, PartialEq)]
pub struct EntryExtra {
    pub owner: Link,
    pub requirement: OwnerRequirement,
    pub condition: f32,
}

#[derive(Debug, PartialEq)]
pub struct LeveledEntry {
    pub level: u16,
    pub form: Link,
    pub count: u16,
    pub extra: Option<EntryExtra>,
}

#[derive(Debug)]
pub struct LeveledList {
    pub chance_none: u8,
    pub flags: u8,
    pub global: Link,
    pub entries: Vec<LeveledEntry>,
}

impl Fields<'_> {
    // wbDefinitionsTES5.pas: wbCOED, shared by LVLO and CNTO.
    fn extra(&self, b: &[u8]) -> R<EntryExtra> {
        size(b"COED", b, &[12])?;
        let owner = self.link(num(b, 0))?;
        let value = num(b, 4);
        let requirement = match owner {
            None => OwnerRequirement::Unused(value),
            Some(id) => match self.ix.get(id).map(|r| &r.header.tag) {
                Some(b"FACT") => OwnerRequirement::Rank(value as i32),
                Some(b"NPC_") => OwnerRequirement::Global(self.link(value)?),
                _ => {
                    return Err(EsmError(format!(
                        "COED owner {id:08X} is not an NPC or faction"
                    )))
                }
            },
        };
        Ok(EntryExtra {
            owner,
            requirement,
            condition: float(b, 8),
        })
    }

    // wbDefinitionsTES5.pas: RegisterRecordDef(LVLI/LVLN), wbLeveledListEntry.
    pub(super) fn leveled(&self) -> R<LeveledList> {
        let mut entries = Vec::new();
        let mut fields = self.all.iter().peekable();
        while let Some((tag, b)) = fields.next() {
            if tag == b"COED" {
                return Err(EsmError("COED without preceding LVLO".into()));
            }
            if tag != b"LVLO" {
                continue;
            }
            size(tag, b, &[8, 10, 12])?;
            let extra = fields
                .next_if(|(t, _)| t == b"COED")
                .map(|(_, b)| self.extra(b))
                .transpose()?;
            entries.push(LeveledEntry {
                level: word(b, 0),
                form: self.link(num(b, 4))?,
                count: if b.len() >= 10 { word(b, 8) } else { 1 },
                extra,
            });
        }
        check_count(b"LLCT", self.byte(b"LLCT")?.map(usize::from), entries.len())?;
        Ok(LeveledList {
            chance_none: self.byte(b"LVLD")?.unwrap_or(0),
            flags: self.byte(b"LVLF")?.unwrap_or(0),
            global: self.form(b"LVLG")?,
            entries,
        })
    }
}

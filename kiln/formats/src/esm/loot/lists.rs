use super::*;
use std::collections::HashSet;

/// Each distinct concrete form reachable from an LVLI/LVLN, in first-entry DFS
/// order. Lists, shared sublists and leaves are visited at most once. A null entry
/// yields nothing. Levels, counts and chance remain available on the source list.
pub fn outcomes(ix: &MergedIndex, root: u32) -> R<Vec<u32>> {
    let mut stack = vec![root];
    let mut visited = HashSet::new();
    let mut leaves = Vec::new();
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        let rec = ix
            .get(id)
            .filter(|r| r.header.flags & REC_DELETED == 0)
            .ok_or_else(|| {
                EsmError(format!(
                    "list {root:08X} reaches missing or deleted form {id:08X}"
                ))
            })?;
        if matches!(&rec.header.tag, b"LVLI" | b"LVLN") {
            let LootKind::Leveled(list) = read(ix, id)?.kind else {
                unreachable!()
            };
            stack.extend(
                list.entries
                    .into_iter()
                    .rev()
                    .filter_map(|entry| entry.form),
            );
        } else if id == root {
            return Err(EsmError(format!("{root:08X} is not a leveled list")));
        } else {
            leaves.push(id);
        }
    }
    Ok(leaves)
}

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
    pub open_sound: Link,
    pub close_sound: Link,
    pub inventory: Vec<InventoryEntry>,
}

impl Fields<'_> {
    // wbDefinitionsTES5.pas: CONT and NPC_ use wbCNTOs and wbCNTOsNoReach.
    pub(super) fn inventory(&self) -> R<Vec<InventoryEntry>> {
        let mut entries = Vec::new();
        let mut fields = self.all.iter().peekable();
        while let Some((tag, b)) = fields.next() {
            if tag == b"COED" {
                return Err(EsmError("COED without preceding CNTO".into()));
            }
            if tag != b"CNTO" {
                continue;
            }
            size(tag, b, &[8])?;
            let extra = fields
                .next_if(|(t, _)| t == b"COED")
                .map(|(_, b)| self.extra(b))
                .transpose()?;
            entries.push(InventoryEntry {
                item: self.link(num(b, 0))?,
                count: num(b, 4) as i32,
                extra,
            });
        }
        check_count(
            b"COCT",
            self.integer(b"COCT")?.map(|v| v as usize),
            entries.len(),
        )?;
        Ok(entries)
    }
    pub(super) fn container(&self) -> R<Container> {
        let data = self.required(b"DATA")?;
        size(b"DATA", data, &[5])?;
        Ok(Container {
            flags: data[0],
            weight: float(data, 1),
            open_sound: self.form(b"SNAM")?,
            close_sound: self.form(b"QNAM")?,
            inventory: self.inventory()?,
        })
    }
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

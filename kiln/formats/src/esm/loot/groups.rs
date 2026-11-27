//! wbDefinitionsTES5.pas: FLST/LNAM, KYWD/CNAM, wbKeywords, NPC_/SNAM,
//! FACT (wbFactionRelations, wbFactionRank, VEND/VENC/VENV/PLVD), GLOB,
//! and REFR/ACHR (wbOwnership). Localized fields retain their supplier.
use super::*;

#[derive(Debug, PartialEq)]
pub struct Membership {
    /// FACT.
    pub faction: Link,
    pub rank: i8,
}
#[derive(Debug, PartialEq)]
pub struct Relation {
    /// FACT or RACE.
    pub faction_or_race: Link,
    pub modifier: i32,
    pub reaction: u32,
}
#[derive(Debug, Default)]
pub struct Rank {
    pub number: u32,
    pub male_title: Option<Text>,
    pub female_title: Option<Text>,
    pub insignia: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct VendorHours {
    pub start: u16,
    pub end: u16,
    pub radius: u16,
    pub only_buys_stolen: bool,
    pub not_sell_buy: bool,
}
#[derive(Debug, PartialEq)]
pub enum LocationValue {
    /// PLVD kind 1 targets CELL, kind 6 targets KYWD. Kinds 0 and 4 accept multiple types.
    Form(Link),
    Number(i32),
}

// xEdit's FACT/PLVD union. The other discriminants carry numbers or unused bytes.
fn location_types(kind: i32) -> Option<TargetTypes> {
    Some(match kind {
        0 => &[
            b"ACHR", b"DOOR", b"PARW", b"PBAR", b"PBEA", b"PCON", b"PFLA", b"PGRE", b"PHZD",
            b"PLYR", b"PMIS", b"REFR",
        ],
        1 => &[b"CELL"],
        4 => &[
            b"ACTI", b"ALCH", b"AMMO", b"ARMO", b"BOOK", b"CONT", b"DOOR", b"FACT", b"FLST",
            b"FURN", b"IDLM", b"INGR", b"KEYM", b"LIGH", b"MISC", b"MSTT", b"NPC_", b"SCRL",
            b"SHOU", b"SPEL", b"STAT", b"WEAP",
        ],
        6 => &[b"KYWD"],
        _ => return None,
    })
}
#[derive(Debug, PartialEq)]
pub struct VendorLocation {
    pub kind: i32,
    pub value: LocationValue,
    pub radius: i32,
}
#[derive(Debug, Default)]
pub struct Faction {
    pub flags: u32,
    pub crime: Option<CrimeValues>,
    pub ranks: Vec<Rank>,
    pub relations: Vec<Relation>,
    /// FLST.
    pub buy_sell_list: Link,
    /// REFR.
    pub merchant_container: Link,
    pub vendor_hours: Option<VendorHours>,
    pub vendor_location: Option<VendorLocation>,
    /// REFR.
    pub jail: Link,
    /// REFR.
    pub follower_wait: Link,
    /// REFR.
    pub stolen_goods: Link,
    /// REFR.
    pub player_inventory: Link,
    /// FLST.
    pub crime_factions: Link,
    /// OTFT.
    pub jail_outfit: Link,
}
/// FACT CRVA. Historical records may end after the base fines or any complete suffix field.
#[derive(Debug, PartialEq)]
pub struct CrimeValues {
    pub arrest: bool,
    pub attack_on_sight: bool,
    pub murder: u16,
    pub assault: u16,
    pub trespass: u16,
    pub pickpocket: u16,
    pub unknown: u16,
    pub steal_multiplier: Option<f32>,
    pub escape: Option<u16>,
    pub werewolf: Option<u16>,
}

#[derive(Debug, PartialEq)]
pub struct Global {
    pub value_type: u8,
    pub value: f32,
    pub constant: bool,
}
/// Named XLOC levels in wbDefinitionsTES5.pas. Other authored values remain lossless.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum LockLevel {
    Novice,
    Apprentice,
    Adept,
    Expert,
    Master,
    NeedsKey,
    Other(u8),
}
impl From<u8> for LockLevel {
    fn from(raw: u8) -> Self {
        match raw {
            1 => Self::Novice,
            25 => Self::Apprentice,
            50 => Self::Adept,
            75 => Self::Expert,
            100 => Self::Master,
            255 => Self::NeedsKey,
            n => Self::Other(n),
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct LockFlags(pub u8);
impl LockFlags {
    pub fn leveled(self) -> bool {
        self.0 & 4 != 0
    }
}

#[derive(Debug, PartialEq)]
pub struct Lock {
    pub level: LockLevel,
    /// KEYM.
    pub key: Link,
    pub flags: LockFlags,
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct Ownership {
    /// XOWN points to an NPC_ or FACT.
    pub owner: Link,
    pub faction_rank: Option<i32>,
}

#[derive(Debug, PartialEq)]
pub struct PlacedBase {
    pub id: u32,
    /// Tag of the live winning base. An unresolved target keeps its translated ID.
    pub tag: Option<[u8; 4]>,
}

#[derive(Debug, PartialEq)]
pub struct Placed {
    /// Enclosing winning placement's CELL, from its contributor's group labels.
    pub cell: Link,
    /// NAME on the winning REFR or ACHR.
    pub base: Option<PlacedBase>,
    pub stack_count: Option<i32>,
    pub level_modifier: Option<i32>,
    /// XEZN points to ECZN.
    pub encounter_zone: Link,
    pub lock: Option<Lock>,
    /// Direct XOWN (NPC_ or FACT).
    pub owner: Link,
    pub faction_rank: Option<i32>,
}

impl Placed {
    /// Explicit reference ownership wins as a pair, including its optional rank.
    /// Otherwise resolve the parent CELL's XOWN using the cell's own contributor.
    pub fn effective_ownership(&self, ix: &MergedIndex) -> R<Ownership> {
        if self.owner.is_some() {
            return Ok(Ownership {
                owner: self.owner,
                faction_rank: self.faction_rank,
            });
        }
        let Some(cell) = self.cell else {
            return Ok(Ownership::default());
        };
        with_fields(ix, cell, &|_| Ok(()), |f| {
            if &f.rec.header.tag != b"CELL" {
                return Err(EsmError(format!("{cell:08X} is not a CELL")));
            }
            f.ownership()
        })
    }
}

/// Read KSIZ/KWDA on any winning record, including types outside the loot module.
pub fn keywords(ix: &MergedIndex, id: u32) -> R<LootValues<Link>> {
    with_fields(ix, id, &|_| Ok(()), |f| {
        Ok(LootValues {
            values: f.keywords()?,
            issues: f.issues.take(),
        })
    })
}

impl Fields<'_> {
    pub(super) fn forms(&self, tag: &[u8; 4], types: TargetTypes) -> R<Vec<Link>> {
        self.all
            .iter()
            .filter(|(t, _)| t == tag)
            .map(|(_, b)| self.link(tag, u32::from_le_bytes(exact(tag, b)?), types))
            .collect()
    }
    pub(super) fn keywords(&self) -> R<Vec<Link>> {
        let mut out = Vec::new();
        for (_, b) in self.all.iter().filter(|(t, _)| t == b"KWDA") {
            let chunks = b.chunks_exact(4);
            if !chunks.remainder().is_empty() {
                return Err(EsmError("partial KWDA form".into()));
            }
            for id in chunks {
                out.push(self.link(b"KWDA", num(id, 0), &[b"KYWD"])?);
            }
        }
        self.check_count(
            b"KSIZ",
            self.integer(b"KSIZ")?.map(|n| n as usize),
            out.len(),
        );
        Ok(out)
    }
    pub(super) fn memberships(&self) -> R<Vec<Membership>> {
        self.all
            .iter()
            .filter(|(t, _)| t == b"SNAM")
            .map(|(t, b)| {
                size(t, b, &[8])?;
                Ok(Membership {
                    faction: self.link(t, num(b, 0), &[b"FACT"])?,
                    rank: b[4] as i8,
                })
            })
            .collect()
    }
    pub(super) fn global(&self) -> R<Global> {
        Ok(Global {
            value_type: exact::<1>(b"FNAM", self.required(b"FNAM")?)?[0],
            value: f32::from_le_bytes(exact(b"FLTV", self.required(b"FLTV")?)?),
            constant: self.rec.header.flags & 0x40 != 0,
        })
    }
    pub(super) fn ownership(&self) -> R<Ownership> {
        Ok(Ownership {
            owner: self.form(b"XOWN", &[b"FACT", b"NPC_"])?,
            faction_rank: self.integer(b"XRNK")?.map(|x| x as i32),
        })
    }
    pub(super) fn placed(&self) -> R<Placed> {
        // wbDefinitionsTES5.pas: REFR/XLOC. The last two padding fields are optional.
        let lock = self
            .get(b"XLOC")
            .map(|b| -> R<Lock> {
                size(b"XLOC", b, &[9, 12, 20])?;
                Ok(Lock {
                    level: b[0].into(),
                    key: self.link(b"XLOC", num(b, 4), &[b"KEYM"])?,
                    flags: LockFlags(b[8]),
                })
            })
            .transpose()?;
        let Ownership {
            owner,
            faction_rank,
        } = self.ownership()?;
        // xEdit's ACHR/NAME and REFR/NAME base types in wbDefinitionsTES5.pas.
        let base_types: TargetTypes = if &self.rec.header.tag == b"ACHR" {
            &[b"NPC_"]
        } else {
            // Skyrim's REFR 000A9D18 places SPEL 0004D3F8. xEdit 4.1.5 includes
            // SPEL for NAME: https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.5/Core/wbDefinitionsTES5.pas#L11558-L11562
            &[
                b"ACTI", b"ADDN", b"ALCH", b"AMMO", b"APPA", b"ARMO", b"ARTO", b"ASPC", b"BOOK",
                b"CONT", b"DOOR", b"FLOR", b"FURN", b"IDLM", b"INGR", b"KEYM", b"LIGH", b"MISC",
                b"MSTT", b"SCOL", b"SCRL", b"SLGM", b"SOUN", b"SPEL", b"STAT", b"TACT", b"TREE",
                b"TXST", b"WEAP",
            ]
        };
        Ok(Placed {
            cell: self.rec.cell,
            base: self.form(b"NAME", base_types)?.map(|id| PlacedBase {
                id,
                tag: self
                    .ix
                    .get(id)
                    .filter(|r| r.header.flags & REC_DELETED == 0)
                    .map(|r| r.header.tag),
            }),
            stack_count: self.integer(b"XCNT")?.map(|v| v as i32),
            level_modifier: self.integer(b"XLCM")?.map(|v| v as i32),
            encounter_zone: self.form(b"XEZN", &[b"ECZN"])?,
            lock,
            owner,
            faction_rank,
        })
    }
    pub(super) fn faction(&self) -> R<Faction> {
        let mut f = Faction {
            flags: self.integer(b"DATA")?.unwrap_or(0),
            crime: self
                .get(b"CRVA")
                .map(|b| -> R<CrimeValues> {
                    size(b"CRVA", b, &[12, 16, 18, 20])?;
                    Ok(CrimeValues {
                        arrest: b[0] != 0,
                        attack_on_sight: b[1] != 0,
                        murder: word(b, 2),
                        assault: word(b, 4),
                        trespass: word(b, 6),
                        pickpocket: word(b, 8),
                        unknown: word(b, 10),
                        steal_multiplier: (b.len() >= 16).then(|| float(b, 12)),
                        escape: (b.len() >= 18).then(|| word(b, 16)),
                        werewolf: (b.len() >= 20).then(|| word(b, 18)),
                    })
                })
                .transpose()?,
            buy_sell_list: self.form(b"VEND", &[b"FLST"])?,
            merchant_container: self.form(b"VENC", &[b"REFR"])?,
            jail: self.form(b"JAIL", &[b"REFR"])?,
            follower_wait: self.form(b"WAIT", &[b"REFR"])?,
            stolen_goods: self.form(b"STOL", &[b"REFR"])?,
            player_inventory: self.form(b"PLCN", &[b"REFR"])?,
            crime_factions: self.form(b"CRGR", &[b"FLST"])?,
            jail_outfit: self.form(b"JOUT", &[b"OTFT"])?,
            ..Default::default()
        };
        for (tag, b) in self.all {
            match tag {
                b"XNAM" => {
                    size(tag, b, &[12])?;
                    f.relations.push(Relation {
                        faction_or_race: self.link(tag, num(b, 0), &[b"FACT", b"RACE"])?,
                        modifier: num(b, 4) as i32,
                        reaction: num(b, 8),
                    });
                }
                b"RNAM" => f.ranks.push(Rank {
                    number: u32::from_le_bytes(exact(tag, b)?),
                    ..Default::default()
                }),
                b"MNAM" | b"FNAM" | b"INAM" => {
                    let rank = f
                        .ranks
                        .last_mut()
                        .ok_or_else(|| EsmError(format!("{} before RNAM", latin1(tag))))?;
                    match tag {
                        b"MNAM" => rank.male_title = Some(self.text(tag, b, Table::Strings)?),
                        b"FNAM" => rank.female_title = Some(self.text(tag, b, Table::Strings)?),
                        _ => rank.insignia = Some(latin1(b)),
                    }
                }
                b"VENV" => {
                    size(tag, b, &[12])?;
                    f.vendor_hours = Some(VendorHours {
                        start: word(b, 0),
                        end: word(b, 2),
                        radius: word(b, 4),
                        only_buys_stolen: b[8] != 0,
                        not_sell_buy: b[9] != 0,
                    });
                }
                b"PLVD" => {
                    size(tag, b, &[12])?;
                    let kind = num(b, 0) as i32;
                    let v = num(b, 4);
                    let value = match location_types(kind) {
                        Some(types) => LocationValue::Form(self.link(tag, v, types)?),
                        None => LocationValue::Number(v as i32),
                    };
                    f.vendor_location = Some(VendorLocation {
                        kind,
                        value,
                        radius: num(b, 8) as i32,
                    });
                }
                _ => {}
            }
        }
        Ok(f)
    }
}

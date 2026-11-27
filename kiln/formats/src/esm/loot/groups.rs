//! wbDefinitionsTES5.pas: FLST/LNAM, KYWD/CNAM, wbKeywords, NPC_/SNAM,
//! FACT (wbFactionRelations, wbFactionRank, VEND/VENC/VENV/PLVD), GLOB,
//! and REFR/ACHR (wbOwnership). Localized fields retain their supplier.
use super::*;

#[derive(Debug, PartialEq)]
pub struct Membership {
    pub faction: Link,
    pub rank: i8,
}
#[derive(Debug, PartialEq)]
pub struct Relation {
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
    Form(Link),
    Number(i32),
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
    pub ranks: Vec<Rank>,
    pub relations: Vec<Relation>,
    pub buy_sell_list: Link,
    pub merchant_container: Link,
    pub vendor_hours: Option<VendorHours>,
    pub vendor_location: Option<VendorLocation>,
    pub jail: Link,
    pub follower_wait: Link,
    pub stolen_goods: Link,
    pub player_inventory: Link,
    pub crime_factions: Link,
    pub jail_outfit: Link,
}
#[derive(Debug, PartialEq)]
pub struct Global {
    pub value_type: u8,
    pub value: f32,
    pub constant: bool,
}
#[derive(Debug, PartialEq)]
pub struct Lock {
    pub level: u8,
    pub key: Link,
    pub flags: u8,
}

#[derive(Debug, PartialEq)]
pub struct Placed {
    pub lock: Option<Lock>,
    pub owner: Link,
    pub faction_rank: Option<i32>,
}

/// Read KSIZ/KWDA on any winning record, including types outside the loot module.
pub fn keywords(ix: &MergedIndex, id: u32) -> R<Vec<Link>> {
    let rec = ix
        .get(id)
        .filter(|r| r.header.flags & REC_DELETED == 0)
        .ok_or_else(|| EsmError(format!("no live record {id:08X}")))?;
    let data = ix.data(rec)?;
    let all = checked_subrecords(&data)?;
    Fields { ix, rec, all: &all }.keywords()
}

impl Fields<'_> {
    pub(super) fn forms(&self, tag: &[u8; 4]) -> R<Vec<Link>> {
        self.all
            .iter()
            .filter(|(t, _)| t == tag)
            .map(|(_, b)| self.link(u32::from_le_bytes(exact(tag, b)?)))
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
                out.push(self.link(num(id, 0))?);
            }
        }
        check_count(
            b"KSIZ",
            self.integer(b"KSIZ")?.map(|n| n as usize),
            out.len(),
        )?;
        Ok(out)
    }
    pub(super) fn memberships(&self) -> R<Vec<Membership>> {
        self.all
            .iter()
            .filter(|(t, _)| t == b"SNAM")
            .map(|(t, b)| {
                size(t, b, &[8])?;
                Ok(Membership {
                    faction: self.link(num(b, 0))?,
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
    pub(super) fn placed(&self) -> R<Placed> {
        // wbDefinitionsTES5.pas: REFR/XLOC. The last two padding fields are optional.
        let lock = self
            .get(b"XLOC")
            .map(|b| -> R<Lock> {
                size(b"XLOC", b, &[9, 12, 20])?;
                Ok(Lock {
                    level: b[0],
                    key: self.link(num(b, 4))?,
                    flags: b[8],
                })
            })
            .transpose()?;
        Ok(Placed {
            lock,
            owner: self.form(b"XOWN")?,
            faction_rank: self.integer(b"XRNK")?.map(|x| x as i32),
        })
    }
    pub(super) fn faction(&self) -> R<Faction> {
        let mut f = Faction {
            flags: self.integer(b"DATA")?.unwrap_or(0),
            buy_sell_list: self.form(b"VEND")?,
            merchant_container: self.form(b"VENC")?,
            jail: self.form(b"JAIL")?,
            follower_wait: self.form(b"WAIT")?,
            stolen_goods: self.form(b"STOL")?,
            player_inventory: self.form(b"PLCN")?,
            crime_factions: self.form(b"CRGR")?,
            jail_outfit: self.form(b"JOUT")?,
            ..Default::default()
        };
        for (tag, b) in self.all {
            match tag {
                b"XNAM" => {
                    size(tag, b, &[12])?;
                    f.relations.push(Relation {
                        faction_or_race: self.link(num(b, 0))?,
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
                        b"MNAM" => rank.male_title = Some(self.text(tag, b)?),
                        b"FNAM" => rank.female_title = Some(self.text(tag, b)?),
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
                    let value = match kind {
                        0 | 1 | 4 | 6 => LocationValue::Form(self.link(v)?),
                        _ => LocationValue::Number(v as i32),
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

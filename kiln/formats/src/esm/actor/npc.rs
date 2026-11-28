//! [xEdit 4.1.5 NPC_](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.5/Core/wbDefinitionsTES5.pas#L10659-L10876).
//! ACBS, AIDT, DNAM and the face data describe the base before template inheritance.
use super::*;
mod data;
pub use data::*;

pub(super) const CONSUMED: &[Tag] = &[
    *b"EDID", *b"VMAD", *b"ACBS", *b"SNAM", *b"INAM", *b"VTCK", *b"TPLT", *b"RNAM", *b"SPCT",
    *b"SPLO", *b"WNAM", *b"ANAM", *b"ATKR", *b"ATKD", *b"SPOR", *b"OCOR", *b"GWOR", *b"ECOR",
    *b"PRKZ", *b"PRKR", *b"COCT", *b"CNTO", *b"COED", *b"AIDT", *b"PKID", *b"KSIZ", *b"KWDA",
    *b"CNAM", *b"FULL", *b"SHRT", *b"DNAM", *b"PNAM", *b"HCLF", *b"ZNAM", *b"GNAM", *b"NAM5",
    *b"NAM6", *b"NAM7", *b"CSDI", *b"CSCR", *b"DOFT", *b"SOFT", *b"DPLT", *b"CRIF", *b"FTST",
    *b"QNAM", *b"NAM9", *b"NAMA", *b"TINI", *b"TINC", *b"TINV", *b"TIAS", *b"DSTD", *b"DMDS",
];
// Bounds, empty editor markers, attack animation events, destruction presentation and sound policy.
// FormIDs inside the attack, sound and destruction groups are consumed above.
pub(super) const IGNORED: &[Tag] = &[
    *b"OBND", *b"DATA", *b"ATKE", *b"DEST", *b"DMDL", *b"DMDT", *b"DSTF", *b"NAM8", *b"CSDT",
    *b"CSDC",
];

#[derive(Debug, PartialEq)]
pub struct PerkRank {
    pub perk: Link,
    pub rank: u8,
}
#[derive(Debug, Default)]
pub struct Npc {
    pub form: u32,
    /// Winning NPC_ header flags. xEdit names bit 29 "Bleedout Override".
    /// The separate ACBS flags are in [`ActorConfiguration::flags`].
    pub record_flags: u32,
    pub editor_id: Option<String>,
    pub name: Option<loot::Text>,
    pub short_name: Option<loot::Text>,
    pub configuration: Option<ActorConfiguration>,
    pub template: Link,
    pub template_flags: loot::TemplateFlags,
    pub race: Link,
    pub class: Link,
    pub voice: Link,
    pub combat_style: Link,
    pub crime_faction: Link,
    pub ai: Option<AiData>,
    pub packages: Vec<Link>,
    pub factions: Vec<loot::Membership>,
    pub spells: Vec<Link>,
    pub perks: Vec<PerkRank>,
    pub keywords: Vec<Link>,
    pub skills: Option<NpcSkills>,
    pub scripts: Option<script::Vmad>,
    pub inventory: Vec<loot::InventoryEntry>,
    pub death_item: Link,
    pub default_outfit: Link,
    pub sleep_outfit: Link,
    pub worn_armour: Link,
    pub height: Option<f32>,
    pub weight: Option<f32>,
    pub head_parts: Vec<Link>,
    pub hair_colour: Link,
    pub face_texture_set: Link,
    pub texture_lighting: Option<[f32; 3]>,
    pub face_morph: Option<FaceMorph>,
    pub face_parts: Option<FaceParts>,
    pub tints: Vec<TintLayer>,
    pub far_away_model: Link,
    pub attack_race: Link,
    pub gift_filter: Link,
    pub inherits_sounds_from: Link,
    pub default_package_list: Link,
    pub spectator_package_list: Link,
    pub observe_dead_body_package_list: Link,
    pub guard_warn_package_list: Link,
    pub combat_package_list: Link,
    /// Links in attack data, sound descriptors, destruction stages and alternate textures.
    pub supporting_links: Vec<loot::SupportingLink>,
}
impl Npc {
    /// The unique bit on this winning NPC_ before template inheritance.
    pub fn is_unique(&self) -> bool {
        self.configuration
            .as_ref()
            .is_some_and(|c| c.flags & npc_flags::UNIQUE != 0)
    }
}

pub(super) fn decode(f: &mut Fields<'_>) -> R<Npc> {
    let mut npc = Npc {
        form: f.id,
        record_flags: f.rec.header.flags,
        ..Default::default()
    };
    // Loot owns these fields. On damaged data its aggregate can fail before returning
    // even the healthy sibling entries. Recover independently framed fields in that case.
    let loot_error = match f.loot() {
        Ok(row) => {
            let loot::LootKind::Actor {
                template,
                template_flags,
                inventory,
                death_item,
                default_outfit,
                sleep_outfit,
                factions,
            } = row.kind
            else {
                return Err(EsmError("expected NPC_ loot".into()));
            };
            for entry in &inventory {
                if let Some(loot::EntryExtra {
                    requirement: loot::OwnerRequirement::Unknown(raw),
                    ..
                }) = &entry.extra
                {
                    f.audit.unknown(
                        b"COED",
                        "unresolved inventory owner requirement",
                        &raw.to_le_bytes(),
                    );
                }
            }
            // The loot reader reports malformed inventory entries by their position among
            // all subrecords. Attach the corresponding bytes to this reader's diagnostic.
            for issue in std::mem::take(&mut f.audit.issues) {
                let index = issue
                    .split_once("subrecord ")
                    .and_then(|(_, tail)| tail.split([':', ' ']).next()?.parse::<usize>().ok());
                if let Some((tag, b)) = index.and_then(|i| f.all.get(i)) {
                    f.audit.damaged(tag, issue, b);
                } else {
                    f.audit.issues.push(issue);
                }
            }
            npc.name = row.name;
            npc.editor_id = row.editor_id;
            npc.keywords = row.keywords;
            npc.template = template;
            npc.template_flags = template_flags;
            npc.death_item = death_item;
            npc.default_outfit = default_outfit;
            npc.sleep_outfit = sleep_outfit;
            npc.inventory = inventory;
            npc.factions = factions;
            None
        }
        Err(e) => Some(e),
    };
    let mut current_tint = None;
    for (i, (tag, b)) in f.all.iter().copied().enumerate() {
        if &tag == b"TINI" {
            current_tint = None;
        }
        let result = npc.field(f, i, &tag, b, &mut current_tint, loot_error.is_some());
        if let Err(e) = result {
            f.audit.damaged(&tag, e.to_string(), b);
        }
    }
    if let Some(e) = loot_error.filter(|_| f.audit.damaged.is_empty()) {
        // No bad entry explained the delegated error.
        f.audit.issues.push(format!("NPC_ loot: {e}"));
    }
    let unknown = npc.template_flags.0 & !0x1fff;
    if unknown != 0 {
        f.audit.unknown(
            b"ACBS",
            "unnamed template categories",
            &unknown.to_le_bytes(),
        );
    }
    Ok(npc)
}

fn form(f: &mut Fields<'_>, tag: &Tag, b: &[u8], types: &[&Tag]) -> R<Link> {
    f.link(tag, u32::from_le_bytes(exact(tag, b)?), types)
}
impl Npc {
    fn field(
        &mut self,
        f: &mut Fields<'_>,
        index: usize,
        tag: &Tag,
        b: &[u8],
        tint: &mut Option<usize>,
        recover_loot: bool,
    ) -> R<()> {
        match tag {
            b"ACBS" => {
                self.configuration = Some(ActorConfiguration::read(&mut f.audit, b)?);
                if recover_loot {
                    self.template_flags = loot::TemplateFlags(word(b, 18));
                }
            }
            b"VMAD" => self.scripts = Some(f.vmad(b)?),
            b"AIDT" => self.ai = Some(AiData::read(&mut f.audit, b)?),
            b"DNAM" => self.skills = Some(NpcSkills::read(b)?),
            b"SHRT" => self.short_name = Some(f.text(tag, b, loot::Table::Strings)?),
            b"VTCK" => self.voice = form(f, tag, b, &[b"VTYP"])?,
            b"RNAM" => self.race = form(f, tag, b, &[b"RACE"])?,
            b"CNAM" => self.class = form(f, tag, b, &[b"CLAS"])?,
            b"CRIF" => self.crime_faction = form(f, tag, b, &[b"FACT"])?,
            b"ZNAM" => self.combat_style = form(f, tag, b, &[b"CSTY"])?,
            b"PKID" => self.packages.push(form(f, tag, b, &[b"PACK"])?),
            b"SPLO" => self
                .spells
                .push(form(f, tag, b, &[b"SPEL", b"LVSP", b"SHOU"])?),
            b"PRKR" => {
                exact::<8>(tag, b)?;
                self.perks.push(PerkRank {
                    perk: f.link(tag, num(b, 0), &[b"PERK"])?,
                    rank: b[4],
                });
            }
            b"SPCT" | b"PRKZ" => {
                let count = u32::from_le_bytes(exact(tag, b)?) as usize;
                let entry = if tag == b"SPCT" { b"SPLO" } else { b"PRKR" };
                let actual = f.all.iter().filter(|(t, _)| t == entry).count();
                if actual != count {
                    f.audit.issues.push(format!(
                        "{} declares {count} entries, found {actual}",
                        crate::bin::latin1(tag)
                    ));
                }
            }
            b"NAM6" => self.height = Some(f32::from_le_bytes(exact(tag, b)?)),
            b"NAM7" => self.weight = Some(f32::from_le_bytes(exact(tag, b)?)),
            b"WNAM" => self.worn_armour = form(f, tag, b, &[b"ARMO"])?,
            b"PNAM" => self.head_parts.push(form(f, tag, b, &[b"HDPT"])?),
            b"HCLF" => self.hair_colour = form(f, tag, b, &[b"CLFM"])?,
            b"FTST" => self.face_texture_set = form(f, tag, b, &[b"TXST"])?,
            b"QNAM" => {
                exact::<12>(tag, b)?;
                self.texture_lighting = Some(std::array::from_fn(|i| float(b, i * 4)));
            }
            b"NAM9" => {
                exact::<76>(tag, b)?;
                f.audit.unknown(tag, "unnamed final face morph", &b[72..76]);
                self.face_morph = Some(FaceMorph {
                    values: std::array::from_fn(|i| float(b, i * 4)),
                    unknown: b[72..76].try_into().unwrap(),
                });
            }
            b"NAMA" => {
                exact::<16>(tag, b)?;
                f.audit.unknown(tag, "unnamed second face part", &b[4..8]);
                self.face_parts = Some(FaceParts {
                    nose: num(b, 0),
                    unknown: num(b, 4) as i32,
                    eyes: num(b, 8),
                    mouth: num(b, 12),
                });
            }
            b"TINI" => {
                let id = u16::from_le_bytes(exact(tag, b)?);
                *tint = Some(self.tints.len());
                self.tints.push(TintLayer {
                    index: id,
                    ..Default::default()
                });
            }
            b"TINC" | b"TINV" | b"TIAS" => {
                let layer = tint
                    .and_then(|i| self.tints.get_mut(i))
                    .ok_or_else(|| EsmError("missing preceding tint index".into()))?;
                match tag {
                    b"TINC" => layer.color_rgba = Some(exact(tag, b)?),
                    b"TINV" => layer.interpolation = Some(u32::from_le_bytes(exact(tag, b)?)),
                    _ => layer.preset = Some(i16::from_le_bytes(exact(tag, b)?)),
                }
            }
            b"NAM5" => f.audit.unknown(tag, "unnamed NPC_ field", b),
            b"ANAM" => self.far_away_model = form(f, tag, b, &[b"ARMO"])?,
            b"ATKR" => self.attack_race = form(f, tag, b, &[b"RACE"])?,
            b"GNAM" => self.gift_filter = form(f, tag, b, &[b"FLST"])?,
            b"DPLT" => self.default_package_list = form(f, tag, b, &[b"FLST"])?,
            b"SPOR" => self.spectator_package_list = form(f, tag, b, &[b"FLST"])?,
            b"OCOR" => self.observe_dead_body_package_list = form(f, tag, b, &[b"FLST"])?,
            b"GWOR" => self.guard_warn_package_list = form(f, tag, b, &[b"FLST"])?,
            b"ECOR" => self.combat_package_list = form(f, tag, b, &[b"FLST"])?,
            b"CSCR" => self.inherits_sounds_from = form(f, tag, b, &[b"NPC_"])?,
            b"ATKD" | b"CSDI" | b"DSTD" | b"DMDS" => self.supporting_links(f, index, tag, b)?,
            // xEdit gives these intentionally ignored non-link fields fixed widths.
            b"OBND" => {
                exact::<12>(tag, b)?;
            }
            b"DATA" | b"DSTF" => {
                exact::<0>(tag, b)?;
            }
            b"DEST" => {
                exact::<8>(tag, b)?;
            }
            b"NAM8" | b"CSDT" => {
                exact::<4>(tag, b)?;
            }
            b"CSDC" => {
                exact::<1>(tag, b)?;
            }
            _ if recover_loot => self.recover_field(f, index, tag, b)?,
            _ => {}
        }
        Ok(())
    }

    fn supporting_links(&mut self, f: &mut Fields<'_>, index: usize, tag: &Tag, b: &[u8]) -> R<()> {
        let mut at = |offset, types: &[&Tag]| -> R<()> {
            let form = f.link(tag, num(b, offset), types)?;
            self.supporting_links.push(loot::SupportingLink {
                tag: *tag,
                subrecord: index,
                offset,
                form,
            });
            Ok(())
        };
        match tag {
            b"ATKD" => {
                exact::<44>(tag, b)?;
                at(8, &[b"SPEL", b"SHOU"])?;
                at(28, &[b"KYWD"])?;
            }
            b"DSTD" => {
                exact::<20>(tag, b)?;
                at(8, &[b"EXPL"])?;
                at(12, &[b"DEBR"])?;
            }
            b"CSDI" => {
                exact::<4>(tag, b)?;
                at(0, &[b"SNDR"])?;
            }
            b"DMDS" => {
                // xEdit wbAlternateTexture: length + name, TXST, 3D shape index.
                let mut c = crate::bin::Cur::new(b);
                let eof = |e: crate::bin::Eof| EsmError(e.to_string());
                let count = c.u32_count(12).map_err(eof)?;
                for _ in 0..count {
                    let len = c.u32().map_err(eof)? as usize;
                    c.skip(len).map_err(eof)?;
                    let offset = c.p;
                    c.skip(8).map_err(eof)?;
                    at(offset, &[b"TXST"])?;
                }
                if c.left() != 0 {
                    return Err(EsmError("trailing DMDS bytes".into()));
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    // This path is only used after loot reports a fatal error in a different field.
    fn recover_field(&mut self, f: &mut Fields<'_>, index: usize, tag: &Tag, b: &[u8]) -> R<()> {
        match tag {
            b"KSIZ" | b"COCT" => {
                let n = u32::from_le_bytes(exact(tag, b)?) as usize;
                let actual = if tag == b"KSIZ" {
                    f.all
                        .iter()
                        .filter(|(t, _)| t == b"KWDA")
                        .map(|(_, v)| v.len() / 4)
                        .sum()
                } else {
                    f.all.iter().filter(|(t, _)| t == b"CNTO").count()
                };
                if n != actual {
                    f.audit.issues.push(format!(
                        "{} declares {n} entries, found {actual}",
                        latin1(tag)
                    ));
                }
            }
            b"EDID" => self.editor_id = Some(crate::bin::latin1(b)),
            b"FULL" => self.name = Some(f.text(tag, b, loot::Table::Strings)?),
            b"TPLT" => self.template = form(f, tag, b, &[b"NPC_", b"LVLN"])?,
            b"INAM" => self.death_item = form(f, tag, b, &[b"LVLI"])?,
            b"DOFT" => self.default_outfit = form(f, tag, b, &[b"OTFT"])?,
            b"SOFT" => self.sleep_outfit = form(f, tag, b, &[b"OTFT"])?,
            b"SNAM" => {
                exact::<8>(tag, b)?;
                self.factions.push(loot::Membership {
                    faction: f.link(tag, num(b, 0), &[b"FACT"])?,
                    rank: b[4] as i8,
                });
            }
            b"KWDA" => {
                let chunks = b.chunks_exact(4);
                let partial = chunks.remainder();
                for id in chunks {
                    match form(f, tag, id, &[b"KYWD"]) {
                        Ok(id) => self.keywords.push(id),
                        Err(e) => f.audit.damaged(tag, e.to_string(), id),
                    }
                }
                if !partial.is_empty() {
                    f.audit.damaged(tag, "partial keyword".into(), partial);
                }
            }
            b"CNTO" => {
                exact::<8>(tag, b)?;
                let item = f.link(
                    tag,
                    num(b, 0),
                    &[
                        b"ALCH", b"AMMO", b"APPA", b"ARMO", b"BOOK", b"INGR", b"KEYM", b"LIGH",
                        b"LVLI", b"MISC", b"SCRL", b"SLGM", b"WEAP",
                    ],
                )?;
                let extra = match f.all.get(index + 1).copied() {
                    Some((t, bytes)) if &t == b"COED" => match recover_extra(f, bytes) {
                        Ok(value) => Some(value),
                        Err(e) => {
                            f.audit.damaged(&t, e.to_string(), bytes);
                            None
                        }
                    },
                    _ => None,
                };
                self.inventory.push(loot::InventoryEntry {
                    item,
                    count: num(b, 4) as i32,
                    extra,
                });
            }
            b"COED" if index == 0 || &f.all[index - 1].0 != b"CNTO" => {
                f.audit
                    .damaged(tag, "COED without preceding CNTO".into(), b)
            }
            _ => {}
        }
        Ok(())
    }
}

fn recover_extra(f: &mut Fields<'_>, b: &[u8]) -> R<loot::EntryExtra> {
    exact::<12>(b"COED", b)?;
    let owner = f.link(b"COED", num(b, 0), &[b"FACT", b"NPC_"])?;
    let raw = num(b, 4);
    let target = owner
        .and_then(|id| f.ix.get(id))
        .filter(|r| r.header.flags & super::super::REC_DELETED == 0);
    let requirement = match (owner, target.map(|r| &r.header.tag)) {
        (None, _) => loot::OwnerRequirement::Unused(raw),
        (_, Some(b"FACT")) => loot::OwnerRequirement::Rank(raw as i32),
        (_, Some(b"NPC_")) => loot::OwnerRequirement::Global(f.link(b"COED", raw, &[b"GLOB"])?),
        _ => {
            f.audit
                .unknown(b"COED", "unresolved inventory owner requirement", &b[4..8]);
            loot::OwnerRequirement::Unknown(raw)
        }
    };
    Ok(loot::EntryExtra {
        owner,
        requirement,
        condition: float(b, 8),
    })
}

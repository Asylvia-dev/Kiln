use super::*;

#[derive(Debug)]
pub struct Item {
    /// Stored value, before any game-side valuation or enchantment calculation.
    pub value: i64,
    pub weight: Option<f32>,
    /// SNDR.
    pub pickup_sound: Link,
    /// SNDR.
    pub drop_sound: Link,
    /// ENCH.
    pub enchantment: Link,
    /// EQUP.
    pub equip_type: Link,
    pub effects: Vec<ItemEffect>,
    pub details: ItemDetails,
}

/// BOOK DATA flags. Keep the original byte, including unknown bits.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct BookFlags(pub u8);
impl BookFlags {
    pub fn teaches_skill(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn cannot_be_taken(self) -> bool {
        self.0 & 2 != 0
    }
    pub fn teaches_spell(self) -> bool {
        self.0 & 4 != 0
    }
    pub fn has_been_read(self) -> bool {
        self.0 & 8 != 0
    }
}

#[derive(Debug)]
pub enum ItemDetails {
    Key,
    Misc,
    Weapon {
        handling: Option<WeaponHandling>,
        damage: u16,
        enchantment_capacity: Option<u16>,
        critical: Option<Critical>,
        /// WEAP.
        template: Link,
    },
    Armor {
        body: Option<ArmorBody>,
        enchantment_capacity: Option<u16>,
        rating_hundredths: i32,
        /// ARMA entries.
        armature: Vec<Link>,
        /// RACE.
        race: Link,
        /// ARMO.
        template: Link,
    },
    Ammo {
        /// PROJ.
        projectile: Link,
        flags: u32,
        damage: f32,
    },
    Ingestible {
        flags: u32,
        addiction: Link,
        addiction_chance: f32,
        /// SNDR.
        consume_sound: Link,
    },
    Ingredient {
        effect_value: i32,
        flags: u32,
    },
    Book {
        flags: BookFlags,
        kind: u8,
        teaches: Teaches,
        text: Option<Text>,
        description: Option<Text>,
        /// STAT.
        inventory_art: Link,
    },
    Scroll {
        base_cost: u32,
        flags: u32,
        spell_type: u32,
        charge_time: f32,
        cast_type: u32,
        delivery: u32,
        cast_duration: f32,
        range: f32,
        /// PERK.
        half_cost_perk: Link,
    },
    SoulGem {
        soul: u8,
        capacity: u8,
        /// SLGM.
        linked_gem: Link,
        can_hold_npc_soul: bool,
    },
}

/// BOD2/BODT slot mask, where bit 0 is biped slot 30 and bit 31 is slot 61.
#[derive(Debug, PartialEq, Eq)]
pub struct ArmorBody {
    pub slots: u32,
    /// Absent from the short legacy BODT.
    pub armor_type: Option<ArmorType>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ArmorType {
    Light,
    Heavy,
    Clothing,
    Unknown(u32),
}

/// WEAP DNAM, wbDefinitionsTES5.pas. Skill is a signed actor-value index (-1 = none).
#[derive(Debug, PartialEq)]
pub struct WeaponHandling {
    /// 0 unarmed, 1 sword, 2 dagger, 3 axe, 4 mace, 5 greatsword, 6 battleaxe, 7 bow, 8 staff, 9 crossbow.
    pub animation_type: u8,
    pub speed: f32,
    pub reach: f32,
    pub flags: u16,
    pub flags2: u32,
    pub skill: i32,
    pub stagger: f32,
}

#[derive(Debug, PartialEq)]
pub struct Critical {
    pub damage: u16,
    pub multiplier: f32,
    pub on_death: bool,
    /// SPEL.
    pub effect: Link,
}

#[derive(Debug, PartialEq)]
pub enum Teaches {
    Nothing,
    Skill(i32),
    /// SPEL.
    Spell(Link),
}

#[derive(Debug, PartialEq)]
pub struct ItemEffect {
    /// EFID's index in the subrecord stream locates this effect's raw CTDA/CIS fields.
    pub subrecord: usize,
    /// MGEF.
    pub effect: Link,
    pub magnitude: f32,
    pub area: u32,
    pub duration: u32,
}

impl Fields<'_> {
    // wbDefinitionsTES5.pas: wbEffectsReq (ALCH, INGR, SCRL), EFID followed by EFIT.
    fn effects(&self) -> R<Vec<ItemEffect>> {
        let mut effects = Vec::new();
        let mut fields = self.all.iter().enumerate();
        while let Some((subrecord, (tag, b))) = fields.next() {
            if tag == b"EFIT" {
                return Err(EsmError("EFIT without EFID".into()));
            }
            if tag != b"EFID" {
                continue;
            }
            let effect = self.link(u32::from_le_bytes(exact(tag, b)?))?;
            let Some((_, (_, data))) = fields.next().filter(|(_, (t, _))| t == b"EFIT") else {
                return Err(EsmError("EFID without EFIT".into()));
            };
            size(b"EFIT", data, &[12])?;
            effects.push(ItemEffect {
                subrecord,
                effect,
                magnitude: float(data, 0),
                area: num(data, 4),
                duration: num(data, 8),
            });
        }
        Ok(effects)
    }
    fn enchantment_capacity(&self) -> R<Option<u16>> {
        self.get(b"EAMT")
            .map(|b| exact(b"EAMT", b).map(u16::from_le_bytes))
            .transpose()
    }
    fn armor_body(&self) -> R<Option<ArmorBody>> {
        let current = self.get(b"BOD2");
        let legacy = self.get(b"BODT");
        let (b, kind) = if let Some(b) = current {
            size(b"BOD2", b, &[8])?;
            if legacy.is_some() {
                self.issues
                    .borrow_mut()
                    .push("both BOD2 and BODT present; using BOD2".into());
            }
            (b, Some(num(b, 4)))
        } else if let Some(b) = legacy {
            size(b"BODT", b, &[8, 12])?;
            (b, (b.len() == 12).then(|| num(b, 8)))
        } else {
            return Ok(None);
        };
        Ok(Some(ArmorBody {
            slots: num(b, 0),
            armor_type: kind.map(|v| match v {
                0 => ArmorType::Light,
                1 => ArmorType::Heavy,
                2 => ArmorType::Clothing,
                n => ArmorType::Unknown(n),
            }),
        }))
    }

    fn weapon_handling(&self) -> R<Option<WeaponHandling>> {
        self.get(b"DNAM")
            .map(|b| {
                size(b"DNAM", b, &[100])?;
                Ok(WeaponHandling {
                    animation_type: b[0],
                    speed: float(b, 4),
                    reach: float(b, 8),
                    flags: word(b, 12),
                    flags2: num(b, 40),
                    skill: num(b, 76) as i32,
                    stagger: float(b, 96),
                })
            })
            .transpose()
    }

    fn critical(&self) -> R<Option<Critical>> {
        self.get(b"CRDT")
            .map(|b| {
                size(b"CRDT", b, &[16, 24])?;
                let effect_at = if b.len() == 24 { 16 } else { 12 };
                Ok(Critical {
                    damage: word(b, 0),
                    multiplier: float(b, 4),
                    on_death: b[8] & 1 != 0,
                    effect: self.link(num(b, effect_at))?,
                })
            })
            .transpose()
    }
    // wbDefinitionsTES5.pas: RegisterRecordDef for each tag below. In particular,
    // AMMO predates the optional SSE weight, and ALCH stores its value in ENIT.
    pub(super) fn item(&self) -> R<Item> {
        let tag = &self.rec.header.tag;
        let b = self.required(b"DATA")?;
        let (value, weight, details) = match tag {
            b"WEAP" => {
                size(b"DATA", b, &[10])?;
                let capacity = self.enchantment_capacity()?;
                (
                    i64::from(num(b, 0)),
                    Some(float(b, 4)),
                    ItemDetails::Weapon {
                        handling: self.weapon_handling()?,
                        damage: word(b, 8),
                        enchantment_capacity: capacity,
                        critical: self.critical()?,
                        template: self.form(b"CNAM")?,
                    },
                )
            }
            b"AMMO" => {
                size(b"DATA", b, &[16, 20])?;
                (
                    i64::from(num(b, 12)),
                    (b.len() == 20).then(|| float(b, 16)),
                    ItemDetails::Ammo {
                        projectile: self.link(num(b, 0))?,
                        flags: num(b, 4),
                        damage: float(b, 8),
                    },
                )
            }
            b"BOOK" => {
                size(b"DATA", b, &[16])?;
                let flags = BookFlags(b[0]);
                let teaches = if flags.teaches_skill() {
                    Teaches::Skill(num(b, 4) as i32)
                } else if flags.teaches_spell() {
                    Teaches::Spell(self.link(num(b, 4))?)
                } else {
                    Teaches::Nothing
                };
                // Mutagen Skyrim Book.xml assigns both DESC and CNAM to DLSTRINGS.
                let text = |tag| {
                    self.get(tag)
                        .map(|v| self.text(tag, v, Table::DlStrings))
                        .transpose()
                };
                (
                    i64::from(num(b, 8)),
                    Some(float(b, 12)),
                    ItemDetails::Book {
                        flags,
                        kind: b[1],
                        teaches,
                        text: text(b"DESC")?,
                        description: text(b"CNAM")?,
                        inventory_art: self.form(b"INAM")?,
                    },
                )
            }
            b"ALCH" => {
                size(b"DATA", b, &[4])?;
                let en = self.required(b"ENIT")?;
                size(b"ENIT", en, &[20])?;
                (
                    i64::from(num(en, 0) as i32),
                    Some(float(b, 0)),
                    ItemDetails::Ingestible {
                        flags: num(en, 4),
                        addiction: self.link(num(en, 8))?,
                        addiction_chance: float(en, 12),
                        consume_sound: self.link(num(en, 16))?,
                    },
                )
            }
            _ => {
                size(b"DATA", b, &[8])?;
                let value = if matches!(tag, b"SLGM" | b"SCRL") {
                    i64::from(num(b, 0))
                } else {
                    i64::from(num(b, 0) as i32)
                };
                (value, Some(float(b, 4)), self.value_weight_details(tag)?)
            }
        };
        Ok(Item {
            value,
            weight,
            enchantment: self.form(b"EITM")?,
            equip_type: self.form(b"ETYP")?,
            effects: self.effects()?,
            pickup_sound: self.form(b"YNAM")?,
            drop_sound: self.form(b"ZNAM")?,
            details,
        })
    }
    fn value_weight_details(&self, tag: &[u8; 4]) -> R<ItemDetails> {
        Ok(match tag {
            b"KEYM" => ItemDetails::Key,
            b"MISC" => ItemDetails::Misc,
            b"ARMO" => ItemDetails::Armor {
                body: self.armor_body()?,
                enchantment_capacity: self.enchantment_capacity()?,
                rating_hundredths: i32::from_le_bytes(exact(b"DNAM", self.required(b"DNAM")?)?),
                armature: self.forms(b"MODL")?,
                race: self.form(b"RNAM")?,
                template: self.form(b"TNAM")?,
            },
            b"SLGM" => ItemDetails::SoulGem {
                soul: exact::<1>(b"SOUL", self.required(b"SOUL")?)?[0],
                capacity: exact::<1>(b"SLCP", self.required(b"SLCP")?)?[0],
                linked_gem: self.form(b"NAM0")?,
                can_hold_npc_soul: self.rec.header.flags & (1 << 17) != 0,
            },
            b"INGR" => {
                let en = self.required(b"ENIT")?;
                size(b"ENIT", en, &[8])?;
                ItemDetails::Ingredient {
                    effect_value: num(en, 0) as i32,
                    flags: num(en, 4),
                }
            }
            b"SCRL" => {
                let sp = self.required(b"SPIT")?;
                size(b"SPIT", sp, &[36])?;
                ItemDetails::Scroll {
                    base_cost: num(sp, 0),
                    flags: num(sp, 4),
                    spell_type: num(sp, 8),
                    charge_time: float(sp, 12),
                    cast_type: num(sp, 16),
                    delivery: num(sp, 20),
                    cast_duration: float(sp, 24),
                    range: float(sp, 28),
                    half_cost_perk: self.link(num(sp, 32))?,
                }
            }
            _ => return Err(EsmError(format!("unsupported item {}", latin1(tag)))),
        })
    }
}

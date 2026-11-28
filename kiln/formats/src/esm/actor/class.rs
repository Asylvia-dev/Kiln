//! CLAS layout in xEdit dev-4.1.5, [wbRecord(CLAS) in wbDefinitionsTES5.pas](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.5/Core/wbDefinitionsTES5.pas).
use super::*;

pub(super) const CONSUMED: &[Tag] = &[*b"EDID", *b"FULL", *b"DESC", *b"ICON", *b"DATA"];
pub(super) const IGNORED: &[Tag] = &[];

/// Skill index in CLAS/DATA and NPC_/DNAM. These start at zero, independent
/// of the actor-value numbers used by conditions.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[repr(u8)]
pub enum Skill {
    OneHanded,
    TwoHanded,
    Archery,
    Block,
    Smithing,
    HeavyArmor,
    LightArmor,
    Pickpocket,
    Lockpicking,
    Sneak,
    Alchemy,
    Speech,
    Alteration,
    Conjuration,
    Destruction,
    Illusion,
    Restoration,
    Enchanting,
}

impl Skill {
    pub const ORDER: [Self; 18] = [
        Self::OneHanded,
        Self::TwoHanded,
        Self::Archery,
        Self::Block,
        Self::Smithing,
        Self::HeavyArmor,
        Self::LightArmor,
        Self::Pickpocket,
        Self::Lockpicking,
        Self::Sneak,
        Self::Alchemy,
        Self::Speech,
        Self::Alteration,
        Self::Conjuration,
        Self::Destruction,
        Self::Illusion,
        Self::Restoration,
        Self::Enchanting,
    ];
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum TrainingSkill {
    Skill(Skill),
    /// xEdit defines the on-disk skill as a signed byte.
    Unknown(i8),
}

#[derive(Debug, PartialEq)]
pub struct ClassData {
    /// xEdit gives no meaning to the first four DATA bytes.
    pub unknown: [u8; 4],
    pub teaches: TrainingSkill,
    pub max_training_level: u8,
    /// In Skill::ORDER.
    pub skill_weights: [u8; 18],
    pub bleedout_default: f32,
    pub voice_points: u32,
    pub health_weight: u8,
    pub magicka_weight: u8,
    pub stamina_weight: u8,
    /// xEdit names only the first three attribute weights.
    pub unknown_weight: u8,
}

#[derive(Debug, Default)]
pub struct Class {
    pub form: u32,
    pub editor_id: Option<String>,
    pub name: Option<loot::Text>,
    pub description: Option<loot::Text>,
    pub icon: Option<String>,
    pub data: Option<ClassData>,
}

pub(super) fn decode(f: &mut Fields<'_>) -> R<Class> {
    let mut class = Class {
        form: f.id,
        ..Default::default()
    };
    let mut has_data = false;
    for (tag, b) in f.all {
        match tag {
            b"EDID" => class.editor_id = Some(crate::bin::latin1(b)),
            b"ICON" => class.icon = Some(crate::bin::latin1(b)),
            b"FULL" | b"DESC" => {
                let (slot, table) = if tag == b"DESC" {
                    (&mut class.description, loot::Table::DlStrings)
                } else {
                    (&mut class.name, loot::Table::Strings)
                };
                match f.text(tag, b, table) {
                    Ok(text) => *slot = Some(text),
                    Err(err) => f.audit.damaged(tag, err.to_string(), b),
                }
            }
            b"DATA" => {
                has_data = true;
                let data = match exact::<36>(tag, b) {
                    Ok(data) => data,
                    Err(err) => {
                        f.audit.damaged(tag, err.to_string(), b);
                        continue;
                    }
                };
                let teaches = match Skill::ORDER.get(usize::from(data[4])) {
                    Some(&skill) => TrainingSkill::Skill(skill),
                    None => {
                        f.audit.unknown(tag, "training skill", &data[4..5]);
                        TrainingSkill::Unknown(data[4] as i8)
                    }
                };
                f.audit.unknown(tag, "class DATA prefix", &data[..4]);
                f.audit
                    .unknown(tag, "fourth attribute weight", &data[35..36]);
                class.data = Some(ClassData {
                    unknown: data[..4].try_into().unwrap(),
                    teaches,
                    max_training_level: data[5],
                    skill_weights: data[6..24].try_into().unwrap(),
                    bleedout_default: float(&data, 24),
                    voice_points: num(&data, 28),
                    health_weight: data[32],
                    magicka_weight: data[33],
                    stamina_weight: data[34],
                    unknown_weight: data[35],
                });
            }
            _ => {}
        }
    }
    if !has_data {
        f.audit.issues.push("missing CLAS DATA".into());
    }
    Ok(class)
}

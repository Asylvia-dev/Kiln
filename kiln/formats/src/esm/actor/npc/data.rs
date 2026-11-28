//! Fixed-width parts of xEdit 4.1.5's NPC_ definition.
use super::*;

/// Names follow xEdit's ACBS word. Bits marked "provisional" carry a question mark in xEdit.
pub mod npc_flags {
    pub const FEMALE: u32 = 1;
    pub const ESSENTIAL: u32 = 1 << 1;
    pub const CHARGEN_FACE_PRESET: u32 = 1 << 2;
    pub const RESPAWN: u32 = 1 << 3;
    pub const AUTO_CALC_STATS: u32 = 1 << 4;
    pub const UNIQUE: u32 = 1 << 5;
    pub const DOES_NOT_AFFECT_STEALTH_METER: u32 = 1 << 6;
    pub const PC_LEVEL_MULT: u32 = 1 << 7;
    pub const USE_TEMPLATE_PROVISIONAL: u32 = 1 << 8;
    pub const UNKNOWN_9: u32 = 1 << 9;
    pub const UNKNOWN_10: u32 = 1 << 10;
    pub const PROTECTED: u32 = 1 << 11;
    pub const UNKNOWN_12: u32 = 1 << 12;
    pub const UNKNOWN_13: u32 = 1 << 13;
    pub const SUMMONABLE: u32 = 1 << 14;
    pub const UNKNOWN_15: u32 = 1 << 15;
    pub const DOES_NOT_BLEED: u32 = 1 << 16;
    pub const UNKNOWN_17: u32 = 1 << 17;
    pub const BLEEDOUT_OVERRIDE: u32 = 1 << 18;
    pub const OPPOSITE_GENDER_ANIMATIONS: u32 = 1 << 19;
    pub const SIMPLE_ACTOR: u32 = 1 << 20;
    pub const LOOPED_SCRIPT_PROVISIONAL: u32 = 1 << 21;
    pub const UNKNOWN_22: u32 = 1 << 22;
    pub const UNKNOWN_23: u32 = 1 << 23;
    pub const UNKNOWN_24: u32 = 1 << 24;
    pub const UNKNOWN_25: u32 = 1 << 25;
    pub const UNKNOWN_26: u32 = 1 << 26;
    pub const UNKNOWN_27: u32 = 1 << 27;
    pub const LOOPED_AUDIO_PROVISIONAL: u32 = 1 << 28;
    pub const GHOST: u32 = 1 << 29;
    pub const UNKNOWN_30: u32 = 1 << 30;
    pub const INVULNERABLE: u32 = 1 << 31;
    pub const UNKNOWN_BITS: u32 = UNKNOWN_9
        | UNKNOWN_10
        | UNKNOWN_12
        | UNKNOWN_13
        | UNKNOWN_15
        | UNKNOWN_17
        | UNKNOWN_22
        | UNKNOWN_23
        | UNKNOWN_24
        | UNKNOWN_25
        | UNKNOWN_26
        | UNKNOWN_27
        | UNKNOWN_30;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpcLevel {
    Fixed(i16),
    /// A signed multiplier in thousandths of the player's level.
    PlayerMultiplier(i16),
}

/// A template category is one of the bits in [`CATEGORIES`]. An unverified
/// candidate describes the editor grouping only. Keep the record's own value
/// available until the game's copy rule is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldSource {
    Category(u16),
    OwnRecord,
    Unverified(Option<u16>),
}

/// Supplier of the fields within ACBS, AIDT and DNAM. The template word itself
/// belongs to the current NPC at each hop. Pass one bit to `AcbsFlag`.
/// Field and flag names follow [xEdit's NPC_ definition][xedit]. The [UESP
/// template table][wiki] documents which editor controls each category copies.
///
/// [xedit]: https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.5/Core/wbDefinitionsTES5.pas#L10659-L10815
/// [wiki]: https://github.com/TES5Edit/meta/blob/master/UESPWiki/NPC_Def.wiki#L44-L59
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpcField {
    AcbsFlag(u32),
    TemplateFlags,
    Level,
    CalcMin,
    CalcMax,
    SpeedMultiplier,
    MagickaOffset,
    HealthOffset,
    StaminaOffset,
    DispositionBase,
    BleedoutOverride,
    AiData,
    SkillValues,
    SkillOffsets,
    CalculatedAttributes,
    FarAwayModelDistance,
    GearedUpWeapons,
}

impl NpcField {
    /// UESP lists six Base Data flags, sex under Traits, and level, autocalc,
    /// skills, speed and attributes under Stats. xEdit annotates AIDT with AI
    /// Data, unused disposition with Traits and the bleedout amount with Stats.
    /// xEdit gives no category for the separate ACBS bleedout flag.
    /// For stamina, UESP groups the attribute with Stats but xEdit annotates
    /// the ACBS offset with AI Data. The two sources leave its copy rule open.
    ///
    /// DNAM spans several editor tabs. UESP places geared-up items in Inventory.
    /// The [Traits tab] groups far-model distance with its model and opposite
    /// gender animations with sex. xEdit annotates the whole DNAM with Stats.
    /// The remaining unverified flags have no per-bit copy mask in either
    /// source. In particular the wiki's Base Data list does not settle Unique.
    ///
    /// [Traits tab]: https://ck.uesp.net/wiki/Traits_Tab
    pub fn source(self) -> FieldSource {
        use loot::TemplateFlags as T;
        use npc_flags::*;
        use FieldSource::*;
        use NpcField::*;
        match self {
            AcbsFlag(bit) => match bit {
                FEMALE | OPPOSITE_GENDER_ANIMATIONS => Category(T::TRAITS),
                AUTO_CALC_STATS | PC_LEVEL_MULT => Category(T::STATS),
                ESSENTIAL
                | PROTECTED
                | RESPAWN
                | SUMMONABLE
                | SIMPLE_ACTOR
                | DOES_NOT_AFFECT_STEALTH_METER => Category(T::BASE_DATA),
                UNIQUE | GHOST | INVULNERABLE | DOES_NOT_BLEED | CHARGEN_FACE_PRESET => {
                    Unverified(Some(T::BASE_DATA))
                }
                BLEEDOUT_OVERRIDE => Unverified(Some(T::STATS)),
                _ => Unverified(None), // unnamed, provisional or not a single bit
            },
            TemplateFlags => OwnRecord,
            Level | CalcMin | CalcMax | SpeedMultiplier | MagickaOffset | HealthOffset
            | BleedoutOverride | SkillValues | SkillOffsets | CalculatedAttributes => {
                Category(T::STATS)
            }
            StaminaOffset => Unverified(Some(T::STATS)),
            DispositionBase => Category(T::TRAITS),
            AiData => Category(T::AI_DATA),
            FarAwayModelDistance => Unverified(Some(T::TRAITS)),
            GearedUpWeapons => Category(T::INVENTORY),
        }
    }
}

/// On-disk ACBS values, including signed offsets to the actor's attributes.
/// See [`NpcField::source`] for each scalar and each individual flag.
#[derive(Debug, PartialEq)]
pub struct ActorConfiguration {
    pub flags: u32,
    pub magicka_offset: i16,
    pub stamina_offset: i16,
    pub level: NpcLevel,
    pub calc_min: u16,
    /// Zero leaves a player multiplier without an upper bound (e.g. J'zargo).
    pub calc_max: u16,
    pub speed_multiplier: u16,
    pub disposition_base: i16,
    /// Npc::template_flags holds the intervening ACBS template word, read by loot.
    pub health_offset: i16,
    pub bleedout_override: u16,
}
impl ActorConfiguration {
    /// Finite upper bound for a player multiplier, if one is set.
    pub fn level_cap(&self) -> Option<std::num::NonZeroU16> {
        std::num::NonZeroU16::new(self.calc_max)
    }

    pub(super) fn read(audit: &mut Audit, b: &[u8]) -> R<Self> {
        exact::<24>(b"ACBS", b)?;
        let flags = num(b, 0);
        let unknown = flags & npc_flags::UNKNOWN_BITS;
        if unknown != 0 {
            audit.unknown(b"ACBS", "unnamed actor flags", &unknown.to_le_bytes());
        }
        let level = word(b, 8) as i16;
        Ok(Self {
            flags,
            magicka_offset: word(b, 4) as i16,
            stamina_offset: word(b, 6) as i16,
            level: if flags & npc_flags::PC_LEVEL_MULT != 0 {
                NpcLevel::PlayerMultiplier(level)
            } else {
                NpcLevel::Fixed(level)
            },
            calc_min: word(b, 10),
            calc_max: word(b, 12),
            speed_multiplier: word(b, 14),
            disposition_base: word(b, 16) as i16,
            health_offset: word(b, 20) as i16,
            bleedout_override: word(b, 22),
        })
    }
}

macro_rules! ai_enum {
    ($name:ident, $($n:literal => $variant:ident),+) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum $name { $($variant,)+ Unknown(u8) }
        impl $name {
            fn read(v: u8, audit: &mut Audit) -> Self {
                match v {
                    $($n => Self::$variant,)+
                    _ => { audit.unknown(b"AIDT", stringify!($name), &[v]); Self::Unknown(v) }
                }
            }
        }
    };
}
ai_enum!(Aggression, 0=>Unaggressive, 1=>Aggressive, 2=>VeryAggressive, 3=>Frenzied);
ai_enum!(Confidence, 0=>Cowardly, 1=>Cautious, 2=>Average, 3=>Brave, 4=>Foolhardy);
ai_enum!(Morality, 0=>AnyCrime, 1=>ViolenceAgainstEnemies, 2=>PropertyCrimeOnly, 3=>NoCrime);
ai_enum!(Mood, 0=>Neutral, 1=>Angry, 2=>Fear, 3=>Happy, 4=>Sad, 5=>Surprised, 6=>Puzzled, 7=>Disgusted);
ai_enum!(Assistance, 0=>Nobody, 1=>Allies, 2=>FriendsAndAllies);
ai_enum!(AggroRadiusBehavior, 0=>Disabled, 1=>Enabled);

/// AIDT uses the AI Data supplier for all its AI parameters. See [`NpcField::AiData`].
#[derive(Debug, PartialEq)]
pub struct AiData {
    pub aggression: Aggression,
    pub confidence: Confidence,
    pub energy: u8,
    pub morality: Morality,
    pub mood: Mood,
    pub assistance: Assistance,
    pub aggro_radius_behavior: AggroRadiusBehavior,
    pub unused: u8,
    pub warn_radius: u32,
    pub warn_attack_radius: u32,
    pub attack_radius: u32,
}
impl AiData {
    pub(super) fn read(audit: &mut Audit, b: &[u8]) -> R<Self> {
        exact::<20>(b"AIDT", b)?;
        Ok(Self {
            aggression: Aggression::read(b[0], audit),
            confidence: Confidence::read(b[1], audit),
            energy: b[2],
            morality: Morality::read(b[3], audit),
            mood: Mood::read(b[4], audit),
            assistance: Assistance::read(b[5], audit),
            aggro_radius_behavior: AggroRadiusBehavior::read(b[6], audit),
            unused: b[7],
            warn_radius: num(b, 8),
            warn_attack_radius: num(b, 12),
            attack_radius: num(b, 16),
        })
    }
}

/// Both DNAM arrays are indexed by a skill's position in `Skill::ORDER`, as in CLAS.
/// Health, magicka and stamina are the editor's calculated values. Shipped
/// records can contain apparently uninitialised values here. ACBS holds the
/// signed offsets. See [`NpcField::source`] for the DNAM field groups.
#[derive(Debug, PartialEq)]
pub struct NpcSkills {
    pub values: [u8; 18],
    pub offsets: [u8; 18],
    pub health: u16,
    pub magicka: u16,
    pub stamina: u16,
    pub far_away_model_distance: f32,
    pub geared_up_weapons: u8,
}
impl NpcSkills {
    pub(super) fn read(b: &[u8]) -> R<Self> {
        exact::<52>(b"DNAM", b)?;
        Ok(Self {
            values: b[..18].try_into().unwrap(),
            offsets: b[18..36].try_into().unwrap(),
            health: word(b, 36),
            magicka: word(b, 38),
            stamina: word(b, 40),
            far_away_model_distance: float(b, 44),
            geared_up_weapons: b[48],
        })
    }
}

/// Names of the first eighteen NAM9 floats in disk order. xEdit leaves the nineteenth unnamed.
pub const FACE_MORPH_ORDER: [&str; 18] = [
    "Nose long/short",
    "Nose up/down",
    "Jaw up/down",
    "Jaw narrow/wide",
    "Jaw forward/back",
    "Cheeks up/down",
    "Cheeks forward/back",
    "Eyes up/down",
    "Eyes in/out",
    "Brows up/down",
    "Brows in/out",
    "Brows forward/back",
    "Lips up/down",
    "Lips in/out",
    "Chin narrow/wide",
    "Chin up/down",
    "Chin underbite/overbite",
    "Eyes forward/back",
];
#[derive(Debug, PartialEq)]
pub struct FaceMorph {
    pub values: [f32; 18],
    pub unknown: [u8; 4],
}
#[derive(Debug, PartialEq)]
pub struct FaceParts {
    pub nose: u32,
    pub unknown: i32,
    pub eyes: u32,
    pub mouth: u32,
}
#[derive(Debug, Default, PartialEq)]
pub struct TintLayer {
    pub index: u16,
    pub color_rgba: Option<[u8; 4]>,
    /// Interpolation in hundredths.
    pub interpolation: Option<u32>,
    pub preset: Option<i16>,
}

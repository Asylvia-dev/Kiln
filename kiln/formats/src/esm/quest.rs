//! Skyrim QUST, DIAL, INFO, DLBR and SCEN, including their nested groups.
//! Layouts: xEdit, wbRecord(QUST/DIAL/INFO/DLBR/SCEN) in wbDefinitionsTES5.pas.
//! https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas
use super::{
    condition::Condition,
    merged_records::checked_subrecords,
    script::{Script, Vmad},
    strings::{LocalizedText, Strings, Table},
    EsmError, Item, MergedIndex, MergedRecord, REC_DELETED,
};
use crate::{bin::latin1, bsa::Assets};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Deref,
};

/// Error shared by the quest-family, condition, VMAD and localized string readers.
#[derive(Debug)]
pub struct ReaderError(pub String);
impl std::fmt::Display for ReaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ReaderError {}
type R<T> = Result<T, ReaderError>;

impl From<String> for ReaderError {
    fn from(detail: String) -> Self {
        Self(detail)
    }
}

macro_rules! reader_error_from {
    ($($source:ty),+) => { $(impl From<$source> for ReaderError {
        fn from(error: $source) -> Self { Self(error.to_string()) }
    })+ };
}
reader_error_from!(
    &str,
    EsmError,
    crate::bin::Eof,
    std::array::TryFromSliceError,
    std::io::Error,
    std::path::StripPrefixError
);

type Tag = [u8; 4];
pub type Link = Option<u32>;
/// Defined bits of the raw flags in each quest-family record.
pub mod flags {
    pub mod quest {
        pub const START_GAME_ENABLED: u16 = 1 << 0;
        pub const COMPLETED: u16 = 1 << 1;
        pub const ADD_IDLE_TOPIC_TO_HELLO: u16 = 1 << 2;
        pub const ALLOW_REPEATED_STAGES: u16 = 1 << 3;
        pub const STARTS_ENABLED: u16 = 1 << 4;
        pub const DISPLAYED_IN_HUD: u16 = 1 << 5;
        pub const FAILED: u16 = 1 << 6;
        pub const STAGE_WAIT: u16 = 1 << 7;
        pub const RUN_ONCE: u16 = 1 << 8;
        pub const EXCLUDE_FROM_DIALOGUE_EXPORT: u16 = 1 << 9;
        pub const WARN_ON_ALIAS_FILL_FAILURE: u16 = 1 << 10;
        pub const ACTIVE: u16 = 1 << 11;
        pub const REPEATS_CONDITIONS: u16 = 1 << 12;
        pub const KEEP_INSTANCE: u16 = 1 << 13;
        pub const WANT_DORMANT: u16 = 1 << 14;
        pub const HAS_DIALOGUE_DATA: u16 = 1 << 15;
    }

    pub mod stage {
        pub const START_UP: u8 = 1 << 1;
        pub const SHUT_DOWN: u8 = 1 << 2;
        pub const KEEP_INSTANCE: u8 = 1 << 3;
    }

    pub mod log_entry {
        pub const COMPLETE_QUEST: u8 = 1 << 0;
        pub const FAIL_QUEST: u8 = 1 << 1;
    }

    pub mod objective {
        pub const OR_WITH_PREVIOUS: u32 = 1 << 0;
    }

    pub mod target {
        pub const COMPASS_MARKER_IGNORES_LOCKS: u8 = 1 << 0;
    }

    pub mod reference_alias {
        pub const RESERVES_REFERENCE: u32 = 1 << 0;
        pub const OPTIONAL: u32 = 1 << 1;
        pub const QUEST_OBJECT: u32 = 1 << 2;
        pub const ALLOW_REUSE_IN_QUEST: u32 = 1 << 3;
        pub const ALLOW_DEAD: u32 = 1 << 4;
        pub const IN_LOADED_AREA: u32 = 1 << 5;
        pub const ESSENTIAL: u32 = 1 << 6;
        pub const ALLOW_DISABLED: u32 = 1 << 7;
        pub const STORES_TEXT: u32 = 1 << 8;
        pub const ALLOW_RESERVED: u32 = 1 << 9;
        pub const PROTECTED: u32 = 1 << 10;
        /// xEdit "Forced By Aliases", distinct from ALFI on the alias doing the filling.
        /// <https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas#L8518-L8529>
        pub const FORCED_BY_ALIASES: u32 = 1 << 11;
        pub const ALLOW_DESTROYED: u32 = 1 << 12;
        pub const CLOSEST: u32 = 1 << 13;
        pub const USES_STORED_TEXT: u32 = 1 << 14;
        pub const INITIALLY_DISABLED: u32 = 1 << 15;
        pub const CLEAR_NAMES_WHEN_REMOVED: u32 = 1 << 17;
    }

    pub mod location_alias {
        pub const RESERVES_LOCATION: u32 = 1 << 0;
        pub const OPTIONAL: u32 = 1 << 1;
        pub const ALLOW_REUSE_IN_QUEST: u32 = 1 << 3;
        pub const STORES_TEXT: u32 = 1 << 8;
        pub const ALLOW_RESERVED: u32 = 1 << 9;
        /// <https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas#L8605-L8621>
        pub const FORCED_BY_ALIASES: u32 = 1 << 11;
        pub const ALLOW_CLEARED: u32 = 1 << 16;
    }

    pub mod topic {
        pub const DO_ALL_BEFORE_REPEATING: u8 = 1 << 0;
    }

    pub mod branch {
        pub const TOP_LEVEL: u32 = 1 << 0;
        pub const BLOCKING: u32 = 1 << 1;
        pub const EXCLUSIVE: u32 = 1 << 2;
    }

    pub mod info {
        pub const GOODBYE: u16 = 1 << 0;
        pub const RANDOM: u16 = 1 << 1;
        pub const SAY_ONCE: u16 = 1 << 2;
        pub const REQUIRES_PLAYER_ACTIVATION: u16 = 1 << 3;
        pub const INFO_REFUSAL: u16 = 1 << 4;
        pub const RANDOM_END: u16 = 1 << 5;
        pub const INVISIBLE_CONTINUE: u16 = 1 << 6;
        pub const WALK_AWAY: u16 = 1 << 7;
        pub const WALK_AWAY_INVISIBLE_IN_MENU: u16 = 1 << 8;
        pub const FORCE_SUBTITLE: u16 = 1 << 9;
        pub const CAN_MOVE_WHILE_GREETING: u16 = 1 << 10;
        pub const NO_LIP_FILE: u16 = 1 << 11;
        pub const REQUIRES_POST_PROCESSING: u16 = 1 << 12;
        pub const AUDIO_OUTPUT_OVERRIDE: u16 = 1 << 13;
        pub const SPENDS_FAVOR_POINTS: u16 = 1 << 14;
    }

    pub mod response {
        pub const USE_EMOTION_ANIMATION: u8 = 1 << 0;
    }

    pub mod scene {
        pub const BEGIN_ON_QUEST_START: u32 = 1 << 0;
        pub const STOP_QUEST_ON_END: u32 = 1 << 1;
        pub const SHOW_ALL_TEXT: u32 = 1 << 2;
        pub const REPEAT_CONDITIONS_WHILE_TRUE: u32 = 1 << 3;
        pub const INTERRUPTIBLE: u32 = 1 << 4;
    }

    pub mod actor {
        pub const NO_PLAYER_ACTIVATION: u32 = 1 << 0;
        pub const OPTIONAL: u32 = 1 << 1;
    }

    pub mod actor_behavior {
        pub const DEATH_PAUSE_UNUSED: u32 = 1 << 0;
        pub const DEATH_END: u32 = 1 << 1;
        pub const COMBAT_PAUSE: u32 = 1 << 2;
        pub const COMBAT_END: u32 = 1 << 3;
        pub const DIALOGUE_PAUSE: u32 = 1 << 4;
        pub const DIALOGUE_END: u32 = 1 << 5;
        pub const OBS_COM_PAUSE: u32 = 1 << 6;
        pub const OBS_COM_END: u32 = 1 << 7;
    }

    pub mod action {
        pub const FACE_TARGET: u32 = 1 << 15;
        pub const LOOPING: u32 = 1 << 16;
        pub const HEADTRACK_PLAYER: u32 = 1 << 17;
    }
}

/// Bytes in the contributor's localization encoding, or None when no text is available.
pub type Text = Option<LocalizedText>;

#[derive(Debug, Default)]
pub struct Record<T> {
    pub editor_id: String,
    pub scripts: Option<Vmad>,
    pub body: T,
    /// File-relative IDs in record-specific fields that exceeded the contributor's
    /// self slot, paired with the identity selected by the load order.
    pub clamped_links: Vec<(u32, u32)>,
    /// Old Creation Kit compiled script blocks and fields xEdit identifies as opaque.
    pub legacy: Vec<(Tag, Vec<u8>)>,
    pub unlisted: Vec<(Tag, Vec<u8>)>,
    /// Unexpected payloads of recognized delimiters, in occurrence order.
    pub marker_payloads: Vec<(Tag, Vec<u8>)>,
    pub issues: Vec<String>,
}
impl<T> Deref for Record<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.body
    }
}

#[derive(Debug, Default)]
pub struct Quest {
    pub name: Text,
    pub flags: u16,
    pub priority: u8,
    pub form_version: u8,
    pub kind: u32,
    pub event: Option<Tag>,
    pub filter: String,
    pub globals: Vec<Link>,
    pub description: String,
    pub dialogue_conditions: Vec<Condition>,
    pub event_conditions: Vec<Condition>,
    pub stages: Vec<Stage>,
    pub objectives: Vec<Objective>,
    pub next_alias: u32,
    pub aliases: Vec<Alias>,
    pub targets: Vec<Target<Link>>,
}
#[derive(Debug)]
pub struct Stage {
    pub number: u16,
    pub flags: u8,
    pub logs: Vec<LogEntry>,
}
#[derive(Debug, Default)]
pub struct LogEntry {
    pub flags: u8,
    pub conditions: Vec<Condition>,
    pub journal: Text,
    pub next_quest: Link,
}
#[derive(Debug, Default)]
pub struct Objective {
    pub number: u16,
    pub flags: u32,
    pub text: Text,
    pub targets: Vec<Target<i32>>,
}
#[derive(Debug)]
pub struct Target<T> {
    pub target: T,
    pub flags: u8,
    pub conditions: Vec<Condition>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum AliasKind {
    Reference,
    Location,
}
#[derive(Debug)]
pub struct Alias {
    pub kind: AliasKind,
    pub id: u32,
    pub name: String,
    /// Script bindings from this quest VMAD for this alias ID.
    pub scripts: Vec<Script>,
    /// Ordered source fields for inspection and lossless survey output.
    pub fields: Vec<AliasField>,
}
#[derive(Debug, PartialEq)]
pub enum AliasFill<'a> {
    /// No fill source or match conditions. A script or another alias can supply the value.
    NoFill,
    ForcedReference(Link),
    UniqueActor(Link),
    SpecificLocation(Link),
    LocationAliasReference {
        alias: i32,
        ref_type: Link,
    },
    ReferenceAliasLocation {
        alias: i32,
        keyword: Link,
    },
    ExternalAlias {
        quest: Link,
        alias: Option<i32>,
    },
    CreatedObject {
        object: Link,
        placement: Option<CreateAt>,
        level: Option<u32>,
    },
    FindMatchingReference {
        near_alias: Option<i32>,
        near_type: Option<u32>,
        conditions: Vec<&'a Condition>,
    },
    FindMatchingLocation {
        conditions: Vec<&'a Condition>,
    },
    FromEvent {
        event: Tag,
        member: Option<&'a [u8]>,
        conditions: Vec<&'a Condition>,
    },
}

#[derive(Debug, PartialEq)]
pub enum CreateAt {
    AtAlias(i16),
    InAlias(i16),
    Unknown { alias: i16, mode: u16 },
}

#[derive(Debug)]
pub struct InventoryEntry<'a> {
    pub item: Link,
    pub count: i32,
    pub ownership: Option<InventoryOwnership<'a>>,
}

#[derive(Debug)]
pub struct InventoryOwnership<'a> {
    pub owner: Link,
    pub rule: &'a OwnershipRule,
    pub condition: f32,
}

impl Alias {
    fn forms(&self, kind: AliasLink) -> impl DoubleEndedIterator<Item = Link> + '_ {
        self.fields.iter().filter_map(move |f| match f.value {
            AliasValue::Form(k, v) if k == kind => Some(v),
            _ => None,
        })
    }
    fn index(&self, kind: AliasIndex) -> Option<i32> {
        self.fields.iter().rev().find_map(|f| match f.value {
            AliasValue::Alias(k, v) if k == kind => Some(v),
            _ => None,
        })
    }
    pub fn flags(&self) -> u32 {
        self.fields
            .iter()
            .rev()
            .find_map(|f| match f.value {
                AliasValue::Flags(bits) => Some(bits),
                _ => None,
            })
            .unwrap_or_default()
    }
    pub fn conditions(&self) -> impl Iterator<Item = &Condition> {
        self.fields.iter().filter_map(|f| match &f.value {
            AliasValue::Condition(c) => Some(c),
            _ => None,
        })
    }
    pub fn packages(&self) -> impl Iterator<Item = Link> + '_ {
        self.forms(AliasLink::Package)
    }
    pub fn factions(&self) -> impl Iterator<Item = Link> + '_ {
        self.forms(AliasLink::Faction)
    }
    pub fn spells(&self) -> impl Iterator<Item = Link> + '_ {
        self.forms(AliasLink::Spell)
    }
    pub fn inventory(&self) -> impl Iterator<Item = InventoryEntry<'_>> {
        self.fields.iter().enumerate().filter_map(|(i, f)| {
            let AliasValue::Inventory { item, count } = f.value else {
                return None;
            };
            let ownership = self.fields.get(i + 1).and_then(|f| match &f.value {
                AliasValue::InventoryExtra { owner, rule, condition } => Some(InventoryOwnership {
                    owner: *owner,
                    rule,
                    condition: *condition,
                }),
                _ => None,
            });
            Some(InventoryEntry { item, count, ownership })
        })
    }
    /// Interpret xEdit's QUST Fill Type union, preserving absent companion fields.
    pub fn fill(&self) -> AliasFill<'_> {
        use AliasFill::*;
        for field in self.fields.iter().rev() {
            match &field.value {
                AliasValue::Form(AliasLink::ForcedReference, v) => return ForcedReference(*v),
                AliasValue::Form(AliasLink::UniqueActor, v) => return UniqueActor(*v),
                AliasValue::Form(AliasLink::SpecificLocation, v) => return SpecificLocation(*v),
                AliasValue::Form(AliasLink::ExternalQuest, quest) => {
                    return ExternalAlias {
                        quest: *quest,
                        alias: self.index(AliasIndex::External),
                    }
                }
                AliasValue::Alias(AliasIndex::Location, alias) => {
                    return match self.kind {
                        AliasKind::Reference => LocationAliasReference {
                            alias: *alias,
                            ref_type: self.forms(AliasLink::RefType).next_back().flatten(),
                        },
                        AliasKind::Location => ReferenceAliasLocation {
                            alias: *alias,
                            keyword: self.forms(AliasLink::Keyword).next_back().flatten(),
                        },
                    };
                }
                AliasValue::Form(AliasLink::CreatedObject, object) => {
                    let placement = self.fields.iter().rev().find_map(|f| match f.value {
                        AliasValue::CreateAt { alias, mode } => Some(match mode {
                            0 => CreateAt::AtAlias(alias),
                            0x8000 => CreateAt::InAlias(alias),
                            _ => CreateAt::Unknown { alias, mode },
                        }),
                        _ => None,
                    });
                    let level = self.fields.iter().rev().find_map(|f| match f.value {
                        AliasValue::Level(v) => Some(v),
                        _ => None,
                    });
                    return CreatedObject {
                        object: *object,
                        placement,
                        level,
                    };
                }
                AliasValue::FromEvent(event) => {
                    let member = self.fields.iter().rev().find_map(|f| match &f.value {
                        AliasValue::EventData(b) => Some(b.as_slice()),
                        _ => None,
                    });
                    return FromEvent {
                        event: *event,
                        member,
                        conditions: self.conditions().collect(),
                    };
                }
                _ => {}
            }
        }
        let conditions: Vec<_> = self.conditions().collect();
        match self.kind {
            AliasKind::Location if conditions.is_empty() => NoFill,
            AliasKind::Location => FindMatchingLocation { conditions },
            AliasKind::Reference => {
                let near_alias = self.index(AliasIndex::Near);
                let near_type = self.fields.iter().rev().find_map(|f| match f.value {
                    AliasValue::NearType(v) => Some(v),
                    _ => None,
                });
                if near_alias.is_none() && near_type.is_none() && conditions.is_empty() {
                    return NoFill;
                }
                FindMatchingReference {
                    near_alias,
                    near_type,
                    conditions,
                }
            }
        }
    }
}

#[derive(Debug)]
pub struct AliasField {
    pub tag: Tag,
    pub value: AliasValue,
}
/// COED's second word is selected by its owner's record type.
#[derive(Debug)]
pub enum OwnershipRule {
    Global(Link),
    RequiredRank(i32),
    Unused(u32),
}
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub enum AliasLink {
    ForcedReference,
    UniqueActor,
    SpecificLocation,
    ExternalQuest,
    CreatedObject,
    RefType,
    Keyword,
    Package,
    VoiceTypes,
    Faction,
    Spell,
    DisplayName,
    Spectator,
    Observe,
    Guard,
    Combat,
}
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub enum AliasIndex {
    ForceInto,
    Location,
    External,
    Near,
}
#[derive(Debug)]
pub enum AliasValue {
    Flags(u32),
    Form(AliasLink, Link),
    Alias(AliasIndex, i32),
    CreateAt {
        alias: i16,
        mode: u16,
    },
    Level(u32),
    NearType(u32),
    FromEvent(Tag),
    EventData(Vec<u8>),
    Condition(Condition),
    Keywords(Vec<Link>),
    Inventory {
        item: Link,
        count: i32,
    },
    InventoryExtra {
        owner: Link,
        rule: OwnershipRule,
        condition: f32,
    },
    Count(u32),
}

#[derive(Debug, Default)]
pub struct Topic {
    pub name: Text,
    pub priority: f32,
    pub branch: Link,
    pub quest: Link,
    pub flags: u8,
    pub category: u8,
    pub subtype: u16,
    pub subtype_name: Tag,
    pub info_count: u32,
}
#[derive(Debug, Default)]
pub struct Branch {
    pub quest: Link,
    pub category: u32,
    pub flags: u32,
    pub starting_topic: Link,
}

#[derive(Debug, Default)]
pub struct Info {
    pub topic: Link,
    pub explicit_topic: Link,
    pub previous: Link,
    pub flags: u16,
    pub reset_hours_raw: u16,
    pub favor: u8,
    pub shared: Link,
    pub links: Vec<Link>,
    pub walk_away: Link,
    pub speaker: Link,
    pub output: Link,
    pub prompt: Text,
    pub responses: Vec<Response>,
    pub conditions: Vec<Condition>,
    pub legacy_quest_links: Vec<Link>,
}
impl Info {
    /// Reset interval in game hours, decoded from INFO ENAM.
    /// <https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbDefinitionsTES5.pas#L7777>
    pub fn reset_hours(&self) -> f32 {
        f32::from(self.reset_hours_raw) / 2730.625
    }
}

#[derive(Debug, Default)]
pub struct Response {
    pub emotion: u32,
    pub intensity: u32,
    pub number: u8,
    pub sound: Link,
    pub flags: u8,
    pub text: Text,
    pub notes: String,
    pub edits: String,
    pub speaker_idle: Link,
    pub listener_idle: Link,
    pub voice: ResponseVoice,
}
/// The asset stem always exists as a name, even for an unvoiced line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFile {
    pub stem: String,
    pub formats: VoiceFormats,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceFormats {
    pub fuz: bool,
    pub wav: bool,
    pub xwm: bool,
    pub lip: bool,
}
impl VoiceFile {
    pub fn paths(&self) -> impl Iterator<Item = String> + '_ {
        let f = self.formats;
        [("fuz", f.fuz), ("lip", f.lip), ("wav", f.wav), ("xwm", f.xwm)]
            .into_iter()
            .filter(|(_, present)| *present)
            .map(|(ext, _)| format!("{}.{ext}", self.stem))
    }
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ResponseVoice {
    pub plugin: String,
    pub filename: String,
    /// Inventory grouped by actual stem. Includes recordings left under older editor IDs.
    pub recordings: Vec<VoiceFile>,
}
impl ResponseVoice {
    /// Expected extensionless asset path and the extensions present at precisely that path.
    pub fn for_voice_type(&self, voice_type: &str) -> VoiceFile {
        let stem = format!(
            r"sound\voice\{}\{}\{}",
            self.plugin,
            voice_type.to_ascii_lowercase(),
            self.filename
        );
        let formats = self
            .recordings
            .iter()
            .find(|r| r.stem == stem)
            .map(|r| r.formats)
            .unwrap_or_default();
        VoiceFile { stem, formats }
    }
}

#[derive(Debug, Default)]
pub struct Scene {
    pub flags: u32,
    pub phases: Vec<Phase>,
    pub actors: Vec<Actor>,
    pub actions: Vec<Action>,
    pub quest: Link,
    pub last_action: u32,
    pub conditions: Vec<Condition>,
    pub legacy_refs: Vec<Link>,
}
#[derive(Debug, Default)]
pub struct Phase {
    pub name: Option<String>,
    pub start: Vec<Condition>,
    pub completion: Vec<Condition>,
    pub editor_width: u32,
}
#[derive(Debug, Default)]
pub struct Actor {
    pub alias: i32,
    pub flags: u32,
    pub behavior: u32,
}
#[derive(Debug)]
pub enum ActionKind {
    Dialogue,
    Package,
    Timer,
    /// The type code and all fields up to the closing ANAM.
    Unknown { code: u16, fields: Vec<(Tag, Vec<u8>)> },
}
#[derive(Debug)]
pub struct Action {
    pub kind: ActionKind,
    pub name: Option<String>,
    pub actor: Option<i32>,
    /// xEdit labels action LNAM as unknown. Preserve its payload.
    pub lnam: Option<Vec<u8>>,
    pub index: u32,
    pub flags: u32,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub seconds: Option<f32>,
    pub topic: Option<Link>,
    pub packages: Vec<Link>,
    pub headtrack: Option<i32>,
    pub loop_min: Option<f32>,
    pub loop_max: Option<f32>,
    pub emotion: Option<u32>,
    pub intensity: Option<u32>,
}

pub struct QuestReader<'a> {
    pub index: &'a MergedIndex,
    pub strings: Strings,
    dialogue: DialogueIndex,
    voices: BTreeMap<VoiceKey, Vec<VoiceFile>>,
}

fn u32_field(b: &[u8]) -> R<u32> {
    Ok(u32::from_le_bytes(b.try_into()?))
}
fn u16_field(b: &[u8]) -> R<u16> {
    Ok(u16::from_le_bytes(b.try_into()?))
}
struct Source<'a> {
    index: &'a MergedIndex,
    record: &'a MergedRecord,
    clamped: Vec<(u32, u32)>,
    unlisted: Vec<(Tag, Vec<u8>)>,
    marker_payloads: Vec<(Tag, Vec<u8>)>,
    remaining: &'a [(Tag, &'a [u8])],
    seen: BTreeSet<(Tag, &'static str, usize, usize)>,
    issues: Vec<String>,
}

impl Source<'_> {
    fn scalar(&mut self, tag: Tag, scope: &'static str, group: usize, child: usize) {
        if !self.seen.insert((tag, scope, group, child)) {
            self.issues
                .push(format!("repeated {} in {scope} {group}/{child}", latin1(&tag)));
        }
    }

    fn link(&mut self, raw: u32) -> R<Link> {
        let link = self.index.resolve(self.record, raw)?.map(|f| f.global);
        if let Some(global) = link {
            let masters = &self.index.order().plugins()[self.record.contributor].header.masters;
            if (raw >> 24) as usize > masters.len() {
                self.clamped.push((raw, global));
            }
        }
        Ok(link)
    }
}

struct Field<'a> {
    tag: Tag,
    b: &'a [u8],
    condition: Option<Condition>,
}
impl Field<'_> {
    fn number(&self) -> R<u32> {
        u32_field(self.b)
    }
    fn float(&self) -> R<f32> {
        Ok(f32::from_bits(self.number()?))
    }
    fn marker(&self, source: &mut Source) {
        if !self.b.is_empty() {
            source.issues.push(format!("{} marker has {} payload bytes", latin1(&self.tag), self.b.len()));
            source.marker_payloads.push((self.tag, self.b.to_vec()));
        }
    }
}

impl<'a> QuestReader<'a> {
    pub fn new(index: &'a MergedIndex, assets: &Assets, language: &str) -> R<Self> {
        Ok(Self {
            index,
            strings: Strings::load(index, assets, language)?,
            dialogue: DialogueIndex::load(index)?,
            voices: voice_index(index, assets)?,
        })
    }
    pub fn info_parents(&self) -> &BTreeMap<u32, u32> {
        &self.dialogue.parents
    }

    /// Live child INFOs in evaluation order after all active overrides.
    pub fn topic_infos(&self, topic: u32) -> &[u32] {
        self.dialogue
            .topic_infos
            .get(&topic)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Live DIALs whose winning BNAM names this branch, in global form order.
    pub fn branch_topics(&self, branch: u32) -> &[u32] {
        self.dialogue
            .branch_topics
            .get(&branch)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn dialogue_issues(&self) -> &[String] {
        &self.dialogue.issues
    }

    fn text(&self, rec: &MergedRecord, table: Table, b: &[u8]) -> R<Text> {
        Ok(self.strings.text(rec, table, b)?)
    }

    fn record<T: Default>(
        &self,
        id: u32,
        tag: &Tag,
        mut visit: impl FnMut(&mut Source, &mut T, Field) -> R<()>,
    ) -> R<Record<T>> {
        let rec = self
            .index
            .get(id)
            .filter(|r| r.header.tag == *tag && r.header.flags & REC_DELETED == 0)
            .ok_or_else(|| format!("missing live {} {id:08X}", latin1(tag)))?;
        let data = self.index.data(rec)?;
        let fields = checked_subrecords(&data)?;
        let mut result = Record::default();
        let mut source = Source {
            index: self.index,
            record: rec,
            clamped: Vec::new(),
            unlisted: Vec::new(),
            marker_payloads: Vec::new(),
            remaining: &fields,
            seen: BTreeSet::new(),
            issues: Vec::new(),
        };
        while let Some((&(tag, b), rest)) = source.remaining.split_first() {
            let fields = source.remaining;
            source.remaining = rest;
            let scalar = match &rec.header.tag {
                b"DIAL" => matches!(
                    &tag,
                    b"FULL" | b"PNAM" | b"BNAM" | b"QNAM" | b"DATA" | b"SNAM" | b"TIFC"
                ),
                b"DLBR" => matches!(&tag, b"QNAM" | b"TNAM" | b"DNAM" | b"SNAM"),
                b"QUST" => matches!(&tag, b"FULL" | b"DNAM" | b"ENAM" | b"FLTR" | b"ANAM"),
                b"INFO" => matches!(
                    &tag,
                    b"TPIC" | b"PNAM" | b"DNAM" | b"TWAT" | b"ANAM" | b"ONAM" | b"ENAM" | b"CNAM" | b"RNAM" | b"DATA"
                ),
                _ => false,
            };
            if scalar || matches!(&tag, b"EDID" | b"VMAD") {
                source.scalar(tag, "record", 0, 0);
            }
            match &tag {
                b"EDID" => result.editor_id = latin1(b),
                b"VMAD" => {
                    let vm = self.index.vmad(rec, b)?;
                    if let Some((issue, _)) = &vm.opaque_tail {
                        source.issues.push(issue.clone());
                    }
                    result.scripts = Some(vm);
                }
                b"SCHR" | b"SCTX" | b"SCDA" => result.legacy.push((tag, b.to_vec())),
                b"VNAM" if rec.header.tag == *b"SCEN" => result.legacy.push((tag, b.to_vec())),
                b"QNAM" if rec.header.tag == *b"QUST" => result.legacy.push((tag, b.to_vec())),
                b"DATA" if rec.header.tag == *b"INFO" => result.legacy.push((tag, b.to_vec())),
                _ => {
                    let condition = if tag == *b"CTDA" {
                        let (condition, n) = self.index.condition(rec, fields)?;
                        source.remaining = &fields[n..];
                        if let Condition::Unknown { issues, .. } = &condition {
                            source.issues.extend(issues.iter().cloned());
                        }
                        Some(condition)
                    } else {
                        None
                    };
                    visit(&mut source, &mut result.body, Field { tag, b, condition })
                        .map_err(|e| format!("{} {id:08X} {}: {e}", latin1(&rec.header.tag), latin1(&tag)))?;
                }
            }
        }
        result.issues = source.issues;
        result.unlisted = source.unlisted;
        result.marker_payloads = source.marker_payloads;
        result.clamped_links = source.clamped;
        Ok(result)
    }

    pub fn topic(&self, id: u32) -> R<Record<Topic>> {
        self.record(id, b"DIAL", |source, t: &mut Topic, f| {
            match &f.tag {
                b"FULL" => t.name = self.text(source.record, Table::Strings, f.b)?,
                b"PNAM" => t.priority = f.float()?,
                b"BNAM" => t.branch = source.link(f.number()?)?,
                b"QNAM" => t.quest = source.link(f.number()?)?,
                b"DATA" => {
                    let [flags, category, a, b] = *<&[u8; 4]>::try_from(f.b)?;
                    t.flags = flags;
                    t.category = category;
                    t.subtype = u16::from_le_bytes([a, b]);
                }
                b"SNAM" => t.subtype_name = f.b.try_into()?,
                b"TIFC" => t.info_count = f.number()?,
                _ => source.unlisted.push((f.tag, f.b.to_vec())),
            }
            Ok(())
        })
    }

    pub fn branch(&self, id: u32) -> R<Record<Branch>> {
        self.record(id, b"DLBR", |source, d: &mut Branch, f| {
            match &f.tag {
                b"QNAM" => d.quest = source.link(f.number()?)?,
                b"TNAM" => d.category = f.number()?,
                b"DNAM" => d.flags = f.number()?,
                b"SNAM" => d.starting_topic = source.link(f.number()?)?,
                _ => source.unlisted.push((f.tag, f.b.to_vec())),
            }
            Ok(())
        })
    }

    pub fn info(&self, id: u32) -> R<Record<Info>> {
        let parent = self
            .dialogue
            .parents
            .get(&id)
            .copied()
            .ok_or_else(|| format!("INFO {id:08X} has no winning DIAL group"))?;
        let mut info = self.record(id, b"INFO", |source, t: &mut Info, f| {
            if matches!(&f.tag, b"NAM1" | b"NAM2" | b"NAM3" | b"SNAM" | b"LNAM") {
                source.scalar(f.tag, "response", t.responses.len(), 0);
            }
            let mut link = || source.link(f.number()?);
            match &f.tag {
                b"TPIC" => t.explicit_topic = link()?,
                b"PNAM" => t.previous = link()?,
                b"DNAM" => t.shared = link()?,
                b"TCLT" => t.links.push(link()?),
                b"TWAT" => t.walk_away = link()?,
                b"ANAM" => t.speaker = link()?,
                b"ONAM" => t.output = link()?,
                b"QNAM" => t.legacy_quest_links.push(link()?),
                b"ENAM" => {
                    let b = <&[u8; 4]>::try_from(f.b)?;
                    t.flags = u16_field(&b[..2])?;
                    t.reset_hours_raw = u16_field(&b[2..])?;
                }
                b"CNAM" => t.favor = <[u8; 1]>::try_from(f.b)?[0],
                b"RNAM" => t.prompt = self.text(source.record, Table::Strings, f.b)?,
                b"CTDA" => t.conditions.push(f.condition.unwrap()),
                b"NEXT" => f.marker(source),
                b"TRDT" => {
                    let b = <&[u8; 24]>::try_from(f.b)?;
                    let owner = self
                        .index
                        .resolve(source.record, source.record.header.form)?
                        .ok_or("null INFO owner")?;
                    let number = b[12];
                    let key = (owner.plugin.to_lowercase(), owner.local, number);
                    t.responses.push(Response {
                        emotion: u32_field(&b[..4])?,
                        intensity: u32_field(&b[4..8])?,
                        number,
                        sound: source.link(u32_field(&b[16..20])?)?,
                        flags: b[20],
                        voice: ResponseVoice {
                            filename: format!(
                                "{}_{:08x}_{number}",
                                self.dialogue
                                    .voice_prefixes
                                    .get(&parent)
                                    .map(String::as_str)
                                    .unwrap_or("_"),
                                owner.local
                            ),
                            recordings: self.voices.get(&key).cloned().unwrap_or_default(),
                            plugin: key.0,
                        },
                        ..Default::default()
                    });
                }
                b"NAM1" | b"NAM2" | b"NAM3" | b"SNAM" | b"LNAM" => {
                    let response = t.responses.last_mut().ok_or("response field without TRDT")?;
                    match &f.tag {
                        b"NAM1" => response.text = self.text(source.record, Table::IlStrings, f.b)?,
                        b"NAM2" => response.notes = latin1(f.b),
                        b"NAM3" => response.edits = latin1(f.b),
                        b"SNAM" => response.speaker_idle = link()?,
                        _ => response.listener_idle = link()?,
                    }
                }
                _ => source.unlisted.push((f.tag, f.b.to_vec())),
            }
            Ok(())
        })?;
        if !self
            .index
            .get(parent)
            .is_some_and(|r| r.header.tag == *b"DIAL" && r.header.flags & REC_DELETED == 0)
        {
            return Err(format!("INFO {id:08X} has missing parent DIAL {parent:08X}").into());
        }
        info.body.topic = Some(parent);
        Ok(info)
    }

    /// Follow DNAM through winning INFO records. The chain lists each shared source
    /// in order. Response numbers and voice filenames belong to the terminal INFO.
    pub fn response_source(&self, id: u32) -> R<(Vec<u32>, Record<Info>)> {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::from([id]);
        let mut info = self.info(id)?;
        while let Some(next) = info.shared {
            if !seen.insert(next) {
                return Err(format!("shared response cycle at {next:08X}").into());
            }
            chain.push(next);
            info = self.info(next)?;
        }
        Ok((chain, info))
    }

    pub fn quest(&self, id: u32) -> R<Record<Quest>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Scope {
            Dialogue,
            Event,
            Stage,
            Objective,
            Aliases,
            Alias,
            Target,
        }
        let mut scope = Scope::Dialogue;
        let mut result = self.record(id, b"QUST", |source, q: &mut Quest, f| {
            if scope == Scope::Alias {
                if matches!(
                    &f.tag,
                    b"ALID"
                        | b"FNAM"
                        | b"ALFR"
                        | b"ALUA"
                        | b"ALFL"
                        | b"ALEQ"
                        | b"ALCO"
                        | b"ALRT"
                        | b"KNAM"
                        | b"VTCK"
                        | b"ALDN"
                        | b"SPOR"
                        | b"OCOR"
                        | b"GWOR"
                        | b"ECOR"
                        | b"ALFI"
                        | b"ALFA"
                        | b"ALEA"
                        | b"ALNA"
                        | b"ALCA"
                        | b"ALCL"
                        | b"ALNT"
                        | b"ALFE"
                        | b"ALFD"
                        | b"COCT"
                        | b"KSIZ"
                        | b"KWDA"
                ) {
                    source.scalar(f.tag, "alias", q.aliases.len(), 0);
                }
                let alias = q.aliases.last_mut().ok_or("missing alias")?;
                match &f.tag {
                    b"ALED" => {
                        f.marker(source);
                        scope = Scope::Aliases;
                    }
                    b"ALID" => alias.name = latin1(f.b),
                    _ => alias.fields.extend(self.alias_field(source, f)?),
                }
                return Ok(());
            }
            if scope == Scope::Objective && matches!(&f.tag, b"FNAM" | b"NNAM") {
                source.scalar(f.tag, "objective", q.objectives.len(), 0);
            } else if f.tag == *b"NNAM" {
                source.scalar(f.tag, "record", 0, 0);
            }
            match &f.tag {
                b"FULL" => q.name = self.text(source.record, Table::Strings, f.b)?,
                b"DNAM" => {
                    let b = <&[u8; 12]>::try_from(f.b)?;
                    q.flags = u16_field(&b[..2])?;
                    q.priority = b[2];
                    q.form_version = b[3];
                    q.kind = u32_field(&b[8..])?;
                }
                b"ENAM" => q.event = Some(f.b.try_into()?),
                b"FLTR" => q.filter = latin1(f.b),
                b"QTGL" => q.globals.push(source.link(f.number()?)?),
                b"NEXT" => {
                    f.marker(source);
                    scope = Scope::Event;
                }
                b"INDX" => {
                    let b = <&[u8; 4]>::try_from(f.b)?;
                    q.stages.push(Stage {
                        number: u16_field(&b[..2])?,
                        flags: b[2],
                        logs: Vec::new(),
                    });
                    scope = Scope::Stage;
                }
                b"QSDT" if scope == Scope::Stage => q.stages.last_mut().unwrap().logs.push(LogEntry {
                    flags: <[u8; 1]>::try_from(f.b)?[0],
                    ..Default::default()
                }),
                b"CNAM" | b"NAM0" if scope == Scope::Stage => {
                    source.scalar(
                        f.tag,
                        "log",
                        q.stages.len(),
                        q.stages.last().map_or(0, |s| s.logs.len()),
                    );
                    let log = q
                        .stages
                        .last_mut()
                        .and_then(|s| s.logs.last_mut())
                        .ok_or("stage field without log entry")?;
                    if f.tag == *b"CNAM" {
                        log.journal = self.text(source.record, Table::DlStrings, f.b)?;
                    } else {
                        log.next_quest = source.link(f.number()?)?;
                    }
                }
                b"QOBJ" => {
                    q.objectives.push(Objective {
                        number: u16_field(f.b)?,
                        ..Default::default()
                    });
                    scope = Scope::Objective;
                }
                b"FNAM" if scope == Scope::Objective => q.objectives.last_mut().unwrap().flags = f.number()?,
                b"NNAM" if scope == Scope::Objective => {
                    q.objectives.last_mut().unwrap().text = self.text(source.record, Table::Strings, f.b)?
                }
                b"NNAM" => q.description = latin1(f.b),
                b"ANAM" => {
                    q.next_alias = f.number()?;
                    scope = Scope::Aliases;
                }
                b"QSTA" => {
                    let b = <&[u8; 8]>::try_from(f.b)?;
                    let raw = u32_field(&b[..4])?;
                    if scope == Scope::Objective {
                        q.objectives.last_mut().unwrap().targets.push(Target {
                            target: raw as i32,
                            flags: b[4],
                            conditions: Vec::new(),
                        });
                    } else {
                        q.targets.push(Target {
                            target: source.link(raw)?,
                            flags: b[4],
                            conditions: Vec::new(),
                        });
                        scope = Scope::Target;
                    }
                }
                b"ALST" | b"ALLS" => {
                    let kind = if f.tag == *b"ALST" {
                        AliasKind::Reference
                    } else {
                        AliasKind::Location
                    };
                    q.aliases.push(Alias {
                        kind,
                        id: f.number()?,
                        name: String::new(),
                        fields: Vec::new(),
                        scripts: Vec::new(),
                    });
                    scope = Scope::Alias;
                }
                b"CTDA" => {
                    let dest = match scope {
                        Scope::Dialogue => &mut q.dialogue_conditions,
                        Scope::Event => &mut q.event_conditions,
                        Scope::Stage => {
                            &mut q
                                .stages
                                .last_mut()
                                .and_then(|s| s.logs.last_mut())
                                .ok_or("CTDA outside log")?
                                .conditions
                        }
                        Scope::Objective => {
                            &mut q
                                .objectives
                                .last_mut()
                                .and_then(|o| o.targets.last_mut())
                                .ok_or("CTDA outside objective target")?
                                .conditions
                        }
                        Scope::Target => &mut q.targets.last_mut().unwrap().conditions,
                        _ => return Err("CTDA outside a quest condition list".into()),
                    };
                    dest.push(f.condition.unwrap());
                }
                _ => source.unlisted.push((f.tag, f.b.to_vec())),
            }
            Ok(())
        })?;
        if scope == Scope::Alias {
            return Err("missing alias end marker".into());
        }
        if let Some(table) = result.scripts.as_ref().and_then(|vm| vm.fragments.as_ref()) {
            for binding in &table.aliases {
                if binding.object.form == Some(id) {
                    if let Some(alias) = result
                        .body
                        .aliases
                        .iter_mut()
                        .find(|a| Some(a.id) == u32::try_from(binding.object.alias).ok())
                    {
                        alias.scripts.extend_from_slice(&binding.scripts);
                    }
                }
            }
        }
        Ok(result)
    }

    fn alias_field(&self, source: &mut Source, f: Field) -> R<Option<AliasField>> {
        use AliasValue::*;
        let mut form = |kind| -> R<AliasValue> { Ok(Form(kind, source.link(f.number()?)?)) };
        let alias = |kind| -> R<AliasValue> { Ok(Alias(kind, f.number()? as i32)) };
        let value = match &f.tag {
            b"FNAM" => Flags(f.number()?),
            b"ALFR" => form(AliasLink::ForcedReference)?,
            b"ALUA" => form(AliasLink::UniqueActor)?,
            b"ALFL" => form(AliasLink::SpecificLocation)?,
            b"ALEQ" => form(AliasLink::ExternalQuest)?,
            b"ALCO" => form(AliasLink::CreatedObject)?,
            b"ALRT" => form(AliasLink::RefType)?,
            b"KNAM" => form(AliasLink::Keyword)?,
            b"ALPC" => form(AliasLink::Package)?,
            b"VTCK" => form(AliasLink::VoiceTypes)?,
            b"ALFC" => form(AliasLink::Faction)?,
            b"ALSP" => form(AliasLink::Spell)?,
            b"ALDN" => form(AliasLink::DisplayName)?,
            b"SPOR" => form(AliasLink::Spectator)?,
            b"OCOR" => form(AliasLink::Observe)?,
            b"GWOR" => form(AliasLink::Guard)?,
            b"ECOR" => form(AliasLink::Combat)?,
            b"ALFI" => alias(AliasIndex::ForceInto)?,
            b"ALFA" => alias(AliasIndex::Location)?,
            b"ALEA" => alias(AliasIndex::External)?,
            b"ALNA" => alias(AliasIndex::Near)?,
            b"ALCA" => {
                let b = <&[u8; 4]>::try_from(f.b)?;
                CreateAt {
                    alias: u16_field(&b[..2])? as i16,
                    mode: u16_field(&b[2..])?,
                }
            }
            b"ALCL" => Level(f.number()?),
            b"ALNT" => NearType(f.number()?),
            b"ALFE" => FromEvent(f.b.try_into()?),
            b"ALFD" => EventData(f.b.to_vec()),
            b"COCT" | b"KSIZ" => Count(f.number()?),
            b"KWDA" => Keywords(f.b.chunks(4).map(|b| source.link(u32_field(b)?)).collect::<R<_>>()?),
            b"CNTO" => {
                let b = <&[u8; 8]>::try_from(f.b)?;
                Inventory {
                    item: source.link(u32_field(&b[..4])?)?,
                    count: u32_field(&b[4..])? as i32,
                }
            }
            b"COED" => {
                let b = <&[u8; 12]>::try_from(f.b)?;
                let owner = source.link(u32_field(&b[..4])?)?;
                let raw = u32_field(&b[4..8])?;
                let rule = match owner.and_then(|id| self.index.get(id)).map(|r| &r.header.tag) {
                    Some(b"NPC_") => OwnershipRule::Global(source.link(raw)?),
                    Some(b"FACT") => OwnershipRule::RequiredRank(raw as i32),
                    _ => OwnershipRule::Unused(raw),
                };
                InventoryExtra {
                    owner,
                    rule,
                    condition: f32::from_bits(u32_field(&b[8..])?),
                }
            }
            b"CTDA" => Condition(f.condition.unwrap()),
            _ => {
                source.unlisted.push((f.tag, f.b.to_vec()));
                return Ok(None);
            }
        };
        Ok(Some(AliasField { tag: f.tag, value }))
    }

    pub fn scene(&self, id: u32) -> R<Record<Scene>> {
        let mut in_phase = false;
        let mut completion = false;
        let mut in_action = false;
        let result = self.record(id, b"SCEN", |source, s: &mut Scene, f| {
            if f.tag == *b"HNAM" {
                f.marker(source);
                in_phase = !in_phase;
                if in_phase {
                    s.phases.push(Phase::default());
                    completion = false;
                }
            } else if in_phase {
                if matches!(&f.tag, b"NAM0" | b"WNAM") {
                    source.scalar(f.tag, "phase", s.phases.len(), 0);
                }
                let p = s.phases.last_mut().unwrap();
                match &f.tag {
                    b"NAM0" => p.name = Some(latin1(f.b)),
                    b"WNAM" => p.editor_width = f.number()?,
                    b"NEXT" => {
                        f.marker(source);
                        completion = true;
                    }
                    b"CTDA" => if completion { &mut p.completion } else { &mut p.start }.push(f.condition.unwrap()),
                    b"SCRO" | b"QNAM" => s.legacy_refs.push(source.link(f.number()?)?),
                    _ => source.unlisted.push((f.tag, f.b.to_vec())),
                }
            } else if f.tag == *b"ANAM" {
                if in_action {
                    f.marker(source);
                    in_action = false;
                } else {
                    let kind = match u16_field(f.b)? {
                        0 => ActionKind::Dialogue,
                        1 => ActionKind::Package,
                        2 => ActionKind::Timer,
                        code => {
                            source.issues.push(format!("unknown scene action {code}"));
                            let end = source.remaining.iter().position(|(tag, _)| tag == b"ANAM")
                                .ok_or("missing scene action end marker")?;
                            let (fields, rest) = source.remaining.split_at(end);
                            source.remaining = rest;
                            ActionKind::Unknown {
                                code,
                                fields: fields.iter().map(|(tag, b)| (*tag, b.to_vec())).collect(),
                            }
                        }
                    };
                    s.actions.push(Action {
                        kind,
                        name: None,
                        actor: None,
                        lnam: None,
                        index: 0,
                        flags: 0,
                        start: None,
                        end: None,
                        seconds: None,
                        topic: None,
                        packages: Vec::new(),
                        headtrack: None,
                        loop_min: None,
                        loop_max: None,
                        emotion: None,
                        intensity: None,
                    });
                    in_action = true;
                }
            } else if in_action {
                if matches!(
                    &f.tag,
                    b"NAM0"
                        | b"ALID"
                        | b"LNAM"
                        | b"INAM"
                        | b"FNAM"
                        | b"SNAM"
                        | b"ENAM"
                        | b"DATA"
                        | b"HTID"
                        | b"DMAX"
                        | b"DMIN"
                        | b"DEMO"
                        | b"DEVA"
                ) {
                    let timer = f.tag == *b"SNAM" && s.actions.last().unwrap().end.is_some();
                    source.scalar(f.tag, "action", s.actions.len(), usize::from(timer));
                }
                let a = s.actions.last_mut().unwrap();
                match &f.tag {
                    b"NAM0" => a.name = Some(latin1(f.b)),
                    b"ALID" => a.actor = Some(f.number()? as i32),
                    b"LNAM" => a.lnam = Some(f.b.to_vec()),
                    b"INAM" => a.index = f.number()?,
                    b"FNAM" => a.flags = f.number()?,
                    b"SNAM" if a.end.is_none() => a.start = Some(f.number()?),
                    b"SNAM" => a.seconds = Some(f.float()?),
                    b"ENAM" => a.end = Some(f.number()?),
                    b"PNAM" => a.packages.push(source.link(f.number()?)?),
                    b"DATA" => a.topic = Some(source.link(f.number()?)?),
                    b"HTID" => a.headtrack = Some(f.number()? as i32),
                    b"DMAX" => a.loop_max = Some(f.float()?),
                    b"DMIN" => a.loop_min = Some(f.float()?),
                    b"DEMO" => a.emotion = Some(f.number()?),
                    b"DEVA" => a.intensity = Some(f.number()?),
                    b"SCRO" | b"QNAM" => s.legacy_refs.push(source.link(f.number()?)?),
                    _ => source.unlisted.push((f.tag, f.b.to_vec())),
                }
            } else {
                if matches!(&f.tag, b"FNAM" | b"PNAM" | b"INAM") {
                    source.scalar(f.tag, "record", 0, 0);
                } else if matches!(&f.tag, b"LNAM" | b"DNAM") {
                    source.scalar(f.tag, "actor", s.actors.len(), 0);
                }
                match &f.tag {
                    b"FNAM" => s.flags = f.number()?,
                    b"ALID" => s.actors.push(Actor {
                        alias: f.number()? as i32,
                        ..Default::default()
                    }),
                    b"LNAM" => s.actors.last_mut().ok_or("flags without scene actor")?.flags = f.number()?,
                    b"DNAM" => s.actors.last_mut().ok_or("behavior without scene actor")?.behavior = f.number()?,
                    b"NEXT" => f.marker(source),
                    b"PNAM" => s.quest = source.link(f.number()?)?,
                    b"INAM" => s.last_action = f.number()?,
                    b"CTDA" => s.conditions.push(f.condition.unwrap()),
                    b"SCRO" | b"QNAM" => s.legacy_refs.push(source.link(f.number()?)?),
                    _ => source.unlisted.push((f.tag, f.b.to_vec())),
                }
            }
            Ok(())
        })?;
        if in_phase || in_action {
            return Err("missing scene phase/action end marker".into());
        }
        Ok(result)
    }
}

#[derive(Default)]
struct DialogueIndex {
    parents: BTreeMap<u32, u32>,
    topic_infos: BTreeMap<u32, Vec<u32>>,
    branch_topics: BTreeMap<u32, Vec<u32>>,
    voice_prefixes: BTreeMap<u32, String>,
    issues: Vec<String>,
}

impl DialogueIndex {
    fn load(index: &MergedIndex) -> R<Self> {
        let mut result = Self::default();
        // Only fields needed for the reverse lookup and voice names are indexed.
        let mut quest_names = BTreeMap::new();
        let mut topics = Vec::new();
        for (id, rec) in index
            .records()
            .filter(|(_, r)| matches!(&r.header.tag, b"DIAL" | b"QUST") && r.header.flags & REC_DELETED == 0)
        {
            let metadata = (|| -> R<()> {
                let data = index.data(rec)?;
                let fields = checked_subrecords(&data)?;
                let field = |tag: &[u8; 4]| fields.iter().rev().find(|(t, _)| t == tag).map(|(_, b)| *b);
                let name = field(b"EDID").map(latin1).unwrap_or_default();
                if rec.header.tag == *b"QUST" {
                    quest_names.insert(id, name);
                } else {
                    let link = |tag| -> R<Link> {
                        let raw = field(tag).map(u32_field).transpose()?.unwrap_or(0);
                        Ok(index.resolve(rec, raw)?.map(|f| f.global))
                    };
                    if let Some(branch) = link(b"BNAM")? {
                        result.branch_topics.entry(branch).or_default().push(id);
                    }
                    topics.push((id, name, link(b"QNAM")?));
                }
                Ok(())
            })();
            if let Err(e) = metadata {
                result.issues.push(format!("{} {id:08X}: {e}", latin1(&rec.header.tag)));
            }
        }
        for members in result.branch_topics.values_mut() {
            members.sort_unstable();
        }
        for (id, topic, quest) in topics {
            let quest = quest
                .and_then(|q| quest_names.get(&q))
                .map(String::as_str)
                .unwrap_or("");
            result.voice_prefixes.insert(id, voice_prefix(quest, &topic));
        }

        for (i, entry) in index.order().plugins().iter().enumerate() {
            let file = index.plugin(&entry.header.name).ok_or("missing indexed plugin")?;
            let mut group = None;
            let mut versions = Vec::new();
            file.walk(0, file.data.len(), &mut |item| match *item {
                Item::Group { kind: 0, label, .. } => label == *b"DIAL",
                Item::Group {
                    kind: 7, label, end, ..
                } => {
                    group = Some((u32::from_le_bytes(label), end));
                    true
                }
                Item::Record(h) if h.tag == *b"INFO" && h.flags & super::REC_IGNORED == 0 => {
                    if let Some((parent, _)) = group.filter(|(_, end)| h.offset < *end) {
                        versions.push((parent, h));
                    }
                    false
                }
                _ => false,
            })?;
            for (group, header) in versions {
                if let Err(e) = result.place_info(index, i, group, header) {
                    result
                        .issues
                        .push(format!("{} INFO {:08X}: {e}", entry.header.name, header.form));
                }
            }
        }
        // Tombstones still anchor PNAM while merging. Omit them from evaluation.
        result.parents.retain(|id, _| {
            index
                .get(*id)
                .is_some_and(|r| r.header.tag == *b"INFO" && r.header.flags & REC_DELETED == 0)
        });
        for (topic, members) in &mut result.topic_infos {
            members.retain(|id| result.parents.get(id) == Some(topic));
        }
        result.issues.sort();
        Ok(result)
    }

    /// xEdit wbImplementation.pas, TwbGroupRecord.Sort / DoInsertRecord:
    /// https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbImplementation.pas#L28606-L28615
    /// For a new entry xEdit appends when PNAM is absent, and inserts at the head
    /// for an explicit null. A same-topic override needs no insertion unless it
    /// supplies PNAM.
    fn place_info(&mut self, index: &MergedIndex, contributor: usize, group: u32, header: super::RecHeader) -> R<()> {
        let Some(id) = index.order().resolve(contributor, header.form)?.map(|f| f.global) else {
            return Ok(());
        };
        let Some(winner) = index.get(id) else { return Ok(()) };
        let version = MergedRecord {
            contributor,
            header,
            ..*winner
        };
        let parent = index.resolve(&version, group)?.ok_or("null DIAL group")?.global;
        let data = index.data(&version)?;
        let fields = checked_subrecords(&data)?;
        let previous = fields
            .iter()
            .rev()
            .find(|(tag, _)| tag == b"PNAM")
            .map(|(_, b)| -> R<Link> { Ok(index.resolve(&version, u32_field(b)?)?.map(|f| f.global)) })
            .transpose()?;
        if let Some(old_topic) = self.parents.insert(id, parent) {
            if old_topic == parent && previous.is_none() {
                return Ok(());
            }
            if let Some(members) = self.topic_infos.get_mut(&old_topic) {
                members.retain(|entry| *entry != id);
            }
        }
        let members = self.topic_infos.entry(parent).or_default();
        let pos = match previous {
            None => members.len(),
            Some(anchor) => anchor
                .and_then(|a| members.iter().position(|id| *id == a))
                .map_or(0, |i| i + 1),
        };
        members.insert(pos, id);
        Ok(())
    }
}

/// xEdit's Skyrim "Export dialogues.pas", InfoFileName. EDIDs come from
/// latin1(), so each character corresponds to one byte on disk.
/// https://github.com/Sharlikran/xEdit/blob/7d48303eefe33978690ade732526b0a6859bf405/Edit%20Scripts/Export%20dialogues.pas#L31-L50
fn voice_prefix(quest: &str, topic: &str) -> String {
    let q = quest.chars().count();
    let t = topic.chars().count();
    if q + t <= 25 {
        return format!("{quest}_{topic}").to_ascii_lowercase();
    }
    let q = q.min(10);
    let quest = quest.chars().take(q).collect::<String>();
    let topic = topic.chars().take(25 - q).collect::<String>();
    format!("{quest}_{topic}").to_ascii_lowercase()
}

type VoiceKey = (String, u32, u8);
fn voice_index(index: &MergedIndex, assets: &Assets) -> R<BTreeMap<VoiceKey, Vec<VoiceFile>>> {
    let mut paths = BTreeSet::new();
    for archive in &assets.archives.list {
        paths.extend(archive.names().filter(|p| p.starts_with("sound\\voice\\")).cloned());
    }
    let root = index.order().data_dir();
    // Only sound/voice/<plugin>/<voice type>/<filename> can match. Enumerate
    // these four directory levels case-insensitively, just as Assets::read does.
    let mut dirs = vec![root.to_owned()];
    for expected in [Some("sound"), Some("voice"), None, None] {
        let mut children = Vec::new();
        for dir in dirs {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                if expected.is_none_or(|name| entry.file_name().eq_ignore_ascii_case(name))
                    && entry.file_type()?.is_dir()
                {
                    children.push(entry.path());
                }
            }
        }
        dirs = children;
    }
    for dir in dirs {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                paths.insert(
                    entry
                        .path()
                        .strip_prefix(root)?
                        .to_string_lossy()
                        .replace('/', "\\")
                        .to_lowercase(),
                );
            }
        }
    }
    let mut grouped: BTreeMap<VoiceKey, BTreeMap<String, VoiceFormats>> = BTreeMap::new();
    for path in paths {
        let parts: Vec<_> = path.split('\\').collect();
        if parts.len() != 5 {
            continue;
        }
        let Some((stem, ext)) = parts[4].rsplit_once('.') else {
            continue;
        };
        if !matches!(ext, "fuz" | "wav" | "xwm" | "lip") {
            continue;
        }
        let mut suffix = stem.rsplit('_');
        let Some(n) = suffix.next().and_then(|s| s.parse().ok()) else {
            continue;
        };
        let Some(id) = suffix.next().and_then(|s| u32::from_str_radix(s, 16).ok()) else {
            continue;
        };
        let stem = path[..path.len() - 1 - ext.len()].to_owned();
        let formats = grouped
            .entry((parts[2].to_owned(), id, n))
            .or_default()
            .entry(stem)
            .or_default();
        match ext {
            "fuz" => formats.fuz = true,
            "wav" => formats.wav = true,
            "xwm" => formats.xwm = true,
            "lip" => formats.lip = true,
            _ => unreachable!(),
        }
    }
    Ok(grouped
        .into_iter()
        .map(|(key, found)| {
            (
                key,
                found
                    .into_iter()
                    .map(|(stem, formats)| VoiceFile { stem, formats })
                    .collect(),
            )
        })
        .collect())
}

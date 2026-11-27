//! Skyrim QUST, DIAL, INFO, DLBR and SCEN, including their nested groups.
//! Layouts: xEdit, wbRecord(QUST/DIAL/INFO/DLBR/SCEN) in wbDefinitionsTES5.pas.
//! https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas
use super::{
    condition::Condition,
    merged_records::checked_subrecords,
    script::Vmad,
    strings::{LocalizedText, Strings, Table},
    Item, MergedIndex, MergedRecord, REC_DELETED,
};
use crate::{bin::latin1, bsa::Assets};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    ops::Deref,
};

type R<T> = Result<T, Box<dyn Error>>;
type Tag = [u8; 4];
pub type Link = Option<u32>;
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
    pub fields: Vec<AliasField>,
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
    pub voice_paths: Vec<String>,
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
    parents: BTreeMap<u32, u32>,
    voices: BTreeMap<(String, u32, u8), BTreeSet<String>>,
}

fn u32_field(b: &[u8]) -> R<u32> {
    Ok(u32::from_le_bytes(b.try_into()?))
}
fn u16_field(b: &[u8]) -> R<u16> {
    Ok(u16::from_le_bytes(b.try_into()?))
}
fn unknown(tag: &Tag) -> Box<dyn Error> {
    format!("unexpected {} subrecord", latin1(tag)).into()
}

struct Source<'a> {
    index: &'a MergedIndex,
    record: &'a MergedRecord,
    clamped: Vec<(u32, u32)>,
    unlisted: Vec<(Tag, Vec<u8>)>,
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
    fn marker(&self) -> R<()> {
        if self.b.is_empty() {
            Ok(())
        } else {
            Err(unknown(&self.tag))
        }
    }
}

impl<'a> QuestReader<'a> {
    pub fn new(index: &'a MergedIndex, assets: &Assets, language: &str) -> R<Self> {
        Ok(Self {
            index,
            strings: Strings::load(index, assets, language)?,
            parents: info_parents(index)?,
            voices: voice_index(index, assets)?,
        })
    }
    pub fn info_parents(&self) -> &BTreeMap<u32, u32> {
        &self.parents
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
            seen: BTreeSet::new(),
            issues: Vec::new(),
        };
        let mut i = 0;
        while i < fields.len() {
            let (tag, b) = fields[i];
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
                b"VMAD" => result.scripts = Some(self.index.vmad(rec, b)?),
                b"SCHR" | b"SCTX" | b"SCDA" => result.legacy.push((tag, b.to_vec())),
                b"VNAM" if rec.header.tag == *b"SCEN" => result.legacy.push((tag, b.to_vec())),
                b"QNAM" if rec.header.tag == *b"QUST" => result.legacy.push((tag, b.to_vec())),
                b"DATA" if rec.header.tag == *b"INFO" => result.legacy.push((tag, b.to_vec())),
                _ => {
                    let condition = if tag == *b"CTDA" {
                        let (condition, n) = self.index.condition(rec, &fields[i..])?;
                        i += n - 1;
                        Some(condition)
                    } else {
                        None
                    };
                    visit(&mut source, &mut result.body, Field { tag, b, condition })
                        .map_err(|e| format!("{} {id:08X} {}: {e}", latin1(&rec.header.tag), latin1(&tag)))?;
                }
            }
            i += 1;
        }
        result.issues = source.issues;
        result.unlisted = source.unlisted;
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
                b"NEXT" => f.marker()?,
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
                        voice_paths: self.voices.get(&key).into_iter().flatten().cloned().collect(),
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
        let parent = self
            .parents
            .get(&id)
            .copied()
            .ok_or_else(|| format!("INFO {id:08X} has no winning DIAL group"))?;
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
        let result = self.record(id, b"QUST", |source, q: &mut Quest, f| {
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
                        f.marker()?;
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
                    f.marker()?;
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
                f.marker()?;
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
                        f.marker()?;
                        completion = true;
                    }
                    b"CTDA" => if completion { &mut p.completion } else { &mut p.start }.push(f.condition.unwrap()),
                    b"SCRO" | b"QNAM" => s.legacy_refs.push(source.link(f.number()?)?),
                    _ => source.unlisted.push((f.tag, f.b.to_vec())),
                }
            } else if f.tag == *b"ANAM" {
                if in_action {
                    f.marker()?;
                    in_action = false;
                } else {
                    let kind = match u16_field(f.b)? {
                        0 => ActionKind::Dialogue,
                        1 => ActionKind::Package,
                        2 => ActionKind::Timer,
                        n => return Err(format!("unknown scene action {n}").into()),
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
                    b"NEXT" => f.marker()?,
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

/// Group labels are relative to the file containing them. Match the winning INFO's
/// offset as well as its ID so an override moved to another topic has only one parent.
fn info_parents(index: &MergedIndex) -> R<BTreeMap<u32, u32>> {
    let mut parents = BTreeMap::new();
    for (i, entry) in index.order().plugins().iter().enumerate() {
        let file = index.plugin(&entry.header.name).ok_or("missing indexed plugin")?;
        let mut group = None;
        file.walk(0, file.data.len(), &mut |item| match *item {
            Item::Group { kind: 0, label, .. } => label == *b"DIAL",
            Item::Group {
                kind: 7, label, end, ..
            } => {
                group = Some((u32::from_le_bytes(label), end));
                true
            }
            Item::Record(h) if h.tag == *b"INFO" => {
                if let Ok(Some(id)) = index.order().resolve(i, h.form) {
                    if let Some(rec) = index.get(id.global).filter(|r| {
                        r.contributor == i && r.header.offset == h.offset && r.header.flags & REC_DELETED == 0
                    }) {
                        if let Some((raw, _)) = group.filter(|(_, end)| h.offset < *end) {
                            if let Ok(Some(topic)) = index.resolve(rec, raw) {
                                parents.insert(id.global, topic.global);
                            }
                        }
                    }
                }
                false
            }
            _ => false,
        })?;
    }
    Ok(parents)
}
type VoiceKey = (String, u32, u8);
fn voice_index(index: &MergedIndex, assets: &Assets) -> R<BTreeMap<VoiceKey, BTreeSet<String>>> {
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
    let mut out = BTreeMap::new();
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
        out.entry((parts[2].to_owned(), id, n))
            .or_insert_with(BTreeSet::new)
            .insert(path);
    }
    Ok(out)
}

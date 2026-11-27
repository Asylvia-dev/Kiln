//! Skyrim VMAD. Layouts: xEdit wbDefinitionsTES5.pas, wbScriptPropertyObject,
//! wbVMADScripts and wbVMADFragmented{QUST,INFO,PACK,SCEN,PERK}.
//! https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas
use super::{quest::ReaderError, MergedIndex, MergedRecord};
use crate::bin::{latin1, Cur};

type Result<T> = std::result::Result<T, ReaderError>;

#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub raw: u32,
    pub form: Option<u32>,
    pub alias: i16,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// VMAD has no property length. This includes all bytes through its subrecord boundary.
    UnknownTail(Vec<u8>),
    None,
    Object(Object),
    Text(String),
    Integer(i32),
    Float(f32),
    Bool(bool),
}

/// Values of the VMAD script status byte. Inherited and removed may occur together.
pub mod script_status {
    pub const LOCAL: u8 = 0;
    pub const INHERITED: u8 = 1;
    pub const REMOVED: u8 = 2;
}

/// Values of the VMAD property status byte. Compare the whole byte.
pub mod property_status {
    pub const EDITED: u8 = 1;
    pub const REMOVED: u8 = 3;
}

pub mod fragment_flags {
    pub const ON_BEGIN: u8 = 1;
    pub const ON_END: u8 = 1 << 1;
    /// Present only in PACK.
    pub const ON_CHANGE: u8 = 1 << 2;
}

pub mod phase_flags {
    pub const ON_START: u8 = 1;
    pub const ON_COMPLETION: u8 = 1 << 1;
}

/// VMAD's discriminator is retained even for empty arrays and unknown types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyType {
    None,
    Object,
    String,
    Integer,
    Float,
    Bool,
    ObjectArray,
    StringArray,
    IntegerArray,
    FloatArray,
    BoolArray,
    Unknown(u8),
}

impl From<u8> for PropertyType {
    fn from(raw: u8) -> Self {
        match raw {
            0 => Self::None,
            1 => Self::Object,
            2 => Self::String,
            3 => Self::Integer,
            4 => Self::Float,
            5 => Self::Bool,
            11 => Self::ObjectArray,
            12 => Self::StringArray,
            13 => Self::IntegerArray,
            14 => Self::FloatArray,
            15 => Self::BoolArray,
            other => Self::Unknown(other),
        }
    }
}

impl PropertyType {
    pub const fn raw(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Object => 1,
            Self::String => 2,
            Self::Integer => 3,
            Self::Float => 4,
            Self::Bool => 5,
            Self::ObjectArray => 11,
            Self::StringArray => 12,
            Self::IntegerArray => 13,
            Self::FloatArray => 14,
            Self::BoolArray => 15,
            Self::Unknown(raw) => raw,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    pub name: String,
    pub kind: PropertyType,
    pub status: u8,
    pub values: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub name: String,
    pub status: u8,
    pub properties: Vec<Property>,
}

#[derive(Debug, PartialEq)]
pub enum Trigger {
    Stage { stage: u32, log: i32 },
    Begin,
    End,
    Change,
    Phase { phase: u32, flags: u8 },
    Perk { index: u16 },
}
#[derive(Debug, PartialEq)]
pub struct Fragment {
    pub trigger: Trigger,
    pub script: String,
    pub function: String,
}
#[derive(Debug, PartialEq)]
pub struct AliasScripts {
    pub object: Object,
    pub version: u16,
    pub format: u16,
    pub scripts: Vec<Script>,
}
#[derive(Debug, PartialEq)]
pub struct Fragments {
    pub version: u8,
    pub filename: String,
    pub entries: Vec<Fragment>,
    pub aliases: Vec<AliasScripts>,
}
#[derive(Debug, PartialEq)]
pub struct Vmad {
    pub version: u16,
    pub format: u16,
    pub scripts: Vec<Script>,
    pub fragments: Option<Fragments>,
    /// Unsupported header, fragment layout or trailing bytes through the VMAD boundary.
    pub opaque_tail: Option<(String, Vec<u8>)>,
}

// Scripts stop at the first unbounded property. Earlier scripts are complete.
fn unread_property(scripts: &[Script]) -> Option<(&Script, &Property)> {
    let script = scripts.last()?;
    let property = script.properties.last()?;
    matches!(property.kind, PropertyType::Unknown(_)).then_some((script, property))
}

impl Vmad {
    /// Why decoding stopped, including in a quest alias attachment.
    pub fn issue(&self) -> Option<String> {
        if let Some((reason, bytes)) = &self.opaque_tail {
            return Some(format!("{reason} ({} bytes retained)", bytes.len()));
        }
        let scripts = self.fragments.as_ref().and_then(|f| f.aliases.last())
            .map_or(&self.scripts, |alias| &alias.scripts);
        let (script, property) = unread_property(scripts)?;
        Some(format!(
            "VMAD {}.{} has unknown property type {}. The rest of the script attachment could not be read.",
            script.name, property.name, property.kind.raw()
        ))
    }
}

fn string(c: &mut Cur) -> Result<String> {
    let len = c.u16()?;
    Ok(latin1(c.bytes(len.into())?))
}
fn header(c: &mut Cur) -> Result<(u16, u16)> {
    let version = c.u16()?;
    let format = c.u16()?;
    Ok((version, format))
}

fn unsupported(version: u16, format: u16) -> Option<String> {
    (!matches!(version, 4 | 5) || !matches!(format, 1 | 2))
        .then(|| format!("unsupported VMAD version {version} object format {format}"))
}

impl MergedIndex {
    fn script_object(&self, rec: &MergedRecord, c: &mut Cur, format: u16) -> Result<Object> {
        let (id, alias) = if format == 1 {
            let pair = (c.u32()?, c.i16()?);
            c.skip(2)?;
            pair
        } else {
            c.skip(2)?;
            let alias = c.i16()?;
            (c.u32()?, alias)
        };
        Ok(Object {
            raw: id,
            form: self.resolve(rec, id)?.map(|f| f.global),
            alias,
        })
    }

    fn scripts(&self, rec: &MergedRecord, c: &mut Cur, format: u16) -> Result<Vec<Script>> {
        let mut scripts = Vec::new();
        for _ in 0..c.u16()? {
            let mut script = Script {
                name: string(c)?,
                status: c.u8()?,
                properties: Vec::new(),
            };
            for _ in 0..c.u16()? {
                let name = string(c)?;
                let kind = c.u8()?;
                let status = c.u8()?;
                let (scalar, count) = match kind {
                    0..=5 => (kind, 1),
                    11..=15 => (kind - 10, c.u32_count([8, 2, 4, 4, 1][(kind - 11) as usize])?),
                    _ => {
                        // Skyrim stores a name, type, status and type-specific value, with no
                        // independent size for a property, script or alias script list.
                        // https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas#L2510-L2589
                        script.properties.push(Property {
                            name,
                            kind: kind.into(),
                            status,
                            values: vec![Value::UnknownTail(c.bytes(c.left())?.to_vec())],
                        });
                        scripts.push(script);
                        return Ok(scripts);
                    }
                };
                let mut values = Vec::new();
                for _ in 0..count {
                    values.push(match scalar {
                        0 => Value::None,
                        1 => Value::Object(self.script_object(rec, c, format)?),
                        2 => Value::Text(string(c)?),
                        3 => Value::Integer(c.i32()?),
                        4 => Value::Float(c.f32()?),
                        5 => Value::Bool(c.u8()? != 0),
                        _ => unreachable!(),
                    });
                }
                script.properties.push(Property {
                    name,
                    kind: kind.into(),
                    status,
                    values,
                });
            }
            scripts.push(script);
        }
        Ok(scripts)
    }

    /// Decode one VMAD subrecord, including the record-specific trailing section.
    pub fn vmad(&self, rec: &MergedRecord, bytes: &[u8]) -> Result<Vmad> {
        let mut c = Cur::new(bytes);
        let (version, format) = header(&mut c)?;
        let mut result = Vmad {
            version,
            format,
            scripts: Vec::new(),
            fragments: None,
            opaque_tail: None,
        };
        if let Some(issue) = unsupported(version, format) {
            result.opaque_tail = Some((issue, bytes.to_vec()));
            return Ok(result);
        }
        result.scripts = self.scripts(rec, &mut c, format)?;
        if c.left() == 0 {
            return Ok(result);
        }
        let fragment_start = c.p;
        let version = c.u8()?;
        let mut entries = Vec::new();
        let mut aliases = Vec::new();
        let filename;
        match &rec.header.tag {
            b"QUST" => {
                let count = c.u16()?;
                filename = string(&mut c)?;
                for _ in 0..count {
                    // https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbDefinitionsTES5.pas#L2836
                    let stage = c.u32()?;
                    let log = c.i32()?;
                    c.skip(1)?;
                    entries.push(fragment(&mut c, Trigger::Stage { stage, log })?);
                }
                for _ in 0..c.u16()? {
                    let object_bytes = c.bytes(8)?;
                    let (version, format) = header(&mut c)?;
                    if let Some(issue) = unsupported(version, format) {
                        result.opaque_tail = Some((issue, bytes[c.p - 12..].to_vec()));
                        break;
                    }
                    let object = self.script_object(rec, &mut Cur::new(object_bytes), format)?;
                    let scripts = self.scripts(rec, &mut c, format)?;
                    let incomplete = unread_property(&scripts).is_some();
                    aliases.push(AliasScripts {
                        object,
                        version,
                        format,
                        scripts,
                    });
                    if incomplete {
                        break;
                    }
                }
            }
            b"INFO" | b"PACK" | b"SCEN" => {
                let flags = c.u8()?;
                let mut mask = fragment_flags::ON_BEGIN | fragment_flags::ON_END;
                if rec.header.tag == *b"PACK" {
                    mask |= fragment_flags::ON_CHANGE;
                }
                if flags & !mask != 0 {
                    result.opaque_tail = Some((
                        format!("unknown VMAD fragment flags {flags}"),
                        bytes[fragment_start..].to_vec(),
                    ));
                    return Ok(result);
                }
                filename = string(&mut c)?;
                for (bit, trigger) in [
                    (fragment_flags::ON_BEGIN, Trigger::Begin),
                    (fragment_flags::ON_END, Trigger::End),
                    (fragment_flags::ON_CHANGE, Trigger::Change),
                ] {
                    if flags & bit != 0 {
                        c.skip(1)?;
                        entries.push(fragment(&mut c, trigger)?);
                    }
                }
                if rec.header.tag == *b"SCEN" {
                    for _ in 0..c.u16()? {
                        let flags = c.u8()?;
                        // https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbDefinitionsTES5.pas#L2897-L2898
                        let phase = c.u32()?;
                        c.skip(1)?;
                        entries.push(fragment(&mut c, Trigger::Phase { phase, flags })?);
                    }
                }
            }
            b"PERK" => {
                filename = string(&mut c)?;
                for _ in 0..c.u16()? {
                    let index = c.u16()?;
                    c.skip(3)?;
                    entries.push(fragment(&mut c, Trigger::Perk { index })?);
                }
            }
            tag => {
                result.opaque_tail = Some((
                    format!("unexpected VMAD fragment table on {}", latin1(tag)),
                    bytes[fragment_start..].to_vec(),
                ));
                return Ok(result);
            }
        }
        if c.left() != 0 && result.opaque_tail.is_none() {
            result.opaque_tail = Some((format!("{} trailing VMAD bytes", c.left()), bytes[c.p..].to_vec()));
        }
        result.fragments = Some(Fragments {
            version,
            filename,
            entries,
            aliases,
        });
        Ok(result)
    }
}
fn fragment(c: &mut Cur, trigger: Trigger) -> Result<Fragment> {
    Ok(Fragment {
        trigger,
        script: string(c)?,
        function: string(c)?,
    })
}

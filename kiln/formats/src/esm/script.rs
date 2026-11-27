//! Skyrim VMAD. Layouts: xEdit wbDefinitionsTES5.pas, wbScriptPropertyObject,
//! wbVMADScripts and wbVMADFragmented{QUST,INFO,PACK,SCEN,PERK}.
//! https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas
use super::{EsmError, MergedIndex, MergedRecord};
use crate::bin::{latin1, Cur};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, PartialEq)]
pub struct Object {
    pub raw: u32,
    pub form: Option<u32>,
    pub alias: i16,
}

#[derive(Debug, PartialEq)]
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

#[derive(Debug, PartialEq)]
pub struct Property {
    pub name: String,
    /// 0..5 are scalar, 11..15 are arrays. Preserved even for an empty array.
    pub kind: u8,
    pub status: u8,
    pub values: Vec<Value>,
}

#[derive(Debug, PartialEq)]
pub struct Script {
    pub name: String,
    pub status: u8,
    pub properties: Vec<Property>,
}

#[derive(Debug, PartialEq)]
pub enum Trigger {
    Stage { stage: u16, log: i32 },
    Begin,
    End,
    Change,
    Phase { phase: u8, flags: u8 },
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
    /// Unsupported header or fragment layout, from its first byte through the VMAD boundary.
    pub opaque_tail: Option<(String, Vec<u8>)>,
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
                        script.properties.push(Property {
                            name,
                            kind,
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
                    kind,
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
                    let stage = c.u16()?;
                    c.skip(2)?;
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
                    aliases.push(AliasScripts {
                        object,
                        version,
                        format,
                        scripts,
                    });
                    if aliases
                        .last()
                        .unwrap()
                        .scripts
                        .last()
                        .and_then(|s| s.properties.last())
                        .is_some_and(|p| matches!(p.values.last(), Some(Value::UnknownTail(_))))
                    {
                        break;
                    }
                }
            }
            b"INFO" | b"PACK" | b"SCEN" => {
                let flags = c.u8()?;
                let mask = if rec.header.tag == *b"PACK" { 7 } else { 3 };
                if flags & !mask != 0 {
                    result.opaque_tail = Some((
                        format!("unknown VMAD fragment flags {flags}"),
                        bytes[fragment_start..].to_vec(),
                    ));
                    return Ok(result);
                }
                filename = string(&mut c)?;
                for (bit, trigger) in [Trigger::Begin, Trigger::End, Trigger::Change].into_iter().enumerate() {
                    if flags & (1 << bit) != 0 {
                        c.skip(1)?;
                        entries.push(fragment(&mut c, trigger)?);
                    }
                }
                if rec.header.tag == *b"SCEN" {
                    for _ in 0..c.u16()? {
                        let flags = c.u8()?;
                        let phase = c.u8()?;
                        c.skip(4)?;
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
            return Err(EsmError(format!("{} trailing VMAD bytes", c.left())).into());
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

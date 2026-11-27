//! Localized fields belong to the plugin supplying the winning record. Skyrim's
//! STRINGS entries end in NUL. DLSTRINGS and ILSTRINGS also carry a u32 byte count.
use super::{EsmError, MergedIndex, MergedRecord};
use crate::{bin::Cur, bsa::Assets};
use std::{collections::HashMap, ops::Range};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Table {
    Strings,
    DlStrings,
    IlStrings,
}

impl Table {
    fn extension(self) -> &'static str {
        match self {
            Self::Strings => "strings",
            Self::DlStrings => "dlstrings",
            Self::IlStrings => "ilstrings",
        }
    }
}

struct Entries {
    bytes: Vec<u8>,
    spans: HashMap<u32, Range<usize>>,
}

fn malformed(msg: impl ToString) -> EsmError {
    EsmError(msg.to_string())
}

impl Entries {
    fn parse(bytes: Vec<u8>, table: Table) -> Result<Self, EsmError> {
        let mut c = Cur::new(&bytes);
        let count = c.u32().map_err(malformed)? as usize;
        let size = c.u32().map_err(malformed)? as usize;
        let mut dir = Cur::new(c.entries(count, 8).map_err(malformed)?);
        let base = c.p;
        let pool = c.bytes(size).map_err(malformed)?;
        if c.left() != 0 {
            return Err(malformed("trailing string table data"));
        }
        let mut spans = HashMap::with_capacity(count);
        for _ in 0..count {
            let id = dir.u32().map_err(malformed)?;
            let off = dir.u32().map_err(malformed)? as usize;
            let tail = pool.get(off..).ok_or_else(|| malformed("bad string offset"))?;
            let (start, entry) = if table == Table::Strings {
                (off, tail)
            } else {
                let mut entry = Cur::new(tail);
                let size = entry.u32().map_err(malformed)? as usize;
                (off + 4, entry.bytes(size).map_err(malformed)?)
            };
            let len = entry
                .iter()
                .position(|&b| b == 0)
                .ok_or_else(|| malformed("unterminated table entry"))?;
            spans.insert(id, base + start..base + start + len);
        }
        Ok(Self { bytes, spans })
    }
    fn get(&self, id: u32) -> Option<&[u8]> {
        self.spans.get(&id).map(|r| &self.bytes[r.clone()])
    }
}

/// The active language and its English fallback, in lookup order for each plugin.
/// Return the original text bytes so callers can select their language's code page.
pub struct Strings {
    localized: Vec<bool>,
    tables: HashMap<(usize, Table), Vec<Entries>>,
}

impl Strings {
    pub fn load(ix: &MergedIndex, assets: &Assets, language: &str) -> Result<Self, EsmError> {
        if language.is_empty()
            || !language
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(malformed("invalid localization language"));
        }
        let mut result = Self {
            localized: Vec::new(),
            tables: HashMap::new(),
        };
        for (i, plugin) in ix.order().plugins().iter().enumerate() {
            let localized = plugin.header.flags & 0x80 != 0;
            result.localized.push(localized);
            if !localized {
                continue;
            }
            let (stem, _) = plugin
                .header
                .name
                .rsplit_once('.')
                .ok_or_else(|| malformed("plugin missing extension"))?;
            for table in [Table::Strings, Table::DlStrings, Table::IlStrings] {
                for lang in [language, "english"] {
                    let path = format!("strings/{stem}_{lang}.{}", table.extension());
                    if let Some(bytes) = assets.read(&path).map_err(malformed)? {
                        let entries = Entries::parse(bytes, table).map_err(|e| malformed(format!("{path}: {e}")))?;
                        result.tables.entry((i, table)).or_default().push(entries);
                    }
                    if lang.eq_ignore_ascii_case("english") {
                        break;
                    }
                }
            }
        }
        Ok(result)
    }

    pub fn lookup<'a>(
        &'a self,
        rec: &MergedRecord,
        table: Table,
        field: &'a [u8],
    ) -> Result<Option<&'a [u8]>, EsmError> {
        if !*self
            .localized
            .get(rec.contributor)
            .ok_or_else(|| malformed("unknown string contributor"))?
        {
            return Ok(Some(field.split(|&b| b == 0).next().unwrap_or_default()));
        }
        let id = u32::from_le_bytes(
            field
                .try_into()
                .map_err(|_| malformed("localized field must be a u32"))?,
        );
        if id == 0 {
            return Ok(None);
        }
        Ok(self
            .tables
            .get(&(rec.contributor, table))
            .and_then(|tables| tables.iter().find_map(|t| t.get(id))))
    }
}

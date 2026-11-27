//! Localized fields belong to the plugin supplying the winning record. Skyrim's
//! STRINGS entries end in NUL. DLSTRINGS and ILSTRINGS also carry a u32 byte count.
use super::{quest::ReaderError, MergedIndex, MergedRecord};
use crate::{bin::Cur, bsa::Assets};
use std::{
    borrow::Cow,
    collections::HashMap,
    ops::{Deref, Range},
};

/// Original localized bytes without the length prefix or terminator. Dereference
/// for a language-specific decoder, or use the UTF-8 / Western display helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizedText(Vec<u8>);

impl Deref for LocalizedText {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl LocalizedText {
    /// Skyrim SE UTF-8 and legacy Western text. Other legacy code pages can be
    /// decoded directly from the preserved bytes.
    pub fn utf8_or_windows1252(&self) -> Cow<'_, str> {
        if let Ok(text) = std::str::from_utf8(self) {
            return Cow::Borrowed(text);
        }
        const C1: [char; 32] = [
            '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}',
            '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
        ];
        Cow::Owned(
            self.iter()
                .map(|&b| {
                    if (0x80..0xa0).contains(&b) {
                        C1[(b - 0x80) as usize]
                    } else {
                        char::from(b)
                    }
                })
                .collect(),
        )
    }
}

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

fn malformed(msg: impl ToString) -> ReaderError {
    ReaderError(msg.to_string())
}

impl Entries {
    fn parse(bytes: Vec<u8>, table: Table) -> Result<Self, ReaderError> {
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
    pub issues: Vec<String>,
    localized: Vec<bool>,
    tables: HashMap<(usize, Table), Vec<Entries>>,
}

impl Strings {
    pub fn load(ix: &MergedIndex, assets: &Assets, language: &str) -> Result<Self, ReaderError> {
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
            issues: Vec::new(),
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
                    match assets
                        .read(&path)
                        .map_err(malformed)
                        .and_then(|bytes| bytes.map(|b| Entries::parse(b, table)).transpose())
                    {
                        Ok(Some(entries)) => result.tables.entry((i, table)).or_default().push(entries),
                        Ok(None) => {}
                        Err(e) => result.issues.push(format!("{path}: {e}")),
                    }
                    if lang.eq_ignore_ascii_case("english") {
                        break;
                    }
                }
            }
        }
        Ok(result)
    }

    pub fn text(&self, rec: &MergedRecord, table: Table, field: &[u8]) -> Result<Option<LocalizedText>, ReaderError> {
        Ok(self
            .lookup(rec, table, field)?
            .map(|bytes| LocalizedText(bytes.to_vec())))
    }

    pub fn lookup<'a>(
        &'a self,
        rec: &MergedRecord,
        table: Table,
        field: &'a [u8],
    ) -> Result<Option<&'a [u8]>, ReaderError> {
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

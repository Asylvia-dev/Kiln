//! Active Skyrim SE plugins. Precedence in this list and the numeric FormID prefix are separate.
//! See docs/ENGINE.md for libloadorder and xEdit's descriptions of the on-disk rules.

use crate::esm::{subrecords, EsmError, Item, Plugin};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

mod records;
pub use records::{History, Version};
#[cfg(test)]
mod tests;

const IMPLICIT: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefix {
    Full(u8),
    Light(u16),
}

impl Prefix {
    fn form(self, object: u32) -> Option<u32> {
        match self {
            Self::Full(n) if object <= 0xff_ffff => Some(u32::from(n) << 24 | object),
            Self::Light(n) if object <= 0xfff => Some(0xfe00_0000 | u32::from(n) << 12 | object),
            _ => None,
        }
    }
}

impl std::fmt::Display for Prefix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full(n) => write!(f, "{n:02X}"),
            Self::Light(n) => write!(f, "FE:{n:03X}"),
        }
    }
}

/// The source, owning plugin and local object number survive reordering. Only global is session-specific.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Form<'a> {
    pub source: &'static str,
    pub plugin: &'a str,
    pub local: u32,
    pub global: u32,
}

/// A Skyrim SE identity suitable for retaining across load orders. Plugin filenames
/// use the same case folding as discovery. A slot number is never part of this key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FormId {
    plugin: String,
    pub local: u32,
}

impl FormId {
    pub fn new(plugin: &str, local: u32) -> Self {
        Self { plugin: plugin.to_lowercase(), local }
    }

    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    /// Restore the owning slot from a save, including forms injected by another plugin.
    pub fn global(&self, order: &LoadOrder) -> Result<u32, EsmError> {
        Ok(LoadOrder::owned_form(order.named_plugin(&self.plugin)?, self.local)?.global)
    }
}

impl Form<'_> {
    pub fn identity(self) -> FormId {
        FormId::new(self.plugin, self.local)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub name: String,
    pub flags: u32,
    pub version: f32,
    pub masters: Vec<String>,
}

impl Header {
    pub fn is_master(&self) -> bool {
        self.flags & 1 != 0 || matches!(extension(&self.name).as_str(), "esm" | "esl")
    }

    pub fn is_light(&self) -> bool {
        self.flags & 0x200 != 0 || extension(&self.name) == "esl"
    }

    pub(crate) fn parse(p: &Plugin) -> Result<Self, EsmError> {
        let invalid = || EsmError(format!("{}: invalid TES4 header", p.name));
        let Item::Record(h) = p.item_at(0)? else {
            return Err(invalid());
        };
        if &h.tag != b"TES4" || h.end() > p.data.len() {
            return Err(invalid());
        }
        let data = p.record_data(&h)?;
        let fields = subrecords(&data);
        // The ordinary subrecord reader tolerates a short tail. Here that could lose a MAST.
        if fields.last().map(|(_, b)| b.as_ptr_range().end) != Some(data.as_ptr_range().end) {
            return Err(invalid());
        }
        let version = fields
            .iter()
            .find(|(t, _)| t == b"HEDR")
            .and_then(|(_, b)| b.get(..4))
            .ok_or_else(invalid)?;
        let mut masters = Vec::new();
        for (_, bytes) in fields.iter().filter(|(t, _)| t == b"MAST") {
            let name = bytes
                .strip_suffix(&[0])
                .filter(|s| !s.is_empty() && !s.contains(&0))
                .ok_or_else(invalid)?;
            masters.push(windows_1252(name));
        }
        if masters.len() > 255 {
            return Err(invalid());
        }
        Ok(Self {
            name: p.name.clone(),
            flags: h.flags,
            version: f32::from_le_bytes(version.try_into().unwrap()),
            masters,
        })
    }

    /// Discovery only needs the first record, even for the 250 MB Skyrim.esm.
    fn read(path: &Path) -> Result<Self, EsmError> {
        let read = || -> io::Result<Vec<u8>> {
            let mut file = File::open(path)?;
            let mut header = [0; 24];
            file.read_exact(&mut header)?;
            let size = u32::from_le_bytes(header[4..8].try_into().unwrap());
            if &header[..4] != b"TES4" || 24 + u64::from(size) > file.metadata()?.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid TES4 record size or signature",
                ));
            }
            let mut data = header.to_vec();
            file.take(u64::from(size)).read_to_end(&mut data)?;
            Ok(data)
        };
        let data = read().map_err(|e| EsmError(format!("{}: {e}", path.display())))?;
        Self::parse(&Plugin {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            data,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub header: Header,
    pub prefix: Prefix,
    // Slot in this file's MAST table -> position in the precedence list, followed by self.
    origins: Vec<usize>,
}

impl Entry {
    fn hardcoded(&self, slot: usize, local: u32) -> bool {
        local < 0x800 && (slot == 0 || self.header.version < 1.71 || self.header.masters.is_empty())
    }
}

#[derive(Clone, Debug)]
pub struct LoadOrder {
    data: PathBuf,
    plugins: Vec<Entry>,
    absent: Vec<String>,
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or(String::new(), |(_, ext)| ext.to_ascii_lowercase())
}

fn windows_1252(bytes: &[u8]) -> String {
    const C1: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    bytes
        .iter()
        .map(|&b| {
            if (0x80..0xa0).contains(&b) {
                C1[(b - 0x80) as usize]
            } else {
                char::from(b)
            }
        })
        .collect()
}

fn optional_file(path: &Path) -> Result<Vec<u8>, EsmError> {
    match fs::read(path) {
        Ok(b) => Ok(b),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(EsmError(format!("{}: {e}", path.display()))),
    }
}

fn active_names<'a>(ccc: &'a str, list: &'a str) -> impl Iterator<Item = (&'a str, bool)> {
    let early = IMPLICIT.into_iter().chain(
        ccc.trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#')),
    );
    early.map(|s| (s, true)).chain(
        list.lines()
            .filter_map(|line| line.trim().strip_prefix('*'))
            .map(|s| (s.trim(), false)),
    )
}

impl LoadOrder {
    /// Standard Steam PC profile. Pass a profile-specific plugins.txt to from_profile for a mod manager.
    pub fn open(data: &Path) -> Result<Self, EsmError> {
        let profile =
            std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Skyrim Special Edition/plugins.txt"));
        Self::from_profile(data, profile.as_deref())
    }

    pub fn from_profile(data: &Path, plugins_txt: Option<&Path>) -> Result<Self, EsmError> {
        let ccc_path = data.join("../Skyrim.ccc");
        let ccc = String::from_utf8(optional_file(&ccc_path)?)
            .map_err(|e| EsmError(format!("{}: {e}", ccc_path.display())))?;
        let bytes = plugins_txt.map(optional_file).transpose()?.unwrap_or_default();
        let list = if let Some(utf8) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            String::from_utf8(utf8.to_vec()).map_err(|e| EsmError(format!("plugins.txt: {e}")))?
        } else {
            windows_1252(&bytes)
        };
        let mut disk = HashMap::new();
        for entry in fs::read_dir(data).map_err(|e| EsmError(format!("{}: {e}", data.display())))? {
            let entry = entry.map_err(|e| EsmError(e.to_string()))?;
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if matches!(extension(&name).as_str(), "esm" | "esp" | "esl") && entry.path().is_file() {
                if disk.insert(name.clone(), entry.path()).is_some() {
                    return Err(EsmError(format!("ambiguous plugin filename: {name}")));
                }
            }
        }
        let mut headers = Vec::new();
        let mut absent = Vec::new();
        let mut seen = HashSet::new();
        for (pos, (name, early)) in active_names(&ccc, &list).enumerate() {
            // Taking each installed file once preserves the first implicit position even if explicitly listed.
            let key = name.to_lowercase();
            if let Some(path) = disk.get(&key) {
                if seen.insert(key) {
                    headers.push((Header::read(path)?, early));
                }
            } else if pos >= IMPLICIT.len() && seen.insert(key) {
                absent.push(name.to_owned());
            }
        }
        let mut order = Self::assemble(data, headers)?;
        order.absent = absent;
        Ok(order)
    }

    fn assemble(data: &Path, mut headers: Vec<(Header, bool)>) -> Result<Self, EsmError> {
        if !headers
            .first()
            .is_some_and(|(h, _)| h.name.eq_ignore_ascii_case("Skyrim.esm"))
        {
            return Err(EsmError("missing Skyrim.esm".into()));
        }
        // Stable within each tier. A master can pull a later dependency immediately before itself.
        headers.sort_by_key(|(h, early)| {
            if *early {
                0
            } else if h.is_master() {
                1
            } else {
                2
            }
        });
        let positions: HashMap<_, _> = headers
            .iter()
            .enumerate()
            .map(|(i, (h, _))| (h.name.to_lowercase(), i))
            .collect();
        let deps = headers
            .iter()
            .map(|(h, _)| {
                h.masters
                    .iter()
                    .map(|name| {
                        positions
                            .get(&name.to_lowercase())
                            .copied()
                            .ok_or_else(|| EsmError(format!("{} requires missing or inactive {name}", h.name)))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut sorted = Vec::new();
        let mut visiting = HashSet::new();
        let mut done = HashSet::new();
        fn place(
            i: usize,
            headers: &[(Header, bool)],
            deps: &[Vec<usize>],
            visiting: &mut HashSet<usize>,
            done: &mut HashSet<usize>,
            sorted: &mut Vec<usize>,
        ) -> Result<(), EsmError> {
            if done.contains(&i) {
                return Ok(());
            }
            let h = &headers[i].0;
            if !visiting.insert(i) {
                return Err(EsmError(format!("cyclic dependency at {}", h.name)));
            }
            let mut preceding = deps[i].clone();
            preceding.sort_unstable(); // keep listed relative order between multiple hoisted dependencies
            for d in preceding {
                if !done.contains(&d) && (!h.is_master() || headers[i].1) {
                    return Err(EsmError(format!(
                        "{} requires later plugin {}",
                        h.name, headers[d].0.name
                    )));
                }
                place(d, headers, deps, visiting, done, sorted)?;
            }
            visiting.remove(&i);
            done.insert(i);
            sorted.push(i);
            Ok(())
        }
        for i in 0..headers.len() {
            place(i, &headers, &deps, &mut visiting, &mut done, &mut sorted)?;
        }
        let mut remap = vec![0; headers.len()];
        for (pos, &old) in sorted.iter().enumerate() {
            remap[old] = pos;
        }
        let mut headers: Vec<_> = headers.into_iter().map(|(h, _)| Some(h)).collect();
        let (mut full, mut light) = (0u16, 0u16);
        let mut plugins = Vec::new();
        for old in sorted {
            let h = headers[old].take().unwrap();
            let prefix = if h.is_light() {
                if light >= 0x1000 {
                    return Err(EsmError(format!("no light slot for {}", h.name)));
                }
                light += 1;
                Prefix::Light(light - 1)
            } else {
                if full >= 0xfe {
                    return Err(EsmError(format!("no full slot for {}", h.name)));
                }
                full += 1;
                Prefix::Full((full - 1) as u8)
            };
            let mut origins: Vec<_> = deps[old].iter().map(|&d| remap[d]).collect();
            origins.push(plugins.len());
            plugins.push(Entry {
                header: h,
                prefix,
                origins,
            });
        }
        Ok(Self {
            data: data.into(),
            plugins, absent: Vec::new(),
        })
    }

    pub fn plugins(&self) -> &[Entry] {
        &self.plugins
    }

    /// Active names explicitly listed in Skyrim.ccc or plugins.txt but missing from Data.
    pub fn absent_plugins(&self) -> &[String] {
        &self.absent
    }

    pub fn data_dir(&self) -> &Path {
        &self.data
    }

    /// Recover a save identity from a session FormID. Null, dynamic and inactive slots have no owner.
    pub fn identity(&self, global: u32) -> Option<FormId> {
        let (prefix, local) = match (global >> 24) as u8 {
            _ if global == 0 => return None,
            0xff => return None,
            0xfe => (Prefix::Light(((global >> 12) & 0xfff) as u16), global & 0xfff),
            full => (Prefix::Full(full), global & 0xff_ffff),
        };
        let owner = self.plugins.iter().find(|entry| entry.prefix == prefix)?;
        Some(FormId::new(&owner.header.name, local))
    }

    fn named_plugin(&self, plugin: &str) -> Result<&Entry, EsmError> {
        let key = plugin.to_lowercase();
        self.plugins
            .iter()
            .find(|e| e.header.name.to_lowercase() == key)
            .ok_or_else(|| EsmError(format!("inactive plugin {plugin}")))
    }

    /// Interpret a plugin's self-slot object number. Legacy and masterless low IDs belong to Skyrim.
    pub fn form(&self, plugin: &str, local: u32) -> Result<Form<'_>, EsmError> {
        let entry = self.named_plugin(plugin)?;
        let owner = if entry.hardcoded(entry.header.masters.len(), local) { &self.plugins[0] } else { entry };
        Self::owned_form(owner, local)
    }

    fn owned_form(entry: &Entry, local: u32) -> Result<Form<'_>, EsmError> {
        let name = &entry.header.name;
        let global = entry
            .prefix
            .form(local)
            .ok_or_else(|| EsmError(format!("{name}: object {local:06X} exceeds prefix {}", entry.prefix)))?;
        Ok(Form {
            source: "SkyrimSE",
            plugin: name,
            local,
            global,
        })
    }

    /// Translate a field or record header in its supplying file. A raw zero is a null link.
    pub fn resolve(&self, contributor: usize, raw: u32) -> Result<Option<Form<'_>>, EsmError> {
        let entry = self
            .plugins
            .get(contributor)
            .ok_or_else(|| EsmError(format!("unknown plugin position {contributor}")))?;
        if raw == 0 {
            return Ok(None);
        }
        let local = raw & 0xff_ffff;
        let slot = (raw >> 24) as usize;
        let owner =
            if entry.hardcoded(slot, local) {
                0 // hardcoded forms in the game master
            } else {
                // xEdit's FixedFormID clamps excess file indices to self. The shipped
                // Skyrim.esm contains these too (for example raw 0123C00E, with no MAST).
                entry.origins[slot.min(entry.header.masters.len())]
            };
        Self::owned_form(&self.plugins[owner], local).map(Some)
    }
}

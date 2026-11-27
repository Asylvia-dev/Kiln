//! Skyrim SE's English Steam defaults, from the shipped Skyrim_Default.ini [Archive]
//! sResourceArchiveList followed by sResourceArchiveList2. Missing archives are optional.
//! Plugin association and loose-file priority:
//! https://github.com/wrye-bash/wrye-bash/blob/dev/Mopy/bash/game/skyrimse/__init__.py#L77-L84
//! https://forums.nexusmods.com/topic/4591640-le-update-bsas-and-you/

use super::{bad, Archives, Bsa, MAX_ASSET};
use crate::loadorder::LoadOrder;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const DEFAULT_ARCHIVES: &[&str] = &[
    "Skyrim - Misc.bsa",
    "Skyrim - Shaders.bsa",
    "Skyrim - Interface.bsa",
    "Skyrim - Animations.bsa",
    "Skyrim - Meshes0.bsa",
    "Skyrim - Meshes1.bsa",
    "Skyrim - Sounds.bsa",
    "Skyrim - Voices_en0.bsa",
    "Skyrim - Textures0.bsa",
    "Skyrim - Textures1.bsa",
    "Skyrim - Textures2.bsa",
    "Skyrim - Textures3.bsa",
    "Skyrim - Textures4.bsa",
    "Skyrim - Textures5.bsa",
    "Skyrim - Textures6.bsa",
    "Skyrim - Textures7.bsa",
    "Skyrim - Textures8.bsa",
    "Skyrim - Patch.bsa",
];

/// Loose Data files over the archive list for one active plugin profile.
pub struct Assets {
    data: PathBuf,
    pub archives: Archives,
    /// Archive candidates that could not be read, with the name and underlying error.
    pub issues: Vec<String>,
}

impl Archives {
    pub fn from_load_order(order: &LoadOrder) -> io::Result<Assets> {
        let data = fs::canonicalize(order.data_dir())?;
        let mut list = Vec::new();
        let mut issues = Vec::new();
        let mut seen = HashSet::new();
        let mut add = |name: &str| {
            if !seen.insert(name.to_lowercase()) {
                return;
            }
            match data_file(&data, name).and_then(|path| path.map(|p| Bsa::open(&p)).transpose()) {
                Ok(Some(archive)) => list.push(archive),
                Ok(None) => {}
                Err(e) => issues.push(format!("{name}: {e}")),
            }
        };
        for &name in DEFAULT_ARCHIVES {
            add(name);
        }
        for plugin in order.plugins() {
            let (stem, _) = plugin
                .header
                .name
                .rsplit_once('.')
                .ok_or_else(|| bad("plugin has no extension"))?;
            add(&format!("{stem}.bsa"));
            add(&format!("{stem} - Textures.bsa"));
        }
        Ok(Assets {
            data,
            archives: Archives { list },
            issues,
        })
    }
}

fn windows_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
}

/// Resolve a game-relative name on the host. Check components before passing them to
/// the OS, and check the canonical target to contain junctions and symbolic links.
fn data_file(root: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." if parts.pop().is_some() => continue,
            ".." => return Err(bad("asset path escapes Data")),
            _ => {}
        }
        let drive = part.as_bytes().get(1) == Some(&b':') && part.as_bytes()[0].is_ascii_alphabetic();
        if drive || windows_device(part) {
            return Err(bad("asset path addresses a drive or device outside Data"));
        }
        parts.push(part);
    }
    // Some archive keys cannot name a loose Windows file. Leave those to the archive lookup.
    if parts.iter().any(|part| part.ends_with(['.', ' ']) || part.chars().any(|c| {
        c.is_control() || matches!(c, ':' | '"' | '<' | '>' | '|' | '?' | '*')
    })) {
        return Ok(None);
    }
    let mut path = root.to_owned();
    for part in parts {
        #[cfg(windows)]
        path.push(part);
        #[cfg(not(windows))]
        {
            let key = part.to_lowercase();
            let mut matched = None;
            let dir = match fs::read_dir(&path) {
                Ok(dir) => dir,
                Err(e) if e.kind() == io::ErrorKind::NotADirectory => return Ok(None),
                Err(e) => return Err(e),
            };
            for entry in dir {
                let entry = entry?;
                if entry.file_name().to_str().is_some_and(|s| s.to_lowercase() == key) {
                    if matched.is_some() {
                        return Err(bad("ambiguous case-insensitive Data path"));
                    }
                    matched = Some(entry.path());
                }
            }
            let Some(found) = matched else { return Ok(None) };
            path = found;
        }
        path = match fs::canonicalize(&path) {
            Ok(real) if !real.starts_with(root) => return Err(bad("asset path escapes Data")),
            Ok(real) => real,
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(None),
            Err(e) => return Err(e),
        };
    }
    Ok(fs::metadata(&path)?.is_file().then_some(path))
}

impl Assets {
    pub fn contains(&self, path: &str) -> io::Result<bool> {
        let key = crate::norm_path(path);
        Ok(data_file(&self.data, &key)?.is_some() || self.archives.contains(&key))
    }

    pub fn read(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        let key = crate::norm_path(path);
        if let Some(loose) = data_file(&self.data, &key)? {
            let file = File::open(loose)?;
            if file.metadata()?.len() > MAX_ASSET {
                return Err(bad("loose file exceeds reader limit"));
            }
            let mut bytes = Vec::new();
            file.take(MAX_ASSET + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_ASSET {
                return Err(bad("loose file exceeds reader limit"));
            }
            return Ok(Some(bytes));
        }
        self.archives.read(&key)
    }
}

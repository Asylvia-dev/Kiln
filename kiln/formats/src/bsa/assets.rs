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

/// The winning loose file or open archive, in the same view used by the reader.
pub enum AssetSource<'a> {
    Loose(PathBuf),
    Archive(&'a Bsa),
}

/// Loose Data files over the archive list for one active plugin profile.
pub struct Assets {
    data: PathBuf,
    loose: HashSet<String>,
    blocked_dirs: Vec<String>,
    pub archives: Archives,
    /// Archives and loose entries that could not be indexed, with the path and underlying error.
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
        let mut assets = Assets {
            data: data.clone(), loose: HashSet::new(), blocked_dirs: Vec::new(),
            archives: Archives { list },
            issues,
        };
        assets.index_directory(&data, &mut vec![data.clone()])?;
        Ok(assets)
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

fn loose_parts(name: &str) -> io::Result<Option<Vec<&str>>> {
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
    Ok(Some(parts))
}

/// Check the canonical target of every component, including junctions and symbolic links.
fn data_file(root: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let Some(parts) = loose_parts(name)? else { return Ok(None) };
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
    fn index_directory(&mut self, dir: &Path, ancestors: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    if let Err(e) = self.index_entry(&path, &entry, ancestors) {
                        self.issues.push(format!("{}: {e}", path.display()));
                    }
                }
                Err(e) => self.issues.push(format!("{}: {e}", dir.display())),
            }
        }
        Ok(())
    }

    fn index_entry(&mut self, path: &Path, entry: &fs::DirEntry, ancestors: &mut Vec<PathBuf>) -> io::Result<()> {
        let kind = entry.file_type()?;
        let key = path.strip_prefix(&self.data).unwrap().to_string_lossy().replace('/', "\\").to_lowercase();
        let is_dir = if kind.is_symlink() { fs::metadata(path)?.is_dir() } else { kind.is_dir() };
        if !is_dir {
            self.loose.insert(key);
            return Ok(());
        }
        // Check containment and cycles before descending, including through junctions.
        let real = path.canonicalize()?;
        if !real.starts_with(&self.data) || ancestors.contains(&real) {
            self.blocked_dirs.push(format!("{key}\\"));
            return Ok(());
        }
        ancestors.push(real);
        let result = self.index_directory(path, ancestors);
        ancestors.pop();
        result
    }

    pub fn loose_names(&self) -> impl Iterator<Item = &String> {
        self.loose.iter()
    }

    pub fn source(&self, path: &str) -> io::Result<Option<AssetSource<'_>>> {
        let key = crate::norm_path(path);
        if let Some(parts) = loose_parts(&key)? {
            let loose_key = parts.join("\\").to_lowercase();
            if self.blocked_dirs.iter().any(|dir| loose_key.starts_with(dir)) {
                return Err(bad("asset path crosses an external or cyclic directory link"));
            }
            if self.loose.contains(&loose_key) {
                if let Some(path) = data_file(&self.data, &key)? {
                    return Ok(Some(AssetSource::Loose(path)));
                }
            }
        }
        Ok(self.archives.list.iter().rev().find(|b| b.entries.contains_key(&key)).map(AssetSource::Archive))
    }

    pub fn contains(&self, path: &str) -> io::Result<bool> {
        Ok(self.source(path)?.is_some())
    }

    pub fn read(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        match self.source(path)? {
            Some(AssetSource::Archive(bsa)) => bsa.read(path),
            None => Ok(None),
            Some(AssetSource::Loose(loose)) => read_loose(loose).map(Some),
        }
    }
}

fn read_loose(loose: PathBuf) -> io::Result<Vec<u8>> {
    let file = File::open(loose)?;
    if file.metadata()?.len() > MAX_ASSET {
        return Err(bad("loose file exceeds reader limit"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_ASSET + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_ASSET {
        return Err(bad("loose file exceeds reader limit"));
    }
    Ok(bytes)
}

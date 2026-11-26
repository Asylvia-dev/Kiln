//! TES3 archive 0x100. Member offsets follow the separate filename hash table.
use super::Result;
use crate::bin::{latin1, Cur};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub(super) struct Assets {
    file: File,
    members: HashMap<String, (u64, usize)>,
    loose: HashMap<String, PathBuf>,
}

impl Assets {
    pub fn open(data: &Path) -> Result<Self> {
        let mut file = File::open(data.join(super::ARCHIVE))?;
        let len = file.metadata()?.len();
        let mut header = [0; 12];
        file.read_exact(&mut header)?;
        let mut h = Cur::new(&header);
        if h.u32()? != 0x100 {
            return Err("expected a TES3 BSA (0x100)".into());
        }
        let directory_len = h.u32()? as usize;
        let count = h.u32()? as usize;
        let data_start = 12 + directory_len as u64 + 8 * count as u64;
        if data_start > len || count > directory_len / 12 {
            return Err("TES3 BSA directory outside archive".into());
        }
        let mut directory = vec![0; directory_len];
        file.read_exact(&mut directory)?;
        let mut entries = Cur::new(&directory[..8 * count]);
        let mut offsets = Cur::new(&directory[8 * count..12 * count]);
        let names = &directory[12 * count..];
        let mut members = HashMap::with_capacity(count);
        for _ in 0..count {
            let size = entries.u32()? as usize;
            let start = data_start + entries.u32()? as u64;
            let name = names
                .get(offsets.u32()? as usize..)
                .ok_or("TES3 BSA bad name offset")?;
            let end = name
                .iter()
                .position(|&b| b == 0)
                .ok_or("TES3 BSA unterminated name")?;
            let key = crate::norm_path(&latin1(&name[..end]));
            if start + size as u64 > len {
                return Err(format!("{key} extends past the archive").into());
            }
            members.insert(key, (start, size));
        }
        let mut loose = HashMap::new();
        let mut dirs = Vec::new();
        for item in fs::read_dir(data)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().to_ascii_lowercase();
            if matches!(name.as_str(), "textures" | "meshes") && item.file_type()?.is_dir() {
                dirs.push(item.path());
            }
        }
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    dirs.push(path);
                } else if kind.is_file() {
                    loose.insert(
                        crate::norm_path(&path.strip_prefix(data)?.to_string_lossy()),
                        path,
                    );
                }
            }
        }
        Ok(Self {
            file,
            members,
            loose,
        })
    }

    pub fn texture_key(&self, path: &str) -> String {
        let original = crate::texture_path(path);
        let dds = format!(
            "{}.dds",
            original
                .rsplit_once('.')
                .map_or(original.as_str(), |(p, _)| p)
        );
        let flat = |p: &str| format!("textures\\{}", p.rsplit('\\').next().unwrap_or(p));
        let candidates = [dds.clone(), original.clone(), flat(&dds), flat(&original)];
        candidates
            .into_iter()
            .find(|p| self.loose.contains_key(p) || self.members.contains_key(p))
            .unwrap_or(original)
    }

    pub fn read(&mut self, key: &str) -> Result<Vec<u8>> {
        if let Some(path) = self.loose.get(key) {
            return Ok(fs::read(path)?);
        }
        self.archived(key)
    }

    pub fn archived(&mut self, key: &str) -> Result<Vec<u8>> {
        let &(start, size) = self
            .members
            .get(key)
            .ok_or_else(|| format!("{} has no {key}", super::ARCHIVE))?;
        self.file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; size];
        self.file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

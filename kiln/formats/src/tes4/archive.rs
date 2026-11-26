//! Oblivion's named v103 BSA. Folder offsets include the size of the trailing file-name table.

use crate::bin::{latin1, Cur};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::Result;

pub(super) struct Archive {
    file: File,
    entries: HashMap<String, (u64, usize, bool)>,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let mut header = [0; 36];
        file.read_exact(&mut header)?;
        let mut h = Cur::new(&header);
        if h.tag()? != *b"BSA\0" || h.u32()? != 103 {
            return Err("expected Oblivion BSA version 103".into());
        }
        let start = u64::from(h.u32()?);
        let flags = h.u32()?;
        if flags & 3 != 3 {
            return Err("BSA folder and file names are required".into());
        }
        let folder_count = u64::from(h.u32()?);
        let file_count = u64::from(h.u32()?);
        let folder_chars = u64::from(h.u32()?);
        let file_chars = u64::from(h.u32()?);
        let index_len = folder_count * 17 + file_count * 16 + folder_chars + file_chars;
        let data_start = start + index_len;
        if start < 36 || data_start > file_len {
            return Err("v103 BSA index outside archive".into());
        }
        file.seek(SeekFrom::Start(start))?;
        let mut index = Vec::new();
        (&mut file).take(index_len).read_to_end(&mut index)?;
        let mut folders = Cur::new(&index);
        let mut entries = Cur::at(&index, (folder_count * 16) as usize);
        let names_at = (index_len - file_chars) as usize;
        let mut names = index[names_at..].split_inclusive(|&c| c == 0);
        let mut files_by_key = HashMap::with_capacity(file_count as usize);
        let mut count = 0;
        for _ in 0..folder_count {
            folders.skip(8)?; // folder hash
            let files = folders.u32()?;
            let offset = u64::from(folders.u32()?);
            if offset != start + entries.p as u64 + file_chars {
                return Err("invalid v103 BSA folder offset".into());
            }
            let len = usize::from(entries.u8()?);
            let folder = latin1(entries.bytes(len)?);
            for _ in 0..files {
                entries.skip(8)?; // file hash
                let size = entries.u32()?;
                let offset = u64::from(entries.u32()?);
                let name = names
                    .next()
                    .filter(|n| n.last() == Some(&0))
                    .ok_or("v103 BSA file name table runs short")?;
                let key = crate::norm_path(&format!("{folder}\\{}", latin1(name)));
                let compressed = (flags & 4 != 0) != (size & 0x4000_0000 != 0);
                let len = u64::from(size & 0x3fff_ffff);
                if offset < data_start || offset + len > file_len {
                    return Err(format!("{key} outside BSA payload").into());
                }
                if files_by_key
                    .insert(key.clone(), (offset, len as usize, compressed))
                    .is_some()
                {
                    return Err(format!("duplicate BSA entry {key}").into());
                }
                count += 1;
            }
        }
        if count != file_count || entries.p != names_at || names.next().is_some() {
            return Err("v103 BSA file count or name table length mismatch".into());
        }
        Ok(Self {
            file,
            entries: files_by_key,
        })
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn read(&mut self, key: &str) -> Result<Vec<u8>> {
        let &(offset, len, compressed) = self
            .entries
            .get(key)
            .ok_or_else(|| format!("{key} absent from BSA"))?;
        self.file.seek(SeekFrom::Start(offset))?;
        let mut stored = vec![0; len];
        self.file.read_exact(&mut stored)?;
        if compressed {
            super::inflate(&stored)
        } else {
            Ok(stored)
        }
    }
}

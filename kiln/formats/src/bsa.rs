//! BSA archives, versions 104 (Skyrim) and 105 (Skyrim SE). Opened read-only; files are read by seeking.

use crate::bin::Cur;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const F_FOLDER_NAMES: u32 = 0x1;
const F_FILE_NAMES: u32 = 0x2;
const F_COMPRESS: u32 = 0x4;
const F_EMBEDDED_NAMES: u32 = 0x100;

#[derive(Clone, Copy, Debug)]
struct Entry {
    offset: u32,
    size: u32,
    compressed: bool,
}

pub struct Bsa {
    pub path: PathBuf,
    pub version: u32,
    pub flags: u32,
    pub declared_files: u32,
    file: Mutex<File>,
    entries: HashMap<String, Entry>,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

impl Bsa {
    pub fn open(path: &Path) -> io::Result<Bsa> {
        let mut r = BufReader::new(File::open(path)?);
        let mut h = [0u8; 36];
        r.read_exact(&mut h)?;
        let mut c = Cur::new(&h);
        let magic = c.u32().unwrap();
        let version = c.u32().unwrap();
        let folders_offset = c.u32().unwrap();
        let flags = c.u32().unwrap();
        let folder_count = c.u32().unwrap();
        let file_count = c.u32().unwrap();
        let _folder_names_len = c.u32().unwrap();
        let file_names_len = c.u32().unwrap();
        if magic != 0x0041_5342 {
            return Err(bad("not a BSA archive"));
        }
        if version != 104 && version != 105 {
            return Err(bad(&format!("unsupported BSA version {version}")));
        }
        r.seek(SeekFrom::Start(folders_offset as u64))?;
        let rec = if version == 105 { 24 } else { 16 };
        let mut counts = Vec::with_capacity(folder_count as usize);
        let mut buf = vec![0u8; rec];
        for _ in 0..folder_count {
            r.read_exact(&mut buf)?;
            counts.push(u32::from_le_bytes(buf[8..12].try_into().unwrap()));
        }
        let mut files: Vec<(String, u32, u32)> = Vec::with_capacity(file_count as usize);
        for &n in &counts {
            let mut folder = String::new();
            if flags & F_FOLDER_NAMES != 0 {
                let mut l = [0u8; 1];
                r.read_exact(&mut l)?;
                let mut name = vec![0u8; l[0] as usize];
                r.read_exact(&mut name)?;
                folder = crate::bin::latin1(&name);
            }
            let mut fr = [0u8; 16];
            for _ in 0..n {
                r.read_exact(&mut fr)?;
                let size = u32::from_le_bytes(fr[8..12].try_into().unwrap());
                let offset = u32::from_le_bytes(fr[12..16].try_into().unwrap());
                files.push((folder.clone(), size, offset));
            }
        }
        if flags & F_FILE_NAMES == 0 {
            return Err(bad("archive without a file-name block is not supported"));
        }
        let mut names = vec![0u8; file_names_len as usize];
        r.read_exact(&mut names)?;
        let mut entries = HashMap::with_capacity(files.len());
        let mut start = 0;
        for (folder, size, offset) in files {
            let end = names[start..].iter().position(|&b| b == 0).map(|e| start + e).ok_or_else(|| bad("file names run short"))?;
            let name = crate::bin::latin1(&names[start..end]);
            start = end + 1;
            let key = crate::norm_path(&format!("{folder}\\{name}"));
            let flip = size & 0x4000_0000 != 0;
            let compressed = flip != (flags & F_COMPRESS != 0);
            entries.insert(key, Entry { offset, size: size & 0x3fff_ffff, compressed });
        }
        Ok(Bsa { path: path.to_path_buf(), version, flags, declared_files: file_count, file: Mutex::new(r.into_inner()), entries })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(&crate::norm_path(path))
    }
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.entries.keys()
    }

    pub fn read(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(e) = self.entries.get(&crate::norm_path(path)).copied() else { return Ok(None) };
        let mut raw = vec![0u8; e.size as usize];
        {
            let mut f = self.file.lock().unwrap();
            f.seek(SeekFrom::Start(e.offset as u64))?;
            f.read_exact(&mut raw)?;
        }
        let mut body: &[u8] = &raw;
        if self.flags & F_EMBEDDED_NAMES != 0 {
            let n = *body.first().ok_or_else(|| bad("empty entry"))? as usize;
            body = body.get(1 + n..).ok_or_else(|| bad("embedded name runs past entry"))?;
        }
        if !e.compressed {
            return Ok(Some(body.to_vec()));
        }
        if body.len() < 4 {
            return Err(bad("compressed entry too short"));
        }
        let orig = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
        let payload = &body[4..];
        let out = if self.version == 105 {
            let mut d = lz4_flex::frame::FrameDecoder::new(payload);
            let mut out = Vec::with_capacity(orig);
            d.read_to_end(&mut out)?;
            out
        } else {
            miniz_oxide::inflate::decompress_to_vec_zlib(payload).map_err(|_| bad("zlib error"))?
        };
        if out.len() != orig {
            return Err(bad(&format!("{path}: decompressed {} bytes, expected {orig}", out.len())));
        }
        Ok(Some(out))
    }
}

/// Every archive of an install, searched last-loaded-first.
pub struct Archives {
    pub list: Vec<Bsa>,
}

impl Archives {
    /// Opens the vanilla archives in Skyrim's load order, then any others found.
    pub fn open_data_dir(data: &Path) -> io::Result<Archives> {
        let mut names: Vec<String> = std::fs::read_dir(data)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.to_ascii_lowercase().ends_with(".bsa"))
            .collect();
        names.sort_by_key(|n| {
            let l = n.to_ascii_lowercase();
            (if l.starts_with("skyrim - ") { 0 } else if l.starts_with("_resourcepack") { 2 } else { 1 }, l)
        });
        let mut list = Vec::new();
        for n in names {
            match Bsa::open(&data.join(&n)) {
                Ok(b) => list.push(b),
                Err(e) => eprintln!("kiln: skipping {n}: {e}"),
            }
        }
        Ok(Archives { list })
    }

    pub fn read(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        for b in self.list.iter().rev() {
            if b.contains(path) {
                return b.read(path);
            }
        }
        Ok(None)
    }

    pub fn contains(&self, path: &str) -> bool {
        self.list.iter().any(|b| b.contains(path))
    }
}

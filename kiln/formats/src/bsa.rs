//! BSA archives, versions 104 (Skyrim) and 105 (Skyrim SE). Opened read-only; files are read by seeking.

use crate::bin::Cur;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod assets;
pub use assets::{AssetSource, Assets};

const F_FOLDER_NAMES: u32 = 0x1;
const F_FILE_NAMES: u32 = 0x2;
const F_COMPRESS: u32 = 0x4;
const F_EMBEDDED_NAMES: u32 = 0x100;
// Bound memory per archive index and per asset, including compressed input and decoded output.
const MAX_INDEX: u64 = 64 << 20;
const MAX_FILES: u32 = 1_000_000;
const MAX_ASSET: u64 = 512 << 20;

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
        let file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let mut r = BufReader::new(file);
        let mut h = [0u8; 36];
        r.read_exact(&mut h)?;
        let mut c = Cur::new(&h);
        let magic = c.u32().unwrap();
        let version = c.u32().unwrap();
        let folders_offset = c.u32().unwrap();
        let flags = c.u32().unwrap();
        let folder_count = c.u32().unwrap();
        let file_count = c.u32().unwrap();
        let _folder_chars = c.u32().unwrap(); // advisory; each folder name carries its own length
        let file_chars = u64::from(c.u32().unwrap());
        if magic != 0x0041_5342 {
            return Err(bad("not a BSA archive"));
        }
        if version != 104 && version != 105 {
            return Err(bad(&format!("unsupported BSA version {version}")));
        }
        if flags & F_FILE_NAMES == 0 {
            return Err(bad("archive without a file-name block is not supported"));
        }
        let start = u64::from(folders_offset);
        let rec = if version == 105 { 24 } else { 16 };
        let table_len = u64::from(folder_count) * rec;
        let prefixes = if flags & F_FOLDER_NAMES != 0 { u64::from(folder_count) } else { 0 };
        let limit = file_len.min(start + MAX_INDEX);
        let minimum = table_len + prefixes + u64::from(file_count) * 16 + file_chars;
        if start < 36 || start + minimum > limit || file_count > MAX_FILES {
            return Err(bad("BSA index outside archive or exceeds reader limit"));
        }
        r.seek(SeekFrom::Start(start))?;
        let mut table = vec![0; table_len as usize];
        r.read_exact(&mut table)?;
        let folders = table.chunks_exact(rec as usize);
        let count = |row: &[u8]| u32::from_le_bytes(row[8..12].try_into().unwrap());
        if folders.clone().map(|row| u64::from(count(row))).sum::<u64>() != u64::from(file_count) {
            return Err(bad("BSA folder file counts disagree with header"));
        }

        let mut read_index = |use_offsets: bool| -> io::Result<HashMap<String, Entry>> {
            let mut pos = start + table_len;
            r.seek(SeekFrom::Start(pos))?;
            let mut blocks = Vec::new();
            for row in folders.clone() {
                if use_offsets {
                    // Stored folder offsets include the length of the trailing file-name table.
                    let stored = if version == 105 {
                        u64::from_le_bytes(row[16..24].try_into().unwrap())
                    } else {
                        u64::from(u32::from_le_bytes(row[12..16].try_into().unwrap()))
                    };
                    let at = stored.checked_sub(file_chars).ok_or_else(|| bad("invalid BSA folder offset"))?;
                    if at < pos || at > limit - file_chars {
                        return Err(bad("BSA folder outside index"));
                    }
                    if at != pos {
                        r.seek(SeekFrom::Start(at))?;
                        pos = at;
                    }
                }
                let mut name_len = [0];
                if flags & F_FOLDER_NAMES != 0 {
                    if pos == limit - file_chars {
                        return Err(bad("BSA folder name outside index"));
                    }
                    r.read_exact(&mut name_len)?;
                    blocks.push(name_len[0]);
                    pos += 1;
                }
                let size = u64::from(name_len[0]) + u64::from(count(row)) * 16;
                pos += size;
                if pos > limit - file_chars {
                    return Err(bad("BSA folder block outside index"));
                }
                let from = blocks.len();
                blocks.resize(from + size as usize, 0);
                r.read_exact(&mut blocks[from..])?;
            }
            let data_start = pos + file_chars;
            let mut names = vec![0; file_chars as usize];
            r.read_exact(&mut names)?;
            let mut names = names.split_inclusive(|&b| b == 0);
            let mut blocks = Cur::new(&blocks);
            let eof = |_| bad("BSA folder block runs past index");
            let mut entries = HashMap::new();
            for row in folders.clone() {
                let folder = if flags & F_FOLDER_NAMES != 0 { blocks.export_string().map_err(eof)? } else { String::new() };
                for _ in 0..count(row) {
                    blocks.skip(8).map_err(eof)?; // name hash
                    let size = blocks.u32().map_err(eof)?;
                    let offset = blocks.u32().map_err(eof)?;
                    let bytes = names.next().and_then(|s| s.strip_suffix(&[0])).ok_or_else(|| bad("BSA file names run short"))?;
                    let name = crate::bin::latin1(bytes);
                    let key = crate::norm_path(&format!("{folder}\\{name}"));
                    let compressed = (size & 0x4000_0000 != 0) != (flags & F_COMPRESS != 0);
                    let size = size & 0x3fff_ffff;
                    if u64::from(offset) < data_start || u64::from(offset) + u64::from(size) > file_len {
                        return Err(bad("BSA entry outside archive payload"));
                    }
                    entries.insert(key, Entry { offset, size, compressed });
                }
            }
            Ok(entries)
        };
        // Some packed archives have stale folder offsets. The original reader walked
        // those blocks in table order. Both layouts use the same byte and allocation bounds.
        let entries = read_index(true).or_else(|_| read_index(false))?;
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
        if u64::from(e.size) > MAX_ASSET {
            return Err(bad("stored BSA entry exceeds reader limit"));
        }
        let mut raw = vec![0u8; e.size as usize];
        {
            let mut f = self.file.lock().unwrap();
            f.seek(SeekFrom::Start(e.offset as u64))?;
            f.read_exact(&mut raw)?;
        }
        let start = if self.flags & F_EMBEDDED_NAMES != 0 {
            1 + usize::from(*raw.first().ok_or_else(|| bad("empty entry"))?)
        } else { 0 };
        let body = raw.get(start..).ok_or_else(|| bad("embedded name runs past entry"))?;
        if !e.compressed {
            raw.drain(..start);
            return Ok(Some(raw));
        }
        if body.len() < 4 {
            return Err(bad("compressed entry too short"));
        }
        let orig = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
        if orig as u64 > MAX_ASSET {
            return Err(bad("decoded BSA entry exceeds reader limit"));
        }
        let payload = &body[4..];
        let out = if self.version == 105 {
            let d = lz4_flex::frame::FrameDecoder::new(payload);
            let mut out = Vec::new();
            d.take(orig as u64 + 1).read_to_end(&mut out)?;
            out
        } else {
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(payload, orig).map_err(|_| bad("zlib error or output exceeds declared size"))?
        };
        if out.len() != orig {
            return Err(bad(&format!("{path}: decompressed {} bytes, expected {orig}", out.len())));
        }
        Ok(Some(out))
    }
}

/// An ordered list of archives, searched last-loaded-first.
pub struct Archives {
    pub list: Vec<Bsa>,
}

impl Archives {
    /// Legacy directory scan. Use `from_load_order` for the active profile and loose files.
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

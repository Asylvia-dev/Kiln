//! TES3 archive 0x100. Directory offsets are relative to the byte after the
//! header; member offsets start at the end of the separate filename hash table.

use super::Result;
use crate::bin::{latin1, Cur};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub(super) fn read(path: &Path, wanted: &str) -> Result<Vec<u8>> {
    let mut file = File::open(path)?;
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
    for _ in 0..count {
        let size = entries.u32()? as usize;
        let offset = entries.u32()?;
        let name = names
            .get(offsets.u32()? as usize..)
            .ok_or("TES3 BSA bad name offset")?;
        let end = name
            .iter()
            .position(|&b| b == 0)
            .ok_or("TES3 BSA unterminated name")?;
        if !latin1(&name[..end]).eq_ignore_ascii_case(wanted) {
            continue;
        }
        let start = data_start + offset as u64;
        if start + size as u64 > len {
            return Err(format!("{wanted} extends past the archive").into());
        }
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; size];
        file.read_exact(&mut bytes)?;
        return Ok(bytes);
    }
    Err(format!("{} has no {wanted}", path.display()).into())
}

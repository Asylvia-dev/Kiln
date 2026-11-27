//! DDS textures: header parsing only. Block-compressed data is handed to the GPU as-is.

use crate::bin::Cur;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Bc7,
    Rgba8,
    Bgra8,
}

impl Format {
    /// Bytes per 4x4 block, or per pixel for uncompressed formats.
    pub fn block_bytes(self) -> usize {
        match self {
            Format::Bc1 | Format::Bc4 => 8,
            Format::Bc2 | Format::Bc3 | Format::Bc5 | Format::Bc7 => 16,
            Format::Rgba8 | Format::Bgra8 => 4,
        }
    }
    pub fn compressed(self) -> bool {
        !matches!(self, Format::Rgba8 | Format::Bgra8)
    }
    pub fn level_size(self, w: u32, h: u32) -> usize {
        let (cols, rows) = if self.compressed() {
            (w.div_ceil(4).max(1), h.div_ceil(4).max(1))
        } else {
            (w, h)
        };
        // No byte slice can contain a level larger than usize::MAX.
        (cols as usize).saturating_mul(rows as usize).saturating_mul(self.block_bytes())
    }
}

#[derive(Debug)]
pub struct Dds<'a> {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// Mip levels, largest first. Only the first face of a cube map.
    pub levels: Vec<&'a [u8]>,
}

pub fn parse(b: &[u8]) -> Option<Dds<'_>> {
    let mut c = Cur::new(b);
    if c.bytes(4).ok()? != b"DDS " {
        return None;
    }
    let mut h = Cur::at(b, 4);
    let _size = h.u32().ok()?;
    let _flags = h.u32().ok()?;
    let height = h.u32().ok()?;
    let width = h.u32().ok()?;
    if width == 0 || height == 0 { return None; }
    let _pitch = h.u32().ok()?;
    let _depth = h.u32().ok()?;
    let mips = h.u32().ok()?.max(1);
    // Pixel format at byte 76.
    let mut pf = Cur::at(b, 76);
    let _pf_size = pf.u32().ok()?;
    let pf_flags = pf.u32().ok()?;
    let fourcc = pf.tag().ok()?;
    let bits = pf.u32().ok()?;
    let rmask = pf.u32().ok()?;
    let mut data_off = 128;
    let format = if pf_flags & 0x4 != 0 {
        match &fourcc {
            b"DXT1" => Format::Bc1,
            b"DXT2" | b"DXT3" => Format::Bc2,
            b"DXT4" | b"DXT5" => Format::Bc3,
            b"ATI1" | b"BC4U" => Format::Bc4,
            b"ATI2" | b"BC5U" => Format::Bc5,
            b"DX10" => {
                let dxgi = Cur::at(b, 128).u32().ok()?;
                data_off = 148;
                match dxgi {
                    70..=72 => Format::Bc1,
                    73..=75 => Format::Bc2,
                    76..=78 => Format::Bc3,
                    79..=81 => Format::Bc4,
                    82..=84 => Format::Bc5,
                    97..=99 => Format::Bc7,
                    27..=29 => Format::Rgba8,
                    87 | 91 => Format::Bgra8,
                    _ => return None,
                }
            }
            _ => return None,
        }
    } else if bits == 32 {
        if rmask == 0x0000_00ff { Format::Rgba8 } else { Format::Bgra8 }
    } else {
        return None;
    };
    let mut levels = Vec::new();
    let (mut w, mut hh) = (width, height);
    let mut payload = b.get(data_off..)?;
    for _ in 0..mips {
        let n = format.level_size(w, hh);
        let Some((level, rest)) = payload.split_at_checked(n) else { break };
        levels.push(level);
        payload = rest;
        if w == 1 && hh == 1 {
            break;
        }
        w = (w / 2).max(1);
        hh = (hh / 2).max(1);
    }
    if levels.is_empty() {
        return None;
    }
    Some(Dds { format, width, height, levels })
}

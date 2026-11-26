//! The retail archive mostly substitutes DDS for old texture names. Loose installations
//! can still supply the original Windows BMP or Targa, in either row direction.
use super::Result;
use crate::{
    bin::Cur,
    dds::{self, Format},
    exterior::Image,
};

fn luminance565(c: u16) -> f32 {
    let r = (c >> 11) as f32 / 31.;
    let g = ((c >> 5) & 63) as f32 / 63.;
    let b = (c & 31) as f32 / 31.;
    r * 0.2126 + g * 0.7152 + b * 0.0722
}

/// Sample the installed surface frame as scalar relief for water shading.
pub fn water_heights(frame: &Image) -> Option<Vec<f32>> {
    let (width, height) = (frame.width as usize, frame.height as usize);
    let src = frame.levels.first()?;
    if width == 0 || height == 0 || !width.is_power_of_two() || !height.is_power_of_two() {
        return None;
    }
    if src.len() != frame.format.level_size(frame.width, frame.height) {
        return None;
    }
    if matches!(frame.format, Format::Rgba8 | Format::Bgra8) {
        let (r, b) = if frame.format == Format::Rgba8 {
            (0, 2)
        } else {
            (2, 0)
        };
        return Some(
            src.chunks_exact(4)
                .map(|p| {
                    (0.2126 * p[r] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[b] as f32) / 255.
                })
                .collect(),
        );
    }
    if !matches!(frame.format, Format::Bc1 | Format::Bc2 | Format::Bc3) {
        return None;
    }
    let mut pixels = vec![0.; width * height];
    let block_bytes = frame.format.block_bytes();
    for (i, block) in src.chunks_exact(block_bytes).enumerate() {
        let color = &block[block_bytes - 8..]; // BC2/3's alpha occupies the first eight bytes.
        let c0 = u16::from_le_bytes([color[0], color[1]]);
        let c1 = u16::from_le_bytes([color[2], color[3]]);
        let (a, b) = (luminance565(c0), luminance565(c1));
        let palette = if c0 > c1 || frame.format != Format::Bc1 {
            [a, b, (2. * a + b) / 3., (a + 2. * b) / 3.]
        } else {
            [a, b, (a + b) * 0.5, 0.]
        };
        let bx = 4 * (i % width.div_ceil(4));
        let by = 4 * (i / width.div_ceil(4));
        for y in 0..4.min(height - by) {
            for x in 0..4.min(width - bx) {
                pixels[(by + y) * width + bx + x] =
                    palette[((color[4 + y] >> (x * 2)) & 3) as usize];
            }
        }
    }
    Some(pixels)
}

pub(super) fn decode(path: &str, bytes: &[u8]) -> Result<Image> {
    if path.ends_with(".dds") {
        let mut header = Cur::at(bytes, 12);
        let height = header.u32()? as usize;
        dimensions(header.u32()? as usize, height)?;
        let d = dds::parse(bytes).ok_or("unsupported or truncated DDS")?;
        Ok(Image {
            width: d.width,
            height: d.height,
            format: d.format,
            levels: d.levels.into_iter().map(<[u8]>::to_vec).collect(),
        })
    } else if path.ends_with(".tga") {
        tga(bytes)
    } else if path.ends_with(".bmp") {
        bmp(bytes)
    } else {
        Err("unsupported TES3 texture extension".into())
    }
}

fn rgba(width: usize, height: usize, pixels: Vec<u8>) -> Image {
    Image {
        format: Format::Rgba8,
        width: width as u32,
        height: height as u32,
        levels: vec![pixels],
    }
}

fn dimensions(w: usize, h: usize) -> Result<usize> {
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err("invalid legacy image dimensions".into());
    }
    Ok(w * h)
}

fn color(c: &mut Cur, bits: u8, alpha: bool) -> Result<[u8; 4]> {
    match bits {
        15 | 16 => {
            let x = c.u16()?;
            let expand = |v: u16| ((v & 31) * 255 / 31) as u8;
            Ok([
                expand(x >> 10),
                expand(x >> 5),
                expand(x),
                if alpha && x & 0x8000 == 0 { 0 } else { 255 },
            ])
        }
        24 | 32 => {
            let b = c.u8()?;
            let g = c.u8()?;
            let r = c.u8()?;
            let a = if bits == 32 { c.u8()? } else { 255 };
            Ok([r, g, b, if alpha { a } else { 255 }])
        }
        _ => Err("unsupported TGA/BMP colour depth".into()),
    }
}

fn tga(bytes: &[u8]) -> Result<Image> {
    let mut c = Cur::new(bytes);
    let id_len = c.u8()? as usize;
    let cmap = c.u8()?;
    let kind = c.u8()?;
    let start = c.u16()?;
    let entries = c.u16()?;
    let palette_bits = c.u8()?;
    c.skip(4)?;
    let (w, h) = (c.u16()? as usize, c.u16()? as usize);
    let count = dimensions(w, h)?;
    let depth = c.u8()?;
    let descriptor = c.u8()?;
    c.skip(id_len)?;
    let base = kind & 7;
    if !matches!(kind,1..=3 | 9..=11) || (cmap != 0) != (base == 1) || descriptor & 0xc0 != 0 {
        return Err("unsupported TGA image layout".into());
    }
    let mut palette = Vec::new();
    if cmap != 0 {
        for _ in 0..entries {
            palette.push(color(&mut c, palette_bits, descriptor & 15 != 0)?);
        }
    }
    let read_pixel = |c: &mut Cur| -> Result<[u8; 4]> {
        match base {
            1 => {
                let i = match depth {
                    8 => c.u8()? as u16,
                    16 => c.u16()?,
                    _ => return Err("unsupported TGA palette index depth".into()),
                };
                palette
                    .get(i.checked_sub(start).ok_or("bad TGA palette index")? as usize)
                    .copied()
                    .ok_or_else(|| "bad TGA palette index".into())
            }
            2 => color(c, depth, descriptor & 15 != 0),
            3 if depth == 8 || depth == 16 => {
                let v = c.u8()?;
                Ok([v, v, v, if depth == 16 { c.u8()? } else { 255 }])
            }
            _ => Err("unsupported TGA pixel".into()),
        }
    };
    let rle = kind & 8 != 0;
    if count > c.left().saturating_mul(if rle { 128 } else { 1 }) {
        return Err("truncated TGA".into());
    }
    let mut pixels = vec![0; 4 * count];
    let mut i = 0;
    while i < count {
        let code = if rle { c.u8()? } else { 0 };
        let run = (code & 127) as usize + 1;
        if run > count - i {
            return Err("TGA packet overruns image".into());
        }
        let repeat = if code & 128 != 0 {
            Some(read_pixel(&mut c)?)
        } else {
            None
        };
        for _ in 0..run {
            let x = if descriptor & 0x10 == 0 {
                i % w
            } else {
                w - 1 - i % w
            };
            let y = if descriptor & 0x20 != 0 {
                i / w
            } else {
                h - 1 - i / w
            };
            let p = (y * w + x) * 4;
            let pixel = match repeat {
                Some(v) => v,
                None => read_pixel(&mut c)?,
            };
            pixels[p..p + 4].copy_from_slice(&pixel);
            i += 1;
        }
    }
    Ok(rgba(w, h, pixels))
}

fn bmp(bytes: &[u8]) -> Result<Image> {
    let mut c = Cur::new(bytes);
    if c.bytes(2)? != b"BM" {
        return Err("invalid BMP signature".into());
    }
    c.skip(8)?;
    let offset = c.u32()? as usize;
    let dib = c.u32()? as usize;
    if dib < 40 {
        return Err("unsupported BMP info header".into());
    }
    let w = c.i32()?;
    let signed_h = c.i32()?;
    let (w, h) = (usize::try_from(w)?, signed_h.unsigned_abs() as usize);
    let count = dimensions(w, h)?;
    if c.u16()? != 1 {
        return Err("invalid BMP planes".into());
    }
    let depth = c.u16()?;
    if !matches!(depth, 1 | 4 | 8 | 16 | 24 | 32) || c.u32()? != 0 {
        return Err("unsupported compressed BMP or bit depth".into());
    }
    c.skip(12)?;
    let used = c.u32()? as usize;
    let header_end = 14usize.checked_add(dib).ok_or("BMP header overflow")?;
    if header_end > offset || offset > bytes.len() {
        return Err("invalid BMP pixel offset".into());
    }
    let mut palette = Vec::new();
    if depth <= 8 {
        let n = if used == 0 { 1 << depth } else { used };
        let mut p = Cur::new(&bytes[header_end..offset]);
        for _ in 0..n {
            palette.push(color(&mut p, 32, false)?);
        }
    }
    let stride = (w * depth as usize).div_ceil(32) * 4;
    let rows = bytes
        .get(offset..offset + stride * h)
        .ok_or("truncated BMP scanlines")?;
    let mut pixels = Vec::with_capacity(4 * count);
    for y in 0..h {
        let line = if signed_h < 0 { y } else { h - y - 1 };
        let row = &rows[line * stride..(line + 1) * stride];
        let mut px = Cur::new(row);
        for x in 0..w {
            let v = if depth <= 8 {
                let bit = x * depth as usize;
                let i =
                    (row[bit / 8] >> (8 - depth as usize - bit % 8)) & ((1u16 << depth) - 1) as u8;
                *palette.get(i as usize).ok_or("invalid BMP palette index")?
            } else {
                color(&mut px, depth as u8, false)?
            };
            pixels.extend(v);
        }
    }
    Ok(rgba(w, h, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tga_rle_preserves_alpha_and_origin() {
        let mut b = vec![0, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 32, 8];
        b.extend([129, 0, 0, 255, 127, 129, 255, 0, 0, 63]);
        assert_eq!(
            tga(&b).unwrap().levels[0],
            [0, 0, 255, 63, 0, 0, 255, 63, 255, 0, 0, 127, 255, 0, 0, 127]
        );
    }
    #[test]
    fn bmp_padding_and_bottom_up_rows() {
        let mut b = vec![0; 54];
        b[0..2].copy_from_slice(b"BM");
        b[10] = 54;
        b[14] = 40;
        b[18] = 1;
        b[22] = 2;
        b[26] = 1;
        b[28] = 24;
        b.extend([0, 0, 255, 0, 255, 0, 0, 0]);
        assert_eq!(bmp(&b).unwrap().levels[0], [0, 0, 255, 255, 255, 0, 0, 255]);
    }
}

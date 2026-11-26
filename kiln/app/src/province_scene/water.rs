//! Kiln's water shader drifts two samples of a tiled tangent-space normal. TES3 supplies
//! an animated colour surface. Use the relief in its first frame under those reflections.

use crate::world::{mip_chain, TexData};
use glam::Vec3;
use kiln_formats::{dds::Format, exterior::Image};

pub(super) const SURFACE: &str = r"textures\water\water00.dds";

fn luminance565(c: u16) -> f32 {
    let r = (c >> 11) as f32 / 31.;
    let g = ((c >> 5) & 63) as f32 / 63.;
    let b = (c & 31) as f32 / 31.;
    r * 0.2126 + g * 0.7152 + b * 0.0722
}

fn surface_height(frame: &Image) -> Option<Vec<f32>> {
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

pub(super) fn normal(frame: Option<&Image>) -> TexData {
    let (width, height, heights) =
        match frame.and_then(|f| Some((f.width as usize, f.height as usize, surface_height(f)?))) {
            Some(source) => source,
            None => {
                // Tamriel DefaultWater has no surface texture. Integer wavevectors tile exactly.
                let side = 64;
                let tile = (0..side * side)
                    .map(|i| {
                        let phase = std::f32::consts::TAU / side as f32;
                        let (x, y) = ((i % side) as f32 * phase, (i / side) as f32 * phase);
                        (2. * x + 3. * y).sin() * 0.09
                            + (5. * x - y).sin() * 0.04
                            + (3. * x - 8. * y).sin() * 0.02
                    })
                    .collect();
                (side, side, tile)
            }
        };
    let at = |x: usize, y: usize| heights[(y % height) * width + x % width];
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let dx = at(x + 1, y) - at(x + width - 1, y);
            let dy = at(x, y + 1) - at(x, y + height - 1);
            let n = Vec3::new(-dx * 3., -dy * 3., 1.).normalize();
            rgba.extend(n.to_array().map(|c| ((c * 0.5 + 0.5) * 255.).round() as u8));
            rgba.push(255);
        }
    }
    let mut levels = vec![rgba];
    mip_chain(&mut levels, width as u32, height as u32);
    TexData {
        format: Format::Rgba8,
        width: width as u32,
        height: height as u32,
        levels,
    }
}

//! Kiln's water shader drifts two samples of a tiled tangent-space normal. TES3 supplies
//! an animated colour surface. Use the relief in its first frame under those reflections.

use crate::world::{mip_chain, TexData};
use glam::Vec3;
use kiln_formats::{dds::Format, exterior::Image};

pub(super) fn normal(frame: Option<&Image>) -> TexData {
    let (width, height, heights) = match frame.and_then(|f| {
        Some((
            f.width as usize,
            f.height as usize,
            kiln_formats::tes3::water_heights(f)?,
        ))
    }) {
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

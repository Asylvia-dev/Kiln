//! Cache native grayscale glyph runs when a spellmaker selection changes.
use super::Rect;
use super::notice::{raster, WIDTH};

pub struct TextLine(Vec<Rect>);

impl TextLine {
    pub fn new(left: f32, top: f32, size: f32, rgb: [f32; 3], text: &str) -> Self {
        let mut out = Vec::new();
        if let Some(pixels) = raster(&text.encode_utf16().collect::<Vec<_>>()) {
            for (y, row) in pixels.chunks_exact(WIDTH).enumerate() {
                let coverage = |p: u32| ((p & 255) + 8) / 17;
                let mut x = 0;
                while x < WIDTH {
                    let start = x;
                    let level = coverage(row[x]);
                    x += 1;
                    while x < WIDTH && coverage(row[x]) == level { x += 1; }
                    if level > 0 {
                        out.push(Rect { x0: left + start as f32 * size, x1: left + x as f32 * size,
                            y0: top + y as f32 * size, y1: top + (y + 1) as f32 * size,
                            rgba: [rgb[0], rgb[1], rgb[2], level as f32 / 15.] });
                    }
                }
            }
        }
        Self(out)
    }

    pub fn append(&self, out: &mut Vec<Rect>, x: f32, y: f32, s: f32) {
        out.extend(self.0.iter().map(|r| Rect {
            x0: x + r.x0 * s, x1: x + r.x1 * s, y0: y + r.y0 * s, y1: y + r.y1 * s, rgba: r.rgba
        }));
    }
}

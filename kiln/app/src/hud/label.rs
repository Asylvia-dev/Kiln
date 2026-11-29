//! A line of HUD text rasterised once at the size it is drawn, so it stays sharp at any window
//! size. Windows lays the line out; runs of equal coverage become rectangles for the HUD pass.
use super::notice::raster_sized;
use super::vector::{cover, flatten};
use super::Rect;
use kiln_formats::swf::{Font, Matrix};

/// A condensed sans that ships with Windows 10 and 11, the nearest stock face to Skyrim's.
const FACE: &str = "Bahnschrift Condensed";
const LIGHT: [f32; 3] = [0.93, 0.91, 0.86];

pub(super) struct Label {
    runs: Vec<Rect>,
    /// The inked width and the line's height, in pixels.
    pub w: f32,
    pub h: f32,
}

impl Label {
    /// Drawn by Windows in a stock face, for when the install's font can't be read.
    pub fn new(text: &str, px: f32, weight: i32) -> Label {
        let px = px.round().clamp(9.0, 96.0) as i32;
        let (width, height) = (1024usize, px as usize * 3 / 2 + 4);
        let text: Vec<u16> = text.chars().take(96).collect::<String>().encode_utf16().collect();
        let levels: Vec<u8> = raster_sized(&text, FACE, px, weight, width, height).unwrap_or_default().iter().map(|p| (((p & 255) + 8) / 17) as u8).collect();
        Label::from_levels(&levels, width, height)
    }

    /// Drawn from the glyph outlines of the install's own font, `px` pixels to the em.
    pub fn from_font(font: &Font, text: &str, px: f32) -> Label {
        let px = px.clamp(6.0, 160.0);
        let advance = |c: char| font.glyph(c).map_or(0.3, |g| g.advance);
        let height = ((font.ascent + font.descent) * px).ceil().max(1.0) as usize + 2;
        let width = (text.chars().take(96).map(advance).sum::<f32>() * px).ceil() as usize + 4;
        let (mut ink, mut segments, mut pen) = (vec![0.0f32; width * height], Vec::new(), 1.0);
        for c in text.chars().take(96) {
            if let Some(g) = font.glyph(c) {
                segments.clear();
                flatten(&g.edges, &Matrix { a: px, b: 0.0, c: 0.0, d: px, tx: pen, ty: 1.0 + font.ascent * px }, &mut segments);
                cover(&segments, width, height, |x, y, c| { let v = &mut ink[y * width + x]; *v = (*v + c).min(1.0); });
            }
            pen += advance(c) * px;
        }
        let levels: Vec<u8> = ink.iter().map(|v| (v * 15.0 + 0.5) as u8).collect();
        Label::from_levels(&levels, width, height)
    }

    /// Runs of equal coverage (0..=15) become rectangles, measured from the inked left edge.
    fn from_levels(levels: &[u8], width: usize, height: usize) -> Label {
        let mut runs = Vec::new();
        let (mut lo, mut hi) = (f32::MAX, 0.0f32);
        for (y, row) in levels.chunks_exact(width.max(1)).enumerate() {
            let mut x = 0;
            while x < width {
                let (start, l) = (x, row[x]);
                x += 1;
                while x < width && row[x] == l { x += 1; }
                if l > 0 {
                    (lo, hi) = (lo.min(start as f32), hi.max(x as f32));
                    runs.push(Rect { x0: start as f32, x1: x as f32, y0: y as f32, y1: (y + 1) as f32, rgba: [LIGHT[0], LIGHT[1], LIGHT[2], f32::from(l) / 15.0] });
                }
            }
        }
        if runs.is_empty() { lo = 0.0; }
        for r in &mut runs { r.x0 -= lo; r.x1 -= lo; }
        Label { runs, w: (hi - lo).max(0.0), h: height as f32 }
    }

    /// Drawn with its inked left edge at `x` and its line box's top at `y`, on whole pixels, over
    /// a soft shadow that keeps it readable on snow and sky.
    pub fn append(&self, out: &mut Vec<Rect>, x: f32, y: f32, alpha: f32) {
        if alpha <= 0.01 { return; }
        let (x, y) = (x.round(), y.round());
        let d = (self.h / 22.0).round().max(1.0);
        for (dx, dy, tint, a) in [(d, d, 0.0, 0.55 * alpha), (0.0, 0.0, 1.0, alpha)] {
            out.extend(self.runs.iter().map(|r| Rect {
                x0: x + r.x0 + dx, x1: x + r.x1 + dx, y0: y + r.y0 + dy, y1: y + r.y1 + dy,
                rgba: [r.rgba[0] * tint, r.rgba[1] * tint, r.rgba[2] * tint, r.rgba[3] * a],
            }));
        }
    }

    pub fn centred(&self, out: &mut Vec<Rect>, cx: f32, y: f32, alpha: f32) {
        self.append(out, cx - self.w * 0.5, y, alpha);
    }
}

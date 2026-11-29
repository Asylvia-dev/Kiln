//! Rasterize a line with Windows' Unicode text layout when the message changes.
//! Horizontal runs of matching coverage then use the HUD's existing rectangle pass.
use super::Rect;

pub(super) const WIDTH: usize = 768;
const HEIGHT: usize = 32;

#[derive(Default)]
pub(super) struct Notice {
    runs: Vec<Rect>,
    width: f32,
    remaining: f32,
}

impl Notice {
    pub fn show(&mut self, text: &str) {
        self.runs.clear();
        self.width = 0.0;
        self.remaining = 2.8;
        // UTF-16 is also the native representation expected by DrawTextW. Keep a
        // bounded prefix; GDI ellipsizes it to the actual width in pixels.
        let line: String = text.chars().take(WIDTH).collect();
        let text: Vec<u16> = line.encode_utf16().collect();
        let Some(pixels) = raster(&text) else {
            eprintln!("kiln: Windows could not draw the HUD notice");
            return;
        };
        let alpha = |pixel: u32| ((pixel & 255) + 8) / 17;
        for (y, row) in pixels.chunks_exact(WIDTH).enumerate() {
            let mut x = 0;
            while x < row.len() {
                let start = x;
                let level = alpha(row[x]);
                x += 1;
                while x < row.len() && alpha(row[x]) == level { x += 1; }
                if level > 0 {
                    self.width = self.width.max(x as f32);
                    self.runs.push(Rect { x0: start as f32, x1: x as f32, y0: y as f32, y1: (y + 1) as f32,
                        rgba: [0.93, 0.91, 0.86, level as f32 / 15.0] });
                }
            }
        }
    }

    pub fn advance(&mut self, dt: f32) {
        self.remaining = (self.remaining - dt).max(0.0);
    }

    pub fn showing(&self) -> bool {
        self.remaining > 0.0 && !self.runs.is_empty()
    }

    /// Drawn in the top-left of the centred 16:9 area that starts `x0` pixels in and is `w` wide.
    pub fn append(&self, out: &mut Vec<Rect>, x0: f32, w: f32, h: f32) {
        if self.remaining == 0.0 || self.runs.is_empty() || w <= 0.0 || h <= 0.0 { return; }
        let scale = (h / 1080.0).max(0.8).min(w * 0.90 / (self.width + 16.0));
        let (left, top) = ((x0 + w * 0.042).round(), (h * super::pieces::NOTICE_TOP).round());
        let fade = (self.remaining / 0.35).min(1.0);
        out.push(Rect { x0: left - 8.0 * scale, y0: top, x1: left + (self.width + 8.0) * scale,
            y1: top + HEIGHT as f32 * scale, rgba: [0.014, 0.013, 0.012, fade * 0.64] });
        out.extend(self.runs.iter().map(|r| Rect {
            x0: left + r.x0 * scale, x1: left + r.x1 * scale,
            y0: top + r.y0 * scale, y1: top + r.y1 * scale,
            rgba: [r.rgba[0], r.rgba[1], r.rgba[2], r.rgba[3] * fade],
        }));
    }
}

// BITMAPINFOHEADER for a top-down, 32-bit BI_RGB bitmap. This format has no colour table.
#[repr(C)]
#[derive(Default)]
struct BitmapInfo {
    size: u32, width: i32, height: i32, planes: u16, bits_per_pixel: u16,
    compression: u32, bytes: u32, x_per_m: i32, y_per_m: i32, colours: u32, important: u32,
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: isize) -> isize;
    fn DeleteDC(hdc: isize) -> i32;
    fn CreateDIBSection(hdc: isize, info: *const BitmapInfo, usage: u32, bits: *mut *mut u32, section: isize, offset: u32) -> isize;
    fn CreateFontW(height: i32, width: i32, escapement: i32, orientation: i32, weight: i32,
        italic: u32, underline: u32, strikeout: u32, charset: u32, output: u32, clip: u32,
        quality: u32, family: u32, face: *const u16) -> isize;
    fn SelectObject(dc: isize, object: isize) -> isize;
    fn DeleteObject(object: isize) -> i32;
    fn SetTextColor(dc: isize, rgb: u32) -> u32;
    fn SetBkColor(dc: isize, rgb: u32) -> u32;
    fn GdiFlush() -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn DrawTextW(dc: isize, text: *const u16, count: i32, rect: *mut [i32; 4], format: u32) -> i32;
}

pub(super) fn raster(text: &[u16]) -> Option<Vec<u32>> {
    raster_sized(text, "Segoe UI", 24, 500, WIDTH, HEIGHT)
}

/// One left-aligned, vertically centred line in `face` at `px` pixels, as `width` × `height`
/// coverage. Windows substitutes another face without saying so when `face` is not installed.
pub(super) fn raster_sized(text: &[u16], face: &str, px: i32, weight: i32, width: usize, height: usize) -> Option<Vec<u32>> {
    let bitmap = BitmapInfo { size: std::mem::size_of::<BitmapInfo>() as u32, width: width as i32,
        height: -(height as i32), planes: 1, bits_per_pixel: 32, ..Default::default() };
    let face: Vec<_> = face.encode_utf16().chain([0]).collect();
    let mut bits = std::ptr::null_mut();
    let mut bounds = [0, 0, width as i32, height as i32];
    // SAFETY: the DC and both selected objects belong to this thread. The bitmap
    // has width × height DWORDs, retained through the flush and copy. GDI objects
    // are restored and released even if creating or drawing the line fails.
    unsafe {
        let dc = CreateCompatibleDC(0);
        if dc == 0 { return None; }
        let dib = CreateDIBSection(dc, &bitmap, 0, &mut bits, 0, 0);
        let font = CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr());
        let mut pixels = None;
        if dib != 0 && !bits.is_null() && font != 0 {
            let old_dib = SelectObject(dc, dib);
            let old_font = SelectObject(dc, font);
            if old_dib != 0 && old_font != 0 {
                bits.write_bytes(0, width * height);
                SetTextColor(dc, 0x00ff_ffff);
                SetBkColor(dc, 0);
                // DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS.
                if DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut bounds, 0x8824) != 0 && GdiFlush() != 0 {
                    pixels = Some(std::slice::from_raw_parts(bits, width * height).to_vec());
                }
            }
            if old_font != 0 { SelectObject(dc, old_font); }
            if old_dib != 0 { SelectObject(dc, old_dib); }
        }
        if font != 0 { DeleteObject(font); }
        if dib != 0 { DeleteObject(dib); }
        DeleteDC(dc);
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_is_visible_without_a_fight_and_expires() {
        let mut notice = Notice::default();
        let mut rects = Vec::new();
        notice.show("Taken: Sweetroll");
        notice.append(&mut rects, 0.0, 1280.0, 720.0);
        assert!(rects.len() > 24, "expected a background and readable glyph runs");
        let first_alpha = rects[0].rgba[3];
        assert!(rects.iter().all(|r| r.x0 >= 0.0 && r.x1 <= 1280.0 && r.y0 >= 0.0 && r.y1 <= 720.0));
        notice.advance(2.6);
        rects.clear();
        notice.append(&mut rects, 0.0, 1280.0, 720.0);
        assert!(rects[0].rgba[3] < first_alpha);
        notice.advance(0.3);
        rects.clear();
        notice.append(&mut rects, 0.0, 1280.0, 720.0);
        assert!(rects.is_empty());
    }
}

//! Cache native grayscale glyph runs when a spellmaker selection changes.
use super::Rect;
const WIDTH: usize = 768;
const HEIGHT: usize = 32;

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

fn raster(text: &[u16]) -> Option<Vec<u32>> {
    let bitmap = BitmapInfo { size: std::mem::size_of::<BitmapInfo>() as u32, width: WIDTH as i32,
        height: -(HEIGHT as i32), planes: 1, bits_per_pixel: 32, ..Default::default() };
    let face: Vec<_> = "Segoe UI\0".encode_utf16().collect();
    let mut bits = std::ptr::null_mut();
    let mut bounds = [0, 0, WIDTH as i32, HEIGHT as i32];
    // SAFETY: the DC and both selected objects belong to this thread. The bitmap
    // has WIDTH × HEIGHT DWORDs, retained through the flush and copy. GDI objects
    // are restored and released even if creating or drawing the line fails.
    unsafe {
        let dc = CreateCompatibleDC(0);
        if dc == 0 { return None; }
        let dib = CreateDIBSection(dc, &bitmap, 0, &mut bits, 0, 0);
        let font = CreateFontW(-24, 0, 0, 0, 500, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr());
        let mut pixels = None;
        if dib != 0 && !bits.is_null() && font != 0 {
            let old_dib = SelectObject(dc, dib);
            let old_font = SelectObject(dc, font);
            if old_dib != 0 && old_font != 0 {
                bits.write_bytes(0, WIDTH * HEIGHT);
                SetTextColor(dc, 0x00ff_ffff);
                SetBkColor(dc, 0);
                // DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS.
                if DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut bounds, 0x8824) != 0 && GdiFlush() != 0 {
                    pixels = Some(std::slice::from_raw_parts(bits, WIDTH * HEIGHT).to_vec());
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

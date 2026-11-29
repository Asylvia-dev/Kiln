//! Reads the drawings in a Flash movie (SWF): vector shapes with their fills, the sprites that
//! place them, small bitmaps, fonts and text fields. Skyrim's interface is made of these
//! (`interface\hudmenu.swf`, `interface\fonts_en.swf`). No script in the movie is run, and
//! outlines (line styles) are counted but not kept, because the HUD's art has none.
//!
//! Lengths are in pixels at the movie's own stage size (the file stores twentieths of a pixel).
//! Format: Adobe's "SWF File Format Specification", version 19.

use std::collections::{BTreeMap, HashMap};

#[derive(Debug)]
pub struct SwfError(pub String);
impl std::fmt::Display for SwfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "swf: {}", self.0) }
}
impl std::error::Error for SwfError {}
type R<T> = Result<T, SwfError>;
fn bad<T>(what: impl Into<String>) -> R<T> { Err(SwfError(what.into())) }

/// The largest movie Kiln will inflate. Skyrim's largest interface movie is under 8 MiB.
const MOST_BYTES: usize = 64 << 20;

/// `x' = a·x + c·y + tx`, `y' = b·x + d·y + ty`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix { pub a: f32, pub b: f32, pub c: f32, pub d: f32, pub tx: f32, pub ty: f32 }

impl Matrix {
    pub const IDENTITY: Matrix = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };
    pub fn apply(&self, p: [f32; 2]) -> [f32; 2] {
        [self.a * p[0] + self.c * p[1] + self.tx, self.b * p[0] + self.d * p[1] + self.ty]
    }
    /// The matrix that applies `inner` first and then `self`.
    pub fn then(&self, inner: &Matrix) -> Matrix {
        Matrix {
            a: self.a * inner.a + self.c * inner.b, b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d, d: self.b * inner.c + self.d * inner.d,
            tx: self.a * inner.tx + self.c * inner.ty + self.tx, ty: self.b * inner.tx + self.d * inner.ty + self.ty,
        }
    }
    pub fn inverse(&self) -> Option<Matrix> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 { return None; }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Matrix { a, b, c, d, tx: -(a * self.tx + c * self.ty), ty: -(b * self.tx + d * self.ty) })
    }
}

/// One side of a filled region: a straight line, or a quadratic curve through `control`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge { pub from: [f32; 2], pub control: Option<[f32; 2]>, pub to: [f32; 2] }

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Solid([u8; 4]),
    /// Stops are a position 0..=255 along the gradient and a colour. `matrix` maps the gradient's
    /// own square (-819.2..819.2 pixels either way) into the shape.
    Gradient { radial: bool, matrix: Matrix, stops: Vec<(u8, [u8; 4])> },
    /// `matrix` maps the bitmap's pixels into the shape.
    Bitmap { id: u16, matrix: Matrix, repeat: bool, smooth: bool },
}

/// Everything painted with one fill. A point is inside when a ray from it crosses `edges` an odd
/// number of times, which is how the format's two-sided edges resolve.
#[derive(Clone, Debug, PartialEq)]
pub struct Region { pub fill: Fill, pub edges: Vec<Edge> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// x0, y0, x1, y1.
    pub bounds: [f32; 4],
    /// In painting order.
    pub regions: Vec<Region>,
    /// Edges that carried an outline, which is not drawn.
    pub outlined_edges: usize,
}

/// Straight-alpha RGBA rows, top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap { pub width: usize, pub height: usize, pub rgba: Vec<u8> }

#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub code: u16,
    /// How far the pen moves after it, in ems.
    pub advance: f32,
    /// The outline in ems, y down, origin on the baseline.
    pub edges: Vec<Edge>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    /// Above and below the baseline, in ems. Zero when the font carries no layout.
    pub ascent: f32,
    pub descent: f32,
    pub glyphs: Vec<Glyph>,
}

impl Font {
    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        let code = u16::try_from(c as u32).ok()?;
        self.glyphs.iter().find(|g| g.code == code)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextField {
    pub bounds: [f32; 4],
    pub font: Option<u16>,
    /// The text's height in pixels.
    pub height: f32,
    pub colour: [u8; 4],
    /// 0 left, 1 right, 2 centre, 3 justified.
    pub align: u8,
}

/// What a placement changes about its depth.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub depth: u16,
    /// Alters what is already at this depth instead of replacing it.
    pub moves: bool,
    pub id: Option<u16>,
    pub matrix: Option<Matrix>,
    /// Multipliers and 0..255 offsets for red, green, blue and alpha.
    pub colour: Option<([f32; 4], [f32; 4])>,
    pub name: Option<String>,
    /// This object is a mask for every depth up to this one.
    pub clip_depth: Option<u16>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change { Place(Place), Remove(u16) }
pub type Frame = Vec<Change>;

#[derive(Clone, Debug, PartialEq)]
pub enum Character {
    Shape(Shape),
    Sprite(Vec<Frame>),
    Bitmap(Bitmap),
    Font(Font),
    Text(TextField),
    /// A character another movie supplies, by its exported name (a font, in the HUD).
    Import(String),
}

/// What sits at one depth of a sprite after some of its frames have run.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: u16,
    pub matrix: Matrix,
    pub colour: ([f32; 4], [f32; 4]),
    pub name: Option<String>,
    pub clip_depth: Option<u16>,
}

/// The objects on a timeline after frames `0..=upto`, by depth.
pub fn display(frames: &[Frame], upto: usize) -> BTreeMap<u16, Placed> {
    let mut list: BTreeMap<u16, Placed> = BTreeMap::new();
    for frame in frames.iter().take(upto.saturating_add(1)) {
        for change in frame {
            match change {
                Change::Remove(depth) => { list.remove(depth); }
                Change::Place(p) => {
                    let old = list.get(&p.depth).filter(|_| p.moves);
                    let Some(id) = p.id.or(old.map(|o| o.id)) else { continue };
                    let placed = Placed {
                        id,
                        matrix: p.matrix.or(old.map(|o| o.matrix)).unwrap_or(Matrix::IDENTITY),
                        colour: p.colour.or(old.map(|o| o.colour)).unwrap_or(([1.0; 4], [0.0; 4])),
                        name: p.name.clone().or(old.and_then(|o| o.name.clone())),
                        clip_depth: p.clip_depth.or(old.and_then(|o| o.clip_depth)),
                    };
                    list.insert(p.depth, placed);
                }
            }
        }
    }
    list
}

#[derive(Debug, Default)]
pub struct Movie {
    /// Width and height of the stage the art was drawn for.
    pub stage: [f32; 2],
    pub characters: HashMap<u16, Character>,
    pub root: Vec<Frame>,
    /// Tags this reader does not interpret (scripts, labels, filters and the like), by code.
    pub skipped: BTreeMap<u16, usize>,
}

impl Movie {
    pub fn sprite(&self, id: u16) -> Option<&[Frame]> {
        match self.characters.get(&id)? { Character::Sprite(frames) => Some(frames), _ => None }
    }

    /// The first object with this instance name anywhere in the movie: the sprite or root
    /// timeline that places it is searched frame by frame, in file order of character ids.
    pub fn named(&self, name: &str) -> Option<Placed> {
        let find = |frames: &[Frame]| (0..frames.len()).find_map(|f| display(frames, f).into_values().find(|p| p.name.as_deref() == Some(name)));
        find(&self.root).or_else(|| {
            let mut ids: Vec<&u16> = self.characters.keys().collect();
            ids.sort();
            ids.into_iter().find_map(|id| self.sprite(*id).and_then(find))
        })
    }

    pub fn font(&self, name: &str, bold: bool) -> Option<&Font> {
        self.characters.values().find_map(|c| match c {
            Character::Font(f) if f.name == name && f.bold == bold && !f.glyphs.is_empty() => Some(f),
            _ => None,
        })
    }
}

struct Reader<'a> { b: &'a [u8], p: usize, bit: u8 }

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self { Reader { b, p: 0, bit: 0 } }
    fn align(&mut self) { if self.bit != 0 { self.bit = 0; self.p += 1; } }
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        self.align();
        let end = self.p.checked_add(n).filter(|&e| e <= self.b.len());
        let Some(end) = end else { return bad(format!("needs {n} bytes at {}, has {}", self.p, self.b.len().saturating_sub(self.p))) };
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> { Ok(self.take(1)?[0]) }
    fn u16(&mut self) -> R<u16> { let s = self.take(2)?; Ok(u16::from_le_bytes([s[0], s[1]])) }
    fn i16(&mut self) -> R<i16> { Ok(self.u16()? as i16) }
    fn u32(&mut self) -> R<u32> { let s = self.take(4)?; Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]])) }
    fn ub(&mut self, n: u32) -> R<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let Some(&byte) = self.b.get(self.p) else { return bad("bit field runs past the end") };
            v = (v << 1) | u32::from((byte >> (7 - self.bit)) & 1);
            self.bit += 1;
            if self.bit == 8 { self.bit = 0; self.p += 1; }
        }
        Ok(v)
    }
    fn sb(&mut self, n: u32) -> R<i32> {
        if n == 0 { return Ok(0); }
        let v = self.ub(n)?;
        Ok(if n < 32 && v >> (n - 1) != 0 { v as i32 - (1i32 << n) } else { v as i32 })
    }
    fn string(&mut self) -> R<String> {
        self.align();
        let rest = self.b.get(self.p..).unwrap_or_default();
        let Some(len) = rest.iter().position(|&c| c == 0) else { return bad("unterminated string") };
        let s = String::from_utf8_lossy(&rest[..len]).into_owned();
        self.p += len + 1;
        Ok(s)
    }
    fn rect(&mut self) -> R<[f32; 4]> {
        self.align();
        let n = self.ub(5)?;
        let (x0, x1, y0, y1) = (self.sb(n)?, self.sb(n)?, self.sb(n)?, self.sb(n)?);
        self.align();
        Ok([x0 as f32 / 20.0, y0 as f32 / 20.0, x1 as f32 / 20.0, y1 as f32 / 20.0])
    }
    /// `unit` is what one translation step is worth: a twentieth of a pixel in a movie.
    fn matrix(&mut self) -> R<Matrix> {
        self.align();
        let mut m = Matrix::IDENTITY;
        if self.ub(1)? == 1 { let n = self.ub(5)?; m.a = self.sb(n)? as f32 / 65536.0; m.d = self.sb(n)? as f32 / 65536.0; }
        if self.ub(1)? == 1 { let n = self.ub(5)?; m.b = self.sb(n)? as f32 / 65536.0; m.c = self.sb(n)? as f32 / 65536.0; }
        let n = self.ub(5)?;
        m.tx = self.sb(n)? as f32 / 20.0;
        m.ty = self.sb(n)? as f32 / 20.0;
        self.align();
        Ok(m)
    }
    fn colour_transform(&mut self) -> R<([f32; 4], [f32; 4])> {
        self.align();
        let (add, mul, n) = (self.ub(1)? == 1, self.ub(1)? == 1, self.ub(4)?);
        let (mut m, mut a) = ([1.0f32; 4], [0.0f32; 4]);
        if mul { for v in &mut m { *v = self.sb(n)? as f32 / 256.0; } }
        if add { for v in &mut a { *v = self.sb(n)? as f32; } }
        self.align();
        Ok((m, a))
    }
    fn colour(&mut self, alpha: bool) -> R<[u8; 4]> {
        Ok([self.u8()?, self.u8()?, self.u8()?, if alpha { self.u8()? } else { 255 }])
    }
}

/// Shape tags by version: DefineShape, 2, 3 and 4.
fn shape_version(code: u16) -> Option<u8> {
    match code { 2 => Some(1), 22 => Some(2), 32 => Some(3), 83 => Some(4), _ => None }
}

fn fill_style(r: &mut Reader, version: u8) -> R<Fill> {
    let kind = r.u8()?;
    match kind {
        0x00 => Ok(Fill::Solid(r.colour(version >= 3)?)),
        0x10 | 0x12 | 0x13 => {
            let matrix = r.matrix()?;
            r.align();
            r.ub(4)?; // spread and interpolation modes: every HUD gradient pads in sRGB
            let count = r.ub(4)?;
            let mut stops = Vec::with_capacity(count as usize);
            for _ in 0..count { stops.push((r.u8()?, r.colour(version >= 3)?)); }
            if kind == 0x13 { r.i16()?; }
            Ok(Fill::Gradient { radial: kind != 0x10, matrix, stops })
        }
        0x40..=0x43 => {
            let id = r.u16()?;
            // Stored per twentieth of a pixel; kept as bitmap pixels to shape pixels.
            let m = r.matrix()?;
            let matrix = Matrix { a: m.a / 20.0, b: m.b / 20.0, c: m.c / 20.0, d: m.d / 20.0, ..m };
            Ok(Fill::Bitmap { id, matrix, repeat: kind & 1 == 0, smooth: kind < 0x42 })
        }
        other => bad(format!("fill style {other:#04x}")),
    }
}

fn fill_styles(r: &mut Reader, version: u8) -> R<Vec<Fill>> {
    let mut count = usize::from(r.u8()?);
    if count == 255 && version >= 2 { count = usize::from(r.u16()?); }
    (0..count).map(|_| fill_style(r, version)).collect()
}

/// Outlines are read past, never kept. Returns how many styles there were.
fn line_styles(r: &mut Reader, version: u8) -> R<usize> {
    let mut count = usize::from(r.u8()?);
    if count == 255 { count = usize::from(r.u16()?); }
    for _ in 0..count {
        r.u16()?;
        if version == 4 {
            r.align();
            r.ub(2)?;
            let join = r.ub(2)?;
            let has_fill = r.ub(1)? == 1;
            r.ub(11)?;
            r.align();
            if join == 2 { r.u16()?; }
            if has_fill { fill_style(r, version)?; } else { r.colour(true)?; }
        } else {
            r.colour(version >= 3)?;
        }
    }
    Ok(count)
}

/// The edge records of a shape or a glyph. `fills` is the fill table the indices refer to, which
/// a record may replace; each fill collects every edge that has it on either side. `scale` turns
/// stored steps into the caller's unit.
fn shape_records(r: &mut Reader, version: u8, mut fills: Vec<Fill>, glyph: bool, scale: f32) -> R<(Vec<Region>, usize)> {
    r.align();
    let (mut fill_bits, mut line_bits) = (r.ub(4)?, r.ub(4)?);
    let mut regions: Vec<Region> = fills.drain(..).map(|fill| Region { fill, edges: Vec::new() }).collect();
    if glyph { regions.push(Region { fill: Fill::Solid([255; 4]), edges: Vec::new() }); }
    // Indices in the records are 1-based into the table that began at `base`.
    let (mut base, mut fill0, mut fill1, mut line, mut outlined) = (0usize, 0usize, 0usize, 0u32, 0usize);
    let (mut x, mut y) = (0i32, 0i32);
    loop {
        if r.ub(1)? == 0 {
            let flags = r.ub(5)?;
            if flags == 0 { break; }
            if flags & 1 != 0 { let n = r.ub(5)?; x = r.sb(n)?; y = r.sb(n)?; }
            if flags & 2 != 0 { fill0 = r.ub(fill_bits)? as usize; }
            if flags & 4 != 0 { fill1 = r.ub(fill_bits)? as usize; }
            if flags & 8 != 0 { line = r.ub(line_bits)?; }
            if flags & 16 != 0 {
                if glyph { return bad("a glyph carries its own styles"); }
                r.align();
                base = regions.len();
                regions.extend(fill_styles(r, version)?.into_iter().map(|fill| Region { fill, edges: Vec::new() }));
                line_styles(r, version)?;
                r.align();
                (fill_bits, line_bits) = (r.ub(4)?, r.ub(4)?);
                (fill0, fill1, line) = (0, 0, 0);
            }
            continue;
        }
        let straight = r.ub(1)? == 1;
        let n = r.ub(4)? + 2;
        let from = [x as f32 * scale, y as f32 * scale];
        let control = if straight {
            if r.ub(1)? == 1 { x += r.sb(n)?; y += r.sb(n)?; } else if r.ub(1)? == 1 { y += r.sb(n)?; } else { x += r.sb(n)?; }
            None
        } else {
            x += r.sb(n)?;
            y += r.sb(n)?;
            let c = [x as f32 * scale, y as f32 * scale];
            x += r.sb(n)?;
            y += r.sb(n)?;
            Some(c)
        };
        let edge = Edge { from, control, to: [x as f32 * scale, y as f32 * scale] };
        if line != 0 { outlined += 1; }
        // A glyph is everything its contours enclose, whichever side they name.
        let sides = if glyph { [usize::from(fill0 != 0 || fill1 != 0), 0] } else { [fill0, fill1] };
        for side in sides {
            if side == 0 { continue; }
            let Some(region) = regions.get_mut(base + side - 1) else { return bad(format!("fill {side} of {} styles", regions.len() - base)) };
            region.edges.push(edge);
        }
    }
    r.align();
    regions.retain(|region| !region.edges.is_empty());
    Ok((regions, outlined))
}

fn shape(r: &mut Reader, version: u8) -> R<Shape> {
    let bounds = r.rect()?;
    if version == 4 { r.rect()?; r.u8()?; }
    let fills = fill_styles(r, version)?;
    line_styles(r, version)?;
    let (regions, outlined_edges) = shape_records(r, version, fills, false, 1.0 / 20.0)?;
    Ok(Shape { bounds, regions, outlined_edges })
}

fn place(r: &mut Reader, code: u16) -> R<Place> {
    let flags = r.u8()?;
    let more = if code == 70 { r.u8()? } else { 0 };
    let mut p = Place { depth: r.u16()?, moves: flags & 1 != 0, ..Default::default() };
    if code == 70 && (more & 8 != 0 || (more & 16 != 0 && flags & 2 != 0)) { r.string()?; }
    if flags & 2 != 0 { p.id = Some(r.u16()?); }
    if flags & 4 != 0 { p.matrix = Some(r.matrix()?); }
    if flags & 8 != 0 { p.colour = Some(r.colour_transform()?); }
    if flags & 16 != 0 { r.u16()?; }
    if flags & 32 != 0 { p.name = Some(r.string()?); }
    if flags & 64 != 0 { p.clip_depth = Some(r.u16()?); }
    // Filters, blend modes and clip actions follow; none changes where or what is placed.
    Ok(p)
}

fn bitmap(r: &mut Reader, alpha: bool, len: usize) -> R<Bitmap> {
    let start = r.p;
    let (format, width, height) = (r.u8()?, usize::from(r.u16()?), usize::from(r.u16()?));
    let colours = if format == 3 { usize::from(r.u8()?) + 1 } else { 0 };
    let packed = r.take(len.saturating_sub(r.p - start + 2))?;
    let pixel = if alpha { 4 } else { 3 };
    let row = match format { 3 => (width + 3) & !3, 5 => width * 4, other => return bad(format!("bitmap format {other}")) };
    let want = colours * pixel + row * height;
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, want).map_err(|_| SwfError("bitmap does not inflate to its size".into()))?;
    if raw.len() < want { return bad("bitmap is shorter than its size"); }
    // Stored colours carry their alpha already multiplied in. Kiln keeps straight alpha.
    let straight = |c: [u8; 4]| -> [u8; 4] {
        let a = u32::from(c[3]);
        if a == 0 || a == 255 { return if a == 0 { [0; 4] } else { c }; }
        [((u32::from(c[0]) * 255 + a / 2) / a).min(255) as u8, ((u32::from(c[1]) * 255 + a / 2) / a).min(255) as u8, ((u32::from(c[2]) * 255 + a / 2) / a).min(255) as u8, c[3]]
    };
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let c = if format == 3 {
                let i = usize::from(raw[colours * pixel + y * row + x]) * pixel;
                if i + pixel > colours * pixel { return bad("bitmap colour index past its table"); }
                [raw[i], raw[i + 1], raw[i + 2], if alpha { raw[i + 3] } else { 255 }]
            } else {
                let i = y * row + x * 4;
                [raw[i + 1], raw[i + 2], raw[i + 3], if alpha { raw[i] } else { 255 }]
            };
            rgba.extend_from_slice(&straight(c));
        }
    }
    Ok(Bitmap { width, height, rgba })
}

/// DefineFont2 and 3. Glyphs are stored on a 1024-unit em, twenty times finer in version 3.
fn font(r: &mut Reader, code: u16) -> R<Font> {
    let flags = r.u8()?;
    r.u8()?;
    let len = usize::from(r.u8()?);
    let name = String::from_utf8_lossy(r.take(len)?).trim_end_matches('\0').to_owned();
    let count = usize::from(r.u16()?);
    let (wide_offsets, wide_codes, layout) = (flags & 8 != 0, flags & 4 != 0 || code == 75, flags & 0x80 != 0);
    let em = if code == 75 { 1024.0 * 20.0 } else { 1024.0 };
    let table = r.p;
    let mut offsets = Vec::with_capacity(count + 1);
    for _ in 0..=count {
        if count == 0 { break; }
        offsets.push(if wide_offsets { r.u32()? as usize } else { usize::from(r.u16()?) });
    }
    let mut glyphs = Vec::with_capacity(count);
    for i in 0..count {
        let Some(at) = table.checked_add(offsets[i]).filter(|&at| at <= r.b.len()) else { return bad("glyph offset past the font") };
        let mut g = Reader { b: r.b, p: at, bit: 0 };
        let (regions, _) = shape_records(&mut g, 1, Vec::new(), true, 1.0 / em)?;
        glyphs.push(Glyph { code: 0, advance: 0.0, edges: regions.into_iter().flat_map(|region| region.edges).collect() });
    }
    if count > 0 {
        let Some(codes) = table.checked_add(offsets[count]).filter(|&at| at <= r.b.len()) else { return bad("code table past the font") };
        r.p = codes;
        r.bit = 0;
    }
    for g in &mut glyphs { g.code = if wide_codes { r.u16()? } else { u16::from(r.u8()?) }; }
    let (mut ascent, mut descent) = (0.0, 0.0);
    if layout {
        (ascent, descent) = (f32::from(r.i16()?) / em, f32::from(r.i16()?) / em);
        r.i16()?;
        for g in &mut glyphs { g.advance = f32::from(r.i16()?) / em; }
    }
    Ok(Font { name, bold: flags & 1 != 0, italic: flags & 2 != 0, ascent, descent, glyphs })
}

fn text_field(r: &mut Reader) -> R<TextField> {
    let bounds = r.rect()?;
    let (f1, f2) = (r.u8()?, r.u8()?);
    let (has_text, has_colour, has_max, has_font) = (f1 & 0x80 != 0, f1 & 4 != 0, f1 & 2 != 0, f1 & 1 != 0);
    let (has_class, has_layout) = (f2 & 0x80 != 0, f2 & 0x20 != 0);
    let mut t = TextField { bounds, font: None, height: 0.0, colour: [255; 4], align: 0 };
    if has_font { t.font = Some(r.u16()?); }
    if has_class { r.string()?; }
    if has_font || has_class { t.height = f32::from(r.u16()?) / 20.0; }
    if has_colour { t.colour = r.colour(true)?; }
    if has_max { r.u16()?; }
    if has_layout { t.align = r.u8()?; }
    let _ = has_text;
    Ok(t)
}

fn timeline(body: &[u8], mut at: usize, end: usize, depth: u8, movie: &mut Movie) -> R<Vec<Frame>> {
    if depth > 8 { return bad("sprites nested more than eight deep"); }
    let (mut frames, mut current) = (Vec::new(), Frame::new());
    while at < end {
        let mut r = Reader { b: &body[..end], p: at, bit: 0 };
        let head = r.u16()?;
        let (code, mut len) = (head >> 6, usize::from(head & 63));
        if len == 63 { len = r.u32()? as usize; }
        let start = r.p;
        let Some(next) = start.checked_add(len).filter(|&n| n <= end) else { return bad(format!("tag {code} of {len} bytes runs past its container")) };
        let mut r = Reader { b: &body[..next], p: start, bit: 0 };
        let named = |what: &str, e: SwfError| SwfError(format!("{what}: {}", e.0));
        match code {
            0 => break,
            1 => frames.push(std::mem::take(&mut current)),
            2 | 22 | 32 | 83 => {
                let id = r.u16()?;
                let s = shape(&mut r, shape_version(code).unwrap()).map_err(|e| named(&format!("shape {id}"), e))?;
                movie.characters.insert(id, Character::Shape(s));
            }
            39 => {
                let id = r.u16()?;
                r.u16()?;
                let inner = timeline(body, r.p, next, depth + 1, movie).map_err(|e| named(&format!("sprite {id}"), e))?;
                movie.characters.insert(id, Character::Sprite(inner));
            }
            20 | 36 => {
                let id = r.u16()?;
                let b = bitmap(&mut r, code == 36, len).map_err(|e| named(&format!("bitmap {id}"), e))?;
                movie.characters.insert(id, Character::Bitmap(b));
            }
            48 | 75 => {
                let id = r.u16()?;
                let f = font(&mut r, code).map_err(|e| named(&format!("font {id}"), e))?;
                movie.characters.insert(id, Character::Font(f));
            }
            37 => {
                let id = r.u16()?;
                let t = text_field(&mut r).map_err(|e| named(&format!("text field {id}"), e))?;
                movie.characters.insert(id, Character::Text(t));
            }
            57 | 71 => {
                r.string()?;
                if code == 71 { r.u16()?; }
                for _ in 0..r.u16()? {
                    let id = r.u16()?;
                    movie.characters.insert(id, Character::Import(r.string()?));
                }
            }
            26 | 70 => current.push(Change::Place(place(&mut r, code).map_err(|e| named("placement", e))?)),
            28 => current.push(Change::Remove(r.u16()?)),
            5 => { r.u16()?; current.push(Change::Remove(r.u16()?)); }
            other => *movie.skipped.entry(other).or_default() += 1,
        }
        at = next;
    }
    // A timeline that never shows a frame still has the one it was building.
    if !current.is_empty() || frames.is_empty() { frames.push(current); }
    Ok(frames)
}

/// Reads a whole movie. `FWS` is stored as it is and `CWS` deflated; `ZWS` (LZMA) is refused.
pub fn read(bytes: &[u8]) -> R<Movie> {
    if bytes.len() < 8 { return bad("shorter than a header"); }
    let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if declared > MOST_BYTES { return bad(format!("declares {declared} bytes, more than Kiln reads")); }
    let inflated;
    let body: &[u8] = match &bytes[..3] {
        b"FWS" => &bytes[8..],
        b"CWS" => {
            inflated = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bytes[8..], declared).map_err(|_| SwfError("does not inflate to its declared size".into()))?;
            &inflated
        }
        b"ZWS" => return bad("LZMA-compressed movies are not read"),
        _ => return bad("not a Flash movie"),
    };
    let mut r = Reader::new(body);
    let stage = r.rect()?;
    r.take(4)?;
    let mut movie = Movie { stage: [stage[2] - stage[0], stage[3] - stage[1]], ..Default::default() };
    movie.root = timeline(body, r.p, body.len(), 0, &mut movie)?;
    Ok(movie)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Packs bit fields the way the format does, most significant bit first.
    #[derive(Default)]
    struct Bits { out: Vec<u8>, used: u8 }
    impl Bits {
        fn put(&mut self, n: u32, v: i32) {
            for i in (0..n).rev() {
                if self.used == 0 { self.out.push(0); }
                if (v >> i) & 1 != 0 { *self.out.last_mut().unwrap() |= 1 << (7 - self.used); }
                self.used = (self.used + 1) % 8;
            }
        }
        fn done(mut self) -> Vec<u8> { self.used = 0; std::mem::take(&mut self.out) }
    }

    fn tag(code: u16, body: &[u8]) -> Vec<u8> {
        let mut t = ((code << 6) | 63).to_le_bytes().to_vec();
        t.extend((body.len() as u32).to_le_bytes());
        t.extend(body);
        t
    }

    /// A 100×50 movie whose one shape is a red 40×20 rectangle, placed in a sprite named "box".
    fn tiny_movie() -> Vec<u8> {
        let rect = |x1: i32, y1: i32| { let mut b = Bits::default(); b.put(5, 12); for v in [0, x1, 0, y1] { b.put(12, v); } b.done() };
        let mut shape = 7u16.to_le_bytes().to_vec();
        shape.extend(rect(800, 400));
        shape.extend([1, 0x00, 255, 0, 0, 0]); // one solid fill, red; no line styles
        let mut b = Bits::default();
        b.put(4, 1); b.put(4, 0);              // one fill bit, no line bits
        b.put(1, 0); b.put(5, 0b00101); b.put(5, 1); b.put(1, 0); b.put(1, 0); b.put(1, 1); // move to 0,0 and set fill 1
        for (general, vertical, dx, dy) in [(0, 0, 800, 0), (0, 1, 0, 400), (0, 0, -800, 0), (0, 1, 0, -400)] {
            b.put(1, 1); b.put(1, 1); b.put(4, 9); b.put(1, general); b.put(1, vertical);
            b.put(11, if vertical == 1 { dy } else { dx });
        }
        b.put(1, 0); b.put(5, 0);
        shape.extend(b.done());
        let mut place = vec![0x26, 3, 0]; // has matrix, has character, has name; depth 3
        place.extend(7u16.to_le_bytes());
        let mut m = Bits::default();
        m.put(1, 0); m.put(1, 0); m.put(5, 10); m.put(10, 200); m.put(10, 100); // translate by 10, 5 pixels
        place.extend(m.done());
        place.extend(b"box\0");
        let mut sprite = 9u16.to_le_bytes().to_vec();
        sprite.extend(1u16.to_le_bytes());
        sprite.extend(tag(26, &place));
        sprite.extend(tag(1, &[]));
        sprite.extend(tag(0, &[]));
        let mut body = rect(2000, 1000);
        body.extend([0, 30, 1, 0]);
        body.extend(tag(2, &shape));
        body.extend(tag(39, &sprite));
        body.extend(tag(12, &[0]));
        body.extend(tag(0, &[]));
        let mut file = b"FWS\x0f".to_vec();
        file.extend(((body.len() + 8) as u32).to_le_bytes());
        file.extend(body);
        file
    }

    #[test]
    fn a_movie_gives_its_stage_shape_and_named_placement() {
        let movie = read(&tiny_movie()).unwrap();
        assert_eq!(movie.stage, [100.0, 50.0]);
        let Some(Character::Shape(shape)) = movie.characters.get(&7) else { panic!("no shape") };
        assert_eq!(shape.bounds, [0.0, 0.0, 40.0, 20.0]);
        assert_eq!(shape.regions.len(), 1);
        assert_eq!(shape.regions[0].fill, Fill::Solid([255, 0, 0, 255]));
        let corners: Vec<[f32; 2]> = shape.regions[0].edges.iter().map(|e| e.to).collect();
        assert_eq!(corners, [[40.0, 0.0], [40.0, 20.0], [0.0, 20.0], [0.0, 0.0]]);
        let placed = movie.named("box").expect("named placement");
        assert_eq!((placed.id, placed.matrix.tx, placed.matrix.ty), (7, 10.0, 5.0));
        assert_eq!(movie.skipped.get(&12), Some(&1), "the script tag is counted, not run");
    }

    #[test]
    fn a_later_frame_moves_and_removes_what_an_earlier_one_placed() {
        let at = |x: f32| Some(Matrix { tx: x, ..Matrix::IDENTITY });
        let frames = vec![
            vec![Change::Place(Place { depth: 1, id: Some(5), matrix: at(1.0), name: Some("a".into()), ..Default::default() })],
            vec![Change::Place(Place { depth: 1, moves: true, matrix: at(9.0), ..Default::default() })],
            vec![Change::Remove(1)],
        ];
        assert_eq!(display(&frames, 0)[&1].matrix.tx, 1.0);
        let moved = &display(&frames, 1)[&1];
        assert_eq!((moved.id, moved.matrix.tx, moved.name.as_deref()), (5, 9.0, Some("a")));
        assert!(display(&frames, 2).is_empty());
    }

    #[test]
    fn damaged_movies_are_refused_with_a_reason() {
        let good = tiny_movie();
        assert!(read(&good[..good.len() - 9]).is_err(), "a cut-off tag");
        assert!(read(b"ZWS\x0f\x10\0\0\0").unwrap_err().0.contains("LZMA"));
        assert!(read(b"PNG\x0f\x10\0\0\0").is_err());
        let mut huge = good.clone();
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read(&huge).is_err());
    }

    #[test]
    fn matrices_compose_and_invert() {
        let m = Matrix { a: 2.0, b: 0.0, c: 0.0, d: 3.0, tx: 5.0, ty: 7.0 };
        let p = m.apply([1.0, 1.0]);
        assert_eq!(p, [7.0, 10.0]);
        let back = m.inverse().unwrap().apply(p);
        assert!((back[0] - 1.0).abs() < 1e-5 && (back[1] - 1.0).abs() < 1e-5);
        let shifted = Matrix { tx: 1.0, ..Matrix::IDENTITY };
        assert_eq!(m.then(&shifted).apply([0.0, 0.0]), [7.0, 7.0]);
    }
}

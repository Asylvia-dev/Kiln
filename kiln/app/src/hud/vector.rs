//! Paints a Flash movie's vector art into pixels: filled regions with solid, gradient and bitmap
//! fills, sprites with their placements, colour changes and masks. Colours are blended in the
//! movie's own stored (sRGB) values, as Flash blends them.
use kiln_formats::swf::{self, display, Character, Edge, Fill, Matrix, Movie, Placed};
use std::collections::BTreeMap;

/// Multipliers and 0..255 offsets for red, green, blue and alpha.
pub type Tint = ([f32; 4], [f32; 4]);
pub const PLAIN: Tint = ([1.0; 4], [0.0; 4]);

/// `inner` applied first, then `outer`.
fn tint_then(outer: &Tint, inner: &Tint) -> Tint {
    let (mut m, mut a) = ([0.0; 4], [0.0; 4]);
    for i in 0..4 {
        m[i] = inner.0[i] * outer.0[i];
        a[i] = inner.1[i] * outer.0[i] + outer.1[i];
    }
    (m, a)
}

fn tinted(t: &Tint, c: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| (c[i] * t.0[i] + t.1[i] / 255.0).clamp(0.0, 1.0))
}

/// Pixels with their alpha multiplied in, rows top to bottom.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    px: Vec<[f32; 4]>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![[0.0; 4]; w * h] }
    }

    /// Lays a straight-alpha colour over one pixel, `cover` of which it fills.
    fn blend(&mut self, x: usize, y: usize, c: [f32; 4], cover: f32) {
        let a = c[3] * cover;
        let d = &mut self.px[y * self.w + x];
        for i in 0..3 { d[i] = c[i] * a + d[i] * (1.0 - a); }
        d[3] = a + d[3] * (1.0 - a);
    }

    /// Lays `top` over this canvas, showing it only where `mask` is opaque.
    fn over(&mut self, top: &Canvas, mask: Option<&Canvas>) {
        for (i, d) in self.px.iter_mut().enumerate() {
            let k = mask.map_or(1.0, |m| m.px[i][3]);
            let s = top.px[i].map(|v| v * k);
            for c in 0..4 { d[c] = s[c] + d[c] * (1.0 - s[3]); }
        }
    }

    pub fn alpha(&self, x: usize, y: usize) -> f32 {
        self.px[y * self.w + x][3]
    }

    /// Straight-alpha bytes, as textures and captures hold them.
    pub fn rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let a = p[3];
            for c in 0..3 { out.push(if a > 1e-4 { ((p[c] / a).clamp(0.0, 1.0) * 255.0 + 0.5) as u8 } else { 0 }); }
            out.push((a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
        out
    }
}

type Segment = ([f32; 2], [f32; 2]);

/// Edges as straight segments in pixels. A curve becomes a few chords, more when it is long.
pub fn flatten(edges: &[Edge], m: &Matrix, out: &mut Vec<Segment>) {
    for e in edges {
        let (a, b) = (m.apply(e.from), m.apply(e.to));
        let Some(c) = e.control.map(|c| m.apply(c)) else { out.push((a, b)); continue };
        let len = (a[0] - c[0]).hypot(a[1] - c[1]) + (c[0] - b[0]).hypot(c[1] - b[1]);
        let n = (len / 3.0).ceil().clamp(2.0, 24.0) as usize;
        let mut prev = a;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let p = [(1.0 - t) * (1.0 - t) * a[0] + 2.0 * t * (1.0 - t) * c[0] + t * t * b[0], (1.0 - t) * (1.0 - t) * a[1] + 2.0 * t * (1.0 - t) * c[1] + t * t * b[1]];
            out.push((prev, p));
            prev = p;
        }
    }
}

/// Lines sampled down each pixel. Across a pixel the cover is exact.
const LINES: usize = 8;

/// Calls `paint(x, y, cover)` for each pixel of a `w`×`h` canvas that the inside of `segments`
/// touches. A point is inside when a line from it crosses the segments an odd number of times.
pub fn cover(segments: &[Segment], w: usize, h: usize, mut paint: impl FnMut(usize, usize, f32)) {
    if segments.is_empty() || w == 0 || h == 0 { return; }
    let (lo, hi) = segments.iter().fold((f32::MAX, f32::MIN), |(lo, hi), (a, b)| (lo.min(a[1]).min(b[1]), hi.max(a[1]).max(b[1])));
    let (y0, y1) = (lo.floor().max(0.0) as usize, (hi.ceil().max(0.0) as usize).min(h));
    let (mut row, mut xs) = (vec![0.0f32; w], Vec::new());
    for y in y0..y1 {
        let (mut first, mut last) = (w, 0usize);
        for line in 0..LINES {
            let sy = y as f32 + (line as f32 + 0.5) / LINES as f32;
            xs.clear();
            for (a, b) in segments {
                let (p, q) = if a[1] <= b[1] { (a, b) } else { (b, a) };
                if sy >= p[1] && sy < q[1] { xs.push(p[0] + (sy - p[1]) / (q[1] - p[1]) * (q[0] - p[0])); }
            }
            xs.sort_by(f32::total_cmp);
            for pair in xs.chunks_exact(2) {
                let (xa, xb) = (pair[0].clamp(0.0, w as f32), pair[1].clamp(0.0, w as f32));
                if xb <= xa { continue; }
                let (ia, ib) = (xa as usize, (xb as usize).min(w - 1));
                let part = 1.0 / LINES as f32;
                if ia == ib { row[ia] += (xb - xa) * part; } else {
                    row[ia] += (ia as f32 + 1.0 - xa) * part;
                    for cell in &mut row[ia + 1..ib] { *cell += part; }
                    row[ib] += (xb - ib as f32) * part;
                }
                (first, last) = (first.min(ia), last.max(ib + 1));
            }
        }
        for x in first..last.min(w) {
            if row[x] > 0.002 { paint(x, y, row[x].min(1.0)); }
            row[x] = 0.0;
        }
    }
}

enum Paint<'a> {
    Solid([f32; 4]),
    Gradient { to_gradient: Matrix, radial: bool, stops: Vec<(f32, [f32; 4])> },
    Bitmap { to_bitmap: Matrix, bitmap: &'a swf::Bitmap, repeat: bool, smooth: bool },
    Nothing,
}

fn unit(c: [u8; 4]) -> [f32; 4] { c.map(|v| f32::from(v) / 255.0) }

impl Paint<'_> {
    /// The straight-alpha colour at a pixel's centre.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        match self {
            Paint::Solid(c) => *c,
            Paint::Nothing => [0.0; 4],
            Paint::Gradient { to_gradient, radial, stops } => {
                // A gradient spans a square 1638.4 pixels wide around its own origin.
                let g = to_gradient.apply([x, y]);
                let t = if *radial { g[0].hypot(g[1]) / 819.2 } else { (g[0] + 819.2) / 1638.4 }.clamp(0.0, 1.0);
                let Some(after) = stops.iter().position(|s| s.0 >= t) else { return stops.last().map_or([0.0; 4], |s| s.1) };
                if after == 0 { return stops[0].1; }
                let (a, b) = (stops[after - 1], stops[after]);
                let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 1.0 };
                std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * k)
            }
            Paint::Bitmap { to_bitmap, bitmap, repeat, smooth } => {
                let p = to_bitmap.apply([x, y]);
                let texel = |x: i64, y: i64| -> [f32; 4] {
                    let (w, h) = (bitmap.width as i64, bitmap.height as i64);
                    let (x, y) = if *repeat { (x.rem_euclid(w), y.rem_euclid(h)) } else { (x.clamp(0, w - 1), y.clamp(0, h - 1)) };
                    let i = (y * w + x) as usize * 4;
                    unit([bitmap.rgba[i], bitmap.rgba[i + 1], bitmap.rgba[i + 2], bitmap.rgba[i + 3]])
                };
                if !*smooth { return texel(p[0].floor() as i64, p[1].floor() as i64); }
                let (fx, fy) = (p[0] - 0.5, p[1] - 0.5);
                let (ix, iy, tx, ty) = (fx.floor() as i64, fy.floor() as i64, fx - fx.floor(), fy - fy.floor());
                // Blend with alpha multiplied in, so a clear texel's colour never bleeds.
                let mut sum = [0.0f32; 4];
                for (dx, dy, k) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
                    let c = texel(ix + dx, iy + dy);
                    for i in 0..3 { sum[i] += c[i] * c[3] * k; }
                    sum[3] += c[3] * k;
                }
                if sum[3] > 1e-4 { [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3], sum[3]] } else { [0.0; 4] }
            }
        }
    }
}

/// For each placed object: `None` to leave it out, or which of its frames to draw.
pub type Choose<'c> = &'c dyn Fn(&Placed) -> Option<usize>;

pub struct Painter<'a> {
    pub movie: &'a Movie,
}

impl<'a> Painter<'a> {
    fn paint(&self, fill: &Fill, m: &Matrix) -> Paint<'a> {
        match fill {
            Fill::Solid(c) => Paint::Solid(unit(*c)),
            Fill::Gradient { radial, matrix, stops } => match m.then(matrix).inverse() {
                Some(to_gradient) => Paint::Gradient { to_gradient, radial: *radial, stops: stops.iter().map(|(at, c)| (f32::from(*at) / 255.0, unit(*c))).collect() },
                None => Paint::Nothing,
            },
            Fill::Bitmap { id, matrix, repeat, smooth } => match (self.movie.characters.get(id), m.then(matrix).inverse()) {
                (Some(Character::Bitmap(bitmap)), Some(to_bitmap)) if bitmap.width > 0 && bitmap.height > 0 => Paint::Bitmap { to_bitmap, bitmap, repeat: *repeat, smooth: *smooth },
                _ => Paint::Nothing,
            },
        }
    }

    pub fn shape(&self, out: &mut Canvas, shape: &swf::Shape, m: &Matrix, tint: &Tint) {
        let mut segments = Vec::new();
        for region in &shape.regions {
            segments.clear();
            flatten(&region.edges, m, &mut segments);
            let paint = self.paint(&region.fill, m);
            let (w, h) = (out.w, out.h);
            cover(&segments, w, h, |x, y, c| out.blend(x, y, tinted(tint, paint.at(x as f32 + 0.5, y as f32 + 0.5)), c));
        }
    }

    /// Draws a shape, or a sprite as it stands after `frame`. Text and anything unknown draw nothing.
    pub fn character(&self, out: &mut Canvas, id: u16, frame: usize, m: &Matrix, tint: &Tint, choose: Choose) {
        match self.movie.characters.get(&id) {
            Some(Character::Shape(s)) => self.shape(out, s, m, tint),
            Some(Character::Sprite(frames)) => self.list(out, &display(frames, frame.min(frames.len().saturating_sub(1))), m, tint, choose),
            _ => {}
        }
    }

    pub fn placed(&self, out: &mut Canvas, p: &Placed, m: &Matrix, tint: &Tint, choose: Choose) {
        if let Some(frame) = choose(p) {
            self.character(out, p.id, frame, &m.then(&p.matrix), &tint_then(tint, &p.colour), choose);
        }
    }

    /// A sprite's objects in depth order. A mask shows the depths it covers only inside itself.
    pub fn list(&self, out: &mut Canvas, list: &BTreeMap<u16, Placed>, m: &Matrix, tint: &Tint, choose: Choose) {
        let items: Vec<(&u16, &Placed)> = list.iter().collect();
        let mut i = 0;
        while i < items.len() {
            let p = items[i].1;
            let Some(until) = p.clip_depth else {
                self.placed(out, p, m, tint, choose);
                i += 1;
                continue;
            };
            let (mut mask, mut layer) = (Canvas::new(out.w, out.h), Canvas::new(out.w, out.h));
            self.character(&mut mask, p.id, 0, &m.then(&p.matrix), &PLAIN, &|_| Some(0));
            i += 1;
            while i < items.len() && *items[i].0 <= until {
                self.placed(&mut layer, items[i].1, m, tint, choose);
                i += 1;
            }
            out.over(&layer, Some(&mask));
        }
    }

    /// The pixel box of everything `character` would draw, masks' own outlines left out.
    pub fn extent(&self, id: u16, frame: usize, m: &Matrix, choose: Choose) -> Option<[f32; 4]> {
        let join = |a: Option<[f32; 4]>, b: Option<[f32; 4]>| match (a, b) {
            (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
            (a, b) => a.or(b),
        };
        match self.movie.characters.get(&id)? {
            Character::Shape(s) => Some(boxed(&s.bounds, m)),
            Character::Sprite(frames) => {
                let list = display(frames, frame.min(frames.len().saturating_sub(1)));
                list.values().filter(|p| p.clip_depth.is_none()).fold(None, |all, p| {
                    join(all, choose(p).and_then(|f| self.extent(p.id, f, &m.then(&p.matrix), choose)))
                })
            }
            _ => None,
        }
    }
}

/// The pixel box of a rectangle (x0, y0, x1, y1) after `m`.
pub fn boxed(b: &[f32; 4], m: &Matrix) -> [f32; 4] {
    let corners = [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]].map(|c| m.apply(c));
    corners.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, c| [r[0].min(c[0]), r[1].min(c[1]), r[2].max(c[0]), r[3].max(c[1])])
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_formats::swf::{Region, Shape};

    fn square(x0: f32, y0: f32, x1: f32, y1: f32, fill: Fill) -> Shape {
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let edges = (0..4).map(|i| Edge { from: corners[i], control: None, to: corners[(i + 1) % 4] }).collect();
        Shape { bounds: [x0, y0, x1, y1], regions: vec![Region { fill, edges }], outlined_edges: 0 }
    }

    #[test]
    fn a_square_covers_whole_pixels_fully_and_edge_pixels_by_their_share() {
        let movie = Movie::default();
        let mut c = Canvas::new(8, 8);
        Painter { movie: &movie }.shape(&mut c, &square(1.0, 1.0, 4.5, 3.0, Fill::Solid([255, 0, 0, 255])), &Matrix::IDENTITY, &PLAIN);
        assert!((c.alpha(2, 1) - 1.0).abs() < 1e-4 && (c.alpha(3, 2) - 1.0).abs() < 1e-4);
        assert!((c.alpha(4, 1) - 0.5).abs() < 1e-4, "half of the pixel at x 4 is inside: {}", c.alpha(4, 1));
        assert_eq!((c.alpha(0, 1), c.alpha(5, 1), c.alpha(2, 3)), (0.0, 0.0, 0.0));
        assert_eq!(&c.rgba8()[(8 + 2) * 4..(8 + 2) * 4 + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn a_hole_is_left_empty_and_a_gradient_runs_across_its_square() {
        let movie = Movie::default();
        let mut ring = square(0.0, 0.0, 8.0, 8.0, Fill::Solid([255; 4]));
        let hole = square(2.0, 2.0, 6.0, 6.0, Fill::Solid([255; 4]));
        ring.regions[0].edges.extend(hole.regions[0].edges.iter().copied());
        let mut c = Canvas::new(8, 8);
        Painter { movie: &movie }.shape(&mut c, &ring, &Matrix::IDENTITY, &PLAIN);
        assert_eq!((c.alpha(1, 1), c.alpha(4, 4)), (1.0, 0.0));
        // A gradient scaled so its 1638.4-pixel square is 8 pixels wide, centred on the canvas.
        let k = 8.0 / 1638.4;
        let fill = Fill::Gradient { radial: false, matrix: Matrix { a: k, b: 0.0, c: 0.0, d: k, tx: 4.0, ty: 4.0 }, stops: vec![(0, [0, 0, 0, 255]), (255, [255, 255, 255, 255])] };
        let mut c = Canvas::new(8, 8);
        Painter { movie: &movie }.shape(&mut c, &square(0.0, 0.0, 8.0, 8.0, fill), &Matrix::IDENTITY, &PLAIN);
        let (left, right) = (c.rgba8()[0], c.rgba8()[7 * 4]);
        assert!(left < 30 && right > 225, "dark at the left, light at the right: {left} {right}");
    }

    #[test]
    fn a_mask_shows_only_what_lies_inside_it() {
        let mut movie = Movie::default();
        movie.characters.insert(1, Character::Shape(square(0.0, 0.0, 8.0, 8.0, Fill::Solid([0, 255, 0, 255]))));
        movie.characters.insert(2, Character::Shape(square(0.0, 0.0, 4.0, 8.0, Fill::Solid([255; 4]))));
        let placed = |id, clip_depth| Placed { id, matrix: Matrix::IDENTITY, colour: PLAIN, name: None, clip_depth };
        let list = BTreeMap::from([(1u16, placed(2, Some(5))), (2, placed(1, None)), (9, placed(2, None))]);
        let mut c = Canvas::new(8, 8);
        Painter { movie: &movie }.list(&mut c, &list, &Matrix::IDENTITY, &PLAIN, &|_| Some(0));
        assert_eq!(c.alpha(6, 4), 0.0, "the green square is cut off at the mask's edge");
        assert_eq!(&c.rgba8()[(4 * 8 + 1) * 4..(4 * 8 + 1) * 4 + 4], &[255, 255, 255, 255], "depth 9 is past the mask and draws on top");
    }
}

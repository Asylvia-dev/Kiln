//! Where each piece of the HUD sits and how it is drawn. Sizes are in 1080p units inside a 16:9
//! area centred in the window, so an ultrawide display keeps the meters near the middle and a
//! tall window keeps them on its top and bottom edges.
use super::label::Label;
use super::Rect;

/// Notices start this share of the window's height down, below the foe's name.
pub(super) const NOTICE_TOP: f32 = 0.13;
const RAIL: [f32; 3] = [0.80, 0.78, 0.72];

#[derive(Clone, Copy)]
pub(super) struct Frame {
    /// The left edge of the 16:9 area, the window's height and one unit, all in pixels.
    pub x0: f32,
    pub h: f32,
    pub s: f32,
}

impl Frame {
    pub fn new(w: f32, h: f32) -> Frame {
        let s = (h / 1080.0).min(w / 1920.0);
        Frame { x0: ((w - 1920.0 * s) * 0.5).round(), h, s }
    }
    pub fn width(&self) -> f32 { 1920.0 * self.s }
    pub fn x(&self, units: f32) -> f32 { (self.x0 + units * self.s).round() }
    pub fn top(&self, units: f32) -> f32 { (units * self.s).round() }
    pub fn bottom(&self, units: f32) -> f32 { (self.h - units * self.s).round() }
    pub fn len(&self, units: f32) -> f32 { (units * self.s).round().max(1.0) }
}

fn fill(out: &mut Vec<Rect>, x0: f32, y0: f32, x1: f32, y1: f32, rgb: [f32; 3], a: f32) {
    if a > 0.004 && x1 > x0 && y1 > y0 { out.push(Rect { x0, y0, x1, y1, rgba: [rgb[0], rgb[1], rgb[2], a] }); }
}

/// A small lozenge, the ornament on the ends of the meters and the foe's mark on the compass.
pub(super) fn lozenge(out: &mut Vec<Rect>, cx: f32, cy: f32, r: f32, rgb: [f32; 3], a: f32) {
    let r = r.round().max(1.0) as i32;
    for row in -r..=r {
        let half = (r - row.abs()) as f32 + 0.5;
        fill(out, cx - half, cy + row as f32 - 0.5, cx + half, cy + row as f32 + 0.5, rgb, a);
    }
}

/// The part of a meter from `x0` to `x1` that is still full. `anchor` is the end it keeps as it
/// empties: 0 its left, 0.5 its middle, 1 its right.
pub(super) fn span(x0: f32, x1: f32, level: f32, anchor: f32) -> (f32, f32) {
    let level = level.clamp(0.0, 1.0);
    let left = x0 + (x1 - x0) * (1.0 - level) * anchor;
    (left.round(), (left + (x1 - x0) * level).round())
}

pub(super) struct MeterSpot {
    pub centre: f32,
    pub width: f32,
    pub thick: f32,
    pub anchor: f32,
    pub colour: [f32; 3],
}

pub(super) const MAGICKA: MeterSpot = MeterSpot { centre: 290.0, width: 340.0, thick: 10.0, anchor: 0.0, colour: [0.045, 0.14, 0.56] };
pub(super) const HEALTH: MeterSpot = MeterSpot { centre: 960.0, width: 420.0, thick: 10.0, anchor: 0.5, colour: [0.52, 0.035, 0.025] };
pub(super) const STAMINA: MeterSpot = MeterSpot { centre: 1630.0, width: 340.0, thick: 10.0, anchor: 1.0, colour: [0.07, 0.34, 0.06] };
pub(super) const FOE: MeterSpot = MeterSpot { centre: 960.0, width: 330.0, thick: 7.0, anchor: 0.5, colour: [0.50, 0.04, 0.03] };
/// Your meters' centre line above the window's bottom, and the foe's below its top.
pub(super) const METERS_UP: f32 = 54.0;
pub(super) const FOE_DOWN: f32 = 92.0;

/// The pixel box of a meter whose centre line is at `cy`, ornaments included.
#[cfg(test)]
pub(super) fn meter_box(f: &Frame, m: &MeterSpot, cy: f32) -> [f32; 4] {
    let (half, t) = (f.len(m.width * 0.5), f.len(m.thick));
    let pad = f.len(m.thick * 0.9) + f.len(4.0);
    [f.x(m.centre) - half - pad, cy - t, f.x(m.centre) + half + pad, cy + t]
}

/// A meter on a dark bed between two thin rails, with a lozenge on each end.
pub(super) fn meter(out: &mut Vec<Rect>, f: &Frame, m: &MeterSpot, cy: f32, level: f32, trail: f32, alpha: f32) {
    if alpha <= 0.01 { return; }
    let (half, t) = (f.len(m.width * 0.5), f.len(m.thick));
    let (x0, x1) = (f.x(m.centre) - half, f.x(m.centre) + half);
    let (y0, y1) = ((cy - t * 0.5).round(), (cy - t * 0.5).round() + t);
    let (pad, line) = (f.len(4.0), f.len(1.5));
    fill(out, x0 - pad, y0 - pad, x1 + pad, y1 + pad, [0.0; 3], 0.50 * alpha);
    fill(out, x0 - pad, y0 - pad, x1 + pad, y0 - pad + line, RAIL, 0.50 * alpha);
    fill(out, x0 - pad, y1 + pad - line, x1 + pad, y1 + pad, RAIL, 0.50 * alpha);
    if trail > level {
        let (l, r) = span(x0, x1, trail, m.anchor);
        fill(out, l, y0, r, y1, [0.85, 0.72, 0.55], 0.75 * alpha);
    }
    if level > 0.0 {
        let (l, r) = span(x0, x1, level, m.anchor);
        // Lit along the top and shaded along the bottom, so it reads as a rounded bar.
        let (top, low) = ((y0 + t * 0.3).round(), (y0 + t * 0.72).round());
        fill(out, l, y0, r, top, m.colour.map(|c| (c * 1.45 + 0.03).min(1.0)), 0.94 * alpha);
        fill(out, l, top, r, low, m.colour, 0.94 * alpha);
        fill(out, l, low, r, y1, m.colour.map(|c| c * 0.62), 0.94 * alpha);
    }
    let cap = f.len(m.thick * 0.9);
    for x in [x0 - pad, x1 + pad] {
        lozenge(out, x, (y0 + y1) * 0.5, cap, [0.0; 3], 0.55 * alpha);
        lozenge(out, x, (y0 + y1) * 0.5, cap - f.len(2.0), RAIL, 0.85 * alpha);
    }
}

/// The compass strip: 620 units wide, showing 90 degrees either side of where you face.
pub(super) const COMPASS: [f32; 4] = [650.0, 38.0, 1270.0, 72.0];
const HALF_VIEW: f32 = 90.0;

/// Degrees from the middle of the compass to a bearing, in -180..180. Bearings and `heading` are
/// clockwise from north.
pub(super) fn compass_offset(heading: f32, bearing: f32) -> f32 {
    (bearing - heading + 180.0).rem_euclid(360.0) - 180.0
}

/// How visible something is at `offset` degrees: full in the middle, gone at the strip's ends.
fn compass_fade(offset: f32) -> f32 {
    ((HALF_VIEW - offset.abs()) / 18.0).clamp(0.0, 1.0)
}

pub(super) fn compass(out: &mut Vec<Rect>, f: &Frame, heading: f32, foe: Option<f32>, cardinals: &[Label; 4]) {
    let (x0, x1) = (f.x(COMPASS[0]), f.x(COMPASS[2]));
    let (y0, y1) = (f.top(COMPASS[1]), f.top(COMPASS[3]));
    let (cx, half, line) = ((x0 + x1) * 0.5, (x1 - x0) * 0.5, f.len(1.5));
    // The bed and its rails fade out toward both ends, as the letters do.
    const SLICES: i32 = 32;
    for i in 0..SLICES {
        let (a, b) = (x0 + (x1 - x0) * i as f32 / SLICES as f32, x0 + (x1 - x0) * (i + 1) as f32 / SLICES as f32);
        let edge = 1.0 - ((i as f32 + 0.5) / SLICES as f32 * 2.0 - 1.0).abs();
        let fade = (edge / 0.22).clamp(0.0, 1.0);
        fill(out, a.round(), y0, b.round(), y1, [0.0; 3], 0.42 * fade);
        fill(out, a.round(), y0, b.round(), y0 + line, RAIL, 0.55 * fade);
        fill(out, a.round(), y1 - line, b.round(), y1, RAIL, 0.55 * fade);
    }
    let at = |offset: f32| (cx + offset / HALF_VIEW * half).round();
    // A short tick every 15 degrees, a longer one halfway between two letters.
    for k in 0..24 {
        let bearing = k as f32 * 15.0;
        if k % 6 == 0 { continue; }
        let offset = compass_offset(heading, bearing);
        let tall = if k % 3 == 0 { f.len(9.0) } else { f.len(5.0) };
        fill(out, at(offset) - line * 0.5, y1 - line - tall, at(offset) + line * 0.5, y1 - line, RAIL, 0.6 * compass_fade(offset));
    }
    for (k, letter) in cardinals.iter().enumerate() {
        let offset = compass_offset(heading, k as f32 * 90.0);
        letter.centred(out, at(offset), ((y0 + y1 - letter.h) * 0.5).round(), compass_fade(offset));
    }
    if let Some(bearing) = foe {
        // A foe behind you sits at the nearer end of the strip, as a hint which way to turn.
        let offset = compass_offset(heading, bearing).clamp(-HALF_VIEW + 6.0, HALF_VIEW - 6.0);
        lozenge(out, at(offset), y1 - f.len(8.0), f.len(6.0), [0.0; 3], 0.6);
        lozenge(out, at(offset), y1 - f.len(8.0), f.len(4.5), [0.78, 0.07, 0.04], 0.95);
    }
}

/// Four short ticks around the middle of the view.
pub(super) fn crosshair(out: &mut Vec<Rect>, w: f32, h: f32, f: &Frame) {
    let (cx, cy) = ((w * 0.5).round(), (h * 0.5).round());
    let (gap, long, thin) = (f.len(5.0), f.len(7.0), f.len(2.0));
    let half = (thin * 0.5).floor();
    for (dx, dy) in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let (ax, ay) = (cx + dx * gap, cy + dy * gap);
        let (bx, by) = (cx + dx * (gap + long), cy + dy * (gap + long));
        let (x0, x1) = (ax.min(bx) - half * dy.abs(), ax.max(bx) + (thin - half) * dy.abs());
        let (y0, y1) = (ay.min(by) - half * dx.abs(), ay.max(by) + (thin - half) * dx.abs());
        fill(out, x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0, [0.0; 3], 0.35);
        fill(out, x0, y0, x1, y1, [0.93, 0.91, 0.86], 0.72);
    }
}

/// The prompt's two lines sit this far down the window: the key and what it does, then the name.
pub(super) const PROMPT_TOP: f32 = 0.60;

pub(super) struct Prompt {
    pub key: Label,
    pub verb: Option<Label>,
    pub name: Label,
}

/// Centred on `cx` with its first line's top at `y`. `unit` is the pixels in one 1080p unit.
pub(super) fn prompt(out: &mut Vec<Rect>, cx: f32, y: f32, unit: f32, p: &Prompt) {
    let len = |units: f32| (units * unit).round().max(1.0);
    let (cx, mut y) = (cx.round(), y.round());
    if let Some(verb) = &p.verb {
        // The key in a small outlined box, then the verb.
        let (pad, gap, line) = (len(7.0), len(10.0), len(1.5));
        let box_w = p.key.w + pad * 2.0;
        let left = (cx - (box_w + gap + verb.w) * 0.5).round();
        fill(out, left, y, left + box_w, y + p.key.h, [0.0; 3], 0.45);
        for (x0, y0, x1, y1) in [(left, y, left + box_w, y + line), (left, y + p.key.h - line, left + box_w, y + p.key.h),
            (left, y, left + line, y + p.key.h), (left + box_w - line, y, left + box_w, y + p.key.h)] {
            fill(out, x0, y0, x1, y1, RAIL, 0.8);
        }
        p.key.append(out, left + pad, y, 1.0);
        verb.append(out, left + box_w + gap, y, 1.0);
        y += p.key.h + len(2.0);
    }
    p.name.centred(out, cx, y, 1.0);
}

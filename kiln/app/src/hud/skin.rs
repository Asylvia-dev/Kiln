//! Skyrim's own HUD art. `Source` holds the install's interface movie and font; `Skin` is that
//! art painted at one window size into an atlas, with where each piece sits on the movie's
//! 1280×720 stage. Kiln runs none of the movie's script: it moves the compass, empties the
//! meters and writes the text itself, from the positions the movie's first frames give.
use super::vector::{boxed, Canvas, Choose, Painter, PLAIN};
use kiln_formats::bsa::Assets;
use kiln_formats::swf::{self, display, Character, Font, Frame, Matrix, Movie, Placed};

pub const STAGE: [f32; 2] = [1280.0, 720.0];

pub struct Source {
    hud: Movie,
    pub font: Option<Font>,
}

impl Source {
    /// The HUD movie and the face `fontconfig.txt` gives its text (`$EverywhereMediumFont`).
    pub fn load(assets: &Assets) -> Result<Source, String> {
        let open = |path: &str| -> Result<Movie, String> {
            let bytes = assets.read(path).map_err(|e| format!("{path}: {e}"))?.ok_or_else(|| format!("{path} is not in the install"))?;
            swf::read(&bytes).map_err(|e| format!("{path}: {e}"))
        };
        let hud = open(r"interface\hudmenu.swf")?;
        if hud.stage != STAGE { return Err(format!("hudmenu.swf is drawn for {:?}, not {STAGE:?}", hud.stage)); }
        let font = open(r"interface\fonts_en.swf").map_err(|e| eprintln!("kiln: HUD text uses a Windows face: {e}")).ok()
            .and_then(|fonts| fonts.font("Futura Condensed", false).cloned());
        Ok(Source { hud, font })
    }
}

/// One textured rectangle: where on screen, which atlas pixels, how opaque.
#[derive(Clone, Copy, Debug)]
pub struct Quad {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// u0, v0, u1, v1 in atlas pixels.
    pub uv: [f32; 4],
    pub alpha: f32,
}

/// Which edge of the window a piece keeps its distance from when the window is not 16:9.
#[derive(Clone, Copy, PartialEq)]
pub enum Anchor { Top, Middle, Bottom }

/// A painted piece: its pixels in the atlas and its top-left on the scaled stage.
#[derive(Clone, Copy)]
pub struct Part {
    atlas: [f32; 2],
    pub size: [f32; 2],
    pub at: [f32; 2],
}

impl Part {
    /// The part of this piece between screen columns `left` and `right`, drawn with its stage
    /// origin at `origin`.
    fn quad(&self, origin: [f32; 2], shift: f32, left: f32, right: f32, alpha: f32) -> Option<Quad> {
        let (px, py) = (origin[0] + self.at[0] + shift, origin[1] + self.at[1]);
        let (x0, x1) = (px.max(left), (px + self.size[0]).min(right));
        if x1 <= x0 || alpha <= 0.01 { return None; }
        Some(Quad { x0, y0: py, x1, y1: py + self.size[1], uv: [self.atlas[0] + (x0 - px), self.atlas[1], self.atlas[0] + (x1 - px), self.atlas[1] + self.size[1]], alpha })
    }
}

#[derive(Clone, Copy)]
pub struct MeterArt {
    pub frame: Part,
    pub fill: Part,
    /// The columns of the scaled stage the fill spans when full.
    pub window: [f32; 2],
    /// The end the fill keeps as it empties: 0 left, 0.5 middle, 1 right.
    pub anchor: f32,
}

/// Straight-alpha RGBA pixels shared by every piece.
pub struct Atlas {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

pub struct Skin {
    pub scale: f32,
    pub atlas: Atlas,
    compass_frame: Part,
    strip: Part,
    /// x0, y0, x1, y1 of the compass's opening on the scaled stage.
    pub compass_window: [f32; 4],
    /// The strip's letters: scaled-stage columns of the first north and of one full turn.
    strip_north: f32,
    strip_turn: f32,
    pub magicka: MeterArt,
    pub health: MeterArt,
    pub stamina: MeterArt,
    pub foe: MeterArt,
    /// The two ornaments beside the foe's name, and the inked columns of each within the piece.
    brackets: Option<(Part, [[f32; 2]; 2])>,
    crosshair: Part,
    /// Centre column and top of the foe's name, the prompt's name and the prompt's verb line.
    pub foe_name: [f32; 2],
    pub prompt_name: [f32; 2],
    /// Text heights on the scaled stage: the foe's name, the prompt's name, the prompt's verb.
    pub text_px: [f32; 3],
}

fn child(frames: &[Frame], frame: usize, name: &str) -> Option<Placed> {
    display(frames, frame.min(frames.len().saturating_sub(1))).into_values().find(|p| p.name.as_deref() == Some(name))
}

/// The first frame at which a timeline's lowest object is most opaque: where a piece that fades
/// in stands fully shown.
fn shown_frame(frames: &[Frame]) -> usize {
    let alpha = |f: usize| display(frames, f).into_values().next().map_or(0.0, |p| p.colour.0[3]);
    (0..frames.len()).fold((0, f32::MIN), |best, f| if alpha(f) > best.1 + 1e-3 { (f, alpha(f)) } else { best }).0
}

struct Builder<'a> {
    painter: Painter<'a>,
    canvases: Vec<Canvas>,
}

impl<'a> Builder<'a> {
    fn movie(&self) -> &'a Movie { self.painter.movie }

    /// Paints into a canvas just large enough for `extent`, through `draw`.
    fn part(&mut self, extent: Option<[f32; 4]>, draw: impl FnOnce(&Painter, &mut Canvas, &Matrix)) -> Part {
        let Some(e) = extent.filter(|e| e[2] > e[0] && e[3] > e[1]) else { return Part { atlas: [0.0; 2], size: [0.0; 2], at: [0.0; 2] } };
        let (ox, oy) = (e[0].floor() - 1.0, e[1].floor() - 1.0);
        let (w, h) = ((e[2].ceil() + 1.0 - ox).min(8192.0) as usize, (e[3].ceil() + 1.0 - oy).min(2048.0) as usize);
        let mut canvas = Canvas::new(w, h);
        draw(&self.painter, &mut canvas, &Matrix { tx: -ox, ty: -oy, ..Matrix::IDENTITY });
        self.canvases.push(canvas);
        // `atlas` holds the canvas's index until the atlas is packed.
        Part { atlas: [(self.canvases.len() - 1) as f32, 0.0], size: [w as f32, h as f32], at: [ox, oy] }
    }

    fn placed_part(&mut self, p: &Placed, frame: usize, m: &Matrix, tinted: bool, choose: Choose) -> Part {
        let pm = m.then(&p.matrix);
        let extent = self.painter.extent(p.id, frame, &pm, choose);
        let tint = if tinted { p.colour } else { PLAIN };
        self.part(extent, |painter, canvas, shift| painter.character(canvas, p.id, frame, &shift.then(&pm), &tint, choose))
    }

    /// A meter is a sprite whose fill sits under a mask. Everything outside the mask is its
    /// frame; the mask's own box is how far the fill reaches when full.
    fn meter(&mut self, p: &Placed, base: &Matrix, anchor: f32, choose: Choose) -> Option<MeterArt> {
        let frames = self.movie().sprite(p.id)?;
        let (frame, m) = (shown_frame(frames), base.then(&p.matrix));
        let extent = self.painter.extent(p.id, frame, &m, choose)?;
        let mut window = None;
        let parts = [false, true].map(|fill| {
            self.part(Some(extent), |painter, canvas, shift| {
                split(painter, canvas, p.id, frame, &shift.then(&m), &PLAIN, fill, &mut window, choose);
            })
        });
        // The mask's box was measured on the shifted canvas; put it back on the stage.
        let w = window?;
        let window = [w[0] + parts[0].at[0], w[2] + parts[0].at[0]];
        Some(MeterArt { frame: parts[0], fill: parts[1], window, anchor })
    }
}

/// Draws the masked objects of a sprite tree (`fill`) or all the others, and notes the mask's box.
#[allow(clippy::too_many_arguments)]
fn split(painter: &Painter, out: &mut Canvas, id: u16, frame: usize, m: &Matrix, tint: &super::vector::Tint, fill: bool, window: &mut Option<[f32; 4]>, choose: Choose) {
    let Some(frames) = painter.movie.sprite(id) else { return };
    let list = display(frames, frame.min(frames.len().saturating_sub(1)));
    let mask = list.iter().find_map(|(d, p)| p.clip_depth.map(|until| (*d, until, p.clone())));
    for (depth, p) in &list {
        if p.clip_depth.is_some() || choose(p).is_none() { continue; }
        if let Some((from, until, mask)) = &mask {
            *window = painter.extent(mask.id, 0, &m.then(&mask.matrix), &|_| Some(0));
            if (depth > from && depth <= until) == fill { painter.placed(out, p, m, tint, choose); }
            continue;
        }
        let colour = (std::array::from_fn(|i| tint.0[i] * p.colour.0[i]), std::array::from_fn(|i| p.colour.1[i] * tint.0[i] + tint.1[i]));
        match painter.movie.characters.get(&p.id) {
            Some(Character::Sprite(_)) => split(painter, out, p.id, 0, &m.then(&p.matrix), &colour, fill, window, choose),
            Some(Character::Shape(_)) if !fill => painter.placed(out, p, m, tint, choose),
            _ => {}
        }
    }
}

impl Skin {
    /// Paints every piece for a window in which one stage pixel is `scale` screen pixels.
    pub fn build(source: &Source, scale: f32) -> Result<Skin, String> {
        let movie = &source.hud;
        let missing = |name: &str| format!("the HUD movie has no {name}");
        let stage = Matrix { a: scale, d: scale, ..Matrix::IDENTITY };
        let base = child(&movie.root, 0, "HUDMovieBaseInstance").ok_or_else(|| missing("HUDMovieBaseInstance"))?;
        let frames = movie.sprite(base.id).ok_or_else(|| missing("HUD sprite"))?;
        let m = stage.then(&base.matrix);
        let in_base = |name: &str| child(frames, 0, name).ok_or_else(|| missing(name));
        let within = |p: &Placed, frame: usize, name: &str| movie.sprite(p.id).and_then(|f| child(f, frame, name)).ok_or_else(|| missing(name));
        let all: Choose = &|_| Some(0);
        let mut b = Builder { painter: Painter { movie }, canvases: Vec::new() };

        let holder = in_base("CompassShoutMeterHolder")?;
        let compass = within(&holder, 0, "Compass")?;
        let cm = m.then(&holder.matrix).then(&compass.matrix);
        let compass_frame = b.placed_part(&within(&compass, 0, "CompassFrame")?, 0, &cm, true, all);
        let mask = within(&compass, 0, "CompassMask_mc")?;
        let compass_window = b.painter.extent(mask.id, 0, &cm.then(&mask.matrix), all).ok_or_else(|| missing("compass opening"))?;
        let strip = b.placed_part(&within(&compass, 0, "DirectionRect")?, 0, &cm, true, all);

        // Flashes and the Survival Mode penalty overlays are effects Kiln does not drive.
        let plain: Choose = &|p| (!p.name.as_deref().is_some_and(|n| n.contains("Flash") || n.contains("Penalty") || n == "BracketsInstance")).then_some(0);
        let mut meter = |name: &str, anchor: f32| -> Result<MeterArt, String> {
            b.meter(&in_base(name)?, &m, anchor, plain).ok_or_else(|| format!("the HUD movie's {name} has no masked fill"))
        };
        let (magicka, health, stamina) = (meter("Magica", 0.0)?, meter("Health", 0.5)?, meter("Stamina", 1.0)?);
        let foe_placed = in_base("EnemyHealth_mc")?;
        let foe = meter("EnemyHealth_mc", 0.5)?;
        let fm = m.then(&foe_placed.matrix);
        // The brackets close in over their timeline; its last frame is where they rest.
        let brackets_placed = within(&foe_placed, 0, "BracketsInstance").ok();
        let rest = brackets_placed.as_ref().and_then(|p| movie.sprite(p.id)).map_or(0, |f| f.len().saturating_sub(1));
        let brackets = brackets_placed.as_ref().map(|p| b.placed_part(p, rest, &fm, false, all)).filter(|part| part.size[0] > 0.0).and_then(|part| {
            let groups = inked_groups(&b.canvases[part.atlas[0] as usize]);
            let (left, right) = (groups.first()?, groups.last().filter(|_| groups.len() > 1)?);
            Some((part, [[left.0 as f32, left.1 as f32 + 1.0], [right.0 as f32, right.1 as f32 + 1.0]]))
        });
        let text = |p: Option<Placed>, m: &Matrix| p.and_then(|p| match movie.characters.get(&p.id) {
            Some(Character::Text(t)) => { let e = boxed(&t.bounds, &m.then(&p.matrix)); Some(([(e[0] + e[2]) * 0.5, e[1]], t.height * scale)) }
            _ => None,
        });
        let foe_text = brackets_placed.as_ref().and_then(|p| text(within(p, rest, "RolloverNameInstance").ok(), &fm.then(&p.matrix)));
        let (foe_name, foe_px) = foe_text.unwrap_or(([(foe.window[0] + foe.window[1]) * 0.5, foe.frame.at[1] + foe.frame.size[1]], 20.0 * scale));
        let (prompt_name, name_px) = text(in_base("RolloverNameInstance").ok(), &m).ok_or_else(|| missing("RolloverNameInstance"))?;
        let verb_px = text(in_base("ActivateButton_tf").ok(), &m).map_or(name_px, |t| t.1);
        let crosshair = b.placed_part(&in_base("Crosshair")?, 0, &m, true, all);

        // Pack the canvases on shelves, one pixel apart.
        let widest = b.canvases.iter().map(|c| c.w).max().unwrap_or(1);
        let atlas_w = (widest + 2).max(1024).next_power_of_two();
        let (mut x, mut y, mut shelf, mut spots) = (1usize, 1usize, 0usize, Vec::new());
        for c in &b.canvases {
            if x + c.w + 1 > atlas_w { x = 1; y += shelf + 1; shelf = 0; }
            spots.push((x, y));
            x += c.w + 1;
            shelf = shelf.max(c.h);
        }
        let atlas_h = (y + shelf + 1).next_power_of_two();
        let mut rgba = vec![0u8; atlas_w * atlas_h * 4];
        for (c, &(x, y)) in b.canvases.iter().zip(&spots) {
            let pixels = c.rgba8();
            for row in 0..c.h {
                let at = ((y + row) * atlas_w + x) * 4;
                rgba[at..at + c.w * 4].copy_from_slice(&pixels[row * c.w * 4..(row + 1) * c.w * 4]);
            }
        }
        let seat = |p: Part| if p.size[0] == 0.0 { p } else { let (x, y) = spots[p.atlas[0] as usize]; Part { atlas: [x as f32, y as f32], ..p } };
        let seat_meter = |m: MeterArt| MeterArt { frame: seat(m.frame), fill: seat(m.fill), ..m };
        // The strip's letters: columns where it is inked, grouped, give north and the turn.
        let (strip_north, strip_turn) = strip_marks(&b.canvases[strip.atlas[0] as usize], strip.at[0]);
        Ok(Skin {
            scale, atlas: Atlas { w: atlas_w, h: atlas_h, rgba }, compass_frame: seat(compass_frame), strip: seat(strip), compass_window,
            strip_north, strip_turn, magicka: seat_meter(magicka), health: seat_meter(health), stamina: seat_meter(stamina),
            foe: seat_meter(foe), brackets: brackets.map(|(part, ink)| (seat(part), ink)), crosshair: seat(crosshair), foe_name, prompt_name, text_px: [foe_px, name_px, verb_px],
        })
    }

    /// Where the scaled stage's origin sits in a `w`×`h` window for pieces with this anchor.
    pub fn origin(&self, w: f32, h: f32, anchor: Anchor) -> [f32; 2] {
        let spare = h - STAGE[1] * self.scale;
        [((w - STAGE[0] * self.scale) * 0.5).round(), match anchor { Anchor::Top => 0.0, Anchor::Middle => (spare * 0.5).round(), Anchor::Bottom => spare.round() }]
    }

    pub fn compass(&self, out: &mut Vec<Quad>, w: f32, h: f32, heading: f32) {
        let o = self.origin(w, h, Anchor::Top);
        out.extend(self.compass_frame.quad(o, 0.0, 0.0, w, 1.0));
        let (left, right) = (o[0] + self.compass_window[0], o[0] + self.compass_window[2]);
        out.extend(self.strip.quad(o, self.compass_shift(heading), left, right, 1.0));
    }

    /// How far the strip slides so that `heading` (degrees clockwise from north) is in the
    /// middle of the opening.
    fn compass_shift(&self, heading: f32) -> f32 {
        let middle = (self.compass_window[0] + self.compass_window[2]) * 0.5;
        (middle - (self.strip_north + heading.rem_euclid(360.0) / 360.0 * self.strip_turn)).round()
    }

    /// The screen column of a bearing on the compass, and how visible it is there.
    pub fn compass_mark(&self, w: f32, h: f32, heading: f32, bearing: f32) -> ([f32; 2], f32) {
        let o = self.origin(w, h, Anchor::Top);
        let half = (self.compass_window[2] - self.compass_window[0]) * 0.5;
        let offset = (bearing - heading + 180.0).rem_euclid(360.0) - 180.0;
        let x = (offset / 360.0 * self.strip_turn).clamp(-half + 8.0 * self.scale, half - 8.0 * self.scale);
        ([(o[0] + (self.compass_window[0] + self.compass_window[2]) * 0.5 + x).round(), (o[1] + (self.compass_window[1] + self.compass_window[3]) * 0.5).round()], 1.0)
    }

    pub fn meter(&self, out: &mut Vec<Quad>, w: f32, h: f32, art: &MeterArt, anchor: Anchor, level: f32, trail: f32, alpha: f32) {
        if alpha <= 0.01 { return; }
        let o = self.origin(w, h, anchor);
        out.extend(art.frame.quad(o, 0.0, 0.0, w, alpha));
        let (x0, x1) = (o[0] + art.window[0], o[0] + art.window[1]);
        let span = |level: f32| {
            let level = level.clamp(0.0, 1.0);
            let left = x0 + (x1 - x0) * (1.0 - level) * art.anchor;
            (left.round(), (left + (x1 - x0) * level).round())
        };
        if trail > level + 1e-3 { let (l, r) = span(trail); out.extend(art.fill.quad(o, 0.0, l, r, 0.4 * alpha)); }
        let (l, r) = span(level);
        out.extend(art.fill.quad(o, 0.0, l, r, alpha));
    }

    /// The ornaments either side of the foe's name, `name_width` pixels wide. The game's script
    /// closes them on the name; Kiln sets each a small gap from it.
    pub fn foe_brackets(&self, out: &mut Vec<Quad>, w: f32, h: f32, name_width: f32, alpha: f32) {
        let Some((part, ink)) = &self.brackets else { return };
        let o = self.origin(w, h, Anchor::Top);
        let (centre, gap) = (o[0] + self.foe_name[0], (8.0 * self.scale).round());
        let (left_edge, right_edge) = ((centre - name_width * 0.5 - gap).round(), (centre + name_width * 0.5 + gap).round());
        let at = o[0] + part.at[0];
        // Slide the piece so the left ornament ends at the left edge, then so the right one begins at the right.
        let shift = left_edge - (at + ink[0][1]);
        out.extend(part.quad(o, shift, at + ink[0][0] + shift, left_edge, alpha));
        let shift = right_edge - (at + ink[1][0]);
        out.extend(part.quad(o, shift, right_edge, at + ink[1][1] + shift, alpha));
    }

    pub fn crosshair(&self, out: &mut Vec<Quad>, w: f32, h: f32) {
        out.extend(self.crosshair.quad(self.origin(w, h, Anchor::Middle), 0.0, 0.0, w, 1.0));
    }

    #[cfg(test)]
    pub fn compass_turn(&self) -> f32 { self.strip_turn }

    /// Every piece's screen box in a `w`×`h` window, for the test that they fit and stay apart.
    #[cfg(test)]
    pub fn boxes(&self, w: f32, h: f32) -> Vec<(&'static str, [f32; 4])> {
        let boxed = |p: &Part, a: Anchor| { let o = self.origin(w, h, a); [o[0] + p.at[0], o[1] + p.at[1], o[0] + p.at[0] + p.size[0], o[1] + p.at[1] + p.size[1]] };
        vec![("compass", boxed(&self.compass_frame, Anchor::Top)), ("foe's health", boxed(&self.foe.frame, Anchor::Top)),
            ("magicka", boxed(&self.magicka.frame, Anchor::Bottom)), ("health", boxed(&self.health.frame, Anchor::Bottom)),
            ("stamina", boxed(&self.stamina.frame, Anchor::Bottom)), ("crosshair", boxed(&self.crosshair, Anchor::Middle))]
    }
}

/// Finds the compass letters on the painted strip. Inked columns form groups; the widest gaps
/// between groups separate the letters. Returns the first letter's centre and the distance from
/// it to the fifth (one full turn: N, E, S, W and N again), on the scaled stage.
fn strip_marks(strip: &Canvas, at: f32) -> (f32, f32) {
    let groups = inked_groups(strip);
    // Letters are the tall groups: taller than the tick marks between them.
    let tall = |g: &(usize, usize)| (0..strip.h).filter(|&y| (g.0..=g.1).any(|x| strip.alpha(x, y) > 0.5)).count();
    let most = groups.iter().map(tall).max().unwrap_or(0);
    let letters: Vec<f32> = groups.iter().filter(|g| tall(g) * 10 >= most * 8).map(|g| (g.0 + g.1) as f32 * 0.5 + 0.5).collect();
    match (letters.first(), letters.get(4)) {
        (Some(&north), Some(&again)) => (at + north, again - north),
        _ => (at, strip.w as f32),
    }
}

/// Runs of neighbouring columns that have ink in them, as first and last column.
fn inked_groups(canvas: &Canvas) -> Vec<(usize, usize)> {
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for x in (0..canvas.w).filter(|&x| (0..canvas.h).any(|y| canvas.alpha(x, y) > 0.5)) {
        match groups.last_mut() { Some(g) if x <= g.1 + 1 => g.1 = x, _ => groups.push((x, x)) }
    }
    groups
}

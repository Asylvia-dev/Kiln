//! The two ingredient slots and the hand loadout share the exact previewed spell.
use crate::{casting::{Casting, Edge}, hud::{self, Rect}};
use kiln_core::magic::{Equipped, Spell};
use std::sync::Arc;
use winit::keyboard::KeyCode;

#[derive(Clone, Copy, PartialEq)]
enum Item { Empty, Sword, Spell }

#[derive(Clone, Copy)]
struct Selection {
    slots: [usize; 2],
    carrier: usize,
    hands: [Item; 2],
}

pub struct Spellmaker {
    pub open: bool,
    row: usize,
    saved: Selection,
    edit: Selection,
    pub composed: Arc<Spell>,
    preview: Arc<Spell>,
    lines: Vec<hud::TextLine>,
}

impl Spellmaker {
    pub fn new(cast: &Casting) -> Result<Self, String> {
        let edit = Selection { slots: [0, 1], carrier: 0, hands: [Item::Spell, Item::Sword] };
        let composed = cast.recipe(edit.slots, edit.carrier)?;
        Ok(Self { open: false, row: 0, saved: edit, edit, preview: composed.clone(), composed, lines: Vec::new() })
    }

    pub fn show(&mut self, cast: &Casting) {
        self.open = true;
        self.edit = self.saved;
        self.edit.hands = cast.caster.hands.each_ref().map(|h| match h.equipped() {
            Equipped::Empty => Item::Empty, Equipped::Sword => Item::Sword, Equipped::Spell(_) => Item::Spell,
        });
        if !self.edit.hands.contains(&Item::Spell) { self.edit.hands[0] = Item::Spell; }
        self.preview = self.composed.clone();
        self.row = 0;
        self.layout(cast);
    }

    pub fn key(&mut self, key: KeyCode, cast: &mut Casting) -> bool {
        use KeyCode::*;
        if !self.open {
            let spell = || Equipped::Spell(self.composed.clone());
            match key {
                KeyM => {
                    cast.queue(Edge::Cancel);
                    self.show(cast);
                }
                Digit1 => cast.queue(Edge::Equip(1, Equipped::Sword)),
                Digit2 => cast.queue(Edge::Equip(0, spell())),
                Digit3 => { cast.queue(Edge::Equip(0, spell())); cast.queue(Edge::Equip(1, spell())); }
                _ => return false,
            }
            return true;
        }
        match key {
            KeyM | Escape => self.open = false,
            Enter | NumpadEnter => {
                self.composed = self.preview.clone();
                self.saved = self.edit;
                for (i, item) in self.edit.hands.into_iter().enumerate() {
                    let equipped = match item {
                        Item::Empty => Equipped::Empty, Item::Sword => Equipped::Sword,
                        Item::Spell => Equipped::Spell(self.composed.clone()),
                    };
                    cast.queue(Edge::Equip(i, equipped));
                }
                self.open = false;
            }
            ArrowUp | ArrowDown => self.row = (self.row + if key == ArrowDown { 1 } else { 4 }) % 5,
            ArrowLeft | ArrowRight => {
                let previous = self.edit;
                let next = |n: usize, count: usize| (n + if key == ArrowRight { 1 } else { count - 1 }) % count;
                match self.row {
                    0 | 1 => self.edit.slots[self.row] = next(self.edit.slots[self.row], cast.catalog.len()),
                    2 => self.edit.carrier = next(self.edit.carrier, cast.catalog.len()),
                    _ => {
                        let hand = self.row - 3;
                        self.edit.hands[hand] = [Item::Empty, Item::Sword, Item::Spell][next(self.edit.hands[hand] as usize, 3)];
                        if self.edit.hands == [Item::Sword; 2] { self.edit.hands[1 - hand] = Item::Empty; }
                    }
                }
                if self.row <= 2 {
                    match cast.recipe(self.edit.slots, self.edit.carrier) {
                        Ok(spell) => self.preview = spell,
                        Err(_) => self.edit = previous,
                    }
                }
            }
            _ => return true,
        }
        if self.open { self.layout(cast); }
        true
    }

    fn layout(&mut self, cast: &Casting) {
        let ink = [0.89, 0.84, 0.72];
        let muted = [0.58, 0.59, 0.57];
        let gold = [0.98, 0.72, 0.35];
        let mut lines = Vec::new();
        let mut line = |x, y, size, color, text: String| lines.push(hud::TextLine::new(x, y, size, color, &text));
        line(24., 15., 1.25, ink, "Spellmaker".into());
        for i in 0..5 {
            let y = 70. + 42. * i as f32;
            let (label, value) = match i {
                0 | 1 => {
                    let choice = &cast.catalog[self.edit.slots[i]];
                    let e = self.preview.effects()[i];
                    let area = if e.radius == 0. { "direct".into() } else { format!("{:.1} m radius", e.radius) };
                    (if i == 0 { "Effect I" } else { "Effect II" }, format!("{}   ·   {:.0} {:?}   ·   {area}", choice.name, e.magnitude, e.kind))
                }
                2 => ("Carrier", cast.catalog[self.edit.carrier].carrier_name.to_string()),
                _ => (if i == 3 { "Left hand" } else { "Right hand" }, match self.edit.hands[i-3] {
                    Item::Spell => "Composed spell", Item::Sword => "Sword", Item::Empty => "Empty",
                }.into()),
            };
            line(24., y, 0.85, if i == self.row { gold } else { muted }, label.into());
            line(155., y, 0.85, ink, value);
        }
        line(24., 300., 0.98, if self.preview.cost() > cast.caster.magicka { [1., 0.43, 0.30] } else { ink },
            format!("Cost  {:.2}     /     Magicka  {:.2}", self.preview.cost(), cast.caster.magicka));
        line(24., 355., 0.74, muted, "↑ ↓  Select       ← →  Change       Enter  Equip       Esc  Close".into());
        self.lines = lines;
    }

    pub fn rects(&self, w: f32, h: f32) -> Vec<Rect> {
        if !self.open { return Vec::new(); }
        let s = (h / 900.).min(w / 670.);
        let (x, y) = ((w - 610. * s) * 0.5, (h - 410. * s) * 0.5);
        let rect = |l, t, r, b, rgba| Rect { x0:x+l*s, y0:y+t*s, x1:x+r*s, y1:y+b*s, rgba };
        let ry = 66. + self.row as f32 * 42.;
        let mut out = vec![
            rect(0.,0.,610.,410.,[0.015,0.018,0.021,0.96]),
            rect(24.,58.,586.,59.,[0.55,0.45,0.29,0.75]),
            rect(12.,ry,598.,ry+35.,[0.13,0.10,0.067,0.85]),
            rect(12.,ry,15.,ry+35.,[0.92,0.61,0.28,1.]),
            rect(24.,284.,586.,285.,[0.55,0.45,0.29,0.55]),
        ];
        for line in &self.lines { line.append(&mut out, x, y, s); }
        out
    }
}

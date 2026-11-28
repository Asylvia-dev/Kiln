//! Aimed, fire-and-forget spells. Inputs and charges advance once per simulation tick.
//! World positions passed to flight use the same local Z-up metre frame as the body solver.

#[path = "magic_flight.rs"]
mod flight;
pub use flight::{Actor, Bolt, Impact, MagicHit};
use crate::m::V3;
use crate::rng::Rng;
use crate::refs::RefId;
use std::sync::Arc;

pub use crate::DT;
use crate::TICK_HZ;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind { Fire, Frost, Shock }

/// One instant damage ingredient. Its area in metres is zero for direct-only effects.
#[derive(Clone, Copy, Debug)]
pub struct Effect {
    pub id: u32,
    pub kind: Kind,
    pub magnitude: f32,
    pub base_cost: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Missile {
    pub form: u32,
    pub speed: f32,
    pub gravity_scale: f32,
    pub radius: f32,
    pub range: f32,
}

#[derive(Debug)]
pub struct Spell {
    effects: Vec<Effect>,
    missile: Missile,
    charge_ticks: u32,
    cost: f32,
}

impl Spell {
    /// The chosen carrier supplies flight. The cost is computed once, with no perks or gear.
    /// Instant damage is the duration-zero case of base * (magnitude * duration_factor)^1.1.
    pub fn compose(effects: Vec<Effect>, missile: Missile, charge_s: f32, skill: f32) -> Result<Self, &'static str> {
        if effects.is_empty() || effects.iter().any(|e|
            !e.magnitude.is_finite() || e.magnitude <= 0.0 || !e.base_cost.is_finite() || e.base_cost < 0.0 ||
            !e.radius.is_finite() || e.radius < 0.0) {
            return Err("an instant spell needs finite damage ingredients");
        }
        if [missile.speed, missile.radius, missile.range].iter().any(|v| !v.is_finite() || *v <= 0.0)
            || !missile.gravity_scale.is_finite() || missile.gravity_scale < 0.0 {
            return Err("invalid missile dimensions or flight data");
        }
        if !charge_s.is_finite() || charge_s < 0.0 || !(0.0..=100.0).contains(&skill) {
            return Err("invalid charge time or school skill");
        }
        let base: f32 = effects.iter().map(|e| e.base_cost * libm::powf(e.magnitude, 1.1)).sum();
        let cost = base * (1.0 - libm::powf(skill * 0.0025, 0.65));
        if !cost.is_finite() { return Err("spell cost overflow"); }
        Ok(Self { effects, missile, charge_ticks: libm::ceilf(charge_s * TICK_HZ as f32) as u32, cost })
    }

    pub fn cost(&self) -> f32 { self.cost }
    pub fn charge_ticks(&self) -> u32 { self.charge_ticks }
    pub fn effects(&self) -> &[Effect] { &self.effects }
}

#[derive(Clone, Debug, Default)]
pub enum Equipped {
    #[default]
    Empty,
    Sword,
    Spell(Arc<Spell>),
}

#[derive(Clone, Debug, Default)]
pub struct Hand {
    equipped: Equipped,
    held: bool,
    sword_pressed: bool,
    charge: Option<u32>,
}

impl Hand {
    /// Changing equipment cancels charging. A held button must come up before it arms again.
    pub fn equip(&mut self, item: Equipped) {
        self.equipped = item;
        self.charge = None;
        self.sword_pressed = false;
    }
    /// Dispatch an edge without advancing the simulation clock.
    pub fn edge(&mut self, held: bool) -> HandEdge {
        if held == self.held { return HandEdge::None; }
        self.held = held;
        match &self.equipped {
            Equipped::Sword if held => { self.sword_pressed = true; HandEdge::SwordPress }
            Equipped::Sword if std::mem::take(&mut self.sword_pressed) => HandEdge::SwordRelease,
            Equipped::Spell(_) if held => { self.charge = Some(0); HandEdge::None }
            Equipped::Spell(s) if self.charge.take().is_some_and(|age| age >= s.charge_ticks) =>
                HandEdge::Release(s.clone()),
            _ => HandEdge::None,
        }
    }

    pub fn cancel(&mut self) {
        self.held = false;
        self.sword_pressed = false;
        self.charge = None;
    }

    pub fn equipped(&self) -> &Equipped { &self.equipped }
    pub fn charge(&self) -> Option<u32> { self.charge }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    pub held: bool,
    /// Body-side start of the arm. A release checks the path to the posed palm for obstructions.
    pub shoulder: V3,
    pub palm: V3,
    pub aim: V3,
}

pub enum HandEdge {
    None, SwordPress, SwordRelease, Release(Arc<Spell>),
}

pub enum Action {
    None,
    SwordPress,
    SwordRelease,
    Cast(Bolt),
    InsufficientMagicka,
}

/// Feel values. The app can supply new values each tick. A launched bolt keeps its mass.
#[derive(Clone, Copy, Debug)]
pub struct MagicTune {
    pub mass_kg: f32,
    pub splash_impulse_ratio: f32,
    pub regen_fraction_s: f32,
    pub regen_delay_ticks: u32,
}

impl Default for MagicTune {
    fn default() -> Self {
        Self { mass_kg: 2.24, splash_impulse_ratio: 0.5, regen_fraction_s: 0.03, regen_delay_ticks: TICK_HZ }
    }
}

pub struct Caster {
    actor: RefId,
    pub hands: [Hand; 2],
    pub magicka: f32,
    maximum: f32,
    regen_wait: u32,
    rng: Rng,
}

impl Caster {
    pub fn new(actor: RefId, maximum: f32, seed: u32) -> Self {
        assert!(maximum.is_finite() && maximum >= 0.0);
        Self { actor, hands: Default::default(), magicka: maximum, maximum, regen_wait: 0, rng: Rng::new(seed) }
    }

    /// Left then right on a simultaneous release, against one shared magicka pool.
    pub fn tick(&mut self, inputs: [Input; 2], tune: MagicTune) -> [Action; 2] {
        let mut spent = false;
        let actions = std::array::from_fn(|i| match self.hands[i].edge(inputs[i].held) {
            HandEdge::None => Action::None,
            HandEdge::SwordPress => Action::SwordPress,
            HandEdge::SwordRelease => Action::SwordRelease,
            HandEdge::Release(spell) => {
                let action = self.launch(spell, inputs[i], tune);
                spent |= matches!(action, Action::Cast(_));
                action
            }
        });
        self.advance(tune, spent);
        actions
    }

    /// Sample a release from its posed socket. Failed releases do not spend mana or advance RNG.
    pub fn launch(&mut self, spell: Arc<Spell>, input: Input, tune: MagicTune) -> Action {
        if self.magicka < spell.cost { return Action::InsufficientMagicka; }
        if !input.shoulder.is_finite() || !input.palm.is_finite() || !input.aim.is_finite()
            || input.aim.len_sq() <= 1e-10 || !tune.mass_kg.is_finite() || tune.mass_kg <= 0.0 {
            return Action::None;
        }
        self.magicka -= spell.cost;
        let seed = self.rng.next().to_bits();
        Action::Cast(Bolt::new(spell, input, tune.mass_kg, seed, self.actor))
    }

    /// One fixed tick of charge and regeneration, irrespective of how many edges arrived.
    pub fn advance(&mut self, tune: MagicTune, spent: bool) {
        for hand in &mut self.hands {
            if let (Some(age), Equipped::Spell(spell)) = (&mut hand.charge, &hand.equipped) {
                *age = age.saturating_add(1).min(spell.charge_ticks);
            }
        }
        if spent { self.regen_wait = tune.regen_delay_ticks; }
        else if self.regen_wait > 0 { self.regen_wait -= 1; }
        else if self.hands.iter().all(|h| h.charge.is_none()) {
            self.magicka = (self.magicka + self.maximum * tune.regen_fraction_s.max(0.0) * DT).min(self.maximum);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m::v3;
    use crate::physics::{Body, Empty, Physics, StaticWorld};

    fn recipe() -> Arc<Spell> {
        Arc::new(Spell::compose(vec![
            Effect { id: 12, kind: Kind::Fire, magnitude: 1.0, base_cost: 6.0, radius: 3.0 },
            Effect { id: 13, kind: Kind::Frost, magnitude: 1.0, base_cost: 4.0, radius: 0.0 },
        ], Missile { form: 42, speed: 600.0, gravity_scale: 0.0, radius: 0.05, range: 12.0 },
        0.5, 0.0).unwrap())
    }

    fn input(held: bool) -> Input { Input { held, aim: V3::X, ..Input::default() } }

    #[test]
    fn cancel_switch_and_competing_releases_do_not_overspend() {
        let mut caster = Caster::new(RefId::placed(0, 0), 15.0, 4);
        let tune = MagicTune::default();
        caster.hands[0].equip(Equipped::Spell(recipe()));
        caster.tick([input(true); 2], tune);
        assert!(matches!(caster.tick([input(false); 2], tune), [Action::None, Action::None]));
        caster.tick([input(true); 2], tune);
        caster.hands[0].equip(Equipped::Sword);
        assert!(matches!(caster.tick([input(false); 2], tune), [Action::None, Action::None]));
        for h in &mut caster.hands { h.equip(Equipped::Spell(recipe())); }
        for _ in 0..30 { caster.tick([input(true); 2], tune); }
        let actions = caster.tick([input(false); 2], tune);
        assert!(matches!(actions, [Action::Cast(_), Action::InsufficientMagicka]));
        assert_eq!(caster.magicka, 5.0);
        for _ in 0..3000 { caster.tick([input(false); 2], tune); }
        assert_eq!(caster.magicka, 15.0);
    }

    struct Wall;
    impl StaticWorld for Wall {
        fn triangles(&self, _: V3, _: V3, out: &mut Vec<[V3; 3]>) {
            out.push([v3(4.0, -4.0, -4.0), v3(4.0, 4.0, -4.0), v3(4.0, 0.0, 4.0)]);
        }
    }

    #[test]
    fn fast_bolt_stops_on_thin_wall_and_splash_respects_cover() {
        let mut bolt = Bolt::new(recipe(), input(false), 0.1, 0, RefId::placed(0, 0));
        let mut front = Physics::new();
        let mut behind = Physics::new();
        for p in [&mut front, &mut behind] {
            p.bodies.push(Body::capsule(2.0, V3::ZERO, V3::Z * 0.2, 0.1).0);
        }
        let mut actors = [
            Actor { id: RefId::placed(0, 2), offset: V3::X * 4.5, parts: &[0], physics: &mut behind },
            Actor { id: RefId::placed(0, 1), offset: v3(3.5, 0.5, 0.0), parts: &[0], physics: &mut front },
        ];
        let impact = bolt.tick(&Wall, &mut actors, 0.5).unwrap();
        assert!((impact.point.x - 4.0).abs() < 1e-5);
        assert_eq!(impact.hits.len(), 1);
        assert_eq!(impact.hits[0].target, RefId::placed(0, 1));
        assert_eq!(impact.hits[0].amounts, [(12, Kind::Fire, 1.0)]);
        assert!(bolt.tick(&Wall, &mut actors, 0.5).is_none());
        assert_eq!(behind.bodies[0].v, V3::ZERO);
        assert!((front.bodies[0].momentum().0 - impact.hits[0].impulse).len() < 1e-5);
    }

    #[test]
    fn exhausted_range_clips_the_last_sweep() {
        let mut bolt = Bolt::new(recipe(), input(false), 0.1, 0, RefId::placed(0, 0));
        let mut beyond = Physics::new();
        beyond.bodies.push(Body::capsule(1.0, V3::ZERO, V3::ZERO, 0.1).0);
        let mut actors = [Actor { id: RefId::placed(0, 1), offset: V3::X * 13.0, parts: &[0], physics: &mut beyond }];
        for _ in 0..2 { assert!(bolt.tick(&Empty, &mut actors, 0.5).is_none()); }
        assert!(!bolt.active());
        assert!((bolt.body().x.x - 12.0).abs() < 1e-5);
    }

    #[test]
    fn palm_through_wall_bursts_on_near_face_and_excludes_caster() {
        let origin = v3(3.7, 0.0, 0.0);
        let pose = Input { shoulder: origin, palm: v3(4.2, 0.0, 0.0), ..input(false) };
        let mut bolt = Bolt::new(recipe(), pose, 0.1, 0, RefId::placed(0, 17));
        let mut caster = Physics::new();
        caster.bodies.push(Body::capsule(20.0, origin, origin, 0.2).0);
        let mut actors = [Actor { id: RefId::placed(0, 17), offset: V3::ZERO, parts: &[0], physics: &mut caster }];
        let impact = bolt.tick(&Wall, &mut actors, 0.5).unwrap();
        assert!((impact.point.x - 4.0).abs() < 1e-5 && (bolt.body().x.x - 3.95).abs() < 1e-5);
        assert!(impact.hits.is_empty());
        assert_eq!(caster.bodies[0].v, V3::ZERO);
    }
}

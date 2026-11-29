//! The game and scripted encounters feed the same queue. Edges use the equipment and footwork
//! at the time they arrived. Charge, animation, mana and physical flight advance only on ticks.
use crate::{actors, collision::Collision, fight, magic_data, player_body::HandPose, ragdoll, to_local, tuning::Tuning, Bandit, DT};
use glam::Vec3;
use kiln_core::{m::V3, magic::{Action, Actor, Bolt, Caster, Equipped, HandEdge, Impact, Input, Spell},
    swing::{CutSide, Footwork}};
use kiln_formats::magic::MagicRecords;
use std::sync::Arc;

const POOL: f32 = 200.0;
const SKILL: f32 = 15.0;
const SEED: u32 = 0x4b494c4e;
const RELEASE_TICKS: u32 = 50; // 25 frames at 30 fps in both installed releases

pub struct Choice {
    pub name: &'static str,
    pub carrier_name: String,
    pub ingredient: magic_data::Ingredient,
}

pub enum Edge {
    Equip(usize, Equipped),
    Button { hand: usize, down: bool, flick: Option<CutSide>, feet: Footwork },
    Flick(CutSide),
    Jab,
    Cancel,
}

pub struct Burst {
    pub impact: Impact,
    pub direction: V3,
    pub spell: Arc<Spell>,
    pub seed: u32,
    pub age_ticks: u32,
}

enum Scene<'a> { Fight(&'a mut Bandit), Unopposed(&'a mut crate::interiors::IndoorAvatar) }

pub struct Casting {
    pub catalog: Vec<Choice>,
    pub caster: Caster,
    pub origin: Vec3,
    pub bolts: Vec<Bolt>,
    pub bursts: Vec<Burst>,
    pub palms: [Input; 2],
    // The blade is placed in right guard when a world or debug flight restores it.
    blade_hand: Option<usize>,
    edges: Vec<Edge>,
    release: [Option<u32>; 2],
    parts: Vec<usize>,
}

fn same(a: &Equipped, b: &Equipped) -> bool {
    match (a, b) {
        (Equipped::Empty, Equipped::Empty) | (Equipped::Sword, Equipped::Sword) => true,
        (Equipped::Spell(a), Equipped::Spell(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

impl Casting {
    pub fn load(records: &MagicRecords, origin: Vec3) -> Result<Self, String> {
        let mut catalog = Vec::new();
        for (name, editor) in [("Fireball", "Fireball"), ("Ice Spike", "IceSpike"), ("Firebolt", "Firebolt"),
            ("Icy Spear", "IcySpear"), ("Incinerate", "Incinerate")] {
            let ingredient = records.spells.values().find(|s| s.editor_id == editor).and_then(|donor|
                donor.effects.iter().filter_map(|e| records.effects.get(&e.effect))
                    .filter_map(|e| magic_data::ingredient(records, editor, &e.editor_id).ok())
                    // The panel permits two copies. If even that cost is finite, this effect can
                    // pair with any other admitted effect. Composition also validates its carrier.
                    .find(|c| Spell::compose(vec![c.effect; 2], c.missile, c.charge_s, SKILL).is_ok()));
            if let Some(ingredient) = ingredient {
                let carrier_name = records.projectiles[&ingredient.missile.form].editor_id.clone();
                catalog.push(Choice { name, carrier_name, ingredient });
            }
        }
        if catalog.len() < 2 { return Err("spellmaker needs two valid installed aimed damage ingredients".into()); }
        let mut caster = Caster::new(actors::PLAYER, POOL, SEED);
        caster.hands[1].equip(Equipped::Sword);
        Ok(Self { catalog, caster, origin, bolts: Vec::new(), bursts: Vec::new(), palms: [Input::default(); 2],
            blade_hand: Some(1), edges: Vec::new(), release: [None; 2], parts: Vec::new() })
    }

    pub fn recipe(&self, effects: [usize; 2], carrier: usize) -> Result<Arc<Spell>, String> {
        let choice = |i| self.catalog.get(i).map(|c: &Choice| &c.ingredient).ok_or("unknown ingredient");
        let a = choice(effects[0])?;
        let b = choice(effects[1])?;
        Ok(Arc::new(Spell::compose(vec![a.effect, b.effect], choice(carrier)?.missile, a.charge_s.max(b.charge_s), SKILL)?))
    }

    pub fn queue(&mut self, edge: Edge) { self.edges.push(edge); }

    /// Magicka left, as a share of the full pool.
    pub fn magicka_left(&self) -> f32 {
        (self.caster.magicka / POOL).clamp(0.0, 1.0)
    }

    pub fn has_sword(&self) -> bool {
        self.caster.hands.iter().any(|h| matches!(h.equipped(), Equipped::Sword))
    }

    fn cancel(&mut self, you: &mut fight::You) {
        for hand in &mut self.caster.hands { hand.cancel(); }
        self.release = [None; 2];
        you.swing.cancel_input(*you.last_pose);
    }

    fn edges(&mut self, you: &mut fight::You) -> [Vec<Arc<Spell>>; 2] {
        let mut pending: [Vec<_>; 2] = Default::default();
        let mut queue = std::mem::take(&mut self.edges);
        for edge in queue.drain(..) {
            match edge {
                Edge::Equip(i, item) if !same(self.caster.hands[i].equipped(), &item) => {
                    // One physical sword can change hands. Removing an outgoing guard also
                    // clears the held command so the new item waits for a fresh press.
                    let other = 1 - i;
                    if matches!(item, Equipped::Sword) && matches!(self.caster.hands[other].equipped(), Equipped::Sword) {
                        self.caster.hands[other].equip(Equipped::Empty);
                        you.swing.cancel_input(*you.last_pose);
                    }
                    if i == 0 { you.swing.set_block(false, *you.last_pose); }
                    if matches!(self.caster.hands[i].equipped(), Equipped::Sword) {
                        you.swing.cancel_input(*you.last_pose);
                    }
                    self.caster.hands[i].equip(item);
                    self.release[i] = None;
                }
                Edge::Button { hand: i, down, feet, flick } => {
                    let block = i == 0 && !matches!(self.caster.hands[0].equipped(), Equipped::Spell(_));
                    let edge = self.caster.hands[i].edge(down);
                    if block {
                        you.swing.set_block(down, *you.last_pose);
                    } else {
                        match edge {
                            HandEdge::SwordPress => you.swing.primary_with_flick(*you.last_pose, feet, flick),
                            HandEdge::SwordRelease => you.swing.release_with_flick(flick),
                            HandEdge::Release(spell) => pending[i].push(spell),
                            HandEdge::None => {}
                        }
                    }
                }
                Edge::Flick(side) if matches!(self.caster.hands[1].equipped(), Equipped::Sword) => you.swing.primary_flick(side, *you.last_pose),
                Edge::Jab if self.has_sword() => you.swing.thrust_press(*you.last_pose),
                Edge::Cancel => { self.cancel(you); pending.iter_mut().for_each(Vec::clear); }
                _ => {}
            }
        }
        self.edges = queue;
        pending
    }

    pub fn tick(&mut self, b: &mut Bandit, you: &mut fight::You, ground: &Collision, tune: &Tuning, aim: [V3; 2]) -> Vec<fight::Event> {
        self.tick_scene(Scene::Fight(b), you, ground, tune, aim)
    }

    pub fn tick_unopposed(&mut self, avatar: &mut crate::interiors::IndoorAvatar, you: &mut fight::You,
        ground: &Collision, tune: &Tuning, aim: [V3; 2]) -> Vec<fight::Event> {
        self.tick_scene(Scene::Unopposed(avatar), you, ground, tune, aim)
    }

    fn tick_scene(&mut self, mut scene: Scene<'_>, you: &mut fight::You, ground: &Collision, tune: &Tuning,
        aim: [V3; 2]) -> Vec<fight::Event> {
        let pending = self.edges(you);
        let dead = matches!(&scene, Scene::Fight(b) if b.fight.as_ref().is_some_and(|f| f.you_down()));
        if dead { self.cancel(you); }
        let mut mana = self.caster.magicka;
        let poses = std::array::from_fn(|i| {
            let hand = &self.caster.hands[i];
            self.release[i] = self.release[i].and_then(|age| (age + 1 < RELEASE_TICKS).then_some(age + 1));
            for spell in &pending[i] {
                if !dead && mana >= spell.cost() {
                    self.release[i] = Some(0);
                    mana -= spell.cost();
                }
            }
            match hand.equipped() {
                Equipped::Empty => HandPose::Empty,
                Equipped::Sword => HandPose::Sword,
                Equipped::Spell(s) => match (hand.charge(), self.release[i]) {
                    (Some(age), _) => HandPose::SpellCharge((age + 1).min(s.charge_ticks()) as f32 / s.charge_ticks().max(1) as f32),
                    (_, Some(age)) => HandPose::SpellRelease(age as f32 / RELEASE_TICKS as f32),
                    _ => HandPose::SpellIdle,
                },
            }
        });
        let sword_hand = self.caster.hands.iter().position(|h| matches!(h.equipped(), Equipped::Sword));
        let equipped = sword_hand.is_some();
        let regrip = equipped && self.blade_hand != sword_hand;
        self.blade_hand = sword_hand;
        let mut events = match &mut scene {
            Scene::Fight(b) => {
                if let Some(p) = &mut b.player { p.set_hands(poses, aim); }
                b.rd.phys.bodies[b.sword.body].radius = if equipped { tune.sword.radius } else { 0.0 };
                for k in b.sword.pairs.clone() { b.rd.phys.self_pairs[k].2 = if equipped { 0.0 } else { 1e3 }; }
                if let Some(f) = &b.fight { f.enable_clash(&mut b.rd, equipped); }
                fight::tick_with_equip(b, you, ground, tune, DT, regrip)
            }
            Scene::Unopposed(a) => {
                a.player.set_hands(poses, aim);
                a.rig.phys.bodies[a.blade.body].radius = if equipped { tune.sword.radius } else { 0.0 };
                a.tick_with_equip(you, ground, tune, DT, regrip)
            }
        };
        if events.iter().any(|e| matches!(e, fight::Event::Restart)) {
            self.reset();
            return events;
        }
        let tune_magic = tune.magic();
        if self.bolts.is_empty() && self.bursts.is_empty() && self.origin.distance_squared(you.body.feet(1.0)) > 64.0 * 64.0 {
            self.origin = you.body.feet(1.0);
        }
        let mut spent = false;
        let need_palms = self.caster.hands.iter().any(|h| matches!(h.equipped(), Equipped::Spell(_)))
            || pending.iter().any(|v| !v.is_empty());
        let (player, rig, blade) = match &scene {
            Scene::Fight(b) => (b.player.as_ref(), &b.rd, &b.sword),
            Scene::Unopposed(a) => (Some(&a.player), &a.rig, &a.blade),
        };
        if let Some(p) = player.filter(|_| need_palms) {
            let basis = you.cut_aim.render(crate::sword::view_basis(you.cam_yaw, you.cam_pitch), 1.0);
            let yaw = crate::player_body::heading(basis);
            let feet = you.body.feet(1.0);
            let (g, q) = blade.pose(rig, 1.0);
            let pose = p.pose(feet, yaw, rig.origin, g, q, 1.0).0;
            self.palms = p.hand_inputs(&pose, feet, yaw, self.origin);
            if !dead {
                for (i, spells) in pending.into_iter().enumerate() {
                    for spell in spells {
                        let cost = spell.cost();
                        match self.caster.launch(spell, self.palms[i], tune_magic) {
                            Action::Cast(bolt) => { self.bolts.push(bolt); spent = true; }
                            Action::InsufficientMagicka => events.push(fight::Event::LowMagicka { cost, available: self.caster.magicka }),
                            _ => {}
                        }
                    }
                }
            }
        } else if !dead && pending.iter().any(|spells| !spells.is_empty()) {
            events.push(fight::Event::NoCastingHands);
        }
        self.caster.advance(tune_magic, spent);
        for burst in &mut self.bursts { burst.age_ticks += 1; }
        self.bursts.retain(|burst| (burst.age_ticks as f32) * DT < crate::gpu::IMPACT_LIFETIME);
        if !self.bolts.is_empty() {
            self.parts.clear();
            if let Scene::Fight(b) = &scene {
                self.parts.extend(b.rd.body_bone.iter().enumerate().filter_map(|(i, bone)| bone.map(|_| i)));
            }
            let world = ragdoll::Ground { coll: ground, origin: self.origin };
            for bolt in &mut self.bolts {
                let impact = match &mut scene {
                    Scene::Fight(b) => {
                        let mut actors = [Actor { id: actors::BANDIT, parts: &self.parts, physics: &mut b.rd.phys,
                            offset: to_local(self.origin, b.rd.origin) }];
                        bolt.tick(&world, &mut actors, tune_magic.splash_impulse_ratio)
                    }
                    Scene::Unopposed(_) => bolt.tick(&world, &mut [], tune_magic.splash_impulse_ratio),
                };
                if let Some(impact) = impact {
                    if let Scene::Fight(b) = &mut scene {
                        for hit in &impact.hits {
                            if let Some(f) = &mut b.fight {
                                if f.apply_magic_hit(&mut b.rd, hit, tune) { events.push(fight::Event::FoeDown); }
                            } else { b.rd.soften(hit.impulse.len() / tune.stance.hit_reference); }
                        }
                    }
                    self.bursts.push(Burst { impact, direction: bolt.body().v.norm_or(V3::Y), spell: bolt.spell().clone(),
                        seed: bolt.visual_seed, age_ticks: 0 });
                }
            }
            self.bolts.retain(Bolt::active);
        }
        events
    }

    pub fn blade_in_right_guard(&mut self) { self.blade_hand = Some(1); }

    /// Crossing a door carries equipment, mana and regeneration delay into a new local frame.
    pub fn enter_scene(&mut self, origin: Vec3) {
        self.blade_in_right_guard();
        self.origin = origin;
        for hand in &mut self.caster.hands { hand.cancel(); }
        // Keep pending equipment choices across a door, discard old-space attack commands.
        self.edges.retain(|edge| matches!(edge, Edge::Equip(..)));
        self.bolts.clear();
        self.bursts.clear();
        self.release = [None; 2];
        self.palms = [Input::default(); 2];
    }

    /// Effects and resources belong to this round. The player's chosen kit survives a restart.
    pub fn reset(&mut self) {
        let mut fresh = Caster::new(actors::PLAYER, POOL, SEED);
        for (dst, src) in fresh.hands.iter_mut().zip(&self.caster.hands) { dst.equip(src.equipped().clone()); }
        self.caster = fresh;
        self.edges.clear();
        self.bolts.clear();
        self.bursts.clear();
        self.release = [None; 2];
    }
}

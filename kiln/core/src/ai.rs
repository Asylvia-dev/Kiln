//! A sword fighter's mind: what he sees of the fight in, what his hands and feet do out. Pure and
//! deterministic like the rest of the sim (fixed tick, seeded randomness, no clocks), so a fight
//! replays bit for bit and a check can script one.
//!
//! The rules follow what makes melee AI readable and fair in For Honor, Bannerlord, Kingdom Come
//! and Chivalry 2 (see docs/DECISIONS.md):
//! - **He reads you late.** Your swing reaches him through a human reaction delay, never the
//!   tick you press.
//! - **He answers with a roll, not a lookup.** A threat is blocked, stepped back from, or missed
//!   by chance, so he can be beaten by timing and variety.
//! - **His attacks telegraph.** Each has a visible wind-up of its own length, and he varies
//!   direction and timing so you have to watch rather than memorise.
//! - **He keeps distance with his feet.** He closes, holds a fighting range, drifts sideways,
//!   steps in to strike and out after.
//! - **He punishes openings.** A miss, a blocked blow or a stagger on your side invites a quicker
//!   attack. Between his own attacks he rests, so the rhythm leaves you room.
//!
//! The fighter's body executes the plan: the same swing state machine and physical sword as the
//! player, driven through its input calls.

use crate::rng::Rng;
use crate::swing::CutSide;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Attack {
    Cut(CutSide),
    Thrust,
    Overhead,
}

/// What a fighter's body shows this tick, read from its swing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Read {
    /// Drawing back for a strike.
    pub winding: bool,
    pub striking: bool,
    pub heavy: bool,
    /// Guard raised.
    pub guarding: bool,
    /// Recovering from a miss or a stopped blow, or reeling from a hit: an opening.
    pub exposed: bool,
    pub down: bool,
}

/// What he knows this tick. His own state is exact; the foe's comes through `Read`, which the
/// brain delays by his reaction time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Senses {
    /// Horizontal distance between the two fighters' feet (m).
    pub dist: f32,
    pub foe: Read,
    /// His sword is at guard and free to start something.
    pub ready: bool,
    /// His swing is preparing, winding up or striking.
    pub attacking: bool,
    pub striking: bool,
    /// Physics has him: a hard hit knocked him off balance.
    pub staggered: bool,
    pub down: bool,
    /// The straight walk to the foe is cut off (a fence, a wall): he is following a path round,
    /// `dist` is that path's length and `sight` the straight distance, by which he notices you.
    pub blocked: bool,
    pub sight: f32,
}

/// What his body should do this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Act {
    /// Footwork as a share of his walking speed, along his facing and to his right.
    pub forward: f32,
    pub strafe: f32,
    /// Start this attack now.
    pub start: Option<Attack>,
    /// Seconds the started attack's wind-up lasts: his telegraph.
    pub telegraph: f32,
    /// Keep the attack held (an overhead's charge).
    pub hold: bool,
    pub block: bool,
    /// Turn toward the foe. Off once a strike is committed, so a sidestep can beat it.
    pub face: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plan {
    Approach,
    Spacing,
    Windup,
    Strike,
    Recover,
    Guard,
    Evade,
    Reel,
    Down,
    /// The foe is down: he lowers his sword and waits.
    Stand,
}

/// His habits. Seconds, metres, chances 0..1.
#[derive(Clone, Copy, Debug)]
pub struct AiTune {
    /// Distance he likes to fight from.
    pub engage: f32,
    /// Distance he starts a cut from; he steps in to it while winding up.
    pub reach: f32,
    /// Closer than this he backs off.
    pub too_close: f32,
    /// He answers attacks started within this distance.
    pub defend_range: f32,
    /// Delay before your swing registers with him.
    pub reaction: f32,
    pub block_chance: f32,
    pub evade_chance: f32,
    /// How long he keeps his guard up after the threat has passed.
    pub guard_hold: f32,
    /// How long a step back lasts.
    pub evade_time: f32,
    /// Wind-up of his attacks, and how far it varies either way.
    pub telegraph: f32,
    pub telegraph_spread: f32,
    /// The quicker wind-up when he punishes an opening.
    pub press_telegraph: f32,
    pub press_chance: f32,
    pub heavy_chance: f32,
    pub thrust_chance: f32,
    /// How long he holds an overhead past the moment it turns heavy.
    pub heavy_hold: f32,
    /// Rest between his own attacks.
    pub rest_min: f32,
    pub rest_max: f32,
    /// How long he backs off after a strike.
    pub recover_step: f32,
    /// Sideways drift while spacing, as a share of walking speed.
    pub strafe: f32,
    /// Farther away than this he loses interest and waits where he is.
    pub aggro: f32,
    /// Once he has engaged, how far he follows before he gives up.
    pub give_up: f32,
}

impl Default for AiTune {
    fn default() -> Self {
        AiTune {
            engage: 2.0, reach: 1.45, too_close: 1.0, defend_range: 2.6, reaction: 0.22,
            block_chance: 0.5, evade_chance: 0.2, guard_hold: 0.35, evade_time: 0.4,
            telegraph: 0.42, telegraph_spread: 0.12, press_telegraph: 0.3, press_chance: 0.7,
            heavy_chance: 0.2, thrust_chance: 0.12, heavy_hold: 0.25, rest_min: 0.9, rest_max: 2.0,
            recover_step: 0.35, strafe: 0.35, aggro: 12.0, give_up: 30.0,
        }
    }
}

/// How he answered the threats he saw and what he started: for checks and tuning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub threats: u32,
    pub blocks: u32,
    pub evades: u32,
    pub attacks: u32,
    pub presses: u32,
}

const MEMORY: usize = 64;

pub struct Brain {
    pub tune: AiTune,
    pub plan: Plan,
    pub tally: Tally,
    rng: Rng,
    timer: f32,
    rest: f32,
    seen: [Read; MEMORY],
    tick: u32,
    strafe: f32,
    strafe_timer: f32,
    threat_seen: bool,
    exposure_seen: bool,
    last_side: Option<CutSide>,
    hold_left: f32,
    /// He has taken you on (within `aggro`) and follows until `give_up`.
    engaged: bool,
}

impl Brain {
    pub fn new(seed: u32, tune: AiTune) -> Brain {
        let mut rng = Rng::new(seed);
        let rest = rng.range(tune.rest_min, tune.rest_max) * 0.5;
        Brain {
            tune, plan: Plan::Approach, tally: Tally::default(), rng, timer: 0.0, rest,
            seen: [Read::default(); MEMORY], tick: 0, strafe: 0.0, strafe_timer: 0.0,
            threat_seen: false, exposure_seen: false, last_side: None, hold_left: 0.0, engaged: false,
        }
    }

    /// The foe as he perceives it now: as it was `reaction` seconds ago.
    fn perceived(&self, dt: f32) -> Read {
        let delay = ((self.tune.reaction / dt + 0.5) as u32).min(MEMORY as u32 - 1);
        if self.tick <= delay { return Read::default(); }
        self.seen[((self.tick - 1 - delay) as usize) % MEMORY]
    }

    fn choose(&mut self) -> Attack {
        let r = self.rng.next();
        if r < self.tune.heavy_chance { return Attack::Overhead; }
        if r < self.tune.heavy_chance + self.tune.thrust_chance { return Attack::Thrust; }
        let pick = |x: f32| if x < 0.4 { CutSide::Left } else if x < 0.8 { CutSide::Right } else { CutSide::Down };
        let mut side = pick(self.rng.next());
        if Some(side) == self.last_side { side = pick(self.rng.next()); }
        self.last_side = Some(side);
        Attack::Cut(side)
    }

    fn start(&mut self, act: &mut Act, attack: Attack, telegraph: f32) {
        act.start = Some(attack);
        act.telegraph = telegraph.max(0.15);
        self.hold_left = if attack == Attack::Overhead { self.tune.heavy_hold + telegraph * 0.5 } else { 0.0 };
        act.hold = self.hold_left > 0.0;
        self.plan = Plan::Windup;
        self.timer = telegraph + self.tune.heavy_hold + 1.0;
        self.tally.attacks += 1;
    }

    /// One tick: what he does about what he senses.
    pub fn think(&mut self, s: &Senses, dt: f32) -> Act {
        self.seen[(self.tick as usize) % MEMORY] = s.foe;
        self.tick = self.tick.wrapping_add(1);
        self.timer -= dt;
        self.rest -= dt;
        self.strafe_timer -= dt;
        let foe = self.perceived(dt);
        let t = self.tune;
        let mut act = Act { face: true, ..Act::default() };
        if s.down {
            self.plan = Plan::Down;
            return Act::default();
        }
        // You are down, or gone: he lowers his sword and waits. A strike already under way finishes.
        let busy = matches!(self.plan, Plan::Windup | Plan::Strike) && s.attacking;
        let far = if self.engaged { s.dist > t.give_up } else { (if s.blocked { s.sight } else { s.dist }) > t.aggro };
        if s.foe.down || (far && !busy) {
            self.plan = Plan::Stand;
            self.engaged = false;
            return act;
        }
        self.engaged = true;
        if s.staggered {
            // His body is busy staying upright. Nothing is decided until he has it back.
            self.plan = Plan::Reel;
            self.hold_left = 0.0;
            return Act::default();
        }
        if matches!(self.plan, Plan::Reel | Plan::Stand | Plan::Down) {
            self.plan = Plan::Spacing;
            self.rest = self.rest.max(t.rest_min * 0.6);
        }
        if s.blocked && !busy {
            // Round the obstacle first: there is nothing to cut at or guard against through it.
            self.plan = Plan::Approach;
            self.threat_seen = false;
            act.forward = 1.0;
            return act;
        }

        // Defence: answer each attack he sees once, unless his own strike is already committed.
        let threat = (foe.winding || foe.striking) && s.dist < t.defend_range;
        if !threat { self.threat_seen = false; }
        if threat && !self.threat_seen && !s.striking {
            self.threat_seen = true;
            self.tally.threats += 1;
            let r = self.rng.next();
            if r < t.block_chance {
                self.plan = Plan::Guard;
                self.timer = t.guard_hold;
                self.tally.blocks += 1;
            } else if r < t.block_chance + t.evade_chance {
                self.plan = Plan::Evade;
                self.timer = t.evade_time;
                self.tally.evades += 1;
            }
        }
        if !foe.exposed { self.exposure_seen = false; }

        // Footwork that holds his fighting distance, drifting sideways now and then.
        if self.strafe_timer <= 0.0 {
            self.strafe_timer = self.rng.range(0.8, 2.2);
            let r = self.rng.next();
            self.strafe = if r < 0.35 { -1.0 } else if r < 0.7 { 1.0 } else { 0.0 };
        }
        let spacing = |d: f32| {
            if d < t.too_close { -0.8 } else { ((d - t.engage) * 1.6).clamp(-0.7, 0.7) }
        };

        match self.plan {
            Plan::Guard => {
                act.block = true;
                act.forward = spacing(s.dist).min(0.0) * 0.5;
                if threat { self.timer = self.timer.max(t.guard_hold); }
                if self.timer <= 0.0 { self.plan = Plan::Spacing; }
            }
            Plan::Evade => {
                act.forward = -1.0;
                act.strafe = self.strafe * 0.4;
                if self.timer <= 0.0 { self.plan = Plan::Spacing; }
            }
            Plan::Windup => {
                act.forward = ((s.dist - t.reach) * 2.0).clamp(-0.4, 0.8);
                self.hold_left -= dt;
                act.hold = self.hold_left > 0.0;
                if s.striking {
                    self.plan = Plan::Strike;
                } else if (!s.attacking && s.ready) || self.timer <= 0.0 {
                    self.plan = Plan::Recover;
                    self.timer = t.recover_step;
                }
            }
            Plan::Strike => {
                act.face = false;
                act.forward = 0.25;
                if !s.striking {
                    self.plan = Plan::Recover;
                    self.timer = t.recover_step;
                }
            }
            Plan::Recover => {
                act.forward = -0.5;
                if self.timer <= 0.0 && s.ready {
                    self.plan = Plan::Spacing;
                    self.rest = self.rng.range(t.rest_min, t.rest_max);
                }
            }
            Plan::Approach | Plan::Spacing | Plan::Reel | Plan::Stand | Plan::Down => {
                if s.dist > t.engage + 0.6 {
                    self.plan = Plan::Approach;
                    act.forward = if s.dist > 4.0 { 1.0 } else { 0.75 };
                } else {
                    self.plan = Plan::Spacing;
                    act.forward = spacing(s.dist);
                    act.strafe = self.strafe * t.strafe;
                }
                let in_range = s.dist <= t.reach + 0.6;
                if s.ready && in_range && foe.exposed && !self.exposure_seen {
                    self.exposure_seen = true;
                    if self.rng.next() < t.press_chance {
                        self.tally.presses += 1;
                        let attack = self.choose();
                        let telegraph = t.press_telegraph;
                        self.start(&mut act, attack, telegraph);
                        return act;
                    }
                }
                if s.ready && in_range && self.rest <= 0.0 && !foe.striking {
                    let attack = self.choose();
                    let telegraph = t.telegraph + t.telegraph_spread * (2.0 * self.rng.next() - 1.0);
                    self.start(&mut act, attack, telegraph);
                }
            }
        }
        act
    }

    /// Mix the RNG, plan, timers, strafe, tick, attack and block counts, and engagement flag.
    pub fn hash(&self) -> u32 {
        let mut h = self.rng.s ^ (self.plan as u32).wrapping_mul(0x9e37_79b9);
        for v in [self.timer, self.rest, self.strafe, self.strafe_timer, self.hold_left] {
            h = h.rotate_left(5) ^ v.to_bits();
        }
        h ^ self.tick.wrapping_mul(2_654_435_761) ^ (self.tally.attacks << 8) ^ self.tally.blocks ^ ((self.engaged as u32) << 31)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::DT;

    /// A foe who attacks every 1.5 s from 1.6 m away, and whose swings take 0.6 s.
    fn scripted(tick: u32) -> Senses {
        let phase = tick % 90;
        let foe = Read { winding: (10..20).contains(&phase), striking: (20..30).contains(&phase), exposed: (30..46).contains(&phase), ..Read::default() };
        Senses { dist: 1.6, foe, ready: true, ..Senses::default() }
    }

    fn run(seed: u32, ticks: u32) -> (u32, Tally) {
        let mut b = Brain::new(seed, AiTune::default());
        for t in 0..ticks {
            let mut s = scripted(t);
            // His own swing: busy for a while after each attack he starts.
            s.ready = b.plan != Plan::Windup;
            b.think(&s, DT);
        }
        (b.hash(), b.tally)
    }

    #[test]
    fn same_seed_same_mind() {
        assert_eq!(run(11, 3000), run(11, 3000));
        assert_ne!(run(11, 3000).0, run(12, 3000).0);
    }

    #[test]
    fn he_closes_distance_and_backs_off_when_crowded() {
        let mut b = Brain::new(1, AiTune::default());
        let far = b.think(&Senses { dist: 6.0, ready: true, ..Senses::default() }, DT);
        assert!(far.forward > 0.9 && b.plan == Plan::Approach);
        let near = b.think(&Senses { dist: 0.6, ready: true, ..Senses::default() }, DT);
        assert!(near.forward < -0.5);
        let gone = b.think(&Senses { dist: 31.0, ready: true, ..Senses::default() }, DT);
        assert!(gone.forward == 0.0 && gone.start.is_none() && b.plan == Plan::Stand, "he lets a distant foe go");
    }

    #[test]
    fn once_engaged_he_follows_until_his_give_up_range() {
        let tune = AiTune::default();
        let mut b = Brain::new(1, tune);
        let far = b.think(&Senses { dist: tune.aggro + 5.0, ready: true, ..Senses::default() }, DT);
        assert!(far.forward == 0.0 && b.plan == Plan::Stand, "a foe beyond aggro range is left alone");
        b.think(&Senses { dist: 6.0, ready: true, ..Senses::default() }, DT);
        let chase = b.think(&Senses { dist: tune.aggro + 5.0, ready: true, ..Senses::default() }, DT);
        assert!(chase.forward > 0.9 && b.plan == Plan::Approach, "once engaged he follows past aggro range");
        let lost = b.think(&Senses { dist: tune.give_up + 1.0, ready: true, ..Senses::default() }, DT);
        assert!(lost.forward == 0.0 && b.plan == Plan::Stand, "past give-up range he stops");
        let again = b.think(&Senses { dist: tune.aggro + 5.0, ready: true, ..Senses::default() }, DT);
        assert!(again.forward == 0.0 && b.plan == Plan::Stand, "and needs you within aggro range again");
    }

    #[test]
    fn blocked_he_walks_the_path_and_starts_nothing() {
        let mut b = Brain::new(3, AiTune { rest_min: 0.0, rest_max: 0.0, ..AiTune::default() });
        for _ in 0..120 {
            let act = b.think(&Senses { dist: 14.0, sight: 1.2, ready: true, blocked: true, ..Senses::default() }, DT);
            assert!(act.start.is_none() && !act.block && act.forward == 1.0, "no attack through a fence");
        }
        let open = b.think(&Senses { dist: 1.2, ready: true, ..Senses::default() }, DT);
        assert!(open.forward < 1.0, "in the open at 1.2 m he fights");
    }

    #[test]
    fn he_reads_a_swing_only_after_his_reaction_time() {
        let tune = AiTune { block_chance: 1.0, evade_chance: 0.0, rest_min: 99.0, rest_max: 99.0, ..AiTune::default() };
        let mut b = Brain::new(3, tune);
        let calm = Senses { dist: 1.8, ready: true, ..Senses::default() };
        for _ in 0..30 { b.think(&calm, DT); }
        let swing = Senses { foe: Read { winding: true, ..Read::default() }, ..calm };
        let mut first = None;
        for t in 0..40 {
            if b.think(&swing, DT).block && first.is_none() { first = Some(t); }
        }
        let ticks = first.expect("never blocked");
        let delay = ticks as f32 * DT;
        assert!(delay >= tune.reaction - DT && delay <= tune.reaction + 2.0 * DT, "blocked after {delay} s");
    }

    #[test]
    fn he_blocks_some_and_steps_back_from_some() {
        let (_, tally) = run(5, 60 * 120);
        assert!(tally.threats > 40, "{tally:?}");
        let share = tally.blocks as f32 / tally.threats as f32;
        let evade = tally.evades as f32 / tally.threats as f32;
        assert!(share > 0.3 && share < 0.7, "{tally:?}");
        assert!(evade > 0.08 && evade < 0.35, "{tally:?}");
        assert!(tally.attacks > 10 && tally.presses > 0, "{tally:?}");
    }

    #[test]
    fn his_attacks_vary_and_telegraph() {
        let mut b = Brain::new(9, AiTune { rest_min: 0.1, rest_max: 0.2, ..AiTune::default() });
        let (mut kinds, mut times) = (Vec::new(), Vec::new());
        for _ in 0..6000 {
            let act = b.think(&Senses { dist: 1.4, ready: true, ..Senses::default() }, DT);
            if let Some(a) = act.start { kinds.push(a); times.push(act.telegraph); }
            if b.plan == Plan::Windup { b.plan = Plan::Recover; }
        }
        assert!(kinds.len() > 20);
        for k in [Attack::Overhead, Attack::Thrust, Attack::Cut(CutSide::Left), Attack::Cut(CutSide::Right), Attack::Cut(CutSide::Down)] {
            assert!(kinds.contains(&k), "never chose {k:?}");
        }
        let (lo, hi) = times.iter().fold((f32::MAX, 0f32), |(a, b), &t| (a.min(t), b.max(t)));
        assert!(lo >= 0.29 && hi <= 0.55 && hi - lo > 0.1, "telegraphs {lo}..{hi}");
    }
}

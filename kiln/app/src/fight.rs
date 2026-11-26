//! The fight. The bandit is built like the player: the core's movement for his feet, the
//! player's installed clips and swing state machine for his sword arm (an AI in place of the
//! mouse), and the same physical sword in the same physics world. His physical body tracks that
//! animated pose and takes blows through physics. The player's body is a set of capsules his blade
//! can land on. One health rule covers both fighters, and a death restarts the fight.
//!
//! The game window and the `--body` fight checks run the same [`tick`].

use crate::collision::Collision;
use crate::gpu::Gpu;
use crate::player_body::{self, PlayerBody};
use crate::ragdoll::{Ragdoll, Stance, Track};
use crate::sword::{self, Sword};
use crate::tuning::Tuning;
use crate::{to_local, Bandit, Body, DT};
use glam::{Mat4, Vec3};
use kiln_core::ai::{Act, AiTune, Attack, Brain, Read, Senses};
use kiln_core::health::{DamageTune, Health, Zone};
use kiln_core::m::*;
use kiln_core::swing::{CutAim, Dir, Footwork, Phase, Pose, Swing};
use kiln_formats::UNIT_M;

/// How the fight plays. Seconds, metres, N·s.
#[derive(Clone, Copy, Debug)]
pub struct FightTune {
    pub ai: AiTune,
    pub damage: DamageTune,
    pub track: Track,
    /// His walking speed in a fight (m/s).
    pub walk: f32,
    /// How fast he turns to face you (rad/s).
    pub turn_rate: f32,
    /// A blow this hard (contact impulse) staggers whoever takes it; a heavy one always does.
    pub stagger_blow: f32,
    /// Shortest stagger (s); it lasts until the body has its tone back.
    pub stagger_time: f32,
    /// Muscle softness above which a staggered body is still reeling.
    pub reel_soft: f32,
    /// Push on the struck fighter's feet (m/s per N·s of blow).
    pub knockback: f32,
    /// Seconds after a death before the fight starts over.
    pub restart: f32,
    /// Height above your feet (m) he watches while guarding: where his raised blade goes.
    pub guard_height: f32,
    /// How quickly both bodies' hips settle to what their boots need (rad/s), and the deepest
    /// crouch they start toward for a boot that has yet to land (m).
    pub hip_spring: f32,
    pub landing_crouch: f32,
    pub landing_margin: f32,
    /// Your fall: how tightly the camera follows your head (rad/s), how far above it the view
    /// settles (m) and over how many seconds.
    pub fallen_follow: f32,
    pub fallen_lift: f32,
    pub fallen_settle: f32,
}

impl Default for FightTune {
    fn default() -> Self {
        FightTune {
            ai: AiTune::default(), damage: DamageTune::default(), track: Track::default(), walk: 3.0,
            turn_rate: 5.0, stagger_blow: 16.0, stagger_time: 0.55, reel_soft: 0.25, knockback: 0.05,
            restart: 4.0, guard_height: 1.8, hip_spring: 16.0, landing_crouch: 0.2, landing_margin: 0.05,
            fallen_follow: 12.0, fallen_lift: 0.3, fallen_settle: 0.6,
        }
    }
}

/// What happened this tick that the window turns into sound, hit-stop and camera kick.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// A strike began. `pan` is from the player's view (-1 left, 1 right).
    Swing { yours: bool, dir: Dir, heavy: bool, pan: f32 },
    /// A blade landed on a body. `strength` 0..1.5 scales hit-stop, kick and volume. `kick` is
    /// the camera jolt direction (right, up) for a blow you gave or took.
    Landed { yours: bool, strength: f32, leather: bool, pan: f32, kick: (f32, f32) },
    /// Blade on blade.
    Clash { strength: f32, pan: f32 },
    /// You were knocked off balance: your swing is cut short and your feet pushed.
    YouStaggered,
    LowMagicka { cost: f32, available: f32 },
    NoCastingHands,
    FoeDown,
    YouDown,
    Restart,
}

/// The player's side of a tick: their already-stepped feet, their swing and aim.
pub struct You<'a> {
    pub body: &'a mut Body,
    pub swing: &'a mut Swing,
    pub cut_aim: &'a mut CutAim,
    pub last_pose: &'a mut Pose,
    /// This swing has landed (hit-stop and kick happen once per swing).
    pub landed: &'a mut bool,
    pub cam_yaw: f32,
    pub cam_pitch: f32,
    /// The sprint key was held this tick.
    pub sprint_held: bool,
}

/// The bandit as a fighter.
pub struct Foe {
    /// His feet: the core's movement on the same ground as yours.
    pub walker: Body,
    /// His installed clips, gait and drawn body (the bandit's own armour).
    pub anim: PlayerBody,
    pub swing: Swing,
    pub sword: Sword,
    pub brain: Brain,
    pub health: Health,
    pub yaw: f32,
    /// His facing at the previous tick, for drawing between ticks.
    prev_yaw: f32,
    pitch: f32,
    carry: sword::Carry,
    last_pose: Pose,
    holding: bool,
    /// The animated pose (character space at his feet and yaw) and the matching physical targets.
    pose: Vec<Mat4>,
    targets: Vec<(V3, Q)>,
    /// A hard blow has him: the AI is locked out until the shortest stagger (`reel` seconds left)
    /// is over and his body has its tone back.
    pub staggered: bool,
    reel: f32,
    /// This strike of his has landed.
    landed: bool,
    pub act: Act,
    pub sword_ids: Vec<usize>,
}

pub struct Fight {
    pub foe: Foe,
    pub you: Health,
    /// Your capsules in his physics world: (body, skeleton bone, capsule centre in the bone frame).
    hitbox: Vec<(usize, usize, V3)>,
    /// The self-pair index of his blade against yours.
    clash: usize,
    /// Seconds since a fighter fell, and whether it was you.
    pub over: Option<(f32, bool)>,
    /// You are reeling from a blow (seconds left).
    pub your_reel: f32,
    pub round: u32,
    /// The last blow that landed: (yours, body part, contact impulse N·s, health it took).
    pub last_blow: Option<(bool, String, f32, f32)>,
    /// A scripted attack for him to make next, and how long to hold it (checks).
    pub order: Option<(Attack, f32)>,
    order_hold: f32,
    /// Your body once you fall (built on the first tick, dormant until then).
    pub collapse: Option<crate::collapse::Collapse>,
    /// Put your sword back in your hand on the next tick (after a round you fell in).
    rearm: bool,
    /// The blow that killed you: your capsule in his world, its impulse and where.
    blow_on_you: Option<(usize, V3, V3)>,
    /// His way round a fence or a wall to you, over Skyrim's navigation mesh.
    pub pursuit: crate::pursuit::Pursuit,
    seed: u32,
    home: (Vec3, f32),
}

fn pos(m: Mat4) -> Vec3 {
    m.w_axis.truncate()
}

fn kv(v: Vec3) -> V3 {
    v3(v.x, v.y, v.z)
}

/// Physical frames for each body of `rd` from a skeleton pose in character space at `feet` / `yaw`.
pub(crate) fn body_frames(rd: &Ragdoll, pose: &[Mat4], feet: Vec3, yaw: f32, out: &mut Vec<(V3, Q)>) {
    let turn = Q::axis_angle(V3::Z, yaw);
    let base = to_local(rd.origin, feet);
    out.clear();
    for (i, bone) in rd.body_bone.iter().enumerate() {
        out.push(match bone {
            Some(b) => {
                let q = crate::ragdoll::to_q(&pose[*b]);
                (base + turn.rotate(kv(pos(pose[*b])) * UNIT_M + q.rotate(rd.mid[i])), turn * q)
            }
            None => (rd.phys.bodies[i].x, rd.phys.bodies[i].q),
        });
    }
}

/// A physical body's pose as a drawable skeleton in character space at `feet` / `yaw`: bones with
/// a body take it, the rest (fingers, twist bones) keep their animated offset from their parent.
pub fn physical_pose(rd: &Ragdoll, ch: &crate::body::Character, anim: &[Mat4], feet: Vec3, yaw: f32, alpha: f32) -> Vec<Mat4> {
    let to_anim = crate::char_model(feet, yaw).inverse() * rd.model();
    let mut driven = vec![None; anim.len()];
    for (bi, bone) in rd.body_bone.iter().enumerate() {
        if let Some(b) = bone { driven[*b] = Some(bi); }
    }
    let mut physical = anim.to_vec();
    for i in 0..anim.len() {
        physical[i] = match driven[i] {
            Some(bi) => {
                let (x, q) = rd.body_pose(bi, alpha);
                let origin = x - q.rotate(rd.mid[bi]);
                let mut m = Mat4::from_mat3(crate::ragdoll::q_to_mat3(q));
                m.w_axis = (Vec3::new(origin.x, origin.y, origin.z) / UNIT_M).extend(1.0);
                to_anim * m
            }
            None => match ch.skel.parent[i] {
                Some(p) => physical[p] * (anim[p].inverse() * anim[i]),
                None => anim[i],
            },
        };
    }
    physical
}

fn interpolate(a: Mat4, b: Mat4, t: f32) -> Mat4 {
    if t <= 0.0 { return a; }
    if t >= 1.0 { return b; }
    let (sa, qa, pa) = a.to_scale_rotation_translation();
    let (sb, qb, pb) = b.to_scale_rotation_translation();
    Mat4::from_scale_rotation_translation(sa.lerp(sb, t), qa.slerp(qb, t), pa.lerp(pb, t))
}

fn wrap(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    a - t * ((a + std::f32::consts::PI) / t).floor()
}

/// What a swing shows to the other fighter.
fn read(s: &Swing, reeling: bool, down: bool) -> Read {
    let recovering = s.phase == Phase::Rebound || (s.phase == Phase::Recover && s.phase_elapsed() < 0.5 * s.recovery_duration());
    Read {
        winding: matches!(s.phase, Phase::Prepare | Phase::Windup { .. }),
        striking: s.striking(),
        heavy: s.heavy(),
        guarding: s.block_engaged(),
        exposed: recovering || reeling,
        down,
    }
}

impl Foe {
    fn eye(&self) -> Vec3 {
        self.walker.eye(1.0)
    }
}

impl Fight {
    /// The bandit as a fighter at `home` (render feet) facing `yaw`, in the physics world `rd`
    /// that already holds your sword.
    pub fn load(arch: &kiln_formats::bsa::Archives, ground: &Collision, home: Vec3, yaw: f32, t: &Tuning, seed: u32) -> Result<Fight, String> {
        let anim = PlayerBody::load_kit(arch, crate::BANDIT)?;
        let mut walker = Body::at(ground, home.x, home.y, home.z);
        walker.streaming = true;
        let mut swing = Swing::new();
        swing.tune = t.swing;
        let brain = Brain::new(seed, t.fight.ai);
        // The sword is attached by `install`; this placeholder is replaced there.
        let foe = Foe {
            walker, anim, swing, sword: Sword::detached(), brain, health: Health::new(t.fight.damage.max), yaw, prev_yaw: yaw, pitch: 0.0,
            carry: Default::default(), last_pose: kiln_core::swing::guard(), holding: false, pose: Vec::new(),
            targets: Vec::new(), staggered: false, reel: 0.0, landed: false, act: Act::default(), sword_ids: Vec::new(),
        };
        Ok(Fight { foe, you: Health::new(t.fight.damage.max), hitbox: Vec::new(), clash: 0, over: None, your_reel: 0.0, round: 0, last_blow: None, order: None, order_hold: 0.0, collapse: None, rearm: false, blow_on_you: None, pursuit: Default::default(), seed, home: (home, yaw) })
    }

    /// Puts his sword and your body capsules into a freshly built `rd` (at load, after R and on
    /// every restart). `yours` is your sword's body in it.
    pub fn install(&mut self, rd: &mut Ragdoll, ground: &Collision, yours: usize, t: &Tuning) {
        let his: Vec<usize> = (0..rd.phys.bodies.len()).filter(|&i| rd.body_bone[i].is_some()).collect();
        self.hitbox.clear();
        for &i in &his {
            let mut b = rd.phys.bodies[i];
            b.inv_mass = 0.0;
            b.inertia = M3::ZERO;
            b.inv_inertia = M3::ZERO;
            b.v = V3::ZERO;
            b.w = V3::ZERO;
            // Parked far below until the first tick places it on you.
            b.x = v3(0.0, 0.0, -50.0);
            b.x_prev = b.x;
            let bone = rd.body_bone[i].unwrap();
            let name = format!("your {}", rd.names[i]);
            let id = rd.add_body(b, &name);
            self.hitbox.push((id, bone, rd.mid[i]));
        }
        let f = &mut self.foe;
        f.walker.set(self.home.0);
        let feet = f.walker.feet(1.0);
        f.anim.tick(ground, feet, f.yaw, true, DT);
        let eye = to_local(rd.origin, f.eye());
        let basis = sword::view_basis(f.yaw, f.pitch);
        let ready = kiln_core::swing::guard();
        let hand = f.anim.motion_target(feet, rd.origin, eye, basis, &f.swing, ready, ready, 0.0);
        let targets: Vec<usize> = self.hitbox.iter().map(|h| h.0).collect();
        f.sword = Sword::attach_against(rd, hand, &t.sword, &targets);
        rd.phys.self_pairs.push((f.sword.body, yours, 0.0));
        self.clash = rd.phys.self_pairs.len() - 1;
        f.last_pose = sword::unplace(eye, basis, hand.0, hand.1);
        let (g, q) = f.sword.pose(rd, 1.0);
        f.pose = f.anim.pose(feet, f.yaw, rd.origin, g, q, 1.0).0;
        body_frames(rd, &f.pose, feet, f.yaw, &mut f.targets);
    }

    /// A fresh round: both at full health, him back at his spot with a new seed for his mind.
    fn new_round(&mut self, t: &Tuning) {
        self.round += 1;
        self.over = None;
        self.last_blow = None;
        self.order = None;
        self.order_hold = 0.0;
        self.blow_on_you = None;
        self.pursuit.reset();
        if let Some(c) = &mut self.collapse {
            // You fell last round: your sword goes back into your hand on the first tick.
            self.rearm = c.active;
            c.active = false;
        }
        self.your_reel = 0.0;
        self.you = Health::new(t.fight.damage.max);
        let f = &mut self.foe;
        f.health = Health::new(t.fight.damage.max);
        f.swing = Swing::new();
        f.swing.tune = t.swing;
        f.brain = Brain::new(self.seed.wrapping_add(self.round.wrapping_mul(7919)), t.fight.ai);
        f.yaw = self.home.1;
        f.prev_yaw = f.yaw;
        f.pitch = 0.0;
        f.carry = Default::default();
        f.holding = false;
        f.reel = 0.0;
        f.staggered = false;
        f.landed = false;
        f.act = Act::default();
        f.anim.reset();
    }

    /// Where the next round starts him and which seed his mind takes, counting rounds from zero
    /// again. Checks stage scripted fights with this before [`restart`].
    pub fn stage(&mut self, home: Vec3, yaw: f32, seed: u32) {
        self.home = (home, yaw);
        self.seed = seed;
        self.round = 0;
        self.pursuit.reset();
    }

    /// Blade on blade over the last step (N·s).
    pub fn clash_impulse(&self, rd: &Ragdoll) -> f32 {
        rd.phys.pair_impulse.get(self.clash).map_or(0.0, |j| j.len())
    }

    pub fn foe_down(&self) -> bool { self.foe.health.dead() }
    pub fn you_down(&self) -> bool { self.you.dead() }

    /// His body draws from the animated pose, blending into the physical one while a blow has
    /// softened him and fully when he is down.
    pub fn physical_share(&self, rd: &Ragdoll) -> f32 {
        if self.foe_down() { return 1.0; }
        (rd.soft / 0.5).clamp(0.0, 1.0)
    }

    /// His drawn skeleton (character space at `feet` / `yaw`).
    pub fn draw_pose(&self, rd: &Ragdoll, alpha: f32) -> (Vec<Mat4>, Vec3, f32) {
        let f = &self.foe;
        let feet = f.walker.feet(alpha);
        // He turns on the tick; draw him part of the way through that turn, as his feet are.
        let yaw = f.prev_yaw + wrap(f.yaw - f.prev_yaw) * alpha;
        let (g, q) = f.sword.pose(rd, alpha);
        let (anim, _) = f.anim.pose(feet, yaw, rd.origin, g, q, alpha);
        let w = self.physical_share(rd);
        if w <= 0.0 { return (anim, feet, yaw); }
        let physical = physical_pose(rd, f.anim.character(), &anim, feet, yaw, alpha);
        let blended = anim.iter().zip(&physical).map(|(a, b)| interpolate(*a, *b, w)).collect();
        (blended, feet, yaw)
    }

    pub fn upload(&mut self, gpu: &mut Gpu, prop: &crate::body::Prop) {
        self.foe.anim.upload(gpu);
        self.foe.sword_ids = prop.parts.iter().map(|(v, i, t, a, two)| gpu.add_dynamic(v, i, t, *a, *two)).collect();
    }

    pub fn draw(&self, rd: &Ragdoll, gpu: &Gpu, prop: &crate::body::Prop, alpha: f32) {
        let (pose, feet, yaw) = self.draw_pose(rd, alpha);
        self.foe.anim.draw(gpu, &pose, feet, yaw, false, false);
        let (g, q) = self.foe.sword.pose(rd, alpha);
        let m = sword::mesh_model(rd.model(), g, q);
        for (k, id) in self.foe.sword_ids.iter().enumerate() {
            gpu.update_dynamic(*id, &prop.parts[k].0, m);
        }
    }

    /// The opposing sword may only clash with a blade that is actually equipped.
    pub fn enable_clash(&self, rd: &mut Ragdoll, equipped: bool) {
        rd.phys.self_pairs[self.clash].2 = if equipped && !self.foe.health.dead() { 0.0 } else { 1e3 };
    }

    /// The pose and frames his physical body is told to follow this tick.
    pub fn targets(&self) -> &[(V3, Q)] {
        &self.foe.targets
    }

    /// Bits of the whole fight, for the same-seed check.
    pub fn hash(&self, rd: &Ragdoll) -> u32 {
        let mut h = rd.phys.hash() ^ self.foe.brain.hash().rotate_left(7) ^ self.foe.health.hash().rotate_left(13) ^ self.you.hash().rotate_left(19) ^ self.pursuit.hash().rotate_left(29);
        let w = self.foe.walker.cur;
        for v in [w.x, w.y, w.z, w.vx, w.vz, self.foe.yaw, self.your_reel, self.foe.reel] {
            h = h.rotate_left(3) ^ v.to_bits();
        }
        if let Some(c) = self.collapse.as_ref().filter(|c| c.active) {
            h = h.rotate_left(11) ^ c.rd.phys.hash();
        }
        h
    }

    /// His mind, swing, feet and arm for this tick, before the physics step.
    fn before(&mut self, rd: &mut Ragdoll, you_feet: Vec3, your_swing: &Swing, your_pose: Option<&[Mat4]>, your_yaw: f32, ground: &Collision, t: &Tuning, dt: f32) -> Vec<Event> {
        let mut events = Vec::new();
        let ft = t.fight;
        // Your capsules follow your drawn body. Kinematic: moved by velocity across the substeps.
        if let (Some(pose), false) = (your_pose, self.you.dead()) {
            let mut frames = Vec::with_capacity(self.hitbox.len());
            let turn = Q::axis_angle(V3::Z, your_yaw);
            let base = to_local(rd.origin, you_feet);
            for &(id, bone, mid) in &self.hitbox {
                let q = crate::ragdoll::to_q(&pose[bone]);
                frames.push((id, base + turn.rotate(kv(pos(pose[bone])) * UNIT_M + q.rotate(mid)), turn * q));
            }
            for (id, x, q) in frames {
                let b = &mut rd.phys.bodies[id];
                if (x - b.x).len() > 0.5 {
                    (b.x, b.x_prev, b.q, b.q_prev, b.v, b.w) = (x, x, q, q, V3::ZERO, V3::ZERO);
                } else {
                    b.v = (x - b.x) / dt;
                    b.w = sword::rotation_vector(q * b.q.conj()) / dt;
                }
            }
        } else if self.you.dead() {
            // Fallen: your body is the collapse's now. The capsules park out of his blade's way.
            for &(id, _, _) in &self.hitbox {
                let b = &mut rd.phys.bodies[id];
                b.x = v3(0.0, 0.0, -50.0);
                (b.x_prev, b.v, b.w) = (b.x, V3::ZERO, V3::ZERO);
            }
        }
        if let Some((time, _)) = &mut self.over {
            *time += dt;
        }
        let f = &mut self.foe;
        f.prev_yaw = f.yaw;
        let me = f.walker.feet(1.0);
        let to_you = Vec3::new(you_feet.x - me.x, 0.0, you_feet.z - me.z);
        let dist = to_you.length();
        // Something in the way: he follows a path round it, and the path is how far you are.
        // Not mid-swing: a cut already under way finishes where he stands.
        let swinging = matches!(f.swing.phase, Phase::Prepare | Phase::Windup { .. } | Phase::Strike { .. });
        let steer = if f.health.dead() || swinging { None } else { self.pursuit.steer(ground, me, you_feet, dt) };
        f.reel = (f.reel - dt).max(0.0);
        if f.staggered && f.reel <= 0.0 && rd.soft <= ft.reel_soft {
            f.staggered = false;
        }
        let reeling = f.staggered;
        let senses = Senses {
            dist: steer.map_or(dist, |s| s.1.max(dist)),
            blocked: steer.is_some(),
            sight: dist,
            foe: read(your_swing, self.your_reel > 0.0, self.you.dead()),
            ready: f.swing.phase == Phase::Guard,
            attacking: matches!(f.swing.phase, Phase::Prepare | Phase::Windup { .. } | Phase::Strike { .. }),
            striking: f.swing.striking(),
            staggered: reeling,
            down: f.health.dead(),
        };
        // Live tuning reaches him at once: his habits, and the swing timings he shares with you
        // (his current wind-up stays his own).
        f.brain.tune = ft.ai;
        let windup = f.swing.tune.windup;
        f.swing.tune = t.swing;
        f.swing.tune.windup = windup;
        let mut act = f.brain.think(&senses, dt);
        // A scripted order replaces his own choice the next time his sword is free (checks).
        if let Some((attack, hold)) = self.order {
            if senses.ready && !senses.staggered && !senses.down {
                act.start = Some(attack);
                act.telegraph = ft.ai.telegraph;
                self.order = None;
                self.order_hold = hold;
            }
        }
        self.order_hold -= dt;
        if self.order_hold > 0.0 { act.hold = true; }
        let f = &mut self.foe;
        f.act = act;
        if !f.health.dead() {
            f.swing.set_block(act.block, f.last_pose);
            if let Some(attack) = act.start {
                f.swing.tune.windup = act.telegraph;
                match attack {
                    Attack::Cut(side) => {
                        f.swing.primary_with_flick(f.last_pose, Footwork::Standing, Some(side));
                        f.swing.release_primary();
                    }
                    Attack::Thrust => f.swing.thrust_press(f.last_pose),
                    Attack::Overhead => {
                        f.swing.primary_with_flick(f.last_pose, Footwork::Standing, None);
                        f.holding = true;
                    }
                }
            }
            if f.holding && !act.hold {
                f.swing.release_primary();
                f.holding = false;
            }
            // On a path he faces the way he walks; otherwise he faces you.
            let ahead = steer.map_or(to_you, |(c, _)| Vec3::new(c.x - me.x, 0.0, c.z - me.z));
            if act.face && ahead.length() > 0.05 {
                let want = (-ahead.x).atan2(-ahead.z);
                let step = ft.turn_rate * dt;
                f.yaw = wrap(f.yaw + wrap(want - f.yaw).clamp(-step, step));
            }
            // Look at your chest: a slight pitch that keeps his cuts at body height. Guarding,
            // he watches your sword arm instead, which carries his raised blade up to meet it.
            let eye_y = f.walker.eye(1.0).y;
            let watch = if act.block { ft.guard_height } else { 1.25 };
            f.pitch = ((you_feet.y + watch - eye_y) / dist.max(0.5)).atan().clamp(-0.35, 0.5);
        }
        let mut tune = f.walker.tune;
        tune[kiln_core::tune::WALK_SPEED] = ft.walk;
        f.walker.tune = tune;
        let (mx, mz) = if f.health.dead() || reeling {
            (0.0, 0.0)
        } else if let Some((c, _)) = steer {
            // Toward the next corner whatever way he faces yet, at his walk.
            let d = Vec3::new(c.x - me.x, 0.0, c.z - me.z).normalize_or_zero() * act.forward.max(0.0);
            (d.dot(Vec3::new(f.yaw.cos(), 0.0, -f.yaw.sin())), d.dot(Vec3::new(-f.yaw.sin(), 0.0, -f.yaw.cos())))
        } else {
            (act.strafe, act.forward)
        };
        f.walker.tick(ground, mx, mz, f.yaw, 0);

        let command = f.swing.tick(dt);
        if let Some((dir, heavy)) = f.swing.started {
            f.landed = false;
            self.you.new_strike();
            let side = Vec3::new(your_yaw.cos(), 0.0, -your_yaw.sin());
            events.push(Event::Swing { yours: false, dir, heavy, pan: side.dot(to_you.normalize_or_zero() * -1.0).clamp(-1.0, 1.0) });
        }
        let feet = f.walker.feet(1.0);
        let eye = to_local(rd.origin, f.walker.eye(1.0));
        let basis = sword::view_basis(f.yaw, f.pitch);
        let ready = f.swing.phase == Phase::Guard;
        let carried = f.carry.pose(ready, false, 0.0, dt, command, &t.sword);
        f.anim.tick(ground, feet, f.yaw, f.walker.cur.on_ground > 0.5, dt);
        let mut target = f.anim.motion_target(feet, rd.origin, eye, basis, &f.swing, command, carried, dt);
        f.last_pose = sword::unplace(eye, basis, target.0, target.1);
        // While a blow has him reeling, the hand goes where his physical body took it.
        let share = if f.health.dead() { 0.0 } else { (rd.soft / 0.5).clamp(0.0, 1.0) };
        if share > 0.0 && !f.targets.is_empty() {
            if let Some(hand) = rd.names.iter().position(|n| n.contains("R Hand")) {
                let (want_x, want_q) = f.targets[hand];
                let b = rd.phys.bodies[hand];
                let shift = Q::ID.slerp(b.q * want_q.conj(), share);
                let off = target.0 - want_x;
                target = (want_x + (b.x - want_x) * share + shift.rotate(off), shift * target.1);
            }
        }
        let force = if f.health.dead() { 0.0 } else { Sword::force_for(&f.swing, &t.combat) };
        f.sword.set_force(rd, &t.sword, force);
        if !f.health.dead() {
            f.sword.drive_pose(rd, &f.swing, target, dt);
        }
        let (g, q) = f.sword.pose(rd, 1.0);
        f.anim.advance_arm(feet, f.yaw, rd.origin, g, q, dt);
        f.pose = f.anim.pose(feet, f.yaw, rd.origin, g, q, 1.0).0;
        body_frames(rd, &f.pose, feet, f.yaw, &mut f.targets);
        events
    }

    /// His muscles for the step: follow the animated pose, or go limp once he is down.
    fn muscles(&self, rd: &mut Ragdoll, st: &Stance, t: &Tuning, dt: f32) {
        rd.track(&self.foe.targets, &t.fight.track, st, self.foe.health.dead(), dt);
    }

    /// You fall: your collapse takes over from your capsules, and the killing blow throws it
    /// the way his blows throw him. `eye` is the camera's position (render space) this tick.
    fn fall(&mut self, rd: &Ragdoll, eye: Vec3, eye_rate: Vec3, c: &sword::CombatTune) {
        let his_eye = to_local(rd.origin, self.foe.walker.eye(1.0));
        let Some(col) = &mut self.collapse else { return };
        col.fall(rd, &self.hitbox, rd.origin, eye, eye_rate);
        if let Some((part, j, at)) = self.blow_on_you {
            if let Some(body) = col.body_of(&self.hitbox, part) {
                Sword::react(&mut col.rd, body, at, j, his_eye, c);
            }
        }
    }

    /// Your blade landed on him: `part`, total impulse `j` at `at`, from your `eye`.
    fn struck(&mut self, rd: &mut Ragdoll, part: usize, j: V3, heavy: bool, eye: V3, t: &Tuning) -> bool {
        let ft = t.fight;
        let lost = self.foe.health.strike(ft.damage.damage(j.len(), Zone::of_bone(&rd.names[part])));
        self.last_blow = Some((true, rd.names[part].clone(), j.len(), lost));
        let at = rd.phys.bodies[part].x;
        let away = v3(at.x - eye.x, at.y - eye.y, 0.0).norm_or(V3::Y);
        self.react_to_hit(rd, j.len(), heavy, Some(away), lost, &ft)
    }

    /// Flight has already transferred momentum at this limb. Applying the damage and relaxing
    /// the tracking drives lets that same impulse move the actor. The AI's feet follow the body.
    pub fn apply_magic_hit(&mut self, rd: &mut Ragdoll, hit: &kiln_core::magic::MagicHit, t: &Tuning) -> bool {
        if hit.target != crate::casting::BANDIT_ACTOR || self.foe.health.dead() { return false; }
        let name = &rd.names[hit.body];
        let zone = Zone::of_bone(name);
        let amount = hit.amounts.iter().map(|(_, _, magnitude)| magnitude).sum::<f32>();
        let scale = if hit.direct { t.fight.damage.zone_scale(zone) } else { 1.0 };
        let lost = self.foe.health.damage_once(amount * scale);
        self.last_blow = Some((true, name.clone(), hit.impulse.len(), lost));
        rd.soften(hit.impulse.len() / t.stance.hit_reference);
        let died = self.react_to_hit(rd, hit.impulse.len(), false, None, lost, &t.fight);
        // A bolt can still be airborne when the player falls. Keep the first death's timer and camera.
        if died { self.over.get_or_insert((0.0, false)); }
        died
    }

    fn react_to_hit(&mut self, rd: &mut Ragdoll, impulse: f32, heavy: bool, step_back: Option<V3>, lost: f32, ft: &FightTune) -> bool {
        let f = &mut self.foe;
        // A blow interrupts a wind-up he has not committed yet.
        if matches!(f.swing.phase, Phase::Prepare | Phase::Windup { .. }) {
            f.swing.cancel_input(f.last_pose);
            f.holding = false;
        }
        if impulse >= ft.stagger_blow || heavy {
            f.staggered = true;
            f.reel = f.reel.max(ft.stagger_time);
            f.swing.cancel_input(f.last_pose);
            f.holding = false;
            if let Some(away) = step_back {
                let push = away * (impulse * ft.knockback);
                f.walker.cur.vx += push.x;
                f.walker.cur.vz -= push.y;
            }
        }
        let died = lost > 0.0 && f.health.dead();
        if died {
            // His sword drops from a limp hand: it falls to the ground and no longer meets you.
            for k in f.sword.pairs.clone().chain([self.clash]) {
                rd.phys.self_pairs[k].2 = 1e3;
            }
            // It leaves the hand moving as the hand does, not with the arm's last correction.
            if let Some(hand) = rd.names.iter().position(|n| n.contains("R Hand")) {
                let (v, w) = (rd.phys.bodies[hand].v, rd.phys.bodies[hand].w);
                let s = &mut rd.phys.bodies[f.sword.body];
                s.v = v;
                s.w = w * 0.5;
            }
        }
        died
    }

    /// After the step: his blade's contacts, his balance, deaths and the restart.
    fn after(&mut self, rd: &mut Ragdoll, you: &mut You, your_basis: Q, ground: &Collision, t: &Tuning) -> Vec<Event> {
        let mut events = Vec::new();
        let ft = t.fight;
        let your_eye = to_local(rd.origin, you.body.eye(1.0));
        let f = &mut self.foe;
        let eye = to_local(rd.origin, f.walker.eye(1.0));
        let basis = sword::view_basis(f.yaw, f.pitch);
        let pan_of = |at: V3| (your_basis.conj().rotate(at - your_eye).x * 2.0).clamp(-1.0, 1.0);
        // Blade on blade: whichever is striking is stopped by the other.
        let clash = rd.phys.pair_impulse.get(self.clash).copied().unwrap_or(V3::ZERO).len();
        if clash > t.combat.impact_min {
            let at = rd.phys.pair_point[self.clash];
            let mut stopped = false;
            if f.swing.striking() {
                let (g, q) = f.sword.pose(rd, 1.0);
                f.swing.impact(sword::unplace(eye, basis, g, q));
                stopped = true;
            }
            if you.swing.striking() {
                let p = rd.phys.bodies[rd.phys.self_pairs[self.clash].1];
                let (g, q) = (p.x + p.q.rotate(v3(0.0, 0.0, -(t.sword.blade_from + t.sword.blade_to) * 0.5)), p.q);
                you.swing.impact(sword::unplace(your_eye, your_basis, g, q));
                stopped = true;
            }
            if stopped {
                events.push(Event::Clash { strength: (clash / 20.0).min(1.5), pan: pan_of(at) });
            }
        }
        // His blade on your body.
        if let Some((part, j, at)) = f.sword.contact(rd) {
            if f.swing.striking() && j.len() > t.combat.impact_min && !self.you.dead() {
                let (g, q) = f.sword.pose(rd, 1.0);
                f.swing.impact(sword::unplace(eye, basis, g, q));
                let name = &rd.names[part];
                let lost = self.you.strike(ft.damage.damage(j.len(), Zone::of_bone(name)));
                self.last_blow = Some((false, name.clone(), j.len(), lost));
                if !f.landed {
                    f.landed = true;
                    let s = (j.len() / 20.0).min(1.5);
                    let travel = your_basis.conj().rotate(j).norm_or(V3::Y);
                    let leather = ["Forearm", "Hand", "Calf", "Foot"].iter().any(|n| name.contains(n));
                    events.push(Event::Landed { yours: false, strength: s, leather, pan: pan_of(at), kick: (travel.x * 0.6 * s, travel.z * 0.6 * s) });
                }
                if lost > 0.0 && (j.len() >= ft.stagger_blow || f.swing.heavy()) && !self.you.dead() {
                    self.your_reel = ft.stagger_time;
                    you.swing.cancel_input(*you.last_pose);
                    let away = v3(at.x - eye.x, at.y - eye.y, 0.0).norm_or(V3::Y) * (j.len() * ft.knockback);
                    you.body.cur.vx += away.x;
                    you.body.cur.vz -= away.y;
                    events.push(Event::YouStaggered);
                }
                if self.you.dead() {
                    events.push(Event::YouDown);
                    self.blow_on_you = Some((part, j, at));
                    self.over = Some((0.0, true));
                    you.swing.cancel_input(*you.last_pose);
                }
            }
        }
        if f.swing.striking() && f.sword.scenery_impact(rd) {
            let (g, q) = f.sword.pose(rd, 1.0);
            f.swing.hit_scenery(sword::unplace(eye, basis, g, q));
        }
        self.your_reel = (self.your_reel - DT).max(0.0);
        // A staggered body still reeling keeps him out of the fight; his feet follow where it went.
        if f.staggered {
            if let Some(com) = f.targets.get(rd.com_body).map(|t| t.0) {
                let actual = rd.phys.bodies[rd.com_body].x;
                let drift = v3(actual.x - com.x, actual.y - com.y, 0.0);
                let k = (6.0 * DT).min(1.0);
                f.walker.cur.x += drift.x * k;
                f.walker.cur.z -= drift.y * k;
            }
        }
        let _ = ground;
        // The restart, a beat after someone falls.
        if let Some((time, _)) = self.over {
            if time >= ft.restart {
                events.push(Event::Restart);
            }
        }
        events
    }
}

/// What a rendered frame shows of you, `alpha` of the way from the last tick toward the next:
/// your skeleton (character space at `feet` / `yaw`), and your sword's grip and frame (his local
/// physics frame). The window and the smoothness check draw from this one function.
pub struct YouDrawn {
    pub pose: Vec<Mat4>,
    pub feet: Vec3,
    pub yaw: f32,
    pub sword: (V3, Q),
}

/// `carry_aim` is off in flight, where ticks stop and the parked sword must not swing with the view.
pub fn you_drawn(b: &Bandit, body: &Body, cut_aim: &CutAim, cam_yaw: f32, cam_pitch: f32, alpha: f32, carry_aim: bool) -> Option<YouDrawn> {
    let player = b.player.as_ref()?;
    let feet = body.feet(alpha);
    let aim = cut_aim.render(sword::view_basis(cam_yaw, cam_pitch), alpha);
    let yaw = player_body::heading(aim);
    let physical = b.sword.pose(&b.rd, alpha);
    let fallen = b.fight.as_ref().and_then(|f| f.collapse.as_ref()).filter(|c| c.active);
    // A blade held against a body, a guard or a wall stays where the contact holds it, and a
    // dropped one where it lies.
    let sword = if carry_aim && fallen.is_none() && !b.rd.phys.in_contact(b.sword.body) { b.carry.drawn(physical, to_local(b.rd.origin, body.eye(alpha)), aim, alpha) } else { physical };
    let (mut pose, _) = player.pose(feet, yaw, b.rd.origin, sword.0, sword.1, alpha);
    if let Some(c) = fallen {
        pose = physical_pose(&c.rd, player.character(), &pose, feet, yaw, alpha);
    }
    Some(YouDrawn { pose, feet, yaw, sword })
}

/// Where the camera rides while you are down: on your falling head.
pub fn fallen_eye(b: &Bandit, alpha: f32) -> Option<Vec3> {
    b.fight.as_ref().and_then(|f| f.collapse.as_ref()).filter(|c| c.active).map(|c| c.eye(alpha))
}

/// Seconds since the fight ended in your death, for the falling camera.
pub fn you_fell(b: &Bandit) -> Option<f32> {
    b.fight.as_ref().and_then(|f| f.over).and_then(|(t, you)| you.then_some(t))
}

/// Rebuilds his world and both fighters for a fresh round (R, and after a death).
pub fn restart(b: &mut Bandit, ground: &Collision, t: &Tuning) {
    let hand = b.sword.pose(&b.rd, 1.0);
    b.rd = Bandit::stand_up(&b.ch, &b.rag, b.home, b.yaw, &t.stance);
    b.sword = Sword::attach(&mut b.rd, hand, &t.sword);
    if let Some(fight) = &mut b.fight {
        fight.new_round(t);
        fight.install(&mut b.rd, ground, b.sword.body, t);
    }
}

/// One fixed tick of the duel: your swing and sword, his mind and body, the physics step and
/// everything the blades touched. Returns what the window should play and show.
pub fn tick(b: &mut Bandit, you: &mut You, ground: &Collision, t: &Tuning, dt: f32) -> Vec<Event> {
    tick_with_equip(b, you, ground, t, dt, false)
}

/// Move the weapon to its newly equipped hand before enabling this tick's contacts.
pub fn tick_with_equip(b: &mut Bandit, you: &mut You, ground: &Collision, t: &Tuning, dt: f32, regrip: bool) -> Vec<Event> {
    let mut events = Vec::new();
    let (stune, ctune) = (t.sword, t.combat);
    // How both bodies' hips follow their legs, live from tune.txt.
    for p in b.player.iter_mut().chain(b.fight.as_mut().map(|f| &mut f.foe.anim)) {
        (p.hips.spring, p.hips.landing_crouch, p.hips.landing_margin) = (t.fight.hip_spring, t.fight.landing_crouch, t.fight.landing_margin);
    }
    let st = t.stance;
    let down = b.fight.as_ref().is_some_and(|f| f.you_down());
    if down {
        you.swing.cancel_input(*you.last_pose);
    }
    let took_off = you.body.jumping && you.body.prev.on_ground > 0.5;
    let rising = you.body.cur.on_ground < 0.5 && you.body.cur.vy > 0.0;
    let command = you.swing.tick_with_jump(dt, took_off.then_some(*you.last_pose), rising);
    let ready = you.swing.phase == Phase::Guard;
    let feet_delta = you.body.feet(1.0) - you.body.feet(0.0);
    let speed = feet_delta.with_y(0.0).length() / dt;
    let sprint = you.sprint_held && you.body.cur.on_ground > 0.5 && speed > t.walk_speed;
    let carried = b.carry.pose(ready, sprint, speed, dt, command, &stune);
    if let Some((dir, heavy)) = you.swing.started {
        *you.landed = false;
        if let Some(fight) = &mut b.fight { fight.foe.health.new_strike(); }
        let pan = match dir { Dir::Cut(r, _) => 0.3 * r, _ => 0.0 };
        events.push(Event::Swing { yours: true, dir, heavy, pan });
    }
    let o = b.rd.origin;
    let eye = to_local(o, you.body.eye(1.0));
    let basis = you.cut_aim.tick(you.swing, sword::view_basis(you.cam_yaw, you.cam_pitch), dt);
    b.carry.aimed(basis);
    // Fallen, your hand lets the sword go: it drops where it was.
    b.sword.set_force(&mut b.rd, &stune, if down { 0.0 } else { Sword::force_for(you.swing, &ctune) });
    let feet = you.body.feet(1.0);
    let yaw = player_body::heading(basis);
    let target = if let Some(p) = &mut b.player {
        p.tick(ground, feet, yaw, you.body.cur.on_ground > 0.5, dt);
        p.motion_target(feet, o, eye, basis, you.swing, command, carried, dt)
    } else { sword::place(eye, basis, carried) };
    *you.last_pose = sword::unplace(eye, basis, target.0, target.1);
    let rearm = b.fight.as_mut().is_some_and(|f| std::mem::take(&mut f.rearm));
    if !down {
        if rearm || regrip { b.sword.teleport(&mut b.rd, target); }
        b.sword.drive_pose(&mut b.rd, you.swing, target, dt);
    }

    let mut fight = b.fight.take();
    if let Some(fight) = &mut fight {
        if fight.collapse.is_none() {
            if let Some(p) = &b.player {
                fight.collapse = Some(crate::collapse::Collapse::build(p.character(), &b.rag, b.rd.origin));
            }
        }
        let your_pose = b.player.as_ref().map(|p| {
            let (g, q) = b.sword.pose(&b.rd, 1.0);
            p.pose(feet, yaw, o, g, q, 1.0).0
        });
        events.extend(fight.before(&mut b.rd, feet, you.swing, your_pose.as_deref(), yaw, ground, t, dt));
    }
    let home = match &fight {
        Some(fight) => b.sword.step_world_by(&mut b.rd, ground, dt, |rd| fight.muscles(rd, &st, t, dt)),
        None => { b.sword.step_world(&mut b.rd, ground, &st, dt); true }
    };
    if let Some((part, j, at)) = b.sword.contact(&b.rd) {
        if you.swing.striking() && j.len() > ctune.impact_min {
            let (g, q) = b.sword.pose(&b.rd, 1.0);
            you.swing.impact(sword::unplace(eye, basis, g, q));
            b.rd.soften(j.len() / ctune.flinch_reference);
            Sword::react(&mut b.rd, part, at, j, eye, &ctune);
            if let Some(fight) = &mut fight {
                if fight.struck(&mut b.rd, part, j, you.swing.heavy(), eye, t) {
                    events.push(Event::FoeDown);
                    fight.over = Some((0.0, false));
                }
            }
            if !*you.landed {
                *you.landed = true;
                let s = (j.len() / 20.0).min(1.5);
                // The camera jolts against the swing, harder the harder it landed.
                let (r, u) = match you.swing.dir { Dir::Cut(r, u) => (r, u), Dir::Thrust => (0.0, -0.5) };
                let name = &b.rd.names[part];
                let leather = ["Forearm", "Hand", "Calf", "Foot"].iter().any(|n| name.contains(n));
                let pan = (basis.conj().rotate(at - eye).x * 2.0).clamp(-1.0, 1.0);
                events.push(Event::Landed { yours: true, strength: s, leather, pan, kick: (r * 0.6 * s, -u * 0.6 * s) });
            }
        }
    }
    if you.swing.striking() && b.sword.scenery_impact(&b.rd) {
        let (grip, q) = b.sword.pose(&b.rd, 1.0);
        you.swing.hit_scenery(sword::unplace(eye, basis, grip, q));
    }
    let mut restart_now = false;
    if let Some(fight) = &mut fight {
        if home {
            let more = fight.after(&mut b.rd, you, basis, ground, t);
            restart_now = more.iter().any(|e| matches!(e, Event::Restart));
            if more.iter().any(|e| matches!(e, Event::YouDown)) {
                fight.fall(&b.rd, you.body.eye(1.0), (you.body.eye(1.0) - you.body.eye(0.0)) / dt, &ctune);
            }
            events.extend(more);
        }
        if let Some(c) = fight.collapse.as_mut().filter(|c| c.active) {
            c.step(dt, ground, &t.fight);
            // Your feet follow where your body fell, as his do when he reels.
            let centre = c.centre();
            let k = (6.0 * dt).min(1.0);
            you.body.cur.x += (centre.x - you.body.cur.x) * k;
            you.body.cur.z += (centre.z - you.body.cur.z) * k;
        }
    }
    b.fight = fight;
    // You and he can't overlap: you get pushed out, he gets nudged.
    let o = b.rd.origin;
    let c = you.body.cur;
    let push = b.rd.push_out(to_local(o, Vec3::new(c.x, c.y, c.z)), 0.4, 1.8, t.push_nudge);
    you.body.cur.x += push.x;
    you.body.cur.z -= push.y;
    if let Some(p) = &mut b.player {
        let feet = you.body.feet(1.0);
        let (grip, q) = b.sword.pose(&b.rd, 1.0);
        p.advance_arm(feet, yaw, b.rd.origin, grip, q, dt);
    }
    if restart_now {
        restart(b, ground, t);
    }
    events
}

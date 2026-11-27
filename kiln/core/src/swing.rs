//! Directional sword swings: input in, the pose the hand is trying to reach out. Pure and
//! deterministic, so checks can script a swing exactly as a player would make one.
//!
//! The pose is in the view frame: x right, y forward, z up, metres from the eye. The sword frame
//! has the blade along +z from the grip and the leading edge along +x. The sword itself is a
//! physical body pulled toward this pose; what it actually does (stop on a body, glance off) is the
//! physics' business, and the game reports contact back through [`Swing::impact`].
//!
//! Flick left, right or down to choose a tapped cut. Without a flick, footwork chooses
//! the opener, and tapping during a jump raises the sword for a downward cut.
//! Hold to raise the sword for an overhead, release to strike.
//! A separate button jabs straight ahead.

use crate::m::*;

/// During the strike the shoulder keeps its heading while the player can still look around.
/// When contact or follow-through ends the cut, catch up to the live view over the recovery.
#[derive(Default)]
pub struct CutAim {
    prev: Q,
    current: Q,
    remaining: f32,
}

impl CutAim {
    pub fn tick(&mut self, swing: &Swing, view: Q, dt: f32) -> Q {
        self.prev = if self.remaining > 0.0 { self.current } else { view };
        if swing.striking() && !swing.state.movement.thrust() {
            self.current = self.prev;
            self.remaining = 0.14;
        } else if self.remaining > 0.0 {
            self.current = self.prev.slerp(view, (dt / self.remaining).min(1.0));
            self.remaining = (self.remaining - dt).max(0.0);
        } else {
            self.current = view;
        }
        self.current
    }

    pub fn render(&self, view: Q, alpha: f32) -> Q {
        if self.remaining > 0.0 { self.prev.slerp(self.current, alpha) } else { view }
    }
}

/// Which way the blade travels, in the view plane, or a thrust.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir {
    /// Unit direction of travel in the view plane: (right, up).
    Cut(f32, f32),
    Thrust,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Guard,
    Block,
    LowerBlock,
    /// Start taking the sword back while a primary press is still ambiguous.
    Prepare,
    /// Moving to the chamber. `heavy` once the button has been held past the heavy threshold.
    Windup { heavy: bool },
    Strike { heavy: bool },
    /// Blade stopped by something: back to guard from where it stopped.
    Rebound,
    Recover,
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub grip: V3,
    pub q: Q,
}

impl Pose {
    fn toward(self, other: Pose, weight: f32) -> Pose {
        if weight <= 0.0 { return self; }
        if weight >= 1.0 { return other; }
        let grip = self.grip + (other.grip - self.grip) * weight;
        let (start, end) = (self.q.rotate(V3::Z), other.q.rotate(V3::Z));
        // Orbit the point around the forearm when chambering or returning to guard.
        // A straight arc through the forearm axis forces the hand to turn over halfway.
        let arm = |g| frame(g - ARM_ELBOW, V3::Z);
        let angles = |grip, blade| {
            let v = arm(grip).conj().rotate(blade);
            (libm::atan2f(v.y, v.x), libm::atan2f(libm::hypotf(v.x, v.y), v.z))
        };
        let (start_azimuth, start_incline) = angles(self.grip, start);
        let (end_azimuth, end_incline) = angles(other.grip, end);
        let delta = end_azimuth - start_azimuth;
        let azimuth = start_azimuth + weight * libm::atan2f(libm::sinf(delta), libm::cosf(delta));
        let tilt = start_incline + weight * (end_incline - start_incline);
        let radius = libm::sinf(tilt);
        let blade = arm(grip).rotate(v3(radius * libm::cosf(azimuth), radius * libm::sinf(azimuth), libm::cosf(tilt)));

        // Preserve any extra roll of the physical blade at impact or of an authored chamber.
        let twist = |p: Pose, blade: V3| {
            let neutral = held_pose(p.grip, blade).q;
            (neutral.conj() * p.q).norm()
        };
        let roll = twist(self, start).slerp(twist(other, end), weight);
        Pose { grip, q: held_pose(grip, blade).q * roll }
    }
}

/// Swing timing and reach. Seconds, radians, metres.
#[derive(Clone, Copy, Debug)]
pub struct SwingTune {
    /// Seconds to raise or lower the frontal guard.
    pub block_time: f32,
    pub windup: f32,
    /// Holding longer than this makes it a heavy attack.
    pub heavy_after: f32,
    /// Seconds by which a primary press can precede takeoff and count as a jump opener.
    pub jump_input_lead: f32,
    /// A heavy windup keeps coiling for this long, then holds.
    pub heavy_windup: f32,
    pub strike: f32,
    pub heavy_strike: f32,
    /// A thrust is quicker: a short, straight drive of the arm.
    pub thrust_strike: f32,
    pub jab_strike: f32,
    pub recover: f32,
    pub rebound: f32,
    /// How long a landed heavy strike keeps driving through before it rebounds.
    pub bite: f32,
    /// How far a thrust reaches from the eye.
    pub thrust_reach: f32,
}

impl Default for SwingTune {
    fn default() -> Self {
        SwingTune { block_time: 0.15, windup: 0.105, heavy_after: 0.22, jump_input_lead: 0.055, heavy_windup: 0.38, strike: 0.28, heavy_strike: 0.27, thrust_strike: 0.14, jab_strike: 0.13, recover: 0.27, rebound: 0.38, bite: 0.08, thrust_reach: 0.5 }
    }
}

/// Minimum-jerk easing: how a practised arm moves between two poses (Flash & Hogan 1985).
fn ease(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * u * (10.0 - 15.0 * u + 6.0 * u * u)
}

/// Sword frame from the blade direction and the direction the edge leads.
fn frame(blade: V3, edge: V3) -> Q {
    let z = blade.norm_or(V3::Y);
    // An impact can align the edge hint with the blade. Keep a right-handed basis there too.
    let side = if z.x.abs() < 0.8 { V3::X } else { V3::Y };
    let fallback = side - z * z.dot(side);
    let x = (edge - z * z.dot(edge)).norm_or(fallback.norm_or(V3::Z));
    Q::from_cols(x, z.cross(x), z)
}

const ARM_ELBOW: V3 = v3(0.43, 0.10, -0.49);

/// The fitted right hand extends toward the pommel-side edge (-X in this sword frame).
/// Roll the blade with the arm as the hand crosses the view. A fixed cutting-plane frame
/// can leave the palm aimed straight back into the forearm even with the hilt on target.
pub fn held_pose(grip: V3, blade: V3) -> Pose {
    Pose { grip, q: frame(blade, ARM_ELBOW - grip) }
}

/// The guard: blade up and forward, a little across the body, hand at the hip of the sword side.
pub fn guard() -> Pose {
    held_pose(v3(0.22, 0.40, -0.30), v3(-0.15, 0.5, 0.85))
}

/// A frontal block in the view frame. The grip stays below the sightline and the blade
/// crosses the upper chest. This poses the same sword capsule used for attacking.
pub fn block_pose() -> Pose {
    let blade = v3(-0.89, 0.08, 0.45);
    held_pose(v3(0.24, 0.42, -0.28), blade)
}

/// Movement at the button press selects an opener. Coasting after key-up still allows a standing cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Footwork { Standing, Advance, Left, Right, Airborne }

impl Footwork {
    pub fn from_axes(strafe: i32, forward: i32) -> Self {
        if strafe < 0 { Self::Left } else if strafe > 0 { Self::Right }
        else if forward > 0 { Self::Advance } else { Self::Standing }
    }

    /// Snapshot the movement at button-down, so releasing or playing a buffered tap
    /// after touching down still gives a new opener its descending cut. A linked
    /// neutral tap follows the combo on either side of the foot plant.
    pub fn at_press(strafe: i32, forward: i32, grounded: bool) -> Self {
        if grounded { Self::from_axes(strafe, forward) } else { Self::Airborne }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CutSide { Left, Right, Down }

impl CutSide {
    fn movement(self) -> Move {
        match self {
            Self::Left => Move::Horizontal(Side::Left),
            Self::Right => Move::Horizontal(Side::Right),
            Self::Down => Move::Downcut,
        }
    }

    /// Motion along the chosen screen direction and across it. Raw mouse Y points down.
    fn components(self, x: f32, y: f32) -> (f32, f32) {
        match self {
            Self::Left => (-x, y),
            Self::Right => (x, y),
            Self::Down => (y, x),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct LookBin {
    stamp: u64,
    x: f32,
    y: f32,
}

#[derive(Clone, Copy)]
struct PendingFlick {
    until_ms: u64,
    dead_zone: f32,
    side: Option<CutSide>,
}

/// Raw device deltas in 10 ms bins, using input dispatch time rather than
/// simulation time so hit-stop cannot stretch the window.
#[derive(Default)]
pub struct SlashGesture {
    bins: [LookBin; 10],
    pending: Option<PendingFlick>,
}

impl SlashGesture {
    /// Returns a newly resolved post-press flick once, while it can still move the hand.
    pub fn motion(&mut self, ms: u64, x: f32, y: f32) -> Option<CutSide> {
        let stamp = ms / 10;
        let bin = &mut self.bins[stamp as usize % 10];
        if bin.stamp != stamp { *bin = LookBin { stamp, ..Default::default() }; }
        bin.x += x;
        bin.y += y;
        // Motion and button-down can arrive in either order. Latch any early
        // flick now, even if this tap is released after its motion window.
        if let Some(press) = self.pending {
            if press.side.is_none() && ms <= press.until_ms {
                let side = self.side(ms, press.dead_zone);
                self.pending = Some(PendingFlick { side, ..press });
                return side;
            }
        }
        None
    }

    fn side(&self, ms: u64, dead_zone: f32) -> Option<CutSide> {
        let now = ms / 10;
        let recent = |age: u64| {
            let stamp = now.checked_sub(age)?;
            let bin = self.bins[stamp as usize % 10];
            (age < 10 && bin.stamp == stamp).then_some(bin)
        };
        // Read the last deliberate direction first. A small aim correction can
        // cancel a flick without travelling fast enough to command the reverse cut.
        let (mut net_x, mut net_y) = (0.0_f32, 0.0_f32);
        let (x, y) = (0..10).filter_map(recent).find_map(|bin| {
            net_x += bin.x;
            net_y += bin.y;
            (net_x.abs().max(net_y.abs()) >= 0.5 * dead_zone).then_some((net_x, net_y))
        })?;
        let direction = if x.abs() >= y.abs() {
            if x < 0.0 { CutSide::Left } else { CutSide::Right }
        } else if y > 0.0 {
            CutSide::Down
        } else { return None; };
        // A burst of at most three bins distinguishes a flick from a tracking pan.
        // Test shorter bursts too: the preceding stroke may go the other way.
        let (mut later_along, mut later_across) = (0.0, 0.0);
        for age in 0..10 {
            let (mut along, mut across) = (0.0_f32, 0.0_f32);
            for bin in (age..age + 3).filter_map(recent) {
                let (a, b) = direction.components(bin.x, bin.y);
                along += a;
                across += b;
                if along >= 2.5 * dead_zone && along >= across.abs()
                    && later_along > -dead_zone && along + later_along >= (across + later_across).abs() {
                    return Some(direction);
                }
            }
            if let Some(bin) = recent(age) {
                let (a, b) = direction.components(bin.x, bin.y);
                later_along += a;
                later_across += b;
            }
        }
        None
    }

    pub fn press(&mut self, ms: u64, dead_zone: f32) -> Option<CutSide> {
        let side = self.side(ms, dead_zone);
        self.pending = Some(PendingFlick { until_ms: ms.saturating_add(75), dead_zone, side });
        side
    }

    pub fn release(&mut self) -> Option<CutSide> {
        let side = self.pending.and_then(|press| press.side);
        *self = Self::default();
        side
    }
}

#[derive(Clone, Copy)]
enum Intent {
    Primary { held: bool, age: f32, feet: Footwork, since_press: f32, side: Option<CutSide> },
    Jab,
}

impl Intent {
    fn tick(&mut self, dt: f32) {
        if let Intent::Primary { held, age, since_press, .. } = self {
            if *held { *age += dt; }
            *since_press += dt;
        }
    }

    fn release_primary(&mut self, flick: Option<CutSide>) {
        if let Intent::Primary { held, side, .. } = self {
            if *held && side.is_none() { *side = flick; }
            *held = false;
        }
    }

    fn latch_flick(&mut self, flick: CutSide) -> bool {
        if let Self::Primary { held: true, side: side @ None, .. } = self {
            *side = Some(flick);
            return true;
        }
        false
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Side { #[default] Left, Right }

impl Side {
    fn sign(self) -> f32 { match self { Self::Left => -1.0, Self::Right => 1.0 } }
    fn opposite(self) -> Self { match self { Self::Left => Self::Right, Self::Right => Self::Left } }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Move {
    #[default]
    Jab,
    AdvancingThrust,
    Horizontal(Side),
    Sidestep(Side),
    RisingReturn(Side),
    DescendingFinish(Side),
    Downcut,
    Overhead,
}

impl Move {
    fn direction(self) -> Dir {
        match self {
            Self::Jab | Self::AdvancingThrust => Dir::Thrust,
            Self::Horizontal(s) => Dir::Cut(s.sign(), 0.0),
            Self::Sidestep(s) => Dir::Cut(s.sign() * 0.92, -0.39),
            Self::RisingReturn(s) => Dir::Cut(s.sign() * 0.80, 0.60),
            Self::DescendingFinish(s) => Dir::Cut(s.sign() * 0.60, -0.80),
            Self::Downcut | Self::Overhead => Dir::Cut(0.0, -1.0),
        }
    }

    fn side(self) -> Option<Side> {
        match self {
            Self::Horizontal(s) | Self::Sidestep(s) | Self::RisingReturn(s) | Self::DescendingFinish(s) => Some(s),
            _ => None,
        }
    }

    fn thrust(self) -> bool { matches!(self, Self::Jab | Self::AdvancingThrust) }
    fn vertical(self) -> bool { matches!(self, Self::Downcut | Self::Overhead) }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Link { #[default] Opener, Rising, LandingReturn, Finish }

#[derive(Default)]
struct SwingState {
    movement: Move,
    link: Link,
    next_side: Side,
    // The chamber is chosen before committing the cut changes next_side.
    downcut_left: bool,
    // A committed light downcut leaves the blade low enough for a rising return.
    downcut_finish: bool,
    // A fresh takeoff can start a new sequence during recovery.
    jump_opener: bool,
    block_held: bool,
    // Remaining drive time and the last physical contact pose.
    bite: Option<(f32, Pose)>,
}

pub struct Swing {
    pub tune: SwingTune,
    pub phase: Phase,
    /// Current move's travel direction, shared with animation and contact code.
    pub dir: Dir,
    t: f32,
    /// Pose the current phase started from (windup, rebound and recover blend from it).
    from: Pose,
    active: Intent,
    queued: Option<Intent>,
    state: SwingState,
    /// Set for one tick when a strike begins: (direction, heavy). Sounds and stamina key off it.
    pub started: Option<(Dir, bool)>,
}

impl Default for Swing {
    fn default() -> Self {
        Swing::new()
    }
}

impl Swing {
    pub fn new() -> Swing {
        let state = SwingState::default();
        Swing { tune: SwingTune::default(), phase: Phase::Guard, dir: state.movement.direction(),
            t: 0.0, from: guard(), active: Intent::Jab, queued: None, state, started: None }
    }

    fn select(&mut self, movement: Move) {
        self.state.movement = movement;
        self.dir = movement.direction();
    }

    pub fn primary_press(&mut self, now: Pose) {
        self.primary_from(now, Footwork::Standing);
    }

    pub fn primary_from(&mut self, now: Pose, feet: Footwork) {
        self.primary_with_flick(now, feet, None);
    }

    pub fn primary_with_flick(&mut self, now: Pose, feet: Footwork, side: Option<CutSide>) {
        self.request(Intent::Primary { held: true, age: 0.0, feet, since_press: 0.0, side }, now);
    }

    /// Receive a flick whose final mouse packet arrived just after the press. A queued
    /// input retains the selection until the live stroke has finished.
    pub fn primary_flick(&mut self, side: CutSide, now: Pose) {
        if let Some(queued) = &mut self.queued {
            queued.latch_flick(side);
            return;
        }
        if !self.active.latch_flick(side) { return; }
        let begin_down = self.phase == Phase::Prepare && side == CutSide::Down;
        let redirect = matches!(self.phase, Phase::Windup { heavy: false }) && self.state.movement != side.movement();
        if begin_down || redirect {
            self.select(side.movement());
            self.transition(Phase::Windup { heavy: false }, now);
        }
    }

    pub fn thrust_press(&mut self, now: Pose) {
        self.request(Intent::Jab, now);
    }

    fn request(&mut self, intent: Intent, now: Pose) {
        if self.state.block_held { return; }
        match self.phase {
            Phase::Guard | Phase::LowerBlock => self.begin(intent, now),
            Phase::Block => {}
            _ => { self.queued.get_or_insert(intent); }
        }
    }

    pub fn release_primary(&mut self) {
        self.release_with_flick(None);
    }

    pub fn release_with_flick(&mut self, flick: Option<CutSide>) {
        self.active.release_primary(flick);
        if let Some(next) = &mut self.queued { next.release_primary(flick); }
    }

    fn transition(&mut self, phase: Phase, now: Pose) {
        self.phase = phase;
        self.from = now;
        self.t = 0.0;
        self.state.bite = None;
    }

    pub fn set_block(&mut self, held: bool, now: Pose) {
        if self.state.block_held == held { return; }
        self.state.block_held = held;
        if held {
            self.active.release_primary(None);
            self.queued = None;
            if !self.striking() {
                self.transition(Phase::Block, now);
            }
        } else if self.phase == Phase::Block {
            self.transition(Phase::LowerBlock, now);
        }
    }

    /// Seconds elapsed in the current input/combat phase, shared with clip playback.
    pub fn phase_elapsed(&self) -> f32 { self.t }

    /// View-local hand and blade pose from which the current phase began.
    pub fn phase_origin(&self) -> Pose { self.from }

    /// The physics target and the installed animation must reach the chamber on the same tick.
    pub fn windup_duration(&self, heavy: bool) -> f32 {
        if heavy { (self.tune.heavy_windup - self.tune.heavy_after).max(0.05) }
        else if self.state.movement.vertical() { self.tune.windup * 0.63 }
        else if self.state.link != Link::Opener { self.tune.windup * 0.74 }
        else { self.tune.windup }
    }

    pub fn strike_duration(&self, heavy: bool) -> f32 {
        match (self.state.movement, heavy) {
            (Move::Jab | Move::AdvancingThrust, false) if matches!(self.active, Intent::Jab) => self.tune.jab_strike,
            (Move::Jab | Move::AdvancingThrust, false) => self.tune.thrust_strike,
            (Move::Jab | Move::AdvancingThrust, true) => self.tune.thrust_strike * 1.1,
            (Move::Downcut | Move::Overhead, false) => self.tune.strike * 0.70,
            (Move::DescendingFinish(_), false) => self.tune.strike * 0.72,
            (_, true) => self.tune.heavy_strike,
            _ => self.tune.strike,
        }
    }

    /// Actual return time from the finish or physical contact, shared with the drawn arm.
    pub fn recovery_duration(&self) -> f32 {
        let time = if self.phase == Phase::Rebound { self.tune.rebound } else { self.tune.recover };
        if self.state.downcut_finish || matches!(self.state.movement, Move::DescendingFinish(_)) { time * 0.70 } else { time }
    }

    /// A connected downcut can start on the left when the previous cut finished there.
    pub fn downcut_from_left(&self) -> bool { self.state.downcut_left }

    fn finishing_jump_cut(&self) -> bool {
        self.state.downcut_finish && matches!(self.active, Intent::Primary { feet: Footwork::Airborne, .. })
    }

    /// The light return that starts from the low finish of an airborne cut.
    pub fn landing_return(&self) -> bool {
        self.state.link == Link::LandingReturn && matches!(self.state.movement, Move::RisingReturn(_))
            && matches!(self.phase, Phase::Windup { .. } | Phase::Strike { .. } | Phase::Recover | Phase::Rebound)
    }

    /// Movement recorded on the first primary press of this sequence.
    pub fn opener_footwork(&self) -> Option<Footwork> {
        match (self.state.link, self.active) {
            (Link::Opener, Intent::Primary { feet, .. }) => Some(feet),
            _ => None,
        }
    }

    pub fn block_active(&self) -> bool {
        self.phase == Phase::Block && self.t >= self.tune.block_time
    }

    pub fn block_engaged(&self) -> bool {
        matches!(self.phase, Phase::Block | Phase::LowerBlock)
    }

    /// Losing mouse capture must discard an uncommitted press and any buffered attack.
    pub fn cancel_input(&mut self, now: Pose) {
        self.active.release_primary(None);
        self.queued = None;
        self.set_block(false, now);
        if matches!(self.phase, Phase::Prepare | Phase::Windup { .. }) {
            self.settle(now);
        }
    }

    fn light_move(&self, feet: Footwork, side: Option<CutSide>) -> Move {
        if let Some(side) = side { return side.movement(); }
        match (self.state.link, feet) {
            (Link::Rising | Link::LandingReturn, _) => Move::RisingReturn(self.state.next_side),
            (Link::Finish, _) => Move::DescendingFinish(self.state.next_side),
            (_, Footwork::Airborne) => Move::Downcut,
            (_, Footwork::Advance) => Move::AdvancingThrust,
            (_, Footwork::Left) => Move::Sidestep(Side::Left),
            (_, Footwork::Right) => Move::Sidestep(Side::Right),
            (_, Footwork::Standing) => Move::Horizontal(self.state.next_side),
        }
    }

    fn begin(&mut self, intent: Intent, now: Pose) {
        let linked = matches!(self.phase, Phase::Recover | Phase::Rebound);
        let opens_jump = self.state.jump_opener && matches!(intent, Intent::Primary { feet: Footwork::Airborne, .. });
        if opens_jump { self.state.jump_opener = false; }
        let ended_at_side = self.state.downcut_finish || self.state.movement.side().is_some();
        if self.phase == Phase::Rebound && ended_at_side {
            // A post can stop a cut before it crosses the player's center. Use the
            // middle of the stopped blade to choose the nearby shoulder for a link.
            // A blade stopped straight ahead can return to either side.
            let middle_x = self.from.grip.x + 0.45 * self.from.q.rotate(V3::Z).x;
            if middle_x.abs() > 0.12 {
                self.state.next_side = if middle_x > 0.0 { Side::Left } else { Side::Right };
            }
        }
        self.state.downcut_left = linked && ended_at_side && self.state.next_side == Side::Right;
        self.state.link = if !linked || opens_jump {
            Link::Opener
        } else if self.finishing_jump_cut() {
            Link::LandingReturn
        } else if self.state.downcut_finish {
            Link::Rising
        } else {
            match self.state.link {
                Link::Opener => Link::Rising,
                Link::Rising | Link::LandingReturn => Link::Finish,
                Link::Finish => Link::Opener,
            }
        };
        self.state.downcut_finish = false;
        self.active = intent;
        match intent {
            // A jump chooses the opener. The next neutral tap gathers on the side
            // where the blade finished, even if the feet have yet to touch down.
            Intent::Primary { age, feet, side, .. } => {
                let light = self.light_move(feet, side);
                if self.state.link == Link::LandingReturn || light == Move::Downcut {
                    let heavy = age >= self.tune.heavy_after;
                    self.select(if heavy { Move::Overhead } else { light });
                    self.transition(Phase::Windup { heavy }, now);
                } else {
                    self.transition(Phase::Prepare, now);
                }
            }
            Intent::Jab => {
                self.select(Move::Jab);
                self.transition(Phase::Windup { heavy: false }, now);
            }
        }
    }

    /// The blade hit something hard enough to stop it. `now` is where the sword actually is.
    /// A light strike rebounds at once; a heavy one drives through for `tune.bite` first, the arm
    /// pressing the blade into what it hit, then rebounds.
    pub fn impact(&mut self, now: Pose) {
        // A thrust drives home like a heavy strike: it's the arm's push, not the blade's swing.
        let drives = matches!(self.phase, Phase::Strike { heavy: true }) || (self.striking() && self.state.movement.thrust());
        match self.phase {
            Phase::Strike { .. } if drives => {
                let left = self.state.bite.map(|b| b.0).unwrap_or(self.tune.bite);
                self.state.bite = Some((left, now));
            }
            Phase::Strike { .. } => self.rebound(now),
            _ => {}
        }
    }

    fn rebound(&mut self, now: Pose) {
        self.transition(if self.state.block_held { Phase::Block } else { Phase::Rebound }, now);
    }

    pub fn hit_scenery(&mut self, now: Pose) {
        if self.striking() { self.rebound(now); }
    }

    pub fn striking(&self) -> bool {
        matches!(self.phase, Phase::Strike { .. })
    }

    /// Not attacking: at guard or settling back to it.
    pub fn guarding(&self) -> bool {
        matches!(self.phase, Phase::Guard | Phase::Recover)
    }

    /// A heavy attack is under way (coiling or striking): the arm commits harder.
    pub fn heavy(&self) -> bool {
        matches!(self.phase, Phase::Windup { heavy: true } | Phase::Strike { heavy: true })
    }

    /// Pose along the strike at progress `s` (0 chambered, 1 followed through).
    fn strike_pose(&self, heavy: bool, s: f32) -> Pose {
        let movement = self.state.movement;
        match movement.direction() {
            Dir::Cut(r, u) => {
                // Keep the hilt within arm's reach; most of the sweep comes from the blade.
                // Each hilt path is a quadratic Bezier from the chamber through extension to the finish.
                // On the backhand the wrist crosses the body. Shorten that chamber so
                // the hand can turn inside the elbow without a one-tick flip.
                let cut_side = movement.side();
                let backhand = cut_side == Some(Side::Right);
                let across = if backhand { 0.065 } else { 0.0 };
                let vertical = movement.vertical();
                let light_down = !heavy && (vertical || matches!(movement, Move::DescendingFinish(_)));
                let (start, control, finish, travel, back, forward) = if light_down {
                    // The light diagonal chambers at eye height, extends in front
                    // of the shoulder, and finishes at the hip across the body.
                    let side = cut_side.unwrap_or(if self.state.downcut_left { Side::Right } else { Side::Left }).sign();
                    (v3(0.15 - 0.17 * side, 0.33, 0.04), v3(0.17, 0.53, -0.09),
                        v3(0.15 + 0.14 * side, 0.37, -0.42), v3(0.39 * side, 0.0, -0.92), 1.27, 1.15)
                } else if vertical {
                    (v3(0.21, 0.43, -0.04), v3(0.25, 0.41, -0.13), v3(0.18, 0.28, -0.34),
                        v3(-0.03, 0.0, -1.0), 1.90, 1.20)
                } else if !matches!(movement, Move::Horizontal(_)) {
                    let side = if backhand { 1.0 } else { -1.0 };
                    // A rising return starts low on the side where the first cut finished.
                    // The descending finish chambers above the shoulder on the opposite side.
                    let rise = if matches!(movement, Move::RisingReturn(_)) { 1.0 } else { -1.0 };
                    (v3(0.11 - 0.14 * side + across, 0.34, -0.18 - 0.10 * rise),
                     v3(0.20, 0.39, -0.21), v3(0.11 + 0.12 * side, 0.36, -0.20 + 0.09 * rise),
                     v3(r, 0.0, u), if backhand { 0.84 } else { 1.26 }, 1.12)
                } else {
                    let lift = 0.055 * (r + 1.0) * 0.5;
                    (v3(0.10 - 0.15*r + across, 0.28, -0.16 + lift), v3(0.21, 0.50, -0.30 + lift), v3(0.10 + 0.15*r, 0.31, -0.23 + lift),
                        v3(r, 0.0, -0.10), if backhand { 1.01 } else { 1.51 }, 1.19)
                };
                let t = 1.0 - s;
                let grip = start * (t*t) + control * (2.0*t*s) + finish * (s*s);
                let axis = V3::Y.cross(travel).norm_or(V3::X);
                let mut blade = Q::axis_angle(axis, -back + (back + forward) * s).rotate(V3::Y);
                if light_down {
                    // Clear the right forearm while raising the point beside the head.
                    blade = (blade + V3::X * (0.15 * t * t)).norm_or(blade);
                }
                if vertical && heavy {
                    // The high hand chambers beside the shoulder. The point rises past the
                    // top of the view and the pommel clears the inside of the wrist.
                    blade = (blade + V3::X * (0.22 * t * t)).norm_or(blade);
                    // Carry the edge around the vertical strike continuously when the blade
                    // and forearm approach the same direction in the middle of the arc.
                    let roll = -1.32 + 2.55 * s;
                    return Pose { grip, q: frame(blade, V3::X) * Q::axis_angle(V3::Z, roll) };
                }
                held_pose(grip, blade)
            }
            Dir::Thrust => {
                let back = if self.state.link != Link::Opener { v3(0.16, 0.24, -0.20) } else { v3(0.2, 0.04, -0.28) };
                let out = v3(0.08, self.tune.thrust_reach + if heavy { 0.06 } else { 0.0 }, -0.22);
                let grip = back + (out - back) * s;
                held_pose(grip, v3(-0.05, 1.0, 0.04))
            }
        }
    }

    /// Advances by `dt` and returns the pose the hand is reaching for.
    pub fn tick(&mut self, dt: f32) -> Pose {
        self.tick_with_jump(dt, None, false)
    }

    /// Sample the actual movement tick. A tap and takeoff in the same tick have the
    /// same meaning in either event order. An early tap carries its raised pose to the crest.
    pub fn tick_with_jump(&mut self, dt: f32, takeoff: Option<Pose>, rising: bool) -> Pose {
        if let Some(now) = takeoff {
            // A click can lead Space by a few input samples. Only an uncommitted
            // press within that chord belongs to takeoff. Keep an older queued cut.
            self.state.jump_opener = true;
            if let Some(Intent::Primary { since_press, feet, .. }) = &mut self.queued {
                if *since_press <= self.tune.jump_input_lead { *feet = Footwork::Airborne; }
            }
            if let Intent::Primary { since_press, feet, side, .. } = &mut self.active {
                if *since_press <= self.tune.jump_input_lead && matches!(self.phase, Phase::Prepare | Phase::Windup { heavy: false }) {
                    *feet = Footwork::Airborne;
                    let movement = side.map_or(Move::Downcut, CutSide::movement);
                    self.state.link = Link::Opener;
                    self.state.jump_opener = false;
                    if self.phase == Phase::Prepare || self.state.movement != movement {
                        self.select(movement);
                        self.transition(Phase::Windup { heavy: false }, now);
                    }
                }
            }
        }
        self.started = None;
        if let Some(next) = &mut self.queued { next.tick(dt); }
        self.active.tick(dt);
        self.t += dt;
        let tn = self.tune;
        match self.phase {
            Phase::Guard => guard(),
            Phase::Block => self.from.toward(block_pose(), ease(self.t / tn.block_time)),
            Phase::LowerBlock => {
                if self.t >= tn.block_time { self.phase = Phase::Guard; }
                self.from.toward(guard(), ease(self.t / tn.block_time))
            }
            Phase::Prepare => {
                let Intent::Primary { held, age, feet, side, .. } = self.active else { unreachable!() };
                let ready = if self.state.link == Link::Opener { Pose { grip: v3(0.19, 0.30, -0.23), q: guard().q } } else { self.from };
                let now = self.from.toward(ready, ease(self.t / tn.heavy_after));
                let heavy = age >= tn.heavy_after;
                if heavy || !held {
                    self.select(if heavy { Move::Overhead } else { self.light_move(feet, side) });
                    self.transition(Phase::Windup { heavy }, now);
                }
                now
            }
            Phase::Windup { heavy } => {
                let target = self.strike_pose(heavy, 0.0);
                let dur = self.windup_duration(heavy);
                let held = matches!(self.active, Intent::Primary { held: true, .. });
                let u = (self.t / dur).min(1.0);
                let windup = if heavy { ease(u) } else { (u + 2.0 * u*u*(3.0 - 2.0*u)) / 3.0 };
                let now = self.from.toward(target, windup);
                if let (false, Intent::Primary { age, side, .. }) = (heavy, self.active) {
                    if age >= tn.heavy_after {
                        self.select(Move::Overhead);
                        self.transition(Phase::Windup { heavy: true }, now);
                        return now;
                    }
                    // A final flick at release can redirect an anticipated opener or return.
                    if let Some(side) = side.filter(|&s| self.state.movement != s.movement()) {
                        self.select(side.movement());
                        self.transition(Phase::Windup { heavy: false }, now);
                        return now;
                    }
                }
                let waiting_for_crest = rising && !heavy && self.state.movement.vertical()
                    && matches!(self.active, Intent::Primary { feet: Footwork::Airborne, .. });
                if self.t >= dur && !held && !waiting_for_crest {
                    self.transition(Phase::Strike { heavy }, target);
                    self.started = Some((self.state.movement.direction(), heavy));
                    self.state.downcut_finish = self.state.movement.vertical() && !heavy;
                    if self.state.downcut_finish {
                        self.state.next_side = if self.state.downcut_left { Side::Left } else { Side::Right };
                    } else if let Some(side) = self.state.movement.side() {
                        self.state.next_side = side.opposite();
                    }
                    return target;
                }
                now
            }
            Phase::Strike { heavy } => {
                if let Some((left, at)) = self.state.bite {
                    let left = left - dt;
                    if left <= 0.0 {
                        self.rebound(at);
                        return at;
                    }
                    self.state.bite = Some((left, at));
                }
                let dur = self.strike_duration(heavy);
                if self.t >= dur {
                    let end = self.strike_pose(heavy, 1.0);
                    self.settle(end);
                    return end;
                }
                let time = self.t / dur;
                // An overhead spends longer easing away from the raised pose and braking at
                // the bottom. Its fastest travel falls in the middle of the downward stroke.
                let progress = if heavy { time * time * (3.0 - 2.0 * time) } else { time };
                self.strike_pose(heavy, ease(progress))
            }
            Phase::Rebound | Phase::Recover => {
                let dur = self.recovery_duration();
                let now = self.from.toward(guard(), ease(self.t / dur));
                // At the clean low finish a buffered return can gather immediately.
                // A caught blade gets the first quarter of its rebound to come free.
                let link_after = if self.finishing_jump_cut() {
                    if self.phase == Phase::Rebound { 0.25 } else { 0.0 }
                } else { 0.16 };
                if self.t >= link_after * dur {
                    if let Some(intent) = self.queued.take() {
                        self.begin(intent, now);
                        return now;
                    }
                }
                if self.t >= dur { self.phase = Phase::Guard; }
                now
            }
        }
    }

    fn settle(&mut self, end: Pose) {
        self.transition(if self.state.block_held { Phase::Block } else { Phase::Recover }, end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::DT;
    const FIRST: Dir = Dir::Cut(-1.0, 0.0);
    const SECOND: Dir = Dir::Cut(1.0, 0.0);
    const OVERHEAD: Dir = Dir::Cut(0.0, -1.0);

    fn run(s: &mut Swing, n: usize, mut each: impl FnMut(&Swing, Pose)) {
        for _ in 0..n {
            let p = s.tick(DT);
            each(s, p);
        }
    }

    fn tap(s: &mut Swing, at: Pose) {
        s.primary_press(at);
        s.release_primary();
    }

    fn reach(s: &mut Swing, phase: Phase) {
        for _ in 0..60 {
            if s.phase == phase { return; }
            s.tick(DT);
        }
        panic!("swing never reached {phase:?}");
    }

    #[test]
    fn taps_alternate_and_jabs_and_cancelled_preparations_leave_the_sequence_intact() {
        let mut s = Swing::new();
        let mut starts = Vec::new();
        let mut record = |s: &Swing, _: Pose| starts.extend(s.started);
        tap(&mut s, guard());
        run(&mut s, 60, &mut record);
        s.primary_press(guard());
        let now = s.tick(DT);
        s.set_block(true, now);
        run(&mut s, 20, &mut record);
        s.set_block(false, block_pose());
        run(&mut s, 20, &mut record);
        s.thrust_press(guard());
        run(&mut s, 60, &mut record);
        tap(&mut s, guard());
        run(&mut s, 60, &mut record);
        assert_eq!(starts, [(FIRST,false),(Dir::Thrust,false),(SECOND,false)]);
    }

    #[test]
    fn holding_primary_only_chambers_one_overhead_and_release_commits_it() {
        let mut s = Swing::new();
        s.primary_press(guard());
        let mut last = guard();
        run(&mut s, 60, |s, p| {
            let tip = |p: Pose| p.grip + p.q.rotate(V3::Z)*0.88;
            assert!((p.grip-last.grip).len() < 0.05 && (tip(p)-tip(last)).len() < 0.24);
            assert!(s.started.is_none());
            last = p;
        });
        assert_eq!(s.phase, Phase::Windup { heavy: true });
        assert!(last.grip.x > 0.12 && last.grip.y >= 0.26 && last.grip.z > guard().grip.z + 0.18);
        // The raised wrist and lower blade remain visible as the point leaves the top of the view.
        let blade_mid = last.grip + last.q.rotate(V3::Z) * 0.23;
        assert!(blade_mid.z > 0.06 && blade_mid.z < 0.65 * blade_mid.y
            && blade_mid.x.abs() < 1.18 * blade_mid.y, "overhead chamber dropped out of view: {blade_mid:?}");
        s.release_primary();
        let mut starts = Vec::new();
        run(&mut s, 65, |s,_| starts.extend(s.started));
        tap(&mut s, guard());
        run(&mut s, 60, |s,_| starts.extend(s.started));
        assert_eq!(starts, [(OVERHEAD,true),(FIRST,false)]);
    }

    #[test]
    fn a_deflected_blade_can_return_to_guard_from_either_forearm_pole() {
        let grip = v3(0.18, 0.41, -0.26);
        let forearm = (grip - ARM_ELBOW).norm_or(V3::Y);
        for axis in [forearm, -forearm, V3::X, -V3::Z] {
            let from = Pose { grip, q: frame(axis, axis) * Q::axis_angle(V3::Z, 2.3) };
            for i in 0..=32 {
                let pose = from.toward(guard(), i as f32 / 32.0);
                let (x,y,z) = (pose.q.rotate(V3::X), pose.q.rotate(V3::Y), pose.q.rotate(V3::Z));
                assert!((x.cross(y) - z).len() < 0.0001);
                assert!((x.len() - 1.0).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn vertical_cuts_follow_one_continuous_arc_through_forward() {
        let mut swing = Swing::new();
        swing.select(Move::Downcut);
        for (heavy, left) in [(false, false), (false, true), (true, false)] {
            swing.state.downcut_left = left;
            let mut last = swing.strike_pose(heavy, 0.0).q;
            for i in 1..=60 {
                let q = swing.strike_pose(heavy, i as f32 / 60.0).q;
                // The blade and its edge both have to track. A roll flip leaves the tip in place.
                for axis in [V3::Z, V3::X] {
                    assert!(last.rotate(axis).dot(q.rotate(axis)) > 0.995, "arm jumped at {i}/60");
                }
                let previous_point = last.rotate(V3::Z);
                if previous_point.y >= 0.0 {
                    assert!(q.rotate(V3::Z).z < previous_point.z);
                }
                last = q;
            }
        }
        let chamber = |heavy| swing.strike_pose(heavy, 0.0).q.rotate(V3::Z);
        assert!(chamber(false).y > 0.0 && chamber(true).y < 0.0);
    }

    #[test]
    fn buffered_hold_is_timed_from_press_and_does_not_recapture_first_cut() {
        let mut s = Swing::new();
        tap(&mut s, guard());
        let now = s.tick(DT);
        s.primary_press(now);
        let mut starts = Vec::new();
        run(&mut s, 18, |s,_| starts.extend(s.started));
        s.release_primary();
        run(&mut s, 120, |s,_| starts.extend(s.started));
        assert_eq!(starts, [(FIRST,false),(OVERHEAD,true)]);
    }

    #[test]
    fn only_one_followup_is_buffered_and_it_can_chain_from_the_actual_finish() {
        let mut s = Swing::new();
        tap(&mut s, guard());
        let mut now = guard();
        while !s.striking() { now = s.tick(DT); }
        tap(&mut s, now);
        s.thrust_press(now);
        let mut starts = Vec::new();
        let mut chained = false;
        run(&mut s, 90, |s,p| {
            if s.phase == Phase::Prepare {
                assert!((p.grip-guard().grip).len() > 0.04);
                chained = true;
            }
            starts.extend(s.started);
        });
        assert!(chained);
        assert_eq!(starts, [(Dir::Cut(0.80, 0.60),false)]);
    }

    #[test]
    fn movement_at_press_chooses_the_opener_and_holding_still_overrides_it() {
        for (side, forward, expected) in [(0,0,FIRST), (0,-1,FIRST), (0,1,Dir::Thrust),
            (-1,1,Dir::Cut(-0.92,-0.39)),(1,0,Dir::Cut(0.92,-0.39))] {
            for held in [false,true] {
                let mut s=Swing::new();
                s.primary_from(guard(), Footwork::from_axes(side, forward));
                if held { run(&mut s, 25, |s,_| assert!(s.started.is_none())); }
                s.release_primary();
                let mut moves=Vec::new();
                run(&mut s, 75, |s,_| moves.extend(s.started));
                assert_eq!(moves, [(if held { OVERHEAD } else { expected }, held)]);
            }
        }
    }

    #[test]
    fn a_deliberate_flick_survives_event_batching_and_slow_tracking_does_not_cut() {
        // Replay the same camera path with different raw packet intervals and phase
        // offsets relative to the bins. No render or simulation update is required.
        for packet_ms in [1, 4, 8, 16, 33] {
            for offset in 0..10 {
                for (dx, dy, expected) in [
                    (54.0, -32.0, Some(CutSide::Right)),
                    (-54.0, 32.0, Some(CutSide::Left)),
                    (8.0, 60.0, Some(CutSide::Down)),
                    (45.0, 50.0, Some(CutSide::Down)),
                    (50.0, 45.0, Some(CutSide::Right)),
                    (8.0, -60.0, None),
                    (5.0, 2.0, None),
                ] {
                    let mut look = SlashGesture::default();
                    let mut previous = 0.0;
                    for t in (0..=155).step_by(packet_ms) {
                        let fraction = ((t as f32 - 90.0) / 24.0).clamp(0.0, 1.0);
                        look.motion(t + offset, (fraction - previous) * dx, (fraction - previous) * dy);
                        previous = fraction;
                    }
                    assert_eq!(look.press(155 + offset, 8.0), expected, "interval {packet_ms}, offset {offset}");
                }
            }
            for (x, y) in [(0.3, 0.0), (0.0, 0.3)] {
                let mut slow = SlashGesture::default();
                for t in (0..200).step_by(packet_ms) {
                    slow.motion(t, x * packet_ms as f32, y * packet_ms as f32);
                }
                assert_eq!(slow.press(200, 8.0), None);
            }
        }
    }

    #[test]
    fn an_early_drag_can_finish_a_tap_and_one_flick_is_consumed_once() {
        let mut look = SlashGesture::default();
        assert_eq!(look.press(42, 8.0), None);
        look.motion(54, -25.0, 2.0);
        // The motion qualified near button-down. The button may stay down longer.
        look.motion(149, 40.0, 0.0);
        assert_eq!(look.release(), Some(CutSide::Left));
        assert_eq!(look.press(160, 8.0), None);
        assert_eq!(look.release(), None);
        look.motion(180, 30.0, -6.0);
        assert_eq!(look.press(300, 8.0), None);
        look.motion(390, -30.0, 1.0);
        assert_eq!(look.release(), None);

        look.motion(400, -32.0, 0.0);
        look.motion(450, 14.0, 0.0);
        assert_eq!(look.press(460, 8.0), None, "an aborted flick must not choose the old side");
        look.release();
        look.motion(500, -55.0, 0.0);
        look.motion(512, 14.0, 0.0);
        assert_eq!(look.press(513, 8.0), None, "the correction may be in the same burst");
        look.motion(517, 13.0, 1.0);
        assert_eq!(look.release(), Some(CutSide::Right));
    }

    #[test]
    fn a_reversal_before_click_selects_the_new_cut_while_recentring_after_click_keeps_the_cut() {
        for side in [CutSide::Left, CutSide::Right] {
            let (dx, opposite) = if side == CutSide::Left { (-1.0, CutSide::Right) } else { (1.0, CutSide::Left) };
            for reversing_at_press in [true, false] {
                let mut look = SlashGesture::default();
                let mut swing = Swing::new();
                look.motion(100, 30.0 * dx, 0.0);
                if reversing_at_press { look.motion(140, -6.0 * dx, 0.0); }
                let picked = look.press(145, 8.0);
                assert_eq!(picked, if reversing_at_press { None } else { Some(side) });
                swing.primary_with_flick(guard(), Footwork::Advance, picked);
                look.motion(160, -30.0 * dx, 0.0);
                swing.release_with_flick(look.release());
                let mut starts = Vec::new();
                run(&mut swing, 55, |s, _| starts.extend(s.started));
                let expected = if reversing_at_press { opposite } else { side };
                assert_eq!(starts, [(expected.movement().direction(), false)]);
            }
        }
    }

    #[test]
    fn flick_selects_the_tapped_side_over_footwork_and_buffers_that_choice() {
        for feet in [Footwork::Advance, Footwork::Left, Footwork::Right, Footwork::Standing, Footwork::Airborne] {
            for side in [CutSide::Left, CutSide::Right, CutSide::Down] {
                let mut swing = Swing::new();
                swing.primary_with_flick(guard(), feet, Some(side));
                let other = if side == CutSide::Left { CutSide::Right } else { CutSide::Left };
                swing.release_with_flick(Some(other));
                let mut starts = Vec::new();
                for _ in 0..100 {
                    let pose = swing.tick(DT);
                    if let Some(start) = swing.started {
                        starts.push(start);
                        if starts.len() == 1 {
                            swing.primary_from(pose, feet);
                            swing.release_with_flick(Some(side));
                        }
                    }
                }
                assert_eq!(starts, [(side.movement().direction(), false); 2]);
            }
        }
        let mut held = Swing::new();
        held.primary_with_flick(guard(), Footwork::Advance, Some(CutSide::Right));
        run(&mut held, 24, |s, _| assert!(s.started.is_none()));
        held.release_primary();
        let mut starts = Vec::new();
        run(&mut held, 75, |s, _| starts.extend(s.started));
        assert_eq!(starts, [(OVERHEAD, true)]);
    }

    #[test]
    fn a_downward_flick_can_start_or_end_on_button_down() {
        let mut look = SlashGesture::default();
        look.motion(80, -35.0, 0.0);
        look.motion(120, 0.0, 7.0); // starts turning down before the click
        assert_eq!(look.press(125, 8.0), None);
        look.motion(137, -2.0, 21.0);
        assert_eq!(look.release(), Some(CutSide::Down));
        look.motion(200, 3.0, 28.0);
        assert_eq!(look.press(209, 8.0), Some(CutSide::Down));
        look.motion(223, 26.0, -25.0); // recenter after button-down
        assert_eq!(look.release(), Some(CutSide::Down));
        look.motion(300, -3.0, 30.0);
        look.motion(330, 0.0, -10.0);
        assert_eq!(look.press(337, 8.0), None);
    }

    #[test]
    fn jump_and_click_share_the_takeoff_tick_and_an_early_tap_releases_at_the_crest() {
        for feet in [Footwork::Standing, Footwork::Advance, Footwork::Right] {
            for press in [-4, -3, -1, 0, 1, 6, 17] {
                let mut swing = Swing::new();
                let mut pose = guard();
                let mut strikes = Vec::new();
                for tick in -4..80 {
                    if tick == press {
                        swing.primary_from(pose, if tick <= 0 { feet } else { Footwork::Airborne });
                    }
                    if tick == press + 2 { swing.release_primary(); }
                    pose = swing.tick_with_jump(DT, (tick == 0).then_some(pose), (0..18).contains(&tick));
                    if let Some(start) = swing.started { strikes.push((tick, start)); }
                }
                assert_eq!(strikes.len(), 1);
                if press == -4 {
                    // The ground attack was already winding up outside the jump chord.
                    assert_ne!(strikes[0].1.0, OVERHEAD);
                    assert!(strikes[0].0 < 18);
                } else {
                    assert_eq!(strikes[0].1, (OVERHEAD, false));
                    assert!((18..=21).contains(&strikes[0].0));
                }
            }
        }
    }

    #[test]
    fn a_short_ascent_or_cancelled_input_cannot_leave_a_jump_attack_pending() {
        for cancel in [false, true] {
            let mut swing = Swing::new();
            let mut pose = guard();
            swing.primary_from(pose, Footwork::Airborne);
            swing.release_primary();
            let mut strikes = Vec::new();
            for tick in 0..90 {
                if tick == 3 && cancel { swing.cancel_input(pose); }
                pose = swing.tick_with_jump(DT, None, tick < 5);
                if let Some(start) = swing.started { strikes.push((tick, start)); }
            }
            assert_eq!(swing.phase, Phase::Guard);
            if cancel { assert!(strikes.is_empty()); }
            else { assert_eq!(strikes, [(5, (OVERHEAD, false))]); }
        }
    }

    #[test]
    fn takeoff_respects_a_deliberate_flick_a_heavy_hold_and_an_existing_commit() {
        for (side, held_ticks, direction, heavy) in [
            (Some(CutSide::Left), 2, FIRST, false), (Some(CutSide::Right), 2, SECOND, false),
            (None, 25, OVERHEAD, true),
        ] {
            let mut swing = Swing::new();
            swing.primary_with_flick(guard(), Footwork::Advance, side);
            let mut starts = Vec::new();
            for tick in 0..100 {
                if tick == held_ticks { swing.release_primary(); }
                swing.tick_with_jump(DT, (tick == 0).then_some(guard()), tick < 18);
                if let Some(start) = swing.started {
                    assert!(tick >= held_ticks);
                    if side.is_some() { assert!(tick < 18); }
                    starts.push(start);
                }
            }
            assert_eq!(starts, [(direction, heavy)]);
        }
        let mut swing = Swing::new();
        tap(&mut swing, guard());
        reach(&mut swing, Phase::Strike { heavy: false });
        swing.primary_from(guard(), Footwork::Advance);
        swing.release_primary();
        let mut starts = Vec::new();
        for tick in 0..90 {
            swing.tick_with_jump(DT, (tick == 0).then_some(guard()), tick < 18);
            if let Some(start) = swing.started { starts.push(start); }
        }
        assert_eq!(starts, [(OVERHEAD, false)]);
    }

    #[test]
    fn a_falling_tap_sets_the_opener_and_the_same_chain_continues_through_landing() {
        assert_eq!(Footwork::at_press(0, 1, true), Footwork::Advance);
        assert_eq!(Footwork::at_press(-1, 1, false), Footwork::Airborne);
        assert_eq!(Footwork::at_press(0, 1, false), Footwork::Airborne);
        let falling = Footwork::at_press(-1, 1, false);
        for feet in [falling, Footwork::Standing, Footwork::Advance] {
            let mut swing = Swing::new();
            swing.primary_from(guard(), falling);
            swing.tick(DT);
            swing.release_primary();
            let mut starts = Vec::new();
            for tick in 0..120 {
                let pose = swing.tick(DT);
                if let Some((dir, heavy)) = swing.started {
                    assert!(!heavy);
                    if starts.is_empty() { assert!(tick <= 5, "descent needs a short chamber"); }
                    starts.push((dir, swing.landing_return()));
                    if starts.len() < 3 {
                        swing.primary_from(pose, feet);
                        swing.release_primary();
                    }
                }
            }
            assert_eq!(starts, [(OVERHEAD, false), (Dir::Cut(0.80, 0.60), true), (Dir::Cut(-0.60, -0.80), false)]);
        }
        let mut swing = Swing::new();
        swing.primary_from(guard(), falling);
        run(&mut swing, 24, |s, _| assert!(s.started.is_none()));
        swing.release_primary();
        let mut held = Vec::new();
        run(&mut swing, 75, |s, _| held.extend(s.started));
        assert_eq!(held, [(OVERHEAD, true)]);
    }

    #[test]
    fn a_landing_link_can_still_be_redirected_charged_or_blocked() {
        // A deliberate down flick just before the jump apex is the same airborne
        // stroke. The identical input while both feet are planted is a ground combo.
        for airborne in [true, false] {
            let mut s = Swing::new();
            s.primary_with_flick(guard(), Footwork::at_press(0, 1, !airborne), Some(CutSide::Down));
            s.release_primary();
            reach(&mut s, Phase::Strike { heavy: false });
            tap(&mut s, guard());
            let mut returns = Vec::new();
            run(&mut s, 80, |s, _| {
                if let Some(start) = s.started { returns.push((start, s.landing_return())); }
            });
            assert_eq!(returns, [((Dir::Cut(0.8, 0.6), false), airborne)]);
        }

        for flick in [None, Some(CutSide::Left), Some(CutSide::Right), Some(CutSide::Down)] {
            for held_ticks in [2, 18] {
                let mut s = Swing::new();
                s.primary_from(guard(), Footwork::Airborne);
                s.release_primary();
                // Press in the last tick of the fall. Keep holding into the return chamber.
                reach(&mut s, Phase::Recover);
                s.primary_from(s.from, Footwork::Airborne);
                for _ in 0..held_ticks { s.tick(DT); assert!(s.started.is_none()); }
                s.release_with_flick(flick);
                let heavy = held_ticks >= 18;
                let dir = if heavy { OVERHEAD } else { flick.map_or(Dir::Cut(0.8, 0.6), |side| side.movement().direction()) };
                let mut starts = Vec::new();
                run(&mut s, 80, |s, _| {
                    if let Some(start) = s.started { starts.push((start, s.landing_return())); }
                });
                assert_eq!(starts, [((dir, heavy), flick.is_none() && !heavy)]);
            }
        }

        for block in [false, true] {
            let mut s = Swing::new();
            s.primary_from(guard(), Footwork::Airborne);
            s.release_primary();
            reach(&mut s, Phase::Strike { heavy: false });
            s.thrust_press(s.from);
            if block { s.set_block(true, s.from); }
            let mut starts = Vec::new();
            run(&mut s, 80, |s, _| starts.extend(s.started));
            if block {
                assert!(starts.is_empty() && s.block_active());
            } else {
                assert_eq!(starts, [(Dir::Thrust, false)]);
            }
        }
    }

    #[test]
    fn a_caught_jump_cut_keeps_its_rebound_and_returns_from_the_contact_side() {
        for obstacle in [-V3::X, V3::X] {
            let mut s = Swing::new();
            s.primary_from(guard(), Footwork::Airborne);
            s.release_primary();
            reach(&mut s, Phase::Strike { heavy: false });
            s.primary_from(s.from, Footwork::Airborne);
            s.release_primary();
            let contact = held_pose(v3(0.0, 0.4, -0.2), obstacle);
            s.hit_scenery(contact);
            let mut ticks = 0;
            while s.phase == Phase::Rebound && ticks < 60 { s.tick(DT); ticks += 1; }
            assert!(ticks >= 3 && s.landing_return());
            assert!((s.from.grip - contact.grip).len() < 0.08);
            let mut starts = Vec::new();
            run(&mut s, 80, |s, _| starts.extend(s.started));
            assert_eq!(starts, [(Dir::Cut(-obstacle.x * 0.8, 0.6), false)]);
        }
    }

    #[test]
    fn a_downcut_prepares_under_the_press_and_never_repeats_its_chamber_after_release() {
        for (feet, flick) in [(Footwork::Airborne, None), (Footwork::Advance, Some(CutSide::Down))] {
            for held_ticks in [0, 3, 6, 10] {
                let mut swing = Swing::new();
                swing.primary_with_flick(guard(), feet, flick);
                assert_eq!(swing.phase, Phase::Windup { heavy: false });
                for tick in 0..held_ticks {
                    let pose = swing.tick(DT);
                    if tick == 0 {
                        let tip = |p: Pose| p.grip + p.q.rotate(V3::Z) * 0.88;
                        assert!((tip(pose) - tip(guard())).len() > 0.015);
                    }
                    assert!(swing.started.is_none() && !swing.striking());
                }
                swing.release_primary();
                let mut strikes = Vec::new();
                for tick in 1..60 {
                    swing.tick(DT);
                    if let Some(start) = swing.started { strikes.push((tick, start)); }
                }
                assert_eq!(strikes, [((4 - held_ticks).max(1), (OVERHEAD, false))]);
                assert_eq!(swing.phase, Phase::Guard);
            }
        }
    }

    #[test]
    fn the_first_downward_packet_after_a_press_prepares_an_active_or_buffered_cut() {
        let mut look = SlashGesture::default();
        let mut swing = Swing::new();
        swing.primary_with_flick(guard(), Footwork::Advance, look.press(40, 8.0));
        let pose = swing.tick(DT);
        let side = look.motion(60, -2.0, 30.0).unwrap();
        swing.primary_flick(side, pose);
        assert_eq!(swing.phase, Phase::Windup { heavy: false });
        assert_eq!(look.motion(64, -40.0, -2.0), None);
        for _ in 0..5 { swing.tick(DT); }
        swing.release_with_flick(look.release());
        let pose = swing.tick(DT);
        assert_eq!(swing.started, Some((OVERHEAD, false)));

        swing.primary_with_flick(pose, Footwork::Advance, look.press(135, 8.0));
        let side = look.motion(143, 0.0, 26.0).unwrap();
        swing.primary_flick(side, pose);
        assert!(swing.striking());
        swing.release_with_flick(look.release());
        let mut buffered = Vec::new();
        run(&mut swing, 100, |s, _| buffered.extend(s.started));
        assert_eq!(buffered, [(OVERHEAD, false)]);
    }

    #[test]
    fn a_buffered_downcut_uses_the_side_where_the_blade_was_stopped() {
        for (opener, stopped_on, from_left) in [(CutSide::Left, V3::X, false), (CutSide::Right, -V3::X, true)] {
            let mut swing = Swing::new();
            swing.primary_with_flick(guard(), Footwork::Standing, Some(opener));
            swing.release_primary();
            for _ in 0..20 {
                swing.tick(DT);
                if swing.striking() { break; }
            }
            assert!(swing.striking());
            let caught = held_pose(v3(0.08, 0.33, -0.18), stopped_on);
            swing.hit_scenery(caught);
            swing.primary_with_flick(caught, Footwork::Standing, Some(CutSide::Down));
            swing.release_primary();
            let mut second = Vec::new();
            run(&mut swing, 80, |s, _| {
                if let Some(start) = s.started { second.push((start, s.downcut_from_left())); }
            });
            assert_eq!(second, [((OVERHEAD, false), from_left)]);
        }
    }

    #[test]
    fn a_falling_press_can_redirect_to_a_side_charge_or_rise_from_its_low_finish() {
        for charged in [false, true] {
            let mut swing = Swing::new();
            swing.primary_from(guard(), Footwork::Airborne);
            let before = swing.tick(DT);
            swing.primary_flick(CutSide::Left, before);
            assert_eq!(swing.dir, FIRST);
            if charged { run(&mut swing, 24, |s, _| assert!(s.started.is_none())); }
            swing.release_primary();
            let mut starts = Vec::new();
            run(&mut swing, 100, |s, _| starts.extend(s.started));
            assert_eq!(starts, [(if charged { OVERHEAD } else { FIRST }, charged)]);
        }
        let mut swing = Swing::new();
        // Put the previous idle alternation on the opposite side first.
        tap(&mut swing, guard());
        run(&mut swing, 70, |_, _| {});
        tap(&mut swing, guard());
        run(&mut swing, 70, |_, _| {});
        swing.primary_from(guard(), Footwork::Airborne);
        swing.release_primary();
        let mut starts = Vec::new();
        for _ in 0..100 {
            let p = swing.tick(DT);
            if let Some(start) = swing.started {
                if starts.is_empty() { tap(&mut swing, p); }
                starts.push(start);
            }
        }
        assert_eq!(starts, [(OVERHEAD, false), (Dir::Cut(0.80, 0.60), false)]);
    }

    #[test]
    fn chained_downcuts_use_the_previous_finish_side_and_set_up_the_corresponding_return() {
        for (opener, first_from_left) in [(CutSide::Left, true), (CutSide::Right, false)] {
            let mut swing = Swing::new();
            swing.primary_with_flick(guard(), Footwork::Standing, Some(opener));
            swing.release_primary();
            let mut starts = Vec::new();
            let mut sides = Vec::new();
            for _ in 0..160 {
                let pose = swing.tick(DT);
                if let Some((dir, _)) = swing.started {
                    starts.push(dir);
                    if dir == OVERHEAD { sides.push(swing.downcut_from_left()); }
                    match starts.len() {
                        1 | 2 => {
                            swing.primary_with_flick(pose, Footwork::Advance, Some(CutSide::Down));
                            swing.release_primary();
                        }
                        3 => tap(&mut swing, pose),
                        _ => {}
                    }
                }
            }
            assert_eq!(sides, [first_from_left, !first_from_left]);
            let return_x = if first_from_left { 0.80 } else { -0.80 };
            assert_eq!(starts, [opener.movement().direction(), OVERHEAD, OVERHEAD, Dir::Cut(return_x, 0.60)]);
        }
    }

    #[test]
    fn a_tap_chain_rises_then_descends_and_a_jab_can_replace_the_finish() {
        for jab in [false, true] {
            let mut swing = Swing::new();
            tap(&mut swing, guard());
            let mut starts = Vec::new();
            for tick in 0..115 {
                let pose = swing.tick(DT);
                if let Some((dir, _)) = swing.started {
                    starts.push(dir);
                    match starts.len() {
                        1 => { assert!(tick <= 8); tap(&mut swing, pose); }
                        2 if jab => swing.thrust_press(pose),
                        2 => tap(&mut swing, pose),
                        _ => {}
                    }
                }
            }
            let finish = if jab { Dir::Thrust } else { Dir::Cut(-0.60, -0.80) };
            assert_eq!(starts, [FIRST, Dir::Cut(0.80, 0.60), finish]);
            assert_eq!(swing.phase, Phase::Guard);
        }
    }

    #[test]
    fn the_two_diagonal_cuts_trace_different_visible_arcs() {
        let mut swing = Swing::new();
        let tip = |p: Pose| p.grip + p.q.rotate(V3::Z) * 0.9;
        for (movement, vertical) in [(Move::RisingReturn(Side::Right), 1.0), (Move::DescendingFinish(Side::Left), -1.0)] {
            swing.select(movement);
            let start = tip(swing.strike_pose(false, 0.0));
            let end = tip(swing.strike_pose(false, 1.0));
            assert!((end.z - start.z) * vertical > 0.55);
            assert!((end.x - start.x).abs() > 0.65);
            assert!(tip(swing.strike_pose(false, 0.5)).y > 1.15);
        }
    }

    #[test]
    fn both_side_cuts_cross_aim_with_reachable_hilts_and_consistent_wrist_roll() {
        let mut s = Swing::new();
        let mut roll = None;
        for side in [Side::Left, Side::Right] {
            s.select(Move::Horizontal(side));
            let mut last = None;
            let sign = side.sign();
            for i in 0..=60 {
                let p = s.strike_pose(false, i as f32/60.0);
                assert!(p.grip.x.abs() < 1.05*p.grip.y && p.grip.z.abs() < 0.85*p.grip.y);
                let x = sign*(p.grip + p.q.rotate(V3::Z)*0.88).x;
                if let Some(prev) = last { assert!(x >= prev); }
                if i == 0 { assert!(x < -0.55); }
                if i == 60 { assert!(x > 0.55); }
                last = Some(x);
            }
            let edge = s.strike_pose(false, 0.5).q.rotate(V3::X);
            if let Some(prev) = roll { assert!(edge.dot(prev) > 0.90); }
            roll = Some(edge);
        }
    }

    #[test]
    fn committed_heading_stays_fixed_while_the_camera_turns_then_rejoins() {
        let mut s = Swing::new();
        let mut aim = CutAim::default();
        tap(&mut s, guard());
        while !s.striking() {
            s.tick(DT);
            aim.tick(&s, Q::ID, DT);
        }
        let turn = Q::axis_angle(V3::Z, 1.5);
        while s.striking() {
            assert_eq!(aim.tick(&s, turn, DT), Q::ID);
            assert_eq!(aim.render(turn, 0.5), Q::ID);
            s.tick(DT);
        }
        let mut last = V3::Y;
        for _ in 0..12 {
            let dir = aim.tick(&s, turn, DT).rotate(V3::Y);
            assert!((dir-last).len() < 0.3);
            last = dir;
        }
        assert!((last-turn.rotate(V3::Y)).len() < 1e-5);
    }

    #[test]
    fn scenery_stops_a_jab_immediately_and_a_queued_block_raises_from_contact() {
        let mut s = Swing::new();
        s.thrust_press(guard());
        let mut now = guard();
        while !s.striking() { now = s.tick(DT); }
        s.impact(now);
        assert!(s.striking());
        s.set_block(true, now);
        assert!(!s.block_active());
        s.hit_scenery(now);
        assert_eq!(s.phase, Phase::Block);
        s.tick(s.tune.block_time);
        assert!(s.block_active());
        s.cancel_input(block_pose());
        assert!(!s.block_active());
    }
}

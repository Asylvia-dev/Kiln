//! One grounded skeleton for the player in either camera. The sword supplies the wrist pose.

#[path = "authored_body.rs"]
mod authored_body;

#[path = "arm_mesh.rs"]
mod arm_mesh;
#[path = "grip_check.rs"]
mod grip_check;

#[path = "hand_socket.rs"]
mod hand_socket;
pub use crate::combat_motion::HandPose;

use crate::modes::{check_bone, check_failed, installed};
use crate::{arms, body::Character, char_model, gpu::Gpu, sword, to_local};
use glam::{Mat3, Mat4, Quat, Vec3};
use kiln_core::{
    m::{Q, V3},
    player::Ground,
};
use kiln_formats::{bsa::Assets, UNIT_M};

const KIT: [&str; 5] = [
    r"meshes\armor\blades\bladesarmor_1.nif",
    r"meshes\armor\blades\bladesgauntlets_1.nif",
    r"meshes\armor\iron\male\boots_1.nif",
    r"meshes\armor\iron\male\helmet.nif",
    r"meshes\actors\character\character assets\malehead.nif",
];

const IRON_KIT: [&str; 5] = [
    r"meshes\armor\iron\male\cuirasslight_1.nif",
    r"meshes\armor\iron\male\gauntlets_1.nif",
    KIT[2], KIT[3], KIT[4],
];

#[derive(Clone, Copy)]
struct Limb {
    root: usize,
    mid: usize,
    end: usize,
}

pub struct PlayerBody {
    kit: [&'static str; 5],
    hands: hand_socket::Hands,
    ch: Character,
    authored: Option<authored_body::AuthoredBody>,
    bind: Vec<Mat4>,
    local: Vec<Mat4>,
    spine: usize,
    clavicle: usize,
    palm_axis: Vec3,
    weapon: usize,
    neck: usize,
    arms: [Limb; 2],
    fore_twist: [usize; 2],
    elbow: Option<(Quat, Quat)>,
    legs: [Limb; 2],
    ids: Vec<usize>,
    first_visible: Vec<bool>,
    gait: Gait,
    pub hips: Hips,
}

/// How the hips follow the legs while walking (live tuning: `body.hip_spring`, `body.landing_crouch`).
#[derive(Clone, Copy, Debug)]
pub struct Hips {
    /// How quickly the hips settle to the height the boots need (rad/s, critically damped).
    pub spring: f32,
    /// The deepest crouch (m) the hips start toward for a boot that has yet to land.
    pub landing_crouch: f32,
    /// How much lower than a landing needs (m) the hips go, so a deeper plant finds them ready.
    pub landing_margin: f32,
    /// Ticks on which a planted boot had to pull the hips down past the spring (for checks).
    pub clamps: u32,
}

impl Default for Hips {
    fn default() -> Self {
        Hips { spring: 16.0, landing_crouch: 0.2, landing_margin: 0.05, clamps: 0 }
    }
}

// Feet are stored in render metres. A support foot stays at its world position until lift-off.
struct Gait {
    last: Option<Vec3>,
    flight_weight: f32,
    feet: [Vec3; 2],
    prev: [Vec3; 2],
    phase: f32,
    stance: [bool; 2],
    takeoff: [Vec3; 2],
    /// Where each boot will plant: a swinging boot's landing spot, a planted boot's own.
    land: [Vec3; 2],
}

/// The eye tips over the collar as the head bows, within the player's collision radius.
/// The hand remains rooted to the shoulders while the player inspects their own torso.
pub fn first_eye(eye: Vec3, yaw: f32, pitch: f32) -> Vec3 {
    let bow = (-pitch / 1.4).clamp(0.0, 1.0);
    let forward = Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
    eye + forward * (0.30 * bow * bow) - Vec3::Y * (0.025 * bow)
}

pub fn heading(basis: Q) -> f32 {
    let f = basis.rotate(V3::Y);
    (-f.x).atan2(f.y)
}

fn nominal(feet: Vec3, yaw: f32, side: usize) -> Vec3 {
    let x = if side == 0 { -0.145 } else { 0.145 };
    let z = if side == 0 { -0.015 } else { 0.095 };
    feet + Quat::from_rotation_y(yaw) * Vec3::new(x, 0.0, z)
}

fn on_floor(ground: &impl Ground, feet: Vec3, mut at: Vec3) -> Vec3 {
    let h = ground.floor(at.x, feet.y, at.z);
    at.y = if h.is_finite() { h.clamp(feet.y - 0.32, feet.y + 0.32) } else { feet.y };
    at
}

impl Gait {
    fn new() -> Gait {
        Gait { last: None, flight_weight: 0.0, feet: [Vec3::ZERO; 2], prev: [Vec3::ZERO; 2], phase: 0.0, stance: [true; 2], takeoff: [Vec3::ZERO; 2], land: [Vec3::ZERO; 2] }
    }

    fn tick(&mut self, ground: &impl Ground, at: Vec3, yaw: f32, grounded: bool, dt: f32) {
        let nominal = [nominal(at, yaw, 0), nominal(at, yaw, 1)];
        let last = self.last.replace(at);
        self.prev = self.feet;
        self.flight_weight = if grounded { 0.0 } else {
            // Reach the flight pose as the boots leave the ground and extend
            // again for the landing. Walking off a ledge eases into it as well.
            let clearance = at.y - ground.floor(at.x, at.y, at.z);
            let t = (clearance / 0.60).clamp(0.0, 1.0);
            (t * t * (3.0 - 2.0 * t)).min(self.flight_weight + 6.0 * dt)
        };
        if !grounded || last.is_none_or(|f| f.distance(at) > 1.0) {
            self.feet = nominal.map(|f| if grounded { on_floor(ground, at, f) } else { f });
            if last.is_none() || last.is_some_and(|f| f.distance(at) > 1.0) {
                self.prev = self.feet;
            }
            self.stance = [true; 2];
            self.phase = 0.0;
            self.land = self.feet;
            return;
        }
        let velocity = ((at - last.unwrap()) / dt).with_y(0.0);
        let speed = velocity.length();
        if speed < 0.05 && (0..2).all(|i| (self.feet[i] - on_floor(ground, at, nominal[i])).length() < 0.018) {
            self.feet = nominal.map(|f| on_floor(ground, at, f));
            self.stance = [true; 2];
            self.land = self.feet;
            return;
        }
        // A sprint has an airborne interval between support feet. Keeping one foot nailed down
        // for an entire running step would put it metres behind the player at full speed.
        let period = (0.70 - 0.030 * speed).clamp(0.40, 0.70);
        let duty = (0.48 - 0.028 * speed).clamp(0.20, 0.48);
        let lead = velocity * (0.5 * period * duty);
        self.phase = (self.phase + dt / period).fract();
        for i in 0..2 {
            let phase = (self.phase + 0.50 * i as f32).fract();
            if phase < duty {
                if !self.stance[i] {
                    self.feet[i] = on_floor(ground, at, nominal[i] + lead);
                }
                self.stance[i] = true;
            } else {
                if self.stance[i] {
                    self.takeoff[i] = (self.feet[i] - nominal[i]).with_y(0.);
                    self.stance[i] = false;
                }
                let t = (phase - duty) / (1.0 - duty);
                let arc = 4.0 * t * (1.0 - t);
                let travel = self.takeoff[i].lerp(lead, t * t * (3.0 - 2.0 * t));
                let lift = (0.035 + 0.014 * speed).min(0.16);
                self.feet[i] = on_floor(ground, at, nominal[i] + travel) + Vec3::Y * (arc * arc * lift);
                // Where this boot will plant, as the hips will see it then: the ground's height at
                // the spot it lands on, the usual stride ahead of where the body will be by then.
                let remaining = (1.0 - t) * (1.0 - duty) * period;
                self.land[i] = on_floor(ground, at, nominal[i] + lead + velocity * remaining) - velocity * remaining;
                continue;
            }
            self.land[i] = self.feet[i];
        }
    }
}

fn pos(m: Mat4) -> Vec3 {
    m.w_axis.truncate()
}
fn placed(r: Mat3, t: Vec3) -> Mat4 {
    let mut m = Mat4::from_mat3(r);
    m.w_axis = t.extend(1.0);
    m
}

impl PlayerBody {
    pub fn load(archives: &Assets) -> Result<Self, String> {
        let (ch, kit) = match Character::load_shaded(archives, crate::SKELETON, &KIT) {
            Ok(ch) => (ch, KIT),
            Err(preferred) => {
                let iron = Character::load_shaded(archives, crate::SKELETON, &IRON_KIT)
                    .map_err(|fallback| format!("player armor: {preferred}; iron fallback: {fallback}"))?;
                eprintln!("kiln: using iron player armor: {preferred}");
                (iron, IRON_KIT)
            }
        };
        Self::from_character(archives, ch, kit)
    }

    /// Another fighter on the same skeleton and moveset, wearing `kit` (body, hands, feet, head
    /// gear, head). The bandit uses this, so his cuts come from the player's own clips.
    pub fn load_kit(archives: &Assets, kit: [&'static str; 5]) -> Result<Self, String> {
        let ch = Character::load_shaded(archives, crate::SKELETON, &kit)?;
        Self::from_character(archives, ch, kit)
    }

    pub fn character(&self) -> &Character {
        &self.ch
    }

    fn from_character(archives: &Assets, mut ch: Character, kit: [&'static str; 5]) -> Result<Self, String> {
        for part in &mut ch.parts {
            if part.name.starts_with(KIT[1]) { arm_mesh::round_fingers(part, &ch.skel.names); }
        }
        let find = |name: &str| ch.skel.find(name).ok_or_else(|| format!("player skeleton lacks {name}"));
        let limb = |a, b, c| -> Result<Limb, String> { Ok(Limb { root: find(a)?, mid: find(b)?, end: find(c)? }) };
        let arms = [
            limb("NPC L UpperArm [LUar]", "NPC L Forearm [LLar]", "NPC L Hand [LHnd]")?,
            limb("NPC R UpperArm [RUar]", "NPC R Forearm [RLar]", "NPC R Hand [RHnd]")?,
        ];
        let legs = [
            limb("NPC L Thigh [LThg]", "NPC L Calf [LClf]", "NPC L Foot [Lft ]")?,
            limb("NPC R Thigh [RThg]", "NPC R Calf [RClf]", "NPC R Foot [Rft ]")?,
        ];
        let (weapon, spine, clavicle) = (find("WEAPON")?, find("NPC Spine [Spn0]")?, find("NPC R Clavicle [RClv]")?);
        let neck = find("NPC Neck [Neck]")?;
        let fore_twist = [find("NPC R ForearmTwist2 [RLt2]")?, find("NPC R ForearmTwist1 [RLt1]")?];
        let bind = ch.bind_world();
        let mut local = ch.skel.bind_local.clone();
        arm_mesh::fit_grip(&ch.skel, &mut local, weapon, kit[1] == KIT[1]);
        let fist = ch.skel.world(&local);
        let hand = fist[arms[1].end];
        let knuckles = [find("NPC R Finger10 [RF10]")?, find("NPC R Finger40 [RF40]")?];
        let palm_center = (pos(fist[knuckles[0]]) + pos(fist[knuckles[1]])) * 0.5;
        let palm_axis = hand.inverse().transform_point3(palm_center).normalize();
        // The free hand balances the sword with relaxed, slightly flexed fingers.
        for finger in 1..=4 {
            for (joint, angle) in [0.32, 0.48, 0.30].into_iter().enumerate() {
                if let Some(i) = ch.skel.find(&format!("NPC L Finger{finger}{joint} [LF{finger}{joint}]")) {
                    let axis = (Mat3::from_mat4(bind[i]).transpose() * Vec3::NEG_Y).normalize();
                    local[i] *= Mat4::from_axis_angle(axis, angle);
                }
            }
        }
        let first_visible = ch.parts.iter().map(|p| !p.name.starts_with(kit[3]) && !p.name.starts_with(kit[4])).collect();
        let authored = authored_body::AuthoredBody::load(archives, &ch, local[weapon]).map_err(|e| eprintln!("kiln: native combat motion unavailable: {e}")).ok();
        let hands = hand_socket::Hands::new(&ch.skel, &bind, spine, clavicle)?;
        Ok(Self { kit, hands, ch, authored, bind, local, spine, clavicle, palm_axis, weapon, neck, arms, fore_twist, elbow: None, legs, ids: Vec::new(), first_visible, gait: Gait::new(), hips: Hips::default() })
    }

    /// Forget the feet and elbow carried from earlier ticks, as if just loaded. The clips reset
    /// on the next `motion_target` with a zero step. A replayed fight starts from the same bits.
    pub fn reset(&mut self) {
        self.gait = Gait::new();
        self.elbow = None;
    }

    pub fn tick(&mut self, ground: &impl Ground, feet: Vec3, yaw: f32, grounded: bool, dt: f32) {
        self.gait.tick(ground, feet, yaw, grounded, dt);
    }

    // Replace the world transforms of a few joints. Children keep their authored parent offset.
    fn apply(&self, local: &mut [Mat4], world: &mut [Mat4], overrides: &[(usize, Mat4)]) {
        for i in 0..world.len() {
            let parent = self.ch.skel.parent[i].map_or(Mat4::IDENTITY, |p| world[p]);
            if let Some((_, value)) = overrides.iter().find(|(j, _)| *j == i) {
                world[i] = *value;
                local[i] = parent.inverse() * *value;
            } else {
                world[i] = parent * local[i];
            }
        }
    }

    fn solve(&self, local: &mut [Mat4], world: &mut [Mat4], limb: Limb, target: Mat4, pole: Vec3, tracked: Option<Quat>) {
        let [a, b, c] = [limb.root, limb.mid, limb.end].map(|i| pos(self.bind[i]));
        let start = pos(world[limb.root]);
        let (upper, lower) = (b - a, c - b);
        let (l1, l2) = (upper.length(), lower.length());
        let delta = pos(target) - start;
        let dir = delta.normalize_or(Vec3::NEG_Z);
        let reach = delta.length().clamp((l1 - l2).abs() + 0.01, (l1 + l2) * 0.9995);
        let ahead = (l1 * l1 - l2 * l2 + reach * reach) / (2.0 * reach);
        let natural = (pole - dir * dir.dot(pole)).normalize_or(Vec3::X);
        let sword_arm = limb.end == self.arms[1].end;
        let hand_from_bind = Mat3::from_mat4(target) * Mat3::from_mat4(self.bind[limb.end]).transpose();
        let neutral_forearm = (hand_from_bind * lower).normalize();
        let ortho = if let Some(frame) = tracked {
            Quat::from_rotation_arc(frame * Vec3::X, dir) * (frame * Vec3::Y)
        } else if sword_arm {
            // The elbow lies on a circle perpendicular to the shoulder-to-wrist line. Pick the
            // swivel that brings the forearm into the heel of the palm. The outward/downward
            // component keeps the elbow on the body's outside when the wrist approaches extension.
            let neutral = dir * dir.dot(neutral_forearm) - neutral_forearm;
            (neutral + natural * 0.16).normalize_or(natural)
        } else { natural };
        let mid = start + dir * ahead + ortho * (l1 * l1 - ahead * ahead).max(0.0).sqrt();
        let end = start + dir * reach;
        let n0 = upper.cross(lower);
        let n = (mid - start).cross(end - mid);
        let orient = |v, rest, i: usize| arms::frame(v, n) * arms::frame(rest, n0).transpose() * Mat3::from_mat4(self.bind[i]);
        let axis = (end - mid).normalize();
        let mut fore = orient(end - mid, lower, limb.mid);
        let mut residual = 0.0;
        if sword_arm {
            // Pronation belongs to the forearm. Carry the neutral wrist frame onto the actual
            // forearm axis and compare it with the bend-plane frame. These differ only by twist.
            let neutral_frame = hand_from_bind * Mat3::from_mat4(self.bind[limb.mid]);
            let rolled = Mat3::from_quat(Quat::from_rotation_arc(neutral_forearm, axis)) * neutral_frame;
            let ref_axis = (fore.transpose() * n.normalize_or(Vec3::X)).normalize();
            let (a, b) = (fore * ref_axis, rolled * ref_axis);
            // A smooth periodic residual shares rotation near the cuff without introducing a
            // 180-degree branch flip when an interpolated physical blade crosses the half-turn.
            residual = 0.45 * axis.dot(a.cross(b));
            fore = Mat3::from_axis_angle(axis, -residual) * rolled;
        }
        self.apply(
            local,
            world,
            &[
                (limb.root, placed(orient(mid - start, upper, limb.root), start)),
                (limb.mid, placed(fore, mid)),
                (limb.end, placed(Mat3::from_mat4(target), end)),
            ],
        );
        if sword_arm {
            // Skyrim's distal twist follows the hand; its proximal sibling carries half.
            let twisted = self.fore_twist.map(|i| {
                let share = if i == self.fore_twist[0] { 0.5 } else { 1.0 };
                let rot = Mat3::from_axis_angle(axis, residual * share);
                (i, placed(rot * Mat3::from_mat4(world[i]), mid + rot * (pos(world[i]) - mid)))
            });
            self.apply(local, world, &twisted);
        }
    }

    /// The wrist can reach the same point with many elbow positions. Carry its swivel at
    /// simulation rate so a new stroke cannot swap between them in a single rendered frame.
    pub fn advance_arm(&mut self, feet: Vec3, yaw: f32, origin: Vec3, grip: V3, q: Q, dt: f32) {
        let (grip, q) = self.hands.sword_frame(feet, yaw, origin, grip, q);
        let (desired, _) = self.authored_bones(feet, yaw, origin, grip, q, 1.0, None)
            .unwrap_or_else(|| self.bones(feet, yaw, origin, grip, q, 1.0, None));
        let arm = self.arms[1];
        let [s,e,w] = [arm.root, arm.mid, arm.end].map(|i| pos(desired[i]));
        let dir = (w-s).normalize();
        let v = e - s;
        let goal = (v - dir * dir.dot(v)).normalize_or(Vec3::NEG_Z);
        let aligned = self.elbow.map(|(_, last)| Quat::from_rotation_arc(last * Vec3::X, dir) * (last * Vec3::Y));
        let pole = aligned.map_or(goal, |old| {
            let angle = dir.dot(old.cross(goal)).atan2(old.dot(goal));
            // The shoulder can turn the upper arm about 10 degrees per tick during a quick cut.
            let turn = (angle * (1.0 - (-32.0 * dt).exp())).clamp(-11.0 * dt, 11.0 * dt);
            Quat::from_axis_angle(dir, turn) * old
        });
        let next = Quat::from_mat3(&Mat3::from_cols(dir, pole, dir.cross(pole))).normalize();
        self.elbow = Some((self.elbow.map_or(next, |(_,last)| last), next));
    }

    fn ankles(&self, feet: Vec3, yaw: f32, alpha: f32) -> [Vec3; 2] {
        [0, 1].map(|i| {
            let at = if self.gait.last.is_some() { self.gait.prev[i].lerp(self.gait.feet[i], alpha) } else { nominal(feet, yaw, i) };
            self.ankle_at(feet, yaw, i, at)
        })
    }

    /// Each ankle where its boot will plant (character space), for the hips to prepare.
    fn landing_ankles(&self, feet: Vec3, yaw: f32) -> [Vec3; 2] {
        [0, 1].map(|i| {
            let at = if self.gait.last.is_some() { self.gait.land[i] } else { nominal(feet, yaw, i) };
            self.ankle_at(feet, yaw, i, at)
        })
    }

    fn ankle_at(&self, feet: Vec3, yaw: f32, i: usize, at: Vec3) -> Vec3 {
        let d = to_local(feet, at);
        Quat::from_rotation_z(-yaw) * Vec3::new(d.x, d.y, d.z) / UNIT_M + Vec3::Z * pos(self.bind[self.legs[i].end]).z
    }

    /// The returned hand error is the distance from the held sword socket, in metres.
    pub fn pose(&self, feet: Vec3, yaw: f32, origin: Vec3, grip: V3, q: Q, alpha: f32) -> (Vec<Mat4>, f32) {
        let tracked = self.elbow.map(|(a,b)| a.slerp(b, alpha));
        let (grip, q) = self.hands.sword_frame(feet, yaw, origin, grip, q);
        let (mut pose, error) = self.authored_bones(feet, yaw, origin, grip, q, alpha, tracked)
            .unwrap_or_else(|| self.bones(feet, yaw, origin, grip, q, alpha, tracked));
        self.hands.place(&mut pose);
        if let Some(arms) = self.authored.as_ref().and_then(|s| s.clips.hands.as_ref()) {
            arms.pose(&self.ch.skel, &mut pose, alpha);
        }
        (pose, error)
    }

    fn bones(&self, feet: Vec3, yaw: f32, origin: Vec3, grip: V3, q: Q, alpha: f32, tracked: Option<Quat>) -> (Vec<Mat4>, f32) {
        let quat = Quat::from_rotation_z(-yaw);
        let rel = grip - to_local(origin, feet);
        let weapon = Mat4::from_quat(quat) * sword::mesh_model(Mat4::IDENTITY, rel, q);
        let wrist = weapon * self.local[self.weapon].inverse();
        let mut local = self.local.clone();
        // The eye sits just ahead of the collar. Lower the pelvis to leave knees and elbows bent.
        let ankles = self.ankles(feet, yaw, alpha);
        // When a boot is on a lower stair, the hips descend as far as either leg needs.
        let mut base = Vec3::new(0.0, -0.14, -0.085) / UNIT_M;
        for (leg, &ankle) in self.legs.iter().zip(&ankles) {
            let [a, b, c] = [leg.root, leg.mid, leg.end].map(|i| pos(self.bind[i]));
            let span = (a.distance(b) + b.distance(c)) * 0.992;
            let lateral = (a + base - ankle).truncate().length_squared();
            let max_hip = ankle.z + (span * span - lateral).max(0.0).sqrt();
            base.z = base.z.min(max_hip - a.z);
        }
        base.z = base.z.max(-0.38 / UNIT_M);
        local[0] = Mat4::from_translation(base) * local[0];
        let mut world = self.ch.skel.world(&local);
        let hand = pos(wrist) * UNIT_M;
        // The ribs turn with a crossing hand; hips and soles stay grounded under them.
        // Draw the sword shoulder back when chambering the jab beside the ribs. This gives
        // the pommel room against a breastplate while preserving the original level jab.
        let tuck = ((0.17 - pos(weapon).y * UNIT_M) / 0.14).clamp(0.0, 1.0);
        let tuck = tuck * tuck * (3.0 - 2.0 * tuck);
        let twist = ((0.21 - hand.x) * 1.45).clamp(-0.46, 0.70) - 0.20 * tuck;
        let lean = ((hand.y - 0.12) * 0.80).clamp(0.0, 0.36) - 0.265 * tuck;
        let spine = world[self.spine];
        let spine_rot = Mat3::from_rotation_z(twist) * Mat3::from_rotation_x(-lean);
        self.apply(&mut local, &mut world, &[(self.spine, placed(spine_rot * Mat3::from_mat4(spine), pos(spine)))]);
        // Lead extension with the clavicle. Reaching just for the wrist can leave the hand
        // in range while its heel still folds backwards at the end of a nearly locked elbow.
        let right = self.arms[1];
        let shoulder = pos(world[right.root]);
        let lower = pos(self.bind[right.end]) - pos(self.bind[right.mid]);
        let upper = pos(self.bind[right.mid]).distance(pos(self.bind[right.root]));
        let rotation = Mat3::from_mat4(wrist) * Mat3::from_mat4(self.bind[right.end]).transpose();
        let desired_elbow = pos(wrist) - rotation * lower;
        let delta = desired_elbow - shoulder;
        let advance = delta.normalize_or_zero() * (delta.length() - upper).clamp(0.0, 0.105 / UNIT_M);
        let clavicle = Mat4::from_translation(advance) * world[self.clavicle];
        self.apply(&mut local, &mut world, &[(self.clavicle, clavicle)]);
        self.solve(&mut local, &mut world, right, wrist, Vec3::new(0.85, -0.42, -0.95), tracked);

        let left = self.arms[0];
        let counter = (hand.x - 0.17).clamp(-0.35, 0.35);
        let off_hand = Vec3::new(-0.28 - 0.12 * counter, 0.36 + 0.18 * counter, 1.39) / UNIT_M;
        let relaxed = Mat3::from_rotation_x(1.0) * Mat3::from_mat4(self.bind[left.end]);
        self.solve(&mut local, &mut world, left, placed(relaxed, off_hand), Vec3::new(-0.85, -0.70, -0.65), None);
        for (i, leg) in self.legs.iter().enumerate() {
            let ankle = ankles[i];
            self.solve(&mut local, &mut world, *leg, placed(Mat3::from_mat4(self.bind[leg.end]), ankle), Vec3::Y, None);
        }
        let miss = pos(world[self.weapon]).distance(pos(weapon)) * UNIT_M;
        (world, miss)
    }

    /// Direction of the heel of the hand through the middle of the index/little knuckles,
    /// relative to the incoming forearm. A connected socket can still fold 140 degrees here.
    fn palm_bend(&self, pose: &[Mat4], knuckles: [usize; 2]) -> f32 {
        let arm = self.arms[1];
        let wrist = pos(pose[arm.end]);
        let palm = 0.5 * (pos(pose[knuckles[0]]) + pos(pose[knuckles[1]])) - wrist;
        palm.angle_between(wrist - pos(pose[arm.mid])).to_degrees()
    }

    /// Sole positions under the posed ankles at full foot contact, in render metres.
    pub(super) fn standing_soles(&self, pose: &[Mat4], feet: Vec3, yaw: f32) -> [Vec3; 2] {
        let model = char_model(feet, yaw);
        self.legs.map(|leg| model.transform_point3(pos(pose[leg.end])) - Vec3::Y * (pos(self.bind[leg.end]).z * UNIT_M))
    }

    pub fn upload(&mut self, gpu: &mut Gpu) {
        self.ids = self.ch.parts.iter().enumerate().map(|(i, _)| self.ch.upload_skin(gpu, i, &self.bind)).collect();
    }

    /// A stepping cut can bring the raised collar through the usual eye point. Follow the
    /// forward lean only when it reaches eye height, using the exact pose drawn this frame.
    pub fn clear_collar(&self, eye: Vec3, view_yaw: f32, pose: &[Mat4], feet: Vec3, body_yaw: f32) -> Vec3 {
        let model = char_model(feet, body_yaw);
        let neck = model.transform_point3(pos(pose[self.neck]));
        let forward = Quat::from_rotation_y(view_yaw) * Vec3::NEG_Z;
        let near_eye = ((neck.y - eye.y + 0.24) / 0.11).clamp(0.0, 1.0);
        let lean = ((neck - eye).dot(forward) + 0.07).clamp(0.0, 0.22);
        // When the camera is still easing up a step, the collar can rise above it.
        // Keep the lens at least an eye-to-neck distance above the actual neck.
        let lift = (neck.y + 0.135 - eye.y).max(0.0);
        let eye = eye + Vec3::Y * lift + forward * (lean * near_eye * near_eye * (3.0 - 2.0 * near_eye));
        // A point-first extension can draw the sleeve up beside the face. Ease
        // the eye slightly above and to the left of the raised sword shoulder.
        let arm = self.arms[1];
        let shoulder = model.transform_point3(pos(pose[arm.root]));
        let upper = model.transform_point3(pos(pose[arm.mid])) - shoulder;
        let at = ((eye - shoulder).dot(upper) / upper.length_squared().max(1e-5)).clamp(0.0, 1.0);
        let distance = eye.distance(shoulder + upper * at);
        let proximity = ((0.32 - distance) / 0.15).clamp(0.0, 1.0);
        let ease = proximity * proximity * (3.0 - 2.0 * proximity);
        eye + (Vec3::Y - forward.cross(Vec3::Y)) * (0.025 * ease)
    }

    pub fn draw(&self, gpu: &Gpu, pose: &[Mat4], feet: Vec3, yaw: f32, first: bool, fly: bool) {
        let model = char_model(feet, yaw);
        for (i, &id) in self.ids.iter().enumerate() {
            let visible = !fly && (!first || self.first_visible[i]);
            gpu.set_dynamic_visible(id, visible);
            if visible {
                self.ch.update_skin(gpu, id, i, pose, model);
            }
        }
    }
}

/// Exercise the same physical hilt and skinned avatar used by the window. Keep one GPU upload
/// across the four views so the diagnostic can be run on demand at full scene size.
pub fn check(
    arch: &Assets,
    w: &crate::world::WorldData,
    ground: &crate::Collision,
    bandit: &Character,
    mut rd: crate::ragdoll::Ragdoll,
    feet: Vec3,
    yaw: f32,
    shot: Option<&str>,
) -> bool {
    use crate::{gpu::Camera, tuning::Tuning, DT, EYE};
    use kiln_core::swing::{guard, Swing};
    let mut player = installed("load player armor and skeleton", PlayerBody::load(arch));
    let t = Tuning::default();
    let sword_mesh = installed("load player sword", crate::body::Prop::load(arch, crate::SWORD, &["Scb"]));
    let eye = to_local(rd.origin, feet + Vec3::Y * EYE);
    let mut gpu = shot.map(|_| {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .unwrap_or_else(|| check_failed("player capture", "no GPU adapter"));
        let mut gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
        gpu.upload(w);
        player.upload(&mut gpu);
        let bandit_pose = rd.bone_world(bandit, 1.0);
        for (i, p) in bandit.parts.iter().enumerate() {
            let vertices = bandit.skin(i, &bandit_pose);
            let id = gpu.add_dynamic(&vertices, &p.indices, &p.texture, p.alpha_test, p.two_sided);
            gpu.update_dynamic(id, &vertices, rd.model());
        }
        let ids: Vec<_> = sword_mesh.parts.iter().map(|(v, i, t, a, two)| gpu.add_dynamic(v, i, t, *a, *two)).collect();
        (gpu, ids)
    });
    player.tick(ground, feet, yaw, true, DT);
    let basis = sword::view_basis(yaw, -0.05);
    let mut swing = Swing::new();
    let initial = player.motion_target(feet, rd.origin, eye, basis, &swing, guard(), guard(), 0.0);
    let blade = sword::Sword::attach(&mut rd, initial, &t.sword);
    let knuckles = [check_bone(&player.ch.skel, "NPC R Finger10 [RF10]"), check_bone(&player.ch.skel, "NPC R Finger40 [RF40]")];
    let mut miss = 0.0f32;
    let mut chamber_bend = f32::MAX;
    let mut materials = false;
    let mut surfaces = true;
    let mut source_cut = false;
    let mut rest_elbow = Vec3::ZERO;
    let mut aim = kiln_core::swing::CutAim::default();
    for k in 0..350 {
        let bow = ((k as f32 - 35.0) / 18.0).clamp(0.0, 1.0).min(((100.0 - k as f32) / 18.0).clamp(0.0, 1.0));
        let pitch = -0.05 - 1.36 * bow;
        let turned = ((k as f32 - 131.0) / 8.0).clamp(0.0, 1.0);
        let cam_yaw = yaw + turned * 150f32.to_radians();
        match k {
            113 => {
                swing.primary_press(guard());
                swing.release_primary();
            }
            169 => swing.primary_press(guard()),
            206 => swing.release_primary(),
            258 => swing.thrust_press(guard()),
            307 => swing.set_block(true, guard()),
            331 => swing.set_block(false, guard()),
            _ => {}
        }
        let commanded = swing.tick(DT);
        let basis = aim.tick(&swing, sword::view_basis(cam_yaw, pitch), DT);
        let yaw = heading(basis);
        player.tick(ground, feet, yaw, true, DT);
        let target = player.motion_target(feet, rd.origin, eye, basis, &swing, commanded, commanded, DT);
        blade.set_force(&mut rd, &t.sword, sword::Sword::force_for(&swing, &t.combat));
        blade.drive_pose(&mut rd, &swing, target, DT);
        rd.assist(&t.stance, DT);
        rd.step(DT, ground);
        let (g, q) = blade.pose(&rd, 1.0);
        player.advance_arm(feet, yaw, rd.origin, g, q, crate::DT);
        let (pose, err) = player.pose(feet, yaw, rd.origin, g, q, 1.0);
        miss = miss.max(err);
        if k == 110 {
            rest_elbow = pos(pose[player.arms[1].mid]) * UNIT_M;
        }
        if k == 123 || k == 130 {
            let (free, _) = player.pose(feet, yaw, rd.origin, target.0, target.1, 1.0);
            source_cut |= player.sampled_cut_matches(&free, rest_elbow);
        }
        if k == 130 { materials = player.ch.check_armor_materials(&pose, [player.kit[0], player.kit[1]]); }
        if k == 200 { chamber_bend = player.palm_bend(&pose, knuckles); }
        let label = match k {
            34 => "ready",
            74 => "look-down",
            130 => "cut",
            164 => "third",
            200 => "overhead",
            216 => "strike",
            326 => "block",
            _ => continue,
        };
        if matches!(label, "ready" | "cut" | "overhead" | "strike" | "block") {
            surfaces &= grip_check::inspect(&player.ch, [player.kit[0],player.kit[1]], &pose, player.weapon, &sword_mesh, label);
        }
        if let (Some(path), Some((gpu, ids))) = (shot, gpu.as_mut()) {
            let prop = &sword_mesh;
            let first = label != "third";
            let mut cam = Camera { pos: feet + Vec3::Y * EYE, yaw: cam_yaw, pitch, fov_y: 70f32.to_radians() };
            if first {
                cam.pos = player.clear_collar(first_eye(cam.pos, cam.yaw, cam.pitch), cam.yaw, &pose, feet, yaw);
            } else {
                cam.pos += -cam.dir() * 3.5 + Vec3::Y * 0.3;
            }
            gpu.set_pushers(&[feet.extend(0.4)]);
            player.draw(gpu, &pose, feet, yaw, first, false);
            for (p, id) in prop.parts.iter().zip(ids) {
                gpu.update_dynamic(*id, &p.0, sword::mesh_model(rd.model(), g, q));
            }
            let path = std::path::Path::new(path);
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let out = path.with_file_name(format!("{stem}-player-{label}.png"));
            gpu.screenshot(&cam, 1120, 700, &out).unwrap_or_else(|e| check_failed("write player screenshot", e));
            if matches!(label, "ready" | "cut" | "overhead" | "strike" | "block") {
                // A straight-on view can hide the pommel in the cuff. Inspect the same
                // simulated pose from the sword side and above, with shoulder and elbow in frame.
                let model = char_model(feet, yaw);
                let arm = player.arms[1];
                let shoulder = model.transform_point3(pos(pose[arm.root]));
                let elbow = model.transform_point3(pos(pose[arm.mid]));
                let wrist = model.transform_point3(pos(pose[arm.end]));
                let look = (shoulder + elbow + 2.0 * wrist) * 0.25;
                player.draw(gpu, &pose, feet, yaw, false, false);
                for (name, offset) in [("side", Vec3::new(0.85, 0.03, -0.16)), ("above", Vec3::new(0.20, 0.90, -0.15))] {
                    let pos = look + Quat::from_rotation_y(yaw) * offset;
                    let dir = (look - pos).normalize();
                    let detail = Camera { pos, yaw: (-dir.x).atan2(-dir.z), pitch: dir.y.asin(), fov_y: 55f32.to_radians() };
                    let out = path.with_file_name(format!("{stem}-player-{label}-{name}.png"));
                    gpu.screenshot(&detail, 850, 640, &out).unwrap_or_else(|e| check_failed("write player arm view", e));
                }
            }
            println!("kiln: wrote {}", out.display());
        }
    }
    let steep = steep_attacks(&mut player, &blade, &sword_mesh, &mut rd, ground, feet, yaw, &t);
    player.gait.last = None;
    let mut walking_swing = Swing::new();
    let mut walking_hand = guard();
    let mut walking_carry = sword::Carry::default();
    let mut walking_aim = kiln_core::swing::CutAim::default();
    let mut walking_grip = 0.0_f32;
    let mut walking_bend = 0.0_f32;
    let mut walking_elbow = 0.0_f32;
    let mut previous_elbow: Option<Vec3> = None;
    let mut worst_floor = 0.0f32;
    let mut worst_slide = 0.0f32;
    let mut prev_ankles = [None, None];
    let mut planted_samples = 0;
    let mut walker = crate::Body::at(ground, feet.x, feet.y, feet.z);
    for k in 0..180 {
        let yaw = yaw + ((k as f32 - 25.0) / 65.0).clamp(0.0, 1.0) * 1.1;
        let (side, forward, flags) = match k {
            0..65 => (0.0, 1.0, 0),
            65..100 => (1.0, 0.0, 0),
            100..125 => (0.0, -1.0, 0),
            _ => (0.0, 1.0, kiln_core::player::FLAG_SPRINT),
        };
        walker.tick(ground, side, forward, yaw, flags);
        let at = walker.feet(1.0);
        match k {
            8 => { walking_swing.primary_press(walking_hand); walking_swing.release_primary(); }
            49 => walking_swing.primary_press(walking_hand),
            81 => walking_swing.release_primary(),
            114 => walking_swing.thrust_press(walking_hand),
            158 => walking_swing.set_block(true, walking_hand),
            174 => walking_swing.set_block(false, walking_hand),
            _ => {}
        }
        let eye = to_local(rd.origin, walker.eye(1.0));
        let pitch = 0.88 * (k as f32 * 0.031).sin();
        let command = walking_swing.tick(DT);
        let view = sword::view_basis(yaw,pitch);
        let frame = walking_aim.tick(&walking_swing, view, DT);
        let yaw = heading(frame);
        player.tick(ground, at, yaw, walker.cur.on_ground > 0.5, DT);
        let speed = (at - walker.feet(0.0)).with_y(0.0).length() / DT;
        let carry = walking_carry.pose(walking_swing.phase == kiln_core::swing::Phase::Guard, flags != 0, speed, DT, command, &t.sword);
        let target = player.motion_target(at, rd.origin, eye, frame, &walking_swing, command, carry, if k == 0 { 0.0 } else { DT });
        if k == 0 { blade.teleport(&mut rd, target); }
        walking_hand = sword::unplace(eye, frame, target.0, target.1);
        blade.set_force(&mut rd, &t.sword, sword::Sword::force_for(&walking_swing, &t.combat));
        blade.drive_pose(&mut rd, &walking_swing, target, DT);
        rd.assist(&t.stance, DT);
        rd.step(DT, ground);
        let (g,q) = blade.pose(&rd,1.0);
        if walking_swing.striking() {
            let impact = sword::unplace(eye, frame, g, q);
            if let Some((part, impulse, hit)) = blade.contact(&rd).filter(|c| c.1.len() > t.combat.impact_min) {
                walking_swing.impact(impact);
                sword::Sword::react(&mut rd, part, hit, impulse, eye, &t.combat);
            } else if blade.scenery_impact(&rd) { walking_swing.hit_scenery(impact); }
        }
        let push = rd.push_out(to_local(rd.origin, at), 0.4, 1.8, t.push_nudge);
        walker.cur.x += push.x;
        walker.cur.z -= push.y;
        let at = walker.feet(1.0);
        player.advance_arm(at, yaw, rd.origin, g, q, DT);
        let (pose, err) = player.pose(at, yaw, rd.origin, g, q, 1.0);
        walking_grip = walking_grip.max(err);
        walking_bend = walking_bend.max(player.palm_bend(&pose, knuckles));
        if k > 0 {
            for alpha in [0.25,0.5,0.75] {
                let (gi, qi) = blade.pose(&rd, alpha);
                let yaw = heading(walking_aim.render(view, alpha));
                let (interpolated, miss) = player.pose(walker.feet(alpha),yaw,rd.origin,gi,qi,alpha);
                walking_grip = walking_grip.max(miss);
                walking_bend = walking_bend.max(player.palm_bend(&interpolated,knuckles));
            }
        }
        let elbow = char_model(at,yaw).transform_point3(pos(pose[player.arms[1].mid])) - walker.eye(1.0);
        if let Some(previous) = previous_elbow {
            let step = previous.distance(elbow);
            walking_elbow = walking_elbow.max(step);
        }
        previous_elbow = Some(elbow);
    }
    player.gait.last = None;
    let walk_idle = Swing::new();
    let mut walker = crate::Body::at(ground, feet.x, feet.y, feet.z);
    for k in 0..180 {
        let yaw = yaw + ((k as f32 - 25.0) / 65.0).clamp(0.0, 1.0) * 1.1;
        let (side, forward, flags) = match k {
            0..65 => (0.0, 1.0, 0),
            65..100 => (1.0, 0.0, 0),
            100..125 => (0.0, -1.0, 0),
            _ => (0.0, 1.0, kiln_core::player::FLAG_SPRINT),
        };
        walker.tick(ground, side, forward, yaw, flags);
        let at = walker.feet(1.0);
        player.tick(ground, at, yaw, walker.cur.on_ground > 0.5, DT);
        let eye = to_local(rd.origin, at + Vec3::Y * EYE);
        let frame = sword::view_basis(yaw, -0.05);
        let target = player.motion_target(at, rd.origin, eye, frame, &walk_idle, guard(), guard(), if k == 0 { 0.0 } else { DT });
        let (pose, _) = player.pose(at, yaw, rd.origin, target.0, target.1, 1.0);
        for i in 0..2 {
            let leg = player.legs[i];
            let ankle = char_model(at, yaw).transform_point3(pos(pose[leg.end]));
            let rest_height = pos(player.bind[leg.end]).z * UNIT_M;
            if player.gait.prev[i] == player.gait.feet[i] {
                worst_floor = worst_floor.max((ankle.y - rest_height - player.gait.feet[i].y).abs());
                if let Some(previous) = prev_ankles[i] {
                    worst_slide = worst_slide.max(ankle.distance(previous));
                }
                planted_samples += 1;
            }
            prev_ankles[i] = Some(ankle);
        }
    }
    let all_parts = player.kit.iter().all(|path| player.ch.parts.iter().any(|p| p.name.starts_with(path))) && player.ch.missing_bones.is_empty();
    println!(
        "{} player armor, hands, boots, head and helmet resolve on one skeleton ({} parts, {} missing bones)",
        if all_parts { "PASS" } else { "FAIL" },
        player.ch.parts.len(),
        player.ch.missing_bones.len()
    );
    // This was the player's broken-looking pose: the socket still matched precisely but
    // the palm bent 141 degrees back into the gauntlet. A raised, held sword has a straight wrist.
    let chamber_ok = chamber_bend < 25.0;
    println!("{} fully raised overhead enters the heel of the palm at {chamber_bend:.1} degrees", if chamber_ok {"PASS"} else {"FAIL"});
    let grip_ok = miss < 0.025;
    println!("{} player's wrist reaches the physical hilt across look-down, a 150-degree turn during a side cut, overhead, jab and block (worst {:.1} mm)", if grip_ok { "PASS" } else { "FAIL" }, miss * 1000.0);
    let moving_attacks = walking_grip < 0.005 && walking_bend < 85.0 && walking_elbow < 0.15;
    println!("{} aiming and moving through side cut, overhead, jab and guard: {:.1} mm grip error, {:.1} degree wrist, {:.1} mm peak elbow step", if moving_attacks {"PASS"} else {"FAIL"}, 1000.*walking_grip, walking_bend, 1000.*walking_elbow);
    let planted = planted_samples > 80 && worst_floor < 0.025 && worst_slide < 0.012;
    println!("{} player walks, pivots, strafes, backsteps and sprints with a planted boot ({planted_samples} samples, floor error {:.1} mm, sole drift {:.1} mm/tick)", if planted { "PASS" } else { "FAIL" }, worst_floor * 1000.0, worst_slide * 1000.0);
    println!("{} unobstructed side cut reproduces the sampled elbow, shoulder and socket through the swing", if source_cut {"PASS"} else {"FAIL"});
    let physical = authored_body::check_contact(&mut player, &blade, &mut rd, ground, feet, &t);
    let authored = player.authored.is_some();
    println!("{} equipped player loaded the installed combat animation set", if authored { "PASS" } else { "FAIL" });
    moving_attacks && source_cut && physical && authored && surfaces && all_parts && grip_ok && chamber_ok && planted && steep && materials
}

/// Check the grip capsule against the posed coat-of-armor triangles weighted to the torso.
/// The arm shares the cuirass mesh; omit its triangles so touching a glove is not a chest hit.
fn steep_attacks(
    player: &mut PlayerBody,
    blade: &sword::Sword,
    mesh: &crate::body::Prop,
    rd: &mut crate::ragdoll::Ragdoll,
    ground: &crate::Collision,
    feet: Vec3,
    yaw: f32,
    tune: &crate::tuning::Tuning,
) -> bool {
    use kiln_core::{
        m::v3,
        swing::{guard, Swing},
    };
    let surface = grip_check::SwordSurface::new(mesh);
    let torso: Vec<_> = player
        .ch
        .parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.name.starts_with(player.kit[0]))
        .map(|(part, p)| {
            let skin: Vec<bool> = p
                .bone_slots
                .iter()
                .zip(&p.weights)
                .map(|(slots, weights)| {
                    (0..4)
                        .filter(|&k| {
                            let name = &player.ch.skel.names[p.slot_bone[slots[k] as usize]];
                            name.contains("Spine") || name.contains("Pelvis") || name.contains("Clavicle")
                        })
                        .map(|k| weights[k])
                        .sum::<f32>()
                        >= 0.5
                })
                .collect();
            let faces: Vec<_> =
                p.indices.chunks_exact(3).filter(|t| t.iter().all(|&i| skin[i as usize])).map(|t| [t[0], t[1], t[2]]).collect();
            (part, faces)
        })
        .collect();
    let eye = to_local(rd.origin, feet + Vec3::Y * crate::EYE);
    let foot = to_local(rd.origin, feet);
    let unturn = Q::axis_angle(V3::Z, -yaw);
    let mut contact_error = 0.0f32;
    for yaw in [-2.3, 0.6] {
        for pitch in [-1.5, -0.25, 0.0, 0.85, 1.5] {
            let frame = sword::view_basis(yaw, pitch);
            for q in [
                Q::axis_angle(V3::X, std::f32::consts::PI - 0.00001),
                Q::axis_angle(v3(0.31, -0.87, 0.38), 2.71),
                frame * Q::axis_angle(V3::Y, -3.141),
            ] {
                let g = eye + v3(-0.12, 0.46, -0.28);
                let recovered = sword::place(eye, frame, sword::unplace(eye, frame, g, q));
                contact_error = contact_error.max((g - recovered.0).len()).max((q * recovered.1.conj()).xyz().len());
            }
        }
    }
    let mut ok = contact_error < 0.00001;
    println!("{} world-space blade contacts survive recovery in tilted and rotated views (max error {contact_error:.7})", if ok {"PASS"} else {"FAIL"});
    let mut blocked_views = 0;
    let mut checked_views = 0;
    let mut aimed_samples = [0_usize; 2];
    let mut aim_error = [0.0_f32; 2];
    for pitch in [-1.5, -1.4, -1.05, -0.7, -0.35, -0.22, -0.12, 0.0, 0.12, 0.22, 0.35, 0.7, 1.05, 1.4, 1.5] {
        let basis = sword::view_basis(yaw, pitch);
        player.elbow = None;
        let mut swing = Swing::new();
        player.tick(ground, feet, yaw, true, crate::DT);
        blade.teleport(rd, player.motion_target(feet, rd.origin, eye, basis, &swing, guard(), guard(), 0.0));
        let mut max_miss = 0.0f32;
        let mut clearance = f32::MAX;
        let mut roundtrip = 0.0f32;
        let mut cuts_seen = [false; 3];
        let mut blade_clearance = f32::MAX;
        let mut plate_crossings = 0usize;
        let mut max_bend = 0.0f32;
        let mut last_elbow = None;
        let mut max_elbow_step = 0.0f32;
        let knuckles = [check_bone(&player.ch.skel, "NPC R Finger10 [RF10]"), check_bone(&player.ch.skel, "NPC R Finger40 [RF40]")];
        for k in 0..492 {
            match k {
                20 | 76 => {
                    swing.primary_press(guard());
                    swing.release_primary();
                }
                132 => swing.primary_press(guard()),
                165 => swing.release_primary(),
                215 => swing.thrust_press(guard()),
                438 => {
                    swing.primary_from(guard(), kiln_core::swing::Footwork::Advance);
                    swing.release_primary();
                }
                270 | 283 | 308 | 390 => {
                    let feet = if k == 390 { kiln_core::swing::Footwork::Right } else { kiln_core::swing::Footwork::Left };
                    let pose = swing.tick(0.0);
                    swing.primary_from(pose, feet);
                    swing.release_primary();
                }
                _ => {}
            }
            let command = swing.tick(crate::DT);
            if let Some((kiln_core::swing::Dir::Cut(r, u), _)) = swing.started {
                cuts_seen[0] |= (r + 0.92).abs() < 0.01 && u < 0.0;
                cuts_seen[1] |= (r - 0.92).abs() < 0.01 && u < 0.0;
                cuts_seen[2] |= u.abs() >= 0.59 && r.abs() >= 0.59;
            }
            let goal = player.motion_target(feet, rd.origin, eye, basis, &swing, command, command, crate::DT);
            let rebased = sword::unplace(eye, basis, goal.0, goal.1);
            let restored = sword::place(eye, basis, rebased);
            roundtrip = roundtrip.max((restored.0 - goal.0).len()).max((restored.1 * goal.1.conj()).xyz().len());
            blade.set_force(rd, &tune.sword, sword::Sword::force_for(&swing, &tune.combat));
            blade.drive_pose(rd, &swing, goal, crate::DT);
            rd.assist(&tune.stance, crate::DT);
            rd.step(crate::DT, ground);
            let (g, q) = blade.pose(rd, 1.0);
            player.advance_arm(feet, yaw, rd.origin, g, q, crate::DT);
            let (pose, err) = player.pose(feet, yaw, rd.origin, g, q, 1.0);
            max_miss = max_miss.max(err);
            max_bend = max_bend.max(player.palm_bend(&pose, knuckles));
            let elbow = pos(pose[player.arms[1].mid]) * UNIT_M;
            if let Some(previous) = last_elbow {
                let step = elbow.distance(previous);
                max_elbow_step = max_elbow_step.max(step);
            }
            last_elbow = Some(elbow);
            // At fighting height the collar must leave the crosshair clear, even when
            // the eye is still easing up a step. Cast through the rendered cuirass.
            let check_view = pitch.abs() <= 0.22;
            let camera_ray = |height| {
                let eye = first_eye(feet + Vec3::Y * height, yaw, pitch);
                let lens = player.clear_collar(eye, yaw, &pose, feet, yaw);
                let at = unturn.rotate(to_local(rd.origin, lens) - foot);
                let dir = unturn.rotate(basis.rotate(V3::Y));
                (at + dir * 0.03, at + dir * 0.40)
            };
            let rays = [crate::EYE, crate::EYE - 0.08].map(camera_ray);
            // Check the actual point against the rendered sightline after the arm
            // has extended, across level, raised and lowered combat views.
            if pitch.abs() <= 0.7 && swing.striking() && swing.dir == kiln_core::swing::Dir::Thrust
                && swing.phase_elapsed() >= 0.7 * swing.strike_duration(false)
            {
                let (near, far) = camera_ray(crate::EYE);
                let sight = (far - near).norm_or(V3::Y);
                let point = unturn.rotate(g + q.rotate(V3::Z * tune.sword.blade_to) - foot);
                let delta = point - near;
                let error = (delta - sight * delta.dot(sight)).len();
                let index = usize::from(swing.opener_footwork() == Some(kiln_core::swing::Footwork::Advance));
                aimed_samples[index] += 1;
                aim_error[index] = aim_error[index].max(error);
            }
            let mut hidden = [false; 2];
            let hilt = unturn.rotate(g - foot);
            let axis = unturn.rotate(q.rotate(V3::Z));
            let in_weapon = pose[player.weapon].inverse();
            for (part, faces) in &torso {
                let skin = player.ch.skin(*part, &pose);
                let vertices: Vec<_> = skin.iter().map(|v| v3(v.pos[0], v.pos[1], v.pos[2]) * UNIT_M).collect();
                let plate: Vec<_> = skin.iter().map(|v| in_weapon.transform_point3(Vec3::from(v.pos)) * (UNIT_M * 1000.0)).collect();
                for face in faces {
                    let tri = face.map(|i| vertices[i as usize]);
                    if check_view {
                        for (hit, (start, end)) in hidden.iter_mut().zip(rays) {
                            if !*hit {
                                let (a,b) = kiln_core::physics::segment_triangle(start, end, &tri);
                                *hit = (a-b).len_sq() < 1e-10;
                            }
                        }
                    }
                    if surface.crosses(face.map(|i| plate[i as usize])) {
                        if plate_crossings == 0 { println!("sword crosses cuirass at pitch {pitch:+.2}, tick {k}, {:?} {:?}", swing.phase, swing.dir); }
                        plate_crossings += 1;
                    }
                    let (a, b) = kiln_core::physics::segment_triangle(hilt - axis * 0.075, hilt + axis * 0.065, &tri);
                    let dist = (a - b).len() - 0.018;
                    clearance = clearance.min(dist);
                    let (a, b) =
                        kiln_core::physics::segment_triangle(hilt + axis * tune.sword.blade_from, hilt + axis * tune.sword.blade_to, &tri);
                    let dist = (a - b).len() - tune.sword.radius;
                    blade_clearance = blade_clearance.min(dist);
                }
            }
            if check_view {
                blocked_views += hidden.iter().filter(|&&v| v).count();
                checked_views += hidden.len();
            }
        }
        let pass = cuts_seen.iter().all(|v| *v) && max_miss < 0.005 && clearance > 0.005 && blade_clearance > 0.005
            && plate_crossings == 0 && roundtrip < 0.00001 && max_bend < 85.0 && max_elbow_step < 0.15;
        println!("{} cuts, combo, overhead and jab at pitch {pitch:+.2}: {:.1} mm grip error; hilt/blade clear chest by {:.1}/{:.1} mm; {plate_crossings} sword/plate face crossings; wrist {:.1} degrees; largest elbow step {:.1} mm",
            if pass {"PASS"} else {"FAIL"}, max_miss*1000., clearance*1000., blade_clearance*1000., max_bend, max_elbow_step*1000.);
        ok &= pass;
    }
    println!("{} first-person collar clearance: {blocked_views} obstructed crosshair rays across {checked_views} sampled combat views",
        if blocked_views == 0 { "PASS" } else { "FAIL" });
    let aimed = aimed_samples.into_iter().all(|n| n >= 9) && aim_error.into_iter().all(|e| e < 0.06);
    println!("{} extended physical sword point relative to the sightline from -40 to +40 degrees: jab {:.1} mm ({} samples), advancing thrust {:.1} mm ({} samples)",
        if aimed { "PASS" } else { "FAIL" }, aim_error[0]*1000.0, aimed_samples[0], aim_error[1]*1000.0, aimed_samples[1]);
    ok && blocked_views == 0 && aimed
}

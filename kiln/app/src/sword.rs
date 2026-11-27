//! The player's sword is one dynamic body for rendering, strikes and blocks. Free cuts follow
//! the hand's motion. On contact a force-limited wrist lets the blade stop or slide, and the
//! solver's actual impulses drive the opponent's flinch, hit-stop, camera kick and sound.

use crate::collision::Collision;
use crate::ragdoll::{Ground, Ragdoll, Stance};
use kiln_core::m::*;
use kiln_core::physics::*;
use kiln_core::swing::Pose;

/// The sword and the arm holding it.
#[derive(Clone, Copy, Debug)]
pub struct SwordTune {
    /// Sword mass (kg). A one-handed arming sword is 1.0 to 1.4 kg.
    pub mass: f32,
    /// How tightly the arm holds the blade to the swing (Hz), and its damping ratio.
    pub strength_hz: f32,
    pub zeta: f32,
    /// Strongest pull (N) and twist (N·m) the arm can put on the sword.
    pub max_force: f32,
    pub max_torque: f32,
    /// Blade capsule along the sword, from the grip (m), and its radius.
    pub blade_from: f32,
    pub blade_to: f32,
    pub radius: f32,
    /// Lowering and side-to-side stride amplitude of the sprint carry, in metres.
    pub sprint_drop: f32,
    pub sprint_sway: f32,
}

impl Default for SwordTune {
    fn default() -> Self {
        SwordTune { mass: 1.3, strength_hz: 9.0, zeta: 1.0, max_force: 700.0, max_torque: 90.0, blade_from: 0.06, blade_to: 0.88, radius: 0.022, sprint_drop: 0.077, sprint_sway: 0.007 }
    }
}

/// How a blade's contact turns into the fight's feedback.
#[derive(Clone, Copy, Debug)]
pub struct CombatTune {
    /// Contact impulse (N·s) in one step that counts as the blade landing (stops the strike).
    pub impact_min: f32,
    /// Contact impulse that makes him flinch as hard as a full hit.
    pub flinch_reference: f32,
    /// His reaction to a landed blow, as a share of the contact impulse added at the contact: a
    /// body recoils from a cut harder than the blade's momentum alone would move it.
    pub reaction: f32,
    /// How much harder the arm drives during a heavy attack.
    pub heavy_force: f32,
    /// How firmly the arm holds the sword when not attacking: lightly, so a raised blade you walk
    /// into him with doesn't shove him.
    pub guard_force: f32,
}

impl Default for CombatTune {
    fn default() -> Self {
        CombatTune { impact_min: 1.0, flinch_reference: 12.0, reaction: 2.5, heavy_force: 1.8, guard_force: 0.2 }
    }
}

pub struct Sword {
    pub anchor: usize,
    pub body: usize,
    pub joint: usize,
    /// His self-collision pairs that are blade-against-body-part.
    pub pairs: std::ops::Range<usize>,
    /// The grip in the sword body's frame.
    grip: V3,
    /// Reuses solver scratch while the opponent's part of the world is unloaded.
    away: Physics,
}

/// The view frame (x right, y forward, z up) in the local physics frame (game axes), for a camera
/// with this yaw and pitch.
pub fn view_basis(yaw: f32, pitch: f32) -> Q {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let fwd = v3(-sy * cp, cy * cp, sp);
    let right = v3(cy, sy, 0.0);
    Q::from_cols(right, fwd, right.cross(fwd))
}

// The eye can pitch far past the reach of a shoulder. Ease the grip's pitch towards a
// body-relative limit as the gaze gets steep. The grip and blade can rise at different rates.
fn grip_frame(basis: Q) -> (V3, Q, f32) {
    let pitch = basis.rotate(V3::Y).z.clamp(-1.0, 1.0).asin();
    let excess = (pitch.abs() - 0.35).max(0.0);
    let correction = excess * excess / (0.22 + excess);
    let shoulder_turn = correction.copysign(pitch) * if pitch > 0.0 { 0.72 } else { 1.0 };
    let tilted = basis * Q::axis_angle(V3::X, -shoulder_turn);
    // At steep aim the arm raises or lowers about the shoulder underneath the eye. Rotating
    // a drawn-back jab around the eye instead puts the handle inside the breastplate.
    // Preserve the familiar level strikes and fade the correction in as the gaze departs
    // from ordinary fighting height.
    let ramp = ((pitch.abs() - 0.15) / 0.15).clamp(0.0, 1.0);
    let blend = ramp * ramp * (3.0 - 2.0 * ramp);
    let pivot = V3::Z * (-0.30 * blend);
    let level = basis * Q::axis_angle(V3::X, -pitch);
    // Bending the elbow shortens forward travel when aiming at the feet. Centre the contraction
    // in front of the ribs so the back of the jab still clears the cuirass.
    let reach = 1.0 - 0.26 * (-pitch.sin()).max(0.0) * blend;
    let offset = level.rotate(pivot) - tilted.rotate(pivot) + tilted.rotate(V3::Y * (0.12 * (1.0 - reach)));
    (offset, tilted, reach)
}

// The authored forehand and crossing return finish on opposite sides of this band in
// shoulder space. Dilation inside the band keeps side changes continuous and invertible.
const FINISH_CENTER: f32 = 0.08;
const FINISH_BAND: f32 = 0.05;

/// A chop aimed almost at the boots finishes outside the sword hip. With the blade angled
/// backwards, finishing in front of the belt would sweep the last half of it through the coat.
fn finish_width(basis: Q, blade: Q) -> f32 {
    let right = basis.rotate(V3::X);
    let forward = V3::Z.cross(right).norm_or(V3::Y);
    let axis = blade.rotate(V3::Z);
    let smooth = |x: f32| { let t = x.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) };
    let looking_down = smooth((-basis.rotate(V3::Y).z - 0.76) / 0.22);
    let folded = smooth((-axis.dot(forward) - 0.12) / 0.50) * smooth((-axis.z - 0.05) / 0.42);
    0.20 * looking_down * folded
}

/// Transport the authored roll to the aimed blade direction without pitching a sideways blade
/// about its own long axis. At high aim the elbow remains below the hand and near the ribs.
fn blade_frame(basis: Q, shoulder: Q, axis: V3, grip: V3, world_grip: V3) -> Q {
    let from = shoulder.rotate(axis);
    let to = basis.rotate(axis);
    let perpendicular = from.cross(to);
    let dot = from.dot(to).clamp(-1.0, 1.0);
    let align = if dot < -0.999_999 {
        let side = if from.x.abs() < 0.8 { V3::X } else { V3::Y };
        Q::axis_angle(from.cross(side), std::f32::consts::PI)
    } else { Q::new(perpendicular.x, perpendicular.y, perpendicular.z, 1.0 + dot).norm() };
    let transported = align * shoulder;
    let pitch = basis.rotate(V3::Y).z.clamp(-1.0, 1.0).asin();
    let t = ((pitch - 0.25) / 0.85).clamp(0.0, 1.0);
    if t == 0.0 { return transported; }
    let level = basis * Q::axis_angle(V3::X, -pitch);
    let elbow = level.rotate(v3(0.28, -0.11, -0.24));
    let hint = elbow - world_grip;
    let authored = kiln_core::swing::held_pose(grip, axis).q.rotate(V3::X);
    let edge = transported.rotate(authored);
    // Use the signed lateral error to turn the palm toward the elbow. A normalized
    // aim-to-elbow ray would make the roll singular as the blade passes over the elbow.
    let turn = 2.2275 * to.dot(edge.cross(hint)) * (t * t * (3.0 - 2.0 * t));
    Q::axis_angle(to, turn) * transported
}

/// The head can tip back after the arm reaches its overhead range. Beyond 26 degrees the
/// upper body's elevation tapers towards 51.6 degrees, while the camera continues freely.
fn weapon_aim(basis: Q) -> Q {
    let pitch = basis.rotate(V3::Y).z.clamp(-1.0, 1.0).asin();
    let start = 0.45;
    if pitch <= start { return basis; }
    let range = 0.45;
    let aim = start + range * ((pitch - start) / range).tanh();
    basis * Q::axis_angle(V3::X, aim - pitch)
}

/// A swing pose (view frame, from the eye) in the local physics frame.
pub fn place(eye: V3, basis: Q, p: Pose) -> (V3, Q) {
    let basis = weapon_aim(basis);
    let (offset, grip_basis, reach) = grip_frame(basis);
    let axis = p.q.rotate(V3::Z);
    let width = finish_width(basis, basis * p.q);
    let side = ((p.grip.x - FINISH_CENTER) / FINISH_BAND).clamp(-1.0, 1.0);
    let aimed = v3(p.grip.x + width * side, p.grip.y * reach, p.grip.z);
    let world_grip = offset + grip_basis.rotate(aimed);
    let blade = blade_frame(basis, grip_basis, axis, p.grip, world_grip) * p.q;
    (eye + world_grip, blade)
}

/// Rebase a physical impact pose for the same shoulder and aiming frames used by the drive.
pub fn unplace(eye: V3, basis: Q, grip: V3, q: Q) -> Pose {
    let basis = weapon_aim(basis);
    let (offset, grip_basis, reach) = grip_frame(basis);
    let width = finish_width(basis, q);
    let v = grip_basis.conj().rotate(grip - eye - offset);
    let side = ((v.x - FINISH_CENTER) / (FINISH_BAND + width)).clamp(-1.0, 1.0);
    let axis = basis.conj().rotate(q.rotate(V3::Z));
    let local = v3(v.x - width * side, v.y / reach, v.z);
    Pose { grip: local, q: blade_frame(basis, grip_basis, axis, local, grip - eye).conj() * q }
}

/// The hand settles lower at a sprint. Its small motion follows distance travelled so it stops
/// when the player does. Only the ready pose has a stride; an attack owns the hand from its start.
#[derive(Default)]
pub struct Carry {
    stride: f32,
    weight: f32,
    /// The aiming frame the sword was placed with on the last two ticks.
    aim: Option<(Q, Q)>,
}

impl Carry {
    /// Record the aiming frame this tick placed the sword with.
    pub fn aimed(&mut self, basis: Q) {
        self.aim = Some((self.aim.map_or(basis, |a| a.1), basis));
    }

    /// The sword as drawn in a frame between ticks. The physical blade was placed for the aim of
    /// the last two ticks while the camera has turned on every frame since: carry it through the
    /// difference about the eye, so a turn of the mouse moves sword and view together instead of
    /// the blade lagging and catching up on each tick.
    pub fn drawn(&self, sword: (V3, Q), eye: V3, frame_aim: Q, alpha: f32) -> (V3, Q) {
        let Some((prev, cur)) = self.aim else { return sword };
        let turn = (frame_aim * prev.slerp(cur, alpha).conj()).norm();
        (eye + turn.rotate(sword.0 - eye), turn * sword.1)
    }

    pub fn pose(&mut self, ready: bool, sprint: bool, speed: f32, dt: f32, mut pose: Pose, tune: &SwordTune) -> Pose {
        if !ready {
            self.weight = 0.0;
            return pose;
        }
        let goal = if sprint { (speed / 8.0).clamp(0.0, 1.0) } else { 0.0 };
        self.weight += (goal - self.weight) * (dt * 10.0).min(1.0);
        self.stride = (self.stride + speed * dt * std::f32::consts::TAU / 3.9) % std::f32::consts::TAU;
        let sway = tune.sprint_sway.clamp(0.0, 0.05);
        let drop = tune.sprint_drop.clamp(0.0, 0.2);
        pose.grip += v3(0.23 * drop + sway * self.stride.sin(), -0.45 * drop, -drop + 0.55 * sway * (2.0 * self.stride).cos()) * self.weight;
        pose.q = Q::axis_angle(V3::X, (-2.85 * drop + 1.7 * sway * self.stride.sin()) * self.weight) * pose.q;
        pose
    }
}

/// The sword mesh's model matrix for a sword at `grip` with frame `q` (local physics frame), given
/// his model matrix (local frame -> render). Skyrim's weapon meshes put the grip at the origin with
/// the blade along +Y and the edges along X (measured from the mesh bounds); the sword frame has
/// the blade along +Z, so the mesh turns a quarter about X.
pub fn mesh_model(local_to_render: glam::Mat4, grip: V3, q: Q) -> glam::Mat4 {
    let u = kiln_formats::UNIT_M;
    local_to_render
        * glam::Mat4::from_translation(glam::Vec3::new(grip.x, grip.y, grip.z) / u)
        * glam::Mat4::from_quat(glam::Quat::from_xyzw(q.x, q.y, q.z, q.w))
        * glam::Mat4::from_rotation_x(core::f32::consts::FRAC_PI_2)
}

pub fn rotation_vector(q: Q) -> V3 {
    let q = if q.w < 0.0 { Q::new(-q.x, -q.y, -q.z, -q.w) } else { q };
    let s = q.xyz().len();
    if s < 1e-6 {
        return q.xyz() * 2.0;
    }
    q.xyz() * (2.0 * s.atan2(q.w) / s)
}

impl Sword {
    /// A sword in no world yet: the fighter that owns it attaches the real one before its first tick.
    pub fn detached() -> Sword {
        Sword { anchor: 0, body: 0, joint: 0, pairs: 0..0, grip: V3::ZERO, away: Physics::new() }
    }

    /// Puts the sword in his physics world, held at `at` (grip position and sword frame, local).
    pub fn attach(rd: &mut Ragdoll, at: (V3, Q), t: &SwordTune) -> Sword {
        let his: Vec<usize> = (0..rd.phys.bodies.len()).filter(|&i| rd.body_bone[i].is_some()).collect();
        Self::attach_against(rd, at, t, &his)
    }

    /// A sword whose blade meets `targets` (body indices in his world): the opponent's own
    /// sword is held against the player's body capsules instead of his own.
    pub fn attach_against(rd: &mut Ragdoll, at: (V3, Q), t: &SwordTune, targets: &[usize]) -> Sword {
        let mut a = Body::fixed(at.0);
        a.q = at.1;
        a.q_prev = at.1;
        let anchor = rd.add_body(a, "sword anchor");
        let (mut b, mid) = Body::capsule(t.mass, v3(0.0, 0.0, t.blade_from), v3(0.0, 0.0, t.blade_to), t.radius);
        b.x = at.0 + at.1.rotate(mid);
        b.q = at.1;
        b.x_prev = b.x;
        b.q_prev = b.q;
        b.friction = 0.35;
        b.precise_capsule = true;
        let body = rd.add_body(b, "sword");
        let grip = -mid;
        let mut j = Joint::ball(anchor, body, V3::ZERO, grip);
        let w = core::f32::consts::TAU * t.strength_hz;
        j.pos_compliance = 1.0 / (t.mass * w * w);
        j.pos_damping = 2.0 * t.zeta / w;
        j.pos_max = t.max_force;
        // Inertia about the grip: a rod from blade_from to blade_to.
        let (f, e) = (t.blade_from, t.blade_to);
        j.set_drive(Q::ID, t.strength_hz, t.zeta, t.mass * (e * e + e * f + f * f) / 3.0);
        j.drive_max = t.max_torque;
        rd.phys.joints.push(j);
        let joint = rd.phys.joints.len() - 1;
        let start = rd.phys.self_pairs.len();
        for &i in targets {
            rd.phys.self_pairs.push((body, i, 0.0));
        }
        let pairs = start..rd.phys.self_pairs.len();
        Sword { anchor, body, joint, pairs, grip, away: Physics::new() }
    }

    /// Keep a distant opponent's pose and velocity until his scenery returns. The carried
    /// sword continues solving the same driven grip and capsule against the player's scenery.
    pub fn step_world(&mut self, rd: &mut Ragdoll, coll: &Collision, stance: &Stance, dt: f32) {
        self.step_world_by(rd, coll, dt, |rd| rd.assist(stance, dt));
    }

    /// [`Sword::step_world`] with the opponent's muscles set by `muscles` before the step (his
    /// standing assist, or a fighter's tracking of his animated pose). Returns false while his
    /// scenery is away and only the blade was solved.
    pub fn step_world_by(&mut self, rd: &mut Ragdoll, coll: &Collision, dt: f32, muscles: impl FnOnce(&mut Ragdoll)) -> bool {
        let torso = rd.phys.bodies[rd.com_body].x;
        if coll.terrain(rd.origin.x + torso.x, rd.origin.z - torso.y).is_some() {
            muscles(rd);
            rd.step(dt, coll);
            return true;
        }

        rd.save_pose();
        let sim = &mut self.away;
        sim.substeps = rd.phys.substeps;
        sim.gravity = rd.phys.gravity;
        sim.static_friction = rd.phys.static_friction;
        // Integrate near the hilt so sub-millimetre substeps retain precision kilometres from home.
        let offset = rd.phys.bodies[self.anchor].x;
        sim.bodies.clear();
        for id in [self.anchor, self.body] {
            let mut b = rd.phys.bodies[id];
            b.x -= offset;
            b.x_prev -= offset;
            sim.bodies.push(b);
        }
        sim.joints.clear();
        sim.joints.push(Joint { a: 0, b: 1, ..rd.phys.joints[self.joint] });
        let origin = rd.origin + glam::Vec3::new(offset.x, offset.z, -offset.y);
        sim.step(dt, &Ground { coll, origin });
        for (&id, mut body) in [self.anchor, self.body].iter().zip(sim.bodies.iter().copied()) {
            body.x += offset;
            body.x_prev += offset;
            rd.phys.bodies[id] = body;
        }
        rd.phys.pair_impulse.clear();
        rd.phys.pair_point.clear();
        rd.phys.surface_hits.resize(rd.phys.bodies.len(), (0.0, 0.0));
        rd.phys.surface_hits.fill((0.0, 0.0));
        rd.phys.surface_hits[self.body] = sim.surface_hits[1];
        false
    }

    /// His reaction to a landed blow of impulse `j` at `at` on `part`, from an attacker standing at
    /// `from` (all local frame): he recoils away from you. Aimed horizontally (a chop's push into
    /// the ground reads as nothing) and split between the struck part and his torso, so the whole
    /// body staggers instead of one limb flailing.
    pub fn react(rd: &mut Ragdoll, part: usize, at: V3, j: V3, from: V3, c: &CombatTune) {
        let torso = rd.names.iter().position(|n| n.contains("Spine1")).unwrap_or(rd.com_body);
        let away = v3(at.x - from.x, at.y - from.y, 0.0).norm_or(V3::X);
        let flat = v3(j.x, j.y, 0.0);
        let dir = (flat.norm_or(away) * 0.5 + away).norm_or(away);
        let r = dir * (j.len() * c.reaction);
        rd.phys.impulse(part, at, r * 0.5);
        let tx = rd.phys.bodies[torso].x;
        rd.phys.impulse(torso, tx, r * 0.5);
    }

    /// The arm's strength for where the swing is: light at guard, full in an attack, more in a heavy one.
    pub fn force_for(s: &kiln_core::swing::Swing, c: &CombatTune) -> f32 {
        if s.heavy() {
            c.heavy_force
        } else if s.guarding() {
            c.guard_force
        } else {
            1.0
        }
    }

    /// Scales the arm's strength (1 = normal; a heavy attack commits harder).
    pub fn set_force(&self, rd: &mut Ragdoll, t: &SwordTune, mult: f32) {
        let j = &mut rd.phys.joints[self.joint];
        j.pos_max = t.max_force * mult;
        j.drive_max = t.max_torque * mult;
    }

    /// Feed the intended rigid motion into the physical body for a held sword or a cut.
    /// After an obstruction, only a bounded correction is added to close the residual error.
    /// Contacts are solved on the same body the arms and sword mesh follow, every substep.
    pub fn drive_pose(&self, rd: &mut Ragdoll, swing: &kiln_core::swing::Swing, target: (V3, Q), dt: f32) {
        if !rd.phys.in_contact(self.body) {
            let anchor = rd.phys.bodies[self.anchor];
            let blade = &mut rd.phys.bodies[self.body];
            let old_centre = anchor.x + anchor.q.rotate(-self.grip);
            let next_centre = target.0 + target.1.rotate(-self.grip);
            // Correct over roughly 55 ms. A blade coming off a post can be much farther
            // from its target; limit the extra speed so it doesn't whip back to the grip.
            let catch_up = |delta: V3, limit: f32| delta * 18.0f32.min(limit / delta.len().max(0.0001));
            let v = (next_centre - old_centre) / dt;
            let w = rotation_vector(target.1 * anchor.q.conj()) / dt;
            let drift = rotation_vector(anchor.q * blade.q.conj());
            let held = swing.phase == kiln_core::swing::Phase::Guard || swing.block_engaged();
            if held && (blade.world_point(self.grip) - anchor.x).len() < 0.10 {
                // A held guard preserves contact momentum while its wrist damps residual spin.
                blade.v += v - anchor.v - anchor.w.cross(anchor.q.rotate(-self.grip));
                blade.w = w + (blade.w - anchor.w) * 0.4 + drift * 16.0;
            } else {
                blade.v = v + catch_up(old_centre - blade.x, 1.8);
                blade.w = w + catch_up(drift, 7.0);
            }
        }
        self.drive(rd, target, dt);
    }

    /// Sets the wrist velocity. The blade can deflect under a load and follows back through
    /// continuous solver steps when the player withdraws or clears the obstacle.
    fn drive(&self, rd: &mut Ragdoll, target: (V3, Q), dt: f32) {
        let a = &mut rd.phys.bodies[self.anchor];
        a.v = (target.0 - a.x) / dt;
        a.w = rotation_vector(target.1 * a.q.conj()) / dt;
    }

    /// Slow pressure at guard and tangential scrapes keep sliding. A solid strike that moves
    /// into the surface at speed can begin recovery from the actual point of impact.
    pub fn scenery_impact(&self, rd: &Ragdoll) -> bool {
        rd.phys.surface_hits.get(self.body).is_some_and(|&(impulse, inward)| impulse > 0.4 && inward > 1.5)
    }

    /// Puts the sword exactly at `at`, at rest.
    pub fn teleport(&self, rd: &mut Ragdoll, at: (V3, Q)) {
        let mid = -self.grip;
        let a = &mut rd.phys.bodies[self.anchor];
        (a.x, a.q, a.x_prev, a.q_prev, a.v, a.w) = (at.0, at.1, at.0, at.1, V3::ZERO, V3::ZERO);
        let b = &mut rd.phys.bodies[self.body];
        b.x = at.0 + at.1.rotate(mid);
        b.q = at.1;
        (b.x_prev, b.q_prev, b.v, b.w) = (b.x, b.q, V3::ZERO, V3::ZERO);
    }

    /// Where the sword is: grip position and sword frame (local), blended between ticks.
    pub fn pose(&self, rd: &Ragdoll, alpha: f32) -> (V3, Q) {
        let (x, q) = rd.body_pose(self.body, alpha);
        (x + q.rotate(self.grip), q)
    }

    /// What the blade did over the last step: the body part it pushed hardest, the total impulse it
    /// gave him (N·s) and where.
    pub fn contact(&self, rd: &Ragdoll) -> Option<(usize, V3, V3)> {
        let mut total = V3::ZERO;
        let mut best: Option<(usize, f32, V3)> = None;
        for k in self.pairs.clone() {
            let Some(&j) = rd.phys.pair_impulse.get(k) else { continue };
            if j.len_sq() == 0.0 {
                continue;
            }
            total += j;
            if best.is_none_or(|b| j.len() > b.1) {
                best = Some((rd.phys.self_pairs[k].1, j.len(), rd.phys.pair_point[k]));
            }
        }
        best.map(|(body, _, at)| (body, total, at))
    }

    /// How deep the blade is in him right now (m).
    pub fn penetration(&self, rd: &Ragdoll) -> f32 {
        let s = &rd.phys.bodies[self.body];
        let (s0, s1) = (s.world_point(s.cap_a), s.world_point(s.cap_b));
        self.pairs.clone().map(|k| {
            let b = &rd.phys.bodies[rd.phys.self_pairs[k].1];
            let (ca, cb) = closest_between_segments(s0, s1, b.world_point(b.cap_a), b.world_point(b.cap_b));
            s.radius + b.radius - (cb - ca).len()
        }).fold(0.0, f32::max)
    }

    /// Speed of the blade tip right now (m/s).
    pub fn tip_speed(&self, rd: &Ragdoll) -> f32 {
        let b = &rd.phys.bodies[self.body];
        (b.v + b.w.cross(b.q.rotate(b.cap_b))).len()
    }
}
#[cfg(test)]
mod streaming_tests {
    use super::*;
    use crate::world::{self, Part, Pbr, Surface, Vertex};
    use glam::{Mat4, Vec3};
    use std::collections::HashMap;

    fn flat_tile(x: f32, z: f32) -> Collision {
        let cell = world::terrain_cell(x, z);
        let side = 4096.0 * kiln_formats::UNIT_M;
        let west = cell.0 as f32 * side;
        let north = -(cell.1 + 1) as f32 * side;
        let vertices = [(west, north), (west, north + side), (west + side, north + side), (west + side, north)]
            .map(|(x,z)| Vertex { pos: [x, 0.0, z], normal: [0., 1., 0.], uv: [0.; 2], color: [255; 4] }).to_vec();
        let floor = Part { lod_cells: Vec::new(), mesh_key: None, vertices, indices: vec![0, 1, 2, 0, 2, 3], texture: 0, normal: None,
            tangents: Vec::new(), surface: Surface::PLAIN, alpha_test: None, two_sided: false, instances: vec![Mat4::IDENTITY],
            solid: true, water: false, land: None, pbr: Pbr::NONE };
        Collision::from_parts(cell, &[floor], Vec::new(), HashMap::from([(cell, vec![0.; 33*33])]))
    }

    #[test]
    #[ignore = "uses the installed Skyrim bandit and skeleton"]
    fn blade_contacts_far_scenery_while_evicted_opponent_waits_then_resumes() {
        let data = world::find_data_dir(None).expect("Skyrim SE Data");
        let session = crate::world::SkyrimFiles::open(&data).unwrap();
        let arch = &session.assets;
        let ch = crate::body::Character::load(&arch, crate::SKELETON, &crate::BANDIT).unwrap();
        let rag = kiln_formats::nif::ragdoll(&arch.read(crate::SKELETON).unwrap().unwrap()).unwrap();
        let home = Vec3::new(12., 0., 12.);
        let mut ground = flat_tile(home.x, home.z);
        let st = Stance::default();
        let mut rd = crate::Bandit::stand_up(&ch, &rag, home, 0., &st);
        let q = Q::axis_angle(V3::X, std::f32::consts::PI);
        let mut blade = Sword::attach(&mut rd, (v3(3., 0., 1.6), q), &SwordTune::default());
        let swing = kiln_core::swing::Swing::new();
        let dt = 1.0 / 60.0;
        for _ in 0..60 { blade.step_world(&mut rd, &ground, &st, dt); }
        let torso = rd.phys.bodies[rd.com_body];
        let home_cell = world::terrain_cell(home.x, home.z);
        let original = ground.remove_chunk(home_cell).unwrap();
        let offset = 3500.0;
        ground.add_chunk(world::terrain_cell(home.x + offset, home.z), flat_tile(home.x + offset, home.z));
        blade.teleport(&mut rd, (v3(offset, 0., 1.25), q));
        let mut impulse = 0.0f32;
        for tick in 0..90 {
            let target = v3(offset, 0., 1.25 - (tick as f32 * 0.02).min(0.85));
            blade.drive_pose(&mut rd, &swing, (target, q), dt);
            blade.step_world(&mut rd, &ground, &st, dt);
            impulse = impulse.max(rd.phys.surface_hits[blade.body].0);
            assert_eq!(rd.phys.bodies[rd.com_body].x, torso.x);
            assert_eq!(rd.phys.bodies[rd.com_body].v, torso.v);
            assert!(blade.contact(&rd).is_none());
        }
        assert!(impulse > 0.01, "distant blade did not touch the floor");
        let b = rd.phys.bodies[blade.body];
        let tip = b.world_point(b.cap_b);
        assert!(tip.z > -0.05 && tip.z < 0.1, "distant blade tip z {}", tip.z);

        ground.add_chunk(home_cell, original);
        blade.teleport(&mut rd, (v3(3., 0., 1.6), q));
        rd.phys.impulse(rd.com_body, torso.x, v3(9., 0., 0.));
        blade.step_world(&mut rd, &ground, &st, dt);
        assert!((rd.phys.bodies[rd.com_body].x - torso.x).len() > 0.00001, "opponent never resumed");
    }
}

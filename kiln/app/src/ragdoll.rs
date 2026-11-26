//! A character's physical body, built from the skeleton's own ragdoll data (Skyrim's capsules,
//! masses, joints and limits) and simulated by kiln-core's XPBD solver.
//! Physics runs in a local frame: game axes (Z up), metres, origin at the character's feet.

use crate::body::Character;
use crate::collision::Collision;
use glam::{Mat3, Mat4, Vec3};
use kiln_core::m::*;
use kiln_core::physics::*;
use kiln_formats::{nif, UNIT_M};

pub fn to_q(m: &Mat4) -> Q {
    let r = Mat3::from_mat4(*m);
    let (c0, c1, c2) = (r.x_axis.normalize(), r.y_axis.normalize(), r.z_axis.normalize());
    Q::from_cols(v3(c0.x, c0.y, c0.z), v3(c1.x, c1.y, c1.z), v3(c2.x, c2.y, c2.z))
}
pub fn q_to_mat3(q: Q) -> Mat3 {
    let (x, y, z) = (q.rotate(V3::X), q.rotate(V3::Y), q.rotate(V3::Z));
    Mat3::from_cols(Vec3::new(x.x, x.y, x.z), Vec3::new(y.x, y.y, y.z), Vec3::new(z.x, z.y, z.z))
}
fn gv(v: V3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}
fn kv(v: Vec3) -> V3 {
    v3(v.x, v.y, v.z)
}

/// What a joint's limits look like at a pose: for the checks.
pub struct JointReport {
    pub name: String,
    pub kind: &'static str,
    pub angles: String,
    pub inside: bool,
}

pub struct Ragdoll {
    pub phys: Physics,
    /// Skeleton bone of each physics body (anchor bodies have none).
    pub body_bone: Vec<Option<usize>>,
    /// Capsule centre in the bone's frame (metres): bone origin = x - q * mid.
    pub mid: Vec<V3>,
    pub names: Vec<String>,
    /// Render-space position of the local origin (the character's feet at spawn).
    pub origin: Vec3,
    /// Root-assist anchor body and its joint, when standing.
    pub anchor: Option<(usize, usize)>,
    pub com_body: usize,
    /// Height the root assist holds, and where the body started.
    pub stand_height: f32,
    pub home: V3,
    /// How loose the body is right now after a hit (0 = full tone, 1 = just hit).
    pub soft: f32,
    /// Each joint's drive compliance and positional compliance at full tone.
    /// Each joint's firm compliances and damping time constants: (drive, positional, drive damping, positional damping).
    base: Vec<(f32, f32, f32, f32)>,
    /// Per ragdoll joint: inertia below it and its muscle group (0 spine, 1 leg, 2 arm); and the
    /// whole body's mass and inertia, for retuning live.
    drive_info: Vec<(f32, u8)>,
    body_mass: (f32, f32),
    /// Stance targets as set by `stand` (feet adapt from these to the ground each tick).
    stance_target: Vec<Q>,
    /// Each foot joint, with its foot's sole-up axis in the foot body's frame.
    feet: Vec<(usize, V3)>,
    /// Joint index -> (parent body, child body) for the ragdoll joints (not the anchor).
    pub rag_joints: usize,
    prev: Vec<(V3, Q)>,
}

pub struct Ground<'a> {
    pub coll: &'a Collision,
    pub origin: Vec3,
}

impl StaticWorld for Ground<'_> {
    fn triangles(&self, min: V3, max: V3, out: &mut Vec<[V3; 3]>) {
        let o = self.origin;
        let lo = Vec3::new(o.x + min.x, o.y + min.z, o.z - max.y);
        let hi = Vec3::new(o.x + max.x, o.y + max.z, o.z - min.y);
        self.coll.tris_in_box(lo, hi, |t| {
            let f = |p: Vec3| v3(p.x - o.x, -(p.z - o.z), p.y - o.y);
            out.push([f(t[0]), f(t[1]), f(t[2])]);
        });
    }
    fn ground(&self, x: f32, y: f32) -> Option<f32> {
        self.coll.terrain(self.origin.x + x, self.origin.z - y).map(|h| h - self.origin.y)
    }
}

impl Ragdoll {
    /// Builds the body standing at `origin` (render space), facing `yaw` (0 = +Y in game space).
    pub fn build(ch: &Character, rag: &nif::Ragdoll, origin: Vec3, yaw: f32) -> Ragdoll {
        let bind = ch.bind_world();
        let turn = Q::axis_angle(V3::Z, yaw);
        let mut phys = Physics::new();
        let mut body_bone = Vec::new();
        let mut mid = Vec::new();
        let mut names = Vec::new();
        // Lowest skinned point: where the soles are.
        let mut sole = f32::MAX;
        for pi in 0..ch.parts.len() {
            for v in ch.skin(pi, &bind) {
                sole = sole.min(v.pos[2] * UNIT_M);
            }
        }
        for rb in &rag.bodies {
            let bw = bind[rb.bone];
            let q = to_q(&bw);
            let t = kv(bw.w_axis.truncate()) * UNIT_M;
            let (mut b, m) = Body::capsule(rb.mass.max(0.5), V3::from_arr(rb.a), V3::from_arr(rb.b), rb.radius.max(0.03));
            b.q = turn * q;
            b.x = turn.rotate(t + q.rotate(m));
            b.x_prev = b.x;
            b.q_prev = b.q;
            b.friction = rb.friction.clamp(0.3, 1.0);
            b.lin_damping = rb.linear_damping;
            b.ang_damping = rb.angular_damping;
            let name = ch.skel.names[rb.bone].clone();
            // Feet: Skyrim's foot capsules reach below the sole; lift the shape so contact is at the sole.
            if name.contains("Foot") {
                let low = |p: V3| b.world_point(p).z - b.radius;
                let lowest = low(b.cap_a).min(low(b.cap_b));
                let lift = sole - lowest;
                if lift > 0.0 {
                    let d = b.q.conj().rotate(V3::Z * lift);
                    b.cap_a += d;
                    b.cap_b += d;
                }
            }
            phys.bodies.push(b);
            body_bone.push(Some(rb.bone));
            mid.push(m);
            names.push(name);
        }
        for c in &rag.constraints {
            // Havok: entity A is the child, B the parent. Ours: a = parent, b = child.
            let (parent, child) = (c.b, c.a);
            let (pb, pc) = (phys.bodies[parent], phys.bodies[child]);
            let (piv_child, axes) = match &c.joint {
                nif::RagJoint::Ragdoll { pivot_a, twist_a, plane_a, twist_b, plane_b, cone_max, twist_min, twist_max, .. } => {
                    (*pivot_a, (V3::from_arr(*twist_b), V3::from_arr(*plane_b), V3::from_arr(*twist_a), V3::from_arr(*plane_a), Limit::Ball { cone: *cone_max, twist_min: *twist_min, twist_max: *twist_max }))
                }
                nif::RagJoint::Hinge { pivot_a, axis_a, perp_a, axis_b, perp_b, min, max, .. } => {
                    (*pivot_a, (V3::from_arr(*axis_b), V3::from_arr(*perp_b), V3::from_arr(*axis_a), V3::from_arr(*perp_a), Limit::Hinge { min: *min, max: *max }))
                }
            };
            // The child's pivot is the truth; the parent's is recomputed from bind (they can be cm apart).
            let pw = pc.world_point(V3::from_arr(piv_child) - mid[child]);
            let lp = pb.q.conj().rotate(pw - pb.x);
            let lc = V3::from_arr(piv_child) - mid[child];
            let (axis_a, perp_a, axis_b, perp_b, limit) = axes;
            let mut j = Joint::ball(parent, child, lp, lc);
            j.axis_a = axis_a.norm_or(V3::X);
            j.perp_a = perp_a.norm_or(V3::Y);
            j.axis_b = axis_b.norm_or(V3::X);
            j.perp_b = perp_b.norm_or(V3::Y);
            j.limit = limit;
            phys.joints.push(j);
        }
        let rag_joints = phys.joints.len();
        // Self-collision: every pair of body parts that isn't jointed together, allowed only the
        // overlap it already has at rest (Skyrim's capsules touch slightly in the bind pose).
        let jointed = |a: usize, b: usize| phys.joints.iter().any(|j| (j.a == a && j.b == b) || (j.a == b && j.b == a));
        let mut pairs = Vec::new();
        for a in 0..phys.bodies.len() {
            for b in a + 1..phys.bodies.len() {
                if jointed(a, b) {
                    continue;
                }
                let (ba, bb) = (phys.bodies[a], phys.bodies[b]);
                let (ca, cb) = closest_between_segments(ba.world_point(ba.cap_a), ba.world_point(ba.cap_b), bb.world_point(bb.cap_a), bb.world_point(bb.cap_b));
                let rest = ba.radius + bb.radius - (cb - ca).len();
                // Pairs buried deep in each other at rest (pelvis and thigh roots) can't be separated.
                if rest < 0.06 {
                    pairs.push((a, b, rest.max(0.0)));
                }
            }
        }
        phys.self_pairs = pairs;
        let com_body = names.iter().position(|n| n.contains("COM")).unwrap_or(0);
        let prev = phys.bodies.iter().map(|b| (b.x, b.q)).collect();
        Ragdoll { phys, body_bone, mid, names, origin, anchor: None, com_body, stand_height: 0.0, home: V3::ZERO, soft: 0.0, base: Vec::new(), drive_info: Vec::new(), body_mass: (0.0, 0.0), stance_target: Vec::new(), feet: Vec::new(), rag_joints, prev }
    }

    /// Stands the body up: pose drives on every joint holding the current (bind) pose, and a soft
    /// root assist. Drives are sized from the inertia of everything below each joint.
    pub fn stand(&mut self, st: &Stance) {
        let n = self.phys.bodies.len();
        // Children of each body along the ragdoll joints.
        let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
        for ji in 0..self.rag_joints {
            let j = self.phys.joints[ji];
            kids[j.a].push(j.b);
        }
        fn subtree(b: usize, kids: &[Vec<usize>], out: &mut Vec<usize>) {
            out.push(b);
            for &k in &kids[b] {
                subtree(k, kids, out);
            }
        }
        let inertia_about = |bodies: &[Body], set: &[usize], p: V3| -> f32 {
            set.iter().map(|&i| {
                let b = &bodies[i];
                let m = 1.0 / b.inv_mass;
                let tr = (b.inertia.r[0][0] + b.inertia.r[1][1] + b.inertia.r[2][2]) / 3.0;
                m * (b.x - p).len_sq() + tr
            }).sum()
        };
        for ji in 0..self.rag_joints {
            let j = self.phys.joints[ji];
            let (pa, pb) = (self.phys.bodies[j.a], self.phys.bodies[j.b]);
            let mut set = Vec::new();
            subtree(j.b, &kids, &mut set);
            let pivot = pa.world_point(j.pa);
            let inertia = inertia_about(&self.phys.bodies, &set, pivot);
            let name = &self.names[j.b];
            let cat = if name.contains("Spine") || name.contains("Neck") || name.contains("Head") { 0 } else if name.contains("Thigh") || name.contains("Calf") || name.contains("Foot") { 1 } else { 2 };
            self.drive_info.push((inertia, cat));
            let freq = [st.spine_hz, st.leg_hz, st.arm_hz][cat as usize];
            // Stance: the bind pose, except hinges are kept a margin inside their limits (Skyrim's
            // bind rests elbows and wrists exactly on a limit, and a drive pushing into a limit
            // chatters) and elbows carry a relaxed bend.
            let mut target = pa.q.conj() * pb.q;
            if let Limit::Hinge { min, max } = j.limit {
                let axis = pa.q.rotate(j.axis_a);
                let now = signed_angle(axis, pa.q.rotate(j.perp_a), pb.q.rotate(j.perp_b));
                let margin = st.limit_margin.min((max - min) * 0.25);
                let mut want = now.clamp(min + margin, max - margin);
                if name.contains("Forearm") {
                    let bend = if max.abs() > min.abs() { st.elbow_bend } else { -st.elbow_bend };
                    want = (now + bend).clamp(min + margin, max - margin);
                }
                let turned = Q::axis_angle(axis, want - now) * pb.q;
                target = pa.q.conj() * turned;
            }
            self.phys.joints[ji].set_drive(target, freq, st.zeta, inertia);
            self.stance_target.push(target);
            if name.contains("Foot") {
                // At bind the sole faces world up; remember that axis in the foot's frame.
                self.feet.push((ji, pb.q.conj().rotate(V3::Z)));
            }
        }
        // Root assist: an anchor at the centre-of-mass body, a soft spring and an upright drive.
        let com = self.com_body;
        let cb = self.phys.bodies[com];
        let total: f32 = self.phys.bodies.iter().enumerate().filter(|(i, b)| b.inv_mass > 0.0 && self.body_bone[*i].is_some()).map(|(_, b)| 1.0 / b.inv_mass).sum();
        let all: Vec<usize> = (0..n).filter(|&i| self.phys.bodies[i].inv_mass > 0.0 && self.body_bone[i].is_some()).collect();
        let whole = inertia_about(&self.phys.bodies, &all, cb.x);
        self.phys.bodies.push(Body::fixed(cb.x));
        let anchor = self.phys.bodies.len() - 1;
        self.body_bone.push(None);
        self.mid.push(V3::ZERO);
        self.names.push("anchor".into());
        self.prev.push((cb.x, Q::ID));
        let mut j = Joint::ball(anchor, com, V3::ZERO, V3::ZERO);
        let w = core::f32::consts::TAU * st.root_hz;
        j.pos_compliance = 1.0 / (total * w * w);
        j.pos_damping = 2.0 * st.root_zeta / w;
        j.set_drive(cb.q, st.root_upright_hz, st.root_zeta, whole);
        self.phys.joints.push(j);
        self.anchor = Some((anchor, self.phys.joints.len() - 1));
        self.stand_height = cb.x.z;
        self.home = cb.x;
        self.body_mass = (total, whole);
        self.base = self.phys.joints.iter().map(|j| (j.drive_compliance, j.pos_compliance, j.drive_damping, j.pos_damping)).collect();
    }

    /// Applies new stance values to a standing body (live tuning).
    pub fn retune(&mut self, st: &Stance) {
        let Some((_, aj)) = self.anchor else { return };
        for ji in 0..self.rag_joints {
            let (inertia, cat) = self.drive_info[ji];
            let freq = [st.spine_hz, st.leg_hz, st.arm_hz][cat as usize];
            if let Some(t) = self.phys.joints[ji].drive {
                self.phys.joints[ji].set_drive(t, freq, st.zeta, inertia);
            }
        }
        let (total, whole) = self.body_mass;
        let w = core::f32::consts::TAU * st.root_hz;
        let j = &mut self.phys.joints[aj];
        j.pos_compliance = 1.0 / (total * w * w);
        j.pos_damping = 2.0 * st.root_zeta / w;
        if let Some(t) = j.drive {
            j.set_drive(t, st.root_upright_hz, st.root_zeta, whole);
        }
        // Only his own joints and the root assist go slack on a hit, never a held weapon's.
        self.base = self.phys.joints[..=aj].iter().map(|j| (j.drive_compliance, j.pos_compliance, j.drive_damping, j.pos_damping)).collect();
    }

    /// First capsule a ray hits (local frame): body, hit point, distance.
    pub fn raycast(&self, from: V3, dir: V3, max: f32) -> Option<(usize, V3, f32)> {
        let mut best: Option<(usize, V3, f32)> = None;
        for (i, b) in self.phys.bodies.iter().enumerate() {
            if self.body_bone[i].is_none() {
                continue;
            }
            let (a, c) = (b.world_point(b.cap_a), b.world_point(b.cap_b));
            // March the ray in small steps against the capsule: simple and robust at this scale.
            let steps = (max / 0.02) as usize;
            for k in 0..steps {
                let t = k as f32 * 0.02;
                if best.is_some_and(|bb| t >= bb.2) {
                    break;
                }
                let p = from + dir * t;
                let ac = c - a;
                let s = if ac.len_sq() > 1e-8 { ((p - a).dot(ac) / ac.len_sq()).clamp(0.0, 1.0) } else { 0.0 };
                if (a + ac * s - p).len() < b.radius {
                    best = Some((i, p, t));
                    break;
                }
            }
        }
        best
    }

    /// Keeps a standing player (vertical capsule from `feet`, radius `r`, height `h`, local frame)
    /// out of the body. Returns how far to move the player; the body gets a gentle nudge the other
    /// way at its deepest overlap, scaled so walking into him leans him rather than launching him.
    pub fn push_out(&mut self, feet: V3, r: f32, h: f32, nudge: f32) -> V3 {
        let mut push = V3::ZERO;
        for i in 0..self.phys.bodies.len() {
            if self.body_bone[i].is_none() {
                continue;
            }
            let b = self.phys.bodies[i];
            let (a, c) = (b.world_point(b.cap_a), b.world_point(b.cap_b));
            let mut deepest: Option<(f32, V3, V3)> = None;
            for k in 0..=4 {
                let p = feet + V3::Z * (0.3 + (h - 0.6) * k as f32 / 4.0) + push;
                let ac = c - a;
                let s = if ac.len_sq() > 1e-8 { ((p - a).dot(ac) / ac.len_sq()).clamp(0.0, 1.0) } else { 0.0 };
                let q = a + ac * s;
                let d = v3(p.x - q.x, p.y - q.y, 0.0);
                let need = r + b.radius;
                let depth = need - d.len();
                if depth > 0.0 && (p.z - q.z).abs() < need && deepest.is_none_or(|dd| depth > dd.0) {
                    deepest = Some((depth, d.norm_or(V3::X), q));
                }
            }
            if let Some((depth, n, q)) = deepest {
                push += n * depth;
                let mass = 1.0 / b.inv_mass;
                self.phys.impulse(i, q, n * (-depth * nudge * mass));
            }
        }
        push
    }

    /// A hit: the impulse, and a moment of lost muscle tone that scales with it, so the body gives,
    /// rocks and swings before it gathers itself again.
    pub fn hit(&mut self, body: usize, point: V3, impulse: V3, st: &Stance) {
        self.phys.impulse(body, point, impulse);
        self.soften(impulse.len() / st.hit_reference);
    }

    /// The loss of tone alone, for hits whose impulse the physics already delivered (a blade's
    /// contact). `amount` 1 is a full hit.
    pub fn soften(&mut self, amount: f32) {
        self.soft = (self.soft + amount).min(1.5);
    }

    /// Adds a body that isn't part of him (a weapon, its anchor) to his physics world. Body loops
    /// that mean "his body" skip it: it has no bone.
    pub fn add_body(&mut self, b: Body, name: &str) -> usize {
        self.phys.bodies.push(b);
        self.body_bone.push(None);
        self.mid.push(V3::ZERO);
        self.names.push(name.into());
        self.prev.push((b.x, b.q));
        self.phys.bodies.len() - 1
    }

    /// Body pose at the start and end of the last step, blended (for drawing between ticks).
    pub fn body_pose(&self, i: usize, alpha: f32) -> (V3, Q) {
        let (x0, q0) = self.prev[i];
        let b = &self.phys.bodies[i];
        (x0 + (b.x - x0) * alpha, q0.slerp(b.q, alpha))
    }

    /// Per tick: muscle tone returns, gravity compensation, and the root anchor drifting toward
    /// where the body went (`follow`), so a shove reads as a stagger instead of a punching bag.
    pub fn assist(&mut self, st: &Stance, dt: f32) {
        let Some((anchor, _)) = self.anchor else { return };
        // Muscle tone returns over `recover` seconds.
        self.soft *= (-dt / st.recover.max(0.01)).exp();
        let loose = 1.0 + st.hit_softness * self.soft;
        // Damping is a time constant (2ζ/ω). Softening divides stiffness by `loose`, which slows ω by
        // √loose, so the time constant grows by √loose too: the body goes slack without ringing.
        let slow = loose.sqrt();
        for (ji, &(dc, pc, dd, pd)) in self.base.iter().enumerate() {
            self.phys.joints[ji].drive_compliance = dc * loose;
            self.phys.joints[ji].pos_compliance = pc * loose;
            self.phys.joints[ji].drive_damping = dd * slow;
            self.phys.joints[ji].pos_damping = pd * slow;
            // The root keeps holding him up while he reels: only its sideways give softens.
            self.phys.joints[ji].pos_z_scale = 1.0 / loose;
        }
        let tone = 1.0 / loose;
        self.gravity_comp(st.gravity_comp * tone);
        let com = self.phys.bodies[self.com_body].x;
        // Without stepping, the centre has to come back over the feet: the root follows where a
        // hit threw it, but only within reach of the feet's midpoint.
        let mut target = com;
        if !self.feet.is_empty() {
            let mid = self.feet.iter().map(|&(ji, _)| self.phys.bodies[self.phys.joints[ji].b].x).fold(V3::ZERO, |s, x| s + x) * (1.0 / self.feet.len() as f32);
            let off = v3(com.x - mid.x, com.y - mid.y, 0.0);
            let reach = st.support_reach;
            let off = if off.len() > reach { off * (reach / off.len()) } else { off };
            target = v3(mid.x + off.x, mid.y + off.y, com.z);
        }
        let a = &mut self.phys.bodies[anchor];
        let k = (st.follow * dt).min(1.0);
        a.x.x += (target.x - a.x.x) * k;
        a.x.y += (target.y - a.x.y) * k;
        // Gravity feed-forward: a spring of omega sags by g/omega^2 under the body's weight, so hold
        // the anchor that much higher and the body stands at its true height.
        let w = core::f32::consts::TAU * st.root_hz;
        a.x.z = self.stand_height + 9.81 / (w * w);
        a.x_prev = a.x;
    }

    /// Per tick for a fighting body, instead of [`Ragdoll::assist`]: every joint is driven toward
    /// an animated pose and the root anchor is carried with it, so the body moves as the clip
    /// does while still taking hits physically. `targets` holds the wanted position and frame of
    /// each body (local frame); entries for bodies without a bone are ignored. A hit's lost tone
    /// softens the tracking exactly as it softens the stance. `limp` lets every muscle go.
    pub fn track(&mut self, targets: &[(V3, Q)], tr: &Track, st: &Stance, limp: bool, dt: f32) {
        let Some((anchor, aj)) = self.anchor else { return };
        self.soft *= (-dt / st.recover.max(0.01)).exp();
        let loose = 1.0 + st.hit_softness * self.soft;
        let slow = loose.sqrt();
        for ji in 0..self.rag_joints {
            let (inertia, cat) = self.drive_info[ji];
            let j = self.phys.joints[ji];
            let target = targets[j.a].1.conj() * targets[j.b].1;
            let freq = [tr.spine_hz, tr.leg_hz, tr.arm_hz][cat as usize];
            let joint = &mut self.phys.joints[ji];
            joint.set_drive(target, freq, tr.zeta, inertia);
            joint.drive_compliance *= loose;
            joint.drive_damping *= slow;
            joint.drive_max = if limp { 0.0 } else { f32::MAX };
        }
        let (total, whole) = self.body_mass;
        let (want_x, want_q) = targets[self.com_body];
        let w = core::f32::consts::TAU * tr.root_hz;
        {
            let j = &mut self.phys.joints[aj];
            j.pos_compliance = loose / (total * w * w);
            j.pos_damping = 2.0 * tr.zeta * slow / w;
            j.pos_z_scale = 1.0 / loose;
            j.set_drive(want_q, tr.root_upright_hz, tr.zeta, whole);
            j.drive_compliance *= loose;
            j.drive_damping *= slow;
            j.pos_max = if limp { 0.0 } else { f32::MAX };
            j.drive_max = if limp { 0.0 } else { f32::MAX };
        }
        self.gravity_comp(if limp { 0.0 } else { st.gravity_comp * (1.0 / loose) });
        // The anchor is kinematic: move it by its velocity so the spring sees its true speed,
        // held g/omega^2 high so the body stands at the clip's height under its own weight.
        let goal = want_x + V3::Z * (9.81 / (w * w));
        let a = &mut self.phys.bodies[anchor];
        a.v = (goal - a.x) / dt;
        a.w = V3::ZERO;
    }

    /// Each joint cancels the weight of everything below it, scaled by `share` (muscle tone
    /// times the stance's compensation), so limbs hold their pose without being stiff, and
    /// slump when hit.
    fn gravity_comp(&mut self, share: f32) {
        let n = self.phys.bodies.len();
        let mut torque = vec![V3::ZERO; n];
        if share > 0.0 {
            let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
            for ji in 0..self.rag_joints {
                let j = self.phys.joints[ji];
                kids[j.a].push(j.b);
            }
            for ji in 0..self.rag_joints {
                let j = self.phys.joints[ji];
                let pivot = self.phys.bodies[j.a].world_point(j.pa);
                let mut stack = vec![j.b];
                let mut tau = V3::ZERO;
                while let Some(b) = stack.pop() {
                    let body = &self.phys.bodies[b];
                    tau += (body.x - pivot).cross(self.phys.gravity * (1.0 / body.inv_mass));
                    stack.extend_from_slice(&kids[b]);
                }
                let c = tau * (-share);
                torque[j.b] += c;
                torque[j.a] -= c;
            }
        }
        self.phys.torque = torque;
    }

    /// Recovered from a hit: still, and every joint but the ankles back in its pose. (The ankles
    /// follow the ground wherever the feet ended up; stepping back under the body is locomotion.)
    pub fn recovered(&self) -> bool {
        let fast = self.phys.bodies.iter().enumerate().filter(|(i, b)| b.inv_mass > 0.0 && self.body_bone[*i].is_some()).map(|(_, b)| b.v.len()).fold(0.0, f32::max);
        let mut worst = 0f32;
        for ji in 0..self.rag_joints {
            let j = &self.phys.joints[ji];
            if self.names[j.b].contains("Foot") {
                continue;
            }
            let Some(t) = j.drive else { continue };
            let (a, b) = (&self.phys.bodies[j.a], &self.phys.bodies[j.b]);
            let d = (a.q * t) * b.q.conj();
            worst = worst.max(2.0 * d.w.abs().min(1.0).acos());
        }
        fast < 0.1 && worst < 0.1
    }

    /// Worst angle (radians) between each driven joint's pose and its target.
    pub fn pose_error(&self) -> (f32, String) {
        let mut worst = (0f32, String::new());
        for ji in 0..self.rag_joints {
            let j = &self.phys.joints[ji];
            let Some(t) = j.drive else { continue };
            let (a, b) = (&self.phys.bodies[j.a], &self.phys.bodies[j.b]);
            let d = (a.q * t) * b.q.conj();
            let ang = 2.0 * d.w.abs().min(1.0).acos();
            if ang > worst.0 {
                worst = (ang, self.names[j.b].clone());
            }
        }
        worst
    }

    /// Twist ranges centred on Skyrim's own bind pose where the bind sits outside them (the spine
    /// bones are authored with a slight twist relative to the ragdoll's rest).
    pub fn recentre_twists(&mut self) -> Vec<String> {
        let mut notes = Vec::new();
        for ji in 0..self.rag_joints {
            let j = self.phys.joints[ji];
            let Limit::Ball { cone, twist_min, twist_max } = j.limit else { continue };
            let (a, b) = (&self.phys.bodies[j.a], &self.phys.bodies[j.b]);
            let (a0, a1) = (a.q.rotate(j.axis_a), b.q.rotate(j.axis_b));
            let nt = (a0 + a1).norm_or(a0);
            let p0 = a.q.rotate(j.perp_a);
            let p1 = b.q.rotate(j.perp_b);
            let tw = signed_angle(nt, (p0 - nt * nt.dot(p0)).norm_or(p0), (p1 - nt * nt.dot(p1)).norm_or(p1));
            if tw < twist_min || tw > twist_max {
                self.phys.joints[ji].limit = Limit::Ball { cone, twist_min: twist_min + tw, twist_max: twist_max + tw };
                notes.push(format!("{} -> {}: twist range shifted by {tw:.2} to centre on bind", self.names[j.a], self.names[j.b]));
            }
        }
        notes
    }

    /// Settles hinge sign by geometry: a bent knee moves the foot back, a bent elbow brings the hand
    /// forward. Flips a hinge's limits when Havok's angle sense is opposite to ours.
    pub fn fix_hinge_signs(&mut self, forward: V3) -> Vec<String> {
        let mut notes = Vec::new();
        for ji in 0..self.rag_joints {
            let j = self.phys.joints[ji];
            let Limit::Hinge { min, max } = j.limit else { continue };
            let child = self.names[j.b].clone();
            let (pa, pc) = (self.phys.bodies[j.a], self.phys.bodies[j.b]);
            let axis = pa.q.rotate(j.axis_a);
            // Which way does a +0.3 rad turn about the hinge move the child's far end?
            let pivot = pa.world_point(j.pa);
            let tip = pc.x + (pc.x - pivot);
            let turned = pivot + Q::axis_angle(axis, 0.3).rotate(tip - pivot);
            let moves_forward = (turned - tip).dot(forward) > 0.0;
            // Knees and feet bend so the end moves back; elbows and hands bring it forward.
            let leg = child.contains("Calf") || child.contains("Foot");
            let want_positive_forward = !leg;
            // Our angle grows with a + turn. If + moves the end the "bending" way, bending is +.
            let bend_positive = moves_forward == want_positive_forward;
            // Havok's range says which sign bending is: knee -1.92..0 => bending negative.
            let havok_bend_positive = max.abs() > min.abs();
            if bend_positive != havok_bend_positive {
                self.phys.joints[ji].limit = Limit::Hinge { min: -max, max: -min };
                notes.push(format!("{child}: flipped hinge range to {:.2}..{:.2}", -max, -min));
            }
        }
        notes
    }

    pub fn joint_report(&self) -> Vec<JointReport> {
        let mut out = Vec::new();
        for ji in 0..self.rag_joints {
            let j = &self.phys.joints[ji];
            let (a, b) = (&self.phys.bodies[j.a], &self.phys.bodies[j.b]);
            let name = format!("{} -> {}", self.names[j.a], self.names[j.b]);
            match j.limit {
                Limit::Hinge { min, max } => {
                    let n = a.q.rotate(j.axis_a);
                    let ang = signed_angle(n, a.q.rotate(j.perp_a), b.q.rotate(j.perp_b));
                    let par = (n.dot(b.q.rotate(j.axis_b)).clamp(-1.0, 1.0)).acos();
                    out.push(JointReport { name, kind: "hinge", angles: format!("angle {ang:.2} in {min:.2}..{max:.2}, axes {par:.2} rad apart"), inside: ang >= min - 0.05 && ang <= max + 0.05 && par < 0.1 });
                }
                Limit::Ball { cone, twist_min, twist_max } => {
                    let (a0, a1) = (a.q.rotate(j.axis_a), b.q.rotate(j.axis_b));
                    let sw = (a0.dot(a1).clamp(-1.0, 1.0)).acos();
                    let nt = (a0 + a1).norm_or(a0);
                    let p0 = a.q.rotate(j.perp_a);
                    let p1 = b.q.rotate(j.perp_b);
                    let tw = signed_angle(nt, (p0 - nt * nt.dot(p0)).norm_or(p0), (p1 - nt * nt.dot(p1)).norm_or(p1));
                    out.push(JointReport { name, kind: "ragdoll", angles: format!("swing {sw:.2} of {cone:.2}, twist {tw:.2} in {twist_min:.2}..{twist_max:.2}"), inside: sw <= cone + 0.05 && tw >= twist_min - 0.05 && tw <= twist_max + 0.05 });
                }
                Limit::None => {}
            }
        }
        out
    }

    /// Bone world matrices (game units, character space) from the bodies, for skinning.
    /// `alpha` blends between the last two physics ticks.
    pub fn bone_world(&self, ch: &Character, alpha: f32) -> Vec<Mat4> {
        let n = ch.skel.names.len();
        let mut world = vec![Mat4::IDENTITY; n];
        let mut driven: Vec<Option<usize>> = vec![None; n];
        for (bi, bone) in self.body_bone.iter().enumerate() {
            if let Some(b) = bone {
                driven[*b] = Some(bi);
            }
        }
        for i in 0..n {
            world[i] = match driven[i] {
                Some(bi) => {
                    let (px, pq) = self.prev[bi];
                    let b = &self.phys.bodies[bi];
                    let x = px + (b.x - px) * alpha;
                    let q = slerp(pq, b.q, alpha);
                    let origin = x - q.rotate(self.mid[bi]);
                    let mut m = Mat4::from_mat3(q_to_mat3(q));
                    m.w_axis = (gv(origin) / UNIT_M).extend(1.0);
                    m
                }
                None => match ch.skel.parent[i] {
                    Some(p) => world[p] * ch.skel.bind_local[i],
                    None => ch.skel.bind_local[i],
                },
            };
        }
        world
    }

    pub(crate) fn save_pose(&mut self) {
        self.prev.clear();
        self.prev.extend(self.phys.bodies.iter().map(|b| (b.x, b.q)));
    }

    pub fn step(&mut self, dt: f32, coll: &Collision) {
        self.conform_feet(coll);
        self.save_pose();
        let g = Ground { coll, origin: self.origin };
        self.phys.step(dt, &g);
    }

    /// Ankles follow the ground: each foot's stance target is tilted so its sole lies on the
    /// terrain under it (up to 0.45 rad), instead of fighting a slope with a flat-ground pose.
    fn conform_feet(&mut self, coll: &Collision) {
        if self.stance_target.is_empty() {
            return;
        }
        let o = self.origin;
        for &(ji, sole_up) in &self.feet {
            let j = self.phys.joints[ji];
            let foot = self.phys.bodies[j.b];
            // Normal of the surface actually under the foot (terrain, a rock, a step), local frame.
            let (rx, rz) = (o.x + foot.x.x, o.z - foot.x.y);
            let low = foot.world_point(foot.cap_a).z.min(foot.world_point(foot.cap_b).z) - foot.radius;
            let n = match coll.floor_normal(rx, o.y + low + 0.05, rz) {
                Some((_, rn)) if rn.y > 0.5 => v3(rn.x, -rn.z, rn.y).norm_or(V3::Z),
                _ => V3::Z,
            };
            let parent = self.phys.bodies[j.a].q;
            let want = parent * self.stance_target[ji];
            let up = want.rotate(sole_up);
            let axis = up.cross(n);
            let ang = up.dot(n).clamp(-1.0, 1.0).acos().min(0.45);
            let tilted = if axis.len() > 1e-6 { Q::axis_angle(axis, ang) * want } else { want };
            self.phys.joints[ji].drive = Some(parent.conj() * tilted);
        }
    }

    /// The character's model matrix (local physics frame -> render space).
    pub fn model(&self) -> Mat4 {
        crate::char_model(self.origin, 0.0)
    }

    /// Centre of mass of the ragdoll bodies (local frame).
    pub fn com(&self) -> V3 {
        let (mut s, mut m) = (V3::ZERO, 0.0);
        for (i, b) in self.phys.bodies.iter().enumerate() {
            if b.inv_mass > 0.0 && self.body_bone[i].is_some() {
                let mass = 1.0 / b.inv_mass;
                s += b.x * mass;
                m += mass;
            }
        }
        s / m.max(1e-6)
    }
}

/// How the body holds itself up. Frequencies in Hz, damping ratio 1 = critical.
#[derive(Clone, Copy, Debug)]
pub struct Stance {
    pub spine_hz: f32,
    pub leg_hz: f32,
    pub arm_hz: f32,
    pub zeta: f32,
    pub root_hz: f32,
    pub root_upright_hz: f32,
    /// Damping ratio of the root assist: above 1 so the whole body doesn't sway on after a hit.
    pub root_zeta: f32,
    /// How fast (1/s) the root anchor drifts to where the body was pushed. 0 = punching bag.
    pub follow: f32,
    /// How far (m) the centre may settle away from the feet's midpoint after a hit.
    pub support_reach: f32,
    /// Share of each limb's weight its joints carry (1 = fully held up, 0 = drives do it all).
    pub gravity_comp: f32,
    /// How far inside its limits a hinge's stance target stays (radians).
    pub limit_margin: f32,
    /// Relaxed elbow bend in the stance (radians).
    pub elbow_bend: f32,
    /// How much softer the drives get at the moment of a full hit (compliance multiplier - 1).
    pub hit_softness: f32,
    /// Impulse (N·s) that counts as a full hit.
    pub hit_reference: f32,
    /// Seconds for muscle tone to come back (time constant).
    pub recover: f32,
}

impl Default for Stance {
    fn default() -> Self {
        // Firmed up after the first playtest ("a little too much like jello"): stiffer, damped past
        // critical so nothing wobbles, half the loss of tone on a hit, tone back sooner.
        Stance { spine_hz: 6.5, leg_hz: 5.0, arm_hz: 4.0, zeta: 1.3, root_hz: 2.0, root_upright_hz: 3.0, root_zeta: 1.3, follow: 1.5, support_reach: 0.1, gravity_comp: 1.0, limit_margin: 0.12, elbow_bend: 0.35, hit_softness: 12.0, hit_reference: 80.0, recover: 0.3 }
    }
}

/// How closely a fighting body follows its animated pose ([`Ragdoll::track`]). Stiffer than the
/// idle stance so the physical body stays on the clip a blade is aimed at; a hit still softens it.
#[derive(Clone, Copy, Debug)]
pub struct Track {
    pub spine_hz: f32,
    pub leg_hz: f32,
    pub arm_hz: f32,
    pub zeta: f32,
    pub root_hz: f32,
    pub root_upright_hz: f32,
}

impl Default for Track {
    fn default() -> Self {
        Track { spine_hz: 9.0, leg_hz: 9.0, arm_hz: 8.0, zeta: 1.0, root_hz: 4.0, root_upright_hz: 6.0 }
    }
}

pub fn slerp(a: Q, b: Q, t: f32) -> Q {
    let mut d = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    let b = if d < 0.0 {
        d = -d;
        Q::new(-b.x, -b.y, -b.z, -b.w)
    } else {
        b
    };
    if d > 0.9995 {
        return Q::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.z + (b.z - a.z) * t, a.w + (b.w - a.w) * t).norm();
    }
    let th = (d).acos();
    let s = th.sin();
    let (wa, wb) = (((1.0 - t) * th).sin() / s, (t * th).sin() / s);
    Q::new(a.x * wa + b.x * wb, a.y * wa + b.y * wb, a.z * wa + b.z * wb, a.w * wa + b.w * wb)
}

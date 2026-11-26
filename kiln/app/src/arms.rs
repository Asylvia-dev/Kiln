//! Your arms in first person: Skyrim's first-person skeleton and arm meshes, posed by our own
//! two-bone IK so the right hand closes on the sword's grip wherever the physics put the sword.
//! No authored animation: the swing moves the sword, and the arm follows the sword.

use crate::body::Character;
use glam::{Mat3, Mat4, Quat, Vec3};
use kiln_core::m::{Q, V3};
use kiln_formats::{bsa::Archives, UNIT_M};

pub const SKELETON: &str = r"meshes\actors\character\_1stperson\skeleton.nif";
pub const MESHES: [&str; 2] = [r"meshes\armor\bandit\1stpersonbody1m_1.nif", r"meshes\armor\bandit\1stpersonglovesm_1.nif"];

pub struct Arms {
    pub ch: Character,
    /// Rest pose (world, skeleton space) the meshes were skinned in, and each bone in its parent.
    bind: Vec<Mat4>,
    local: Vec<Mat4>,
    /// Mesh space to skeleton space.
    lift: Mat4,
    cam: Vec3,
    up: usize,
    fore: usize,
    hand: usize,
    /// The weapon node in the hand's frame (where a held weapon's mesh origin sits).
    weapon_in_hand: Mat4,
    /// Forearm twist bones and the share of the wrist's twist each takes.
    fore_twist: Vec<(usize, f32)>,
}

fn rot(m: &Mat4) -> Mat3 {
    Mat3::from_mat4(*m)
}

/// Frame from a bone direction and its bend-plane normal.
pub(crate) fn frame(d: Vec3, n: Vec3) -> Mat3 {
    let d = d.normalize_or(Vec3::Y);
    let n = (n - d * d.dot(n)).normalize_or(Vec3::X);
    Mat3::from_cols(d, n, d.cross(n))
}

/// Curl the fingers around the weapon attachment in the authored hand frame.
pub(crate) fn close_grip(ch: &Character, bind: &[Mat4], local: &mut [Mat4], hand: usize, weapon: usize) {
    let held = bind[hand] * ch.skel.bind_local[weapon];
    let (h0, ha) = (held.w_axis.truncate(), rot(&held) * Vec3::Y);
    let off_handle = |p: Vec3| { let d = p - h0; (d - ha * ha.dot(d)).length() };
    let curl = |local: &mut [Mat4], i: usize, angle: f32| {
        let w = ch.skel.world(local);
        let axis = (rot(&w[i]).transpose() * ha).normalize();
        local[i] = local[i] * Mat4::from_axis_angle(axis, angle);
    };
    if let (Some(f10), Some(f12)) = (ch.skel.find("NPC R Finger10 [RF10]"), ch.skel.find("NPC R Finger12 [RF12]")) {
        let mut probe = local.to_vec();
        curl(&mut probe, f10, 0.5);
        let sign = if off_handle(ch.skel.world(&probe)[f12].w_axis.truncate()) < off_handle(ch.skel.world(local)[f12].w_axis.truncate()) { 1.0 } else { -1.0 };
        for (finger, angles) in [(1, [0.8, 1.1, 0.7]), (2, [0.85, 1.15, 0.7]), (3, [0.9, 1.15, 0.7]), (4, [0.95, 1.1, 0.7])] {
            for (j, a) in angles.iter().enumerate() {
                let name = format!("NPC R Finger{finger}{j} [RF{finger}{j}]");
                if let Some(i) = ch.skel.find(&name) {
                    curl(local, i, a * sign);
                }
            }
        }
    }
    // The thumb opposes the fingers across the hilt. Curling it around the longitudinal axis
    // like the other four leaves it sticking past the crossguard on the full-size gauntlet.
    for (joint, goal) in [(0, Vec3::new(0.027, 0.033, 0.013)), (1, Vec3::new(-0.006, 0.015, 0.023))] {
        let next = joint + 1;
        if let (Some(i), Some(j)) = (
            ch.skel.find(&format!("NPC R Finger0{joint} [RF0{joint}]")),
            ch.skel.find(&format!("NPC R Finger0{next} [RF0{next}]")),
        ) {
            let w = ch.skel.world(local);
            let inv = w[i].inverse();
            let before = inv.transform_point3(w[j].w_axis.truncate()).normalize_or(Vec3::X);
            let after = inv.transform_point3(held.transform_point3(goal / UNIT_M)).normalize_or(before);
            local[i] *= Mat4::from_quat(Quat::from_rotation_arc(before, after));
        }
    }
}

impl Arms {
    pub fn load(arch: &Archives) -> Result<Arms, String> {
        let ch = Character::load(arch, SKELETON, &MESHES)?;
        // The first-person meshes were bound in their own pose, not the skeleton file's: the same
        // stance with the arm a little different, and their origin at head height (1.65 m above
        // the skeleton's). So the rest pose comes from the meshes' skin data (each skinned bone's
        // rest is the inverse of its mesh-to-bone offset), carried into skeleton space by the one
        // rigid move that puts the torso (Spine2) where the skeleton has it. Bones no mesh uses
        // keep their place relative to their parent.
        let n = ch.skel.names.len();
        let mut skinned: Vec<Option<Mat4>> = vec![None; n];
        for p in &ch.parts {
            for (slot, &b) in p.slot_bone.iter().enumerate() {
                skinned[b].get_or_insert(p.slot_offset[slot].inverse());
            }
        }
        let spine = ch.skel.find("NPC Spine2 [Spn2]").ok_or("first-person skeleton has no Spine2")?;
        let lift = ch.bind_world()[spine] * skinned[spine].ok_or("no first-person mesh is skinned to Spine2")?.inverse();
        let mut bind: Vec<Mat4> = Vec::with_capacity(n);
        for i in 0..n {
            let w = match (skinned[i], ch.skel.parent[i]) {
                (Some(m), _) => lift * m,
                (None, Some(p)) => bind[p] * ch.skel.bind_local[i],
                (None, None) => ch.skel.bind_local[i],
            };
            bind.push(w);
        }
        let mut local: Vec<Mat4> = (0..n).map(|i| match ch.skel.parent[i] { Some(p) => bind[p].inverse() * bind[i], None => bind[i] }).collect();
        let find = |n: &str| ch.skel.find(n).ok_or(format!("first-person skeleton has no {n}"));
        let (up, fore, hand, weapon) = (find("NPC R UpperArm [RUar]")?, find("NPC R Forearm [RLar]")?, find("NPC R Hand [RHnd]")?, find("WEAPON")?);
        let cam = bind[find("Camera1st [Cam1]")?].w_axis.truncate();
        let weapon_in_hand = ch.skel.bind_local[weapon];
        close_grip(&ch, &bind, &mut local, hand, weapon);
        if ch.skel.parent[weapon] != Some(hand) {
            return Err("WEAPON doesn't hang off the right hand".into());
        }
        let fore_twist = [("NPC R ForearmTwist1 [RLt1]", 0.75), ("NPC R ForearmTwist2 [RLt2]", 0.4)].iter().filter_map(|(n, w)| ch.skel.find(n).map(|i| (i, *w))).collect();
        Ok(Arms { ch, bind, local, lift, cam, up, fore, hand, weapon_in_hand, fore_twist })
    }

    /// Skinned at their rest pose the meshes must stay exactly as authored: the worst move (m).
    pub fn rest_check(&self) -> f32 {
        let mut worst = 0f32;
        for (pi, p) in self.ch.parts.iter().enumerate() {
            for (a, b) in self.ch.skin(pi, &self.bind).iter().zip(&p.base) {
                worst = worst.max((Vec3::from(a.pos) - self.lift.transform_point3(Vec3::from(b.pos))).length());
            }
        }
        worst * UNIT_M
    }

    /// Posed, each vertex should keep its distance to the bone that drives it most. The worst
    /// change (m), and which vertex.
    pub fn pose_check(&self, pose: &[Mat4]) -> (f32, String) {
        let mut worst = (0f32, String::new());
        for (pi, p) in self.ch.parts.iter().enumerate() {
            let rest = self.ch.skin(pi, &self.bind);
            let posed = self.ch.skin(pi, pose);
            for i in 0..p.base.len() {
                let k = (0..4).max_by(|&a, &b| p.weights[i][a].partial_cmp(&p.weights[i][b]).unwrap()).unwrap();
                let slot = p.bone_slots[i][k] as usize;
                let b = p.slot_bone[slot];
                let d0 = (Vec3::from(rest[i].pos) - self.bind[b].w_axis.truncate()).length();
                let d1 = (Vec3::from(posed[i].pos) - pose[b].w_axis.truncate()).length();
                let ch = (d1 - d0).abs() * UNIT_M;
                if ch > worst.0 {
                    let names: Vec<String> = (0..4).filter(|&j| p.weights[i][j] > 0.0).map(|j| format!("{}={:.2}(slot {})", self.ch.skel.names[p.slot_bone[p.bone_slots[i][j] as usize]], p.weights[i][j], p.bone_slots[i][j])).collect();
                    worst = (ch, format!("{} vertex {i}: {}", p.name, names.join(", ")));
                }
            }
        }
        worst
    }

    /// Where the bind pose holds a sword (grip and sword frame, local), and the bind bones there.
    pub fn bind_hold(&self, eye: V3, basis: Q) -> ((V3, Q), Vec<Mat4>) {
        let u = UNIT_M;
        let place = Mat4::from_translation(Vec3::new(eye.x, eye.y, eye.z) / u) * Mat4::from_quat(Quat::from_xyzw(basis.x, basis.y, basis.z, basis.w)) * Mat4::from_translation(-self.cam);
        let w = place * self.bind[self.hand] * self.weapon_in_hand;
        let r = Quat::from_mat3(&rot(&w)) * Quat::from_rotation_x(-core::f32::consts::FRAC_PI_2);
        let t = w.w_axis.truncate() * u;
        // The rest pose with the hand closed on the grip.
        let mut held: Vec<Mat4> = Vec::with_capacity(self.local.len());
        for (i, l) in self.local.iter().enumerate() {
            held.push(match self.ch.skel.parent[i] { Some(p) => held[p] * *l, None => *l });
        }
        ((kiln_core::m::v3(t.x, t.y, t.z), Q::new(r.x, r.y, r.z, r.w)), held.iter().map(|m| place * *m).collect())
    }

    /// Bone transforms (local physics frame, game units) for an eye and view basis, with the right
    /// hand holding a sword whose grip is at `grip` with frame `q` (local frame, metres). Also how
    /// far the hand falls short of the grip (m) when it's out of reach.
    pub fn pose(&self, eye: V3, basis: Q, grip: V3, q: Q) -> (Vec<Mat4>, f32) {
        let u = UNIT_M;
        let quat = |q: Q| Quat::from_xyzw(q.x, q.y, q.z, q.w);
        // Skeleton space -> local frame: the first-person camera bone sits on the eye, turned with the view.
        let place = Mat4::from_translation(Vec3::new(eye.x, eye.y, eye.z) / u) * Mat4::from_quat(quat(basis)) * Mat4::from_translation(-self.cam);
        let weapon = Mat4::from_translation(Vec3::new(grip.x, grip.y, grip.z) / u) * Mat4::from_quat(quat(q)) * Mat4::from_rotation_x(core::f32::consts::FRAC_PI_2);
        let want_hand = place.inverse() * weapon * self.weapon_in_hand.inverse();
        let b = &self.bind;
        let (s, e0, h0) = (b[self.up].w_axis.truncate(), b[self.fore].w_axis.truncate(), b[self.hand].w_axis.truncate());
        let (l1, l2) = ((e0 - s).length(), (h0 - e0).length());
        let t = want_hand.w_axis.truncate();
        let d = t - s;
        let want = d.length().max(1e-3);
        let reach = want.min((l1 + l2) * 0.999).max((l1 - l2).abs() + 1e-3);
        let dir = d / want;
        // The elbow keeps the bend it has at bind, carried round with the arm: the shortest turn
        // from the bind shoulder-to-hand line to the new one, applied to the bind elbow's offset.
        // (A fixed "down and out" hint twisted the arm even at bind.) Raised past where that turn
        // is well defined, it eases toward down-and-out, where a sword arm carries its elbow.
        let dir0 = (h0 - s).normalize();
        let off0 = (e0 - s) - dir0 * dir0.dot(e0 - s);
        let carried = Quat::from_rotation_arc(dir0, dir) * off0.normalize_or(Vec3::NEG_Z);
        let lean = (1.0 - dir0.dot(dir)).clamp(0.0, 1.0);
        let pole = carried.lerp(Vec3::new(0.6, -0.3, -1.0).normalize(), lean * lean);
        let p = (pole - dir * dir.dot(pole)).normalize_or(Vec3::NEG_Z);
        let a = (l1 * l1 - l2 * l2 + reach * reach) / (2.0 * reach);
        let h = (l1 * l1 - a * a).max(0.0).sqrt();
        let elbow = s + dir * a + p * h;
        let wrist = s + dir * reach;
        let n0 = (e0 - s).cross(h0 - e0);
        let n = (elbow - s).cross(wrist - elbow);
        let r_up = frame(elbow - s, n) * frame(e0 - s, n0).transpose();
        let r_fore = frame(wrist - elbow, n) * frame(h0 - e0, n0).transpose();
        let hand_rot = rot(&want_hand);
        let mut world: Vec<Mat4> = Vec::with_capacity(b.len());
        for i in 0..b.len() {
            let m = if i == self.up {
                Mat4::from_mat3(r_up * rot(&b[i])).with_translation(s)
            } else if i == self.fore {
                Mat4::from_mat3(r_fore * rot(&b[i])).with_translation(elbow)
            } else if i == self.hand {
                Mat4::from_mat3(hand_rot).with_translation(wrist)
            } else {
                match self.ch.skel.parent[i] {
                    Some(par) => world[par] * self.local[i],
                    None => self.local[i],
                }
            };
            world.push(m);
        }
        // Spread the wrist's twist along the forearm so the skin doesn't wring at the wrist.
        let fore_m = world[self.fore];
        let axis = (wrist - elbow).normalize_or(Vec3::Y);
        let rel = Quat::from_mat3(&(rot(&fore_m).transpose() * hand_rot)) * Quat::from_mat3(&(rot(&b[self.fore]).transpose() * rot(&b[self.hand]))).inverse();
        let local_axis = rot(&fore_m).transpose() * axis;
        let (ra, rw) = (Vec3::new(rel.x, rel.y, rel.z), rel.w);
        let proj = local_axis * ra.dot(local_axis);
        let twist = Quat::from_xyzw(proj.x, proj.y, proj.z, rw).normalize();
        let (tw_axis, tw_angle) = twist.to_axis_angle();
        for &(i, share) in &self.fore_twist {
            let r = Mat3::from_axis_angle(tw_axis, tw_angle * share);
            let base = world[self.fore] * self.local[i];
            world[i] = Mat4::from_mat3(rot(&world[self.fore]) * r * rot(&self.local[i])).with_translation(base.w_axis.truncate());
        }
        // Children of the twist bones (none carry skin of their own in the stock skeleton) and
        // everything else already follow their parents.
        let miss = (want - reach) * u;
        (world.into_iter().map(|m| place * m).collect(), miss.max(0.0))
    }
}

trait WithTranslation {
    fn with_translation(self, t: Vec3) -> Mat4;
}
impl WithTranslation for Mat4 {
    fn with_translation(mut self, t: Vec3) -> Mat4 {
        self.w_axis = t.extend(1.0);
        self
    }
}

use super::{pos, HandPose, PlayerBody};
use crate::{body::Skeleton, combat_motion::palm_normal, to_local};
use glam::{Mat4, Vec3};
use kiln_core::{m::{Q, V3}, magic::Input};
use kiln_formats::UNIT_M;

pub(super) struct Hands {
    pub pose: [HandPose; 2],
    pub aim: [V3; 2],
    fingers: [[usize; 2]; 2],
    paired: Vec<(usize, usize, Mat4, bool)>,
}

impl Hands {
    pub(super) fn new(nif: &Skeleton, bind: &[Mat4], spine: usize, clavicle: usize) -> Result<Self, String> {
        let fingers = |s| -> Result<[usize; 2], String> {
            let find = |n| {
                let name = format!("NPC {s} Finger{n}0 [{s}F{n}0]");
                nif.find(&name).ok_or_else(|| format!("missing palm joint {name}"))
            };
            Ok([find(1)?, find(4)?])
        };
        let reflect = Mat4::from_scale(Vec3::new(-1., 1., 1.));
        let mut upper = vec![false; bind.len()];
        let mut right = upper.clone();
        let mut paired = Vec::new();
        for (i, name) in nif.names.iter().enumerate() {
            upper[i] = i == spine || nif.parent[i].is_some_and(|p| upper[p]);
            right[i] = i == clavicle || nif.parent[i].is_some_and(|p| right[p]);
            if !upper[i] { continue; }
            let pair = if name.starts_with("NPC L ") {
                name.replacen("NPC L ", "NPC R ", 1).replace("[L", "[R")
            } else if name.starts_with("NPC R ") {
                name.replacen("NPC R ", "NPC L ", 1).replace("[R", "[L")
            } else { name.clone() };
            let Some(source) = nif.find(&pair) else { continue };
            // Matching bones can have different bind axes. Reflect the posed
            // displacement from bind, retaining the destination bone's own basis.
            let mut axes = bind[source].inverse() * reflect * bind[i];
            axes.w_axis = Vec3::ZERO.extend(1.);
            paired.push((i, source, axes, right[i]));
        }
        Ok(Self { pose: [HandPose::Empty, HandPose::Sword], aim: [V3::Y; 2],
                  fingers: [fingers('L')?, fingers('R')?], paired })
    }

    pub(super) fn left_sword(&self) -> bool { self.pose[0] == HandPose::Sword }

    pub(super) fn sword_frame(&self, feet: Vec3, yaw: f32, origin: Vec3, grip: V3, q: Q) -> (V3, Q) {
        if !self.left_sword() { return (grip, q); }
        let base = to_local(origin, feet);
        let turn = Q::axis_angle(V3::Z, yaw);
        let mut point = turn.conj().rotate(grip - base);
        point.x = -point.x;
        let q = turn.conj() * q;
        (base + turn.rotate(point), turn * Q::new(q.x, -q.y, -q.z, q.w))
    }

    pub(super) fn place(&self, world: &mut [Mat4]) {
        if !self.left_sword() && self.pose[1] != HandPose::Empty { return; }
        let source = world.to_vec();
        let reflection = Mat4::from_scale(Vec3::new(-1., 1., 1.));
        for &(dest, from, axes, right) in &self.paired {
            if self.left_sword() || right {
                world[dest] = reflection * source[from] * axes;
            }
        }
    }
}

impl PlayerBody {
    /// Set the two independent fixed-tick commands. Aim is a unit vector in world Z-up.
    pub fn set_hands(&mut self, hands: [HandPose; 2], aim: [V3; 2]) {
        self.hands.pose = hands;
        self.hands.aim = aim;
    }

    pub fn spell_clips_loaded(&self) -> bool {
        self.authored.as_ref().is_some_and(|state| state.clips.hands.is_some())
    }

    /// Read the fully posed hands, in the same local metre frame as the missile sweep.
    pub fn hand_inputs(&self, pose: &[Mat4], feet: Vec3, yaw: f32, origin: Vec3) -> [Input; 2] {
        let turn = Q::axis_angle(V3::Z, yaw);
        let base = to_local(origin, feet);
        let vector = |v: Vec3| turn.rotate(V3::from_arr(v.to_array()));
        [0, 1].map(|side| {
            let arm = self.arms[side];
            let wrist = pos(pose[arm.end]);
            let [index, little] = self.hands.fingers[side].map(|i| pos(pose[i]) - wrist);
            let normal = palm_normal(side, index, little);
            // Halfway from the wrist crease to the knuckles, on the skin above the bones.
            let palm = (wrist + 0.25 * (index + little)) * UNIT_M + 0.018 * normal;
            Input { held: false, shoulder: base + vector(pos(pose[arm.root]) * UNIT_M),
                    palm: base + vector(palm), aim: vector(normal) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::{m::v3, swing::{guard, Swing}};

    #[test]
    fn installed_palms_follow_independent_aim_and_one_physical_sword_on_either_side() {
        let Some(data) = crate::world::find_data_dir(None) else { return };
        let session = crate::world::SkyrimFiles::open(&data).unwrap();
        let archives = &session.assets;
        let mut player = PlayerBody::load(&archives).unwrap();
        assert!(player.spell_clips_loaded());
        let feet = Vec3::new(1840., 29., -783.);
        let origin = feet - Vec3::new(8., -1., 5.);
        let eye = to_local(origin, feet) + V3::Z * crate::EYE;
        let yaw = 1.2;
        let turn = Q::axis_angle(V3::Z, yaw);
        let aim = [v3(-0.21, 0.95, 0.19), v3(0.25, 0.95, -0.12)]
            .map(|v| turn.rotate(v.norm_or(V3::Y)));
        let swing = Swing::new();
        let sample = |p: &mut PlayerBody, hands| {
            p.set_hands(hands, aim);
            let (g, q) = p.motion_target(feet, origin, eye, turn, &swing, guard(), guard(), 0.);
            p.advance_arm(feet, yaw, origin, g, q, crate::DT);
            let (pose, _) = p.pose(feet, yaw, origin, g, q, 1.);
            let inputs = p.hand_inputs(&pose, feet, yaw, origin);
            (inputs, g)
        };
        let (both, _) = sample(&mut player, [HandPose::SpellRelease(0.); 2]);
        for side in [0, 1] {
            let reach = (both[side].palm - both[side].shoulder).len();
            assert!((0.35..0.95).contains(&reach), "side {side}: {reach:.3} m");
            assert!(both[side].aim.dot(aim[side]) > 0.999);
            let mut hands = [HandPose::SpellRelease(0.); 2];
            hands[1-side] = HandPose::Sword;
            let (mixed, sword) = sample(&mut player, hands);
            assert!(mixed[side].aim.dot(aim[side]) > 0.999);
            assert!((mixed[1-side].palm - sword).len() < 0.09);
            assert!((mixed[side].palm - sword).len() > 0.20);
        }
        let (charge, _) = sample(&mut player, [HandPose::SpellCharge(1.); 2]);
        for side in [0, 1] {
            assert!((both[side].palm - charge[side].palm).len() > 0.06);
            let charged = turn.conj().rotate(charge[side].palm-eye);
            assert!(charged.y > 0.25 && charged.x.abs() < charged.y && charged.z.abs() < 0.7 * charged.y);
        }
        let mut last: Option<[V3; 2]> = None;
        for tick in 0..130 {
            let hand = match tick {
                0..=20 | 113.. => HandPose::SpellIdle,
                21..=62 => HandPose::SpellCharge(((tick-20) as f32 / 30.).min(1.)),
                _ => HandPose::SpellRelease((tick-63) as f32 / 50.),
            };
            player.set_hands([hand; 2], aim);
            let dt = if tick == 0 { 0. } else { crate::DT };
            let (g,q) = player.motion_target(feet, origin, eye, turn, &swing, guard(), guard(), dt);
            let (bones, _) = player.pose(feet, yaw, origin, g, q, 1.);
            let now = player.hand_inputs(&bones, feet, yaw, origin).map(|h| h.palm);
            if let Some(previous) = last {
                let step = [0,1].map(|i| (now[i] - previous[i]).len());
                assert!(step.into_iter().all(|s| s < 0.15), "tick {tick}, {hand:?}: palm step {step:?}");
                let (bones, _) = player.pose(feet, yaw, origin, g, q, 0.5);
                let mid = player.hand_inputs(&bones, feet, yaw, origin);
                for i in 0..2 {
                    let drift = (mid[i].palm - (now[i] + previous[i]) * 0.5).len();
                    assert!(drift < 0.015, "interpolated palm {i}, tick {tick}: {drift:.3} m");
                }
            }
            last = Some(now);
        }
    }
}

//! Local poses from the installed clip supply the free-space sword and the character pose.
//! Terrain owns foot placement. The physics body owns the final grip after contact.
use super::{pos, Character, Limb, PlayerBody};
use crate::{combat_motion::CombatMotion, sword, to_local};
use glam::{Mat4, Quat, Vec3};
use kiln_core::{
    m::{Q, V3},
    swing::{Pose, Swing},
};
use kiln_formats::{bsa::Archives, UNIT_M};

pub(super) struct AuthoredBody {
    pub(super) clips: CombatMotion,
    previous: Vec<Mat4>,
    current: Vec<Mat4>,
    prev_weight: f32,
    pelvis_drop: f32,
    /// How fast the hips are lowering or rising (game units per second).
    pelvis_rate: f32,
    pub(super) weight: f32,
    grip_bones: Vec<usize>,
}

impl AuthoredBody {
    pub(super) fn load(
        archives: &Archives,
        body: &Character,
        fitted_socket: Mat4,
    ) -> Result<Self, String> {
        let clips = CombatMotion::load(archives, &body.skel, fitted_socket)?;
        let grip_bones = body
            .skel
            .names
            .iter()
            .enumerate()
            .filter(|(_, n)| n.starts_with("NPC R Finger") || n.eq_ignore_ascii_case("WEAPON"))
            .map(|(i, _)| i)
            .collect();
        Ok(Self {
            clips,
            previous: body.skel.bind_local.clone(),
            current: body.skel.bind_local.clone(),
            prev_weight: 0.0,
            pelvis_drop: 0.0,
            pelvis_rate: 0.0,
            weight: 0.0,
            grip_bones,
        })
    }
}

fn interpolate(a: Mat4, b: Mat4, t: f32) -> Mat4 {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let (sa, qa, pa) = a.to_scale_rotation_translation();
    let (sb, qb, pb) = b.to_scale_rotation_translation();
    Mat4::from_scale_rotation_translation(sa.lerp(sb, t), qa.slerp(qb, t), pa.lerp(pb, t))
}

fn rotated_at(original: Mat4, point: Vec3, rotation: Quat) -> Mat4 {
    Mat4::from_rotation_translation(rotation, point - rotation * point) * original
}

fn core_quat(q: Quat) -> Q {
    Q::new(q.x, q.y, q.z, q.w)
}

impl PlayerBody {
    /// Advance the animation once per fixed tick. Store these very same bone samples for
    /// rendering. Two cameras or two draws of an interpolation frame never advance the clip.
    pub fn motion_target(
        &mut self,
        feet: Vec3,
        origin: Vec3,
        eye: V3,
        basis: Q,
        swing: &Swing,
        commanded: Pose,
        carried: Pose,
        dt: f32,
    ) -> (V3, Q) {
        let fallback = sword::place(eye, basis, carried);
        if dt == 0.0 { self.elbow = None; }
        let yaw = super::heading(basis);
        let Some(state) = &mut self.authored else {
            return self.hands.sword_frame(feet, yaw, origin, fallback.0, fallback.1);
        };
        if dt == 0.0 {
            state.clips.reset();
        }
        std::mem::swap(&mut state.previous, &mut state.current);
        state.prev_weight = state.weight;
        let mut sample = std::mem::take(&mut state.current);
        state.weight = state.clips.sample(swing, dt, &mut sample).clamp(0.0, 1.0);
        for &i in &state.grip_bones {
            sample[i] = self.local[i];
        }
        let pitch = basis.rotate(V3::Y).z.clamp(-1.0, 1.0).asin();
        let weight = state.weight;
        let (point, overhead) = state.clips.aim_weights();
        let feet_q = Q::axis_angle(V3::Z, yaw);
        if let Some(arms) = &mut state.clips.hands {
            let aims = self.hands.aim.map(|a| Vec3::from(feet_q.conj().rotate(a).arr()));
            arms.advance(self.hands.pose, aims, dt, &self.ch.skel);
        }
        // The free hand, sternum, sword shoulder and wrist rise together. Raising the
        // blade independently of its elbow folds the forearm into the cuirass when
        // the gaze gets steep. Let the camera continue past the torso's useful pitch.
        let torso_pitch = 0.50 * (pitch / 0.50).tanh();
        // A capsule can climb a whole stair in one tick. The eye eases over it;
        // let the upper body travel with the eye and the leg solve take up the step.
        let step = kiln_core::player::STEP;
        let eye_lift = (eye.z - to_local(origin, feet).z - crate::EYE).clamp(-step,step);
        sample[0] = Mat4::from_translation(Vec3::Z * (eye_lift / UNIT_M)) * sample[0];
        let mut world = self.ch.skel.world(&sample);
        let spine = world[self.spine];
        self.apply(
            &mut sample,
            &mut world,
            &[(
                self.spine,
                rotated_at(spine, pos(spine), Quat::from_rotation_x(torso_pitch)),
            )],
        );
        if overhead > 0.0 {
            let arm = self.arms[1];
            let shoulder = world[arm.root];
            let raise = overhead * (pitch - torso_pitch).clamp(-0.12, 0.6);
            let raised = rotated_at(shoulder, pos(shoulder), Quat::from_rotation_x(raise));
            self.apply(&mut sample, &mut world, &[(arm.root, raised)]);
        }
        if point > 0.0 {
            let lens = self.aim_eye(feet, origin, eye, yaw, pitch, feet_q, &world);
            self.aim_stab(&mut sample, &mut world, lens, pitch, point, swing.tune.thrust_reach);
        }
        // A sharp change between two compressed source frames can throw the elbow
        // 16 cm in one simulation tick. Distribute just that peak over the following
        // samples, keeping the shoulder, elbow, wrist and weapon on the same timeline.
        let state = self.authored.as_ref().unwrap();
        if dt > 0.0 && weight >= 1.0 && state.prev_weight >= 1.0 {
            let previous = self.ch.skel.world(&state.previous);
            let elbow = self.arms[1].mid;
            // Compare the arm in torso space. Root displacement already accounts for
            // stairs and the smoothed eye, and must not be filtered a second time.
            let previous_arm = pos(previous[elbow]) - pos(previous[self.spine]);
            let next_arm = pos(world[elbow]) - pos(world[self.spine]);
            let travel = previous_arm.distance(next_arm) * UNIT_M;
            let allowed = (7.4 - 1.0 * point) * dt;
            if travel > allowed {
                for (pose, &prior) in sample.iter_mut().zip(&state.previous).skip(1) {
                    *pose = interpolate(prior, *pose, allowed / travel);
                }
                world = self.ch.skel.world(&sample);
            }
        }
        // Blend entire parent-local poses before reading the socket. Interpolating the
        // sword position on a straight line independently would cut across the curved
        // path of the shoulder and elbow during a handoff to the overhead or jab.
        if weight < 1.0 {
            let tracked = self.elbow.map(|(_, current)| current);
            let (procedural, _) =
                self.bones(feet, yaw, origin, fallback.0, fallback.1, 1.0, tracked);
            for (i, local) in sample.iter_mut().enumerate() {
                let parent = self.ch.skel.parent[i].map_or(Mat4::IDENTITY, |p| procedural[p]);
                *local = interpolate(parent.inverse() * procedural[i], *local, weight);
            }
            world = self.ch.skel.world(&sample);
        }
        let ankles = self.ankles(feet, yaw, 1.0);
        // Keep the clip's pelvis height if the feet can reach their ground targets.
        // Applying the raw foot offset to the entire rig would undo its eye placement.
        // A planted boot must reach its ground (`hard`). The hips settle toward what every boot
        // needs, a swinging boot at the spot it will plant, through a critically damped spring,
        // so they are already low when it lands. Taking each tick's need as it came lowered the
        // whole rig in one step as a trailing boot planted: hips, chest, hands and the held sword
        // jumped every stride.
        let landing = self.landing_ankles(feet, yaw);
        let (mut hard, mut want) = (0.0_f32, 0.0_f32);
        for (i, leg) in self.legs.iter().enumerate() {
            let [hip, knee, foot] = [leg.root, leg.mid, leg.end].map(|i| pos(world[i]));
            let span = (hip.distance(knee) + knee.distance(foot)) * 0.999;
            let need = |ankle: Vec3| ankle.z + (span * span - (hip - ankle).truncate().length_squared()).max(0.0).sqrt() - hip.z;
            let now = need(ankles[i]);
            if self.gait.stance[i] || dt == 0.0 {
                hard = hard.min(now);
                want = want.min(now);
            } else {
                // A landing spot out of the leg's reach (a turn, a long stride) asks for no deeper
                // crouch than `hips.landing_crouch`: the hips only prepare, the plant decides.
                // A little lower than the landing needs, so a boot that plants a touch deeper
                // than predicted still finds the hips already there.
                let margin = self.hips.landing_margin;
                want = want.min(now.min((need(landing[i]) - margin / UNIT_M).max(-self.hips.landing_crouch / UNIT_M)));
            }
        }
        let state = self.authored.as_mut().unwrap();
        if dt > 0.0 {
            let omega = self.hips.spring;
            let e = (-omega * dt).exp();
            let d = state.pelvis_drop - want;
            let t = (state.pelvis_rate + omega * d) * dt;
            state.pelvis_rate = (state.pelvis_rate - omega * t) * e;
            state.pelvis_drop = want + (d + t) * e;
            if state.pelvis_drop > hard {
                // The spring is behind a planted boot: it reaches the ground regardless. The
                // spring keeps its own speed (no faster), so it doesn't overshoot afterwards.
                state.pelvis_rate = state.pelvis_rate.min(0.0);
                state.pelvis_drop = hard;
                self.hips.clamps += 1;
            }
        } else {
            (state.pelvis_drop, state.pelvis_rate) = (hard, 0.0);
        }
        let height = state.pelvis_drop.min(0.0);
        if height < 0.0 {
            sample[0] = Mat4::from_translation(Vec3::Z * height) * sample[0];
            world = self.ch.skel.world(&sample);
        }
        for (leg, ankle) in self.legs.into_iter().zip(ankles) {
            let mut sole = self.bind[leg.end];
            sole.w_axis = ankle.extend(1.0);
            self.align_limb(&mut sample, &mut world, leg, sole, false, None);
        }
        if self.gait.flight_weight > 0.0 {
            self.authored.as_ref().unwrap().clips.pose_flight_legs(&mut sample, self.gait.flight_weight);
            world = self.ch.skel.world(&sample);
        }
        if point > 0.0 && swing.striking() {
            // A large change in the sampled elbow may have been spread over several
            // ticks. Keep the smoothed pose aimed from the final grounded camera.
            let lens = self.aim_eye(feet, origin, eye, yaw, pitch, feet_q, &world);
            let aim = Self::stab_pitch(pitch);
            self.point_arm_at_sight(&mut sample, &mut world, lens, Vec3::new(0.0, aim.cos(), aim.sin()), point);
        }
        let socket = world[self.weapon];
        let grip = V3::from_arr((pos(socket) * UNIT_M).to_array());
        let q = socket.to_scale_rotation_translation().1
            * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let native = (
            to_local(origin, feet) + feet_q.rotate(grip),
            feet_q * core_quat(q),
        );
        // The sprint carry is a small additive translation/rotation only on idle.
        let base = sword::place(eye, basis, commanded);
        let carried_native = (
            native.0 + (fallback.0 - base.0) * weight,
            Q::ID.slerp(fallback.1 * base.1.conj(), weight) * native.1,
        );
        let state = self.authored.as_mut().unwrap();
        state.current = sample;
        if dt == 0.0 {
            state.previous.clone_from(&state.current);
            state.prev_weight = state.weight;
        }
        let (grip, q) = if weight == 0.0 { fallback } else { carried_native };
        self.hands.sword_frame(feet, yaw, origin, grip, q)
    }

    fn aim_eye(&self, feet: Vec3, origin: Vec3, eye: V3, yaw: f32, pitch: f32, turn: Q, pose: &[Mat4]) -> Vec3 {
        let camera = origin + Vec3::new(eye.x, eye.z, -eye.y);
        let camera = self.clear_collar(super::first_eye(camera, yaw, pitch), yaw, pose, feet, yaw);
        Vec3::from(turn.conj().rotate(to_local(feet, camera)).arr())
    }

    fn stab_pitch(pitch: f32) -> f32 {
        let excess = (pitch.abs() - 0.70).max(0.0);
        pitch.signum() * (pitch.abs().min(0.70) + 0.30 * (excess / 0.30).tanh())
    }

    /// Keep the source's extension and retraction along the sightline. The installed
    /// view rig holds the grip far out to the right of an equipped, full-size body.
    fn aim_stab(&self, sample: &mut [Mat4], world: &mut [Mat4], lens: Vec3, pitch: f32, weight: f32, reach: f32) {
        let aim_pitch = Self::stab_pitch(pitch);
        let sight = Vec3::new(0.0, aim_pitch.cos(), aim_pitch.sin());
        let length = sword::SwordTune::default().blade_to;
        self.point_arm_at_sight(sample, world, lens, sight, weight);
        let socket = world[self.weapon];
        let grip = pos(socket) * UNIT_M;
        let axis = socket.y_axis.truncate().normalize();
        let tip = grip + axis * length;
        let depth = (tip - lens).dot(sight);
        let extension = ((depth - 0.85) / 0.42).clamp(0.0, 1.0);
        // As the point moves forward, bring the hilt in behind it. Pivot about the
        // point so this correction cannot pull the strike off its line.
        let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(axis, sight), 0.57 * extension * weight);
        let axis = turn * axis;
        let depth_adjust = reach - kiln_core::swing::SwingTune::default().thrust_reach;
        let grip = tip - axis * length + sight * (weight * extension * depth_adjust);
        let mut target = Mat4::from_quat(turn) * socket;
        target.w_axis = (grip / UNIT_M).extend(1.0);
        let (wrist, swivel) = self.fit_stab_arm(world, target, axis, sight, lens, weight);
        self.align_limb(sample, world, self.arms[1], wrist, false, Some((swivel, 1.0)));
    }

    /// The clip supplies the hilt and point. Roll about the blade and swivel about the
    /// shoulder-to-wrist line are still free. Solve those two angles together: rolling
    /// the fitted glove also moves its wrist, which changes the circle its elbow can reach.
    fn fit_stab_arm(
        &self,
        world: &[Mat4],
        socket: Mat4,
        blade: Vec3,
        sight: Vec3,
        lens: Vec3,
        weight: f32,
    ) -> (Mat4, Quat) {
        use std::f32::consts::PI;

        let arm = self.arms[1];
        let inverse_socket = self.local[self.weapon].inverse();
        let previous = self.ch.skel.world(&self.authored.as_ref().unwrap().previous);
        let old_upper = (pos(previous[arm.mid]) - pos(previous[arm.root])) * UNIT_M;
        let old_direction = old_upper.normalize();
        let old_blade = previous[self.weapon].y_axis.truncate().normalize();
        let old_edge = Quat::from_rotation_arc(old_blade, blade)
            * previous[self.weapon].x_axis.truncate().normalize();

        let [shoulder, source_elbow, source_wrist] =
            [arm.root, arm.mid, arm.end].map(|joint| pos(world[joint]) * UNIT_M);
        let upper_length = shoulder.distance(source_elbow);
        let lower_length = source_elbow.distance(source_wrist);
        let source_axis = (source_wrist - shoulder).normalize();
        let outside = Vec3::new(0.70, -0.15, -0.70).normalize();
        let screen_out = (Vec3::X - Vec3::X.cross(sight) * 0.62).normalize();

        // Carry the sleeve toward the lower-right edge of the view as it approaches
        // the eye. The 7.2 cm margin accounts for the armor around the upper arm.
        let screen_overlap = |point: Vec3| {
            let offset = point - lens;
            let depth = offset.dot(sight);
            (0.072 + 0.83 * depth - offset.dot(screen_out)).max(0.0)
                * ((0.52 - depth) / 0.15).clamp(0.0, 1.0)
        };

        // The grid covers a full turn at extension and shrinks smoothly to the source
        // orientation as the stroke blends out. It runs once per tick for pointed strikes.
        let range = 1.0 - (1.0 - weight).powi(2);
        let mut best_cost = f32::INFINITY;
        let mut best = (world[arm.end], Quat::IDENTITY);
        for roll_index in -16..=16 {
            let roll = roll_index as f32 * PI / 16.0 * range;
            let rolled = rotated_at(socket, pos(socket), Quat::from_axis_angle(blade, roll));
            let edge = rolled.x_axis.truncate().normalize();
            let edge_change = (1.0 - edge.dot(old_edge)).max(0.0);
            let wrist = rolled * inverse_socket;
            let end = pos(wrist) * UNIT_M;
            let reach_axis = (end - shoulder).normalize_or(sight);
            let span = shoulder.distance(end).clamp(
                (upper_length - lower_length).abs() + 0.0001,
                upper_length + lower_length - 0.0001,
            );
            let along = (upper_length * upper_length + span * span - lower_length * lower_length)
                / (2.0 * span);
            let center = shoulder + reach_axis * along;
            let radius = (upper_length * upper_length - along * along).max(0.0).sqrt();
            let reach_error = (shoulder.distance(end) - span).abs();
            let palm = wrist.transform_vector3(self.palm_axis).normalize();
            let outside_pole = (outside - reach_axis * reach_axis.dot(outside))
                .normalize_or(reach_axis.any_orthonormal_vector());
            let upper = Quat::from_rotation_arc(source_axis, reach_axis) * (source_elbow - shoulder);
            let source_pole = (upper - reach_axis * reach_axis.dot(upper)).normalize_or(outside_pole);

            for swivel_index in -20..=20 {
                let swivel = swivel_index as f32 * PI / 20.0 * range;
                let pole = Quat::from_axis_angle(reach_axis, swivel) * source_pole;
                let elbow = center + radius * pole;
                let bend = palm.dot((end - elbow).normalize());
                let wrist_error = (0.42 - bend).max(0.0);
                let upper = elbow - shoulder;
                let step = upper.distance(old_upper);
                let overlap = screen_overlap(elbow) + 0.55 * screen_overlap(shoulder.lerp(elbow, 0.67));

                // Distances are metres. Favor a palm within 65 degrees of the forearm,
                // a clear sightline, and a reachable wrist. Penalizing elbow steps over
                // 9 cm and sudden edge turns prevents swapping IK branches between ticks.
                let cost = 100.0 * wrist_error * wrist_error
                    + 60.0 * weight * overlap * overlap
                    + 140.0 * reach_error * reach_error
                    + 10.0 * step * step + 300.0 * (step - 0.09).max(0.0).powi(2)
                    + 0.5 * edge_change + 5.0 * (edge_change - 0.1).max(0.0).powi(2)
                    + 0.9 * (1.0 - weight) * (1.0 - pole.dot(source_pole))
                    + 0.04 * (1.0 - pole.dot(outside_pole))
                    + 0.09 * roll * roll + 0.02 * (1.0 - upper.normalize().dot(old_direction));
                if cost < best_cost {
                    best_cost = cost;
                    let frame = glam::Mat3::from_cols(reach_axis, pole, reach_axis.cross(pole));
                    best = (wrist, Quat::from_mat3(&frame).normalize());
                }
            }
        }
        best
    }

    /// Rotate the source arm about its shoulder until the tip reaches the camera ray
    /// at its current radius. This preserves the wrist angle and the authored extension.
    fn point_arm_at_sight(&self, sample: &mut [Mat4], world: &mut [Mat4], lens: Vec3, sight: Vec3, weight: f32) {
        let arm = self.arms[1];
        let length = sword::SwordTune::default().blade_to;
        let shoulder = world[arm.root];
        let pivot = pos(shoulder) * UNIT_M;
        let socket = world[self.weapon];
        let axis = socket.y_axis.truncate().normalize();
        let tip = pos(socket) * UNIT_M + axis * length;
        let offset = tip - pivot;
        let center = pivot - lens;
        let along = center.dot(sight);
        let r2 = offset.length_squared() - (center - along * sight).length_squared();
        let on_ray = lens + sight * (along + r2.max(0.0).sqrt());
        let turn = Quat::from_rotation_arc(offset.normalize(), (on_ray - pivot).normalize_or(sight));
        let aimed = rotated_at(shoulder, pos(shoulder), Quat::IDENTITY.slerp(turn, weight));
        self.apply(sample, world, &[(arm.root, aimed)]);
    }

    pub(super) fn sampled_cut_matches(&self, free: &[Mat4], rest_elbow: Vec3) -> bool {
        let Some(state) = &self.authored else {
            return false;
        };
        let expected = self.ch.skel.world(&state.current);
        let arm = self.arms[1];
        let landmarks = [arm.root, arm.mid, self.arms[0].end, self.weapon];
        state.weight > 0.99
            && (pos(expected[arm.mid]) * UNIT_M - rest_elbow).length() > 0.06
            && landmarks
                .iter()
                .all(|&i| pos(free[i]).distance(pos(expected[i])) * UNIT_M < 0.002)
    }

    /// Place a two-link limb starting with its animated knee or elbow. Rotate each
    /// authored segment only as far as needed to meet the physical endpoint.
    fn align_limb(
        &self,
        local: &mut [Mat4],
        world: &mut [Mat4],
        limb: Limb,
        target: Mat4,
        share_twist: bool,
        swivel: Option<(Quat, f32)>,
    ) {
        let [a, b, c] = [limb.root, limb.mid, limb.end].map(|i| pos(world[i]));
        let upper = b - a;
        let lower = c - b;
        let (l1, l2) = (upper.length(), lower.length());
        let point = pos(target);
        let direction = (point - a).normalize_or((c - a).normalize_or(Vec3::Y));
        let distance = a
            .distance(point)
            .clamp((l1 - l2).abs() + 0.0001, (l1 + l2) - 0.0001);
        let end = a + direction * distance;
        let along = (distance * distance + l1 * l1 - l2 * l2) / (2.0 * distance);
        let source_dir = (c - a).normalize_or(direction);
        let hint = Quat::from_rotation_arc(source_dir, direction) * upper;
        let authored_pole = (hint - direction * direction.dot(hint))
            .normalize_or(direction.any_orthonormal_vector());
        let pole = if share_twist {
            // A stopped sword can turn the wrist away from the free stroke. Swivel
            // the elbow around the reach line to keep the forearm entering the heel
            // of the palm at the angle the clip actually authored for this frame.
            let turn = target.to_scale_rotation_translation().1
                * world[limb.end].to_scale_rotation_translation().1.conjugate();
            let forearm = turn * lower;
            (direction * direction.dot(forearm) - forearm).normalize_or(authored_pole)
        } else { authored_pole };
        let pole = if let Some((tracked, amount)) = swivel {
            let old = Quat::from_rotation_arc(tracked * Vec3::X, direction) * (tracked * Vec3::Y);
            let angle = direction.dot(pole.cross(old)).atan2(pole.dot(old));
            Quat::from_axis_angle(direction, angle * amount) * pole
        } else { pole };
        let mid = a + direction * along + pole * (l1 * l1 - along * along).max(0.0).sqrt();
        let upper_q = Quat::from_rotation_arc(upper.normalize(), (mid - a).normalize());
        let mut lower_q = Quat::from_rotation_arc(lower.normalize(), (end - mid).normalize());
        if share_twist {
            let axis = (end - mid).normalize();
            let hand_at = lower_q * world[limb.end].to_scale_rotation_translation().1;
            let delta = target.to_scale_rotation_translation().1 * hand_at.conjugate();
            let delta = if delta.w < 0.0 { -delta } else { delta };
            lower_q = Quat::from_axis_angle(
                axis,
                Vec3::new(delta.x, delta.y, delta.z)
                    .dot(axis)
                    .atan2(delta.w),
            ) * lower_q;
        }
        let upper_m = rotated_at(world[limb.root], a, upper_q);
        let mut lower_m = Mat4::from_quat(lower_q) * world[limb.mid];
        lower_m.w_axis = mid.extend(1.);
        let mut end_m = target;
        end_m.w_axis = end.extend(1.);
        self.apply(
            local,
            world,
            &[(limb.root, upper_m), (limb.mid, lower_m), (limb.end, end_m)],
        );
    }

    pub(super) fn authored_bones(
        &self,
        feet: Vec3,
        yaw: f32,
        origin: Vec3,
        grip: V3,
        q: Q,
        alpha: f32,
        tracked: Option<Quat>,
    ) -> Option<(Vec<Mat4>, f32)> {
        let state = self.authored.as_ref()?;
        let w = state.prev_weight + (state.weight - state.prev_weight) * alpha;
        if w <= 0.0 {
            return None;
        }
        let mut local: Vec<_> = state
            .previous
            .iter()
            .zip(&state.current)
            .map(|(&a, &b)| interpolate(a, b, alpha))
            .collect();
        let mut world = self.ch.skel.world(&local);
        let rel = grip - to_local(origin, feet);
        let socket = Mat4::from_rotation_z(-yaw) * sword::mesh_model(Mat4::IDENTITY, rel, q);
        let wrist = socket * self.local[self.weapon].inverse();
        let arm = self.arms[1];
        let (a, b, c) = (
            pos(world[arm.root]),
            pos(world[arm.mid]),
            pos(world[arm.end]),
        );
        let turn = wrist.to_scale_rotation_translation().1 * world[arm.end].to_scale_rotation_translation().1.conjugate();
        let to_elbow = pos(wrist) - turn * (c-b) - a;
        let d = pos(wrist) - a;
        let reach = (d.length() - a.distance(b) - b.distance(c)).max(0.0);
        let extension = (to_elbow.length() - a.distance(b)).clamp(0.0, 0.105 / UNIT_M);
        let advance = if reach > extension {
            d.normalize_or_zero() * reach.min(0.105 / UNIT_M)
        } else { to_elbow.normalize_or_zero() * extension };
        if advance.length_squared() > 0.000001 {
            let clavicle = Mat4::from_translation(advance) * world[self.clavicle];
            self.apply(&mut local, &mut world, &[(self.clavicle, clavicle)]);
        }
        let mismatch = (pos(wrist).distance(c)*UNIT_M).max(0.22*turn.angle_between(Quat::IDENTITY));
        let amt = ((mismatch-0.025)/0.08).clamp(0.0,1.0);
        self.align_limb(&mut local, &mut world, arm, wrist, true, tracked.map(|q| (q,amt*amt*(3.0-2.0*amt))));
        let miss = pos(socket).distance(pos(world[self.weapon])) * UNIT_M;
        Some((world, miss))
    }
}

/// Walk an equipped, animated character up to a collision triangle, press the blade
/// against it, and withdraw. Also compare the free render pose with the sampled bones.
pub(super) fn check_contact(
    player: &mut PlayerBody,
    blade: &sword::Sword,
    rd: &mut crate::ragdoll::Ragdoll,
    terrain: &crate::Collision,
    feet: Vec3,
    tune: &crate::tuning::Tuning,
) -> bool {
    use kiln_core::{m::v3, physics::StaticWorld, swing::guard};
    struct Wall(f32);
    impl StaticWorld for Wall {
        fn triangles(&self, _: V3, _: V3, out: &mut Vec<[V3; 3]>) {
            let a = v3(-32.0, self.0, -8.0);
            let b = v3(32.0, self.0, -8.0);
            let c = v3(32.0, self.0, 8.0);
            let d = v3(-32.0, self.0, 8.0);
            out.extend([[a, b, c], [a, c, d]]);
        }
    }
    if player.authored.is_none() {
        return false;
    }
    let basis = sword::view_basis(0.0, 0.0);
    let swing = Swing::new();
    let at = feet + Vec3::X * 5.0; // away from the standing actor
    let eye = to_local(rd.origin, at + Vec3::Y * crate::EYE);
    player.tick(terrain, at, 0.0, true, crate::DT);
    let initial = player.motion_target(at, rd.origin, eye, basis, &swing, guard(), guard(), 0.0);
    blade.teleport(rd, initial);
    let tip = |grip: V3, q: Q| grip + q.rotate(V3::Z * tune.sword.blade_to);
    let wall = Wall(tip(initial.0, initial.1).y + 0.14);
    let mut touched = 0;
    let mut deflection = 0.0_f32;
    let mut native_error = 0.0_f32;
    let mut wrist_error = 0.0_f32;
    let mut last_gap = 0.0_f32;
    let mut deepest = 0.0_f32;
    for k in 0..170 {
        let push = 0.27
            * ((k as f32 - 8.0) / 32.0).clamp(0.0, 1.0)
            * ((110.0 - k as f32) / 36.0).clamp(0.0, 1.0);
        let feet = at - Vec3::Z * push;
        player.tick(terrain, feet, 0.0, true, crate::DT);
        let target = player.motion_target(
            feet,
            rd.origin,
            eye + V3::Y * push,
            basis,
            &swing,
            guard(),
            guard(),
            crate::DT,
        );
        blade.set_force(
            rd,
            &tune.sword,
            sword::Sword::force_for(&swing, &tune.combat),
        );
        blade.drive_pose(rd, &swing, target, crate::DT);
        rd.phys.step(crate::DT, &wall);
        let (g, q) = blade.pose(rd, 1.0);
        let (pose, miss) = player.pose(feet, 0.0, rd.origin, g, q, 1.0);
        wrist_error = wrist_error.max(miss);
        let wanted = tip(target.0, target.1);
        let actual = tip(g, q);
        last_gap = (wanted - actual).len();
        deepest = deepest.max(actual.y + tune.sword.radius - wall.0);
        if rd.phys.in_contact(blade.body) {
            touched += 1;
            deflection = deflection.max(wanted.y - actual.y);
        }
        if k < 6 {
            // A free hilt must preserve the authored elbow, off hand and shoulder.
            let ideal = player
                .ch
                .skel
                .world(&player.authored.as_ref().unwrap().current);
            let (free, _) = player.pose(feet, 0.0, rd.origin, target.0, target.1, 1.0);
            for joint in [
                player.arms[1].mid,
                player.arms[0].end,
                player.spine,
                player.weapon,
            ] {
                native_error =
                    native_error.max(pos(free[joint]).distance(pos(ideal[joint])) * UNIT_M);
            }
            native_error = native_error
                .max((pos(pose[player.weapon]) - pos(free[player.weapon])).length() * UNIT_M);
        }
    }
    let ok = touched >= 8
        && deflection > 0.04
        && deepest < 0.010
        && wrist_error < 0.005
        && native_error < 0.009
        && last_gap < 0.020;
    println!("{} authored free pose and physical wall response: {:.1} mm free rig error, {touched} contact ticks, {:.0} mm blade yield, {:.1} mm penetration, {:.1} mm hand separation, {:.1} mm after withdrawing",if ok {"PASS"} else {"FAIL"},native_error*1000.,deflection*1000.,deepest*1000.,wrist_error*1000.,last_gap*1000.);
    ok
}

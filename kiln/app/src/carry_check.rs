//! Character-relative grip tracking while sprinting, turning, entering an action and contacting a wall.
use crate::{body::Prop, player_body::PlayerBody, ragdoll::Ragdoll, sword::{mesh_model, place, view_basis, Carry, CombatTune, Sword, SwordTune}};
use kiln_core::{m::*, player::Ground, physics::{Empty, StaticWorld}, swing::{guard, CutSide, Footwork, Pose, SlashGesture, Swing}};

struct Measurement {
    entry: f32,
    grip: f32,
    tip: f32,
    rest: f32,
    valid: bool,
}

pub(super) fn mesh_tip(mesh: &Prop) -> V3 {
    // Measure the visible sword's own terminal vertex through the same transform used to draw
    // it. A capsule endpoint alone cannot catch disagreement between the mesh and simulation.
    let vertex = mesh.parts.iter().flat_map(|p| &p.0).map(|v| glam::Vec3::from(v.pos))
        .max_by(|a,b| a.y.total_cmp(&b.y)).expect("sword mesh has vertices");
    let transform = mesh_model(glam::Mat4::from_scale(glam::Vec3::splat(kiln_formats::UNIT_M)), V3::ZERO, Q::ID);
    V3::from_arr(transform.transform_point3(vertex).to_array())
}

pub fn run(fresh: impl Fn() -> Ragdoll, mesh: &Prop, player: &mut PlayerBody, ground: &impl Ground) -> bool {
    let mesh_tip = mesh_tip(mesh);
    println!("     iron sword mesh tip {:.3} m from grip", mesh_tip.len());
    let mut pass = true;
    for trial in [Trial::Ready, Trial::Blocking, Trial::RaiseBlock, Trial::Thrust, Trial::SideCut, Trial::Overhead, Trial::OverheadAfterSide, Trial::OverheadAfterJab] {
        let changing = !matches!(trial, Trial::Ready | Trial::Blocking);
        let stationary = measure(&mut fresh(), 3.0, trial, 0.0, mesh_tip, None, ground);
        let routes = if changing { [(3.0, 60.0), (3.0, 180.0)] } else { [(3.0, 180.0), (120.0, 180.0)] };
        for (distance, turn) in routes {
            let m = measure(&mut fresh(), distance, trial, turn, mesh_tip, None, ground);
            // A fast physical swing has phase lag even standing still. Bound the additional
            // lag caused by player motion, while requiring a reachable grip and a quiet stop.
            let cut = matches!(trial, Trial::SideCut) || trial.overhead();
            let allowed_tip = if cut { 0.075 } else if changing { stationary.tip + 0.25 } else { 0.12 };
            let allowed_grip = if changing { (stationary.grip + 0.045).min(0.10) } else { 0.045 };
            let ok = m.valid && stationary.valid && (!cut || stationary.tip < 0.06) && m.entry < 0.035 && m.grip < allowed_grip && m.tip < allowed_tip && m.rest < 0.002;
            println!("{} sprint, turn {turn:.0} degrees, and stop {distance:.0} m from bandit ({trial:?}): grip at input {:.3} m, max grip {:.3} m, tip {:.3} m (standing {:.3}), resting tip motion {:.4} m/tick", if ok { "PASS" } else { "FAIL" }, m.entry, m.grip, m.tip, stationary.tip, m.rest);
            pass &= ok;
        }
    }
    // Exercise the equipped avatar through the same fixed-tick motion and transport as play.
    for trial in [Trial::Ready, Trial::RaiseBlock, Trial::SideCut] {
        let m = measure(&mut fresh(), 12.0, trial, 180.0, mesh_tip, Some(player), ground);
        let ok = m.valid && m.entry < 0.035 && m.grip < 0.10 && m.tip < 0.15 && m.rest < 0.008;
        println!("{} equipped player sprint, half-turn and stop ({trial:?}): entry error {:.3} m, grip {:.3} m, tip {:.3} m, resting tracking drift {:.4} m/tick", if ok { "PASS" } else { "FAIL" }, m.entry, m.grip, m.tip, m.rest);
        pass &= ok;
    }
    pass &= check_glance(&mut fresh()) & check_glancing_cut(&mut fresh(), mesh_tip) & check_wall(&mut fresh());
    let mut reaches = [0.0; 2];
    for attack in [AttackTrial::Jab, AttackTrial::Advance, AttackTrial::Overhead, AttackTrial::Down, AttackTrial::Forehand] {
        let point = matches!(attack, AttackTrial::Jab | AttackTrial::Advance);
        let (ok, reach) = check_scenery_cut(&mut fresh(), mesh_tip, attack, if point { 1.18 } else { 0.98 }, player, ground);
        pass &= ok;
        if point {
            // Against a near wall the blade may already be pressed against it in windup.
            pass &= check_scenery_cut(&mut fresh(), mesh_tip, attack, 0.98, player, ground).0;
        }
        match attack {
            AttackTrial::Jab => reaches[0] = reach,
            AttackTrial::Advance => reaches[1] = reach,
            _ => {}
        }
    }
    // Both trials share a stationary origin so stepping the camera cannot fake a longer extension.
    let extra = reaches[1] - reaches[0];
    let distinct = extra > 0.025;
    println!("{} advancing thrust extends {:.1} cm farther than the middle-button jab", if distinct {"PASS"} else {"FAIL"}, extra * 100.0);
    pass && distinct
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum AttackTrial { Forehand, Backhand, StepLeft, StepRight, Jab, Advance, AdvanceFlick(CutSide), Down, Overhead }

impl AttackTrial {
    pub(super) fn press(self, swing: &mut Swing, pose: Pose) {
        let flick = match self {
            Self::AdvanceFlick(side) => Some(side),
            Self::Down => Some(CutSide::Down),
            _ => None,
        };
        if let Some(direction) = flick {
            // The same mouse recognizer and press/release pair as the game window.
            let mut look = SlashGesture::default();
            let (dx, dy) = match direction {
                CutSide::Left => (-30.0, 4.0),
                CutSide::Right => (30.0, 4.0),
                CutSide::Down => (2.0, 30.0),
            };
            look.motion(100, dx, dy);
            swing.primary_with_flick(pose, Footwork::Advance, look.press(106, crate::tuning::Tuning::default().swing_dead_zone));
            swing.release_with_flick(look.release());
            return;
        }
        if self == Self::Jab {
            swing.thrust_press(pose);
            return;
        }
        let feet = match self {
            Self::StepLeft => Footwork::Left,
            Self::StepRight => Footwork::Right,
            Self::Advance => Footwork::Advance,
            _ => Footwork::Standing,
        };
        swing.primary_from(pose, feet);
        if self != Self::Overhead { swing.release_primary(); }
    }
}

#[derive(Clone, Copy, Debug)]
enum Trial {
    Ready, Blocking, RaiseBlock, Thrust, SideCut, Overhead, OverheadAfterSide, OverheadAfterJab,
}
impl Trial {
    fn overhead(self) -> bool { matches!(self, Trial::Overhead | Trial::OverheadAfterSide | Trial::OverheadAfterJab) }
}

/// Same acceleration, turn, and stop at two distances from the opponent. Empty space isolates
/// grip tracking from intentional deflection by scenery and characters.
fn measure(rd: &mut Ragdoll, distance: f32, trial: Trial, turn_degrees: f32, mesh_tip: V3, mut player: Option<&mut PlayerBody>, ground: &impl Ground) -> Measurement {
    use kiln_core::swing::{guard, Swing, Phase};
    let dt = 1.0 / 60.0;
    let tune = SwordTune::default();
    let mut eye = v3(distance, 0.0, 1.62);
    let origin = rd.origin;
    let feet = |eye: V3| origin + glam::Vec3::new(eye.x, eye.z - crate::EYE, -eye.y);
    let mut carry = Carry::default();
    let mut swing = Swing::new();
    swing.set_block(matches!(trial, Trial::Blocking), guard());
    let mut aim = kiln_core::swing::CutAim::default();
    let initial = if let Some(body) = player.as_deref_mut() {
        body.tick(ground, feet(eye), 0.0, true, dt);
        body.motion_target(feet(eye), origin, eye, Q::ID, &swing, guard(), guard(), 0.0)
    } else { place(eye, Q::ID, guard()) };
    let sw = Sword::attach(rd, initial, &tune);
    let mut last_pose = crate::sword::unplace(eye, Q::ID, initial.0, initial.1);
    let mut entry_error = 0.0;
    let mut yaw = 0.0;
    let mut speed = 0.0;
    let (mut grip_error, mut tip_error, mut rest_motion) = (0f32, 0f32, 0f32);
    let mut last_tip = None;
    let mut finite = true;
    let mut sprint_drop = 0.0f32;
    for i in 0..180 {
        let moving = turn_degrees != 0.0 && (15..120).contains(&i);
        speed += ((if moving { 9.45 } else { 0.0 }) - speed) * (10.0 * dt);
        if (60..78).contains(&i) { yaw += turn_degrees.to_radians() / 18.0; }
        let view = view_basis(yaw, 0.0);
        eye += view.rotate(V3::Y) * (speed * dt);
        if i == 1 {
            if matches!(trial, Trial::OverheadAfterSide) { swing.primary_press(last_pose); swing.release_primary(); }
            if matches!(trial, Trial::OverheadAfterJab) { swing.thrust_press(last_pose); }
        }
        if i == 63 {
            match trial {
                Trial::RaiseBlock => swing.set_block(true, last_pose),
                Trial::SideCut => { swing.primary_press(last_pose); swing.release_primary(); }
                Trial::Overhead | Trial::OverheadAfterSide | Trial::OverheadAfterJab => swing.primary_press(last_pose),
                Trial::Thrust => swing.thrust_press(last_pose),
                _ => {}
            }
        }
        if i == 95 && trial.overhead() { swing.release_primary(); }
        let posed = swing.tick(dt);
        let basis = aim.tick(&swing, view, dt);
        let pose = carry.pose(swing.phase == Phase::Guard, moving, speed, dt, posed, &tune);
        sprint_drop = sprint_drop.max(posed.grip.z - pose.grip.z);
        let heading = crate::player_body::heading(basis);
        let target = if let Some(body) = player.as_deref_mut() {
            body.tick(ground, feet(eye), heading, true, dt);
            body.motion_target(feet(eye), origin, eye, basis, &swing, posed, pose, dt)
        } else { place(eye, basis, pose) };
        last_pose = crate::sword::unplace(eye, basis, target.0, target.1);
        sw.set_force(rd, &tune, Sword::force_for(&swing, &CombatTune::default()));
        sw.drive_pose(rd, &swing, target, dt);
        rd.phys.step(dt, &Empty);
        let b = rd.phys.bodies[sw.body];
        let grip = sw.pose(rd, 1.0).0;
        let tip = grip + b.q.rotate(mesh_tip);
        if let Some(body) = player.as_deref_mut() {
            body.advance_arm(feet(eye), heading, origin, grip, b.q, dt);
        }
        finite &= grip.is_finite() && tip.is_finite();
        if i == 63 { entry_error = (grip - target.0).len(); }
        let measuring = if matches!(trial, Trial::OverheadAfterSide | Trial::OverheadAfterJab) { i >= 62 } else { i >= 15 };
        if measuring {
            grip_error = grip_error.max((grip - target.0).len());
            tip_error = tip_error.max((tip - (target.0 + target.1.rotate(mesh_tip))).len());
        }
        // The source idle breathes. Measure jitter relative to the moving target for that case.
        let resting = if player.is_some() { tip - (target.0 + target.1.rotate(mesh_tip)) } else { tip };
        if i > 150 {
            if let Some(prev) = last_tip { rest_motion = rest_motion.max((resting - prev).len()); }
        }
        last_tip = Some(resting);
    }
    let posture = if matches!(trial, Trial::Blocking) { sprint_drop == 0.0 && swing.block_active() } else { turn_degrees == 0.0 || sprint_drop > tune.sprint_drop * 0.9 };
    Measurement { entry: entry_error, grip: grip_error, tip: tip_error, rest: rest_motion, valid: finite && posture }
}

/// A carried weapon must yield against scenery and settle back into the hand after backing off.
fn check_wall(rd: &mut Ragdoll) -> bool {
    struct Wall;
    impl StaticWorld for Wall {
        fn triangles(&self, lo: V3, hi: V3, out: &mut Vec<[V3; 3]>) {
            if lo.y <= 0.0 && hi.y >= 0.0 {
                let (a,b,c,d) = (v3(5.0,0.0,-3.0), v3(15.0,0.0,-3.0), v3(15.0,0.0,6.0), v3(5.0,0.0,6.0));
                out.extend([[a,b,c],[a,c,d]]);
            }
        }
    }
    let dt = 1.0 / 60.0;
    let tune = SwordTune::default();
    let target = |y, yaw| place(v3(10.0, y, 1.62), view_basis(yaw, 0.0), kiln_core::swing::guard());
    let sw = Sword::attach(rd, target(-1.5, 0.0), &tune);
    sw.set_force(rd, &tune, CombatTune::default().guard_force);
    let swing = kiln_core::swing::Swing::new();
    let mut depth = 0f32;
    for i in 0..165 {
        let walk = ((i as f32 / 35.0).min(1.0) - ((i as f32 - 65.0) / 35.0).clamp(0.0, 1.0)) * 1.08;
        // While pressed against the surface, turn 75 degrees in one sixth of a second and return.
        let turn = (1.0 - (i as f32 - 51.0).abs() / 10.0).max(0.0) * 75f32.to_radians();
        sw.drive_pose(rd, &swing, target(-1.5 + walk, turn), dt);
        rd.phys.step(dt, &Wall);
        let b = rd.phys.bodies[sw.body];
        depth = depth.max(b.world_point(b.cap_a).y.max(b.world_point(b.cap_b).y) + b.radius);
    }
    let (g,q) = sw.pose(rd, 1.0);
    let rest = target(-1.5, 0.0);
    let tip_error = (g + q.rotate(V3::Z) * tune.blade_to - rest.0 - rest.1.rotate(V3::Z) * tune.blade_to).len();
    let pass = depth < 0.012 && tip_error < 0.025;
    println!("{} turning a held blade against a wall and backing away: penetration {depth:.3} m, final tip error {tip_error:.3} m", if pass { "PASS" } else { "FAIL" });
    pass
}


struct Surface { post: bool }
impl StaticWorld for Surface {
    fn triangles(&self, lo: V3, hi: V3, out: &mut Vec<[V3; 3]>) {
        let (left, right) = if self.post { (10.12, 10.34) } else { (6.0, 14.0) };
        let back = 0.20;
        if hi.x < left || lo.x > right || hi.y < 0.0 || lo.y > back { return; }
        let edges = [(left, 0.0), (right, 0.0), (right, back), (left, back)];
        for i in 0..4 {
            let ((x,y),(xx,yy)) = (edges[i],edges[(i+1)%4]);
            let (a,b,c,d) = (v3(x,y,-2.0),v3(xx,yy,-2.0),v3(xx,yy,4.0),v3(x,y,4.0));
            out.extend([[a,b,c],[a,c,d]]);
        }
    }
}

/// A low ledge grazes the last part of a descending forehand. Measure continuous contact
/// during the actual strike, and how far the visible blade keeps travelling along the ledge.
fn check_glancing_cut(rd: &mut Ragdoll, mesh_tip: V3) -> bool {
    struct Ledge;
    impl StaticWorld for Ledge {
        fn triangles(&self, lo: V3, hi: V3, out: &mut Vec<[V3; 3]>) {
            let z = 1.30;
            if lo.z > z || hi.z < z || hi.x < 8.0 || lo.x > 10.4 { return; }
            let (a,b,c,d) = (v3(8.0,0.0,z), v3(10.4,0.0,z), v3(10.4,2.0,z), v3(8.0,2.0,z));
            out.extend([[a,b,c],[a,c,d]]);
        }
    }
    let dt = 1.0 / 60.0;
    let (st, ct) = (SwordTune::default(), CombatTune::default());
    let eye = v3(10.0, 0.0, 1.62);
    let sword = Sword::attach(rd, place(eye, Q::ID, guard()), &st);
    // Run an identical blade ten metres to the right, clear of the ledge. Compare release
    // velocity and acceleration with the physical speed changes of that free forehand.
    let free_eye = eye + V3::X * 10.0;
    let free = Sword::attach(rd, place(free_eye, Q::ID, guard()), &st);
    let mut swing = Swing::new();
    let mut pose = guard();
    let (mut consecutive, mut longest, mut along, mut hard) = (0, 0, 0.0f32, 0);
    let mut start = None;
    let mut prev_tip = [eye,free_eye].map(|p| p + pose.grip + pose.q.rotate(mesh_tip));
    let mut prev_v = [V3::ZERO; 2];
    let (mut release_peak, mut free_peak) = ([0.0f32; 3], [0.0f32; 3]);
    let (mut touched, mut windows, mut steps_left) = (false, 0, 0);
    for k in 0..100 {
        if k == 20 { swing.primary_press(pose); swing.release_primary(); }
        pose = swing.tick(dt);
        sword.set_force(rd, &st, Sword::force_for(&swing, &ct));
        sword.drive_pose(rd, &swing, place(eye, Q::ID, pose), dt);
        free.set_force(rd, &st, Sword::force_for(&swing, &ct));
        free.drive_pose(rd, &swing, place(free_eye, Q::ID, pose), dt);
        rd.phys.step(dt, &Ledge);
        let (grip, q) = sword.pose(rd, 1.0);
        let hit = rd.phys.in_contact(sword.body);
        if touched && !hit && longest >= 3 {
            steps_left = 8;
            windows += 1;
        }
        touched = hit;
        for (i, weapon) in [&sword, &free].into_iter().enumerate() {
            let (g, rot) = weapon.pose(rd, 1.0);
            let tip = g + rot.rotate(mesh_tip);
            let velocity = (tip - prev_tip[i]) / dt;
            let values = [velocity.len(), rd.phys.bodies[weapon.body].w.len(), (velocity-prev_v[i]).len()/dt];
            let peak = if i == 1 { Some(&mut free_peak) } else if steps_left > 0 { Some(&mut release_peak) } else { None };
            if let Some(peak) = peak {
                for (m, v) in peak.iter_mut().zip(values) { *m = m.max(v); }
            }
            prev_tip[i] = tip;
            prev_v[i] = velocity;
        }
        steps_left = (steps_left - 1).max(0);
        if swing.striking() && hit {
            let tip = grip + q.rotate(mesh_tip);
            let planar_tip = v3(tip.x, tip.y, 0.0);
            along = along.max((planar_tip - *start.get_or_insert(planar_tip)).len());
            consecutive += 1;
            longest = longest.max(consecutive);
            if sword.scenery_impact(rd) {
                hard += 1;
                swing.hit_scenery(kiln_core::swing::Pose { grip: grip-eye, q });
            }
        } else {
            start = None;
            consecutive = 0;
        }
    }
    let smooth = windows > 0 && release_peak.iter().zip(free_peak).all(|(&r, f)| r < 1.2*f);
    let pass = longest >= 3 && along > 0.15 && hard == 0 && swing.guarding() && smooth;
    println!("{} glancing forehand across ledge: {longest} consecutive strike-contact ticks, blade slid {along:.3} m, {hard} interrupted strikes; {windows} natural releases, peak after release / free stroke {:.1}/{:.1} m/s, {:.1}/{:.1} rad/s, {:.0}/{:.0} m/s²", if pass {"PASS"} else {"FAIL"}, release_peak[0],free_peak[0],release_peak[1],free_peak[1],release_peak[2],free_peak[2]);
    pass
}

/// Strike scenery, withdraw and repeat in clear space. Measure the drawn tip and the
/// fitted socket after physics in both passes. The fresh stroke also exposes its free path.
fn check_scenery_cut(rd: &mut Ragdoll, mesh_tip: V3, attack: AttackTrial, distance: f32, player: &mut PlayerBody, ground: &impl Ground) -> (bool, f32) {
    let dt = 1.0/60.0;
    let post = attack == AttackTrial::Forehand;
    let (st, ct) = (SwordTune::default(), CombatTune::default());
    let mut eye = v3(10.0, -distance, 1.62);
    let origin = rd.origin;
    let feet_at = |eye: V3| origin + glam::Vec3::new(eye.x, eye.z - crate::EYE, -eye.y);
    let mut swing = Swing::new();
    player.tick(ground, feet_at(eye), 0.0, true, dt);
    let initial = player.motion_target(feet_at(eye), rd.origin, eye, Q::ID, &swing, guard(), guard(), 0.0);
    let sw = Sword::attach(rd, initial, &st);
    let mut pose = crate::sword::unplace(eye, Q::ID, initial.0, initial.1);
    let (mut impact, mut second, mut ended) = (false, false, false);
    let (mut penetrated, mut wall_speed, mut recovery_ticks) = (0f32, 0f32, None);
    let (mut hand_gap, mut highest, mut lowest) = (0.0f32, f32::NEG_INFINITY, f32::INFINITY);
    let (mut held_tip, mut held_drift, mut downstroke) = (None, 0.0f32, 0.0f32);
    let (mut reach, mut lateral, mut alignment) = (f32::NEG_INFINITY, 0.0, 0.0);
    let (mut touching_in_windup, mut contact_ticks, mut yield_distance) = (false, 0, 0.0f32);
    let mut last_tip = eye+pose.grip+pose.q.rotate(mesh_tip);
    for k in 0..235 {
        if k == 16 || k == 116 { attack.press(&mut swing, pose); }
        if attack == AttackTrial::Overhead && (k == 46 || k == 192) { swing.release_primary(); }
        if (72..96).contains(&k) { eye.y -= 0.025; }
        let command = swing.tick(dt);
        player.tick(ground, feet_at(eye), 0.0, true, dt);
        let target = player.motion_target(feet_at(eye), rd.origin, eye, Q::ID, &swing, command, command, dt);
        pose = crate::sword::unplace(eye, Q::ID, target.0, target.1);
        sw.set_force(rd, &st, Sword::force_for(&swing, &ct));
        sw.drive_pose(rd, &swing, target, dt);
        rd.phys.step(dt, &Surface { post });
        let (g,q) = sw.pose(rd, 1.0);
        player.advance_arm(feet_at(eye), 0.0, rd.origin, g, q, dt);
        hand_gap = hand_gap.max(player.pose(feet_at(eye), 0.0, rd.origin, g, q, 1.0).1);
        let tip = g + q.rotate(mesh_tip);
        // The second overhead holds past its full charge for another half second.
        if attack == AttackTrial::Overhead && (162..192).contains(&k) {
            held_drift = held_drift.max((tip - *held_tip.get_or_insert(tip)).len());
        }
        if k < 100 {
            let body = rd.phys.bodies[sw.body];
            if rd.phys.in_contact(sw.body) {
                touching_in_windup |= matches!(swing.phase, kiln_core::swing::Phase::Windup { .. });
                if swing.striking() {
                    contact_ticks += 1;
                    yield_distance = yield_distance.max((target.0 + target.1.rotate(mesh_tip) - tip).y);
                }
            }
            if post {
                let spine = body.world_point(body.cap_b) - body.world_point(body.cap_a);
                for n in 0..=64 {
                    let pt = body.world_point(body.cap_a) + spine * (n as f32 / 64.0);
                    let (dx,dy) = ((10.12-pt.x).max(pt.x-10.34), (-pt.y).max(pt.y-0.20));
                    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
                    let separation = outside + dx.max(dy).min(0.0);
                    penetrated = penetrated.max(body.radius - separation);
                }
            } else {
                penetrated = penetrated.max(body.world_point(body.cap_b).y.max(body.world_point(body.cap_a).y) + body.radius);
            }
            if sw.scenery_impact(rd) && swing.striking() {
                impact = true;
                swing.hit_scenery(kiln_core::swing::Pose { grip: g-eye, q });
            }
        } else if swing.striking() {
            second = true;
            ended |= sw.scenery_impact(rd);
            let from_eye = tip - eye;
            highest = highest.max(from_eye.z);
            lowest = lowest.min(from_eye.z);
            downstroke = downstroke.max(highest - from_eye.z);
            if from_eye.y > reach {
                reach = from_eye.y;
                lateral = from_eye.x;
                alignment = q.rotate(V3::Z).y;
            }
        }
        if (72..116).contains(&k) {
            wall_speed = wall_speed.max((tip - last_tip).len()/dt);
            let gap = (tip - target.0 - target.1.rotate(mesh_tip)).len();
            if k >= 96 && recovery_ticks.is_none() && !rd.phys.in_contact(sw.body) && gap < 0.03 {
                recovery_ticks = Some(k-96);
            }
        }
        last_tip = tip;
    }
    let path = match attack {
        AttackTrial::Jab | AttackTrial::Advance => alignment > 20.0f32.to_radians().cos() && lateral.abs() < 0.17,
        AttackTrial::Down => highest > 0.08 && lowest < -0.12 && downstroke > 0.45,
        AttackTrial::Overhead => highest > 0.15 && lowest < -0.25 && downstroke > 0.65 && held_drift < 0.04,
        _ => true,
    };
    // An already-braced point cannot generate the inbound speed of a fresh impact.
    // It must physically yield throughout extension and release just like the impact trial.
    let braced = matches!(attack, AttackTrial::Jab | AttackTrial::Advance) && distance < 1.0
        && touching_in_windup && contact_ticks >= 3 && yield_distance > 0.05;
    let free = second && !ended && !rd.phys.in_contact(sw.body) && swing.phase == kiln_core::swing::Phase::Guard;
    let ok = (impact || braced) && free && recovery_ticks.is_some() && penetrated < 0.012 && wall_speed < 6.0 && hand_gap < 0.015 && path;
    println!("{} {attack:?} against {} at {distance:.2} m: hard impact {impact}, wound up against surface {touching_in_windup}, {contact_ticks} contact ticks during strike, yield {yield_distance:.3} m, penetration {penetrated:.3} m, retreat speed {wall_speed:.2} m/s, hand separation {hand_gap:.3} m, recovered {recovery_ticks:?} ticks after withdrawal, next stroke free and back at guard {free}, forward reach {reach:.2} m, lateral {lateral:.2} m, blade {:.0} deg from forward at extension, tip heights [{lowest:.2}, {highest:.2}] m", if ok {"PASS"} else {"FAIL"}, if post {"post"} else {"wall"}, alignment.clamp(-1.0, 1.0).acos().to_degrees());
    if held_tip.is_some() { println!("     physical tip moved {held_drift:.3} m during half a second at full charge, descended {downstroke:.2} m on release"); }
    (ok, reach)
}

/// Sustain light pressure, slide off the side of a narrow post, and continue moving.
fn check_glance(rd: &mut Ragdoll) -> bool {
    let dt = 1.0 / 60.0;
    let tune = SwordTune::default();
    let swing = Swing::new();
    let target = |k: usize| {
        let t = k as f32;
        let close = (t / 40.0).min(1.0);
        let slide = ((t - 65.0) / 35.0).clamp(0.0, 1.0);
        place(v3(10.07 + 0.85 * slide, -1.06 + 0.31 * close, 1.62), Q::ID, guard())
    };
    let sword = Sword::attach(rd, target(0), &tune);
    sword.set_force(rd, &tune, CombatTune::default().guard_force);
    let (mut touching, mut released_by, mut hard_impacts) = (0, None, 0);
    let (mut max_jump, mut gap) = (0.0f32, 0.0f32);
    let mut last_tip = None;
    for i in 0..150 {
        let goal = target(i);
        sword.drive_pose(rd, &swing, goal, dt);
        rd.phys.step(dt, &Surface { post: true });
        let hit = rd.phys.in_contact(sword.body);
        touching += hit as usize;
        hard_impacts += sword.scenery_impact(rd) as usize;
        let body = rd.phys.bodies[sword.body];
        let tip = body.world_point(body.cap_b);
        if let Some(prev) = last_tip { max_jump = max_jump.max((tip-prev).len()); }
        gap = (tip-goal.0-goal.1.rotate(V3::Z)*tune.blade_to).len();
        if i >= 100 && !hit && gap < 0.03 { released_by.get_or_insert(i-100); }
        last_tip = Some(tip);
    }
    let ok = touching >= 5 && released_by.is_some() && hard_impacts == 0 && max_jump < 0.12 && gap < 0.025;
    println!("{} held blade brushes along post: {touching} contact ticks, {hard_impacts} hard impacts, largest tip step {max_jump:.3} m, regained grip {:?} ticks after clearing", if ok {"PASS"} else {"FAIL"}, released_by);
    ok
}

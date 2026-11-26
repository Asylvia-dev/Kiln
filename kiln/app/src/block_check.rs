//! A repeatable incoming strike for the frontal guard, using the game's sword joint and
//! capsule contacts. The bandit stays at rest throughout the trials.
use crate::{collision::Collision, ragdoll::{Ragdoll, Stance}, sword, to_local, DT, EYE};
use glam::Vec3;
use kiln_core::{m::{v3, Q, V3}, physics::Body, swing::{guard, Swing}};

pub fn run(
    fresh: impl Fn() -> Ragdoll, ground: &Collision, stance: &Stance, feet: Vec3, yaw: f32,
    avatar: &mut crate::player_body::PlayerBody,
    mut observe: impl FnMut(&crate::player_body::PlayerBody, &Ragdoll, &sword::Sword, Option<(V3, Q)>, bool),
) -> bool {
    let attack_frame = sword::view_basis(yaw, 0.0);
    let st = sword::SwordTune::default();
    let ct = sword::CombatTune::default();
    let mut all_pass = true;
    // Aim at the player's upper chest in the original attack frame (metres from the eye).
    // Both angled strikes cross the sternum from the opposite shoulder. The raised sword
    // must also protect nearby points throughout the held guard animation.
    for (label, release, turned, sideways, chest_x, chest_z, ready_frame, expect_block) in [
        ("raised", false, false, 0.0, 0.0, -0.28, 54, true),
        ("released", true, false, 0.0, 0.0, -0.28, 54, false),
        ("facing away", false, true, 0.0, 0.0, -0.28, 54, false),
        ("raised, upper chest", false, false, 0.0, -0.04, -0.26, 36, true),
        ("raised, lower chest line", false, false, 0.0, 0.04, -0.29, 80, true),
        ("raised, from left", false, false, 0.27, 0.045, -0.27, 124, true),
        ("raised, from right", false, false, -0.17, -0.045, -0.28, 188, true),
        ("raised, below blade", false, false, 0.0, 0.0, -0.64, 226, false),
    ] {
        let mut r = fresh();
        let eye = to_local(r.origin, feet + Vec3::Y * EYE);
        let view = sword::view_basis(yaw + if turned { std::f32::consts::PI } else { 0.0 }, 0.0);
        let facing = crate::player_body::heading(view);
        let mut swing = Swing::new();
        avatar.tick(ground, feet, facing, true, DT);
        let hand = avatar.motion_target(feet, r.origin, eye, view, &swing, guard(), guard(), 0.0);
        let weapon = sword::Sword::attach(&mut r, hand, &st);
        let mut pose = sword::unplace(eye, view, hand.0, hand.1);
        let tick = |r: &mut Ragdoll, swing: &mut Swing, avatar: &mut crate::player_body::PlayerBody| {
            let p = swing.tick(DT);
            weapon.set_force(r, &st, sword::Sword::force_for(swing, &ct));
            let target = avatar.motion_target(feet, r.origin, eye, view, swing, p, p, DT);
            weapon.drive_pose(r, swing, target, DT);
            r.assist(stance, DT);
            r.step(DT, ground);
            let (g, q) = weapon.pose(r, 1.0);
            avatar.advance_arm(feet, facing, r.origin, g, q, DT);
            sword::unplace(eye, view, g, q)
        };
        let save_frames = label == "raised";
        for frame in 0..ready_frame {
            if frame == 4 { swing.set_block(true, pose); }
            if frame == 26 && release { swing.set_block(false, pose); }
            pose = tick(&mut r, &mut swing, avatar);
            if save_frames { observe(avatar, &r, &weapon, None, [3, 7, 18].contains(&frame)); }
        }
        let raised = swing.block_active();

        // A fixed chest records whether the incoming blade got through. Its shape and
        // the incoming trajectory are independent of which way the player faces.
        let mut chest = Body::fixed(eye - V3::Z * 0.45);
        chest.cap_a = -V3::Z * 0.2;
        chest.cap_b = V3::Z * 0.3;
        chest.radius = 0.21;
        let torso = r.add_body(chest, "practice torso");
        let (mut incoming, midpoint) = Body::capsule(st.mass, V3::Z * st.blade_from, V3::Z * st.blade_to, st.radius);
        let travel = attack_frame.rotate(v3(sideways, -1.0, 0.0)).norm_or(-V3::Y);
        let right = V3::Z.cross(travel).norm_or(V3::X);
        incoming.q = Q::from_cols(right, travel.cross(right), travel);
        incoming.q_prev = incoming.q;
        // Launch the tip one metre forward. Its free flight under the solver's gravity
        // would carry it to this chest point whether the guard is up, down or turned away.
        let velocity = travel * 5.5;
        let flight = 1.0 / -velocity.dot(attack_frame.rotate(V3::Y));
        let aim = eye + attack_frame.rotate(v3(chest_x, 0.0, chest_z));
        let start_tip = aim - velocity * flight - r.phys.gravity * (0.5 * flight * flight);
        incoming.x = start_tip - incoming.q.rotate(incoming.cap_b);
        incoming.x_prev = incoming.x;
        incoming.v = velocity;
        let blade = r.add_body(incoming, "practice blade");
        let first = r.phys.self_pairs.len();
        r.phys.self_pairs.extend([(blade, weapon.body, 0.0), (blade, torso, 0.0)]);
        let (mut on_sword, mut on_chest) = (0.0, 0.0);
        let mut recorded_impact = false;
        for frame in 0..27 {
            tick(&mut r, &mut swing, avatar);
            let blade_impulse = r.phys.pair_impulse[first].len();
            on_sword += blade_impulse;
            on_chest += r.phys.pair_impulse[first + 1].len();
            let impact = !recorded_impact && blade_impulse > 0.02;
            if save_frames {
                let b = r.phys.bodies[blade];
                observe(avatar, &r, &weapon, Some((b.world_point(-midpoint), b.q)), frame == 0 || impact || frame == 17);
            }
            recorded_impact |= impact;
        }
        let pass = raised != release && if expect_block { on_sword > 0.2 && on_chest < 0.02 } else { on_chest > 0.2 };
        println!("{} incoming strike, guard {label}: sword contact {on_sword:.2} N·s, torso contact {on_chest:.2} N·s", if pass { "PASS" } else { "FAIL" });
        all_pass &= pass;
    }
    all_pass
}

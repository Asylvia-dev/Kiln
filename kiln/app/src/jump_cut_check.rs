//! Exercise descending attacks and their landing follow-ups on a real jump in Riverwood.
use crate::{
    body::{Character, Prop}, film_scene, player_body::{self, PlayerBody}, ragdoll,
    sword::{self, CombatTune, Sword, SwordTune}, to_local, world::WorldData,
    Body, Camera, Collision, DT, FLAG_JUMP,
};
use glam::Vec3;
use kiln_core::{m::V3, physics::StaticWorld, player::Ground, swing::{guard, CutAim, Dir, Footwork, Phase, Swing}};

#[derive(Clone, Copy, PartialEq)]
enum Timing { Takeoff, Rising, Apex, Late, LateReturn, DuringCut, BeforeLanding, AfterLanding }

impl Timing {
    fn linked(self) -> bool { matches!(self, Self::LateReturn | Self::DuringCut | Self::BeforeLanding | Self::AfterLanding) }
}

#[derive(Clone, Copy, PartialEq)]
enum Site { Bandit, Clear, Road, Fence }

pub fn run(
    fresh: impl Fn() -> ragdoll::Ragdoll, forward: V3, ground: &Collision, ch: &Character,
    avatar: &mut PlayerBody, film: Option<(&WorldData, &Prop, &str)>,
) -> bool {
    let mut pass = true;
    for (site, timing) in [
        (Site::Bandit, Timing::Apex), (Site::Clear, Timing::Apex), (Site::Clear, Timing::Late),
        (Site::Clear, Timing::BeforeLanding), (Site::Clear, Timing::AfterLanding),
        (Site::Bandit, Timing::BeforeLanding), (Site::Bandit, Timing::AfterLanding),
        (Site::Bandit, Timing::DuringCut), (Site::Fence, Timing::DuringCut),
        (Site::Clear, Timing::Takeoff), (Site::Clear, Timing::Rising), (Site::Road, Timing::Rising), (Site::Bandit, Timing::Rising),
        (Site::Clear, Timing::LateReturn),
    ] {
        let mut rd = fresh();
        let chest = rd.names.iter().position(|n| n.contains("Spine2")).unwrap();
        let (x, z, yaw) = if site == Site::Fence {
            // Riverwood's woven fence beside the road, with room on the near side to land and withdraw.
            (329.955, 661.394, 0.1435)
        } else if site == Site::Road {
            (332.0, 665.0, 240.0_f32.to_radians())
        } else {
            let distance = if site == Site::Bandit { 1.12 } else { 3.0 };
            let from = rd.phys.bodies[chest].x + forward * distance;
            (rd.origin.x + from.x, rd.origin.z - from.y, forward.x.atan2(-forward.y))
        };
        let floor = ground.floor(x, rd.origin.y + 0.5, z);
        let mut jumper = Body::at(ground, x, floor, z);
        let pitch = -0.43;
        let view = sword::view_basis(yaw, pitch);
        let (mut swing, mut aim) = (Swing::new(), CutAim::default());
        let (st, ct) = (SwordTune::default(), CombatTune::default());
        let stance = ragdoll::Stance::default();
        let mut input_pose = guard();
        let spawn = jumper.feet(1.0);
        for _ in 0..60 { avatar.tick(ground, spawn, yaw, true, DT); }
        let mut target = avatar.motion_target(spawn, rd.origin, to_local(rd.origin, jumper.eye(1.0)), view, &swing, input_pose, input_pose, 0.0);
        let blade = Sword::attach(&mut rd, target, &st);

        let mut press = None;
        let mut first_strike = None;
        let mut starts = 0;
        let mut next_press = None;
        let mut next_strike = None;
        let mut release = None;
        let mut idle_between = false;
        let mut rebound_ticks = 0;
        let mut return_travel = V3::ZERO;
        let mut return_start = None;
        let mut previous_tip: Option<V3> = None;
        let mut gather_path = 0.0;
        let mut gather_step = 0.0_f32;
        let mut landed = None;
        let mut apex = None;
        let mut takeoff_feet = spawn;
        let mut landing_travel = Vec3::ZERO;
        let mut hit = None;
        let mut scenery_hit = None;
        let mut contact_impulse = 0.0_f32;
        let mut lowest = f32::INFINITY;
        let mut highest = f32::NEG_INFINITY;
        let mut sweep = 0.0_f32;
        let mut high_grip = f32::NEG_INFINITY;
        let mut hand_drop = 0.0_f32;
        let mut first_axis = None;
        let mut blade_arc = 0.0_f32;
        let mut height = 0.0_f32;
        let mut hand_error = 0.0_f32;
        let mut penetration = 0.0_f32;
        let mut eye_error = 0.0_f32;
        let mut sole_error = 0.0_f32;
        let mut frames = Vec::new();
        let mut track = Vec::new();

        // Input is an event between fixed updates, just as in the window. Choose
        // from the current body state, then let gravity and combat advance together.
        for k in -30..110 {
            let grounded = jumper.cur.on_ground > 0.5;
            let forward_key = i32::from(site == Site::Road && k <= 45);
            let falling = !grounded && jumper.cur.vy <= 0.0;
            let open = match timing {
                Timing::Takeoff => k == 0, // Space and click arrive before the same physics update.
                Timing::Rising => k == 6 && !grounded && jumper.cur.vy > 0.0,
                Timing::Late | Timing::LateReturn => falling && jumper.cur.y - floor < 0.15,
                _ => falling,
            };
            if press.is_none() && open {
                let footwork = Footwork::at_press(0, forward_key, grounded);
                swing.primary_from(input_pose, footwork);
                press = Some(k);
                let tapped = timing.linked() || matches!(timing, Timing::Takeoff | Timing::Rising);
                release = Some(if tapped { k + 4 } else { k });
            }
            // Buffer early enough to catch the first stroke in flight, across touchdown, or just after it.
            let ready_to_link = match timing {
                Timing::BeforeLanding => jumper.cur.on_ground < 0.5 && jumper.cur.vy < 0.0
                    && jumper.cur.y - floor < 0.25,
                Timing::AfterLanding => landed.is_some(),
                Timing::DuringCut | Timing::LateReturn => first_strike.is_some_and(|(start, _)| k == start + 2),
                _ => false,
            };
            if first_strike.is_some() && next_press.is_none() && ready_to_link {
                let feet = Footwork::at_press(0, forward_key, grounded);
                swing.primary_from(input_pose, feet);
                next_press = Some(k);
                release = Some(k + 4);
            }
            if release == Some(k) { swing.release_primary(); }
            if k == 0 { takeoff_feet = jumper.feet(1.0); }
            jumper.tick(ground, 0.0, forward_key as f32, yaw, if k == 0 { FLAG_JUMP } else { 0 });
            let feet = jumper.feet(1.0);
            let eye = to_local(rd.origin, jumper.eye(1.0));
            let grounded = jumper.cur.on_ground > 0.5;
            let rising = !grounded && jumper.cur.vy > 0.0;
            if !grounded && !rising { apex.get_or_insert(k); }
            height = height.max(feet.y - floor);
            if !grounded {
                eye_error = eye_error.max((jumper.eye(1.0).y - feet.y - crate::EYE).abs());
            }
            if press.is_some() && grounded && landed.is_none() {
                landed = Some(k);
                landing_travel = feet - takeoff_feet;
            }
            let takeoff = k == 0 && jumper.prev.on_ground > 0.5 && !grounded;
            let command = swing.tick_with_jump(DT, takeoff.then_some(input_pose), rising);
            let basis = aim.tick(&swing, view, DT);
            let heading = player_body::heading(basis);
            avatar.tick(ground, feet, heading, grounded, DT);
            target = avatar.motion_target(feet, rd.origin, eye, basis, &swing, command, command, DT);
            input_pose = sword::unplace(eye, basis, target.0, target.1);
            blade.set_force(&mut rd, &st, Sword::force_for(&swing, &ct));
            blade.drive_pose(&mut rd, &swing, target, DT);
            rd.assist(&stance, DT);
            rd.step(DT, ground);
            let (grip, rotation) = blade.pose(&rd, 1.0);
            let tip = grip + rotation.rotate(V3::Z * st.blade_to);
            let view_tip = basis.conj().rotate(tip - eye);
            if starts == 1 && (!swing.striking() || swing.started.is_some()) {
                // Measure every step from the end of the jump cut to release of the
                // return. Its endpoints alone can hide a full loop behind the wrist.
                if let Some(last) = previous_tip {
                    let step = (view_tip - last).len();
                    gather_path += step;
                    gather_step = gather_step.max(step);
                }
            }
            previous_tip = Some(view_tip);
            if let Some(start) = swing.started {
                if starts == 0 { first_strike = Some((k, start)); }
                if starts == 1 { next_strike = Some((k, start)); }
                starts += 1;
            }
            if starts == 1 {
                idle_between |= swing.phase == Phase::Guard;
                rebound_ticks += i32::from(swing.phase == Phase::Rebound);
            }
            if starts == 2 && swing.striking() {
                return_travel = view_tip - *return_start.get_or_insert(view_tip);
            }
            if starts == 1 && swing.striking() {
                // Eye-relative travel rejects a horizontal swing carried down by gravity.
                let relative_height = tip.z - eye.z;
                highest = highest.max(relative_height);
                sweep = sweep.max(highest - relative_height);
                high_grip = high_grip.max(grip.z - eye.z);
                hand_drop = hand_drop.max(high_grip - (grip.z - eye.z));
                let axis = basis.conj().rotate(rotation.rotate(V3::Z));
                let start = *first_axis.get_or_insert(axis);
                blade_arc = blade_arc.max(start.dot(axis).clamp(-1.0, 1.0).acos().to_degrees());
            }
            if let Some((part, impulse, at)) = blade.contact(&rd) {
                contact_impulse += impulse.len();
                if swing.striking() && impulse.len() > ct.impact_min {
                    if starts == 1 { hit.get_or_insert((k, part)); }
                    swing.impact(sword::unplace(eye, basis, grip, rotation));
                    rd.soften(impulse.len() / ct.flinch_reference);
                    Sword::react(&mut rd, part, at, impulse, eye, &ct);
                }
            }
            if swing.striking() && blade.scenery_impact(&rd) {
                if starts == 1 { scenery_hit.get_or_insert(k); }
                swing.hit_scenery(sword::unplace(eye, basis, grip, rotation));
            }
            let shape = rd.phys.bodies[blade.body];
            let terrain = ragdoll::Ground { coll: ground, origin: rd.origin };
            for endpoint in [shape.cap_a, shape.cap_b] {
                let p = shape.world_point(endpoint);
                if let Some(y) = terrain.ground(p.x, p.y) { lowest = lowest.min(p.z - shape.radius - y); }
            }
            penetration = penetration.max(blade.penetration(&rd));
            avatar.advance_arm(feet, heading, rd.origin, grip, rotation, DT);
            let (pose, gap) = avatar.pose(feet, heading, rd.origin, grip, rotation, 1.0);
            hand_error = hand_error.max(gap);
            if k >= 100 {
                for sole in avatar.standing_soles(&pose, feet, yaw) {
                    sole_error = sole_error.max((sole.y - ground.floor(sole.x, feet.y + 0.1, sole.z)).abs());
                }
            }
            let frame = match timing {
                Timing::Apex => (4..=49).contains(&k) && (k - 4) % 3 == 0,
                Timing::Rising if site == Site::Clear => (2..=47).contains(&k) && (k - 2) % 3 == 0,
                Timing::BeforeLanding | Timing::DuringCut => {
                    (site == Site::Fence || timing == Timing::BeforeLanding)
                        && (20..=65).contains(&k) && (k - 20) % 3 == 0
                }
                _ => false,
            };
            if film.is_some() && frame {
                frames.push((rd.bone_world(ch, 1.0), sword::mesh_model(rd.model(), grip, rotation), pose));
                track.push((feet, player_body::first_eye(jumper.eye(1.0), yaw, pitch)));
            }
        }
        let (grip, _) = blade.pose(&rd, 1.0);
        let recovered = swing.phase == Phase::Guard && (grip - target.0).len() < 0.035;
        // A late tap can land during windup. It retains its airborne choice and
        // commits once; the apex tap has enough airtime to strike before landing.
        let timely = matches!((press, first_strike, landed),
            (Some(p), Some((s, (Dir::Cut(0.0, -1.0), false))), Some(l))
                if p < l && p <= s && ((s >= l) == matches!(timing, Timing::Late | Timing::LateReturn))
                    && apex.is_some_and(|a| !matches!(timing, Timing::Rising | Timing::Takeoff) || (p < a && s >= a && s <= a + 2)));
        let caught = match site {
            Site::Bandit => hit.map(|(k, _)| k),
            Site::Fence | Site::Clear | Site::Road => scenery_hit,
        };
        let airborne_catch = matches!((press, caught, landed),
            (Some(p), Some(h), Some(l)) if p < h && h < l && sweep > 0.12);
        let contact = match site {
            Site::Bandit => airborne_catch,
            Site::Fence => airborne_catch && contact_impulse == 0.0,
            // Watch the actual grip and blade separately. A short wrist flick can
            // make a long tip travel while the hand barely leaves the guard.
            Site::Clear | Site::Road => caught.is_none() && contact_impulse == 0.0
                && blade_arc > 125.0 && hand_drop > 0.35 && sweep > 1.4,
        };
        let sequence = if timing.linked() {
            let link = matches!((next_press, landed, next_strike),
                (Some(p), Some(l), Some((s, (Dir::Cut(_, up), false))))
                    if up > 0.0 && s >= p + 4 && match timing {
                        Timing::BeforeLanding => p < l && p + 4 >= l && s >= l && s <= p + 12,
                        Timing::AfterLanding => p == l + 1 && s <= p + 12,
                        Timing::DuringCut => caught.is_some_and(|h| p < h && h < s && s <= h + 12),
                        Timing::LateReturn => p > l && first_strike.is_some_and(|(first, _)| s > first),
                        _ => false,
                    });
            let physical_return = if site == Site::Clear {
                return_travel.x.abs() > 0.5 && return_travel.z > 0.15 && gather_path < 0.60 && gather_step < 0.20
            } else {
                // The interrupted sword has farther to withdraw. Its release must still
                // take several frames with the arm attached, even with an early buffer.
                gather_step < 0.40
            };
            let rebound = if site == Site::Clear { rebound_ticks == 0 } else { rebound_ticks >= 2 };
            starts == 2 && link && !idle_between && physical_return && rebound
        } else { starts == 1 };
        let moving_uphill = site != Site::Road || (landing_travel.with_y(0.0).length() > 2.0 && landing_travel.y > 0.05);
        let ok = sequence && timely && moving_uphill && height > 0.5 && contact && recovered && hand_error < 0.025
            && penetration < 0.015 && lowest > -0.02 && eye_error < 0.002 && sole_error < 0.025;
        let location = match site {
            Site::Bandit => "at 1.12 m", Site::Clear => "at 3.00 m", Site::Road => "while advancing uphill", Site::Fence => "at the Riverwood fence",
        };
        let obstacle = if scenery_hit.is_some() { "scenery" } else { hit.map_or("none", |(_, part)| rd.names[part].as_str()) };
        let tick = |k: Option<i32>| k.map_or(-1, |t| t);
        let label = match timing { Timing::Takeoff => "takeoff", Timing::Rising => "rising", Timing::Apex => "apex", Timing::Late => "late", Timing::LateReturn => "late opener into return",
            Timing::DuringCut => "link before contact", Timing::BeforeLanding => "link before landing",
            Timing::AfterLanding => "link after landing" };
        if timing.linked() {
            println!("     {label}: second press/strike {:?}/{:?}, travel in view ({:.2}, {:.2}, {:.2}) m, gather {gather_path:.2} m (max {gather_step:.2} m/tick), {rebound_ticks} rebound ticks, idle between strikes {idle_between}",
                next_press, next_strike, return_travel.x, return_travel.y, return_travel.z);
        }
        println!("{} jump tap ({label}) {location}: apex {height:.2} m, press/strike/hit/land ticks {}/{}/{}/{}, first {:?}, contact {obstacle}, blade sweeps {blade_arc:.0} degrees and drops {sweep:.2} m relative to eye, hand drops {hand_drop:.2} m, grip error {hand_error:.3} m, actor penetration {penetration:.3} m, floor clearance {lowest:.3} m, airborne eye error {eye_error:.3} m, settled sole error {sole_error:.3} m, back at guard {recovered}", if ok {"PASS"} else {"FAIL"}, tick(press), tick(first_strike.map(|s|s.0)), tick(caught), tick(landed), first_strike.map(|s|s.1.0));
        pass &= ok;

        if let Some((w, prop, out)) = film.filter(|_| !frames.is_empty()) {
            let suffix = match (site, timing.linked()) {
                (Site::Fence, _) => "landing-link-scenery",
                (Site::Bandit, true) => "landing-link-contact",
                (Site::Clear, true) => "landing-link-clear",
                (Site::Bandit, false) => "jump-cut",
                (Site::Clear, false) if timing == Timing::Rising => "jump-rising",
                (Site::Clear, false) => "jump-cut-miss",
                (Site::Road, _) => "jump-road",
            };
            let cam = Camera { pos: track[0].1, yaw, pitch, fov_y: 70f32.to_radians() };
            film_scene(w, &cam, ch, prop, (avatar, |i| track[i], yaw, true), &frames, &[], rd.model(), &out.replace(".png", &format!("-{suffix}.png")));
            let fwd = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
            let right = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
            let focus = spawn + fwd * 0.50 + Vec3::Y * 1.48;
            let pos = focus - right * 2.85 + fwd * 1.25;
            let look = focus - pos;
            let side = Camera { pos, yaw: (-look.x).atan2(-look.z), pitch: 0.0, fov_y: 66f32.to_radians() };
            film_scene(w, &side, ch, prop, (avatar, |i: usize| (track[i].0, pos), yaw, false), &frames, &[], rd.model(), &out.replace(".png", &format!("-{suffix}-side.png")));
        }
    }
    pass
}


use crate::{
    arms, bandit_spot, block_check, body, carry_check, char_model, fight_check, film, film_scene,
    guard_pose, jump_cut_check, player_body, ragdoll, shot_with, start_yaw, sword, to_local,
    tuning, wobble, world, Args, Bandit, Body, Camera, Collision, Ground, Vec3, BANDIT, DT, EYE,
    SKELETON, SWORD,
};
use std::path::PathBuf;

pub(crate) fn run(a: Args, data: PathBuf, w: world::WorldData, ground: Collision, body: Body) -> ! {
    let session = world::SkyrimFiles::open(&data).unwrap_or_else(|e| crate::modes::install_error("index Skyrim", e));
    let arch = &session.assets;
    if a.gait {
        let f0 = body.feet(1.0);
        let ok = fight_check::run_smoothness(&arch, &w, &ground, f0, start_yaw(&w, f0), a.shot.as_deref());
        if !ok { crate::modes::check_failed("gait", "see the failed observations above"); }
        std::process::exit(0);
    }
    if a.fight {
        let f0 = body.feet(1.0);
        let ok = fight_check::run(&data, &arch, &w, &ground, f0, start_yaw(&w, f0), a.shot.as_deref());
        if !ok { crate::modes::check_failed("fight", "see the failed observations above"); }
        std::process::exit(0);
    }
    let ch = body::Character::load(&arch, SKELETON, &BANDIT).unwrap_or_else(|e| crate::modes::install_error("load bandit", e));
    println!("kiln: bandit: {} skinned parts, {} skeleton bones", ch.parts.len(), ch.skel.names.len());
    let mut ok = true;
    for (pass, msg) in ch.check() {
        println!("{} {msg}", if pass { "PASS" } else { "FAIL" });
        ok &= pass;
    }

    // The physical body, from the skeleton's own ragdoll data.
    let u = kiln_formats::UNIT_M;
    let skel_bytes = arch.read(SKELETON).unwrap_or_else(|e| crate::modes::install_error("read skeleton", e))
        .unwrap_or_else(|| crate::modes::install_error("find skeleton", SKELETON));
    let ragdata = kiln_formats::nif::ragdoll(&skel_bytes).unwrap_or_else(|e| crate::modes::install_error("ragdoll", e));
    let f0 = body.feet(1.0);
    let cam_yaw = start_yaw(&w, f0);
    let (feet0, char_yaw) = bandit_spot(&ground, f0, cam_yaw, 3.0);
    let player_trial = Bandit::stand_up(&ch, &ragdata, feet0, char_yaw, &Default::default());
    ok &= player_body::check(&arch, &w, &ground, &ch, player_trial, f0, cam_yaw, a.shot.as_deref());
    if a.player {
        if !ok { crate::modes::check_failed("player body", "see the failed observations above"); }
        std::process::exit(0);
    }
    let mut rd = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
    let forward = kiln_core::m::Q::axis_angle(kiln_core::m::V3::Z, char_yaw).rotate(kiln_core::m::V3::Y);
    for n in rd.fix_hinge_signs(forward).into_iter().chain(rd.recentre_twists()) {
        println!("     {n}");
    }
    let reports = rd.joint_report();
    for r in &reports {
        println!("     {} {:7} {}: {}", if r.inside { "ok " } else { "OUT" }, r.kind, r.name, r.angles);
    }
    let inside = reports.iter().filter(|r| r.inside).count();
    println!("{} at bind, {inside} of {} joints sit inside their limits", if inside == reports.len() { "PASS" } else { "FAIL" }, reports.len());
    ok &= inside == reports.len();
    let bw = rd.bone_world(&ch, 1.0);
    let turn = glam::Mat4::from_rotation_z(char_yaw);
    let bind_w = ch.bind_world();
    let mut rt = 0f32;
    for bone in rd.body_bone.iter().flatten() {
        rt = rt.max((bw[*bone].w_axis.truncate() - (turn * bind_w[*bone]).w_axis.truncate()).length() * u);
    }
    println!("     self-collision: {} body-part pairs", rd.phys.self_pairs.len());
    println!("{} bodies built from bind turn back into the bind skeleton (worst {:.5} m)", if rt < 0.001 { "PASS" } else { "FAIL" }, rt);
    ok &= rt < 0.001;

    // Limp drop: no drives, no root assist. Exercises frames, joints, limits, contacts and skinning.
    let mut frames = Vec::new();
    let mut finite = true;
    let t0 = std::time::Instant::now();
    let ticks = 240;
    // Proof the clipping measure sees clipping: the same fall with self-collision switched off.
    let clip_off = {
        let mut r = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
        let pairs = std::mem::take(&mut r.phys.self_pairs);
        let mut worst = 0f32;
        for _ in 0..ticks {
            r.step(1.0 / 60.0, &ground);
            let saved = std::mem::replace(&mut r.phys.self_pairs, pairs.clone());
            worst = worst.max(r.phys.self_penetration());
            r.phys.self_pairs = saved;
        }
        worst
    };
    let mut clip_on = 0f32;
    for k in 0..=ticks {
        if k % 24 == 0 {
            frames.push(rd.bone_world(&ch, 1.0));
        }
        if k < ticks {
            rd.step(1.0 / 60.0, &ground);
        }
        finite &= rd.phys.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite());
        clip_on = clip_on.max(rd.phys.self_penetration());
    }
    let per_tick = t0.elapsed().as_secs_f64() * 1000.0 / ticks as f64;
    // Every skinned vertex against the terrain right under it.
    let end = rd.bone_world(&ch, 1.0);
    let model = rd.model();
    let (mut sunk, mut sunk_at) = (0f32, String::new());
    for pi in 0..ch.parts.len() {
        for v in ch.skin(pi, &end) {
            let p = model.transform_point3(Vec3::from(v.pos));
            if let Some(t) = ground.terrain(p.x, p.z) {
                if t - p.y > sunk {
                    sunk = t - p.y;
                    sunk_at = ch.parts[pi].name.clone();
                }
            }
        }
    }
    let still = rd.phys.bodies.iter().filter(|b| b.inv_mass > 0.0).map(|b| b.v.len()).fold(0.0, f32::max);
    let core_sunk = rd.phys.bodies.iter().enumerate().filter(|(i, _)| rd.body_bone[*i].is_some()).flat_map(|(_, b)| [b.world_point(b.cap_a), b.world_point(b.cap_b)].map(|e| (e, b.radius))).map(|(e, rad)| {
        let p = model.transform_point3(Vec3::new(e.x, e.y, e.z) / u);
        ground.terrain(p.x, p.z).map(|t| t - (p.y - rad)).unwrap_or(0.0)
    }).fold(0.0, f32::max);
    let clip_ok = clip_off > 0.02 && clip_on < 0.01;
    println!("{} limbs falling limp clip into the body {clip_off:.3} m without self-collision, {clip_on:.3} m with it", if clip_ok { "PASS" } else { "FAIL" });
    ok &= clip_ok;
    println!("{} limp drop: finite, rests on the ground (deepest skinned vertex {:.3} m below terrain on {}, deepest body capsule {:.3} m), settles (fastest body {:.2} m/s after 4 s); {:.2} ms per tick", if finite && core_sunk < 0.03 && still < 0.1 { "PASS" } else { "FAIL" }, sunk, sunk_at, core_sunk, still, per_tick);
    if let Some(out) = &a.shot {
        let cam = Camera { pos: f0 + Vec3::Y * 1.7, yaw: cam_yaw, pitch: -0.32, fov_y: 60f32.to_radians() };
        film(&w, &cam, &ch, &frames, rd.model(), &out.replace(".png", "-drop.png"));
    }

    // Standing: pose drives plus root assist. Then a hard shove to the chest.
    let st = ragdoll::Stance::default();
    let mut rs = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
    rs.fix_hinge_signs(forward);
    rs.recentre_twists();
    rs.stand(&st);
    let h0 = rs.com().z;
    let capsule_sunk = |r: &ragdoll::Ragdoll| -> f32 {
        let model = r.model();
        // The lowest point of each capsule (its two end spheres), against the terrain under it.
        r.phys.bodies.iter().enumerate().filter(|(i, _)| r.body_bone[*i].is_some()).flat_map(|(_, b)| [b.world_point(b.cap_a), b.world_point(b.cap_b)].map(|e| (e, b.radius))).map(|(e, rad)| {
            let p = model.transform_point3(Vec3::new(e.x, e.y, e.z) / u);
            ground.terrain(p.x, p.z).map(|t| t - (p.y - rad)).unwrap_or(0.0)
        }).fold(0.0, f32::max)
    };
    let mut sunk_stand = 0f32;
    for _ in 0..180 {
        rs.assist(&st, 1.0 / 60.0);
        rs.step(1.0 / 60.0, &ground);
        sunk_stand = sunk_stand.max(capsule_sunk(&rs));
    }
    let (perr, pworst) = rs.pose_error();
    let dh = rs.com().z - h0;
    let still = rs.phys.bodies.iter().filter(|b| b.inv_mass > 0.0).map(|b| b.v.len()).fold(0.0, f32::max);
    let stand_ok = dh.abs() < 0.03 && perr < 0.1 && sunk_stand < 0.03 && still < 0.1;
    println!("{} standing 3 s: centre of mass {:+.3} m from start, worst pose error {perr:.3} rad ({pworst}), deepest capsule {sunk_stand:.3} m, fastest body {still:.2} m/s", if stand_ok { "PASS" } else { "FAIL" }, dh);
    ok &= stand_ok;

    let chest = rs.names.iter().position(|n| n.contains("Spine2")).unwrap_or(0);
    // Aiming from the player's eye at his chest hits his body (the E key's raycast).
    {
        let eye = f0 + Vec3::Y * EYE;
        let c = rs.phys.bodies[chest].x;
        let target = rs.model().transform_point3(Vec3::new(c.x, c.y, c.z) / u);
        let d = (target - eye).normalize();
        let o = rs.origin;
        let from = kiln_core::m::v3(eye.x - o.x, -(eye.z - o.z), eye.y - o.y);
        let hit = rs.raycast(from, kiln_core::m::v3(d.x, -d.z, d.y), 4.0);
        let name = hit.map(|h| rs.names[h.0].clone()).unwrap_or_default();
        println!("{} aiming at his chest from your eye hits his body ({})", if hit.is_some() { "PASS" } else { "FAIL" }, if name.is_empty() { "missed".into() } else { name });
        ok &= hit.is_some();
    }
    let push_dir = kiln_core::m::v3(-cam_yaw.sin(), cam_yaw.cos(), 0.0);
    let chest_start = rs.phys.bodies[chest].x;
    let cp = rs.phys.bodies[chest].x;
    rs.hit(chest, cp, push_dir * 80.0, &st);
    let mut shove_frames = vec![rs.bone_world(&ch, 1.0)];
    let (mut max_disp, mut recovered_at, mut sunk_shove) = (0f32, None, 0f32);
    let pelvis0 = rs.phys.bodies[rs.com_body].x.z;
    let mut pelvis_drop = 0f32;
    let mut clip = 0f32;
    // Wobble: the chest's lean over the pelvis along the push. A firm body leans and comes back;
    // jello swings back past upright and rings.
    let lean = |r: &ragdoll::Ragdoll| (r.phys.bodies[chest].x - r.phys.bodies[r.com_body].x).dot(push_dir);
    let lean0 = lean(&rs);
    let mut leans = Vec::new();
    for k in 1..=240 {
        rs.assist(&st, 1.0 / 60.0);
        rs.step(1.0 / 60.0, &ground);
        sunk_shove = sunk_shove.max(capsule_sunk(&rs));
        pelvis_drop = pelvis_drop.max(pelvis0 - rs.phys.bodies[rs.com_body].x.z);
        clip = clip.max(rs.phys.self_penetration());
        max_disp = max_disp.max((rs.phys.bodies[chest].x - chest_start).len());
        leans.push(lean(&rs) - lean0);
        if k % 10 == 0 && k <= 110 {
            shove_frames.push(rs.bone_world(&ch, 1.0));
        }
        if recovered_at.is_none() && k > 20 && rs.recovered() {
            recovered_at = Some(k as f32 / 60.0);
        }
    }
    let moved = (rs.com() - kiln_core::m::v3(rs.home.x, rs.home.y, rs.com().z)).len();
    let (rebound, swings) = wobble(&leans);
    let peak = leans.iter().cloned().fold(0f32, f32::max);
    let wobble_ok = rebound < 0.15 * peak && swings <= 1;
    println!("{} after the shove he leans {:.3} m and comes back: swings back past upright {:.3} m ({:.0}% of the lean), {swings} reversals", if wobble_ok { "PASS" } else { "FAIL" }, peak, rebound, 100.0 * rebound / peak.max(1e-6));
    ok &= wobble_ok;
    let shove_ok = max_disp > 0.1 && recovered_at.is_some_and(|t| t < 3.0) && sunk_shove < 0.03 && pelvis_drop < 0.08 && clip < 0.01;
    println!("{} an 80 N·s shove to the chest knocks it {max_disp:.2} m, limbs clip into the body at most {clip:.3} m, the pelvis dips {pelvis_drop:.3} m, it recovers its stance in {}, ends {moved:.2} m from where it stood, deepest capsule {sunk_shove:.3} m", if shove_ok { "PASS" } else { "FAIL" }, recovered_at.map(|t| format!("{t:.2} s")).unwrap_or("more than 4 s".into()));
    ok &= shove_ok;
    if let Some(out) = &a.shot {
        // From the side, so the push (away from the first camera) reads.
        let side = Vec3::new(cam_yaw.cos(), 0.0, -cam_yaw.sin());
        let eye = feet0 + side * 3.2 + Vec3::Y * 1.3;
        let to = feet0 + Vec3::Y * 1.0 - eye;
        let cam = Camera { pos: eye, yaw: (-to.x).atan2(-to.z), pitch: (to.y / to.length()).asin(), fov_y: 55f32.to_radians() };
        film(&w, &cam, &ch, &shove_frames, rs.model(), &out.replace(".png", "-shove.png"));
    }

    let fresh = || {
        let mut r = ragdoll::Ragdoll::build(&ch, &ragdata, feet0, char_yaw);
        r.fix_hinge_signs(forward);
        r.recentre_twists();
        r.stand(&st);
        for _ in 0..60 {
            r.assist(&st, 1.0 / 60.0);
            r.step(1.0 / 60.0, &ground);
        }
        r
    };
    let fastest = |r: &ragdoll::Ragdoll| r.phys.bodies.iter().enumerate().filter(|(i, b)| b.inv_mass > 0.0 && r.body_bone[*i].is_some()).map(|(_, b)| b.v.len()).fold(0.0, f32::max);
    let settle = |r: &mut ragdoll::Ragdoll, secs: f32| -> Option<f32> {
        for k in 1..=(secs * 60.0) as usize {
            r.assist(&st, 1.0 / 60.0);
            r.step(1.0 / 60.0, &ground);
            if k > 20 && r.recovered() {
                return Some(k as f32 / 60.0);
            }
        }
        None
    };

    // Walking into him: you can't pass through, he leans rather than launching, then recovers.
    // Again holding your sword at guard: the raised blade mustn't shove him either.
    for with_sword in [false, true] {
        let tune = tuning::Tuning::default();
        let mut r = fresh();
        let hand = sword::place(to_local(r.origin, f0 + Vec3::Y * EYE), sword::view_basis(cam_yaw, 0.0), guard_pose());
        let sw = with_sword.then(|| sword::Sword::attach(&mut r, hand, &sword::SwordTune::default()));
        let guard_swing = kiln_core::swing::Swing::new();
        let hold = |r: &mut ragdoll::Ragdoll, feet: Vec3| {
            if let Some(sw) = &sw {
                let eye = to_local(r.origin, feet + Vec3::Y * EYE);
                sw.set_force(r, &sword::SwordTune::default(), sword::Sword::force_for(&guard_swing, &sword::CombatTune::default()));
                sw.drive_pose(r, &guard_swing, sword::place(eye, sword::view_basis(cam_yaw, 0.0), guard_pose()), DT);
            }
        };
        let mut player = Body::spawn(&ground, f0.x, f0.z);
        player.set(Vec3::new(f0.x, ground.floor(f0.x, f0.y + 0.5, f0.z), f0.z));
        let (mut closest, mut wild) = (f32::MAX, 0f32);
        let model = r.model();
        let mut blade_push = 0f32;
        for _ in 0..150 {
            player.tick(&ground, 0.0, 1.0, cam_yaw, 0);
            let c = player.cur;
            hold(&mut r, Vec3::new(c.x, c.y, c.z));
            r.assist(&st, 1.0 / 60.0);
            r.step(1.0 / 60.0, &ground);
            let c = player.cur;
            let push = r.push_out(to_local(r.origin, Vec3::new(c.x, c.y, c.z)), 0.4, 1.8, tune.push_nudge);
            player.cur.x += push.x;
            player.cur.z -= push.y;
            let com = r.com();
            let cr = model.transform_point3(Vec3::new(com.x, com.y, com.z) / u);
            closest = closest.min(Vec3::new(player.cur.x - cr.x, 0.0, player.cur.z - cr.z).length());
            wild = wild.max(fastest(&r));
            if let Some(sw) = &sw {
                blade_push = blade_push.max(sw.contact(&r).map(|c| c.1.len()).unwrap_or(0.0));
            }
        }
        let last = Vec3::new(player.cur.x, player.cur.y, player.cur.z);
        let mut rec = None;
        for k in 1..=240 {
            hold(&mut r, last);
            r.assist(&st, 1.0 / 60.0);
            r.step(1.0 / 60.0, &ground);
            if k > 20 && r.pose_error().0 < 0.1 && fastest(&r) < 0.1 {
                rec = Some(k as f32 / 60.0);
                break;
            }
        }
        let pass = closest > 0.3 && wild < 3.0 && rec.is_some() && blade_push < 2.0;
        print!("{}", if with_sword { format!("(sword at guard, strongest blade push {blade_push:.2} N·s per tick) ") } else { String::new() });
        println!("{} walking into him for 2.5 s: you stay {closest:.2} m from his centre, his fastest limb {wild:.2} m/s, he recovers {}", if pass { "PASS" } else { "FAIL" }, rec.map(|t| format!("{t:.2} s after")).unwrap_or("not within 4 s".into()));
        ok &= pass;
    }

    // Hard hits (Shift+E) to the head, a hand and the chest.
    for part in ["Head", "R Hand", "Spine2"] {
        let mut r = fresh();
        let bi = r.names.iter().position(|n| n.contains(part)).unwrap();
        let at = r.phys.bodies[bi].x;
        r.hit(bi, at, push_dir * tuning::Tuning::default().hard_hit, &st);
        let mut sunk = 0f32;
        let mut clip_hit = 0f32;
        let mut finite = true;
        let mut rec = None;
        let lean = |r: &ragdoll::Ragdoll| (r.phys.bodies[chest].x - r.phys.bodies[r.com_body].x).dot(push_dir);
        let lean0 = lean(&r);
        let mut leans = Vec::new();
        for k in 1..=300 {
            r.assist(&st, 1.0 / 60.0);
            r.step(1.0 / 60.0, &ground);
            leans.push(lean(&r) - lean0);
            sunk = sunk.max(capsule_sunk(&r));
            clip_hit = clip_hit.max(r.phys.self_penetration());
            finite &= r.phys.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite());
            if rec.is_none() && k > 20 && r.recovered() {
                rec = Some(k as f32 / 60.0);
            }
        }
        let inside = r.joint_report().iter().filter(|j| j.inside).count();
        let (rebound, swings) = wobble(&leans);
        let peak = leans.iter().cloned().fold(0f32, f32::max);
        let pass = finite && sunk < 0.03 && inside == r.rag_joints && rec.is_some() && clip_hit < 0.01 && rebound < 0.15 * peak && swings <= 1;
        let (pe, pw) = r.pose_error();
        println!("{} a hard hit to the {part}: finite, deepest capsule {sunk:.3} m, limbs clip at most {clip_hit:.3} m, leans {peak:.2} m and swings back {:.0}% with {swings} reversals, {inside}/{} joints in limits afterwards, recovers {} (end: pose error {pe:.3} on {pw}, fastest {:.3} m/s)", if pass { "PASS" } else { "FAIL" }, 100.0 * rebound / peak.max(1e-6), r.rag_joints, rec.map(|t| format!("in {t:.2} s")).unwrap_or("not within 5 s".into()), fastest(&r));
        ok &= pass;
    }

    // A minute of standing idle: no creep.
    {
        let mut r = fresh();
        let c0 = r.com();
        for _ in 0..3600 {
            r.assist(&st, 1.0 / 60.0);
            r.step(1.0 / 60.0, &ground);
        }
        let drift = (r.com() - c0).len();
        let pass = drift < 0.05 && r.pose_error().0 < 0.1;
        println!("{} standing idle for 60 s: centre of mass drifts {drift:.3} m, pose error {:.3} rad", if pass { "PASS" } else { "FAIL" }, r.pose_error().0);
        ok &= pass;
    }

    // Live tuning: a file edit is picked up, and retuning a standing body keeps it standing.
    {
        let path = std::env::temp_dir().join(format!("kiln-tune-check-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut tf = tuning::TuneFile::open(&path);
        let mut text = tf.value.file_text();
        text = text.replace(&format!("stance.spine_hz = {}", tf.value.stance.spine_hz), "stance.spine_hz = 7");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let _ = std::fs::write(&path, text);
        let changed = tf.poll();
        let mut r = fresh();
        r.retune(&tf.value.stance);
        let rec = settle(&mut r, 2.0);
        let pass = changed && (tf.value.stance.spine_hz - 7.0).abs() < 1e-6 && rec.is_some();
        println!("{} live tuning: an edit to the file is picked up (spine {} Hz) and a retuned body stays standing", if pass { "PASS" } else { "FAIL" }, tf.value.stance.spine_hz);
        ok &= pass;
        let _ = std::fs::remove_file(&path);
    }

    // The sword: scripted swings at him from striking distance, exactly as a player makes them.
    let sword_mesh = body::Prop::load(&arch, SWORD, &["Scb"]).unwrap_or_else(|e| crate::modes::install_error("sword mesh", e));
    let arms = arms::Arms::load(&arch).unwrap_or_else(|e| crate::modes::install_error("first-person arms", e));
    let mut avatar = player_body::PlayerBody::load(&arch).unwrap_or_else(|e| crate::modes::install_error("equipped player", e));
    ok &= carry_check::run(&fresh, &sword_mesh, &mut avatar, &ground);
    avatar.tick(&ground, f0, cam_yaw, true, DT);
    {
        let mut frames = Vec::new();
        let mut incoming_frames = Vec::new();
        ok &= block_check::run(&fresh, &ground, &st, f0, cam_yaw, &mut avatar, |avatar, r, weapon, incoming, capture| {
            let (g, q) = weapon.pose(r, 1.0);
            if capture && a.shot.is_some() {
                let (ap, _) = avatar.pose(f0, cam_yaw, r.origin, g, q, 1.0);
                frames.push((r.bone_world(&ch, 1.0), sword::mesh_model(r.model(), g, q), ap));
                incoming_frames.push(incoming.map(|(grip, rot)| sword::mesh_model(r.model(), grip, rot)));
            }
        });
        if let Some(out) = &a.shot {
            let cam = Camera { pos: player_body::first_eye(f0 + Vec3::Y * EYE, cam_yaw, 0.0), yaw: cam_yaw, pitch: 0.0, fov_y: 70f32.to_radians() };
            film_scene(&w, &cam, &ch, &sword_mesh, (&mut avatar, |_| (f0, cam.pos), cam_yaw, true), &frames, &incoming_frames, rs.model(), &out.replace(".png", "-block.png"));
        }
    }
    {
        let missing = &arms.ch.missing_bones;
        println!("{} the first-person arms load ({} parts, {} missing bones)", if missing.is_empty() { "PASS" } else { "FAIL" }, arms.ch.parts.len(), missing.len());
        ok &= missing.is_empty();
        let moved = arms.rest_check();
        println!("{} the first-person arm meshes skinned at their own rest pose stay as authored (worst {moved:.4} m)", if moved < 0.001 { "PASS" } else { "FAIL" });
        ok &= moved < 0.001;
        // Holding the sword where the bind pose holds it must give back the bind pose.
        let (eye, basis) = (kiln_core::m::v3(0.3, -0.2, 1.62), sword::view_basis(0.7, -0.2));
        let ((g, q), bind) = arms.bind_hold(eye, basis);
        let (posed, miss) = arms.pose(eye, basis, g, q);
        let worst = posed.iter().zip(&bind).map(|(a, b)| (a.w_axis - b.w_axis).truncate().length().max((a.x_axis - b.x_axis).length() * 10.0).max((a.y_axis - b.y_axis).length() * 10.0)).fold(0f32, f32::max) * u;
        {
            let g2 = sword::place(eye, basis, guard_pose());
            let (pg, _) = arms.pose(eye, basis, g2.0, g2.1);
            let (worst, at) = arms.pose_check(&pg);
            println!("{} posed at guard, every arm vertex keeps its distance to its main bone (worst change {worst:.3} m at {at})", if worst < 0.06 { "PASS" } else { "FAIL" });
            ok &= worst < 0.06;
        }
        println!("{} the arm IK given the bind grip gives back the bind pose (worst {worst:.4}, short {miss:.3} m)", if worst < 0.002 { "PASS" } else { "FAIL" });
        ok &= worst < 0.002;
    }
    {
        use kiln_core::m::{v3, V3};
        use carry_check::AttackTrial;
        use kiln_core::swing::{guard, CutSide, Swing};
        let stune = sword::SwordTune::default();
        let ctune = sword::CombatTune::default();
        let dt = 1.0 / 60.0;
        #[derive(Debug)]
        struct CutTravel { dir: kiln_core::swing::Dir, heavy: bool, start_tick: usize, first: V3, last: V3 }
        struct Out { cuts: Vec<CutTravel>, first_motion: Option<usize>, hit_tick: Option<usize>, armor: (f32, f32), tip_sweep: f32, hit_scenery: bool, lowest: f32, fastest_tip: f32, end_gap: f32, struck: Option<(usize, kiln_core::m::V3)>, part_move: f32, blow: f32, miss: f32, frames: Vec<(Vec<glam::Mat4>, glam::Mat4, Vec<glam::Mat4>)>, eye: V3, yaw: f32, peak: f32, first: f32, total: f32, part: String, tip: f32, deepest: f32, knock: f32, rec: Option<f32>, rebound: f32, swings: usize, finite: bool, ms: f32 }
        let mesh_tip = carry_check::mesh_tip(&sword_mesh);
        let swing_at = |avatar: &mut player_body::PlayerBody, attack: AttackTrial, dist: f32, pitch: f32,
                        eye_h: f32, taps: Option<[Option<CutSide>; 3]>| -> Out {
            let heavy = attack == AttackTrial::Overhead;
            let mut r = fresh();
            let chest = r.names.iter().position(|n| n.contains("Spine2")).unwrap();
            let c = r.phys.bodies[chest].x;
            // Stand `dist` from his chest along his facing, looking at him.
            let eye = v3(c.x + forward.x * dist, c.y + forward.y * dist, eye_h);
            let d = v3(c.x - eye.x, c.y - eye.y, 0.0);
            let yaw = (-d.x).atan2(d.y);
            let basis = sword::view_basis(yaw, pitch);
            let feet = r.origin + Vec3::new(eye.x, 0.0, -eye.y);
            // Repositioning the test actor between trials must not inherit the
            // previous trial's planted boot. Give both feet a complete stance cycle
            // at this location before taking the initial hand and blade sample.
            for _ in 0..60 { avatar.tick(&ground, feet, yaw, true, dt); }
            let mut s = Swing::new();
            let mut target = avatar.motion_target(feet, r.origin, eye, basis, &s, guard(), guard(), 0.0);
            let sw = sword::Sword::attach(&mut r, target, &stune);
            let tick = |r: &mut ragdoll::Ragdoll, s: &mut Swing, avatar: &mut player_body::PlayerBody| {
                avatar.tick(&ground, feet, yaw, true, dt);
                let p = s.tick(dt);
                let target = avatar.motion_target(feet, r.origin, eye, basis, s, p, p, dt);
                sw.set_force(r, &stune, sword::Sword::force_for(s, &ctune));
                sw.drive_pose(r, s, target, dt);
                r.assist(&st, dt);
                r.step(dt, &ground);
                let (g, q) = sw.pose(r, 1.0);
                avatar.advance_arm(feet, yaw, r.origin, g, q, dt);
                target
            };
            for _ in 0..20 { target = tick(&mut r, &mut s, avatar); }
            let ready = sword::unplace(eye, basis, target.0, target.1);
            let c0 = r.com();
            let lean = |r: &ragdoll::Ragdoll| (r.phys.bodies[chest].x - r.phys.bodies[r.com_body].x).dot(-forward);
            let lean0 = lean(&r);
            if attack == AttackTrial::Backhand {
                // This case is the backhand after a prior forehand in open air.
                s.primary_press(ready);
                s.release_primary();
                for _ in 0..80 { s.tick(dt); }
            }
            let (g, q) = sw.pose(&r, 1.0);
            let tip_at_press = g + q.rotate(mesh_tip);
            if let Some(taps) = taps {
                s.primary_with_flick(ready, kiln_core::swing::Footwork::Standing, taps[0]);
            } else { attack.press(&mut s, ready); }
            // A normal tap takes four simulation ticks. Buffer each next tap
            // just after the preceding strike begins, as in the window.
            let mut next_press = None;
            let mut next_release = taps.map(|_| 4);
            let mut o = Out { cuts: Vec::new(), first_motion: None, hit_tick: None, armor: (0.0, 0.0), tip_sweep: 0.0, hit_scenery: false, lowest: f32::MAX, fastest_tip: 0.0, end_gap: 0.0, struck: None, part_move: 0.0, blow: 0.0, miss: 0.0, frames: Vec::new(), eye, yaw, peak: 0.0, first: 0.0, total: 0.0, part: String::new(), tip: 0.0, deepest: 0.0, knock: 0.0, rec: None, rebound: 0.0, swings: 0, finite: true, ms: 0.0 };
            let mut leans = Vec::new();
            let mut hit_at = None;
            let mut strike_start_x = None;
            let t0 = std::time::Instant::now();
            let n = 300;
            for k in 0..n {
                if let Some(directions) = taps {
                    if next_press == Some(k) {
                        let pose = sword::unplace(eye, basis, target.0, target.1);
                        s.primary_with_flick(pose, kiln_core::swing::Footwork::Standing, directions[o.cuts.len()]);
                        next_release = Some(k + 4);
                    }
                }
                if next_release == Some(k) || (heavy && k == 36) {
                    s.release_primary();
                }
                let tip = sw.tip_speed(&r);
                o.fastest_tip = o.fastest_tip.max(tip);
                target = tick(&mut r, &mut s, avatar);
                {
                    let b = &r.phys.bodies[sw.body];
                    let g = ragdoll::Ground { coll: &ground, origin: r.origin };
                    let (a, tip) = (b.world_point(b.cap_a), b.world_point(b.cap_b));
                    if s.striking() {
                        let x = basis.conj().rotate(tip - eye).x;
                        o.tip_sweep = x - *strike_start_x.get_or_insert(x);
                    }
                    for point in [a, (a + tip) * 0.5, tip] {
                        if let Some(floor) = kiln_core::physics::StaticWorld::ground(&g, point.x, point.y) {
                            o.lowest = o.lowest.min(point.z - b.radius - floor);
                        }
                    }
                }
                if let Some((body, j, _)) = sw.contact(&r) {
                    o.total += j.len();
                    if hit_at.is_none_or(|h| k < h + 4) && (hit_at.is_some() || (s.striking() && j.len() > ctune.impact_min)) {
                        o.blow += j.len();
                    }
                    if s.striking() && j.len() > ctune.impact_min {
                        if hit_at.is_none() {
                            o.struck = Some((body, r.phys.bodies[body].x));
                            o.first = j.len();
                            o.part = r.names[body].clone();
                            o.tip = tip;
                            hit_at = Some(k);
                        }
                        let at = sw.contact(&r).unwrap().2;
                        sword::Sword::react(&mut r, body, at, j, eye, &ctune);
                        let (g, q) = sw.pose(&r, 1.0);
                        s.impact(sword::unplace(eye, basis, g, q));
                        r.soften(j.len() / ctune.flinch_reference);
                    }
                }
                o.deepest = o.deepest.max(sw.penetration(&r));
                if s.striking() && sw.scenery_impact(&r) {
                    o.hit_scenery = true;
                    let (g, q) = sw.pose(&r, 1.0);
                    s.hit_scenery(sword::unplace(eye, basis, g, q));
                }
                if let (Some((sb, x0)), Some(h)) = (o.struck, hit_at) {
                    if k < h + 30 {
                        o.part_move = o.part_move.max((r.phys.bodies[sb].x - x0).len());
                    }
                }
                let (g, q) = sw.pose(&r, 1.0);
                if taps.is_some() {
                    let mesh_point = g + q.rotate(mesh_tip);
                    let tip = basis.conj().rotate(mesh_point - eye);
                    if (mesh_point - tip_at_press).len() > 0.03 { o.first_motion.get_or_insert(k); }
                    if let Some((dir, heavy)) = s.started {
                        o.cuts.push(CutTravel { dir, heavy, start_tick: k, first: tip, last: tip });
                        if o.cuts.len() < 3 { next_press = Some(k + 2); }
                    }
                    if s.striking() || hit_at == Some(k) {
                        if let Some(cut) = o.cuts.last_mut() { cut.last = tip; }
                    }
                }
                let (arm_pose, miss) = avatar.pose(feet, yaw, r.origin, g, q, 1.0);
                o.miss = o.miss.max(miss);
                if k < 42 && (dist == 1.25 || dist == 3.0) && matches!(attack, AttackTrial::Jab | AttackTrial::Advance) {
                    let (view, center) = avatar.armor_coverage(&arm_pose, yaw, pitch);
                    o.armor.0 = o.armor.0.max(view);
                    o.armor.1 = o.armor.1.max(center);
                }
                let capture = if heavy {
                    [0, 4, 8, 12, 16, 20, 24, 32, 36, 38, 40, 42, 44, 47, 51, 57].contains(&k)
                } else {
                    k % 3 == 0 && k < 48
                };
                if capture {
                    o.frames.push((r.bone_world(&ch, 1.0), sword::mesh_model(r.model(), g, q), arm_pose));
                }
                o.knock = o.knock.max((r.com() - c0).len());
                o.finite &= r.phys.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite());
                if let Some(h) = hit_at {
                    leans.push(lean(&r) - lean0);
                    if o.rec.is_none() && k > h + 20 && r.recovered() {
                        o.rec = Some((k - h) as f32 * dt);
                    }
                }
            }
            o.hit_tick = hit_at;
            o.ms = t0.elapsed().as_secs_f32() * 1000.0 / n as f32;
            o.end_gap = (sw.pose(&r, 1.0).0 - target.0).len();
            if !leans.is_empty() {
                let peak = leans.iter().cloned().fold(0f32, f32::max);
                let (rb, sws) = wobble(&leans);
                o.peak = peak;
                o.rebound = if peak > 0.03 { rb / peak } else { 0.0 };
                o.swings = sws;
            }
            o
        };
        let single = |avatar: &mut player_body::PlayerBody, attack, dist, pitch, eye_h| swing_at(avatar, attack, dist, pitch, eye_h, None);
        let framing = |attack, distance, (view, center): (f32, f32)| {
            let clear = view < 0.08 && center < 0.05;
            println!("{} {attack:?} first-person framing at {distance} m: upper arm or near cuirass covers at most {:.1}% of the view, {:.1}% of its central target area", if clear {"PASS"} else {"FAIL"}, view * 100.0, center * 100.0);
            clear
        };
        let cases = [
            (AttackTrial::Forehand, "a light cut right to left", Some("swing0")),
            (AttackTrial::Overhead, "a heavy overhead chop", Some("swing1")),
            (AttackTrial::Backhand, "a light cut left to right", None),
            (AttackTrial::Jab, "a middle-button jab", Some("jab")),
            (AttackTrial::Advance, "an advancing thrust", Some("advance-thrust")),
        ];
        let mut first_cut = 0.0;
        for (attack, name, film_name) in cases {
            let heavy = attack == AttackTrial::Overhead;
            let o = single(&mut avatar, attack, 1.25, -0.12, EYE);
            if matches!(attack, AttackTrial::Jab | AttackTrial::Advance) {
                ok &= framing(attack, 1.25, o.armor);
            }
            if let (Some(out), Some(film_name)) = (&a.shot, film_name) {
                let r = fresh();
                let eye = r.origin + Vec3::new(o.eye.x, o.eye.z, -o.eye.y);
                let feet = eye - Vec3::Y * EYE;
                let cam = Camera { pos: player_body::first_eye(eye, o.yaw, -0.12), yaw: o.yaw, pitch: -0.12, fov_y: 70f32.to_radians() };
                let mut film = |camera: &Camera, first, frames: &[_], suffix: &str| {
                    film_scene(&w, camera, &ch, &sword_mesh, (&mut avatar, |_| (feet, camera.pos), o.yaw, first), frames, &[], r.model(), &out.replace(".png", suffix));
                };
                film(&cam, true, &o.frames, &format!("-{film_name}.png"));
                let (sy, cy) = o.yaw.sin_cos();
                let right = Vec3::new(cy, 0.0, -sy);
                let forward = Vec3::new(-sy, 0.0, -cy);
                if attack == AttackTrial::Forehand {
                    film(&cam, true, &o.frames[..1], "-guard.png");
                    let hilt = o.frames[0].1.transform_point3(Vec3::ZERO);
                    for (suffix, offset) in [("-grip.png", right * 0.60 + forward * 0.15), ("-hand.png", right * 0.45)] {
                        let pos = hilt + offset + Vec3::Y * 0.06;
                        let dir = (hilt - pos).normalize();
                        let camera = Camera { pos, yaw: (-dir.x).atan2(-dir.z), pitch: dir.y.asin(), fov_y: 50f32.to_radians() };
                        film(&camera, false, &o.frames[..1], suffix);
                    }
                }
                // Look across the actors from the sunlit side, including both pairs of
                // feet and the raised blade. A slight angle shows reach along the sightline.
                let focus = eye + forward * 0.55 - Vec3::Y * 0.42;
                let pos = focus - right * 2.27 + forward * 1.37;
                let look = focus - pos;
                let side = Camera { pos, yaw: (-look.x).atan2(-look.z), pitch: 0.0, fov_y: 62f32.to_radians() };
                film(&side, false, &o.frames, &format!("-{film_name}-side.png"));
            }
            if attack == AttackTrial::Forehand { first_cut = o.blow; }
            let stronger = !heavy || o.blow > first_cut * 1.15;
            let reads = o.part_move > 0.04 && (!heavy || o.part_move > 0.1);
            let hand_limit = if matches!(attack, AttackTrial::Jab | AttackTrial::Advance | AttackTrial::Overhead) { 0.015 } else { 0.08 };
            let pass = reads && o.miss < hand_limit && o.finite && o.first > 0.0 && o.deepest < 0.02 && o.rec.is_some_and(|t| t < 3.0) && o.rebound < 0.15 && o.swings <= 1 && stronger;
            println!("{} {name} from 1.25 m: the blade meets his {} at {:.1} m/s tip speed, lands a {:.1} N·s blow ({:.1} N·s in all) that moves his {} {:.2} m, sinks in at most {:.3} m, knocks him {:.2} m, leans {:.2} m and swings back {:.0}% with {} reversals, he recovers {}, the hand reaches the grip within {:.3} m; {:.2} ms per tick", if pass { "PASS" } else { "FAIL" }, if o.part.is_empty() { "nothing".into() } else { o.part.clone() }, o.tip, o.blow, o.total, o.part.trim_start_matches("NPC ").split('[').next().unwrap_or("body").trim().to_lowercase(), o.part_move, o.deepest, o.knock, o.peak, o.rebound * 100.0, o.swings, o.rec.map(|t| format!("in {t:.2} s")).unwrap_or("not within 5 s".into()), o.miss, o.ms);
            ok &= pass;
        }
        for (attack, label) in [(AttackTrial::StepLeft, "left"), (AttackTrial::StepRight, "right")] {
            let o = single(&mut avatar, attack, 1.25, -0.12, EYE);
            let pass = o.struck.is_some() && o.first > ctune.impact_min && o.finite && o.deepest < 0.02 && o.end_gap < 0.05;
            println!("{} {label} sidestep opener contacts the bandit ({:.1} N.s), penetration {:.3} m, returns within {:.3} m of the hand", if pass { "PASS" } else { "FAIL" }, o.first, o.deepest, o.end_gap);
            ok &= pass;
        }
        for (side, sign) in [(CutSide::Left, -1.0), (CutSide::Right, 1.0)] {
            let action = AttackTrial::AdvanceFlick(side);
            let near = single(&mut avatar, action, 1.25, -0.12, EYE);
            let free = single(&mut avatar, action, 3.0, -0.12, EYE);
            let pass = near.first > ctune.impact_min && near.finite && free.finite && free.total == 0.0 && sign * free.tip_sweep > 0.5;
            println!("{} holding W and flicking {side:?}: the equipped blade sweeps {:+.2} m across the view, contacts the bandit at 1.25 m and clears him at 3 m (first impulses {:.1} / {:.1} N·s)", if pass {"PASS"} else {"FAIL"}, free.tip_sweep, near.first, free.first);
            ok &= pass;
        }
        let o = single(&mut avatar, AttackTrial::Overhead, 3.0, -0.9, 1.0);
        let pass = o.hit_scenery && o.lowest > -0.02 && o.finite && o.total == 0.0 && o.knock < 0.02 && o.fastest_tip < 45.0 && o.end_gap < 0.1;
        println!("{} a heavy chop into the ground (kneeling, looking down, 3 m from him): scenery stopped the stroke ({}), minimum blade clearance above the terrain {:.3} m, finite, the tip never passes {:.1} m/s, he's untouched ({:.2} N·s), and the sword ends {:.3} m from the hand's target", if pass { "PASS" } else { "FAIL" }, o.hit_scenery, o.lowest, o.fastest_tip, o.total, o.end_gap);
        ok &= pass;
        let misses = [
            (AttackTrial::Jab, 1.85), (AttackTrial::Advance, 1.85),
            (AttackTrial::Backhand, 3.0), (AttackTrial::Jab, 3.0),
            (AttackTrial::Advance, 3.0), (AttackTrial::Overhead, 3.0),
        ];
        for (attack, distance) in misses {
            let o = single(&mut avatar, attack, distance, -0.12, EYE);
            if distance == 3.0 && matches!(attack, AttackTrial::Jab | AttackTrial::Advance) {
                ok &= framing(attack, distance, o.armor);
            }
            let pass = o.total == 0.0 && o.knock < 0.02 && o.finite;
            println!("{} {attack:?} from {distance} m misses: impulse {:.2} N·s, he moves {:.3} m", if pass { "PASS" } else { "FAIL" }, o.total, o.knock);
            ok &= pass;
        }
        // These physical paths used to select the plain horizontal take on the third tap.
        // Sample the terminal mesh vertex during the strike, independently of the camera.
        for first in [CutSide::Left, CutSide::Right] {
            let taps = [Some(first), None, None];
            let o = swing_at(&mut avatar, AttackTrial::Forehand, 3.0, -0.12, EYE, Some(taps));
            let sign = if first == CutSide::Left { -1.0 } else { 1.0 };
            let mut pass = false;
            if let [_, _, finish] = o.cuts.as_slice() {
                let travel = finish.last - finish.first;
                pass = !finish.heavy && matches!(finish.dir, kiln_core::swing::Dir::Cut(x, y) if x * sign > 0.0 && y < -0.5)
                    && -travel.z > 0.45 && sign * travel.x > 0.30 && o.miss < 0.025 && o.total == 0.0;
                println!("{} {first:?} opener and two buffered taps: the third cut drops {:.2} m and travels {:+.2} m across the view", if pass {"PASS"} else {"FAIL"}, -travel.z, travel.x);
            } else { println!("FAIL {first:?} opener and two taps produced {} strikes", o.cuts.len()); }
            ok &= pass;
        }
        for distance in [1.25, 3.0] {
            let taps = [Some(CutSide::Down), Some(CutSide::Right), Some(CutSide::Down)];
            let o = swing_at(&mut avatar, AttackTrial::Down, distance, -0.12, EYE, Some(taps));
            let mut pass = false;
            if let [down, side, last] = o.cuts.as_slice() {
                use kiln_core::swing::Dir::Cut;
                let travel = down.last - down.first;
                let path = if distance < 2.0 {
                    // The four-tick press should get a close hit within 200 ms of button-down.
                    o.hit_tick.is_some_and(|k| k + 1 <= 12 && k < side.start_tick) && o.deepest < 0.02
                } else { -travel.z > 0.55 && o.total == 0.0 };
                pass = path && o.cuts.iter().all(|c| !c.heavy) && down.dir == Cut(0.0, -1.0) && side.dir == Cut(1.0, 0.0) && last.dir == down.dir
                    && o.first_motion.is_some_and(|k| k < 4) && down.start_tick <= 6 && o.miss < 0.025 && o.end_gap < 0.04;
                println!("{} 67 ms tap into down/right/down at {distance:.2} m: physical point moves 3 cm on tick {:?}, strikes at {}/{}/{}, first contact {:?}, initial stroke drop {:.2} m", if pass {"PASS"} else {"FAIL"}, o.first_motion, down.start_tick, side.start_tick, last.start_tick, o.hit_tick, -travel.z);
            } else { println!("FAIL down/right/down at {distance:.2} m produced {} strikes", o.cuts.len()); }
            ok &= pass;
        }
    }


    ok &= jump_cut_check::run(&fresh, forward, &ground, &ch, &mut avatar, a.shot.as_deref().map(|out| (&w, &sword_mesh, out)));

    // What you see at spawn: the settled bandit from your eye.
    if let Some(out) = &a.shot {
        let r = fresh();
        let cam = Camera { pos: f0 + Vec3::Y * EYE, yaw: cam_yaw, pitch: -0.05, fov_y: 70f32.to_radians() };
        film(&w, &cam, &ch, &[r.bone_world(&ch, 1.0)], r.model(), &out.replace(".png", "-spawn.png"));
    }

    if let Some(out) = &a.shot {
        let f = body.feet(1.0);
        let yaw = 0.6f32;
        let fwd = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
        let cam = Camera { pos: f + Vec3::Y * 1.4, yaw, pitch: -0.08, fov_y: 60f32.to_radians() };
        let at = f + fwd * 2.6;
        let feet = Vec3::new(at.x, ground.floor(at.x, at.y + 1.0, at.z), at.z);
        let model = char_model(feet, yaw + std::f32::consts::PI);
        let bind = ch.bind_world();
        shot_with(&w, &cam, out, &[(&ch, bind.clone(), model)]);
        // The same with the right elbow bent: proves bones drive the right vertices.
        let mut local = ch.skel.bind_local.clone();
        if let (Some(ua), Some(fa), Some(hd)) = (ch.skel.find("NPC R UpperArm [RUar]"), ch.skel.find("NPC R Forearm [RLar]"), ch.skel.find("NPC R Hand [RHnd]")) {
            // Bend about the axis the arm itself defines, toward the front (+Y), by 80 degrees.
            let p = |i: usize| bind[i].w_axis.truncate();
            let axis = (p(fa) - p(ua)).cross(p(hd) - p(fa)).normalize_or(Vec3::X);
            let wf = bind[fa];
            let bend = |ang: f32| {
                let r = glam::Mat4::from_axis_angle(axis, ang);
                let rot_only = |m: glam::Mat4| glam::Mat4::from_mat3(glam::Mat3::from_mat4(m));
                rot_only(wf).inverse() * r * rot_only(wf)
            };
            let hand_y = |ang: f32| {
                let mut l = ch.skel.bind_local.clone();
                l[fa] *= bend(ang);
                ch.skel.world(&l)[hd].w_axis.y
            };
            let ang = if hand_y(1.4) > hand_y(-1.4) { 1.4 } else { -1.4 };
            local[fa] *= bend(ang);
        }
        let bent = ch.skel.world(&local);
        shot_with(&w, &cam, &out.replace(".png", "-elbow.png"), &[(&ch, bent, model)]);
    }
    // He fights back: scripted fights through the same tick the window runs.
    let f0 = body.feet(1.0);
    ok &= fight_check::run(&data, &arch, &w, &ground, f0, start_yaw(&w, f0), a.shot.as_deref());
    std::process::exit(if ok { 0 } else { 1 });
}

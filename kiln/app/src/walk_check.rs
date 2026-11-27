use crate::{world, Body, Collision, Ground, Vec3, DT, FLAG_JUMP, FLAG_SPRINT};

/// Scripted movement checks on the real Riverwood geometry. Prints PASS/FAIL per check.
pub(crate) fn walk_test(w: &world::WorldData, g: &Collision, start: &Body) -> bool {
    let mut fails = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        if !ok { fails += 1; }
    };
    // Every scripted step also checks the invariant: feet never sink below the terrain.
    let sunk = std::cell::Cell::new(0f32);
    let run_f = |b: &mut Body, secs: f32, mx: f32, mz: f32, yaw: f32, flags: u32| -> (f32, f32) {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for _ in 0..(secs / DT) as usize {
            b.tick(g, mx, mz, yaw, flags);
            lo = lo.min(b.cur.y);
            hi = hi.max(b.cur.y);
            if let Some(t) = g.terrain(b.cur.x, b.cur.z) {
                sunk.set(sunk.get().max(t - b.cur.y));
            }
        }
        (lo, hi)
    };
    let run = |b: &mut Body, secs: f32, mx: f32, mz: f32, yaw: f32| run_f(b, secs, mx, mz, yaw, 0);
    let yaw_toward = |from: Vec3, to: Vec3| -> f32 { let d = to - from; (-d.x).atan2(-d.z) };

    // 1. Standing still.
    let mut b = Body::new(g, start.cur.x, start.cur.z);
    let y0 = b.cur.y;
    let (lo, hi) = run(&mut b, 3.0, 0.0, 0.0, 0.0);
    check(y0.is_finite() && hi - lo < 0.02 && (b.cur.y - y0).abs() < 0.02, format!("standing still at spawn keeps height {y0:.2} (range {:.3})", hi - lo));

    // 2. Walking around the village stays on the ground.
    let mut b = Body::new(g, start.cur.x, start.cur.z);
    let mut worst = 0f32;
    for k in 0..8 {
        for _ in 0..15 {
            b.tick(g, 0.0, 1.0, k as f32 * 0.8, FLAG_SPRINT);
            let floor = g.floor(b.cur.x, b.cur.y, b.cur.z);
            if b.cur.on_ground > 0.5 { worst = worst.max((b.cur.y - floor).abs()); }
        }
    }
    check(worst < 0.05, format!("walking 4 s around the village stays on the ground (worst gap {worst:.3} m)"));

    // 2b. You can leave the spawn point: sprint out along eight headings.
    let mut open = Vec::new();
    for k in 0..8 {
        let mut b = Body::new(g, start.cur.x, start.cur.z);
        b.set(Vec3::new(start.cur.x, start.cur.y, start.cur.z));
        let yaw = k as f32 * std::f32::consts::TAU / 8.0;
        run_f(&mut b, 4.0, 0.0, 1.0, yaw, FLAG_SPRINT);
        open.push(Vec3::new(b.cur.x - start.cur.x, 0.0, b.cur.z - start.cur.z).length());
    }
    let free = open.iter().filter(|d| **d > 8.0).count();
    check(free >= 3, format!("from spawn, {free} of 8 headings get more than 8 m in 4 s of sprinting (distances {:?})", open.iter().map(|d| d.round() as i32).collect::<Vec<_>>()));

    // 3. A house wall stops you.
    let is_house = |m: &str| m.contains("farmhouse") && !["fence", "stair", "lumber", "plank", "porch", "ramp", "wall", "roof", "door", "post"].iter().any(|k| m.contains(k));
    let house = w.placed.iter().filter(|p| is_house(&p.model)).max_by(|a, b| {
        let fa = (a.hi.x - a.lo.x) * (a.hi.y - a.lo.y);
        let fb = (b.hi.x - b.lo.x) * (b.hi.y - b.lo.y);
        fa.partial_cmp(&fb).unwrap()
    });
    match house {
        Some(h) => {
            let centre = h.m.transform_point3((h.lo + h.hi) * 0.5);
            let half = (h.hi - h.lo).truncate().min_element() * 0.5 * kiln_formats::UNIT_M;
            let half_max = (h.hi - h.lo).truncate().max_element() * 0.5 * kiln_formats::UNIT_M;
            // Approach from eight sides; at least one has a clear path up to the wall.
            let mut best: Option<(f32, f32, f32, Vec3, f32)> = None; // (moved, final distance, drift, where, yaw)
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                let dir = Vec3::new(a.cos(), 0.0, a.sin());
                let from = centre + dir * (half_max + 6.0);
                let Some(ground) = g.terrain(from.x, from.z) else { continue };
                let mut b = Body::new(g, from.x, from.z);
                b.set(Vec3::new(from.x, ground, from.z)); // on the ground, not on whatever is highest
                let start_pos = Vec3::new(from.x, 0.0, from.z);
                let yaw = yaw_toward(start_pos, Vec3::new(centre.x, 0.0, centre.z));
                run(&mut b, 6.0, 0.0, 1.0, yaw);
                let before = Vec3::new(b.cur.x, 0.0, b.cur.z);
                run(&mut b, 1.0, 0.0, 1.0, yaw);
                let drift = (Vec3::new(b.cur.x, 0.0, b.cur.z) - before).length();
                let moved = (before - start_pos).length();
                let d = Vec3::new(b.cur.x - centre.x, 0.0, b.cur.z - centre.z).length();
                if best.is_none_or(|bb| moved > bb.0) {
                    best = Some((moved, d, drift, Vec3::new(b.cur.x, b.cur.y, b.cur.z), yaw));
                }
            }
            let (moved, d, drift, at, ay) = best.unwrap_or((0.0, 0.0, 1.0, Vec3::ZERO, 0.0));
            // Held by a wall: a point half a metre further on gets pushed back.
            let ahead = at + Vec3::new(-ay.sin(), 0.0, -ay.cos()) * 0.5;
            let wall_ahead = g.collide(ahead.x, at.y, ahead.z, 0.4) != (ahead.x, ahead.z);
            let _ = half;
            check(moved > 3.0 && drift < 0.15 && wall_ahead, format!("walking up to {} from its clearest side: moves {moved:.1} m, stops against a wall (wall ahead: {wall_ahead}, {d:.1} m from its box centre, drift {drift:.2} m) at ({:.1}, {:.1}, {:.1}) yaw {:.0}", h.model, at.x, at.y, at.z, ay.to_degrees()));
        }
        None => check(false, "no farmhouse found to walk into".into()),
    }

    // 4 and 5. The bridge: on the deck you stay on it; under it you stay under.
    match w.placed.iter().find(|p| p.model.contains("bridge") && !p.model.contains("rope")) {
        Some(br) => {
            let centre = br.m.transform_point3((br.lo + br.hi) * 0.5);
            let ext = br.hi - br.lo;
            let long = if ext.x >= ext.y { Vec3::X } else { Vec3::Y };
            let along = br.m.transform_vector3(long).with_y(0.0).normalize();
            let surfaces = g.surfaces_at(centre.x, centre.z);
            let deck = surfaces.first().copied().unwrap_or(f32::NAN);
            let bed = surfaces.last().copied().unwrap_or(f32::NAN);
            println!("     {} at ({:.1}, {:.1}): surfaces {:?}", br.model, centre.x, centre.z, surfaces.iter().map(|s| (s * 10.0).round() / 10.0).collect::<Vec<_>>());
            let mut b = Body::new(g, centre.x, centre.z);
            b.set(Vec3::new(centre.x, deck, centre.z));
            let yaw = yaw_toward(Vec3::ZERO, along);
            let (lo, _) = run(&mut b, 2.0, 0.0, 1.0, yaw);
            check(lo > (deck + bed) * 0.5, format!("crossing the bridge deck stays on it, never dropping toward the riverbed (deck {deck:.1}, lowest {lo:.1}, bed {bed:.1})"));
            if deck - bed > 2.5 {
                let mut b = Body::new(g, centre.x, centre.z);
                b.set(Vec3::new(centre.x, bed, centre.z));
                let side = Vec3::new(-along.z, 0.0, along.x);
                let (_, hi) = run(&mut b, 2.0, 0.0, 1.0, yaw_toward(Vec3::ZERO, side));
                check(hi < deck - 1.5, format!("walking under the bridge stays under (bed {bed:.1}, highest {hi:.1}, deck {deck:.1})"));
            } else {
                println!("     (no room under this bridge to test)");
            }
        }
        None => check(false, "no bridge found".into()),
    }

    // 6. Jumping comes back down to the same ground.
    let mut b = Body::new(g, start.cur.x, start.cur.z);
    let y0 = b.cur.y;
    b.tick(g, 0.0, 0.0, 0.0, FLAG_JUMP);
    let (_, hi) = run(&mut b, 1.5, 0.0, 0.0, 0.0);
    check(hi - y0 > 0.6 && (b.cur.y - y0).abs() < 0.02, format!("a jump rises {:.2} m and lands where it started", hi - y0));

    // 6b. Stairs: walking at a staircase takes you up it.
    let stairs: Vec<&world::Placed> = w.placed.iter().filter(|p| p.model.contains("stair")).take(8).collect();
    let mut best_climb = (0f32, String::new(), Vec3::ZERO, 0f32);
    let mut climbed_ok = 0;
    for st in &stairs {
        let mut this_best = 0f32;
        let centre = st.m.transform_point3((st.lo + st.hi) * 0.5);
        let reach = (st.hi - st.lo).truncate().max_element() * 0.5 * kiln_formats::UNIT_M;
        // Approach along the staircase's own axes, the way a player walks up it.
        let lx = st.m.transform_vector3(Vec3::X).with_y(0.0).normalize();
        let ly = st.m.transform_vector3(Vec3::Y).with_y(0.0).normalize();
        let ext = (st.hi - st.lo) * kiln_formats::UNIT_M * 0.5;
        for (axis, half_len) in [(lx, ext.x), (-lx, ext.x), (ly, ext.y), (-ly, ext.y)] {
            let _ = reach;
            let from = centre - axis * (half_len + 1.0);
            let Some(ground) = g.terrain(from.x, from.z) else { continue };
            let mut b = Body::new(g, from.x, from.z);
            b.set(Vec3::new(from.x, ground.max(g.floor(from.x, ground, from.z)), from.z));
            let base = b.cur.y;
            let yaw = yaw_toward(Vec3::new(from.x, 0.0, from.z), Vec3::new(centre.x, 0.0, centre.z));
            let (_, hi) = run(&mut b, 5.0, 0.0, 1.0, yaw);
            this_best = this_best.max(hi - base);
            if hi - base > best_climb.0 {
                best_climb = (hi - base, format!("{} from ({:.1}, {:.1}) yaw {:.0}", st.model, from.x, from.z, yaw.to_degrees()), from, yaw);
            }
        }
        let c = st.m.transform_point3((st.lo + st.hi) * 0.5);
        if this_best >= 0.4 { climbed_ok += 1; }
        println!("     {} at ({:.1}, {:.1}, {:.1}), {:.1} m tall: best climb {this_best:.2} m", st.model, c.x, c.y, c.z, (st.hi.z - st.lo.z) * kiln_formats::UNIT_M);
    }
    check(best_climb.0 > 2.0 && climbed_ok * 4 >= stairs.len() * 3, format!("walking up staircases along their own axes: {climbed_ok} of {} climb at least 0.4 m, best {:.2} m ({})", stairs.len(), best_climb.0, best_climb.1));

    // 6c. Climbing the best staircase, the camera glides: per-frame eye moves stay small.
    {
        let (from, yaw) = (best_climb.2, best_climb.3);
        let mut b = Body::new(g, from.x, from.z);
        let ground = g.terrain(from.x, from.z).unwrap_or(b.cur.y);
        b.set(Vec3::new(from.x, ground.max(g.floor(from.x, ground, from.z)), from.z));
        let (mut feet_jump, mut eye_jump) = (0f32, 0f32);
        let (start_y, mut climb_frames) = (b.cur.y, 0usize);
        for _ in 0..(5.0 / DT) as usize {
            let before = b.cur.y;
            b.tick(g, 0.0, 1.0, yaw, 0);
            feet_jump = feet_jump.max((b.cur.y - before).abs());
            if b.cur.y - start_y < best_climb.0 - 0.05 { climb_frames += 1; }
            eye_jump = eye_jump.max((b.eye(1.0).y - b.eye(0.0).y).abs());
        }
        let steady = best_climb.0 / climb_frames.max(1) as f32;
        check(eye_jump < steady * 1.5 && eye_jump < feet_jump * 0.6, format!("climbing stairs the camera glides: biggest per-frame camera move {eye_jump:.3} m, steady climb {steady:.3} m per frame, feet jump {feet_jump:.3} m"));
    }

    // 7. Sprint 20 s at the nearest steep mountainside.
    let slope = |x: f32, z: f32| -> f32 {
        match (g.terrain(x + 1.0, z), g.terrain(x - 1.0, z), g.terrain(x, z + 1.0), g.terrain(x, z - 1.0)) {
            (Some(a), Some(b), Some(c), Some(d)) => (((a - b) / 2.0).powi(2) + ((c - d) / 2.0).powi(2)).sqrt(),
            _ => 0.0,
        }
    };
    let mut target = None;
    'search: for r in (20..150).step_by(5) {
        for k in 0..36 {
            let a = k as f32 / 36.0 * std::f32::consts::TAU;
            let (x, z) = (start.cur.x + a.cos() * r as f32, start.cur.z + a.sin() * r as f32);
            if slope(x, z) > 1.2 {
                target = Some(Vec3::new(x, 0.0, z));
                break 'search;
            }
        }
    }
    match target {
        Some(t) => {
            // Start on open ground 12 m short of the slope, on the side facing the village.
            let back = (Vec3::new(start.cur.x, 0.0, start.cur.z) - t).normalize_or(Vec3::X);
            let from = t + back * 12.0;
            let ground = g.terrain(from.x, from.z).unwrap_or(0.0);
            let mut b = Body::new(g, from.x, from.z);
            b.set(Vec3::new(from.x, ground, from.z));
            let base = ground;
            let mut climbed = 0f32;
            for _ in 0..20 {
                let yaw = yaw_toward(Vec3::new(b.cur.x, 0.0, b.cur.z), t);
                let (_, hi) = run_f(&mut b, 1.0, 0.0, 1.0, yaw, FLAG_SPRINT | FLAG_JUMP);
                climbed = climbed.max(hi - base);
            }
            let dist = Vec3::new(b.cur.x - t.x, 0.0, b.cur.z - t.z).length();
            check(b.cur.y.is_finite(), format!("20 s sprinting and jumping at the mountainside {:.0} m away: ends {dist:.0} m from the slope, highest {climbed:.1} m above where it started", (t - Vec3::new(start.cur.x, 0.0, start.cur.z)).length()));
        }
        None => check(false, "no steep slope found near spawn".into()),
    }

    check(sunk.get() < 0.05, format!("across every scripted step, feet never sank below the terrain (worst {:.3} m)", sunk.get()));

    println!("{}", if fails == 0 { "ALL PASS" } else { "SOME FAILED" });
    fails == 0
}

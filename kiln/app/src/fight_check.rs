//! Scripted fights against the bandit on Riverwood's ground, through the same `fight::tick` the
//! window runs. A scripted player stands, moves, guards and swings exactly as the mouse would.
use crate::collision::Collision;
use crate::fight::{self, Event, You};
use crate::gpu::{self, Camera, Gpu};
use crate::tuning::Tuning;
use crate::{body, player_body, sword, to_local, Bandit, Body, DT};
use glam::{Mat4, Vec3};
use kiln_core::ai::Plan;
use kiln_core::player::Ground;
use kiln_core::swing::{guard, CutAim, CutSide, Footwork, Phase, Pose, Swing};

/// The scripted player's hands and feet for one tick.
#[derive(Clone, Copy, Default)]
struct Input {
    mx: f32,
    mz: f32,
    block: bool,
    /// Press the primary button with this flick (None: no flick). Released at once unless `hold`.
    cut: Option<Option<CutSide>>,
    /// Keep the primary button down (an overhead).
    hold: bool,
    /// Middle mouse: the jab.
    jab: bool,
}

struct Player {
    body: Body,
    swing: Swing,
    aim: CutAim,
    last: Pose,
    landed: bool,
    block: bool,
    held: bool,
    yaw: f32,
}

/// One drawn moment of the fight.
struct Frame {
    you: (Vec<Mat4>, Vec3, f32, Mat4),
    him: (Vec<Mat4>, Vec3, f32, Mat4),
}

struct Arena<'a> {
    b: Bandit,
    ground: &'a Collision,
    f0: Vec3,
    yaw0: f32,
    tune: Tuning,
}

fn floor(g: &Collision, p: Vec3) -> Vec3 {
    Vec3::new(p.x, g.floor(p.x, p.y + 1.0, p.z), p.z)
}

impl Arena<'_> {
    /// You at the spawn point facing the inn, him `dist` metres ahead facing you, with a fresh
    /// fight seeded `seed`.
    fn stage(&mut self, dist: f32, seed: u32, tune: Tuning) -> Player {
        self.tune = tune;
        let fwd = Vec3::new(-self.yaw0.sin(), 0.0, -self.yaw0.cos());
        let you = floor(self.ground, self.f0);
        let home = floor(self.ground, you + fwd * dist);
        let his_yaw = self.yaw0 + std::f32::consts::PI;
        self.b.home = home;
        self.b.yaw = his_yaw;
        self.b.fight.as_mut().unwrap().stage(home, his_yaw, seed);
        fight::restart(&mut self.b, self.ground, &self.tune);
        let mut body = Body::at(self.ground, you.x, you.y, you.z);
        body.streaming = true;
        self.tune.apply_to(&mut body.tune);
        let mut swing = Swing::new();
        swing.tune = self.tune.swing;
        let b = &mut self.b;
        let eye = to_local(b.rd.origin, body.eye(1.0));
        let basis = sword::view_basis(self.yaw0, 0.0);
        let avatar = b.player.as_mut().unwrap();
        avatar.reset();
        for _ in 0..60 { avatar.tick(self.ground, you, self.yaw0, true, DT); }
        let hand = avatar.motion_target(you, b.rd.origin, eye, basis, &swing, guard(), guard(), 0.0);
        b.sword.teleport(&mut b.rd, hand);
        b.carry = Default::default();
        let last = sword::unplace(eye, basis, hand.0, hand.1);
        Player { body, swing, aim: CutAim::default(), last, landed: false, block: false, held: false, yaw: self.yaw0 }
    }

    fn fight(&self) -> &fight::Fight {
        self.b.fight.as_ref().unwrap()
    }

    fn dist(&self, p: &Player) -> f32 {
        let his = self.fight().foe.walker.feet(1.0);
        let you = p.body.feet(1.0);
        Vec3::new(his.x - you.x, 0.0, his.z - you.z).length()
    }

    /// One tick: the scripted input, your feet, then the shared fight tick.
    fn step(&mut self, p: &mut Player, inp: Input) -> Vec<Event> {
        if inp.block != p.block {
            p.swing.set_block(inp.block, p.last);
            p.block = inp.block;
        }
        if let Some(side) = inp.cut {
            p.swing.primary_with_flick(p.last, Footwork::Standing, side);
            if inp.hold { p.held = true; } else { p.swing.release_primary(); }
        }
        if inp.jab { p.swing.thrust_press(p.last); }
        if p.held && !inp.hold {
            p.swing.release_primary();
            p.held = false;
        }
        // Keep your eyes on him, as a player does.
        let his = self.fight().foe.walker.feet(1.0);
        let you = p.body.feet(1.0);
        let d = his - you;
        if d.length() > 0.05 { p.yaw = (-d.x).atan2(-d.z); }
        p.body.tick(self.ground, inp.mx, inp.mz, p.yaw, 0);
        let mut you = You { body: &mut p.body, swing: &mut p.swing, cut_aim: &mut p.aim, last_pose: &mut p.last, landed: &mut p.landed, cam_yaw: p.yaw, cam_pitch: 0.0, sprint_held: false };
        fight::tick(&mut self.b, &mut you, self.ground, &self.tune, DT)
    }

    fn frame(&self, p: &Player) -> Frame {
        let b = &self.b;
        let (g, q) = b.sword.pose(&b.rd, 1.0);
        let feet = p.body.feet(1.0);
        let yaw = player_body::heading(p.aim.render(sword::view_basis(p.yaw, 0.0), 1.0));
        let (pose, _) = b.player.as_ref().unwrap().pose(feet, yaw, b.rd.origin, g, q, 1.0);
        let f = self.fight();
        let (his, his_feet, his_yaw) = f.draw_pose(&b.rd, 1.0);
        let (hg, hq) = f.foe.sword.pose(&b.rd, 1.0);
        Frame { you: (pose, feet, yaw, sword::mesh_model(b.rd.model(), g, q)), him: (his, his_feet, his_yaw, sword::mesh_model(b.rd.model(), hg, hq)) }
    }

    /// His body's centre of mass: height above his feet, and how far it strays from the pose
    /// it is told to follow (m).
    fn balance(&self) -> (f32, f32) {
        let rd = &self.b.rd;
        let com = rd.phys.bodies[rd.com_body].x;
        let feet = to_local(rd.origin, self.fight().foe.walker.feet(1.0));
        let want = self.fight().targets()[rd.com_body].0;
        (com.z - feet.z, (com - want).len())
    }
}

/// Films the fight from the side, tiled four across.
/// `orbit` turns the camera from the side (0) toward your back; None films from your own eye.
fn film(w: &crate::world::WorldData, arena: &mut Arena, frames: &[Frame], out: &str, orbit: Option<f32>) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).expect("no GPU adapter");
    let mut g = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    g.upload(w);
    let b = &mut arena.b;
    let mesh = &b.sword_mesh;
    let yours: Vec<usize> = mesh.parts.iter().map(|(v, i, t, a, two)| g.add_dynamic(v, i, t, *a, *two)).collect();
    b.player.as_mut().unwrap().upload(&mut g);
    b.fight.as_mut().unwrap().upload(&mut g, mesh);
    let (fw, fh) = (640, 400);
    let mut shots = Vec::new();
    for f in frames {
        let avatar = b.player.as_ref().unwrap();
        avatar.draw(&g, &f.you.0, f.you.1, f.you.2, orbit.is_none(), false);
        let foe = &b.fight.as_ref().unwrap().foe;
        foe.anim.draw(&g, &f.him.0, f.him.1, f.him.2, false, false);
        for (k, id) in yours.iter().enumerate() { g.update_dynamic(*id, &mesh.parts[k].0, f.you.3); }
        for (k, id) in foe.sword_ids.iter().enumerate() { g.update_dynamic(*id, &mesh.parts[k].0, f.him.3); }
        let cam = match orbit {
            Some(orbit) => {
                let mid = (f.you.1 + f.him.1) * 0.5;
                let across = (f.him.1 - f.you.1).with_y(0.0).normalize_or(Vec3::X);
                let side = Vec3::new(across.z, 0.0, -across.x);
                let eye = mid + (side * orbit.cos() - across * orbit.sin()) * 2.8 + Vec3::Y * 1.35;
                let to = mid + Vec3::Y * 1.0 - eye;
                Camera { pos: eye, yaw: (-to.x).atan2(-to.z), pitch: (to.y / to.length()).asin(), fov_y: 55f32.to_radians() }
            }
            None => {
                let eye = player_body::first_eye(f.you.1 + Vec3::Y * crate::EYE, f.you.2, -0.05);
                let eye = avatar.clear_collar(eye, f.you.2, &f.you.0, f.you.1, f.you.2);
                Camera { pos: eye, yaw: f.you.2, pitch: -0.05, fov_y: 70f32.to_radians() }
            }
        };
        shots.push(g.capture(&cam, fw, fh));
    }
    let (img, tw, th) = gpu::tile(&shots, fw, fh, (shots.len() as u32).min(4));
    gpu::write_png(std::path::Path::new(out), tw, th, &img).expect("write film strip");
    println!("kiln: wrote {out} ({} frames)", frames.len());
}

fn verdict(pass: bool) -> &'static str { if pass { "PASS" } else { "FAIL" } }

/// Both fighters loaded fresh from the install: nothing carried over from an earlier fight.
fn build(arch: &kiln_formats::bsa::Archives, ground: &Collision, f0: Vec3, yaw0: f32, base: &Tuning) -> Bandit {
    let ch = body::Character::load(arch, crate::SKELETON, &crate::BANDIT).expect("bandit");
    let rag = kiln_formats::nif::ragdoll(&arch.read(crate::SKELETON).ok().flatten().expect("skeleton")).expect("ragdoll");
    let home = floor(ground, f0 + Vec3::new(-yaw0.sin(), 0.0, -yaw0.cos()) * 3.0);
    let his_yaw = yaw0 + std::f32::consts::PI;
    let mut rd = Bandit::stand_up(&ch, &rag, home, his_yaw, &base.stance);
    let sword_mesh = body::Prop::load(arch, crate::SWORD, &["Scb"]).expect("sword mesh");
    let player = player_body::PlayerBody::load(arch).expect("player");
    let sword = sword::Sword::attach(&mut rd, (kiln_core::m::V3::ZERO, kiln_core::m::Q::ID), &base.sword);
    let mut fight = fight::Fight::load(arch, ground, home, his_yaw, base, 1).expect("fighting bandit");
    fight.install(&mut rd, ground, sword.body, base);
    Bandit { ch, rag, rd, ids: Vec::new(), home, yaw: his_yaw, sword, carry: Default::default(), sword_mesh, sword_ids: Vec::new(), player: Some(player), fight: Some(fight) }
}

/// The heading nearest `yaw` along which `len` metres of open, even ground lie ahead of `from`:
/// he has no way around a rock or a fence yet, so the scripted fights are staged in the open.
fn clear_heading(ground: &Collision, from: Vec3, yaw: f32, len: f32) -> f32 {
    let open = |a: f32| {
        let fwd = Vec3::new(-a.sin(), 0.0, -a.cos());
        let mut prev = floor(ground, from).y;
        (1..=(len / 0.2) as usize).all(|i| {
            let p = floor(ground, Vec3::new(from.x, prev, from.z) + fwd * (i as f32 * 0.2));
            let even = (p.y - prev).abs() < 0.12;
            prev = p.y;
            even && ground.collide(p.x, p.y, p.z, 0.5) == (p.x, p.z)
        })
    };
    (0..36).map(|k| yaw + if k % 2 == 0 { 1.0 } else { -1.0 } * ((k + 1) / 2) as f32 * 0.175).find(|&a| open(a)).unwrap_or(yaw)
}

/// Runs every scripted fight. `shot` writes film strips beside it.
pub fn run(arch: &kiln_formats::bsa::Archives, w: &crate::world::WorldData, ground: &Collision, f0: Vec3, yaw0: f32, shot: Option<&str>) -> bool {
    let base = Tuning::default();
    let t0 = std::time::Instant::now();
    let yaw0 = clear_heading(ground, f0, yaw0, 7.0);
    let mut a = Arena { b: build(arch, ground, f0, yaw0, &base), ground, f0, yaw0, tune: base };
    println!("kiln: fight: bandit fighter loaded in {:.1} s", t0.elapsed().as_secs_f32());
    let mut ok = true;
    if std::env::var("KILN_FIGHT_PROBE").is_ok() {
        use kiln_core::ai::Attack;
        let still = { let mut t = base; t.fight.walk = 0.0; t.fight.ai.rest_min = 99.0; t.fight.ai.rest_max = 99.0; t.fight.ai.block_chance = 0.0; t.fight.ai.evade_chance = 0.0; t };
        // Your attacks on him standing still, for comparison with his on you.
        for (name, cut, jab, hold) in [("left", Some(Some(CutSide::Left)), false, 0), ("right", Some(Some(CutSide::Right)), false, 0), ("down", Some(Some(CutSide::Down)), false, 0), ("jab", None, true, 0), ("overhead", Some(None), false, 32)] {
            for d in [1.0f32, 1.2, 1.4] {
                let mut p = a.stage(d, 9, still);
                for _ in 0..20 { a.step(&mut p, Input::default()); }
                let (mut best, mut part, mut tip) = (0f32, String::new(), 0f32);
                for k in 0..90 {
                    a.step(&mut p, Input { cut: if k == 0 { cut } else { None }, jab: jab && k == 0, hold: k < hold, ..Input::default() });
                    if p.swing.striking() { tip = tip.max(a.b.sword.tip_speed(&a.b.rd)); }
                    if let Some((_, j, _)) = a.b.sword.contact(&a.b.rd) { if j.len() > best { best = j.len(); part = a.fight().last_blow.as_ref().map(|b| b.1.clone()).unwrap_or_default(); } }
                }
                println!("     probe yours {name} at {d:.1} m: tip {tip:.1} m/s, strongest contact {best:.1} N·s on {part}, his health {:.1}", a.fight().foe.health.hp);
            }
        }
        for block in [false, true] {
            for attack in [Attack::Cut(CutSide::Left), Attack::Cut(CutSide::Right), Attack::Cut(CutSide::Down), Attack::Thrust, Attack::Overhead] {
                for d in [1.0f32, 1.2, 1.4] {
                    let mut p = a.stage(d, 9, still);
                    for _ in 0..20 { a.step(&mut p, Input { block, ..Input::default() }); }
                    a.b.fight.as_mut().unwrap().order = Some((attack, if attack == Attack::Overhead { 0.5 } else { 0.0 }));
                    let (mut tip, mut clash, mut first) = (0f32, 0f32, None);
                    let hp0 = a.fight().you.hp;
                    let mut frames = Vec::new();
                    let mut phases = String::new();
                    for k in 0..150 {
                        a.step(&mut p, Input { block, ..Input::default() });
                        let f = a.fight();
                        if f.foe.swing.striking() { tip = tip.max(f.foe.sword.tip_speed(&a.b.rd)); }
                        clash = clash.max(f.clash_impulse(&a.b.rd));
                        if first.is_none() { if let Some(b) = &f.last_blow { first = Some((k, b.1.clone(), b.2)); } }
                        if k % 6 == 0 { phases += &format!("{:?} ", f.foe.swing.phase).replace("heavy: ", "").replace("Windup", "W").replace("Strike", "S"); }
                        if k % 3 == 0 && f.foe.swing.phase != Phase::Guard && frames.len() < 16 { frames.push(a.frame(&p)); }
                    }
                    println!("     probe {attack:?} at {d:.1} m, guard {block}: tip {tip:.1} m/s, clash {clash:.1}, first blow {first:?}, health lost {:.1}, dist now {:.2}; {phases}", hp0 - a.fight().you.hp, a.dist(&p));
                    if let (Some(out), true) = (shot, d == 1.2) {
                        film(w, &mut a, &frames, &out.replace(".png", &format!("-probe-{attack:?}-{block}.png").replace(['(', ')'], "")), Some(1.0));
                    }
                }
            }
        }
    }
    let ai = base.fight.ai;
    let max = base.fight.damage.max;
    let tune_with = |f: &dyn Fn(&mut Tuning)| { let mut t = base; f(&mut t); t };

    // 1. He closes from six metres to his fighting distance on his own feet, upright, his
    //    physical body following his moves.
    {
        let mut p = a.stage(6.0, 101, base);
        let start = a.fight().foe.walker.feet(1.0);
        let (mut reached, mut closest, mut stray, mut low) = (None, f32::MAX, 0f32, f32::MAX);
        for k in 0..300 {
            a.step(&mut p, Input::default());
            let d = a.dist(&p);
            if reached.is_none() && d <= ai.engage + 0.35 { reached = Some(k); }
            closest = closest.min(d);
            let (h, s) = a.balance();
            stray = stray.max(s);
            low = low.min(h);
            if std::env::var("KILN_FIGHT_TRACE").is_ok() && k % 30 == 0 {
                let f = a.fight();
                let w = f.foe.walker.cur;
                println!("     {k}: dist {d:.2} plan {:?} act {:?} v {:.2},{:.2} yaw {:.2} ground {}", f.foe.brain.plan, f.foe.act, w.vx, w.vz, f.foe.yaw, w.on_ground);
            }
        }
        let walked = (a.fight().foe.walker.feet(1.0) - start).with_y(0.0).length();
        let pass = reached.is_some_and(|k| k < 240) && closest > 0.8 && stray < 0.2 && low > 0.7 && walked > 3.0;
        println!("{} he approaches: from 6.0 m he walks {walked:.2} m and reaches {:.2} m in {}, never closer than {closest:.2} m; his body stays within {stray:.3} m of its pose and its centre at least {low:.2} m up", verdict(pass), ai.engage + 0.35, reached.map(|k| format!("{:.2} s", k as f32 * DT)).unwrap_or("more than 5 s".into()));
        ok &= pass;
    }

    // 2. Your held guard stops his cuts: his blade meets yours and you lose nothing.
    let mut guard_frames = Vec::new();
    {
        let t = tune_with(&|t| { t.fight.ai.heavy_chance = 0.3; t.fight.ai.thrust_chance = 0.0; t.fight.ai.rest_min = 0.5; t.fight.ai.rest_max = 0.9; });
        let mut p = a.stage(2.0, 202, t);
        let (mut strikes, mut stopped, mut landed) = (0, 0, 0);
        let mut counted = false;
        for k in 0..900 {
            let was = a.fight().foe.swing.striking();
            let ev = a.step(&mut p, Input { block: k > 5, ..Input::default() });
            let f = a.fight();
            let now = f.foe.swing.striking();
            if now && !was { strikes += 1; counted = false; }
            // Stopped: blade on blade sent his committed strike back (a rebound, or a heavy's bite).
            if was && !counted && ev.iter().any(|e| matches!(e, Event::Clash { .. })) && (f.foe.swing.phase == Phase::Rebound || f.foe.swing.heavy()) { stopped += 1; counted = true; }
            landed += ev.iter().filter(|e| matches!(e, Event::Landed { yours: false, .. })).count();
            if shot.is_some() && k % 4 == 0 && guard_frames.len() < 12 && (f.foe.swing.phase != Phase::Guard || !guard_frames.is_empty()) { guard_frames.push(a.frame(&p)); }
            if strikes >= 4 && !now { break; }
        }
        let hp = a.fight().you.hp;
        // A strike can also fall short when you drift apart; what matters is that none gets through.
        let pass = strikes >= 3 && stopped >= 2 && landed == 0 && hp == max;
        println!("{} your raised guard stops his cuts and overheads (thrusts left out: one can slip under a high guard): of {strikes} strikes, {stopped} are stopped by your blade, {landed} land, the rest fall short; your health {hp:.0}/{max:.0}", verdict(pass));
        ok &= pass;
    }

    // 3. Unguarded, his attack lands and costs you health.
    let mut hit_frames = Vec::new();
    {
        let t = tune_with(&|t| { t.fight.damage.max = 100_000.0; });
        let mut p = a.stage(2.0, 303, t);
        let big = t.fight.damage.max;
        let (mut first, mut after, mut strikes, mut hurting) = (None, 0, 0, 0);
        let mut hp = big;
        for k in 0..900 {
            let was = a.fight().foe.swing.striking();
            let ev = a.step(&mut p, Input::default());
            if a.fight().foe.swing.striking() && !was { strikes += 1; }
            let now = a.fight().you.hp;
            if now < hp { hurting += 1; }
            if shot.is_some() && after < 12 && k % 4 == 0 {
                hit_frames.push(a.frame(&p));
                if first.is_none() && hit_frames.len() > 9 { hit_frames.remove(0); }
            }
            if first.is_some() { after += 1; }
            if let (true, Some(Event::Landed { strength, .. }), true) = (first.is_none(), ev.iter().find(|e| matches!(e, Event::Landed { yours: false, .. })), now < hp) {
                first = Some((k, *strength, big - now, a.fight().last_blow.as_ref().map(|b| b.1.clone()).unwrap_or_default()));
            }
            hp = now;
        }
        let pass = first.is_some() && hurting >= 2;
        println!("{} unguarded, his attacks land and cost you health: {}; over 15 s {hurting} of his {strikes} strikes hurt you, {:.0} health in all", verdict(pass), first.map(|(k, s, lost, part)| format!("the first after {:.2} s on your {}, strength {s:.2}, {lost:.1} health", k as f32 * DT, part.trim_start_matches("your "))).unwrap_or("he never landed in 15 s".into()), big - hp);
        ok &= pass;
    }

    // 4. He blocks a share of your swings: you press in and cut at him for 20 s.
    {
        let t = tune_with(&|t| { t.fight.damage.max = 100_000.0; });
        let mut p = a.stage(1.6, 404, t);
        let sides = [Some(CutSide::Left), Some(CutSide::Right), Some(CutSide::Down), Some(CutSide::Right), Some(CutSide::Left), None];
        let (mut swings, mut blocked, mut landed) = (0usize, 0usize, 0usize);
        let mut outcome = None;
        for _ in 0..1200 {
            let d = a.dist(&p);
            let ready = p.swing.phase == Phase::Guard;
            let inp = Input { mz: if d > 1.45 { 0.6 } else { 0.0 }, cut: (ready && d < 1.7).then(|| sides[swings % sides.len()]), ..Input::default() };
            if inp.cut.is_some() { swings += 1; outcome = None; }
            let was = p.swing.striking();
            let ev = a.step(&mut p, inp);
            let guarded = a.fight().foe.swing.block_engaged();
            for e in &ev {
                match e {
                    Event::Clash { .. } if was && guarded && outcome.is_none() => { outcome = Some(false); blocked += 1; }
                    Event::Landed { yours: true, .. } if outcome.is_none() => { outcome = Some(true); landed += 1; }
                    _ => {}
                }
            }
        }
        let tally = a.fight().foe.brain.tally;
        let share = blocked as f32 / swings.max(1) as f32;
        let pass = swings >= 8 && share >= 0.15 && share <= 0.85 && landed >= 1 && tally.blocks >= 1;
        println!("{} he blocks a share of your swings: of {swings} cuts, {blocked} met his blade ({:.0}%), {landed} landed; he raised his guard {} and stepped back {} times for {} threats", verdict(pass), share * 100.0, tally.blocks, tally.evades, tally.threats);
        ok &= pass;
    }

    // 5. A hard hit staggers him through his body, and he recovers and fights on.
    let mut stagger_frames = Vec::new();
    {
        // A light cut that lands hard: the stagger comes from the blow's impulse, not a heavy flag.
        let t = tune_with(&|t| { t.fight.walk = 0.0; t.fight.ai.block_chance = 0.0; t.fight.ai.evade_chance = 0.0; t.fight.ai.rest_min = 9.0; t.fight.ai.rest_max = 9.0; t.fight.ai.press_chance = 0.0; });
        let mut p = a.stage(1.0, 505, t);
        for _ in 0..20 { a.step(&mut p, Input::default()); }
        let chest = a.b.rd.names.iter().position(|n| n.contains("Spine2")).unwrap();
        let (mut hit, mut staggered_at, mut recovered_at, mut peak, mut low) = (None, None, None, 0f32, f32::MAX);
        for k in 0..360 {
            let inp = Input { cut: (k == 0).then_some(Some(CutSide::Right)), ..Input::default() };
            let ev = a.step(&mut p, inp);
            if hit.is_none() && ev.iter().any(|e| matches!(e, Event::Landed { yours: true, .. })) {
                hit = a.fight().last_blow.as_ref().map(|b| (k, b.2, b.1.clone(), p.swing.heavy()));
            }
            let f = a.fight();
            if f.foe.staggered && staggered_at.is_none() { staggered_at = Some(k); }
            if staggered_at.is_some() && !f.foe.staggered && recovered_at.is_none() { recovered_at = Some(k); }
            if staggered_at.is_some() {
                let want = f.targets()[chest].0;
                peak = peak.max((a.b.rd.phys.bodies[chest].x - want).len());
                low = low.min(a.balance().0);
            }
            if shot.is_some() && hit.is_some() && k % 4 == 0 && stagger_frames.len() < 12 { stagger_frames.push(a.frame(&p)); }
        }
        let (_, stray) = a.balance();
        let plan = a.fight().foe.brain.plan;
        let back = recovered_at.zip(staggered_at).map(|(r, s)| (r - s) as f32 * DT);
        let hard = hit.as_ref().is_some_and(|h| h.1 >= t.fight.stagger_blow && !h.3);
        let pass = hard && staggered_at.is_some() && peak > 0.08 && low > 0.6 && back.is_some_and(|t| t < 3.0) && stray < 0.1 && plan != Plan::Reel;
        println!("{} a hard blow staggers him through his body: {}, his chest is thrown {peak:.2} m off his pose, his centre stays {low:.2} m up, he recovers {} and ends {stray:.3} m from his pose ({plan:?})", verdict(pass), hit.as_ref().map(|(k, j, part, _)| format!("a light cut lands at {:.2} s on his {part}, {j:.1} N·s (staggers from {:.0})", *k as f32 * DT, t.fight.stagger_blow)).unwrap_or("never lands".into()), back.map(|t| format!("in {t:.2} s")).unwrap_or("not within 6 s".into()));
        ok &= pass;
    }

    // 6. Either fighter dies at zero health, falls through the body physics, and the fight restarts.
    let mut death_frames = Vec::new();
    {
        let t = tune_with(&|t| { t.fight.ai.block_chance = 0.0; t.fight.ai.evade_chance = 0.0; t.fight.ai.rest_min = 9.0; t.fight.ai.rest_max = 9.0; t.fight.ai.press_chance = 0.0; });
        let mut p = a.stage(1.3, 606, t);
        for _ in 0..150 { if a.dist(&p) < 1.15 { break; } a.step(&mut p, Input { mz: 0.8, ..Input::default() }); }
        a.b.fight.as_mut().unwrap().foe.health.hp = 5.0;
        let (mut down, mut fell, mut restart, mut low) = (None, None, None, f32::MAX);
        let limit = ((t.fight.restart + 2.0) / DT) as usize;
        for k in 0..limit {
            let inp = Input { cut: (k == 0).then_some(Some(CutSide::Right)), mz: if k < 25 && a.dist(&p) > 1.1 { 0.6 } else { 0.0 }, ..Input::default() };
            let ev = a.step(&mut p, inp);
            if ev.iter().any(|e| matches!(e, Event::FoeDown)) { down = Some(k); }
            if std::env::var("KILN_FIGHT_TRACE").is_ok() && down.is_some_and(|d| k < d + 20) || std::env::var("KILN_FIGHT_TRACE").is_ok() && k < 25 { let s = a.fight().foe.sword.body; let bd = a.b.rd.phys.bodies[s]; println!("     sword {k}: x {:?} v {:?} w {:.1} clash {:.2} hits {:?}", bd.x, bd.v, bd.w.len(), a.fight().clash_impulse(&a.b.rd), a.b.rd.phys.surface_hits.get(s)); }
            if ev.iter().any(|e| matches!(e, Event::Restart)) { restart = Some(k); break; }
            if down.is_some() {
                let h = a.balance().0;
                low = low.min(h);
                if fell.is_none() && h < 0.45 { fell = Some(k); }
                if shot.is_some() && k % 10 == 0 && death_frames.len() < 8 { death_frames.push(a.frame(&p)); }
            }
        }
        for _ in 0..60 { a.step(&mut p, Input::default()); }
        let f = a.fight();
        let (h, _) = a.balance();
        let fresh = f.foe.health.hp == t.fight.damage.max && f.you.hp == t.fight.damage.max && !f.foe_down();
        if down.is_none() { println!("     (your blow: {:?})", a.fight().last_blow); }
        let pass = down.is_some() && fell.is_some() && restart.is_some() && fresh && h > 0.8;
        println!("{} at zero health he dies: {}, his body falls to {low:.2} m, the fight restarts {} with both at full health and him standing ({h:.2} m)", verdict(pass), down.map(|k| format!("down at {:.2} s", k as f32 * DT)).unwrap_or("never down".into()), restart.zip(down).map(|(r, d)| format!("{:.1} s later", (r - d) as f32 * DT)).unwrap_or("never".into()));
        ok &= pass;

        let mut p = a.stage(2.0, 607, base);
        a.b.fight.as_mut().unwrap().you.hp = 5.0;
        let (mut down, mut restart) = (None, None);
        for k in 0..((base.fight.restart + 12.0) / DT) as usize {
            let ev = a.step(&mut p, Input::default());
            if ev.iter().any(|e| matches!(e, Event::YouDown)) { down = Some(k); }
            if ev.iter().any(|e| matches!(e, Event::Restart)) { restart = Some(k); break; }
        }
        let f = a.fight();
        let fresh = f.foe.health.hp == max && f.you.hp == max;
        let pass = down.is_some() && restart.is_some() && fresh;
        println!("{} at zero health you die: {}, the fight restarts {} with both at full health", verdict(pass), down.map(|k| format!("down at {:.2} s", k as f32 * DT)).unwrap_or("never down".into()), restart.zip(down).map(|(r, d)| format!("{:.1} s later", (r - d) as f32 * DT)).unwrap_or("never".into()));
        ok &= pass;
    }

    // 7. The same seed gives the same fight, bit for bit.
    {
        let trace = std::env::var("KILN_FIGHT_TRACE").is_ok();
        let mut traces: Vec<Vec<String>> = Vec::new();
        let mut duel = |seed: u32| -> (u32, u32, f32, f32) {
            a.b = build(arch, ground, f0, yaw0, &base);
            let mut p = a.stage(3.0, seed, base);
            let mut digest = 0u32;
            let mut lines = Vec::new();
            if trace {
                let f = a.fight();
                let w = f.foe.walker.cur;
                lines.push(format!("start rd {:08x} brain {:08x} walker {:?} you {:?} sword {:?} pl {:?}", a.b.rd.phys.hash(), f.foe.brain.hash(), (w.x, w.y, w.z), (p.body.cur.x, p.body.cur.z), a.b.sword.pose(&a.b.rd, 1.0).0, p.last.grip));
            }
            for k in 0..900u32 {
                let d = a.dist(&p);
                let ready = p.swing.phase == Phase::Guard;
                let block = (k / 90) % 3 == 2;
                let cut = (ready && !block && d < 1.7 && k % 40 == 0).then_some(if k % 80 == 0 { Some(CutSide::Left) } else { None });
                let inp = Input { mz: if d > 1.5 { 0.5 } else { 0.0 }, mx: if (k / 120) % 2 == 0 { 0.3 } else { -0.3 }, block, cut, ..Input::default() };
                a.step(&mut p, inp);
                digest = digest.rotate_left(1) ^ a.fight().hash(&a.b.rd);
                if trace {
                    let f = a.fight();
                    let w = f.foe.walker.cur;
                    lines.push(format!("{k} rd {:08x} brain {:08x} plan {:?} walker {:?} swing {:?} yours {:?} you {:?}", a.b.rd.phys.hash(), f.foe.brain.hash(), f.foe.brain.plan, (w.x, w.z), f.foe.swing.phase, p.swing.phase, (p.body.cur.x, p.body.cur.z)));
                }
            }
            traces.push(lines);
            let f = a.fight();
            (digest, f.hash(&a.b.rd), f.you.hp, f.foe.health.hp)
        };
        let first = duel(77);
        let second = duel(77);
        let other = duel(78);
        if trace {
            if let Some(i) = traces[0].iter().zip(&traces[1]).position(|(x, y)| x != y) {
                println!("     first difference at line {i}:\n     {}\n     {}", traces[0][i], traces[1][i]);
                if i > 0 { println!("     before: {}", traces[0][i - 1]); }
            }
        }
        let pass = first == second && first.0 != other.0;
        println!("{} two 15 s fights with seed 77 end in the same bits ({:08x} / {:08x}; health you {:.1}, him {:.1}); seed 78 differs ({:08x})", verdict(pass), first.0, second.0, first.2, first.3, other.0);
        ok &= pass;
    }

    if let Some(out) = shot {
        for (frames, name) in [(&guard_frames, "guard"), (&hit_frames, "hit"), (&stagger_frames, "stagger"), (&death_frames, "death")] {
            if !frames.is_empty() { film(w, &mut a, frames, &out.replace(".png", &format!("-fight-{name}.png")), Some(0.0)); }
        }
        if !guard_frames.is_empty() { film(w, &mut a, &guard_frames, &out.replace(".png", "-fight-guard-eye.png"), None);
        }
    }
    println!("kiln: fight checks took {:.1} s", t0.elapsed().as_secs_f32());
    ok
}

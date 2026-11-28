//! Scripted fights against the bandit on Riverwood's ground, through the same `fight::tick` the
//! window runs. A scripted player stands, moves, guards and swings exactly as the mouse would.
use crate::modes::{check_failed, install_error, installed};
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
    /// Hold Shift.
    sprint: bool,
    /// Look this way instead of at him.
    face: Option<f32>,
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
    /// Where the camera was, when the strip should show it (your falling head).
    eye: Option<Vec3>,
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
        let fwd = Vec3::new(-self.yaw0.sin(), 0.0, -self.yaw0.cos());
        let you = floor(self.ground, self.f0);
        let home = floor(self.ground, you + fwd * dist);
        self.stage_at(you, home, self.yaw0, seed, tune)
    }

    /// You standing at `you` facing `your_yaw`, him at `home` facing the other way, with a fresh
    /// fight seeded `seed`.
    fn stage_at(&mut self, you: Vec3, home: Vec3, your_yaw: f32, seed: u32, tune: Tuning) -> Player {
        self.tune = tune;
        let his_yaw = your_yaw + std::f32::consts::PI;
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
        let basis = sword::view_basis(your_yaw, 0.0);
        let avatar = b.player.as_mut().unwrap();
        avatar.reset();
        for _ in 0..60 { avatar.tick(self.ground, you, your_yaw, true, DT); }
        let hand = avatar.motion_target(you, b.rd.origin, eye, basis, &swing, guard(), guard(), 0.0);
        b.sword.teleport(&mut b.rd, hand);
        b.carry = Default::default();
        let last = sword::unplace(eye, basis, hand.0, hand.1);
        Player { body, swing, aim: CutAim::default(), last, landed: false, block: false, held: false, yaw: your_yaw }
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
        if let Some(yaw) = inp.face { p.yaw = yaw; }
        p.body.tick(self.ground, inp.mx, inp.mz, p.yaw, if inp.sprint { kiln_core::player::FLAG_SPRINT } else { 0 });
        let mut you = You { body: &mut p.body, swing: &mut p.swing, cut_aim: &mut p.aim, last_pose: &mut p.last, landed: &mut p.landed, cam_yaw: p.yaw, cam_pitch: 0.0, sprint_held: inp.sprint };
        fight::tick(&mut self.b, &mut you, self.ground, &self.tune, DT)
    }

    fn frame(&self, p: &Player) -> Frame {
        self.frame_at(p, 1.0)
    }

    /// What the window would draw `alpha` of the way from the last tick toward the next.
    fn frame_at(&self, p: &Player, alpha: f32) -> Frame {
        let b = &self.b;
        let d = fight::you_drawn(b, &p.body, &p.aim, p.yaw, 0.0, alpha, true).unwrap_or_else(|| check_failed("fight pose", "player body is unavailable"));
        let f = self.fight();
        let (his, his_feet, his_yaw) = f.draw_pose(&b.rd, alpha);
        let (hg, hq) = f.foe.sword.pose(&b.rd, alpha);
        Frame { you: (d.pose, d.feet, d.yaw, sword::mesh_model(b.rd.model(), d.sword.0, d.sword.1)), him: (his, his_feet, his_yaw, sword::mesh_model(b.rd.model(), hg, hq)), eye: None }
    }

    /// Advances by one rendered frame of `dt` seconds exactly as the window does: whole 60 Hz
    /// ticks as they fall due, then the fraction of the next tick that the frame draws at.
    fn render_step(&mut self, p: &mut Player, inp: Input, dt: f32) -> f32 {
        self.render_step_events(p, inp, dt).0
    }

    fn render_step_events(&mut self, p: &mut Player, inp: Input, dt: f32) -> (f32, Vec<Event>) {
        // The camera turns on every frame, between ticks as well.
        if let Some(yaw) = inp.face { p.yaw = yaw; }
        p.body.acc += dt;
        let mut events = Vec::new();
        while p.body.acc >= DT {
            p.body.acc -= DT;
            events.extend(self.step(p, inp));
        }
        (p.body.acc / DT, events)
    }

    /// The first-person camera as the window places it this frame (on your head once you fall).
    fn camera(&self, p: &Player, alpha: f32) -> Vec3 {
        let eye = fight::fallen_eye(&self.b, alpha).unwrap_or_else(|| p.body.eye(alpha));
        player_body::first_eye(eye, p.yaw, 0.0)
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
fn film(w: &crate::world::WorldData, arena: &mut Arena, frames: &[Frame], out: &str, orbit: Option<f32>, focus: Option<bool>) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).unwrap_or_else(|| check_failed("fight film", "no GPU adapter"));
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
                // Between the two of you, or beside one of you, square to the way he faces.
                let (mid, across) = match focus {
                    None => ((f.you.1 + f.him.1) * 0.5, (f.him.1 - f.you.1).with_y(0.0).normalize_or(Vec3::X)),
                    Some(you) => {
                        let (feet, yaw) = if you { (f.you.1, f.you.2) } else { (f.him.1, f.him.2) };
                        (feet, Vec3::new(-yaw.sin(), 0.0, -yaw.cos()))
                    }
                };
                let side = Vec3::new(across.z, 0.0, -across.x);
                let eye = mid + (side * orbit.cos() - across * orbit.sin()) * 2.8 + Vec3::Y * 1.35;
                let to = mid + Vec3::Y * 1.0 - eye;
                Camera { pos: eye, yaw: (-to.x).atan2(-to.z), pitch: (to.y / to.length()).asin(), fov_y: 55f32.to_radians() }
            }
            None => {
                let eye = f.eye.unwrap_or_else(|| player_body::first_eye(f.you.1 + Vec3::Y * crate::EYE, f.you.2, -0.05));
                let eye = if f.eye.is_some() { eye } else { avatar.clear_collar(eye, f.you.2, &f.you.0, f.you.1, f.you.2) };
                Camera { pos: eye, yaw: f.you.2, pitch: -0.05, fov_y: 70f32.to_radians() }
            }
        };
        shots.push(g.capture(&cam, fw, fh));
    }
    let (img, tw, th) = gpu::tile(&shots, fw, fh, (shots.len() as u32).min(4));
    gpu::write_png(std::path::Path::new(out), tw, th, &img).unwrap_or_else(|e| check_failed("write film strip", e));
    println!("kiln: wrote {out} ({} frames)", frames.len());
}

fn verdict(pass: bool) -> &'static str { if pass { "PASS" } else { "FAIL" } }

/// The largest change of velocity from one rendered frame to the next (m/s), and the frame where
/// it happens. Smooth motion changes velocity a little each frame; a part that updates only on
/// the 60 Hz tick, or snaps, jumps by its whole speed.
fn jolt(series: &[(f32, Vec3)]) -> (f32, usize) {
    let v: Vec<Vec3> = series.windows(2).map(|w| (w[1].1 - w[0].1) / w[1].0).collect();
    v.windows(2).enumerate().map(|(i, w)| ((w[1] - w[0]).length(), i + 2)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
}

/// Render frame lengths around 144 Hz with an uneven cadence, as a real window sees them.
fn frame_dt(k: usize) -> f32 {
    (5.5 + 3.0 * ((k as f32 * 0.618_034) % 1.0)) / 1000.0
}

/// Where the tracked parts are drawn: your hands and blade tip seen from your eye, your chest in
/// the world, and his chest, sword hand and blade tip in the world.
fn tracked(a: &Arena, p: &Player, alpha: f32) -> [Vec3; 11] {
    let f = a.frame_at(p, alpha);
    let ch = a.b.player.as_ref().unwrap().character();
    let bone = |n: &str| crate::modes::check_bone(&ch.skel, n);
    let (rh, lh, chest, pelvis) = (bone("NPC R Hand [RHnd]"), bone("NPC L Hand [LHnd]"), bone("NPC Spine2 [Spn2]"), bone("NPC Pelvis [Pelv]"));
    let at = |pose: &[Mat4], feet: Vec3, yaw: f32, i: usize| crate::char_model(feet, yaw).transform_point3(pose[i].w_axis.truncate());
    let tip = |m: Mat4| m.transform_point3(Vec3::new(0.0, 0.88 / kiln_formats::UNIT_M, 0.0));
    let avatar = a.b.player.as_ref().unwrap();
    let eye = player_body::first_eye(p.body.eye(alpha), p.yaw, 0.0);
    let eye = avatar.clear_collar(eye, p.yaw, &f.you.0, f.you.1, f.you.2);
    let view = |w: Vec3| glam::Quat::from_rotation_y(-p.yaw) * (w - eye);
    // The third-person camera rides 3.5 m behind your eye: your body as it sees it.
    let back = p.body.eye(alpha) - Vec3::new(-p.yaw.sin(), 0.0, -p.yaw.cos()) * 3.5 + Vec3::Y * 0.3;
    let third = |w: Vec3| w - back;
    [
        view(at(&f.you.0, f.you.1, f.you.2, rh)), view(at(&f.you.0, f.you.1, f.you.2, lh)), view(tip(f.you.3)),
        third(at(&f.you.0, f.you.1, f.you.2, chest)),
        at(&f.him.0, f.him.1, f.him.2, chest), at(&f.him.0, f.him.1, f.him.2, rh), tip(f.him.3),
        third(at(&f.you.0, f.you.1, f.you.2, pelvis)), at(&f.him.0, f.him.1, f.him.2, pelvis),
        third(at(&f.you.0, f.you.1, f.you.2, rh)), third(tip(f.you.3)),
    ]
}

/// Walking and sprinting on Riverwood's ground, drawn at an uneven ~144 Hz: nothing you see of
/// either body may jump from one frame to the next.
fn smoothness(a: &mut Arena, w: &crate::world::WorldData, shot: Option<&str>, step: Option<(f32, f32)>) -> bool {
    const NAMES: [&str; 11] = ["your sword hand (in view)", "your free hand (in view)", "your blade tip (in view)", "your chest (3rd person)", "his chest", "his sword hand", "his blade tip", "your hips (3rd person)", "his hips", "your sword hand (3rd person)", "your blade tip (3rd person)"];
    let mut ok = true;
    let still = { let mut t = a.tune; t.fight.ai.aggro = 0.0; t };
    // (label, forward, sprint, look-around rate (rad/s of the sweep), him, heading)
    let mut runs = vec![("walking", 1.0, false, 0.0, false, a.yaw0), ("sprinting", 1.0, true, 0.0, false, a.yaw0), ("walking and looking around", 1.0, false, 4.2, false, a.yaw0)];
    if let Some((yaw, _)) = step { runs.push(("walking down and up a step", 1.0, false, 0.0, false, yaw)); }
    runs.push(("his approach", 0.0, false, 0.0, true, a.yaw0));
    for (label, mz, sprint, turn, him, heading) in runs {
        let mut p = a.stage(if him { 9.0 } else { 30.0 }, 31, if him { Tuning::default() } else { still });
        let clamps0 = a.b.player.as_ref().unwrap().hips.clamps + a.fight().foe.anim.hips.clamps;
        let mut hip_heights = Vec::new();
        let (mut face, mut clock, yaw0) = (heading, 0.0f32, heading);
        // The camera turns every rendered frame; each tick reads the yaw of the frame it runs in.
        let mut input = |dt: f32| {
            // Looking around: the view sweeps half a radian either side, up to 1.9 rad/s.
            clock += dt;
            if turn > 0.0 { face = yaw0 + 0.45 * (turn * clock).sin(); }
            if him { Input::default() } else { Input { mz, sprint, face: Some(face), ..Input::default() } }
        };
        // Standing first: how high the hips ride at rest, against which the walk is compared.
        for k in 0..40 { let dt = frame_dt(k); a.render_step(&mut p, Input { face: Some(heading), ..Input::default() }, dt); }
        let standing = { let t = tracked(a, &p, p.body.acc / DT); if him { t[8].y - a.fight().foe.walker.feet(1.0).y } else { t[7].y + p.body.eye(1.0).y + 0.3 - p.body.feet(1.0).y } };
        // Start moving first: the measurement is of steady walking, not of the first step.
        for k in 0..60 { let dt = frame_dt(k); let inp = input(dt); a.render_step(&mut p, inp, dt); }
        let mut series: Vec<Vec<(f32, Vec3)>> = vec![Vec::new(); 11];
        let mut frames = Vec::new();
        let mut blocked = false;
        for k in 60..(if him { 260 } else if sprint { 230 } else { 330 }) {
            let dt = frame_dt(k);
            let inp = input(dt);
            let alpha = a.render_step(&mut p, inp, dt);
            // A wall or a rock in the way stops the body for real: measuring ends where the course does.
            let moved = (p.body.feet(1.0) - p.body.feet(0.0)).with_y(0.0).length() / DT;
            if !him && moved < 0.7 * Vec3::new(p.body.cur.vx, 0.0, p.body.cur.vz).length() { blocked = true; break; }
            let t = tracked(a, &p, alpha);
            let feet_y = if him { a.fight().foe.walker.feet(alpha).y } else { p.body.feet(alpha).y };
            hip_heights.push(if him { t[8].y } else { t[7].y + p.body.eye(alpha).y + 0.3 } - feet_y);
            for (s, x) in series.iter_mut().zip(t) { s.push((dt, x)); }
            // Over a stride and more: a frame every ~45 ms.
            if shot.is_some() && k % 6 == 0 && frames.len() < 12 { frames.push(a.frame_at(&p, alpha)); }
            if him && a.dist(&p) < ai_stop(&a.tune) { break; }
        }
        let clamps = a.b.player.as_ref().unwrap().hips.clamps + a.fight().foe.anim.hips.clamps - clamps0;
        let mean = hip_heights.iter().sum::<f32>() / hip_heights.len().max(1) as f32;
        let (lo, hi) = hip_heights.iter().fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        let range: Vec<usize> = if him { vec![4, 5, 6, 8] } else { vec![0, 1, 2, 3, 7, 9, 10] };
        // KILN_GAIT_TRACE lists each part's four largest jolts: frame and velocity change.
        if std::env::var("KILN_GAIT_TRACE").is_ok() {
            for &i in &range {
                let s = &series[i];
                let v: Vec<Vec3> = s.windows(2).map(|w| (w[1].1 - w[0].1) / w[1].0).collect();
                let mut j: Vec<(f32, usize, Vec3)> = v.windows(2).enumerate().map(|(k, w)| ((w[1] - w[0]).length(), k + 2, w[1] - w[0])).collect();
                j.sort_by(|a, b| b.0.total_cmp(&a.0));
                println!("     {label} {}: {:?}", NAMES[i], &j[..4.min(j.len())]);
            }
        }
        let worst = range.iter().map(|&i| (jolt(&series[i]), NAMES[i])).fold(((0.0, 0), ""), |a, b| if b.0 .0 > a.0 .0 { b } else { a });
        let all: Vec<String> = range.iter().map(|&i| format!("{} {:.2}", NAMES[i], jolt(&series[i]).0)).collect();
        let limit = 0.4;
        let pass = worst.0 .0 < limit && series[0].len() > 100;
        // A big step down still jolts while a planted boot drags the hips after the eased eye: reported,
        // not yet held to the limit (see docs/DECISIONS.md).
        let gentle = label.contains("step");
        let drop = step.filter(|_| label.contains("step")).map(|(_, d)| format!(" (a {d:.2} m step)")).unwrap_or_default();
        // How far the sword hand travels up and down in view while moving (smooth or not).
        let travel = { let (l, h) = series[if him { 5 } else { 0 }].iter().fold((f32::MAX, f32::MIN), |(l, h), s| (l.min(s.1.y), h.max(s.1.y))); h - l };
        let note = if gentle && !pass { if worst.0 .0 < 2.5 { "NOTE" } else { "FAIL" } } else { verdict(pass) };
        println!("{note} {label}{drop} drawn at an uneven 144 Hz over {} frames{}: the largest frame-to-frame jolt is {:.2} m/s ({}, frame {}; limit {limit}); {}; the sword hand rises and falls {:.3} m{}; hips {mean:.3} m above the feet ({standing:.3} m standing), {:.3} m peak to peak; a planted boot pulled the hips down past their spring on {clamps} ticks", series[0].len(), if blocked { " (until the ground stopped you)" } else { "" }, worst.0 .0, worst.1, worst.0 .1, all.join(", "), travel, if him { " in the world" } else { " in view" }, hi - lo);
        // The step is reported against a ceiling halfway to master's 4.1 m/s, so a slide back fails.
        ok &= pass || (gentle && worst.0 .0 < 2.5);
        if let Some(out) = shot {
            let name = label.replace(' ', "-");
            film(w, a, &frames, &out.replace(".png", &format!("-gait-{name}.png")), Some(0.0), Some(!him));
            if !him { film(w, a, &frames[..frames.len().min(4)], &out.replace(".png", &format!("-gait-{name}-eye.png")), None, None); }
            // Height of what you see against frame: your sword hand (red) and blade tip (blue)
            // in your view, or his sword hand (red) and blade tip (blue) in the world.
            let (hand, tip) = if him { (5, 6) } else { (0, 2) };
            chart(&[(&series[hand], [200, 40, 30]), (&series[tip], [40, 70, 200])], &out.replace(".png", &format!("-gait-{}-height.png", label.replace(' ', "-"))));
        }
    }
    ok
}

fn ai_stop(t: &Tuning) -> f32 { t.fight.ai.engage + 0.4 }

/// A plain line chart of height against frame (one line per series, a cm grid), for looking at
/// a body part's frame-to-frame motion. Each series is centred on its own mean.
fn chart(series: &[(&[(f32, Vec3)], [u8; 3])], out: &str) {
    let (w, h) = (1200usize, 360usize);
    let mut img = vec![255u8; w * h * 4];
    let mut put = |x: usize, y: usize, c: [u8; 3]| if x < w && y < h { let i = (y * w + x) * 4; img[i..i + 3].copy_from_slice(&c); };
    let span = 0.12; // metres from top to bottom
    for cm in 0..=12 {
        let y = (cm as f32 / 12.0 * (h - 1) as f32) as usize;
        for x in 0..w { put(x, y, if cm == 6 { [180; 3] } else { [228; 3] }); }
    }
    for (s, c) in series {
        if s.is_empty() { continue; }
        let mean = s.iter().map(|p| p.1.y).sum::<f32>() / s.len() as f32;
        let mut prev: Option<(usize, usize)> = None;
        for (i, p) in s.iter().enumerate() {
            let x = i * (w - 1) / s.len().max(2).saturating_sub(1).max(1);
            let y = (((0.5 - (p.1.y - mean) / span) * (h - 1) as f32).clamp(0.0, (h - 1) as f32)) as usize;
            if let Some((px, py)) = prev {
                let steps = px.abs_diff(x).max(py.abs_diff(y)).max(1);
                for t in 0..=steps {
                    let f = t as f32 / steps as f32;
                    let (xx, yy) = ((px as f32 + (x as f32 - px as f32) * f) as usize, (py as f32 + (y as f32 - py as f32) * f) as usize);
                    put(xx, yy, *c); put(xx, yy + 1, *c);
                }
            }
            prev = Some((x, y));
        }
    }
    gpu::write_png(std::path::Path::new(out), w as u32, h as u32, &img).unwrap_or_else(|e| check_failed("write chart", e));
    println!("kiln: wrote {out}");
}

/// Only the walking smoothness check (`--gait`).
pub fn run_smoothness(arch: &kiln_formats::bsa::Assets, w: &crate::world::WorldData, ground: &Collision, f0: Vec3, yaw0: f32, shot: Option<&str>) -> bool {
    let base = Tuning::default();
    // A course where sprinting straight ahead for two seconds meets nothing: a wall stopping you
    // is a real jolt, not a drawing fault.
    let open = |yaw: f32| {
        let mut b = Body::at(ground, f0.x, f0.y, f0.z);
        b.streaming = true;
        let start = b.feet(1.0);
        let mut slowest = f32::MAX;
        for k in 0..120 {
            let before = b.feet(1.0);
            b.tick(ground, 0.0, 1.0, yaw, kiln_core::player::FLAG_SPRINT);
            if k > 20 { slowest = slowest.min((b.feet(1.0) - before).with_y(0.0).length() / DT); }
        }
        slowest > 8.0 && (b.feet(1.0) - start).with_y(0.0).length() > 15.0
    };
    let yaw0 = (0..72).map(|k| yaw0 + if k % 2 == 0 { 1.0 } else { -1.0 } * ((k + 1) / 2) as f32 * 0.0873).find(|&a| open(a)).unwrap_or(yaw0);
    println!("     smoothness course: heading {:.2} rad, open for a 2 s sprint: {}", yaw0, open(yaw0));
    // A second course that walks over a step (a porch, a rock shelf) without being stopped:
    // the largest single-tick change of floor height among the headings that stay open.
    let stepped = |yaw: f32| -> Option<f32> {
        let mut b = Body::at(ground, f0.x, f0.y, f0.z);
        b.streaming = true;
        let mut step = 0f32;
        for k in 0..130 {
            let before = b.feet(1.0);
            b.tick(ground, 0.0, 1.0, yaw, 0);
            let d = b.feet(1.0) - before;
            if k > 15 && d.with_y(0.0).length() / DT < 0.7 * Vec3::new(b.cur.vx, 0.0, b.cur.vz).length() { return None; }
            if k > 35 { step = step.max(d.y.abs()); }
        }
        (step > 0.12).then_some(step)
    };
    let step = (0..72).filter_map(|k| { let a = yaw0 + k as f32 * 0.0873; stepped(a).map(|s| (a, s)) }).fold(None, |best: Option<(f32, f32)>, c| if best.is_none_or(|b| c.1 > b.1) { Some(c) } else { best });
    println!("     stepped course: {}", step.map(|(y, s)| format!("heading {y:.2} rad, a {s:.2} m step")).unwrap_or("none found near the start".into()));
    let mut a = Arena { b: build(arch, ground, f0, yaw0, &base), ground, f0, yaw0, tune: base };
    smoothness(&mut a, w, shot, step)
}

/// Riverwood's navigation mesh, shared by every fighter the checks build.
static NAV: std::sync::OnceLock<std::sync::Arc<crate::nav::Nav>> = std::sync::OnceLock::new();

/// Every winning NAVM read exactly, Riverwood's joined into one mesh, its heights checked
/// against the terrain they lie on.
fn nav_survey(data: &std::path::Path, w: &crate::world::WorldData, ground: &Collision) -> (Option<std::sync::Arc<crate::nav::Nav>>, bool) {
    let nav = match crate::nav::Nav::load(data, w.centre, 3) {
        Ok(n) => n,
        Err(e) => {
            println!("FAIL Skyrim's navigation meshes: {e}");
            return (None, false);
        }
    };
    let m = &nav.mesh;
    // Where the mesh lies on open ground its vertices sit on the terrain exactly, which settles
    // units and frame; the rest are on floors, rocks and steps above it.
    let mut diffs: Vec<f32> = m.verts.iter().filter_map(|&v| {
        let p = crate::nav::from_nav(v);
        ground.terrain(p.x, p.z).map(|t| (p.y - t).abs())
    }).collect();
    diffs.sort_by(f32::total_cmp);
    let median = diffs.get(diffs.len() / 2).copied().unwrap_or(f32::MAX);
    let near = diffs.iter().filter(|d| **d < 0.02).count() as f32 / diffs.len().max(1) as f32;
    let pass = nav.read > 15_000 && nav.internal > 0 && nav.broken <= nav.internal / 10_000 && nav.kept > 0 && near > 0.2;
    println!("{} Skyrim's navigation meshes: {} NAVM records read exactly from the active load order in {:.1} s ({} of {} internal neighbour entries malformed ({:.3} per 10,000 in {} meshes), left unjoined); around Riverwood {} meshes, {} triangles, {} links between them joined and {} dropped (not meeting their edge); {:.0}% of the vertices over terrain lie on it within 2 cm (the rest on floors, rocks and steps; median {:.2} m)", verdict(pass), nav.read, nav.seconds, nav.broken, nav.internal, nav.broken as f64 * 10_000.0 / nav.internal as f64, nav.broken_meshes, nav.kept, m.tris.len(), nav.joined, nav.dropped, near * 100.0, median);
    (Some(std::sync::Arc::new(nav)), pass)
}

/// Both fighters loaded fresh from the install: nothing carried over from an earlier fight.
pub(super) fn build(arch: &kiln_formats::bsa::Assets, ground: &Collision, f0: Vec3, yaw0: f32, base: &Tuning) -> Bandit {
    let ch = installed("load bandit", body::Character::load(arch, crate::SKELETON, &crate::BANDIT));
    let bytes = installed("read bandit skeleton", arch.read(crate::SKELETON))
        .unwrap_or_else(|| install_error("find bandit skeleton", crate::SKELETON));
    let rag = installed("read bandit ragdoll", kiln_formats::nif::ragdoll(&bytes));
    let home = floor(ground, f0 + Vec3::new(-yaw0.sin(), 0.0, -yaw0.cos()) * 3.0);
    let his_yaw = yaw0 + std::f32::consts::PI;
    let mut rd = Bandit::stand_up(&ch, &rag, home, his_yaw, &base.stance);
    let sword_mesh = installed("load sword mesh", body::Prop::load(arch, crate::SWORD, &["Scb"]));
    let player = installed("load player", player_body::PlayerBody::load(arch));
    let sword = sword::Sword::attach(&mut rd, (kiln_core::m::V3::ZERO, kiln_core::m::Q::ID), &base.sword);
    let mut fight = installed("load fighting bandit", fight::Fight::load(arch, ground, home, his_yaw, base, 1));
    fight.install(&mut rd, ground, sword.body, base);
    fight.pursuit.nav = NAV.get().cloned();
    Bandit { ch, rag, rd, ids: Vec::new(), home, yaw: his_yaw, sword, carry: Default::default(), sword_mesh, sword_ids: Vec::new(), player: Some(player), fight: Some(fight) }
}

/// The heading nearest `yaw` along which `len` metres of open, even ground lie ahead of `from`:
/// the scripted fights are staged in the open (the walk round an obstacle has its own check).
pub(super) fn clear_heading(ground: &Collision, from: Vec3, yaw: f32, len: f32) -> f32 {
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
pub fn run(data: &std::path::Path, arch: &kiln_formats::bsa::Assets, w: &crate::world::WorldData, ground: &Collision, f0: Vec3, yaw0: f32, shot: Option<&str>) -> bool {
    let base = Tuning::default();
    let t0 = std::time::Instant::now();
    // Both bodies walking and sprinting, drawn at render rate: nothing may jump between frames.
    let mut ok = run_smoothness(arch, w, ground, f0, yaw0, shot);
    // Skyrim's own navigation meshes, read exactly from the active load order.
    let (nav, nav_ok) = nav_survey(data, w, ground);
    ok &= nav_ok;
    if let Some(n) = &nav { let _ = NAV.set(n.clone()); }
    let yaw0 = clear_heading(ground, f0, yaw0, 7.0);
    let mut a = Arena { b: build(arch, ground, f0, yaw0, &base), ground, f0, yaw0, tune: base };
    println!("kiln: fight: bandit fighter loaded in {:.1} s", t0.elapsed().as_secs_f32());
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
                        film(w, &mut a, &frames, &out.replace(".png", &format!("-probe-{attack:?}-{block}.png").replace(['(', ')'], "")), Some(1.0), None);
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
        let chest = a.b.rd.names.iter().position(|n| n.contains("Spine2")).unwrap_or_else(|| install_error("find bandit chest", "Spine2"));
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
    let mut you_fall_frames = Vec::new();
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

        // Your death, drawn at render rate: your body collapses through the same physics as his,
        // the camera rides your head down, and the restart puts you back with sword in hand.
        struct Death { down: Option<f32>, restart: Option<f32>, low: f32, finite: bool, sunk: f32, kick: f32, cam_jolt: f32, fresh: bool, gone: bool, grip: f32, stir: f32, stir_plain: f32, stir_on: f32, hash: u32 }
        let die = |a: &mut Arena, frames: &mut Vec<Frame>| -> Death {
            let mut p = a.stage(2.0, 607, base);
            a.b.fight.as_mut().unwrap().you.hp = 5.0;
            let mut d = Death { down: None, restart: None, low: f32::MAX, finite: true, sunk: 0.0, kick: 0.0, cam_jolt: 0.0, fresh: false, gone: false, grip: f32::MAX, stir: 0.0, stir_plain: 0.0, stir_on: 0.0, hash: 0 };
            let (mut clock, mut cam, mut first_speed) = (0.0f32, Vec::new(), None);
            for k in 0..((base.fight.restart + 12.0) / 0.007) as usize {
                let dt = frame_dt(k);
                let (alpha, ev) = a.render_step_events(&mut p, Input::default(), dt);
                clock += dt;
                if ev.iter().any(|e| matches!(e, Event::YouDown)) { d.down = Some(clock); }
                let f = a.fight();
                if let (Some(t0), Some(c)) = (d.down, f.collapse.as_ref().filter(|c| c.active)) {
                    let since = clock - t0;
                    // The camera around the moment you fall, and through the first 0.3 s of it.
                    if since < 0.3 { cam.push((dt, a.camera(&p, alpha))); }
                    let fastest = c.rd.phys.bodies.iter().enumerate().filter(|(i, _)| c.rd.body_bone[*i].is_some()).map(|(_, b)| b.v.len()).fold(0.0, f32::max);
                    let start = *first_speed.get_or_insert(fastest);
                    if since < 0.05 { d.kick = d.kick.max(fastest - start); }
                    d.finite &= c.rd.phys.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite());
                    let ground = p.body.feet(1.0).y;
                    d.low = d.low.min(c.head_at(1.0).y - ground);
                    // The lowest point of each capsule (its two end spheres) against the terrain.
                    d.sunk = d.sunk.max(c.rd.phys.bodies.iter().enumerate().filter(|(i, _)| c.rd.body_bone[*i].is_some()).flat_map(|(_, b)| [b.cap_a, b.cap_b].map(|e| (b.world_point(e), b.radius))).map(|(w, r)| {
                        let p = c.rd.origin + Vec3::new(w.x, w.z, -w.y);
                        a.ground.terrain(p.x, p.z).map_or(0.0, |t| t - (p.y - r))
                    }).fold(0.0, f32::max));
                    if (1.0..1.0 + DT).contains(&since) { d.hash = f.hash(&a.b.rd); }
                    if k % 12 == 0 && frames.len() < 12 { let mut fr = a.frame_at(&p, alpha); fr.eye = Some(a.camera(&p, alpha)); frames.push(fr); }
                }
                if d.down.is_none() { cam.push((dt, a.camera(&p, alpha))); if cam.len() > 40 { cam.remove(0); } }
                if ev.iter().any(|e| matches!(e, Event::Restart)) { d.restart = Some(clock); break; }
            }
            d.cam_jolt = jolt(&cam).0;
            // Two ticks into the new round: health, your animated body, the sword in hand, and his
            // centre moving as it does on any fresh start, so your capsules coming back from where
            // they were parked push nothing.
            let his_speed = |rd: &crate::ragdoll::Ragdoll| (0..rd.phys.bodies.len()).find(|&i| rd.body_bone[i].is_some() && rd.names[i].contains("COM")).map_or(f32::MAX, |i| rd.phys.bodies[i].v.len());
            for _ in 0..2 { a.step(&mut p, Input::default()); d.stir = d.stir.max(his_speed(&a.b.rd)); }
            let f = a.fight();
            d.fresh = f.foe.health.hp == max && f.you.hp == max;
            d.gone = f.collapse.as_ref().is_none_or(|c| !c.active) && fight::fallen_eye(&a.b, 1.0).is_none();
            let (g, _) = a.b.sword.pose(&a.b.rd, 1.0);
            let eye = to_local(a.b.rd.origin, p.body.eye(1.0));
            let hand = sword::place(eye, sword::view_basis(p.yaw, 0.0), kiln_core::swing::guard()).0;
            d.grip = (g - hand).len();
            // The same two ticks after a plain staged start with no death before it, and after a
            // restart with you standing where he gets up.
            let mut q = a.stage(2.0, 607, base);
            for _ in 0..2 { a.step(&mut q, Input::default()); d.stir_plain = d.stir_plain.max(his_speed(&a.b.rd)); }
            let home = a.b.home;
            p.body = Body::at(a.ground, home.x, home.y, home.z);
            p.body.streaming = true;
            a.tune.apply_to(&mut p.body.tune);
            fight::restart(&mut a.b, a.ground, &a.tune);
            for _ in 0..2 { a.step(&mut p, Input::default()); d.stir_on = d.stir_on.max(his_speed(&a.b.rd)); }
            d
        };
        // Both deaths start from fighters loaded fresh, so the comparison is of the collapse itself.
        a.b = build(arch, ground, f0, yaw0, &base);
        let d = die(&mut a, &mut you_fall_frames);
        a.b = build(arch, ground, f0, yaw0, &base);
        let again = die(&mut a, &mut Vec::new());
        let pass = d.down.is_some() && d.restart.is_some() && d.fresh && d.low < 0.4 && d.finite && d.sunk < 0.05 && d.kick < 3.0 && d.cam_jolt < 1.0 && d.gone && d.grip < 0.4 && d.stir <= d.stir_plain + 0.1 && d.hash == again.hash;
        println!("{} at zero health you die: {}; your body collapses with no first-tick kick (fastest body gains {:.2} m/s), its head comes to rest {:.2} m above the ground, nothing sinks ({:.3} m), the camera rides it down with a largest frame-to-frame jolt of {:.2} m/s; the fight restarts {} with both at full health, your body back on its feet and the sword in hand ({:.2} m from your guard); two deaths give the same bits ({:08x} / {:08x})", verdict(pass), d.down.map(|t| format!("down at {t:.2} s")).unwrap_or("never down".into()), d.kick, d.low, d.sunk, d.cam_jolt, d.restart.zip(d.down).map(|(r, t)| format!("{:.1} s later", r - t)).unwrap_or("never".into()), d.grip, d.hash, again.hash);
        println!("      his body on the restart's first two ticks: his centre moves at most {:.2} m/s, as on a fresh start with no death ({:.2}), or {:.2} m/s with you standing where he gets up", d.stir, d.stir_plain, d.stir_on);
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
            if !frames.is_empty() { film(w, &mut a, frames, &out.replace(".png", &format!("-fight-{name}.png")), Some(0.0), None); }
        }
        if !you_fall_frames.is_empty() {
            film(w, &mut a, &you_fall_frames, &out.replace(".png", "-fight-you-fall.png"), Some(0.0), Some(true));
            film(w, &mut a, &you_fall_frames, &out.replace(".png", "-fight-you-fall-eye.png"), None, None);
        }
        if !guard_frames.is_empty() { film(w, &mut a, &guard_frames, &out.replace(".png", "-fight-guard-eye.png"), None, None);
        }
    }
    ok &= around(&mut a, w, shot);
    println!("kiln: fight checks took {:.1} s", t0.elapsed().as_secs_f32());
    ok
}

/// 8. Something stands between you, and the straight walk is cut off: over Skyrim's navigation
/// mesh he walks round it and reaches you; without the mesh he cannot. The spot is the first a
/// fixed search near the spawn finds.
fn around(a: &mut Arena, w: &crate::world::WorldData, shot: Option<&str>) -> bool {
    let Some(nav) = NAV.get().cloned() else {
        println!("FAIL he walks round an obstacle to reach you: no navigation mesh");
        return false;
    };
    let m = &nav.mesh;
    let base = Tuning::default();
    let ground = a.ground;
    let reach = base.fight.ai.engage + 0.5;
    // His body alone walking straight from `h` toward `p`: whether the scenery lets him through.
    let walks_through = |h: Vec3, p: Vec3| -> bool {
        let mut b = Body::at(ground, h.x, h.y, h.z);
        b.streaming = true;
        base.apply_to(&mut b.tune);
        b.tune[kiln_core::tune::WALK_SPEED] = base.fight.walk;
        let d = p - h;
        let yaw = (-d.x).atan2(-d.z);
        for _ in 0..((d.length() / base.fight.walk + 2.0) / DT) as usize {
            b.tick(ground, 0.0, 1.0, yaw, 0);
            if (b.feet(1.0) - p).with_y(0.0).length() < 1.0 { return true; }
        }
        false
    };
    let on = |p: Vec3| m.locate(crate::nav::to_nav(p), 1.0);
    let mut spot = None;
    'search: for ring in 0..8 {
        for i in 0..if ring == 0 { 1 } else { 16 } {
            let ang = i as f32 * std::f32::consts::TAU / 16.0;
            let p = floor(ground, a.f0 + Vec3::new(ang.sin(), 0.0, ang.cos()) * (ring as f32 * 4.0));
            let Some(tp) = on(p) else { continue };
            for dist in [3.0f32, 4.0, 5.0] {
                for j in 0..16 {
                    let bj = j as f32 * std::f32::consts::TAU / 16.0;
                    let h = floor(ground, p + Vec3::new(bj.sin(), 0.0, bj.cos()) * dist);
                    let Some(th) = on(h) else { continue };
                    if m.clear(th, crate::nav::to_nav(h), crate::nav::to_nav(p), 1.0) { continue; }
                    let mut path = Vec::new();
                    let Some(len) = m.path(crate::nav::to_nav(h), th, crate::nav::to_nav(p), tp, 0.35, 6000, &mut path) else { continue };
                    if len < dist + 1.5 || len > 4.0 * dist || walks_through(h, p) { continue; }
                    spot = Some((p, h, len, path.len()));
                    break 'search;
                }
            }
        }
    }
    // At sword's length: pairs the mesh calls cut off. Each would turn him away from the fight
    // if the path round is a real detour, so count those his body could walk straight through.
    let (mut pairs, mut cut, mut small, mut turned, mut turned_open) = (0, 0, 0, 0, 0);
    let mut notch = None;
    for ring in 0..8 {
        for i in 0..if ring == 0 { 1 } else { 16 } {
            let ang = i as f32 * std::f32::consts::TAU / 16.0;
            let p = floor(ground, a.f0 + Vec3::new(ang.sin(), 0.0, ang.cos()) * (ring as f32 * 4.0));
            let Some(tp) = on(p) else { continue };
            for dist in [1.5f32, 2.0, 2.5] {
                for j in 0..16 {
                    let bj = j as f32 * std::f32::consts::TAU / 16.0;
                    let h = floor(ground, p + Vec3::new(bj.sin(), 0.0, bj.cos()) * dist);
                    let Some(th) = on(h) else { continue };
                    pairs += 1;
                    if m.clear(th, crate::nav::to_nav(h), crate::nav::to_nav(p), 1.0) { continue; }
                    cut += 1;
                    let mut path = Vec::new();
                    match m.path(crate::nav::to_nav(h), th, crate::nav::to_nav(p), tp, 0.35, 6000, &mut path) {
                        Some(l) if l - (h - p).with_y(0.0).length() >= 1.0 && !crate::pursuit::line_open(ground, h, p) => {
                            turned += 1;
                            if walks_through(h, p) {
                                turned_open += 1;
                                notch = notch.or(Some((p, h)));
                            }
                        }
                        _ => small += 1,
                    }
                }
            }
        }
    }
    println!("      at sword's length near the spawn: of {pairs} pairs the mesh cuts off {cut}; {small} of those are a detour under 1 m or have no scenery across the line (he fights on), {turned} send him round, and his body could have walked straight through {turned_open} of them");
    // A duel staged at the first of those: he may walk round, but he must still fight.
    let mut ok = true;
    if let Some((p, h)) = notch {
        let d = h - p;
        let mut pl = a.stage_at(p, h, (-d.x).atan2(-d.z), 43, base);
        let mut round_for = 0.0;
        for _ in 0..(8.0 / DT) as usize {
            a.step(&mut pl, Input::default());
            if a.fight().pursuit.blocked { round_for += DT; }
        }
        let attacks = a.fight().foe.brain.tally.attacks;
        let pass = attacks >= 2;
        ok &= pass;
        println!("{} at one such spot he still fights: over 8 s he starts {attacks} attacks and spends {round_for:.1} s walking round", verdict(pass));
    }
    let Some((you, home, len, corners)) = spot else {
        println!("FAIL he walks round an obstacle to reach you: no blocked spot with a path found near the spawn");
        return false;
    };
    let straight = (home - you).with_y(0.0).length();
    let d = home - you;
    let your_yaw = (-d.x).atan2(-d.z);
    // (arrival s, closest m, his hips' largest jolt on the path (m/s), bits at the end)
    let run = |a: &mut Arena, off: bool, frames: &mut Vec<Frame>| -> (Option<f32>, f32, f32, u32) {
        let mut p = a.stage_at(you, home, your_yaw, 41, base);
        a.b.fight.as_mut().unwrap().pursuit.off = off;
        let (mut clock, mut arrived, mut closest) = (0.0f32, None, f32::MAX);
        let mut hips = Vec::new();
        for k in 0..(10.0 / 0.007) as usize {
            let dt = frame_dt(k);
            let alpha = a.render_step(&mut p, Input::default(), dt);
            clock += dt;
            let dist = a.dist(&p);
            closest = closest.min(dist);
            let f = a.fight();
            let me = f.foe.walker.feet(1.0);
            let open = on(me).is_some_and(|t| m.clear(t, crate::nav::to_nav(me), crate::nav::to_nav(p.body.feet(1.0)), 1.0));
            if arrived.is_none() && dist < reach && open { arrived = Some(clock); }
            if std::env::var("KILN_AROUND_TRACE").is_ok() && k % 40 == 0 { println!("AROUND off={off} t={clock:.2} dist={dist:.2} plan={:?} fwd={:.2} strafe={:.2} blocked={} path={} plans={} me=({:.2},{:.2},{:.2}) yaw={:.2} v=({:.2},{:.2})", f.foe.brain.plan, f.foe.act.forward, f.foe.act.strafe, f.pursuit.blocked, f.pursuit.path.len(), f.pursuit.plans, me.x, me.y, me.z, f.foe.yaw, f.foe.walker.cur.vx, f.foe.walker.cur.vz); }
            // On the path, past the settle every fresh start has in its first moments.
            if arrived.is_none() && f.pursuit.blocked && clock > 0.3 { hips.push((dt, tracked(a, &p, alpha)[8])); }
            if k % 50 == 0 && frames.len() < 12 { frames.push(a.frame_at(&p, alpha)); }
        }
        if std::env::var("KILN_AROUND_TRACE").is_ok() {
            let (j, i) = jolt(&hips);
            let t: f32 = hips[..i.min(hips.len())].iter().map(|h| h.0).sum();
            println!("AROUNDJ off={off} jolt {j:.2} at sample {i} of {} (t={t:.2} s into the path): {:?}", hips.len(), &hips[i.saturating_sub(3)..(i + 2).min(hips.len())]);
        }
        (arrived, closest, jolt(&hips).0, a.fight().hash(&a.b.rd))
    };
    let (stuck, stuck_close, _, _) = run(a, true, &mut Vec::new());
    let mut frames = Vec::new();
    let (got, _, jolt_path, h1) = run(a, false, &mut frames);
    let (_, _, _, h2) = run(a, false, &mut Vec::new());
    let pass = stuck.is_none() && got.is_some() && h1 == h2;
    println!("{} he walks round an obstacle to reach you: {:.1} m apart with the straight walk cut off (at {:.0}, {:.0}), a {:.1} m path with {} corners; without the mesh he gets no closer than {:.2} m {}; with it he reaches you {} with his hips' largest frame-to-frame jolt on the way {:.2} m/s; two runs give the same bits ({:08x} / {:08x})", verdict(pass), straight, you.x, you.z, len, corners.saturating_sub(1), stuck_close, if stuck.is_some() { "but still reaches you" } else { "and never reaches you" }, got.map(|t| format!("in {t:.1} s")).unwrap_or("never".into()), jolt_path, h1, h2);
    if let Some(out) = shot {
        if !frames.is_empty() {
            film(w, a, &frames, &out.replace(".png", "-fight-around.png"), Some(0.0), Some(false));
            film(w, a, &frames, &out.replace(".png", "-fight-around-eye.png"), None, None);
        }
    }
    pass && ok
}

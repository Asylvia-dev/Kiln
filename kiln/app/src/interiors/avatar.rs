//! An unopposed player uses the usual gait, arm solver and physical blade.
//! Only the hilt anchor and the blade occupy the interior's local physics frame.
use crate::{body::Prop, collision::Collision, fight::{Event, You}, gpu::{Camera, Gpu},
    player_body::{self, PlayerBody}, ragdoll::Ragdoll, sword::{self, Carry, Sword},
    to_local, tuning::Tuning, world::WorldFiles, Body, DT, SWORD};
use glam::Vec3;
use kiln_core::{m::V3, physics::segment_triangle, swing::{guard, CutAim, Dir, Phase, Swing}};

pub(crate) struct IndoorAvatar {
    pub(crate) player: PlayerBody,
    pub(crate) rig: Ragdoll,
    pub(crate) blade: Sword,
    carry: Carry,
    prop: Prop,
    prop_ids: Vec<usize>,
}

impl IndoorAvatar {
    pub(crate) fn new(files: &WorldFiles, gpu: &mut Gpu, ground: &Collision, body: &Body, cam: &Camera, tune: &Tuning) -> Result<Self, String> {
        let mut avatar = Self::load(files.archives(), ground, body, cam, tune)?;
        avatar.upload(gpu);
        Ok(avatar)
    }

    pub(crate) fn load(archives: &kiln_formats::bsa::Archives, ground: &Collision, body: &Body, cam: &Camera, tune: &Tuning) -> Result<Self, String> {
        let player = PlayerBody::load(archives)?;
        let prop = Prop::load(archives, SWORD, &["Scb"])?;
        let mut rig = Ragdoll::build(player.character(), &Default::default(), body.feet(1.0), cam.yaw);
        let hand = sword::place(to_local(rig.origin, body.eye(1.0)), sword::view_basis(cam.yaw, cam.pitch), guard());
        let blade = Sword::attach_against(&mut rig, hand, &tune.sword, &[]);
        let mut avatar = Self { player, rig, blade, carry: Carry::default(), prop, prop_ids: Vec::new() };
        avatar.enter(ground, body, cam);
        Ok(avatar)
    }

    pub(crate) fn upload(&mut self, gpu: &mut Gpu) {
        self.player.upload(gpu);
        self.prop_ids = self.prop.parts.iter().map(|(v, i, tex, alpha, two)| gpu.add_dynamic(v, i, tex, *alpha, *two)).collect();
    }

    pub(crate) fn enter(&mut self, ground: &Collision, body: &Body, cam: &Camera) {
        let feet = body.feet(1.0);
        self.rig.origin = feet;
        self.carry = Carry::default();
        self.player.reset();
        self.player.tick(ground, feet, cam.yaw, body.cur.on_ground > 0.5, DT);
        let eye = to_local(feet, body.eye(1.0));
        let basis = sword::view_basis(cam.yaw, cam.pitch);
        self.carry.aimed(basis);
        let hand = self.player.motion_target(feet, feet, eye, basis, &Swing::new(), guard(), guard(), 0.0);
        self.blade.teleport(&mut self.rig, hand);
        // A saved player may be looking straight into a wall. Start the blade on
        // the player's side of the wall, then let the physical grip meet it normally.
        let blade = self.rig.phys.bodies[self.blade.body];
        let render = |p: V3| feet + Vec3::new(p.x, p.z, -p.y);
        let a = render(blade.world_point(blade.cap_a));
        let b = render(blade.world_point(blade.cap_b));
        let back = Vec3::new(cam.yaw.sin(), 0.0, cam.yaw.cos());
        let radius = blade.radius + 0.003;
        let pad = Vec3::splat(radius);
        let clear = |shift: Vec3| {
            let (a, b) = (a + shift, b + shift);
            let to_hilt = a - body.eye(1.0);
            if ground.raycast_distance(body.eye(1.0), to_hilt, to_hilt.length()).is_some() { return false; }
            let spine = [a, b].map(|v| V3::from_arr(v.to_array()));
            let mut overlaps = false;
            ground.tris_in_box(a.min(b) - pad, a.max(b) + pad, |tri| {
                let tri = tri.map(|v| V3::from_arr(v.to_array()));
                let (p, q) = segment_triangle(spine[0], spine[1], &tri);
                overlaps |= (p - q).len_sq() < radius * radius;
            });
            !overlaps
        };
        if !clear(Vec3::ZERO) {
            let step = blade.radius.max(0.01);
            let max = (hand.0.x.hypot(hand.0.y) + blade.radius) / step;
            if let Some(clear_step) = (1..=max.ceil() as usize).find(|&i| clear(back * (i as f32 * step))) {
                let shift = back * (clear_step as f32 * step);
                let body = &mut self.rig.phys.bodies[self.blade.body];
                body.x += V3::from_arr([shift.x, -shift.z, shift.y]);
                body.x_prev = body.x;
            }
        }
        self.rig.phys.surface_hits.clear();
        self.rig.save_pose();
        let (grip, q) = self.blade.pose(&self.rig, 1.0);
        self.player.advance_arm(feet, cam.yaw, feet, grip, q, DT);
    }

    pub(crate) fn tick(&mut self, you: &mut You, ground: &Collision, tune: &Tuning, dt: f32) -> Vec<Event> {
        self.tick_with_equip(you, ground, tune, dt, false)
    }

    pub(crate) fn tick_with_equip(&mut self, you: &mut You, ground: &Collision, tune: &Tuning, dt: f32, regrip: bool) -> Vec<Event> {
        let body = &you.body;
        let grounded = body.cur.on_ground > 0.5;
        let took_off = body.jumping && body.prev.on_ground > 0.5;
        let rising = !grounded && body.cur.vy > 0.0;
        let command = you.swing.tick_with_jump(dt, took_off.then_some(*you.last_pose), rising);
        let feet = body.feet(1.0);
        let speed = (feet - body.feet(0.0)).with_y(0.0).length() / dt;
        let sprint = you.sprint_held && grounded && speed > tune.walk_speed;
        let carried = self.carry.pose(you.swing.phase == Phase::Guard, sprint, speed, dt, command, &tune.sword);
        let basis = you.cut_aim.tick(you.swing, sword::view_basis(you.cam_yaw, you.cam_pitch), dt);
        self.carry.aimed(basis);
        let yaw = player_body::heading(basis);
        let origin = self.rig.origin;
        let eye = to_local(origin, body.eye(1.0));
        self.player.tick(ground, feet, yaw, grounded, dt);
        let target = self.player.motion_target(feet, origin, eye, basis, you.swing, command, carried, dt);
        *you.last_pose = sword::unplace(eye, basis, target.0, target.1);
        if regrip { self.blade.teleport(&mut self.rig, target); }
        self.blade.set_force(&mut self.rig, &tune.sword, Sword::force_for(you.swing, &tune.combat));
        self.blade.drive_pose(&mut self.rig, you.swing, target, dt);
        self.rig.step(dt, ground);
        let (grip, q) = self.blade.pose(&self.rig, 1.0);
        if you.swing.striking() && self.blade.scenery_impact(&self.rig) {
            you.swing.hit_scenery(sword::unplace(eye, basis, grip, q));
        }
        self.player.advance_arm(feet, yaw, origin, grip, q, dt);
        if let Some((dir, heavy)) = you.swing.started {
            *you.landed = false;
            let pan = match dir { Dir::Cut(r, _) => 0.3 * r, Dir::Thrust => 0.0 };
            vec![Event::Swing { yours: true, dir, heavy, pan }]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn draw(&self, gpu: &Gpu, ground: &Collision, body: &Body, cam: &mut Camera, aim: &CutAim, alpha: f32) {
        self.draw_with_cast(gpu, ground, body, cam, aim, alpha, None);
    }

    pub(crate) fn draw_with_cast(&self, gpu: &Gpu, ground: &Collision, body: &Body, cam: &mut Camera, aim: &CutAim,
        alpha: f32, cast: Option<&crate::casting::Casting>) {
        let basis = aim.render(sword::view_basis(cam.yaw, cam.pitch), alpha);
        let physical = self.blade.pose(&self.rig, alpha);
        let (grip, q) = if body.fly { physical } else { self.carry.drawn(physical, to_local(self.rig.origin, body.eye(alpha)), basis, alpha) };
        let model = sword::mesh_model(self.rig.model(), grip, q);
        let blade_visible = !body.fly && cast.is_none_or(|c| c.has_sword());
        for (part, &id) in self.prop.parts.iter().zip(&self.prop_ids) {
            gpu.set_dynamic_visible(id, blade_visible);
            if blade_visible { gpu.update_dynamic(id, &part.0, model); }
        }
        let feet = body.feet(alpha);
        let yaw = player_body::heading(basis);
        let (pose, _) = self.player.pose(feet, yaw, self.rig.origin, grip, q, alpha);
        if !body.fly {
            cam.pos = if body.third { third_person_camera(ground, body.eye(alpha), cam.pos) }
                else { self.player.clear_collar(cam.pos, cam.yaw, &pose, feet, yaw) };
        }
        self.player.draw(gpu, &pose, feet, yaw, !body.third, body.fly);
        if let Some(cast) = cast {
            let palms = self.player.hand_inputs(&pose, feet, yaw, cast.origin);
            gpu.set_spell_frame(&crate::live_magic::frame(cast, palms, alpha));
        }
    }

    pub(crate) fn hide(&self, gpu: &Gpu) {
        for &id in &self.prop_ids { gpu.set_dynamic_visible(id, false); }
        // The fly-camera path hides all armour without skinning a pose.
        self.player.draw(gpu, &[], Vec3::ZERO, 0.0, false, true);
    }
}

pub(crate) fn third_person_camera(ground: &Collision, eye: Vec3, desired: Vec3) -> Vec3 {
    let arm = desired - eye;
    let Some(dir) = arm.try_normalize() else { return eye };
    let Some(distance) = ground.raycast_distance(eye, dir, arm.length()) else { return desired };
    // Leave the near plane and lens in front of the wall.
    eye + dir * (distance - 0.08).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{find_data_dir, game_to_render};

    #[test]
    #[ignore = "installed Skyrim SE"]
    fn a_charged_bolt_hits_the_trader_interior_and_stays_in_that_cell() {
        use crate::casting::{Casting, Edge};
        use kiln_core::{magic::Equipped, swing::Footwork};
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let exterior = files.references_at((5, -11), 1).unwrap();
        let entry = exterior.iter().find(|r| r.form == 0x1341f).unwrap().teleport.unwrap();
        let room = files.load_interior(0x133c9, &Default::default()).unwrap();
        let ground = Collision::build(&room);
        let feet = game_to_render().transform_point3(entry.pos.into());
        let mut body = Body::at(&ground, feet.x, feet.y, feet.z);
        body.interior = true;
        let cam = Camera { pos: body.eye(1.0), yaw: -entry.rot[2], pitch: -0.55, fov_y: 70f32.to_radians() };
        let t = Tuning::default();
        let mut avatar = IndoorAvatar::load(files.archives(), &ground, &body, &cam, &t).unwrap();
        let records = kiln_formats::magic::MagicRecords::read_merged(files.index()).unwrap();
        let mut cast = Casting::load(&records, feet).unwrap();
        let spell = cast.recipe([0, 1], 0).unwrap();
        let before = cast.caster.magicka;
        let direction = sword::view_basis(cam.yaw, cam.pitch).rotate(V3::Y);
        let (mut swing, mut aim, mut last, mut landed) = (Swing::new(), CutAim::default(), guard(), false);
        let button = |down| Edge::Button { hand: 0, down, feet: Footwork::Standing, flick: None };
        cast.queue(Edge::Equip(0, Equipped::Spell(spell.clone())));
        cast.queue(button(true));
        let mut contact = None;
        for k in 0..100 {
            if k == spell.charge_ticks() { cast.queue(button(false)); }
            body.tick(&ground, 0., 0., cam.yaw, 0);
            let mut you = You { body: &mut body, swing: &mut swing, cut_aim: &mut aim, last_pose: &mut last,
                landed: &mut landed, cam_yaw: cam.yaw, cam_pitch: cam.pitch, sprint_held: false };
            cast.tick_unopposed(&mut avatar, &mut you, &ground, &t, [direction; 2]);
            if let Some(burst) = cast.bursts.first() {
                assert!(burst.impact.hits.is_empty());
                contact = Some(burst.impact.point);
                break;
            }
        }
        let contact = contact.expect("no collision with the Trader interior");
        let mana = cast.caster.magicka;
        assert!((before - mana - spell.cost()).abs() < 0.001 && cast.bolts.is_empty());
        cast.queue(button(true));
        cast.enter_scene(feet + Vec3::X * 100.0);
        assert!(cast.bolts.is_empty() && cast.bursts.is_empty());
        assert!(cast.caster.hands[0].charge().is_none() && matches!(cast.caster.hands[0].equipped(), Equipped::Spell(_)));
        assert_eq!(cast.caster.magicka, mana);
        cast.queue(Edge::Equip(0, Equipped::Sword));
        for returning in [false, true] {
            if returning {
                // A restored physical rig starts in right guard. The saved left sword must
                // reach its actual grip before the first contact or interpolated draw.
                let eye = to_local(avatar.rig.origin, body.eye(1.));
                avatar.blade.teleport(&mut avatar.rig, sword::place(eye, sword::view_basis(cam.yaw, cam.pitch), guard()));
                cast.enter_scene(feet);
            }
            body.tick(&ground, 0., 0., cam.yaw, 0);
            let mut you = You { body: &mut body, swing: &mut swing, cut_aim: &mut aim, last_pose: &mut last,
                landed: &mut landed, cam_yaw: cam.yaw, cam_pitch: cam.pitch, sprint_held: false };
            cast.tick_unopposed(&mut avatar, &mut you, &ground, &t, [direction; 2]);
        }
        let basis = aim.render(sword::view_basis(cam.yaw, cam.pitch), 1.);
        let eye = to_local(avatar.rig.origin, body.eye(1.));
        let wanted = sword::place(eye, basis, last).0;
        assert!((wanted - sword::place(eye, basis, guard()).0).len() > 0.08);
        assert!((avatar.blade.pose(&avatar.rig, 0.).0 - wanted).len() < 0.001, "left blade crossed the body on arrival");
        println!("Trader scenery hit at {contact:?}, cost {:.2} magicka, door preserved the equipped recipe and resources", spell.cost());
    }

    #[test]
    #[ignore = "installed Skyrim SE"]
    fn third_person_arrivals_keep_the_lens_in_front_of_each_door() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let exterior = files.references_at((5, -11), 1).unwrap();
        for (cell, door) in [(0x133c9, 0x1341f), (0x133c9, 0x70e69), (0x133c6, 0x13424)] {
            let entry = exterior.iter().find(|r| r.form == door).unwrap().teleport.unwrap();
            let room = files.load_interior(cell, &Default::default()).unwrap();
            let ground = Collision::build(&room);
            let eye = game_to_render().transform_point3(Vec3::from(entry.pos)) + Vec3::Y * crate::EYE;
            let cam = Camera { pos: eye, yaw: -entry.rot[2], pitch: 0.0, fov_y: 70f32.to_radians() };
            let desired = eye - cam.dir() * 3.5 + Vec3::Y * 0.3;
            let dir = (desired - eye).normalize();
            let wall = ground.raycast_distance(eye, dir, desired.distance(eye)).expect("unclamped camera crosses door");
            let camera = third_person_camera(&ground, eye, desired);
            let distance = eye.distance(camera);
            println!("door {door:06X}: first solid {wall:.3} m behind player, camera {distance:.3} m behind player");
            assert!(distance > 0.15 && distance + 0.079 < wall, "unexpected camera clearance for {door:06X}");
            assert!(ground.raycast_distance(eye, dir, distance).is_none(), "third-person view is behind the door");
        }
    }

    #[test]
    #[ignore = "installed Skyrim SE"]
    fn carried_blade_follows_the_hand_inside_each_stop() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let exterior = files.references_at((5, -11), 1).unwrap();
        let tune = Tuning::default();
        for (cell, door) in [(0x133c9, 0x1341f), (0x133c6, 0x13424)] {
            let entry = exterior.iter().find(|r| r.form == door).unwrap().teleport.unwrap();
            let room = files.load_interior(cell, &Default::default()).unwrap();
            let ground = Collision::build(&room);
            let feet = game_to_render().transform_point3(entry.pos.into());
            let mut body = Body::at(&ground, feet.x, feet.y, feet.z);
            body.interior = true;
            let mut cam = Camera { pos: body.eye(1.0), yaw: -entry.rot[2], pitch: 0.0, fov_y: 70f32.to_radians() };
            let mut avatar = IndoorAvatar::load(files.archives(), &ground, &body, &cam, &tune).unwrap();
            let elbow = avatar.player.character().skel.find("NPC R Forearm [RLar]").unwrap();
            for face_door in [false, true] {
                if face_door {
                    body.set(feet);
                    cam.yaw += std::f32::consts::PI;
                    avatar.enter(&ground, &body, &cam);
                }
                let (mut swing, mut aim, mut last_pose, mut landed) = (Swing::new(), CutAim::default(), guard(), false);
                let (mut grip_miss, mut elbow_step, mut tip_speed) = (0.0f32, 0.0f32, 0.0f32);
                let mut previous_elbow: Option<Vec3> = None;
                for i in 0..90 {
                    if i == 20 && !face_door { swing.primary_press(last_pose); swing.release_primary(); }
                    let forward = if !face_door && i < 12 { 1.0 } else { 0.0 };
                    assert!(body.tick(&ground, 0.0, forward, cam.yaw, 0));
                    let mut you = You { body: &mut body, swing: &mut swing, cut_aim: &mut aim, last_pose: &mut last_pose,
                        landed: &mut landed, cam_yaw: cam.yaw, cam_pitch: cam.pitch, sprint_held: false };
                    avatar.tick(&mut you, &ground, &tune, DT);
                    tip_speed = tip_speed.max(avatar.blade.tip_speed(&avatar.rig));
                    for alpha in [0.25, 0.5, 0.75, 1.0] {
                        let (grip, q) = avatar.blade.pose(&avatar.rig, alpha);
                        let yaw = player_body::heading(aim.render(sword::view_basis(cam.yaw, cam.pitch), alpha));
                        let at = body.feet(alpha);
                        let (bones, error) = avatar.player.pose(at, yaw, avatar.rig.origin, grip, q, alpha);
                        assert!(error.is_finite() && bones.iter().all(|m| m.is_finite()), "non-finite pose at {cell:06X} tick {i}");
                        grip_miss = grip_miss.max(error);
                        if alpha == 1.0 {
                            let offset = crate::char_model(at, yaw).transform_point3(bones[elbow].w_axis.truncate()) - body.eye(alpha);
                            if let Some(previous) = previous_elbow { elbow_step = elbow_step.max(offset.distance(previous)); }
                            previous_elbow = Some(offset);
                        }
                    }
                }
                let (grip, _) = avatar.blade.pose(&avatar.rig, 1.0);
                let settled_gap = (grip - avatar.rig.phys.bodies[avatar.blade.anchor].x).len();
                println!("CELL {cell:06X}, facing door {face_door}: max grip error {grip_miss:.5} m, elbow step {elbow_step:.3} m, peak tip {tip_speed:.2} m/s, settled gap {settled_gap:.3} m");
                assert!(grip_miss < 0.005 && elbow_step < 0.15);
                assert!(settled_gap < 0.04 && (!face_door || tip_speed < 2.0));
            }
        }
    }
}

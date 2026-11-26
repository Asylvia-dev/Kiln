//! An unopposed player uses the usual gait, arm solver and physical blade.
//! Only the hilt anchor and the blade occupy the interior's local physics frame.
use crate::{body::Prop, collision::Collision, fight::{Event, You}, gpu::{Camera, Gpu},
    player_body::{self, PlayerBody}, ragdoll::Ragdoll, sword::{self, Carry, Sword},
    to_local, tuning::Tuning, world::WorldFiles, Body, DT, SWORD};
use glam::Vec3;
use kiln_core::swing::{guard, CutAim, Dir, Phase, Swing};

pub(crate) struct IndoorAvatar {
    player: PlayerBody,
    rig: Ragdoll,
    blade: Sword,
    carry: Carry,
    prop: Prop,
    prop_ids: Vec<usize>,
}

impl IndoorAvatar {
    pub(crate) fn new(files: &WorldFiles, gpu: &mut Gpu, ground: &Collision, body: &Body, cam: &Camera, tune: &Tuning) -> Result<Self, String> {
        let mut player = PlayerBody::load(files.archives())?;
        let prop = Prop::load(files.archives(), SWORD, &["Scb"])?;
        let mut rig = Ragdoll::build(player.character(), &Default::default(), body.feet(1.0), cam.yaw);
        let hand = sword::place(to_local(rig.origin, body.eye(1.0)), sword::view_basis(cam.yaw, cam.pitch), guard());
        let blade = Sword::attach_against(&mut rig, hand, &tune.sword, &[]);
        player.upload(gpu);
        let prop_ids = prop.parts.iter().map(|(v, i, tex, alpha, two)| gpu.add_dynamic(v, i, tex, *alpha, *two)).collect();
        let mut avatar = Self { player, rig, blade, carry: Carry::default(), prop, prop_ids };
        avatar.enter(ground, body, cam);
        Ok(avatar)
    }

    pub(crate) fn enter(&mut self, ground: &Collision, body: &Body, cam: &Camera) {
        let feet = body.feet(1.0);
        self.rig.origin = feet;
        self.carry = Carry::default();
        self.player.reset();
        self.player.tick(ground, feet, cam.yaw, body.cur.on_ground > 0.5, DT);
        let eye = to_local(feet, body.eye(1.0));
        let basis = sword::view_basis(cam.yaw, cam.pitch);
        let hand = self.player.motion_target(feet, feet, eye, basis, &Swing::new(), guard(), guard(), 0.0);
        self.blade.teleport(&mut self.rig, hand);
        self.rig.phys.surface_hits.clear();
        self.rig.save_pose();
        self.player.advance_arm(feet, cam.yaw, feet, hand.0, hand.1, DT);
    }

    pub(crate) fn tick(&mut self, you: &mut You, ground: &Collision, tune: &Tuning, dt: f32) -> Vec<Event> {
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
        let yaw = player_body::heading(basis);
        let origin = self.rig.origin;
        let eye = to_local(origin, body.eye(1.0));
        self.player.tick(ground, feet, yaw, grounded, dt);
        let target = self.player.motion_target(feet, origin, eye, basis, you.swing, command, carried, dt);
        *you.last_pose = sword::unplace(eye, basis, target.0, target.1);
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
        let (grip, q) = self.blade.pose(&self.rig, alpha);
        let model = sword::mesh_model(self.rig.model(), grip, q);
        for (part, &id) in self.prop.parts.iter().zip(&self.prop_ids) {
            gpu.set_dynamic_visible(id, !body.fly);
            if !body.fly { gpu.update_dynamic(id, &part.0, model); }
        }
        let feet = body.feet(alpha);
        let yaw = player_body::heading(aim.render(sword::view_basis(cam.yaw, cam.pitch), alpha));
        let (pose, _) = self.player.pose(feet, yaw, self.rig.origin, grip, q, alpha);
        if !body.fly {
            cam.pos = if body.third { third_person_camera(ground, body.eye(alpha), cam.pos) }
                else { self.player.clear_collar(cam.pos, cam.yaw, &pose, feet, yaw) };
        }
        self.player.draw(gpu, &pose, feet, yaw, !body.third, body.fly);
    }

    pub(crate) fn hide(&self, gpu: &Gpu) {
        for &id in &self.prop_ids { gpu.set_dynamic_visible(id, false); }
        // The fly-camera path hides all armour without skinning a pose.
        self.player.draw(gpu, &[], Vec3::ZERO, 0.0, false, true);
    }
}

fn third_person_camera(ground: &Collision, eye: Vec3, desired: Vec3) -> Vec3 {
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
}

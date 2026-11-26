//! Your own body when you fall: a limp ragdoll of your skeleton, taking over from your drawn pose
//! at the moment of death through the same body physics as his, until the fight restarts.

use crate::body::Character;
use crate::collision::Collision;
use crate::ragdoll::Ragdoll;
use glam::Vec3;
use kiln_core::m::*;
use kiln_formats::nif;

pub struct Collapse {
    pub rd: Ragdoll,
    /// Falling now (from your death until the restart).
    pub active: bool,
    /// Head body, and the camera's offset from the head at the moment you fell (render space).
    head: usize,
    pub eye_offset: Vec3,
    /// The camera on the last two ticks and its speed: it follows the head through a critically
    /// damped spring (`fight.fallen_follow`), so the killing blow's jerk of the head doesn't snap the view.
    cam: (Vec3, Vec3),
    cam_rate: Vec3,
    /// Seconds since you fell.
    time: f32,
}

impl Collapse {
    /// Your skeleton's ragdoll, built once at bind with its joints fitted there (as for his body),
    /// dormant until you fall. `origin` is his physics world's origin, so your body capsules in
    /// his world carry over to it one to one.
    pub fn build(ch: &Character, rag: &nif::Ragdoll, origin: Vec3) -> Collapse {
        let mut rd = Ragdoll::build(ch, rag, origin, 0.0);
        rd.fix_hinge_signs(V3::Y);
        rd.recentre_twists();
        let head = rd.names.iter().position(|n| n.contains("Head")).unwrap_or(0);
        Collapse { rd, active: false, head, eye_offset: Vec3::ZERO, cam: (Vec3::ZERO, Vec3::ZERO), cam_rate: Vec3::ZERO, time: 0.0 }
    }

    /// You fall: every body takes the frame and motion of your capsule on the same bone in his
    /// world (`capsules`: body index there, skeleton bone), and the camera keeps its offset from
    /// the head so the view does not pop.
    pub fn fall(&mut self, his: &Ragdoll, capsules: &[(usize, usize, V3)], origin: Vec3, eye: Vec3, eye_rate: Vec3) {
        self.rd.origin = origin;
        for i in 0..self.rd.phys.bodies.len() {
            let Some(bone) = self.rd.body_bone[i] else { continue };
            let Some(&(id, _, _)) = capsules.iter().find(|c| c.1 == bone) else { continue };
            let from = his.phys.bodies[id];
            let b = &mut self.rd.phys.bodies[i];
            (b.x, b.q, b.x_prev, b.q_prev, b.v, b.w) = (from.x, from.q, from.x_prev, from.q_prev, from.v, from.w);
        }
        self.rd.save_pose();
        self.active = true;
        self.eye_offset = eye - self.head_at(1.0);
        (self.cam, self.cam_rate, self.time) = ((eye, eye), eye_rate, 0.0);
    }

    /// The body that took the capsule `part` in his world: where a killing blow lands.
    pub fn body_of(&self, capsules: &[(usize, usize, V3)], part: usize) -> Option<usize> {
        let bone = capsules.iter().find(|c| c.0 == part)?.1;
        self.rd.body_bone.iter().position(|b| *b == Some(bone))
    }

    /// One tick of the fall. `ft` gives the camera's follow rate, lift above the head and settle time.
    pub fn step(&mut self, dt: f32, ground: &Collision, ft: &crate::fight::FightTune) {
        if !self.active { return; }
        self.rd.step(dt, ground);
        // The view starts where your eye was and settles a little above the head as you go down,
        // so it watches the fight from the ground rather than from inside your own collar.
        self.time += dt;
        let u = (self.time / ft.fallen_settle.max(1e-3)).min(1.0);
        let offset = self.eye_offset.lerp(Vec3::Y * ft.fallen_lift, u * u * (3.0 - 2.0 * u));
        let target = self.head_at(1.0) + offset;
        let (w, x) = (ft.fallen_follow, self.cam.1 - target);
        let e = (-w * dt).exp();
        let t = (self.cam_rate + x * w) * dt;
        self.cam_rate = (self.cam_rate - t * w) * e;
        self.cam = (self.cam.1, target + (x + t) * e);
    }

    /// The head's position (render space) between the last two ticks.
    pub fn head_at(&self, alpha: f32) -> Vec3 {
        let (x, _) = self.rd.body_pose(self.head, alpha);
        self.rd.origin + Vec3::new(x.x, x.z, -x.y)
    }

    /// The camera while you are down: following the falling head, between the last two ticks.
    pub fn eye(&self, alpha: f32) -> Vec3 {
        self.cam.0.lerp(self.cam.1, alpha)
    }

    /// Centre of mass (render space), for your feet to follow.
    pub fn centre(&self) -> Vec3 {
        let c = self.rd.com();
        self.rd.origin + Vec3::new(c.x, c.z, -c.y)
    }
}

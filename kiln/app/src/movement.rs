use crate::{step_player, Collision, Ground, PState, Tune, Vec3, DEFAULTS, DT, EYE, FLAG_JUMP};

/// Step smoothing: a critically damped spring from the eye toward the feet while on the ground,
/// so stairs and kerbs read as a glide with no sudden starts. In the air (jumps, falls) it
/// follows exactly. Never lags more than 0.6 m. Returns (height, velocity).
fn smooth_eye(prev: f32, vel: f32, target: f32, grounded: bool, dt: f32) -> (f32, f32) {
    if !grounded || (target - prev).abs() > 1.0 {
        return (target, 0.0);
    }
    let omega = 13.0;
    let x = prev - target;
    let e = (-omega * dt).exp();
    let t = (vel + omega * x) * dt;
    let v = (vel - omega * t) * e;
    let y = target + (x + t) * e;
    (y.clamp(target - 0.6, target + 0.6), v)
}

/// The player body: the core's movement, ticked at a fixed rate, drawn between ticks.
pub(crate) struct Body {
    pub(crate) prev: PState,
    pub(crate) cur: PState,
    // Smoothed height at each simulation sample; the physical grip and the rendered eye share it.
    pub(crate) eye_prev: f32,
    pub(crate) eye_height: f32,
    pub(crate) eye_velocity: f32,
    pub(crate) jumping: bool,
    pub(crate) acc: f32,
    pub(crate) tune: Tune,
    pub(crate) fly: bool,
    pub(crate) third: bool,
    pub(crate) limits: (f32, f32, f32, f32),
    pub(crate) streaming: bool,
    pub(crate) interior: bool,
}

impl Body {
    pub(crate) fn new(ground: &Collision, x: f32, z: f32) -> Body {
        let y = ground.floor(x, 10_000.0, z);
        Body::at(ground, x, y, z)
    }
    /// Nearest open ground to (x, z): a spot with one surface and nothing overhead.
    pub(crate) fn spawn(ground: &Collision, x: f32, z: f32) -> Body {
        for ring in 0..40 {
            let r = ring as f32 * 0.75;
            let steps = (ring * 6).max(1);
            for k in 0..steps {
                let a = k as f32 / steps as f32 * std::f32::consts::TAU;
                let (px, pz) = (x + a.cos() * r, z + a.sin() * r);
                let s = ground.surfaces_at(px, pz);
                if s.len() == 1 && s[0] > ground.water(px, pz) + 1.5 && ground.collide(px, s[0], pz, 2.0) == (px, pz) {
                    return Body::at(ground, px, s[0], pz);
                }
            }
        }
        // An ocean cell may have no open, dry spawn. Start at swimming depth there.
        let floor = ground.floor(x, 10_000.0, z);
        Body::at(ground, x, floor.max(ground.water(x, z) - kiln_core::player::SWIM_DEPTH), z)
    }
    pub(crate) fn at(ground: &Collision, x: f32, y: f32, z: f32) -> Body {
        let s = PState { x, y, z, on_ground: 1.0, stamina: 100.0, max_stamina: 100.0, ..Default::default() };
        let e = ground.half_extent;
        Body { prev: s, cur: s, eye_prev: y, eye_height: y, eye_velocity: 0.0, jumping: false, acc: 0.0, tune: DEFAULTS, fly: false, third: false, streaming: false, interior: false, limits: (e.0 + 8.0, e.1 - 8.0, e.2 + 8.0, e.3 - 8.0) }
    }
    pub(crate) fn tick(&mut self, ground: &Collision, mx: f32, mz: f32, yaw: f32, flags: u32) -> bool {
        self.prev = self.cur;
        step_player(&mut self.cur, mx, mz, yaw, flags, 1.0, ground, &self.tune, DT);
        if self.streaming || self.interior {
            let supported = if self.interior { ground.floor(self.cur.x, self.cur.y, self.cur.z).is_finite() }
                else { ground.terrain(self.cur.x, self.cur.z).is_some() };
            if !supported || !self.cur.y.is_finite() {
                self.cur = self.prev;
                self.eye_prev = self.eye_height;
                return false;
            }
        } else {
            let l = self.limits;
            self.cur.x = self.cur.x.clamp(l.0, l.1);
            self.cur.z = self.cur.z.clamp(l.2, l.3);
        }
        if !self.cur.y.is_finite() || (!self.streaming && self.cur.y < -500.0) {
            let y = ground.floor(self.cur.x, 10_000.0, self.cur.z);
            self.cur.y = if y.is_finite() { y } else { 0.0 };
            self.cur.vy = 0.0;
        }
        self.eye_prev = self.eye_height;
        // The low vertical speed at the apex is part of the jump. Switching to
        // stair smoothing there made the eye fall behind and snap down on descent.
        let took_off = self.prev.on_ground > 0.5 && flags & FLAG_JUMP != 0;
        self.jumping = self.cur.on_ground < 0.5 && (self.jumping || took_off);
        let smooth_step = self.cur.on_ground > 0.5 || (!self.jumping && self.cur.vy.abs() < 2.5);
        (self.eye_height, self.eye_velocity) = smooth_eye(self.eye_prev, self.eye_velocity, self.cur.y, smooth_step, DT);
        true
    }
    pub(crate) fn eye(&self, alpha: f32) -> Vec3 {
        let mut eye = self.feet(alpha);
        eye.y = self.eye_prev + (self.eye_height - self.eye_prev) * alpha + EYE;
        eye
    }
    pub(crate) fn feet(&self, alpha: f32) -> Vec3 {
        let (a, b) = (self.prev, self.cur);
        Vec3::new(a.x + (b.x - a.x) * alpha, a.y + (b.y - a.y) * alpha, a.z + (b.z - a.z) * alpha)
    }
    pub(crate) fn set(&mut self, p: Vec3) {
        self.cur.x = p.x;
        self.cur.y = p.y;
        self.cur.z = p.z;
        self.cur.vx = 0.0;
        self.cur.vy = 0.0;
        self.cur.vz = 0.0;
        self.eye_prev = p.y;
        self.eye_height = p.y;
        self.jumping = false;
        self.eye_velocity = 0.0;
        self.prev = self.cur;
    }
}

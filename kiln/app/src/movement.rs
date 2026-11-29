use crate::{step_player, Collision, Ground, PState, Tune, Vec3, DEFAULTS, DT, EYE, FLAG_JUMP};

/// The eye's height relative to the feet, between ticks.
#[derive(Clone, Copy, Default)]
pub(crate) struct EyeRide {
    /// In the air the eye rides the feet, and `velocity` is how fast its leftover lag is closing.
    /// On the ground `velocity` is the eye's own.
    riding: bool,
    velocity: f32,
}

/// Step smoothing: a critically damped spring from the eye toward the feet while on the ground,
/// so stairs and kerbs read as a glide with no sudden starts. In the air (jumps, falls) the eye
/// rides the feet, and whatever lag it carried off the ground closes on the same spring: it used
/// to vanish in one tick, a drop of up to 17 cm between two frames when a fall began. A jump
/// still takes the eye with the feet exactly, since the sword hand is placed from it, and the eye
/// stops with the feet on landing, as before. Never lags more than 0.6 m. `feet` is last tick's
/// and this tick's height. Returns the eye's new height.
fn smooth_eye(prev: f32, ride: &mut EyeRide, feet: (f32, f32), grounded: bool, jumped: bool, dt: f32) -> f32 {
    let (was, target) = feet;
    if (target - prev).abs() > 1.0 {
        *ride = EyeRide::default();
        return target;
    }
    let omega = 13.0;
    let feet_speed = (target - was) / dt;
    let (x, v) = match (grounded, ride.riding) {
        (true, _) => (prev - target, ride.velocity),
        (false, true) => (prev - was, ride.velocity),
        // A jump takes the eye up with the feet at once. A fall starts at the eye's own speed.
        (false, false) if jumped => (0.0, 0.0),
        (false, false) => (prev - was, ride.velocity - feet_speed),
    };
    let e = (-omega * dt).exp();
    let t = (v + omega * x) * dt;
    *ride = EyeRide { riding: !grounded, velocity: (v - omega * t) * e };
    (target + (x + t) * e).clamp(target - 0.6, target + 0.6)
}

/// The player body: the core's movement, ticked at a fixed rate, drawn between ticks.
pub(crate) struct Body {
    pub(crate) prev: PState,
    pub(crate) cur: PState,
    // Smoothed height at each simulation sample; the physical grip and the rendered eye share it.
    pub(crate) eye_prev: f32,
    pub(crate) eye_height: f32,
    pub(crate) eye_ride: EyeRide,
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
        Body { prev: s, cur: s, eye_prev: y, eye_height: y, eye_ride: EyeRide::default(), jumping: false, acc: 0.0, tune: DEFAULTS, fly: false, third: false, streaming: false, interior: false, limits: (e.0 + 8.0, e.1 - 8.0, e.2 + 8.0, e.3 - 8.0) }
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
        self.eye_height = smooth_eye(self.eye_prev, &mut self.eye_ride, (self.prev.y, self.cur.y), smooth_step, took_off, DT);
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
        self.eye_ride = EyeRide::default();
        self.prev = self.cur;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Walk off a 1.2 m ledge with the eye still lagging from a step up: until the landing, the
    /// eye's speed may not change between two ticks by more than gravity and the spring allow.
    #[test]
    fn a_fall_that_starts_with_the_eye_lagging_has_no_jolt() {
        let (dt, gravity) = (DT, 20.0);
        let (mut feet, mut vy, mut eye, mut ride) = (0.25f32, 0.0f32, 0.0f32, EyeRide::default());
        let (mut last_speed, mut worst) = (0.0f32, 0.0f32);
        for tick in 0..90 {
            let was = feet;
            let airborne = (10..40).contains(&tick) && feet > -0.95;
            if airborne { vy -= gravity * dt; feet += vy * dt; } else { vy = 0.0; if tick >= 10 { feet = feet.min(-0.95); } }
            let smooth = !airborne || vy.abs() < 2.5;
            let next = smooth_eye(eye, &mut ride, (was, feet), smooth, false, dt);
            let speed = (next - eye) / dt;
            if tick > 0 && airborne { worst = worst.max((speed - last_speed).abs()); }
            (eye, last_speed) = (next, speed);
        }
        assert!((eye - feet).abs() < 0.01, "the eye settles on the feet: {eye} vs {feet}");
        // The old rule changed the eye's speed by about 10 m/s in one tick as the fall began.
        assert!(worst < 2.0, "eye speed changed by {worst} m/s in one tick of the fall");
    }

    #[test]
    fn a_jump_lifts_the_eye_with_the_feet() {
        let mut ride = EyeRide::default();
        // Even from a slope, where the eye trails the feet a little at take-off.
        let eye = smooth_eye(1.008, &mut ride, (1.0, 1.1), false, true, DT);
        assert!((eye - 1.1).abs() < 1e-5);
        let next = smooth_eye(eye, &mut ride, (1.1, 1.19), false, false, DT);
        assert!((next - 1.19).abs() < 1e-5);
    }
}

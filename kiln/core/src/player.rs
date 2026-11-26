//! Player movement. One function, run on any ground: the procedural test world, or a world
//! loaded from the player's own install. Metres, Y up, forward is -Z at yaw 0.

use crate::tune::*;
use crate::world::{World, HALF, WATER};

pub const FLAG_JUMP: u32 = 1;
pub const FLAG_SPRINT: u32 = 2;
pub const FLAG_ATTACK: u32 = 4;
pub const FLAG_CAST: u32 = 8;

pub const RADIUS: f32 = 0.4;
pub const SWIM_DEPTH: f32 = 1.4;
/// Highest ledge you walk up without jumping.
pub const STEP: f32 = 0.45;

/// What movement needs to know about the world.
pub trait Ground {
    /// Height of the highest walkable surface at (x, z) no higher than `feet + STEP`.
    fn floor(&self, x: f32, feet: f32, z: f32) -> f32;
    /// Pushes a body of radius `r` standing at `feet` out of walls; returns the new (x, z).
    fn collide(&self, x: f32, feet: f32, z: f32, r: f32) -> (f32, f32);
    /// Water surface at (x, z), if any.
    fn water(&self, _x: f32, _z: f32) -> f32 {
        f32::NEG_INFINITY
    }
    /// Half-size of the walkable square around the origin.
    fn bounds(&self) -> f32 {
        f32::MAX
    }
}

impl Ground for World {
    fn floor(&self, x: f32, _feet: f32, z: f32) -> f32 {
        self.height_at(x, z)
    }
    fn collide(&self, x: f32, _feet: f32, z: f32, r: f32) -> (f32, f32) {
        World::collide(self, x, z, r)
    }
    fn water(&self, _x: f32, _z: f32) -> f32 {
        WATER
    }
    fn bounds(&self) -> f32 {
        HALF - 4.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PState {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub vx: f32,
    pub vy: f32,
    pub vz: f32,
    pub yaw: f32,
    pub on_ground: f32,
    pub stamina: f32,
    pub max_stamina: f32,
}

/// One fixed step of movement. `speed_mult` carries skill bonuses.
pub fn step_player<G: Ground + ?Sized>(p: &mut PState, mx: f32, mz: f32, yaw: f32, flags: u32, speed_mult: f32, w: &G, t: &Tune, dt: f32) {
    let (mut mx, mut mz) = (mx.clamp(-1.0, 1.0), mz.clamp(-1.0, 1.0));
    let len = libm::sqrtf(mx * mx + mz * mz);
    if len > 1.0 {
        mx /= len;
        mz /= len;
    }
    let moving = len > 0.05;
    p.yaw = yaw;
    let water = w.water(p.x, p.z);
    let swim_floor = water - SWIM_DEPTH;
    let swimming = w.floor(p.x, p.y, p.z) < swim_floor && p.y <= swim_floor + 0.05;
    let sprint = flags & FLAG_SPRINT != 0 && moving && p.stamina > 1.0 && !swimming;
    let mut speed = t[WALK_SPEED] * speed_mult;
    if sprint { speed *= t[SPRINT_MULT]; }
    if swimming { speed *= 0.55; }

    let (s, c) = (libm::sinf(yaw), libm::cosf(yaw));
    let tx = (-s * mz + c * mx) * speed;
    let tz = (-c * mz - s * mx) * speed;
    let rate = if p.on_ground > 0.5 { t[GROUND_FRICTION] } else { t[GROUND_FRICTION] * t[AIR_CONTROL] };
    let k = (rate * dt).min(1.0);
    p.vx += (tx - p.vx) * k;
    p.vz += (tz - p.vz) * k;

    if flags & FLAG_JUMP != 0 && p.on_ground > 0.5 {
        p.vy = if swimming { t[JUMP_SPEED] * 0.5 } else { t[JUMP_SPEED] };
        p.on_ground = 0.0;
    }
    p.vy -= t[GRAVITY] * dt;

    let (nx, nz) = w.collide(p.x + p.vx * dt, p.y, p.z + p.vz * dt, RADIUS);
    let lim = w.bounds();
    p.x = nx.clamp(-lim, lim);
    p.z = nz.clamp(-lim, lim);

    let floor = w.floor(p.x, p.y, p.z).max(swim_floor);
    let was_ground = p.on_ground > 0.5;
    p.y += p.vy * dt;
    if p.y <= floor {
        p.y = floor;
        if p.vy < 0.0 { p.vy = 0.0; }
        p.on_ground = 1.0;
    } else if was_ground && p.vy <= 0.0 && p.y - floor < 0.6 {
        // Stick to the ground walking downhill.
        p.y = floor;
        p.vy = 0.0;
        p.on_ground = 1.0;
    } else {
        p.on_ground = 0.0;
    }

    if sprint {
        p.stamina = (p.stamina - t[STAMINA_DRAIN] * dt).max(0.0);
    } else {
        p.stamina = (p.stamina + 12.0 * dt).min(p.max_stamina);
    }
}

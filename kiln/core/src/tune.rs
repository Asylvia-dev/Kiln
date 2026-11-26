//! Live tunables, by index. The order MUST match `src/sim/tunables.js` (a test checks it).

pub const N_TUNE: usize = 27;
pub type Tune = [f32; N_TUNE];

pub const WALK_SPEED: usize = 0;
pub const SPRINT_MULT: usize = 1;
pub const JUMP_SPEED: usize = 2;
pub const GROUND_FRICTION: usize = 3;
pub const AIR_CONTROL: usize = 4;
pub const STAMINA_DRAIN: usize = 5;
pub const GRAVITY: usize = 6;
pub const DAY_LENGTH_MIN: usize = 7;
pub const SPAWN_PRESSURE: usize = 8;
pub const MAX_CREATURES: usize = 9;
pub const SWORD_DAMAGE: usize = 10;
pub const BOLT_DAMAGE: usize = 11;
pub const BOLT_SPEED: usize = 12;
pub const BOLT_COST: usize = 13;
pub const PVP: usize = 14;
pub const SAFE_ZONE: usize = 15;
pub const CREATURE_SPEED: usize = 16;
pub const CREATURE_DAMAGE: usize = 17;
pub const CREATURE_AGGRO: usize = 18;
// 19..=26 are read by the JS shell only (history, net, fx).

pub const DEFAULTS: Tune = [
    5.4, 1.75, 6.2, 10.0, 0.25, 16.0, 20.0, 24.0, 0.5, 18.0, 16.0, 24.0, 30.0, 18.0, 1.0, 45.0, 1.0, 1.0, 1.0,
    10.0, 720.0, 15.0, 140.0, 1.0, 0.0, 1.0, 1.0,
];

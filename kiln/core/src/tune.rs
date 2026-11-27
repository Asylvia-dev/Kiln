//! Indexed movement settings used by the player controller.

pub const N_TUNE: usize = 7;
pub type Tune = [f32; N_TUNE];

pub const WALK_SPEED: usize = 0;
pub const SPRINT_MULT: usize = 1;
pub const JUMP_SPEED: usize = 2;
pub const GROUND_FRICTION: usize = 3;
pub const AIR_CONTROL: usize = 4;
pub const STAMINA_DRAIN: usize = 5;
pub const GRAVITY: usize = 6;
pub const DEFAULTS: Tune = [5.4, 1.75, 6.2, 10.0, 0.25, 16.0, 20.0];

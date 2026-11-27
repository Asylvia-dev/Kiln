//! Kiln's deterministic movement, physics and combat simulation.

/// Fixed simulation ticks per real second.
pub const TICK_HZ: u32 = 60;
pub const DT: f32 = 1.0 / TICK_HZ as f32;

pub mod actor;
pub mod ai;
pub mod health;
pub mod m;
pub mod magic;
pub mod nav;
pub mod physics;
pub mod player;
pub mod rng;
pub mod schedule;
pub mod swing;
pub mod tune;
pub mod world;

#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests {
    use crate::{DT, TICK_HZ};
    use crate::player::{step_player, PState};
    use crate::tune::DEFAULTS;
    use crate::world::{World, RUINS, SHRINE, VILLAGE};

    #[test]
    fn village_and_shrine_are_on_dry_land() {
        let world = World::new(1337);
        for (x, z) in [VILLAGE, SHRINE, RUINS] {
            assert!(world.height_at(x, z) > 1.0, "underwater at {x},{z}");
        }
        assert!(world.features.len() > 500, "forest too thin: {}", world.features.len());
    }

    #[test]
    fn walking_moves_forward_and_stays_on_ground() {
        let world = World::new(1337);
        let (x, z) = (SHRINE.0, SHRINE.1 + 3.0);
        let mut p = PState { x, y: world.height_at(x, z), z, on_ground: 1.0, ..PState::default() };
        // Yaw PI faces +Z, away from the shrine behind the spawn point.
        for _ in 0..TICK_HZ {
            step_player(&mut p, 0.0, 1.0, core::f32::consts::PI, 0, 1.0, &world, &DEFAULTS, DT);
        }
        assert!(p.z - z > 3.0, "moved {}", p.z - z);
        assert!((p.y - world.height_at(p.x, p.z)).abs() < 0.01);
    }
}

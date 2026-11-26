//! Kiln core. Shared by every client (as WebAssembly) and by the authority (WebAssembly in the
//! host's browser today, native in a dedicated server later). Pure: no clock, no I/O, no OS randomness.

pub mod ai;
pub mod ffi;
pub mod health;
pub mod m;
pub mod magic;
pub mod nav;
pub mod physics;
pub mod player;
pub mod rng;
pub mod schedule;
pub mod sim;
pub mod swing;
pub mod tune;
pub mod world;

#[cfg(test)]
mod tests {
    use crate::player::*;
    use crate::sim::*;

    fn wolf(s: &mut Sim) {
        s.species.push(Species { health: 40.0, speed: 6.5, damage: 7.0, aggro: 22.0, attack_range: 1.6, cooldown: 1.1, radius: 0.5 });
    }

    fn run(seed: u32) -> u32 {
        let mut s = Sim::new(seed);
        wolf(&mut s);
        s.auto_species = 0;
        s.player_add(0);
        s.player_add(1);
        for t in 0..1800u32 {
            let f = if t % 40 == 0 { FLAG_ATTACK | FLAG_CAST } else if t % 50 == 0 { FLAG_JUMP } else { FLAG_SPRINT };
            s.player_input(0, ((t / 90) % 3) as f32 - 1.0, 1.0, t as f32 * 0.01, 0.0, f);
            s.player_input(1, 0.0, 1.0, 3.0 - t as f32 * 0.004, -0.1, if t % 33 == 0 { FLAG_CAST } else { 0 });
            s.step();
        }
        s.hash()
    }

    #[test]
    fn same_seed_same_world() {
        assert_eq!(run(7), run(7));
        assert_ne!(run(7), run(8));
    }

    #[test]
    fn village_and_shrine_are_on_dry_land() {
        let s = Sim::new(1337);
        for (x, z) in [crate::world::VILLAGE, crate::world::SHRINE, crate::world::RUINS] {
            assert!(s.world.height_at(x, z) > 1.0, "underwater at {x},{z}");
        }
        assert!(s.world.features.len() > 500, "forest too thin: {}", s.world.features.len());
    }

    #[test]
    fn walking_moves_forward_and_stays_on_ground() {
        let mut s = Sim::new(1337);
        s.player_add(0);
        let z0 = s.players[0].s.z;
        // Yaw PI faces +Z, away from the shrine behind the spawn point.
        for _ in 0..30 { s.player_move(0, 0.0, 1.0, core::f32::consts::PI, 0); }
        let p = s.players[0].s;
        assert!(p.z - z0 > 3.0, "moved {}", p.z - z0);
        assert!((p.y - s.world.height_at(p.x, p.z)).abs() < 0.01);
    }

    #[test]
    fn sword_kills_a_wolf() {
        let mut s = Sim::new(1337);
        wolf(&mut s);
        s.player_add(0);
        let p = s.players[0].s;
        s.spawn(0, p.x, p.z - 1.5, 0);
        for _ in 0..200 {
            s.player_input(0, 0.0, 0.0, 0.0, 0.0, FLAG_ATTACK);
            s.step();
        }
        assert!(s.events.chunks(6).any(|e| e[0] == EV_KILL));
    }
}

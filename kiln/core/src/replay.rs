//! Replay through the native simulation entry points on install-free geometry.

use crate::ai::{AiTune, Brain, Read, Senses};
use crate::m::{v3, V3};
use crate::physics::{Body, Physics, StaticWorld};
use crate::player::{step_player, PState};
use crate::swing::{guard, Phase, Swing};
use crate::tune::DEFAULTS;
use crate::world::{World, SHRINE};
use crate::DT;

const WORLD_SEED: u32 = 1337;
const BRAIN_SEED: u32 = 77;
// (ticks, forward input, primary button). Walk toward the fighter, tap, then buffer a return.
const SCRIPT: &[(u32, f32, bool)] = &[
    (32, 1.0, false), (3, 0.0, true), (11, 0.0, false),
    (2, 0.0, true), (100, 0.0, false),
];

struct Floor;
impl StaticWorld for Floor {
    fn triangles(&self, _: V3, _: V3, out: &mut Vec<[V3; 3]>) {
        out.push([v3(-5.0, -5.0, 0.0), v3(5.0, -5.0, 0.0), v3(0.0, 5.0, 0.0)]);
    }
}

fn replay() -> u32 {
    let world = World::new(WORLD_SEED);
    let (x, z) = (SHRINE.0, SHRINE.1 + 3.0);
    let mut p = PState { x, z, y: world.height_at(x, z), on_ground: 1.0,
        stamina: 100.0, max_stamina: 100.0, ..PState::default() };
    let mut physics = Physics::new();
    physics.bodies.push(Body::capsule(3.0, v3(-0.2, 0.0, 0.35), v3(0.2, 0.0, 0.55), 0.12).0);
    let mut swing = Swing::new();
    let mut pose = guard();
    let mut brain = Brain::new(BRAIN_SEED, AiTune::default());
    let mut held = false;
    let mut touched_floor = false;
    let mut struck = false;
    let mut hash = 0x811c_9dc5u32;
    for &(ticks, forward, primary) in SCRIPT {
        if primary && !held { swing.primary_press(pose); }
        if !primary && held { swing.release_primary(); }
        held = primary;
        for _ in 0..ticks {
            step_player(&mut p, 0.0, forward, core::f32::consts::PI, 0, 1.0, &world, &DEFAULTS, DT);
            pose = swing.tick(DT);
            let foe = Read { winding: matches!(swing.phase, Phase::Windup { .. }),
                striking: swing.striking(), heavy: swing.heavy(), exposed: swing.phase == Phase::Recover,
                ..Read::default() };
            let act = brain.think(&Senses { dist: libm::hypotf(p.x - x, p.z - (z + 4.0)),
                foe, ready: true, ..Senses::default() }, DT);
            physics.step(DT, &Floor);
            touched_floor |= physics.in_contact(0);
            struck |= swing.started.is_some();

            // Fold every tick so a transient difference still counts after a return to rest.
            let values = [p.x, p.y, p.z, p.vx, p.vy, p.vz, p.on_ground, p.stamina,
                pose.grip.x, pose.grip.y, pose.grip.z, pose.q.x, pose.q.y, pose.q.z, pose.q.w,
                act.forward, act.strafe, act.telegraph, physics.surface_hits[0].0];
            for word in values.map(f32::to_bits).into_iter().chain([physics.hash(), brain.hash()]) {
                for byte in word.to_le_bytes() {
                    hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
                }
            }
        }
    }
    assert!(p.z > z, "player never advanced");
    assert!(touched_floor, "capsule never contacted the floor");
    assert!(struck, "swing never committed");
    assert!(brain.tally.threats > 0, "brain never perceived the swing");
    hash
}

#[test]
fn native_stack_replays_the_recorded_inputs() {
    let hash = replay();
    assert_eq!(replay(), hash);
    // When sim maths change the recorded hash, update it in its own commit.
    assert_eq!(hash, 0x92c6_9e10);
}

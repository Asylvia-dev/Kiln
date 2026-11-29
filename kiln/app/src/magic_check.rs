//! Headless encounter using the same spawn, installed skeleton, standing muscles and collision as play.
use crate::modes::{install_error, installed, require, require_eq};
use crate::{actors, bandit_spot, body::Character, collision::Collision, magic_data, ragdoll, start_yaw,
    sword, to_local, world::{WorldData, SkyrimFiles}, Bandit, BANDIT, SKELETON};
use glam::Vec3;
use kiln_core::m::V3;
use kiln_core::player::Ground;
use kiln_core::magic::{Action, Actor, Caster, Equipped, Input, Kind, MagicTune, Missile, Spell, DT};
use kiln_core::physics::{closest_between_segments, Empty};
use kiln_core::swing::{guard, Swing};
use kiln_formats::{magic::MagicRecords, nif};
use std::{error::Error, path::Path, sync::Arc};

const BYSTANDER: kiln_core::refs::RefId = kiln_core::refs::RefId::placed(actors::ENCOUNTER, 2);
const POOL: f32 = 200.0;
const SEED: u32 = 0x4b494c4e;

pub fn run(data: &Path, world: &WorldData, ground: &Collision, feet: Vec3) -> Result<(), Box<dyn Error>> {
    let session = installed("index Skyrim", SkyrimFiles::open(data));
    let records = installed("read magic records", MagicRecords::read_merged(&session.index));
    let fire = installed("read Fireball", magic_data::ingredient(&records, "Fireball", "FireDamageFFAimedArea"));
    let ice = installed("read IceSpike", magic_data::ingredient(&records, "IceSpike", "FrostDamageFFAimed"));
    require!((fire.effect.radius - 4.572).abs() < 0.0001 && ice.effect.radius == 0.0,
        "expected Fireball and Ice Spike radii 4.572 m and 0 m, got {} m and {} m", fire.effect.radius, ice.effect.radius);
    // Independent vanilla references (base cost at zero skill, no perks/gear).
    for (ingredient, base, novice) in [(&fire, 133, 117), (&ice, 48, 42)] {
        for (skill, expected) in [(0.0, base), (15.0, novice)] {
            let single = Spell::compose(vec![ingredient.effect], ingredient.missile, ingredient.charge_s, skill)?;
            require_eq!(single.cost() as u32, expected, "single-effect reference cost at skill {skill}");
        }
    }
    let spell = Arc::new(Spell::compose(vec![fire.effect, ice.effect], fire.missile, fire.charge_s.max(ice.charge_s), 15.0)?);
    require!((spell.cost() - 159.87557).abs() < 0.001 && spell.charge_ticks() == 30);
    println!("PASS read {} SPEL, {} MGEF, {} PROJ. Before casting: Fireball + Ice Spike, {:.2} magicka at skill 15, {} charge ticks.",
        records.spells.len(), records.effects.len(), records.projectiles.len(), spell.cost(), spell.charge_ticks());
    let (&id, record) = records.projectiles.iter().find(|(_, p)| p.editor_id == "SpiderSpitProjectile")
        .unwrap_or_else(|| install_error("find gravity reference projectile", "SpiderSpitProjectile"));
    gravity_check(&spell, installed("read gravity reference projectile", magic_data::missile(id, record)))?;

    let archives = &session.assets;
    let character = installed("load bandit", Character::load(archives, SKELETON, &BANDIT));
    let bytes = installed("read bandit skeleton", archives.read(SKELETON))
        .unwrap_or_else(|| install_error("find bandit skeleton", SKELETON));
    let skeleton = installed("read bandit ragdoll", nif::ragdoll(&bytes));
    let yaw = start_yaw(world, feet);
    let (home, facing) = bandit_spot(ground, feet, yaw, 3.0);
    let scene = Scene { ground, character: &character, skeleton: &skeleton, feet, home, facing };
    let first = scene.cast(&spell, fire.missile, true)?;
    let second = scene.cast(&spell, fire.missile, false)?;
    require_eq!(first.len(), second.len());
    if let Some(i) = first.iter().zip(&second).position(|(a,b)| a != b) {
        return Err(format!("magic replay diverged at word {i}: {:08x} vs {:08x}", first[i], second[i]).into());
    }
    println!("PASS seed {SEED:08x} reproduced all {} 32-bit trace words.", first.len());
    Ok(())
}

fn gravity_check(spell: &Spell, carrier: Missile) -> Result<(), Box<dyn Error>> {
    let mut caster = Caster::new(actors::PLAYER, POOL, SEED);
    caster.hands[0].equip(Equipped::Spell(Arc::new(Spell::compose(spell.effects().to_vec(), carrier, 0.0, 15.0)?)));
    let input = Input { held: true, aim: V3::Y, ..Input::default() };
    let tune = MagicTune::default();
    caster.tick([input, Input::default()], tune);
    let [Action::Cast(mut bolt), _] = caster.tick([Input { held: false, ..input }, Input::default()], tune) else {
        return Err("gravity reference failed to launch".into());
    };
    let n = 20;
    for _ in 0..n { require!(bolt.tick(&Empty, &mut [], 0.0).is_none() && bolt.active()); }
    let drop = 9.81 * carrier.gravity_scale * DT * DT * (n * (n + 1) / 2) as f32;
    let end = bolt.body().x;
    require!(drop > 0.5 && (end.z + drop).abs() < 0.001 && (end.y - carrier.speed * DT * n as f32).abs() < 0.001);
    println!("PASS installed gravity carrier fell {:.3} m over {n} ticks.", -end.z);
    Ok(())
}

struct Scene<'a> {
    ground: &'a Collision,
    character: &'a Character,
    skeleton: &'a nif::Ragdoll,
    feet: Vec3,
    home: Vec3,
    facing: f32,
}

fn bits(out: &mut Vec<u32>, v: V3) { out.extend(v.arr().map(f32::to_bits)); }

impl Scene<'_> {
    fn cast(&self, spell: &Arc<Spell>, missile: Missile, report: bool) -> Result<Vec<u32>, Box<dyn Error>> {
        let stance = ragdoll::Stance::default();
        let stand = |at| Bandit::stand_up(self.character, self.skeleton, at, self.facing, &stance);
        let mut target = stand(self.home);
        let toward = (self.home - self.feet) * Vec3::new(1.0, 0.0, 1.0);
        let side = toward.normalize().cross(Vec3::Y);
        let nearby = self.home + side * 1.5;
        let y = self.ground.floor(nearby.x, self.home.y + 0.35, nearby.z);
        let mut bystander = stand(Vec3::new(nearby.x, y, nearby.z));
        let offset = to_local(target.origin, bystander.origin);
        let world = ragdoll::Ground { coll: self.ground, origin: target.origin };
        let parts: Vec<_> = target.body_bone.iter().enumerate().filter_map(|(i, bone)| bone.map(|_| i)).collect();
        let chest = target.names.iter().position(|n| n.contains("Spine2")).unwrap_or_else(|| install_error("find bandit chest", "Spine2"));
        let shoulder = to_local(target.origin, self.feet + Vec3::Y * 1.42 - side * 0.16);
        let palm = to_local(target.origin, self.feet + Vec3::Y * 1.38 - side * 0.2 + toward.normalize() * 0.32);
        let mut caster = Caster::new(actors::PLAYER, POOL, SEED);
        let tune = MagicTune::default();
        caster.hands[0].equip(Equipped::Spell(spell.clone()));
        caster.hands[1].equip(Equipped::Sword);
        let mut swing = Swing::new();
        let mut pose = guard();
        let eye = to_local(target.origin, self.feet + Vec3::Y * crate::EYE);
        let basis = sword::view_basis((-toward.x).atan2(-toward.z), 0.0);
        let blade = sword::Sword::attach(&mut target, sword::place(eye, basis, pose), &Default::default());
        let drive = |target: &mut ragdoll::Ragdoll, swing: &Swing, pose| {
            blade.drive_pose(target, swing, sword::place(eye, basis, pose), DT);
            target.assist(&stance, DT);
            target.step(DT, self.ground);
        };
        let tip = |target: &ragdoll::Ragdoll| {
            let b = &target.phys.bodies[blade.body];
            b.world_point(b.cap_b)
        };
        let mut trace = Vec::new();
        let held = Input { held: true, shoulder, palm, aim: V3::Z };
        // Hold through the overhead chamber. Aim changes at release, after charging.
        for tick in 0..75 {
            bystander.assist(&stance, DT);
            bystander.step(DT, self.ground);
            let [left, right] = caster.tick([held; 2], tune);
            require!(matches!(left, Action::None));
            if tick == 0 { require!(matches!(right, Action::SwordPress)); swing.primary_press(pose); }
            else { require!(matches!(right, Action::None)); }
            pose = swing.tick(DT);
            drive(&mut target, &swing, pose);
            trace.push(caster.hands[0].charge().ok_or("left hand lost its charge")?);
            trace.push(caster.magicka.to_bits());
            bits(&mut trace, pose.grip);
        }
        let aim = (target.phys.bodies[chest].x - palm).norm_or(V3::Y);
        let release = Input { held: false, aim, ..held };
        require_eq!(caster.magicka, POOL);
        require!(!swing.striking());
        let [Action::Cast(mut bolt), Action::SwordRelease] = caster.tick([release; 2], tune) else {
            return Err("both equipped hands must release on the same tick".into());
        };
        swing.release_primary();
        pose = swing.tick(DT);
        let raised_tip = tip(&target);
        require!(swing.striking() && swing.heavy(), "spell release must coincide with the actual sword strike");
        let drained = POOL - spell.cost();
        require_eq!(caster.magicka.to_bits(), drained.to_bits());
        require_eq!(bolt.projectile_form(), missile.form);
        trace.extend([bolt.visual_seed, bolt.projectile_form(), drained.to_bits()]);
        require!((bolt.body().x - palm).len() < 1e-6 && (bolt.body().v - aim * missile.speed).len() < 1e-4);
        let mut ticks = 0;
        let (limb, start, impulse) = loop {
            require!(bolt.active() && ticks < 20, "missed standing bandit");
            ticks += 1;
            drive(&mut target, &swing, pose);
            let before: Vec<_> = target.phys.bodies.iter().map(|b| b.v).collect();
            // Deliberately supply the larger ID first. Events are in stable actor order.
            let mut actors = [
                Actor { id: BYSTANDER, offset, parts: &parts, physics: &mut bystander.phys },
                Actor { id: actors::BANDIT, offset: V3::ZERO, parts: &parts, physics: &mut target.phys },
            ];
            let impact = bolt.tick(&world, &mut actors, tune.splash_impulse_ratio);
            bits(&mut trace, bolt.body().x);
            bits(&mut trace, bolt.body().v);
            if let Some(impact) = impact {
                let [direct, splash] = &impact.hits[..] else { return Err(format!("expected two actors, got {:?}", impact.hits).into()) };
                require!(direct.target == actors::BANDIT && direct.direct && splash.target == BYSTANDER && !splash.direct);
                let fire = spell.effects()[0].id;
                let ice = spell.effects()[1].id;
                require_eq!(direct.amounts, [(fire, Kind::Fire, 40.0), (ice, Kind::Frost, 25.0)]);
                require_eq!(splash.amounts, [(fire, Kind::Fire, 40.0)]);
                let body = &target.phys.bodies[direct.body];
                let measured = (body.v - before[direct.body]) / body.inv_mass;
                require!((measured - direct.impulse).len() < 1e-4);
                require!((measured - aim * (missile.speed * tune.mass_kg)).len() < 0.002);
                require!(splash.impulse.len() > 0.0 && splash.impulse.dot(splash.point - impact.point) > 0.0);
                let (_, spine) = closest_between_segments(direct.point, direct.point,
                    body.world_point(body.cap_a), body.world_point(body.cap_b));
                require!(((spine - direct.point).len() - body.radius).abs() < 0.0001);
                require!(((bolt.body().x - direct.point).len() - missile.radius).abs() < 0.0001);
                for h in &impact.hits {
                    let (_, number) = h.target.as_placed().ok_or("hit target has no encounter placement")?;
                    trace.extend([number, h.body as u32, h.direct as u32]);
                    bits(&mut trace, h.point);
                    bits(&mut trace, h.impulse);
                    for &(id, kind, amount) in &h.amounts { trace.extend([id, kind as u32, amount.to_bits()]); }
                }
                let start = body.x;
                target.soften(measured.len() / stance.hit_reference);
                bystander.soften(splash.impulse.len() / stance.hit_reference);
                break (direct.body, start, measured);
            }
            let expected = palm + aim * (missile.speed * DT * ticks as f32);
            require!((bolt.body().x - expected).len() < 0.001, "record-speed path, before contact");
            caster.tick([Input::default(); 2], tune);
            require_eq!(caster.magicka.to_bits(), drained.to_bits());
            bystander.assist(&stance, DT);
            bystander.step(DT, self.ground);
            pose = swing.tick(DT);
        };
        require!(ticks > 1);
        let mut recoil = 0.0_f32;
        let mut tip_travel = 0.0_f32;
        for _ in 0..24 {
            caster.tick([Input::default(); 2], tune);
            require_eq!(caster.magicka.to_bits(), drained.to_bits());
            pose = swing.tick(DT);
            drive(&mut target, &swing, pose);
            tip_travel = tip_travel.max((tip(&target) - raised_tip).len());
            recoil = recoil.max((target.phys.bodies[limb].x - start).dot(aim));
            for b in &target.phys.bodies {
                bits(&mut trace, b.x); bits(&mut trace, b.v); bits(&mut trace, b.w);
                trace.extend([b.q.x, b.q.y, b.q.z, b.q.w].map(f32::to_bits));
            }
        }
        require!(recoil > 0.01, "struck limb only moved {recoil} m along flight");
        require!(tip_travel > 0.3, "physical sword stalled after release: {tip_travel} m");
        for _ in (ticks - 1 + 24)..tune.regen_delay_ticks {
            caster.tick([Input::default(); 2], tune);
            require_eq!(caster.magicka.to_bits(), drained.to_bits());
        }
        for _ in 0..60 {
            caster.tick([Input::default(); 2], tune);
            trace.push(caster.magicka.to_bits());
        }
        let regen = caster.magicka - drained;
        require!((regen - POOL * tune.regen_fraction_s).abs() < 0.001);
        if report {
            println!("PASS Riverwood bandit at {:.2}, sword strike and spell release on the same tick, physical blade tip moved {tip_travel:.2} m.", self.home);
            println!("PASS {:.3} m/s missile hit {} in {ticks} ticks: 40 fire + 25 frost, {:.3} N s, {:.1} cm forward recoil. Nearby actor received 40 fire only.",
                missile.speed, target.names[limb], impulse.len(), recoil * 100.0);
            println!("PASS magicka {POOL:.2} -> {drained:.2}, held for {} ticks, then regenerated {regen:.2} in 60 ticks.", tune.regen_delay_ticks);
        }
        Ok(trace)
    }
}

//! The authority's simulation: players' actions, creatures, bolts, combat, world pressure, time.
//! Quests, dialogue, NPCs and admin live in the JS shell; they're rules glue, not per-tick physics.

use crate::player::*;
use crate::rng::Rng;
use crate::tune::*;
use crate::world::{World, SHRINE, VILLAGE, WATER};

pub const MAX_PLAYERS: usize = 64;
pub const DT: f32 = 1.0 / 30.0;

// Event types (stride 6 in the event buffer).
pub const EV_HIT_CREATURE: f32 = 1.0; // id, amount, attacker slot, dirx, dirz
pub const EV_HIT_PLAYER: f32 = 2.0; // slot, amount, attacker kind (0 creature, 1 player), dirx, dirz
pub const EV_KILL: f32 = 3.0; // creature id, species, killer slot (-1 none), x, z
pub const EV_PLAYER_DIED: f32 = 4.0; // slot, killer kind, killer id, x, z
pub const EV_SWING: f32 = 5.0; // slot
pub const EV_BOLT_BURST: f32 = 6.0; // x, y, z
pub const EV_BITE: f32 = 7.0; // creature id
pub const EV_RESPAWN: f32 = 8.0; // slot
pub const EV_CAST: f32 = 9.0; // slot

// Creature states.
pub const C_WANDER: u8 = 0;
pub const C_CHASE: u8 = 1;
pub const C_ATTACK: u8 = 2;
pub const C_FLEE: u8 = 3;
pub const C_DEAD: u8 = 4;

#[derive(Clone, Copy, Debug, Default)]
pub struct Player {
    pub active: bool,
    pub s: PState,
    pub pitch: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub ae: f32,
    pub max_ae: f32,
    pub dead: f32, // seconds until reborn; 0 = alive
    pub attack_cd: f32,
    pub cast_cd: f32,
    pub sword_mult: f32,
    pub bolt_mult: f32,
    pub speed_mult: f32,
    pub god: bool,
    pub calm: f32, // seconds since last hurt
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Species {
    pub health: f32,
    pub speed: f32,
    pub damage: f32,
    pub aggro: f32,
    pub attack_range: f32,
    pub cooldown: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Creature {
    pub id: u32,
    pub species: u16,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw: f32,
    pub hp: f32,
    pub state: u8,
    pub timer: f32,
    pub target: i32,
    pub home_x: f32,
    pub home_z: f32,
    pub wx: f32,
    pub wz: f32,
    pub attack_cd: f32,
    pub tag: u32,
    pub fled: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Bolt {
    pub id: u32,
    pub owner: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub vx: f32,
    pub vy: f32,
    pub vz: f32,
    pub life: f32,
}

pub struct Sim {
    pub world: World,
    pub tune: Tune,
    pub rng: Rng,
    pub players: Vec<Player>,
    pub species: Vec<Species>,
    pub creatures: Vec<Creature>,
    pub bolts: Vec<Bolt>,
    pub next_id: u32,
    pub pressure: f32,
    pub tod: f32,
    pub tick: u32,
    pub auto_species: i32,
    pub spawn_timer: f32,
    pub events: Vec<f32>,
    pub ents: Vec<f32>,
}

fn dist2(ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    (ax - bx) * (ax - bx) + (az - bz) * (az - bz)
}

impl Sim {
    pub fn new(seed: u32) -> Sim {
        Sim {
            world: World::new(seed),
            tune: DEFAULTS,
            rng: Rng::new(seed.wrapping_mul(2_654_435_761)),
            players: vec![Player::default(); MAX_PLAYERS],
            species: Vec::new(),
            creatures: Vec::new(),
            bolts: Vec::new(),
            next_id: 1,
            pressure: 0.0,
            tod: 9.0,
            tick: 0,
            auto_species: -1,
            spawn_timer: 0.0,
            events: Vec::new(),
            ents: Vec::new(),
        }
    }

    fn ev(&mut self, e: [f32; 6]) {
        self.events.extend_from_slice(&e);
    }

    pub fn reborn_state() -> (f32, f32) {
        (SHRINE.0, SHRINE.1 + 3.0)
    }

    pub fn player_add(&mut self, slot: usize) {
        let (x, z) = Sim::reborn_state();
        let y = self.world.height_at(x, z);
        self.players[slot] = Player {
            active: true,
            s: PState { x, y, z, stamina: 100.0, max_stamina: 100.0, on_ground: 1.0, ..Default::default() },
            hp: 100.0,
            max_hp: 100.0,
            ae: 100.0,
            max_ae: 100.0,
            sword_mult: 1.0,
            bolt_mult: 1.0,
            speed_mult: 1.0,
            ..Default::default()
        };
    }

    /// Movement only: what the client predicts.
    pub fn player_move(&mut self, slot: usize, mx: f32, mz: f32, yaw: f32, flags: u32) {
        let w = &self.world;
        let t = &self.tune;
        let p = &mut self.players[slot];
        if !p.active || p.dead > 0.0 {
            return;
        }
        step_player(&mut p.s, mx, mz, yaw, flags, p.speed_mult, w, t, DT);
    }

    /// Movement plus actions: what the authority runs for each input it accepts.
    pub fn player_input(&mut self, slot: usize, mx: f32, mz: f32, yaw: f32, pitch: f32, flags: u32) {
        if !self.players[slot].active || self.players[slot].dead > 0.0 {
            return;
        }
        self.player_move(slot, mx, mz, yaw, flags);
        let mut p = self.players[slot];
        p.pitch = pitch.clamp(-1.5, 1.5);
        p.attack_cd = (p.attack_cd - DT).max(0.0);
        p.cast_cd = (p.cast_cd - DT).max(0.0);
        p.ae = (p.ae + 5.0 * DT).min(p.max_ae);
        p.calm += DT;
        if p.calm > 5.0 {
            p.hp = (p.hp + 2.0 * DT).min(p.max_hp);
        }
        let (fx, fz) = (-libm::sinf(yaw), -libm::cosf(yaw));
        let attack = flags & FLAG_ATTACK != 0 && p.attack_cd <= 0.0;
        let cast = flags & FLAG_CAST != 0 && p.cast_cd <= 0.0 && p.ae >= self.tune[BOLT_COST];
        if attack {
            p.attack_cd = 0.55;
        }
        if cast {
            p.cast_cd = 0.45;
            p.ae -= self.tune[BOLT_COST];
        }
        self.players[slot] = p;
        if attack {
            self.ev([EV_SWING, slot as f32, 0.0, 0.0, 0.0, 0.0]);
            self.melee(slot, fx, fz);
        }
        if cast {
            let cp = libm::cosf(p.pitch);
            let (dx, dy, dz) = (fx * cp, libm::sinf(p.pitch), fz * cp);
            let sp = self.tune[BOLT_SPEED];
            let id = self.next_id;
            self.next_id += 1;
            self.bolts.push(Bolt { id, owner: slot as i32, x: p.s.x + dx * 0.8, y: p.s.y + 1.55 + dy * 0.8, z: p.s.z + dz * 0.8, vx: dx * sp, vy: dy * sp, vz: dz * sp, life: 3.0 });
            self.ev([EV_CAST, slot as f32, 0.0, 0.0, 0.0, 0.0]);
        }
    }

    fn pvp_ok(&self, a: usize, b: usize) -> bool {
        let r = self.tune[SAFE_ZONE];
        let (pa, pb) = (&self.players[a].s, &self.players[b].s);
        self.tune[PVP] > 0.5 && dist2(pa.x, pa.z, VILLAGE.0, VILLAGE.1) > r * r && dist2(pb.x, pb.z, VILLAGE.0, VILLAGE.1) > r * r
    }

    fn melee(&mut self, slot: usize, fx: f32, fz: f32) {
        let p = self.players[slot];
        let dmg = self.tune[SWORD_DAMAGE] * p.sword_mult;
        for i in 0..self.creatures.len() {
            let c = self.creatures[i];
            if c.state == C_DEAD { continue; }
            let r = self.species[c.species as usize].radius;
            let (dx, dz) = (c.x - p.s.x, c.z - p.s.z);
            let d = libm::sqrtf(dx * dx + dz * dz);
            if d > 2.4 + r || libm::fabsf(c.y - p.s.y) > 2.5 { continue; }
            if d > 0.3 && (dx * fx + dz * fz) / d < 0.35 { continue; }
            self.damage_creature(i, dmg, slot as i32, fx, fz);
        }
        for o in 0..MAX_PLAYERS {
            let q = self.players[o];
            if o == slot || !q.active || q.dead > 0.0 || !self.pvp_ok(slot, o) { continue; }
            let (dx, dz) = (q.s.x - p.s.x, q.s.z - p.s.z);
            let d = libm::sqrtf(dx * dx + dz * dz);
            if d > 2.4 || libm::fabsf(q.s.y - p.s.y) > 2.0 { continue; }
            if d > 0.3 && (dx * fx + dz * fz) / d < 0.35 { continue; }
            self.damage_player(o, dmg, 1.0, slot as f32, fx, fz);
        }
    }

    pub fn damage_creature(&mut self, i: usize, amount: f32, attacker: i32, dx: f32, dz: f32) {
        let mut c = self.creatures[i];
        if c.state == C_DEAD { return; }
        c.hp -= amount;
        self.ev([EV_HIT_CREATURE, c.id as f32, amount, attacker as f32, dx, dz]);
        if c.hp <= 0.0 {
            c.hp = 0.0;
            c.state = C_DEAD;
            c.timer = 8.0;
            self.pressure = (self.pressure - 0.6).max(0.0);
            self.ev([EV_KILL, c.id as f32, c.species as f32, attacker as f32, c.x, c.z]);
        } else {
            let (nx, nz) = self.world.collide(c.x + dx * 0.35, c.z + dz * 0.35, 0.4);
            if self.world.height_at(nx, nz) > WATER + 0.2 { c.x = nx; c.z = nz; }
            if attacker >= 0 && c.state == C_WANDER { c.state = C_CHASE; c.target = attacker; }
        }
        self.creatures[i] = c;
    }

    pub fn damage_player(&mut self, slot: usize, amount: f32, kind: f32, by: f32, dx: f32, dz: f32) {
        let mut p = self.players[slot];
        if p.god || p.dead > 0.0 { return; }
        p.hp -= amount;
        p.calm = 0.0;
        p.s.vx += dx * 3.0;
        p.s.vz += dz * 3.0;
        self.ev([EV_HIT_PLAYER, slot as f32, amount, kind, dx, dz]);
        if p.hp <= 0.0 {
            p.hp = 0.0;
            p.dead = 4.0;
            self.ev([EV_PLAYER_DIED, slot as f32, kind, by, p.s.x, p.s.z]);
        }
        self.players[slot] = p;
    }

    pub fn spawn(&mut self, species: u16, x: f32, z: f32, tag: u32) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let sp = self.species[species as usize];
        let y = self.world.height_at(x, z);
        let yaw = self.rng.range(0.0, core::f32::consts::TAU);
        self.creatures.push(Creature { id, species, x, y, z, yaw, hp: sp.health, state: C_WANDER, timer: 0.0, target: -1, home_x: x, home_z: z, wx: x, wz: z, attack_cd: 0.0, tag, fled: false });
        id
    }

    pub fn step(&mut self) {
        let dt = DT;
        self.tick = self.tick.wrapping_add(1);
        self.tod = (self.tod + dt * 24.0 / (self.tune[DAY_LENGTH_MIN] * 60.0)) % 24.0;
        self.pressure = (self.pressure + self.tune[SPAWN_PRESSURE] * dt / 60.0).min(30.0);

        for i in 0..MAX_PLAYERS {
            let mut p = self.players[i];
            if !p.active || p.dead <= 0.0 { continue; }
            p.dead -= dt;
            if p.dead <= 0.0 {
                let (x, z) = Sim::reborn_state();
                p.dead = 0.0;
                p.hp = p.max_hp;
                p.ae = p.max_ae;
                p.s = PState { x, y: self.world.height_at(x, z), z, stamina: p.s.max_stamina, max_stamina: p.s.max_stamina, on_ground: 1.0, yaw: p.s.yaw, ..Default::default() };
                self.players[i] = p;
                self.ev([EV_RESPAWN, i as f32, 0.0, 0.0, 0.0, 0.0]);
            } else {
                self.players[i] = p;
            }
        }

        self.step_creatures(dt);
        self.step_bolts(dt);
        self.creatures.retain(|c| !(c.state == C_DEAD && c.timer <= 0.0));

        self.spawn_timer -= dt;
        if self.spawn_timer <= 0.0 && self.auto_species >= 0 {
            self.spawn_timer = 2.0;
            self.auto_spawn();
        }
    }

    fn nearest_player(&self, x: f32, z: f32) -> (i32, f32) {
        let (mut best, mut bd) = (-1i32, f32::MAX);
        for (i, p) in self.players.iter().enumerate() {
            if !p.active || p.dead > 0.0 { continue; }
            let d = dist2(x, z, p.s.x, p.s.z);
            if d < bd { bd = d; best = i as i32; }
        }
        (best, libm::sqrtf(bd))
    }

    fn step_creatures(&mut self, dt: f32) {
        let night = self.tod < 5.5 || self.tod > 20.5;
        for i in 0..self.creatures.len() {
            let mut c = self.creatures[i];
            if c.state == C_DEAD {
                c.timer -= dt;
                self.creatures[i] = c;
                continue;
            }
            let sp = self.species[c.species as usize];
            let speed = sp.speed * self.tune[CREATURE_SPEED];
            let aggro = sp.aggro * self.tune[CREATURE_AGGRO] * if night { 1.3 } else { 1.0 };
            c.attack_cd = (c.attack_cd - dt).max(0.0);
            let (target, d) = self.nearest_player(c.x, c.z);
            let home_d = libm::sqrtf(dist2(c.x, c.z, c.home_x, c.home_z));
            let mut dir = (0.0f32, 0.0f32);
            let mut spd = 0.0f32;

            if !c.fled && c.hp < sp.health * 0.25 && self.rng.next() < 0.02 {
                c.state = C_FLEE;
                c.timer = 3.0;
                c.fled = true;
            }
            if c.state == C_FLEE {
                c.timer -= dt;
                if target >= 0 {
                    let p = self.players[target as usize].s;
                    dir = (c.x - p.x, c.z - p.z);
                    spd = speed;
                }
                if c.timer <= 0.0 { c.state = C_WANDER; }
            } else if target >= 0 && home_d < 110.0 && (d < aggro || (c.state != C_WANDER && d < aggro * 1.7)) {
                let p = self.players[target as usize].s;
                c.target = target;
                if d < sp.attack_range + 0.4 && libm::fabsf(p.y - c.y) < 2.0 {
                    c.state = C_ATTACK;
                    c.yaw = libm::atan2f(p.x - c.x, p.z - c.z);
                    if c.attack_cd <= 0.0 {
                        c.attack_cd = sp.cooldown;
                        let inv = 1.0 / d.max(0.01);
                        self.ev([EV_BITE, c.id as f32, 0.0, 0.0, 0.0, 0.0]);
                        self.creatures[i] = c;
                        self.damage_player(target as usize, sp.damage * self.tune[CREATURE_DAMAGE], 0.0, c.id as f32, (p.x - c.x) * inv, (p.z - c.z) * inv);
                        c = self.creatures[i];
                    }
                } else {
                    c.state = C_CHASE;
                    dir = (p.x - c.x, p.z - c.z);
                    spd = speed;
                }
            } else {
                c.state = C_WANDER;
                c.target = -1;
                c.timer -= dt;
                if home_d > 110.0 {
                    c.wx = c.home_x;
                    c.wz = c.home_z;
                }
                if c.timer <= 0.0 || dist2(c.x, c.z, c.wx, c.wz) < 2.0 {
                    c.timer = self.rng.range(3.0, 9.0);
                    c.wx = c.home_x + self.rng.range(-25.0, 25.0);
                    c.wz = c.home_z + self.rng.range(-25.0, 25.0);
                }
                if dist2(c.x, c.z, c.wx, c.wz) > 2.0 {
                    dir = (c.wx - c.x, c.wz - c.z);
                    spd = speed * 0.32;
                }
            }

            let len = libm::sqrtf(dir.0 * dir.0 + dir.1 * dir.1);
            if spd > 0.0 && len > 0.01 {
                let (ux, uz) = (dir.0 / len, dir.1 / len);
                let (nx, nz) = self.world.collide(c.x + ux * spd * dt, c.z + uz * spd * dt, sp.radius);
                if self.world.height_at(nx, nz) > WATER + 0.2 {
                    c.x = nx;
                    c.z = nz;
                } else {
                    c.timer = 0.0;
                }
                c.yaw = libm::atan2f(ux, uz);
            }
            c.y = self.world.height_at(c.x, c.z);
            self.creatures[i] = c;
        }
    }

    fn step_bolts(&mut self, dt: f32) {
        let mut i = 0;
        while i < self.bolts.len() {
            let mut b = self.bolts[i];
            b.life -= dt;
            b.vy -= 3.0 * dt;
            b.x += b.vx * dt;
            b.y += b.vy * dt;
            b.z += b.vz * dt;
            let mut gone = b.life <= 0.0;
            let dmg = self.tune[BOLT_DAMAGE] * if b.owner >= 0 { self.players[b.owner as usize].bolt_mult } else { 1.0 };
            let sl = libm::sqrtf(b.vx * b.vx + b.vz * b.vz).max(0.01);
            let (dx, dz) = (b.vx / sl, b.vz / sl);
            if !gone {
                for k in 0..self.creatures.len() {
                    let c = self.creatures[k];
                    if c.state == C_DEAD { continue; }
                    let r = self.species[c.species as usize].radius + 0.5;
                    let dy = b.y - (c.y + 0.5);
                    if dist2(b.x, b.z, c.x, c.z) + dy * dy < r * r {
                        self.damage_creature(k, dmg, b.owner, dx, dz);
                        gone = true;
                        break;
                    }
                }
            }
            if !gone {
                for o in 0..MAX_PLAYERS {
                    let q = self.players[o];
                    if o as i32 == b.owner || !q.active || q.dead > 0.0 { continue; }
                    if b.owner >= 0 && !self.pvp_ok(b.owner as usize, o) { continue; }
                    let dy = b.y - (q.s.y + 1.0);
                    if dist2(b.x, b.z, q.s.x, q.s.z) + dy * dy < 0.8 * 0.8 + 0.5 {
                        self.damage_player(o, dmg, 1.0, b.owner as f32, dx, dz);
                        gone = true;
                        break;
                    }
                }
            }
            if !gone && b.y < self.world.height_at(b.x, b.z) {
                gone = true;
            }
            if gone {
                self.ev([EV_BOLT_BURST, b.x, b.y, b.z, 0.0, 0.0]);
                self.bolts.swap_remove(i);
            } else {
                self.bolts[i] = b;
                i += 1;
            }
        }
    }

    fn auto_spawn(&mut self) {
        let wild = self.creatures.iter().filter(|c| c.tag == 0 && c.state != C_DEAD).count() as f32;
        let target = (4.0 + libm::floorf(self.pressure)).min(self.tune[MAX_CREATURES]);
        if wild >= target || self.species.is_empty() { return; }
        for _ in 0..12 {
            let a = self.rng.range(0.0, core::f32::consts::TAU);
            let r = self.rng.range(70.0, 250.0);
            let (x, z) = (VILLAGE.0 + libm::cosf(a) * r, VILLAGE.1 + libm::sinf(a) * r);
            if self.world.height_at(x, z) < 1.5 { continue; }
            let (_, d) = self.nearest_player(x, z);
            if d < 55.0 { continue; }
            let pack = 1 + (self.rng.next() * 3.0) as u32;
            for _ in 0..pack {
                let (ox, oz) = (self.rng.range(-4.0, 4.0), self.rng.range(-4.0, 4.0));
                self.spawn(self.auto_species as u16, x + ox, z + oz, 0);
            }
            return;
        }
    }

    /// Flattened creatures and bolts: [id, kind, species, x, y, z, yaw, hp, maxhp, state] per entity.
    pub fn build_ents(&mut self) -> usize {
        self.ents.clear();
        for c in &self.creatures {
            let max = self.species[c.species as usize].health;
            self.ents.extend_from_slice(&[c.id as f32, 1.0, c.species as f32, c.x, c.y, c.z, c.yaw, c.hp, max, c.state as f32]);
        }
        for b in &self.bolts {
            self.ents.extend_from_slice(&[b.id as f32, 2.0, 0.0, b.x, b.y, b.z, 0.0, 0.0, 0.0, 0.0]);
        }
        self.ents.len() / 10
    }

    /// FNV-1a over the whole dynamic state, for determinism checks.
    pub fn hash(&self) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        let mut mix = |v: f32| {
            for b in v.to_bits().to_le_bytes() {
                h ^= b as u32;
                h = h.wrapping_mul(0x0100_0193);
            }
        };
        mix(self.tick as f32);
        mix(self.pressure);
        mix(self.tod);
        for p in self.players.iter().filter(|p| p.active) {
            for v in [p.s.x, p.s.y, p.s.z, p.s.vx, p.s.vy, p.s.vz, p.s.stamina, p.hp, p.ae] { mix(v); }
        }
        for c in &self.creatures {
            for v in [c.id as f32, c.x, c.y, c.z, c.hp, c.state as f32] { mix(v); }
        }
        for b in &self.bolts {
            for v in [b.x, b.y, b.z] { mix(v); }
        }
        h
    }
}

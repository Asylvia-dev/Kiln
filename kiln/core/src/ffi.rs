//! Plain C ABI for WebAssembly: numbers in, buffers out. No bindgen, no glue to generate.
//! One module instance holds one Sim. The client's predictor and the authority are separate instances.

use crate::sim::*;
use crate::tune::N_TUNE;

static mut SIM: Option<Sim> = None;
static mut PBUF: [f32; 16] = [0.0; 16];
static mut FEATURES: Vec<f32> = Vec::new();

fn sim() -> &'static mut Sim {
    unsafe { (*core::ptr::addr_of_mut!(SIM)).as_mut().expect("kiln: init first") }
}
fn pbuf() -> &'static mut [f32; 16] {
    unsafe { &mut *core::ptr::addr_of_mut!(PBUF) }
}
fn slot_ok(slot: u32) -> bool {
    (slot as usize) < MAX_PLAYERS
}

#[no_mangle]
pub extern "C" fn init(seed: u32) {
    let s = Sim::new(seed);
    let mut f = Vec::with_capacity(s.world.features.len() * 7);
    for x in &s.world.features {
        f.extend_from_slice(&[x.kind as f32, x.x, x.y, x.z, x.rot, x.scale, x.r]);
    }
    unsafe {
        *core::ptr::addr_of_mut!(FEATURES) = f;
        *core::ptr::addr_of_mut!(SIM) = Some(s);
    }
}

// ---- world ----
#[no_mangle] pub extern "C" fn height_at(x: f32, z: f32) -> f32 { sim().world.height_at(x, z) }
#[no_mangle] pub extern "C" fn grid_ptr() -> *const f32 { sim().world.grid.as_ptr() }
#[no_mangle] pub extern "C" fn grid_n() -> u32 { crate::world::N as u32 }
#[no_mangle] pub extern "C" fn grid_step() -> f32 { crate::world::STEP }
#[no_mangle] pub extern "C" fn world_half() -> f32 { crate::world::HALF }
#[no_mangle] pub extern "C" fn features_ptr() -> *const f32 { unsafe { (*core::ptr::addr_of!(FEATURES)).as_ptr() } }
#[no_mangle] pub extern "C" fn features_count() -> u32 { unsafe { ((*core::ptr::addr_of!(FEATURES)).len() / 7) as u32 } }
#[no_mangle]
pub extern "C" fn line_of_sight(ax: f32, ay: f32, az: f32, bx: f32, by: f32, bz: f32) -> u32 {
    sim().world.line_of_sight(ax, ay, az, bx, by, bz) as u32
}

// ---- tunables ----
#[no_mangle] pub extern "C" fn tune_count() -> u32 { N_TUNE as u32 }
#[no_mangle] pub extern "C" fn tune_get(i: u32) -> f32 { if (i as usize) < N_TUNE { sim().tune[i as usize] } else { f32::NAN } }
#[no_mangle] pub extern "C" fn tune_set(i: u32, v: f32) { if (i as usize) < N_TUNE && v.is_finite() { sim().tune[i as usize] = v; } }

// ---- players ----
#[no_mangle] pub extern "C" fn pbuf_ptr() -> *mut f32 { pbuf().as_mut_ptr() }
#[no_mangle] pub extern "C" fn player_add(slot: u32) { if slot_ok(slot) { sim().player_add(slot as usize); } }
#[no_mangle] pub extern "C" fn player_remove(slot: u32) { if slot_ok(slot) { sim().players[slot as usize].active = false; } }
#[no_mangle]
pub extern "C" fn player_move(slot: u32, mx: f32, mz: f32, yaw: f32, flags: u32) {
    if slot_ok(slot) { sim().player_move(slot as usize, mx, mz, yaw, flags); }
}
#[no_mangle]
pub extern "C" fn player_input(slot: u32, mx: f32, mz: f32, yaw: f32, pitch: f32, flags: u32) {
    if slot_ok(slot) { sim().player_input(slot as usize, mx, mz, yaw, pitch, flags); }
}
/// Copies a player into PBUF: x y z vx vy vz yaw onGround stamina maxStamina hp maxHp ae maxAe dead pitch.
#[no_mangle]
pub extern "C" fn player_get(slot: u32) -> u32 {
    if !slot_ok(slot) { return 0; }
    let p = sim().players[slot as usize];
    let s = p.s;
    *pbuf() = [s.x, s.y, s.z, s.vx, s.vy, s.vz, s.yaw, s.on_ground, s.stamina, s.max_stamina, p.hp, p.max_hp, p.ae, p.max_ae, p.dead, p.pitch];
    p.active as u32
}
/// Writes PBUF back into a player (teleport, reconciliation, host hand-over).
#[no_mangle]
pub extern "C" fn player_set(slot: u32) {
    if !slot_ok(slot) { return; }
    let b = *pbuf();
    let p = &mut sim().players[slot as usize];
    p.active = true;
    p.s.x = b[0]; p.s.y = b[1]; p.s.z = b[2]; p.s.vx = b[3]; p.s.vy = b[4]; p.s.vz = b[5];
    p.s.yaw = b[6]; p.s.on_ground = b[7]; p.s.stamina = b[8]; p.s.max_stamina = b[9];
    p.hp = b[10]; p.max_hp = b[11]; p.ae = b[12]; p.max_ae = b[13]; p.dead = b[14]; p.pitch = b[15];
    if p.sword_mult == 0.0 { p.sword_mult = 1.0; p.bolt_mult = 1.0; p.speed_mult = 1.0; }
}
#[no_mangle]
pub extern "C" fn player_mods(slot: u32, sword: f32, bolt: f32, speed: f32) {
    if !slot_ok(slot) { return; }
    let p = &mut sim().players[slot as usize];
    p.sword_mult = sword; p.bolt_mult = bolt; p.speed_mult = speed;
}
#[no_mangle] pub extern "C" fn player_god(slot: u32, on: u32) { if slot_ok(slot) { sim().players[slot as usize].god = on != 0; } }
#[no_mangle]
pub extern "C" fn player_heal(slot: u32, hp: f32, ae: f32) {
    if !slot_ok(slot) { return; }
    let p = &mut sim().players[slot as usize];
    p.hp = (p.hp + hp).min(p.max_hp); p.ae = (p.ae + ae).min(p.max_ae);
}

// ---- creatures ----
#[no_mangle]
pub extern "C" fn species_define(idx: u32, health: f32, speed: f32, damage: f32, aggro: f32, attack_range: f32, cooldown: f32, radius: f32) {
    let s = sim();
    let idx = idx as usize;
    if s.species.len() <= idx { s.species.resize(idx + 1, Species::default()); }
    s.species[idx] = Species { health, speed, damage, aggro, attack_range, cooldown, radius };
}
#[no_mangle]
pub extern "C" fn spawn(species: u32, x: f32, z: f32, tag: u32) -> u32 {
    if (species as usize) < sim().species.len() { sim().spawn(species as u16, x, z, tag) } else { 0 }
}
#[no_mangle] pub extern "C" fn set_auto_species(species: i32) { sim().auto_species = species; }
/// Removes creatures with this tag (u32::MAX removes all).
#[no_mangle]
pub extern "C" fn despawn_tag(tag: u32) { sim().creatures.retain(|c| tag != u32::MAX && c.tag != tag); }
#[no_mangle] pub extern "C" fn creature_count() -> u32 { sim().creatures.iter().filter(|c| c.state != C_DEAD).count() as u32 }

// ---- world sim ----
#[no_mangle] pub extern "C" fn step(n: u32) { for _ in 0..n { sim().step(); } }
#[no_mangle] pub extern "C" fn tick() -> u32 { sim().tick }
#[no_mangle] pub extern "C" fn pressure() -> f32 { sim().pressure }
#[no_mangle] pub extern "C" fn set_pressure(v: f32) { sim().pressure = v.clamp(0.0, 30.0); }
#[no_mangle] pub extern "C" fn tod() -> f32 { sim().tod }
#[no_mangle] pub extern "C" fn set_tod(h: f32) { sim().tod = h.rem_euclid(24.0); }
#[no_mangle] pub extern "C" fn state_hash() -> u32 { sim().hash() }

// ---- output buffers ----
#[no_mangle] pub extern "C" fn ents_build() -> u32 { sim().build_ents() as u32 }
#[no_mangle] pub extern "C" fn ents_ptr() -> *const f32 { sim().ents.as_ptr() }
#[no_mangle] pub extern "C" fn events_ptr() -> *const f32 { sim().events.as_ptr() }
#[no_mangle] pub extern "C" fn events_count() -> u32 { (sim().events.len() / 6) as u32 }
#[no_mangle] pub extern "C" fn events_clear() { sim().events.clear(); }

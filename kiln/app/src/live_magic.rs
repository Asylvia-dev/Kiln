//! The window joins authored spells, fixed-tick hand inputs, and the renderer here.
use crate::{casting::{Casting, Edge}, fight, gpu::{Gpu, SpellFrame}, spellmaker::Spellmaker, to_local, App, Bandit, Camera, DT};
use glam::Vec3;
use kiln_core::{m::V3, magic::{Equipped, Input}, swing::Footwork};
use kiln_formats::{bsa::Archives, esm::MergedIndex, magic::MagicRecords};
use winit::{event::{ElementState, MouseButton}, keyboard::KeyCode};

pub struct LiveMagic {
    pub cast: Casting,
    pub book: Spellmaker,
    pub shoulder: f32,
    pub previous_shoulder: f32,
}

pub fn load_art(gpu: &mut Gpu, index: &MergedIndex, archives: &Archives, records: &MagicRecords, cast: &Casting)
    -> Result<(), Box<dyn std::error::Error>> {
    for c in &cast.catalog {
        gpu.load_spell_art(index, archives, records, &[c.ingredient.effect], c.ingredient.missile.form)?;
    }
    Ok(())
}

impl LiveMagic {
    pub fn tick(&mut self, bandit: Option<&mut Bandit>, avatar: Option<&mut crate::interiors::IndoorAvatar>,
        you: &mut fight::You, ground: &crate::Collision, tune: &crate::tuning::Tuning, cam: &Camera) -> Vec<fight::Event> {
        let eye = you.body.eye(1.);
        let eye = if you.body.third {
            chase_eye(ground, eye, cam, self.shoulder)
        } else { crate::player_body::first_eye(eye, cam.yaw, cam.pitch) };
        let events = if let Some(b) = bandit {
            let aim = aim(&self.cast, Some(b), ground, eye, cam);
            self.cast.tick(b, you, ground, tune, aim)
        } else if let Some(avatar) = avatar {
            let aim = aim(&self.cast, None, ground, eye, cam);
            self.cast.tick_unopposed(avatar, you, ground, tune, aim)
        } else { Vec::new() };
        self.previous_shoulder = self.shoulder;
        self.shoulder += (shoulder_side(&self.cast) - self.shoulder) * 0.18;
        events
    }

    pub fn load(gpu: &mut Gpu, index: &MergedIndex, archives: &Archives, origin: Vec3) -> Result<Self, Box<dyn std::error::Error>> {
        let records = MagicRecords::read_merged(index)?;
        let cast = Casting::load(&records, origin)?;
        load_art(gpu, index, archives, &records, &cast)?;
        let book = Spellmaker::new(&cast)?;
        Ok(Self { cast, book, shoulder: 0., previous_shoulder: 0. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{optional_feature, test_install::{group, record, Profile}};
    use kiln_formats::{esm, navmesh::Navmesh};

    #[test]
    fn rejected_mod_records_leave_other_features_available() {
        let install = Profile::new();
        let cell = 0x801;
        let nav = group(cell, esm::G_CELL_CHILDREN, &record(b"NAVM", 0, 0x01000802, &[]));
        install.plugin("Skyrim.esm", 1, &[], &record(b"KYWD", 0, 0x800, &[]));
        for tag in [b"SPEL", b"MGEF", b"PROJ"] {
            let records = [record(tag, 0, 0x01000803, &[]), nav.clone()].concat();
            install.plugin("Broken.esp", 0, &["Skyrim.esm"], &records);
            let index = MergedIndex::build(&install.order("*Broken.esp")).unwrap();
            let magic = MagicRecords::read_merged(&index);
            assert!(magic.as_ref().err().unwrap().to_string().contains("Broken.esp"));
            assert!(optional_feature("spellcasting", magic).is_none());
            let mesh = Navmesh::in_merged_cell(&index, cell);
            assert!(mesh.as_ref().err().unwrap().to_string().contains("NAVM"));
            assert!(optional_feature("Riverwood resident", mesh).is_none());
            assert!(index.get(0x800).is_some());
        }
    }
}

/// Ease the chase camera across the equipped shoulder so the back cannot hide the spell.
pub fn shoulder_side(cast: &Casting) -> f32 {
    if matches!(cast.caster.hands[0].equipped(), Equipped::Spell(_)) { -0.78 }
    else if matches!(cast.caster.hands[1].equipped(), Equipped::Spell(_)) { 0.78 } else { 0. }
}

pub fn chase_eye(ground: &crate::Collision, eye: Vec3, cam: &Camera, shoulder: f32) -> Vec3 {
    let right = Vec3::new(cam.yaw.cos(), 0., -cam.yaw.sin());
    let desired = eye - cam.dir() * 3.5 + Vec3::Y * 0.3 + right * shoulder;
    crate::interiors::third_person_camera(ground, eye, desired)
}

fn render_vec(v: V3) -> Vec3 { Vec3::new(v.x, v.z, -v.y) }

/// Gaze selects a point, while the posed palms provide the real release directions and origins.
pub fn aim(cast: &Casting, bandit: Option<&Bandit>, ground: &crate::Collision, eye: Vec3, cam: &Camera) -> [V3; 2] {
    let d = cam.dir();
    let gaze = V3::from_arr([d.x, -d.z, d.y]);
    if cast.caster.hands.iter().all(|h| !matches!(h.equipped(), Equipped::Spell(_))) { return [gaze; 2]; }
    // A chase camera and a palm are metres apart. Both aim at the surface the
    // player can see. The launch sweep can still hit something beside the hand.
    let lens = to_local(cast.origin, eye);
    // Look past the casting palms. Physical contacts along the arm still belong to the launch sweep.
    let near = cast.caster.hands.iter().zip(cast.palms).filter(|(h, p)|
        matches!(h.equipped(), Equipped::Spell(_)) && p.aim.len_sq() > 0.)
        .map(|(_, p)| (p.palm - lens).dot(gaze)).fold(0.0, f32::max);
    let mut depth = 40.0f32;
    if let Some(b) = bandit {
        let lens = to_local(b.rd.origin, eye);
        let from = lens + gaze * near;
        let end = lens + gaze * depth;
        for (p, bone) in b.rd.phys.bodies.iter().zip(&b.rd.body_bone) {
            if bone.is_none() { continue; }
            let (ray, limb) = kiln_core::physics::closest_between_segments(from, end, p.world_point(p.cap_a), p.world_point(p.cap_b));
            if (ray - limb).len_sq() <= p.radius * p.radius {
                depth = depth.min((ray - lens).dot(gaze));
            }
        }
    }
    // Walk short ray segments through the triangle grid. A long diagonal
    // bounding box would collect the intervening village for each aiming hand.
    let mut from = near;
    while from < depth {
        let step = (depth - from).min(4.);
        if let Some(hit) = ground.raycast_distance(eye + d * from, d, step) {
            depth = from + hit;
            break;
        }
        from += step;
    }
    let at = lens + gaze * depth;
    cast.palms.map(|p| {
        let to_target = at - p.palm;
        if p.aim.len_sq() > 0. && to_target.dot(gaze) > 0.001 { to_target.norm_or(gaze) } else { gaze }
    })
}

pub fn frame(cast: &Casting, palms: [Input; 2], alpha: f32) -> SpellFrame {
    let mut out = SpellFrame::default();
    let at = |p| cast.origin + render_vec(p);
    for (i, hand) in cast.caster.hands.iter().enumerate() {
        if let (Equipped::Spell(s), Some(t)) = (hand.equipped(), hand.charge()) {
            let fraction = if s.charge_ticks() == 0 { 1. } else { t as f32 / s.charge_ticks() as f32 };
            out.charge(at(palms[i].palm), render_vec(palms[i].aim), fraction, s.effects(), i as u32 + 1);
        }
    }
    for bolt in &cast.bolts {
        let p = bolt.body();
        out.flight(at(p.x_prev), at(p.x), alpha, p.radius, bolt.projectile_form(), bolt.spell().effects(), bolt.visual_seed);
    }
    for b in &cast.bursts {
        out.impact(at(b.impact.point), render_vec(b.direction), (b.age_ticks as f32 + alpha) * DT, b.spell.effects(), b.seed);
    }
    out
}

impl App {
    pub fn spell_key(&mut self, key: KeyCode) -> bool {
        let Some(m) = &mut self.game.magic else { return false };
        let was_open = m.book.open;
        let handled = m.book.key(key, &mut m.cast);
        if was_open != m.book.open {
            self.keys.clear();
            self.game.jump_queued = false;
            self.slash_gesture = Default::default();
        }
        handled
    }

    pub fn hand_button(&mut self, button: MouseButton, state: ElementState) {
        if self.game.magic.as_ref().is_some_and(|m| m.book.open) { return; }
        let down = state == ElementState::Pressed;
        let key = |k| i32::from(self.keys.contains(&k));
        let feet = Footwork::at_press(key(KeyCode::KeyD) - key(KeyCode::KeyA), key(KeyCode::KeyW) - key(KeyCode::KeyS),
            self.game.body.cur.on_ground > 0.5);
        let hand = match button {
            MouseButton::Left => 1, MouseButton::Right => 0,
            MouseButton::Middle if down => {
                if let Some(m) = &mut self.game.magic { m.cast.queue(Edge::Jab); }
                else { self.slash_gesture = Default::default(); self.game.swing.thrust_press(self.game.last_pose); }
                return;
            }
            _ => return,
        };
        let flick = if hand == 0 { None } else if down {
            self.slash_gesture.press(self.input_epoch.elapsed().as_millis() as u64, self.game.tune.value.swing_dead_zone)
        } else { self.slash_gesture.release() };
        if let Some(m) = &mut self.game.magic {
            m.cast.queue(Edge::Button { hand, down, flick, feet });
        } else if hand == 0 {
            self.slash_gesture = Default::default();
            self.game.swing.set_block(down, self.game.last_pose);
        } else if down {
            self.game.swing.primary_with_flick(self.game.last_pose, feet, flick);
        } else {
            self.game.swing.release_with_flick(flick);
        }
    }
}

pub fn present(gpu: &Gpu, cast: &Casting, b: &Bandit, drawn: Option<&fight::YouDrawn>, alpha: f32) {
    let palms = if cast.caster.hands.iter().any(|h| h.charge().is_some()) {
        b.player.as_ref().zip(drawn).map(|(p, d)| p.hand_inputs(&d.pose, d.feet, d.yaw, cast.origin)).unwrap_or(cast.palms)
    } else { cast.palms };
    gpu.set_spell_frame(&frame(cast, palms, alpha));
}

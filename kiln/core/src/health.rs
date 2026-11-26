//! Health and damage: one rule for every fighter, the player and the bandit alike. A blow's damage
//! comes from where it landed and how hard, measured as the contact impulse the physics reported.

/// Where a blow landed, from the struck body part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone { Head, Torso, Arm, Hand, Leg }

impl Zone {
    /// The zone of a Skyrim skeleton bone, by name ("NPC Head [Head]", "NPC L Forearm [LLar]").
    pub fn of_bone(name: &str) -> Zone {
        let has = |k: &str| name.contains(k);
        if has("Head") || has("Neck") { Zone::Head }
        else if has("Hand") { Zone::Hand }
        else if has("UpperArm") || has("Forearm") || has("Clavicle") { Zone::Arm }
        else if has("Thigh") || has("Calf") || has("Foot") { Zone::Leg }
        else { Zone::Torso }
    }
}

/// How blows turn into lost health.
#[derive(Clone, Copy, Debug)]
pub struct DamageTune {
    /// Health of a fresh fighter.
    pub max: f32,
    /// Health lost per N·s of contact impulse above `floor`, on the torso.
    pub per_impulse: f32,
    /// Contact impulse (N·s) that does no harm: a touch, a resting blade, a brush.
    pub floor: f32,
    /// Multipliers by zone.
    pub head: f32,
    pub arm: f32,
    pub hand: f32,
    pub leg: f32,
    /// The most one blow can take, as a share of `max`.
    pub cap: f32,
}

impl Default for DamageTune {
    fn default() -> Self {
        DamageTune { max: 100.0, per_impulse: 2.2, floor: 2.0, head: 1.7, arm: 0.6, hand: 0.35, leg: 0.7, cap: 0.45 }
    }
}

impl DamageTune {
    /// Health lost to one blow of `impulse` N·s landing on `zone`.
    pub fn damage(&self, impulse: f32, zone: Zone) -> f32 {
        ((impulse - self.floor).max(0.0) * self.per_impulse * self.zone_scale(zone)).min(self.cap * self.max)
    }

    pub fn zone_scale(&self, zone: Zone) -> f32 {
        match zone {
            Zone::Head => self.head,
            Zone::Torso => 1.0,
            Zone::Arm => self.arm,
            Zone::Hand => self.hand,
            Zone::Leg => self.leg,
        }
    }
}

/// A fighter's health. A swing's damage is latched: each strike counts once, at its hardest
/// contact, however many ticks the blade stays against the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Health {
    pub hp: f32,
    pub max: f32,
    /// Damage already taken from the strike currently landing.
    latched: f32,
}

impl Health {
    pub fn new(max: f32) -> Health {
        Health { hp: max, max, latched: 0.0 }
    }

    pub fn dead(&self) -> bool {
        self.hp <= 0.0
    }

    pub fn fraction(&self) -> f32 {
        (self.hp / self.max).clamp(0.0, 1.0)
    }

    /// A new strike starts: its damage is counted afresh.
    pub fn new_strike(&mut self) {
        self.latched = 0.0;
    }

    /// One tick of contact from the current strike doing `damage`. Only the amount beyond what this
    /// strike already took is lost. Returns the health lost now.
    pub fn strike(&mut self, damage: f32) -> f32 {
        if self.dead() || damage <= self.latched {
            return 0.0;
        }
        let delta = damage - self.latched;
        self.latched = damage;
        self.damage_once(delta)
    }

    /// A discrete hit is independent of any ongoing blade contact.
    pub fn damage_once(&mut self, damage: f32) -> f32 {
        let lost = damage.max(0.0).min(self.hp);
        self.hp -= lost;
        if self.hp < 1e-4 { self.hp = 0.0; }
        lost
    }

    pub fn hash(&self) -> u32 {
        self.hp.to_bits() ^ self.latched.to_bits().rotate_left(13)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harder_blows_and_heads_hurt_more_and_a_resting_blade_counts_once() {
        let t = DamageTune::default();
        assert_eq!(t.damage(1.5, Zone::Torso), 0.0);
        assert!(t.damage(20.0, Zone::Torso) > t.damage(10.0, Zone::Torso));
        assert!(t.damage(15.0, Zone::Head) > t.damage(15.0, Zone::Torso));
        assert!(t.damage(15.0, Zone::Hand) < t.damage(15.0, Zone::Arm));
        assert!(t.damage(1000.0, Zone::Head) <= t.cap * t.max);
        let mut h = Health::new(t.max);
        h.new_strike();
        let first = h.strike(t.damage(12.0, Zone::Torso));
        for _ in 0..30 { assert_eq!(h.strike(t.damage(5.0, Zone::Torso)), 0.0); }
        let harder = h.strike(t.damage(16.0, Zone::Torso));
        assert!((first + harder - t.damage(16.0, Zone::Torso)).abs() < 1e-4);
        h.new_strike();
        assert!(h.strike(t.damage(12.0, Zone::Torso)) > 0.0);
    }

    #[test]
    fn bone_names_map_to_zones() {
        assert_eq!(Zone::of_bone("NPC Head [Head]"), Zone::Head);
        assert_eq!(Zone::of_bone("NPC Spine2 [Spn2]"), Zone::Torso);
        assert_eq!(Zone::of_bone("NPC R Forearm [RLar]"), Zone::Arm);
        assert_eq!(Zone::of_bone("NPC L Hand [LHnd]"), Zone::Hand);
        assert_eq!(Zone::of_bone("NPC R Calf [RClf]"), Zone::Leg);
        assert_eq!(Zone::of_bone("NPC Pelvis [Pelv]"), Zone::Torso);
    }

    #[test]
    fn death_at_zero() {
        let mut h = Health::new(30.0);
        h.new_strike();
        h.strike(29.0);
        assert!(!h.dead());
        h.new_strike();
        h.strike(5.0);
        assert!(h.dead() && h.hp == 0.0);
        h.new_strike();
        assert_eq!(h.strike(5.0), 0.0);
    }
}

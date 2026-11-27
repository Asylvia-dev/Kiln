/// [xEdit's Skyrim WEAP/DNAM layout](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas#L10142-L10210).
/// Each accessor returns a value only when all its bytes were present.
#[derive(Debug, PartialEq)]
pub struct WeaponHandling {
    /// Exact payload, including padding, unknown fields, partial fields and any extension.
    pub raw: Box<[u8]>,
}

macro_rules! scalar {
    ($field:ident, $ty:ty, $offset:literal) => {
        pub fn $field(&self) -> Option<$ty> {
            let bytes = self.raw.get($offset..$offset + size_of::<$ty>())?;
            Some(<$ty>::from_le_bytes(bytes.try_into().ok()?))
        }
    };
}

impl WeaponHandling {
    pub const SIZE: usize = 100;
    // Offsets of xEdit's four unknown byte arrays. The raw payload also retains
    // the unused padding at 1..4 and 14..16.
    pub const UNKNOWN_20: std::ops::Range<usize> = 20..24;
    pub const UNKNOWN_72: std::ops::Range<usize> = 72..76;
    pub const UNKNOWN_80: std::ops::Range<usize> = 80..88;
    pub const UNKNOWN_92: std::ops::Range<usize> = 92..96;

    scalar!(animation_type, u8, 0);
    scalar!(speed, f32, 4);
    scalar!(reach, f32, 8);
    scalar!(flags, u16, 12);
    scalar!(sight_fov, f32, 16);
    scalar!(base_vats_to_hit_chance, u8, 24);
    scalar!(attack_animation, u8, 25);
    scalar!(projectile_count, u8, 26);
    scalar!(embedded_weapon_actor_value, u8, 27);
    scalar!(min_range, f32, 28);
    scalar!(max_range, f32, 32);
    scalar!(on_hit, u32, 36);
    scalar!(flags2, u32, 40);
    scalar!(animation_attack_multiplier, f32, 44);
    scalar!(fire_rate, f32, 48);
    scalar!(rumble_left_motor_strength, f32, 52);
    scalar!(rumble_right_motor_strength, f32, 56);
    scalar!(rumble_duration, f32, 60);
    scalar!(damage_to_weapon_multiplier, f32, 64);
    scalar!(attack_shots_per_second, f32, 68);
    scalar!(skill, i32, 76);
    scalar!(resist, i32, 88);
    scalar!(stagger, f32, 96);
}

/// Named bits of the first DNAM flag word, including xEdit's unused flags.
pub mod weapon_flags {
    pub const IGNORES_NORMAL_WEAPON_RESISTANCE: u16 = 1;
    pub const AUTOMATIC: u16 = 1 << 1;
    pub const HAS_SCOPE: u16 = 1 << 2;
    pub const CANNOT_DROP: u16 = 1 << 3;
    pub const HIDE_BACKPACK: u16 = 1 << 4;
    pub const EMBEDDED_WEAPON: u16 = 1 << 5;
    pub const NO_FIRST_PERSON_IS_ANIMATION: u16 = 1 << 6;
    pub const NON_PLAYABLE: u16 = 1 << 7;
}

/// Named bits of the second DNAM flag word. Unknown high bits remain readable.
pub mod weapon_flags2 {
    pub const PLAYER_ONLY: u32 = 1;
    pub const NPCS_USE_AMMO: u32 = 1 << 1;
    pub const NO_JAM_AFTER_RELOAD: u32 = 1 << 2;
    pub const UNKNOWN_4: u32 = 1 << 3;
    pub const MINOR_CRIME: u32 = 1 << 4;
    pub const RANGE_FIXED: u32 = 1 << 5;
    pub const NOT_USED_IN_NORMAL_COMBAT: u32 = 1 << 6;
    pub const UNKNOWN_8: u32 = 1 << 7;
    pub const NO_THIRD_PERSON_IS_ANIMATION: u32 = 1 << 8;
    pub const BURST_SHOT: u32 = 1 << 9;
    pub const RUMBLE_ALTERNATE: u32 = 1 << 10;
    pub const LONG_BURSTS: u32 = 1 << 11;
    pub const NON_HOSTILE: u32 = 1 << 12;
    pub const BOUND_WEAPON: u32 = 1 << 13;
}

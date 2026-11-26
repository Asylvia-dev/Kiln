//! Convert authored instant damage ingredients to the core's metre-based spell recipe.
use kiln_core::magic::{Effect, Kind, Missile};
use kiln_formats::magic::{MagicRecords, Projectile};
use kiln_formats::UNIT_M;

pub struct Ingredient {
    pub effect: Effect,
    pub missile: Missile,
    pub charge_s: f32,
}

pub fn missile(form: u32, record: &Projectile) -> Result<Missile, String> {
    if record.kind != 1 { return Err(format!("{} is not a missile", record.editor_id)); }
    Ok(Missile {
        form, speed: record.speed_units_s * UNIT_M, gravity_scale: record.gravity,
        radius: record.collision_radius_units * UNIT_M, range: record.range_units * UNIT_M,
    })
}

pub fn ingredient(records: &MagicRecords, spell_name: &str, effect_name: &str) -> Result<Ingredient, String> {
    let spell = records.spells.values().find(|s| s.editor_id == spell_name)
        .ok_or_else(|| format!("missing SPEL {spell_name}"))?;
    let (item, effect) = spell.effects.iter().find_map(|item| {
        let effect = records.effects.get(&item.effect)?;
        (effect.editor_id == effect_name).then_some((item, effect))
    }).ok_or_else(|| format!("{spell_name} has no linked {effect_name}"))?;
    // SPEL can also carry perk-conditioned stagger, paralysis, slow or scripted effects.
    // Selecting an ingredient does not import the rest of its donor spell.
    if (spell.spell_type, spell.cast_type, spell.delivery) != (0, 1, 2) ||
        (effect.cast_type, effect.delivery) != (1, 2) || item.duration_s != 0 ||
        item.conditional || effect.conditional || effect.flags & 4 == 0 ||
        effect.school != 20 || effect.actor_value != 24 || !matches!(effect.archetype, 0 | 5) {
        return Err(format!("{effect_name} is not unconditional instant aimed Destruction damage"));
    }
    let kind = match effect.resist {
        41 => Kind::Fire, 42 => Kind::Shock, 43 => Kind::Frost,
        av => return Err(format!("{effect_name}: unsupported resistance actor value {av}")),
    };
    let projectile = records.projectiles.get(&effect.projectile)
        .ok_or_else(|| format!("{effect_name}: missing PROJ {:08x}", effect.projectile))?;
    Ok(Ingredient {
        effect: Effect { id: item.effect, kind, magnitude: item.magnitude, base_cost: effect.base_cost,
            radius: item.area_ft as f32 * 0.3048 },
        missile: missile(effect.projectile, projectile)?, charge_s: spell.charge_s,
    })
}

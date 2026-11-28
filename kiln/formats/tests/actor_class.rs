#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use fixture::{group, record};
use kiln_formats::esm::{
    actor::{self, Skill, TrainingSkill},
    loot, MergedIndex, G_TOP,
};
use profile::{field, Profile};

#[test]
fn actor_class_preserves_training_weights_localized_text_and_unknown_bytes() {
    let p = Profile::new();
    let id = 0x900;
    let mut data = vec![0x12, 0x34, 0x56, 0x78, 2, 90];
    data.extend(1..=18);
    data.extend(0.75f32.to_le_bytes());
    data.extend(0x8200_0001u32.to_le_bytes());
    data.extend([6, 4, 2, 9]);
    let name = field(b"FULL", &700u32.to_le_bytes());
    let class = [
        field(b"EDID", b"Trainer\0"),
        name.clone(),
        field(b"DESC", &701u32.to_le_bytes()),
        field(b"ICON", b"interface\\class.dds\0"),
        field(b"DATA", &data),
    ]
    .concat();
    let known = record(b"CLAS", 0, id, &class);
    data[4] = 0xfb;
    let unknown = record(b"CLAS", 0, id + 1, &field(b"DATA", &data));
    let damaged = record(
        b"CLAS",
        0,
        id + 2,
        &[field(b"DATA", &data[..35]), name].concat(),
    );
    let classes = group(
        u32::from_le_bytes(*b"CLAS"),
        G_TOP,
        &[known, unknown, damaged].concat(),
    );
    p.plugin("Skyrim.esm", 0x81, &[], &classes);
    let ix = MergedIndex::build(&p.order("")).unwrap();
    let decoded = actor::class(&ix, id).unwrap();
    assert!(decoded.audit.issues.is_empty());
    let value = decoded.value;
    assert_eq!(value.editor_id.as_deref(), Some("Trainer"));
    assert_eq!(value.icon.as_deref(), Some("interface\\class.dds"));
    assert_eq!(
        value.name,
        Some(loot::Text::Localized {
            contributor: 0,
            table: loot::Table::Strings,
            id: 700
        })
    );
    assert_eq!(
        value.description,
        Some(loot::Text::Localized {
            contributor: 0,
            table: loot::Table::DlStrings,
            id: 701
        })
    );
    let class = value.data.unwrap();
    assert_eq!(class.unknown, [0x12, 0x34, 0x56, 0x78]);
    assert_eq!(
        (class.teaches, class.max_training_level),
        (TrainingSkill::Skill(Skill::Archery), 90)
    );
    for (i, skill) in Skill::ORDER.iter().enumerate() {
        assert_eq!(class.skill_weights[*skill as usize], (i + 1) as u8);
    }
    assert_eq!(
        (class.bleedout_default, class.voice_points),
        (0.75, 0x8200_0001)
    );
    assert_eq!(
        (
            class.health_weight,
            class.magicka_weight,
            class.stamina_weight,
            class.unknown_weight
        ),
        (6, 4, 2, 9)
    );

    let decoded = actor::class(&ix, id + 1).unwrap();
    assert_eq!(
        decoded.value.data.unwrap().teaches,
        TrainingSkill::Unknown(-5)
    );
    assert!(decoded
        .audit
        .unknown
        .iter()
        .any(|u| u.tag == *b"DATA" && u.bytes == [0xfb]));
    let decoded = actor::class(&ix, id + 2).unwrap();
    assert!(decoded.value.data.is_none());
    assert!(decoded.value.name.is_some());
    assert_eq!(decoded.audit.damaged[0].bytes, data[..35]);
}

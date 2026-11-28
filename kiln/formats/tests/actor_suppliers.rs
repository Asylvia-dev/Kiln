#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;
use fixture::{group, record};
use kiln_formats::esm::{
    actor,
    loot::{self, TemplateFlags as F},
    MergedIndex, G_TOP,
};
use profile::{field, Profile};

fn npc(id: u32, flags: u16, template: u32) -> Vec<u8> {
    let mut configuration = [0; 24];
    configuration[18..20].copy_from_slice(&flags.to_le_bytes());
    record(
        b"NPC_",
        0,
        id,
        &[
            field(b"ACBS", &configuration),
            field(b"TPLT", &template.to_le_bytes()),
        ]
        .concat(),
    )
}

#[test]
fn actor_templates_stop_each_category_at_its_supplier_and_share_the_leveled_pick() {
    let actors = [
        npc(0x900, F::TRAITS | F::STATS | F::FACTIONS, 0x901),
        npc(0x901, F::TRAITS | F::STATS, 0x902),
        npc(0x902, F::TRAITS | F::STATS, 0x910),
        npc(0x903, 0, 0),
        npc(0x904, 0, 0),
        npc(0x905, F::TRAITS, 0x906),
        npc(0x906, F::TRAITS, 0x905),
    ]
    .concat();
    let entries: Vec<_> = [0x903u32, 0x904]
        .into_iter()
        .enumerate()
        .flat_map(|(i, id)| {
            let mut b = [0; 12];
            b[..2].copy_from_slice(&(i as u16 + 1).to_le_bytes());
            b[4..8].copy_from_slice(&id.to_le_bytes());
            b[8..10].copy_from_slice(&1u16.to_le_bytes());
            field(b"LVLO", &b)
        })
        .collect();
    let list = record(
        b"LVLN",
        0,
        0x910,
        &[
            field(b"LVLD", &[0]),
            field(b"LVLF", &[0]),
            field(b"LLCT", &[2]),
            entries,
        ]
        .concat(),
    );
    let p = Profile::new();
    p.plugin(
        "Skyrim.esm",
        1,
        &[],
        &[
            group(u32::from_le_bytes(*b"NPC_"), G_TOP, &actors),
            group(u32::from_le_bytes(*b"LVLN"), G_TOP, &list),
        ]
        .concat(),
    );
    let ix = MergedIndex::build(&p.order("")).unwrap();
    let mut roster = actor::RosterIndex::new(&ix);
    for id in 0x900..=0x906 {
        roster.add_npc(&actor::npc(&ix, id).unwrap().value);
    }
    let result = roster.suppliers(0x900).unwrap();
    assert!(result.issues.is_empty());
    assert_eq!(result.categories.len(), actor::CATEGORIES.len());
    assert_eq!(result.leveled, Some(0x910));
    for c in result.categories {
        match c.category {
            F::TRAITS | F::STATS => {
                assert_eq!(c.actors, [0x900, 0x901, 0x902]);
                assert!(c.needs_pick);
            }
            F::FACTIONS => {
                assert_eq!(c.actors, [0x900, 0x901]);
                assert!(!c.needs_pick);
            }
            _ => {
                assert_eq!(c.actors, [0x900]);
                assert!(!c.needs_pick);
            }
        }
    }
    let loot::LootKind::Leveled(list) = loot::read(&ix, result.leveled.unwrap()).unwrap().kind
    else {
        panic!()
    };
    assert_eq!(
        list.entries.iter().map(|e| e.form).collect::<Vec<_>>(),
        [Some(0x903), Some(0x904)]
    );
    assert_eq!(
        loot::actor_sources(&ix, 0x900, F::TRAITS).unwrap().values,
        [0x903, 0x904]
    );
    let cycle = roster.suppliers(0x905).unwrap();
    assert!(!cycle.issues.is_empty());
    assert_eq!(cycle.leveled, None);
    assert_eq!(
        cycle
            .categories
            .iter()
            .find(|c| c.category == F::TRAITS)
            .unwrap()
            .actors,
        [0x905, 0x906]
    );
}

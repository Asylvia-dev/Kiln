#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;
use fixture::{group, record};
use kiln_formats::esm::{actor, MergedIndex, G_TOP, REC_DELETED, REC_DISABLED};
use profile::{field, Profile};

#[test]
fn actor_unique_exposes_the_base_and_supplier_bits_and_defers_a_leveled_supplier() {
    let p = Profile::new();
    let npc = |id, unique, template: u32| {
        let mut acbs = [0; 24];
        if unique {
            acbs[..4].copy_from_slice(&actor::npc_flags::UNIQUE.to_le_bytes());
        }
        if template != 0 {
            acbs[18..20]
                .copy_from_slice(&kiln_formats::esm::loot::TemplateFlags::BASE_DATA.to_le_bytes());
        }
        record(
            b"NPC_",
            0,
            id,
            &[
                field(b"ACBS", &acbs),
                field(b"TPLT", &template.to_le_bytes()),
            ]
            .concat(),
        )
    };
    let records = [
        npc(0x900, false, 0x901),
        npc(0x901, true, 0),
        npc(0x902, true, 0x903),
        record(b"LVLN", 0, 0x903, &[]),
        npc(0x904, true, 0x905), // The Base Data supplier is missing.
        record(b"ACHR", 0, 0x910, &field(b"NAME", &0x900u32.to_le_bytes())),
    ]
    .concat();
    p.plugin("Skyrim.esm", 1, &[], &records);
    let ix = MergedIndex::build(&p.order("")).unwrap();
    let index = actor::RosterIndex::build(&ix).unwrap();
    let inherited = index.suppliers(0x900).unwrap();
    assert_eq!(
        (inherited.recorded_unique, inherited.base_data_unique),
        (Some(false), Some(true))
    );
    assert_eq!(index.unique(0x900), None);
    assert_eq!(index.placements(0x900), [0x910]);
    let deferred = index.suppliers(0x902).unwrap();
    assert_eq!(
        (deferred.recorded_unique, deferred.base_data_unique),
        (Some(true), None)
    );
    assert_eq!(deferred.leveled, Some(0x903));
    let broken = index.suppliers(0x904).unwrap();
    assert!(broken.recorded_unique.unwrap());
    assert_eq!(broken.base_data_unique, None);
    assert!(!broken.issues.is_empty());
}

#[test]
fn actor_roster_skips_only_the_unreadable_winner() {
    let mut acbs = [0; 24];
    acbs[..4].copy_from_slice(&actor::npc_flags::UNIQUE.to_le_bytes());
    let base = |id| record(b"NPC_", 0, id, &field(b"ACBS", &acbs));
    let placement = |id, base: u32| record(b"ACHR", 0, id, &field(b"NAME", &base.to_le_bytes()));
    for (tag, bad) in [(b"NPC_", 0x901), (b"ACHR", 0x911)] {
        let p = Profile::new();
        let good = [
            base(0x900),
            base(0x901),
            base(0x902),
            placement(0x910, 0x900),
            placement(0x911, 0x901),
            placement(0x912, 0x902),
        ]
        .concat();
        p.plugin("Skyrim.esm", 1, &[], &good);
        p.plugin(
            "Broken.esp",
            0,
            &["Skyrim.esm"],
            &record(tag, 0, bad, b"END"),
        );
        let ix = MergedIndex::build(&p.order("*Broken.esp")).unwrap();
        assert!(ix.get(bad).is_some());
        let index = actor::RosterIndex::build(&ix).unwrap();
        assert_eq!(index.issues.len(), 1);
        assert!(index.issues[0].contains(&format!(
            "Broken.esp {} {bad:08X}",
            std::str::from_utf8(tag).unwrap()
        )));
        assert_eq!(index.unique(0x900), Some([0x910].as_slice()));
        assert_eq!(index.unique(0x902), Some([0x912].as_slice()));
        if tag == b"NPC_" {
            assert!(index.suppliers(bad).is_err());
            assert_eq!(index.unique(bad), None);
        } else {
            assert_eq!(index.unique(0x901), Some([].as_slice()));
        }
    }
}

#[test]
fn actor_unique_placements_count_live_winners_including_initially_disabled_actors() {
    let p = Profile::new();
    let mut acbs = [0; 24];
    acbs[..4].copy_from_slice(&actor::npc_flags::UNIQUE.to_le_bytes());
    let mut records = group(
        u32::from_le_bytes(*b"NPC_"),
        G_TOP,
        &[
            record(b"NPC_", 0, 0x900, &field(b"ACBS", &acbs)),
            record(b"NPC_", 0, 0x901, &field(b"ACBS", &acbs)),
            record(b"NPC_", 0, 0x902, &field(b"ACBS", &acbs)),
            record(b"NPC_", 0, 0x903, &[]),
        ]
        .concat(),
    );
    let placed =
        |id, flags, base: u32| record(b"ACHR", flags, id, &field(b"NAME", &base.to_le_bytes()));
    records.extend(
        [
            placed(0x911, 0, 0x900),
            placed(0x910, REC_DISABLED, 0x900),
            placed(0x912, 0, 0x901),
            placed(0x913, 0, 0x902),
            placed(0x914, 0, 0x903),
        ]
        .concat(),
    );
    p.plugin("Skyrim.esm", 1, &[], &records);
    p.plugin(
        "Patch.esp",
        0,
        &["Skyrim.esm"],
        &[placed(0x911, 0, 0x900), placed(0x913, REC_DELETED, 0)].concat(),
    );
    let ix = MergedIndex::build(&p.order("*Patch.esp")).unwrap();
    let index = actor::RosterIndex::build(&ix).unwrap();
    assert_eq!(index.unique(0x900), Some([0x910, 0x911].as_slice()));
    assert_eq!(index.unique(0x901), Some([0x912].as_slice()));
    assert_eq!(index.unique(0x902), Some([].as_slice()));
    assert_eq!(index.unique(0x903), None);
    assert_eq!(
        index
            .unique_placements()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [0x900, 0x901, 0x902]
    );
}

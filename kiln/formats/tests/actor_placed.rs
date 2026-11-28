#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;
use fixture::{group, record};
use kiln_formats::esm::{
    actor, MergedIndex, G_CELL_CHILDREN, G_WORLD_CHILDREN, REC_DISABLED, REC_PERSISTENT,
};
use profile::{field, Profile};

#[test]
fn actor_placement_uses_winning_group_and_supplier_for_each_link() {
    let p = Profile::new();
    let id: u32 = 0x900;
    let local: u32 = 0x0100_0910;
    let global = 0xfe00_0910;
    let pose: Vec<_> = [1f32, 2., 3., -1., -2., -3.]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let fields = [
        field(b"NAME", &(local + 1).to_le_bytes()),
        field(b"DATA", &pose),
        field(b"XSCL", &1.5f32.to_le_bytes()),
        field(b"XESP", &[local.to_le_bytes(), [3, 0, 0, 0]].concat()),
        field(b"XLKR", &local.to_le_bytes()),
        field(b"XLKR", &[9, 8, 7]),
        field(
            b"XLKR",
            &[(local + 2).to_le_bytes(), local.to_le_bytes()].concat(),
        ),
        field(b"XLRT", &[(local + 3).to_le_bytes(), [0; 4]].concat()),
        field(b"XLCN", &(local + 4).to_le_bytes()),
        field(b"XEZN", &(local + 5).to_le_bytes()),
        field(b"XLCM", &7i32.to_le_bytes()),
        field(b"XMRC", &local.to_le_bytes()),
        field(b"XOWN", &id.to_le_bytes()),
        field(b"XRNK", &(-2i32).to_le_bytes()),
        field(b"VMAD", &[5, 0, 2, 0, 1, 0, 1, 0, b'S', 0, 0, 0]),
        field(b"ZZZZ", &[1, 2]),
    ]
    .concat();
    p.plugin("Skyrim.esm", 1, &[], &record(b"ACHR", 1 << 9, id, &[]));
    let mut records = group(
        local + 6,
        G_WORLD_CHILDREN,
        &group(
            local + 7,
            G_CELL_CHILDREN,
            &record(b"ACHR", REC_DISABLED | REC_PERSISTENT, id, &fields),
        ),
    );
    for (n, tag) in [
        b"REFR", b"NPC_", b"KYWD", b"LCRT", b"LCTN", b"ECZN", b"WRLD", b"CELL",
    ]
    .iter()
    .enumerate()
    {
        records.extend(record(*tag, 0, local + n as u32, &[]));
    }
    p.plugin("Small.esl", 0x201, &["Skyrim.esm"], &records);
    let ix = MergedIndex::build(&p.order("*Small.esl")).unwrap();
    let r = actor::placed(&ix, id).unwrap();
    let a = r.value;
    assert_eq!(
        (a.form, a.base, a.world, a.cell),
        (id, Some(global + 1), Some(global + 6), Some(global + 7))
    );
    assert!(a.persistent && a.initially_disabled);
    assert!(!a.starts_dead);
    assert_eq!(
        (a.position, a.rotation, a.scale),
        (Some([1., 2., 3.]), Some([-1., -2., -3.]), 1.5)
    );
    let parent = a.enable_parent.unwrap();
    assert!(parent.inverted && parent.pop_in);
    assert_eq!(parent.reference, Some(global));
    assert_eq!(
        a.linked
            .iter()
            .map(|l| (l.keyword, l.reference))
            .collect::<Vec<_>>(),
        [(None, Some(global)), (Some(global + 2), Some(global))]
    );
    assert_eq!(a.location_types, [Some(global + 3), None]);
    assert_eq!(
        (
            a.persistent_location,
            a.encounter_zone,
            a.merchant_container
        ),
        (Some(global + 4), Some(global + 5), Some(global))
    );
    assert_eq!((a.owner, a.owner_rank), (Some(id), Some(-2)));
    assert_eq!(a.scripts.unwrap().scripts[0].name, "S");
    assert_eq!(
        a.level_modifier,
        Some(actor::LevelModifier::Unknown(7i32.to_le_bytes()))
    );
    assert_eq!(r.audit.unknown[0].bytes, 7i32.to_le_bytes());
    assert_eq!(r.audit.damaged[0].bytes, [9, 8, 7]);
    assert_eq!(r.audit.unclassified[0].bytes, [1, 2]);
    assert!(r.audit.issues.is_empty(), "{:?}", r.audit.issues);
    assert!(r.audit.missing.is_empty());
}

#[test]
fn actor_audit_separates_wrong_types_and_broken_framing_from_absent_or_null_links() {
    let p = Profile::new();
    let fields = [
        field(b"NAME", &0x901u32.to_le_bytes()), // A live keyword cannot be a placed base.
        field(b"XMRC", &0x902u32.to_le_bytes()),
        field(b"XLKR", &[0; 4]),
    ]
    .concat();
    let mut truncated = fields.clone();
    truncated.extend(b"END");
    p.plugin(
        "Skyrim.esm",
        1,
        &[],
        &[
            record(b"ACHR", 1 << 9, 0x900, &fields),
            record(b"KYWD", 0, 0x901, &[]),
            record(b"ACHR", 0, 0x903, &truncated),
        ]
        .concat(),
    );
    let ix = MergedIndex::build(&p.order("")).unwrap();
    let placed = actor::placed(&ix, 0x900).unwrap();
    assert!(placed.value.starts_dead);
    assert!(!placed.value.persistent && !placed.value.initially_disabled);
    let report = placed.audit;
    assert_eq!(report.missing, [0x902]);
    assert_eq!(report.nulls, 1);
    assert!(report
        .issues
        .iter()
        .any(|s| s.contains("NAME") && s.contains("KYWD") && s.contains("NPC_")));
    assert!(actor::placed(&ix, 0x903).is_err());
}

#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;
use fixture::{group, record};
use kiln_formats::esm::{loot::*, MergedIndex, G_TOP};
use profile::{field, Profile};

// A light plugin overrides a master record and refers to its own objects in local slot 1.
const RAW: u32 = 0x0100_0901;
const GLOBAL: u32 = 0xfe00_0901;
fn index(tag: &[u8; 4], fields: &[u8], siblings: &[u8]) -> MergedIndex {
    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &record(tag, 0, 0x900, &[]));
    let winner = group(
        u32::from_le_bytes(*tag),
        G_TOP,
        &record(tag, 0, 0x900, fields),
    );
    p.plugin(
        "Small.esl",
        0x281,
        &["Skyrim.esm"],
        &[winner.as_slice(), siblings].concat(),
    );
    MergedIndex::build(&p.order("*Small.esl")).unwrap()
}
fn lvlo(form: u32, level: u16, count: u16) -> Vec<u8> {
    field(
        b"LVLO",
        &[
            &level.to_le_bytes()[..],
            &[0, 0],
            &form.to_le_bytes(),
            &count.to_le_bytes(),
            &[0, 0],
        ]
        .concat(),
    )
}
#[test]
fn leveled_entries_keep_order_nulls_and_owner_dependent_extra() {
    for tag in [b"LVLI", b"LVLN"] {
        let extra = [
            RAW.to_le_bytes(),
            (-2i32).to_le_bytes(),
            0.75f32.to_le_bytes(),
        ]
        .concat();
        let fields = [
            field(b"LVLD", &[18]),
            field(b"LVLF", &[3]),
            field(b"LVLG", &RAW.to_le_bytes()),
            field(b"LLCT", &[2]),
            lvlo(RAW, 7, 4),
            field(b"COED", &extra),
            lvlo(0, 9, 2),
        ]
        .concat();
        let ix = index(tag, &fields, &record(b"FACT", 0, RAW, &[]));
        let LootKind::Leveled(list) = read(&ix, 0x900).unwrap().kind else {
            panic!()
        };
        assert_eq!(
            (list.chance_none, list.flags, list.global),
            (18, 3, Some(GLOBAL))
        );
        assert_eq!(
            (
                list.entries[0].level,
                list.entries[0].count,
                list.entries[0].form
            ),
            (7, 4, Some(GLOBAL))
        );
        assert_eq!(
            list.entries[0].extra,
            Some(EntryExtra {
                owner: Some(GLOBAL),
                requirement: OwnerRequirement::Rank(-2),
                condition: 0.75
            })
        );
        assert_eq!(list.entries[1].form, None);
        assert_eq!(list.entries[1].extra, None);
    }
}
#[test]
fn container_and_actor_share_signed_inventory_with_npc_owner() {
    let extra = [RAW.to_le_bytes(), RAW.to_le_bytes(), 0.5f32.to_le_bytes()].concat();
    let entries = [
        field(b"VMAD", &[1, 2]),
        field(b"COCT", &1u32.to_le_bytes()),
        field(
            b"CNTO",
            &[RAW.to_le_bytes(), (-3i32).to_le_bytes()].concat(),
        ),
        field(b"COED", &extra),
    ]
    .concat();
    for tag in [b"CONT", b"NPC_"] {
        let mut fields = entries.clone();
        if tag == b"CONT" {
            fields.extend(field(b"DATA", &[&[2][..], &1.25f32.to_le_bytes()].concat()));
        }
        let ix = index(tag, &fields, &record(b"NPC_", 0, RAW, &[]));
        let read = read(&ix, 0x900).unwrap();
        assert_eq!(read.raw[0].bytes, [1, 2]);
        let inventory = match read.kind {
            LootKind::Container(c) => {
                assert_eq!((c.flags, c.weight), (2, 1.25));
                c.inventory
            }
            LootKind::ActorInventory(entries) => entries,
            _ => panic!(),
        };
        assert_eq!(
            inventory,
            [InventoryEntry {
                item: Some(GLOBAL),
                count: -3,
                extra: Some(EntryExtra {
                    owner: Some(GLOBAL),
                    requirement: OwnerRequirement::Global(Some(GLOBAL)),
                    condition: 0.5
                })
            }]
        );
    }
}
#[test]
fn short_fields_inconsistent_counts_and_partial_tails_fail() {
    for b in [
        field(b"LVLO", &[0; 11]),
        field(b"LLCT", &[1]),
        field(b"COED", &[0; 12]),
        [lvlo(0, 1, 1), vec![1]].concat(),
    ] {
        assert!(read(&index(b"LVLI", &b, &[]), 0x900).is_err());
    }
}

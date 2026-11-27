#[path = "support/order_records.rs"]
mod fixture;

use fixture::{group, record};
use kiln_formats::esm::{
    MergedIndex, G_CELL_CHILDREN, G_EXT_BLOCK, G_EXT_SUBBLOCK, G_TOP, G_WORLD_CHILDREN, REC_COMPRESSED, REC_DELETED,
    REC_IGNORED, REC_PERSISTENT,
};
#[path = "support/order_profile.rs"]
mod profile;
use profile::{field, Profile};

fn placed(tag: &[u8; 4], id: u32, base: u32, x: f32) -> Vec<u8> {
    let mut transform = [0; 24];
    transform[..4].copy_from_slice(&x.to_le_bytes());
    let fields = [field(b"NAME", &base.to_le_bytes()), field(b"DATA", &transform)].concat();
    record(tag, 0, id, &fields)
}

fn world_with_children(world: u32, children: &[u8]) -> Vec<u8> {
    let records = [record(b"WRLD", 0, world, &[]), group(world, G_WORLD_CHILDREN, children)].concat();
    group(u32::from_le_bytes(*b"WRLD"), G_TOP, &records)
}

#[test]
fn overriding_cell_water_preserves_every_master_placement() {
    const WORLD: u32 = 0x3c;
    const CELL: u32 = 0x900;
    let exterior = |water: f32, children: &[u8]| {
        let fields = [field(b"XCLC", &[0; 8]), field(b"DATA", &[2]), field(b"XCLW", &water.to_le_bytes())].concat();
        let mut records = record(b"CELL", 0, CELL, &fields);
        records.extend(children);
        world_with_children(WORLD, &group(0, G_EXT_BLOCK, &group(0, G_EXT_SUBBLOCK, &records)))
    };
    let profile = Profile::new();
    let refs = [placed(b"REFR", 0xaaa, 0x910, 1.), placed(b"REFR", 0xaab, 0x911, 2.)].concat();
    let children = group(CELL, G_CELL_CHILDREN, &group(CELL, 9, &refs)); // temporary children
    profile.plugin("Skyrim.esm", 1, &[], &exterior(12., &children));
    profile.plugin("Water.esp", 0, &["Skyrim.esm"], &exterior(24., &[]));
    let master_order = profile.order("");
    let master = MergedIndex::build(&master_order).unwrap();
    let order = profile.order("*Water.esp");
    let merged = MergedIndex::build(&order).unwrap();

    assert!(merged.issues.is_empty(), "{:?}", merged.issues);
    assert_eq!(master.cell_at(WORLD, 0, 0).unwrap().water, Some(12.));
    assert_eq!(merged.cell_at(WORLD, 0, 0).unwrap().water, Some(24.));
    assert_eq!(merged.world_cells(WORLD), &[CELL]);
    assert_eq!(merged.get(CELL).unwrap().contributor, 1);
    assert_eq!(merged.children(CELL), &[0xaaa, 0xaab]);
    assert_eq!(merged.placements(CELL).unwrap(), master.placements(CELL).unwrap());
    for id in merged.children(CELL) {
        assert_eq!(merged.get(*id).unwrap().contributor, 0);
    }
}

#[test]
fn later_plugin_adds_a_reference_to_the_worlds_persistent_cell() {
    const WORLD: u32 = 0x3c;
    const CELL: u32 = 0x900;
    const ORIGINAL: u32 = 0xaaa;
    const ADDED: u32 = 0x0100_0bbb;
    let persistent = |id| {
        let placed = record(b"REFR", REC_PERSISTENT, id, &field(b"NAME", &0x910u32.to_le_bytes()));
        let children = group(CELL, G_CELL_CHILDREN, &group(CELL, 8, &placed)); // persistent children
        world_with_children(WORLD, &[record(b"CELL", REC_PERSISTENT, CELL, &[]), children].concat())
    };
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &persistent(ORIGINAL));
    profile.plugin("Lamp.esl", 0x201, &["Skyrim.esm"], &persistent(ADDED));
    let order = profile.order("*Lamp.esl");
    let added = order.resolve(1, ADDED).unwrap().unwrap().global;
    let merged = MergedIndex::build(&order).unwrap();

    assert!(merged.issues.is_empty(), "{:?}", merged.issues);
    let cell = merged.persistent_cells[&WORLD];
    assert_eq!(cell, CELL);
    assert_eq!(merged.world_cells(WORLD), &[cell]);
    assert_eq!(merged.children(cell), &[ORIGINAL, added]);
    let refs = merged.placements(cell).unwrap();
    assert_eq!(refs.iter().map(|r| r.form).collect::<Vec<_>>(), [ORIGINAL, added]);
    assert!(refs.iter().all(|r| r.flags & REC_PERSISTENT != 0));
    assert_eq!(merged.get(ORIGINAL).unwrap().contributor, 0);
    assert_eq!(merged.get(added).unwrap().contributor, 1);
}

#[test]
fn master_cell_keeps_survivors_and_acquires_light_plugin_children() {
    const WORLD: u32 = 0x3c;
    const CELL: u32 = 0x900;
    const NEXT: u32 = 0x901;
    const BASE: u32 = 0x902;
    let world = |cells: &[u8]| {
        group(
            u32::from_le_bytes(*b"WRLD"),
            G_TOP,
            &group(WORLD, G_WORLD_CHILDREN, &group(0, G_EXT_BLOCK, cells)),
        )
    };
    let cell = |id, coord: i32| record(b"CELL", 0, id, &field(b"XCLC", &[coord.to_le_bytes(), [0; 4]].concat()));
    let profile = Profile::new();
    let first = [
        record(b"STAT", 0, BASE, &field(b"MODL", b"early.nif\0")),
        world(
            &[
                cell(CELL, 0),
                group(
                    CELL,
                    G_CELL_CHILDREN,
                    &[
                        placed(b"REFR", 0xaaa, BASE, 1.),
                        placed(b"REFR", 0xaab, BASE, 2.),
                        placed(b"REFR", 0xaac, BASE, 3.),
                        placed(b"REFR", 0xaad, BASE, 4.),
                    ]
                    .concat(),
                ),
                cell(NEXT, 1),
            ]
            .concat(),
        ),
    ]
    .concat();
    profile.plugin("Skyrim.esm", 1, &[], &first);
    let lamp = 0x0100_0b00;
    let actor = 0x0100_0b01;
    let npc = 0x0100_0b02;
    profile.plugin(
        "Small.esl",
        0x201,
        &["Skyrim.esm"],
        &[
            record(b"STAT", 0, BASE, &field(b"MODL", b"winner.nif\0")),
            record(b"NPC_", 0, npc, &[]),
            world(
                &[
                    group(
                        CELL,
                        G_CELL_CHILDREN,
                        &[
                            placed(b"REFR", 0xaaa, BASE, 8.),
                            record(b"REFR", REC_DELETED, 0xaab, &[]),
                            record(b"REFR", REC_IGNORED, 0xaad, &[]),
                            placed(b"REFR", lamp, BASE, 6.),
                            placed(b"ACHR", actor, npc, 7.),
                        ]
                        .concat(),
                    ),
                    group(NEXT, G_CELL_CHILDREN, &placed(b"REFR", 0xaac, BASE, 9.)),
                ]
                .concat(),
            ),
        ]
        .concat(),
    );
    let order = profile.order("*Small.esl");
    let merged = MergedIndex::build(&order).unwrap();
    assert!(merged.issues.is_empty(), "{:?}", merged.issues);
    assert_eq!(merged.world_cells(WORLD), &[CELL, NEXT]);
    assert_eq!(merged.cell_at(WORLD, 0, 0).unwrap().form, CELL);
    assert_eq!(merged.models()[&BASE], "winner.nif");
    assert_eq!(merged.get(0xaaa).unwrap().contributor, 1);
    assert!(merged.get(0xaaa).unwrap().overridden);
    assert_eq!(merged.get(0xaab).unwrap().header.flags & REC_DELETED, REC_DELETED);
    assert!(!merged.get(0xaad).unwrap().overridden);
    let live = merged.placements(CELL).unwrap();
    let ids: Vec<_> = live.iter().map(|r| r.form).collect();
    let global = |raw| order.resolve(1, raw).unwrap().unwrap().global;
    assert_eq!(ids, [0xaad, 0xaaa, global(lamp), global(actor)]);
    assert_eq!(live[1].pos[0], 8.);
    assert_eq!(live[3].base, global(npc));
    assert_eq!(merged.get(live[3].form).unwrap().header.tag, *b"ACHR");
    assert_eq!(merged.children(NEXT), &[0xaac]);
    assert_eq!(merged.placements(NEXT).unwrap()[0].pos[0], 9.);
}

#[test]
fn damaged_records_do_not_consume_their_siblings() {
    let profile = Profile::new();
    let cell = 0x910;
    let short_tail = [placed(b"REFR", 0x911, 0x923, 0.), vec![0; 3]].concat();
    let items = [
        record(b"CELL", 0, cell, &field(b"DATA", &[1])),
        group(
            cell,
            G_CELL_CHILDREN,
            &[
                group(cell, 9, &short_tail),
                record(b"REFR", REC_COMPRESSED, 0x912, &u32::MAX.to_le_bytes()),
                record(b"REFR", 0, 0x913, b"NAME\x04\x00\x02"),
                placed(b"ACHR", 0x914, 0x924, 0.),
            ]
            .concat(),
        ),
    ]
    .concat();
    profile.plugin(
        "Skyrim.esm",
        1,
        &[],
        &group(u32::from_le_bytes(*b"CELL"), G_TOP, &items),
    );
    let order = profile.order("");
    let merged = MergedIndex::build(&order).unwrap();
    assert!(merged.issues.iter().any(|s| s.contains("short item header")));
    assert!(merged.issues.iter().any(|s| s.contains("00000912")));
    assert!(merged.issues.iter().any(|s| s.contains("00000913")));
    assert_eq!(merged.children(cell), &[0x911, 0x914]);
    assert!(merged.data(merged.get(0x912).unwrap()).is_err());
}

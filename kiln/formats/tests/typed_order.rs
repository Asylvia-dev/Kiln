#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use fixture::{group, record};
use kiln_formats::bsa::Archives;
use kiln_formats::esm::{MergedIndex, G_CELL_CHILDREN, G_EXT_BLOCK, G_TOP, G_WORLD_CHILDREN};
use profile::{field, Profile};
use std::fs;

#[test]
fn interior_follows_winning_light_template_and_each_items_string_table() {
    const CELL: u32 = 0x900;
    const ITEM: u32 = 0x901;
    const OTHER: u32 = 0x902;
    const TEMPLATE: u32 = 0x0100_0903; // Small.esl's self slot
    let room = |fields: &[u8]| group(u32::from_le_bytes(*b"CELL"), G_TOP, &record(b"CELL", 0, CELL, fields));
    let item = |id| record(b"MISC", 0, id, &field(b"FULL", &37u32.to_le_bytes()));
    let profile = Profile::new();
    profile.plugin(
        "Skyrim.esm",
        0x81,
        &[],
        &[room(&field(b"DATA", &[1])), item(ITEM), item(OTHER)].concat(),
    );

    let mut xcll = [0; 92];
    xcll[..8].copy_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
    xcll[88] = 1; // inherit only ambient
    let cell = [
        field(b"DATA", &[1]),
        field(b"XCLL", &xcll),
        field(b"LTMP", &TEMPLATE.to_le_bytes()),
    ]
    .concat();
    profile.plugin(
        "Small.esl",
        0x281,
        &["Skyrim.esm"],
        &[
            room(&cell),
            record(b"LGTM", 0, TEMPLATE, &field(b"DATA", &[0; 32])),
            item(ITEM),
        ]
        .concat(),
    );
    let mut template = [0; 32];
    template[..3].copy_from_slice(&[70, 80, 90]);
    // Small.esl is master slot 0 in this file. This overrides its lighting template.
    profile.plugin(
        "Late.esp",
        0,
        &["Small.esl", "Skyrim.esm"],
        &record(b"LGTM", 0, 0x903, &field(b"DATA", &template)),
    );

    let strings = profile.0.join("Data/Strings");
    fs::create_dir(&strings).unwrap();
    for (plugin, text) in [("Skyrim", "Master"), ("Small", "Override")] {
        let table = [1u32, text.len() as u32 + 1, 37, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .chain(text.bytes())
            .chain([0])
            .collect::<Vec<_>>();
        fs::write(strings.join(format!("{plugin}_English.STRINGS")), table).unwrap();
    }
    let order = profile.order("*Small.esl\n*Late.esp");
    let merged = MergedIndex::build(&order).unwrap();
    assert!(merged.issues.is_empty(), "{:?}", merged.issues);
    let lighting = merged.interior_lighting(CELL).unwrap();
    assert_eq!(lighting.template, Some(0xfe00_0903));
    assert_eq!(lighting.ambient, [70, 80, 90]);
    assert_eq!(lighting.directional, [4, 5, 6]);
    let assets = Archives::from_load_order(&order).unwrap();
    let names = merged.item_names(&assets).unwrap();
    assert_eq!(names[&ITEM], "Override");
    assert_eq!(names[&OTHER], "Master");
}

#[test]
fn exterior_land_and_placed_light_resolve_links_in_their_supplier() {
    const WORLD: u32 = 0x3c;
    const CELL: u32 = 0x912;
    const LAND: u32 = 0x913;
    const REFR: u32 = 0x914;
    const LIGHT: u32 = 0x0100_0a00;
    const LTEX: u32 = 0x0100_0a01;
    const PARENT: u32 = 0x0100_0a02;
    const DOOR: u32 = 0x0100_0a03;
    let exterior = |contents: &[u8]| {
        group(
            u32::from_le_bytes(*b"WRLD"),
            G_TOP,
            &group(WORLD, G_WORLD_CHILDREN, &group(0, G_EXT_BLOCK, contents)),
        )
    };
    let profile = Profile::new();
    profile.plugin(
        "Skyrim.esm",
        1,
        &[],
        &exterior(
            &[
                record(b"CELL", 0, CELL, &field(b"XCLC", &[0; 8])),
                group(
                    CELL,
                    G_CELL_CHILDREN,
                    &[record(b"LAND", 0, LAND, &[]), record(b"REFR", 0, REFR, &[])].concat(),
                ),
            ]
            .concat(),
        ),
    );
    let texture = |quad, layer| [LTEX.to_le_bytes(), [quad, 0, layer, 0]].concat();
    let land = [
        field(b"VHGT", &vec![0; 4 + 33 * 33]),
        field(b"BTXT", &texture(1, 0)),
        field(b"ATXT", &texture(2, 1)),
    ]
    .concat();
    let mut xtel = [0; 28];
    xtel[..4].copy_from_slice(&DOOR.to_le_bytes());
    let placement = [
        field(b"NAME", &LIGHT.to_le_bytes()),
        field(b"DATA", &[0; 24]),
        field(b"XTEL", &xtel),
        field(b"XESP", &[PARENT.to_le_bytes(), [1, 0, 0, 0]].concat()),
        field(b"XRDS", &(-3.0f32).to_le_bytes()),
    ]
    .concat();
    let mut base = [0; 48];
    base[4..8].copy_from_slice(&10u32.to_le_bytes());
    profile.plugin(
        "Small.esl",
        0x201,
        &["Skyrim.esm"],
        &[
            record(b"LIGH", 0, LIGHT, &field(b"DATA", &base)),
            exterior(&group(
                CELL,
                G_CELL_CHILDREN,
                &[record(b"LAND", 0, LAND, &land), record(b"REFR", 0, REFR, &placement)].concat(),
            )),
        ]
        .concat(),
    );
    let order = profile.order("*Small.esl");
    let merged = MergedIndex::build(&order).unwrap();
    assert!(merged.issues.is_empty(), "{:?}", merged.issues);
    let land = merged.land(CELL).unwrap().unwrap();
    assert_eq!(land.base_tex, [0, 0xfe00_0a01, 0, 0]);
    assert_eq!(land.layers[0].ltex, 0xfe00_0a01);
    let mut lights = Vec::new();
    let placed = merged
        .placements_with_lights(CELL, |r, light| lights.push((r.form, light.radius)))
        .unwrap();
    assert_eq!(lights, [(REFR, 7.0)]);
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].base, 0xfe00_0a00);
    assert_eq!(placed[0].enable_parent, 0xfe00_0a02);
    assert!(placed[0].parent_inverted);
    assert_eq!(placed[0].teleport.unwrap().door, 0xfe00_0a03);
}

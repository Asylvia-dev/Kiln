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
            (list.chance_none, list.flags.0, list.global),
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
            LootKind::Actor { inventory, .. } => inventory,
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
fn groupings_keep_forms_separate_from_numbers_and_text_ids() {
    let link = RAW.to_le_bytes();
    let read_one = |tag: &[u8; 4], fields: Vec<u8>| read(&index(tag, &fields, &[]), 0x900).unwrap();
    let r = read_one(
        b"FLST",
        [
            field(b"LNAM", &link),
            field(b"LNAM", &[0; 4]),
            field(b"KSIZ", &1u32.to_le_bytes()),
            field(b"KWDA", &link),
        ]
        .concat(),
    );
    assert_eq!(r.keywords, [Some(GLOBAL)]);
    assert!(matches!(r.kind,LootKind::FormList(ids) if ids==[Some(GLOBAL),None]));
    assert!(matches!(
        read_one(b"KYWD", field(b"CNAM", &[5, 6, 7, 8])).kind,
        LootKind::Keyword {
            color: Some([5, 6, 7, 8])
        }
    ));
    assert!(
        matches!(read_one(b"GLOB",[field(b"FNAM",b"s"),field(b"FLTV",&3.5f32.to_le_bytes())].concat()).kind,LootKind::Global(g) if g.value==3.5 && g.value_type==b's')
    );
    for tag in [b"REFR", b"ACHR"] {
        assert!(
            matches!(read_one(tag,[field(b"XOWN",&link),field(b"XRNK",&(-1i32).to_le_bytes())].concat()).kind,
            LootKind::Placed(p) if p.owner==Some(GLOBAL) && p.faction_rank==Some(-1))
        );
    }
    let r = read_one(b"NPC_", field(b"SNAM", &[link, [255, 0, 0, 0]].concat()));
    assert!(
        matches!(r.kind,LootKind::Actor{factions,..} if factions==[Membership{faction:Some(GLOBAL),rank:-1}])
    );
    let fields = [
        field(b"RNAM", &2u32.to_le_bytes()),
        field(b"MNAM", &link),
        field(
            b"XNAM",
            &[link, (-3i32).to_le_bytes(), 2u32.to_le_bytes()].concat(),
        ),
        field(b"VENC", &link),
        field(b"VENV", &[8, 0, 16, 0, 30, 0, 0, 0, 1, 0, 0, 0]),
        field(
            b"PLVD",
            &[6u32.to_le_bytes(), link, 40u32.to_le_bytes()].concat(),
        ),
        field(b"CTDA", &[1, 2, 3]),
    ]
    .concat();
    let r = read_one(b"FACT", fields);
    assert_eq!(r.raw[0].bytes, [1, 2, 3]);
    let LootKind::Faction(f) = r.kind else {
        panic!()
    };
    assert_eq!(
        f.relations,
        [Relation {
            faction_or_race: Some(GLOBAL),
            modifier: -3,
            reaction: 2
        }]
    );
    assert_eq!(
        f.ranks[0].male_title,
        Some(Text::Localized {
            contributor: 1,
            table: Table::Strings,
            id: RAW
        })
    );
    assert_eq!(f.merchant_container, Some(GLOBAL));
    assert!(f.vendor_hours.unwrap().only_buys_stolen);
    assert_eq!(
        f.vendor_location.unwrap().value,
        LocationValue::Form(Some(GLOBAL))
    );
}
#[test]
fn actor_placement_and_cell_loot_fields_use_the_winning_contributor() {
    let link = |tag, raw: u32| field(tag, &raw.to_le_bytes());
    let actor = [
        link(b"INAM", RAW),
        link(b"DOFT", RAW + 1),
        link(b"SOFT", RAW + 2),
    ]
    .concat();
    let ix = index(b"NPC_", &actor, &[]);
    assert!(matches!(read(&ix, 0x900).unwrap().kind,
        LootKind::Actor { death_item, default_outfit, sleep_outfit, .. }
        if [death_item, default_outfit, sleep_outfit] == [GLOBAL, GLOBAL+1, GLOBAL+2].map(Some)));

    let zone = link(b"XEZN", RAW + 1);
    for (placed, base) in [(b"ACHR", b"NPC_"), (b"REFR", b"WEAP")] {
        let fields = [
            link(b"NAME", RAW),
            zone.clone(),
            field(b"XCNT", &(-3i32).to_le_bytes()),
            field(b"XLCM", &2i32.to_le_bytes()),
        ]
        .concat();
        let ix = index(placed, &fields, &record(base, 0, RAW, &[]));
        let LootKind::Placed(p) = read(&ix, 0x900).unwrap().kind else {
            panic!()
        };
        assert_eq!(
            p.base,
            Some(PlacedBase {
                id: GLOBAL,
                tag: Some(*base)
            })
        );
        assert_eq!(
            (p.encounter_zone, p.stack_count, p.level_modifier),
            (Some(GLOBAL + 1), Some(-3), Some(2))
        );
    }
    let ix = index(b"REFR", &link(b"NAME", RAW), &[]);
    assert!(matches!(read(&ix, 0x900).unwrap().kind, LootKind::Placed(p)
        if p.base == Some(PlacedBase { id: GLOBAL, tag: None }) && p.stack_count.is_none()));
    let ix = index(b"CELL", &zone, &[]);
    assert!(
        matches!(read(&ix, 0x900).unwrap().kind, LootKind::Cell { encounter_zone, .. } if encounter_zone == Some(GLOBAL+1))
    );

    let fields = [field(b"DATA", &[0; 10]), link(b"VNAM", 2)].concat();
    let ix = index(b"WEAP", &fields, &[]);
    assert!(matches!(
        read(&ix, 0x900).unwrap().kind,
        LootKind::Item(Item {
            details: ItemDetails::Weapon {
                detection_sound_level: Some(2),
                ..
            },
            ..
        })
    ));
}

#[test]
fn locks_keep_absence_distinct_from_a_keyless_lock() {
    for width in [9, 12, 20] {
        let mut b = vec![0; width];
        b[0] = 255;
        b[4..8].copy_from_slice(&RAW.to_le_bytes());
        b[8] = 4;
        let ix = index(b"REFR", &field(b"XLOC", &b), &[]);
        let LootKind::Placed(p) = read(&ix, 0x900).unwrap().kind else {
            panic!()
        };
        assert_eq!(
            p.lock,
            Some(Lock {
                level: LockLevel::NeedsKey,
                key: Some(GLOBAL),
                flags: LockFlags(4)
            })
        );
    }
    for (fields, present) in [(vec![], false), (field(b"XLOC", &[0; 20]), true)] {
        let LootKind::Placed(p) = read(&index(b"REFR", &fields, &[]), 0x900).unwrap().kind else {
            panic!()
        };
        assert_eq!(p.lock.is_some(), present);
        assert_eq!(p.lock.and_then(|l| l.key), None);
    }
    let data = [(-5i32).to_le_bytes(), 0.25f32.to_le_bytes()].concat();
    let LootKind::Item(k) = read(&index(b"KEYM", &field(b"DATA", &data), &[]), 0x900)
        .unwrap()
        .kind
    else {
        panic!()
    };
    assert_eq!((k.value, k.weight), (-5, Some(0.25)));
}
#[test]
fn item_layouts_read_named_fields_and_resolve_only_form_unions() {
    let link = RAW.to_le_bytes();
    let item = |tag: &[u8; 4], data: &[u8], extra: &[u8]| {
        let fields = [field(b"DATA", data), extra.to_vec()].concat();
        let LootKind::Item(i) = read(&index(tag, &fields, &[]), 0x900).unwrap().kind else {
            panic!()
        };
        i
    };
    let base = [43u32.to_le_bytes(), 2.5f32.to_le_bytes()].concat();
    let weapon = item(
        b"WEAP",
        &[base.as_slice(), &17u16.to_le_bytes()].concat(),
        &field(b"EITM", &link),
    );
    assert_eq!(
        (weapon.value, weapon.weight, weapon.enchantment),
        (43, Some(2.5), Some(GLOBAL))
    );
    assert!(matches!(
        weapon.details,
        ItemDetails::Weapon { damage: 17, .. }
    ));
    let armor = item(
        b"ARMO",
        &base,
        &[
            field(b"DNAM", &1234i32.to_le_bytes()),
            field(b"MODL", &link),
        ]
        .concat(),
    );
    assert!(
        matches!(armor.details,ItemDetails::Armor{rating_hundredths:1234,armature,..} if armature==[Some(GLOBAL)])
    );
    let ammo = [
        link,
        2u32.to_le_bytes(),
        3.5f32.to_le_bytes(),
        u32::MAX.to_le_bytes(),
    ]
    .concat();
    let a = item(b"AMMO", &ammo, &[]);
    assert_eq!((a.value, a.weight), (i64::from(u32::MAX), None));
    assert!(matches!(
        a.details,
        ItemDetails::Ammo {
            damage: 3.5,
            projectile: Some(GLOBAL),
            flags: 2
        }
    ));
    assert_eq!(
        item(
            b"AMMO",
            &[ammo, 2.5f32.to_le_bytes().to_vec()].concat(),
            &[]
        )
        .weight,
        Some(2.5)
    );
    assert!(matches!(
        item(b"MISC", &base, &[]).details,
        ItemDetails::Misc
    ));
    let effect = [
        field(b"EFID", &link),
        field(
            b"EFIT",
            &[0.5f32.to_le_bytes(), 3u32.to_le_bytes(), 7u32.to_le_bytes()].concat(),
        ),
    ]
    .concat();
    let en = [
        (-7i32).to_le_bytes(),
        2u32.to_le_bytes(),
        link,
        0.3f32.to_le_bytes(),
        link,
    ]
    .concat();
    let p = item(
        b"ALCH",
        &2.5f32.to_le_bytes(),
        &[field(b"ENIT", &en), effect.clone()].concat(),
    );
    assert_eq!((p.value, p.weight), (-7, Some(2.5)));
    assert_eq!(
        p.effects,
        [ItemEffect {
            subrecord: 2,
            effect: Some(GLOBAL),
            magnitude: 0.5,
            area: 3,
            duration: 7
        }]
    );
    assert!(matches!(
        p.details,
        ItemDetails::Ingestible {
            addiction: Some(GLOBAL),
            consume_sound: Some(GLOBAL),
            ..
        }
    ));
    let ing = item(
        b"INGR",
        &base,
        &[field(b"ENIT", &en[..8]), effect.clone()].concat(),
    );
    assert!(matches!(
        ing.details,
        ItemDetails::Ingredient {
            effect_value: -7,
            flags: 2
        }
    ));
    assert_eq!(ing.value, 43);
    for (flag, teaches) in [
        (0, Teaches::Nothing),
        (1, Teaches::Skill(RAW as i32)),
        (4, Teaches::Spell(Some(GLOBAL))),
    ] {
        let book = item(
            b"BOOK",
            &[&[flag, 255, 0, 0][..], &link, &base].concat(),
            &field(b"DESC", &link),
        );
        let ItemDetails::Book {
            teaches: t,
            kind,
            flags,
            text,
            ..
        } = book.details
        else {
            panic!()
        };
        assert_eq!(
            (t, kind, flags.0, text),
            (
                teaches,
                255,
                flag,
                Some(Text::Localized {
                    contributor: 1,
                    table: Table::DlStrings,
                    id: RAW
                })
            )
        );
    }
    let mut spell = [0; 36];
    spell[32..].copy_from_slice(&link);
    let scroll = item(b"SCRL", &base, &[field(b"SPIT", &spell), effect].concat());
    assert!(matches!(
        scroll.details,
        ItemDetails::Scroll {
            half_cost_perk: Some(GLOBAL),
            ..
        }
    ));
    assert_eq!(scroll.effects[0].duration, 7);
    let gem = item(
        b"SLGM",
        &base,
        &[
            field(b"SOUL", &[2]),
            field(b"SLCP", &[5]),
            field(b"NAM0", &link),
        ]
        .concat(),
    );
    assert!(matches!(
        gem.details,
        ItemDetails::SoulGem {
            soul: 2,
            capacity: 5,
            linked_gem: Some(GLOBAL),
            ..
        }
    ));
}
#[test]
fn outcome_walk_terminates_on_self_and_mutual_cycles_and_keeps_distinct_leaves() {
    let leaf1 = RAW + 1;
    let leaf2 = RAW + 2;
    let nested = record(
        b"LVLI",
        0,
        RAW,
        &[lvlo(0x900, 1, 1), lvlo(leaf1, 50, 2), lvlo(leaf2, 99, 1)].concat(),
    );
    let tree = [
        nested,
        record(b"MISC", 0, leaf1, &[]),
        record(b"BOOK", 0, leaf2, &[]),
    ]
    .concat();
    let entries = [
        lvlo(0x900, 1, 1),
        lvlo(0, 1, 1),
        lvlo(RAW, 99, 1),
        lvlo(leaf1, 1, 3),
        lvlo(RAW, 7, 1),
    ]
    .concat();
    let ix = index(b"LVLI", &entries, &tree);
    assert_eq!(
        outcomes(&ix, 0x900).unwrap().values,
        [GLOBAL + 1, GLOBAL + 2]
    );
    assert!(outcomes(&ix, GLOBAL + 1).is_err());
    let missing = outcomes(&index(b"LVLN", &lvlo(RAW, 1, 1), &[]), 0x900).unwrap();
    assert!(missing.values.is_empty() && missing.issues.iter().any(|s| s.contains("FE000901")));
    assert!(outcomes(&index(b"LVLN", &lvlo(0x900, 1, 1), &[]), 0x900)
        .unwrap()
        .values
        .is_empty());
}
#[test]
fn audit_sees_the_suppliers_links_including_explicit_nulls_and_embedded_textures() {
    let texture = [
        &1u32.to_le_bytes()[..],
        &3u32.to_le_bytes(),
        b"arm",
        &RAW.to_le_bytes(),
        &42u32.to_le_bytes(),
    ]
    .concat();
    let fields = [
        field(b"DATA", &[0; 8]),
        field(b"MODS", &texture),
        field(b"KWDA", &[0; 4]),
    ]
    .concat();
    let ix = index(b"MISC", &fields, &record(b"TXST", 0, RAW, &[]));
    let seen = std::cell::RefCell::new(Vec::new());
    let r = read_with_links(&ix, 0x900, |link| {
        if let Some(id) = link {
            assert_eq!(ix.get(id).unwrap().header.tag, *b"TXST");
        }
        seen.borrow_mut().push(link);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        r.supporting_links,
        [SupportingLink {
            tag: *b"MODS",
            subrecord: 1,
            offset: 11,
            form: Some(GLOBAL)
        }]
    );
    assert_eq!(*seen.borrow(), [None, Some(GLOBAL)]);
    assert!(
        read_with_links(&ix, 0x900, |_| Err(kiln_formats::esm::EsmError(
            "rejected link".into()
        )))
        .is_err()
    );
    for invalid in [
        &texture[..texture.len() - 1],
        &[texture.clone(), vec![0]].concat()[..],
    ] {
        let fields = [field(b"DATA", &[0; 8]), field(b"MODS", invalid)].concat();
        assert!(read(&index(b"MISC", &fields, &[]), 0x900).is_err());
    }
}
#[test]
fn weapon_dnam_reads_complete_fields_and_preserves_unknown_bytes_at_any_size() {
    let mut b = [0xCC; 100];
    b[0] = 9;
    b[4..8].copy_from_slice(&1.25f32.to_le_bytes());
    b[8..12].copy_from_slice(&2.5f32.to_le_bytes());
    b[12..14].copy_from_slice(&0x8088u16.to_le_bytes());
    b[16..20].copy_from_slice(&37.5f32.to_le_bytes());
    b[24..28].copy_from_slice(&[82, 19, 2, 6]);
    b[28..32].copy_from_slice(&6.0f32.to_le_bytes());
    b[32..36].copy_from_slice(&12.0f32.to_le_bytes());
    b[36..40].copy_from_slice(&3u32.to_le_bytes());
    b[40..44].copy_from_slice(&0x80002002u32.to_le_bytes());
    for (i, v) in [1.5f32, 3.0, 0.4, 0.6, 2.0, 1.75, 6.5].iter().enumerate() {
        b[44 + i * 4..48 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    b[76..80].copy_from_slice(&(-1i32).to_le_bytes());
    b[88..92].copy_from_slice(&(-2i32).to_le_bytes());
    b[96..].copy_from_slice(&0.75f32.to_le_bytes());
    let decode = |bytes: &[u8]| {
        let fields = [field(b"DATA", &[0; 10]), field(b"DNAM", bytes)].concat();
        let LootKind::Item(Item {
            details: ItemDetails::Weapon {
                handling: Some(h), ..
            },
            ..
        }) = read(&index(b"WEAP", &fields, &[]), 0x900).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(&*h.raw, bytes);
        h
    };
    let h = decode(&b);
    assert_eq!(
        (h.animation_type(), h.speed(), h.reach()),
        (Some(9), Some(1.25), Some(2.5))
    );
    assert_eq!(
        h.flags(),
        Some(0x8000 | weapon_flags::CANNOT_DROP | weapon_flags::NON_PLAYABLE)
    );
    assert_eq!(
        h.flags2(),
        Some(0x80000000 | weapon_flags2::NPCS_USE_AMMO | weapon_flags2::BOUND_WEAPON)
    );
    assert_eq!(
        [
            h.base_vats_to_hit_chance(),
            h.attack_animation(),
            h.projectile_count(),
            h.embedded_weapon_actor_value()
        ],
        [82, 19, 2, 6].map(Some)
    );
    assert_eq!(
        [h.sight_fov(), h.min_range(), h.max_range()],
        [37.5, 6.0, 12.0].map(Some)
    );
    assert_eq!(h.on_hit(), Some(3));
    assert_eq!(
        [
            h.animation_attack_multiplier(),
            h.fire_rate(),
            h.rumble_left_motor_strength(),
            h.rumble_right_motor_strength(),
            h.rumble_duration(),
            h.damage_to_weapon_multiplier(),
            h.attack_shots_per_second()
        ],
        [1.5, 3.0, 0.4, 0.6, 2.0, 1.75, 6.5].map(Some)
    );
    assert_eq!(
        (h.skill(), h.resist(), h.stagger()),
        (Some(-1), Some(-2), Some(0.75))
    );
    for range in [
        WeaponHandling::UNKNOWN_20,
        WeaponHandling::UNKNOWN_72,
        WeaponHandling::UNKNOWN_80,
        WeaponHandling::UNKNOWN_92,
    ] {
        assert!(h.raw[range].iter().all(|byte| *byte == 0xCC));
    }
    assert_eq!(decode(&[]).animation_type(), None);
    let short = decode(&b[..90]);
    assert_eq!(
        (short.skill(), short.resist(), short.stagger()),
        (Some(-1), None, None)
    );
    assert_eq!(decode(&[&b[..], &[1, 2]].concat()).stagger(), h.stagger());
}

#[test]
fn actor_template_categories_and_links_survive_a_cyclic_nested_list() {
    let mut acbs = [0; 24];
    acbs[18..20]
        .copy_from_slice(&(TemplateFlags::INVENTORY | TemplateFlags::FACTIONS).to_le_bytes());
    let actor = record(
        b"NPC_",
        0,
        RAW,
        &[
            field(b"ACBS", &acbs),
            field(b"TPLT", &(RAW + 1).to_le_bytes()),
        ]
        .concat(),
    );
    let nested = record(
        b"LVLN",
        0,
        RAW + 1,
        &[lvlo(RAW, 1, 1), lvlo(RAW + 2, 1, 1)].concat(),
    );
    let ix = index(
        b"LVLN",
        &lvlo(RAW, 1, 1),
        &[actor, nested, record(b"NPC_", 0, RAW + 2, &[])].concat(),
    );
    let LootKind::Actor {
        template_flags,
        template,
        ..
    } = read(&ix, GLOBAL).unwrap().kind
    else {
        panic!()
    };
    assert!(template_flags.uses(TemplateFlags::FACTIONS | TemplateFlags::INVENTORY));
    assert!(!template_flags.uses(TemplateFlags::TRAITS));
    assert_eq!(template, Some(GLOBAL + 1));
    assert_eq!(outcomes(&ix, 0x900).unwrap().values, [GLOBAL]);
}

#[test]
fn category_sources_follow_the_selected_bit_and_keep_the_nearest_readable_actor() {
    fn actor(id: u32, flags: u16, target: u32) -> Vec<u8> {
        let mut acbs = [0; 24];
        acbs[18..20].copy_from_slice(&flags.to_le_bytes());
        record(
            b"NPC_",
            0,
            id,
            &[field(b"ACBS", &acbs), field(b"TPLT", &target.to_le_bytes())].concat(),
        )
    }
    let inventory = TemplateFlags::INVENTORY;
    let traits = TemplateFlags::TRAITS;
    let a = RAW;
    let b = RAW + 1;
    let c = RAW + 2;
    let list = RAW + 3;
    let ix = index(
        b"LVLN",
        &lvlo(a, 1, 1),
        &[
            actor(a, traits, list),
            record(b"LVLN", 0, list, &lvlo(b, 1, 1)),
            actor(b, inventory, c),
            record(b"NPC_", 0, c, &[]),
        ]
        .concat(),
    );
    assert_eq!(outcomes(&ix, 0x900).unwrap().values, [GLOBAL, GLOBAL + 1]);
    for (id, category, expected) in [
        (GLOBAL, inventory, GLOBAL),
        (GLOBAL, traits, GLOBAL + 1),
        (GLOBAL + 1, inventory, GLOBAL + 2),
        (GLOBAL + 1, traits, GLOBAL + 1),
    ] {
        let sources = actor_sources(&ix, id, category).unwrap();
        assert_eq!(sources.values, [expected]);
        assert!(sources.issues.is_empty(), "{:?}", sources.issues);
    }
    for (target, tail, expected, issue) in [
        (c, record(b"NPC_", 0, c, &[]), GLOBAL + 2, None),
        (a, vec![], GLOBAL + 1, Some("cycle")),
        (c, vec![], GLOBAL + 1, Some("FE000903")),
        (
            c,
            record(b"NPC_", 0, c, &field(b"ACBS", &[0])),
            GLOBAL + 1,
            Some("ACBS"),
        ),
    ] {
        let ix = index(
            b"LVLN",
            &lvlo(a, 1, 1),
            &[actor(a, traits, b), actor(b, traits, target), tail].concat(),
        );
        let sources = actor_sources(&ix, GLOBAL, traits).unwrap();
        assert_eq!(sources.values, [expected]);
        assert_eq!(sources.issues.len(), usize::from(issue.is_some()));
        if let Some(issue) = issue {
            assert!(sources.issues[0].contains(issue));
        }
        assert_eq!(outcomes(&ix, 0x900).unwrap().values, [GLOBAL]);
    }
}

#[test]
fn armor_masks_enchantment_and_optional_legacy_type() {
    for (tag, tail, ty) in [
        (b"BOD2", 1u32.to_le_bytes().to_vec(), Some(ArmorType::Heavy)),
        (b"BODT", vec![0x10, 0, 0, 0], None),
        (
            b"BODT",
            [0x10u32.to_le_bytes(), 2u32.to_le_bytes()].concat(),
            Some(ArmorType::Clothing),
        ),
    ] {
        let mask = 0x80000005u32;
        let body = [mask.to_le_bytes().as_slice(), &tail].concat();
        let fields = [
            field(b"DATA", &[0; 8]),
            field(b"DNAM", &[0; 4]),
            field(tag, &body),
            field(b"EAMT", &501u16.to_le_bytes()),
        ]
        .concat();
        let LootKind::Item(i) = read(&index(b"ARMO", &fields, &[]), 0x900).unwrap().kind else {
            panic!()
        };
        let ItemDetails::Armor {
            body,
            enchantment_capacity,
            ..
        } = i.details
        else {
            panic!()
        };
        assert_eq!(
            body,
            Some(ArmorBody {
                slots: mask,
                armor_type: ty
            })
        );
        assert_eq!(enchantment_capacity, Some(501));
    }
}

#[test]
fn faction_crime_values_preserve_complete_suffix_fields_only() {
    let mut data = vec![1, 0];
    for n in [60000u16, 250, 5, 25, 0x1234] {
        data.extend(n.to_le_bytes());
    }
    data.extend(0.5f32.to_le_bytes());
    data.extend(99u16.to_le_bytes());
    data.extend(1000u16.to_le_bytes());
    for len in [12, 16, 18, 20] {
        let LootKind::Faction(f) = read(&index(b"FACT", &field(b"CRVA", &data[..len]), &[]), 0x900)
            .unwrap()
            .kind
        else {
            panic!()
        };
        assert_eq!(
            f.crime,
            Some(CrimeValues {
                arrest: true,
                attack_on_sight: false,
                murder: 60000,
                assault: 250,
                trespass: 5,
                pickpocket: 25,
                unknown: 0x1234,
                steal_multiplier: (len >= 16).then_some(0.5),
                escape: (len >= 18).then_some(99),
                werewolf: (len == 20).then_some(1000)
            })
        );
    }
}

#[test]
fn reference_owner_overrides_the_winning_cells_owner_and_rank() {
    let p = Profile::new();
    let child = group(
        0x900,
        kiln_formats::esm::G_CELL_CHILDREN,
        &[
            record(b"REFR", 0, 0x911, &[]),
            record(b"ACHR", 0, 0x912, &field(b"XOWN", &0x905u32.to_le_bytes())),
        ]
        .concat(),
    );
    p.plugin(
        "Skyrim.esm",
        1,
        &[],
        &[record(b"CELL", 0, 0x900, &[]), child].concat(),
    );
    p.plugin(
        "Small.esl",
        0x281,
        &["Skyrim.esm"],
        &record(
            b"CELL",
            0,
            0x900,
            &[
                field(b"XOWN", &RAW.to_le_bytes()),
                field(b"XRNK", &(-2i32).to_le_bytes()),
            ]
            .concat(),
        ),
    );
    let ix = MergedIndex::build(&p.order("*Small.esl")).unwrap();
    for (id, owner, rank) in [(0x911, GLOBAL, Some(-2)), (0x912, 0x905, None)] {
        let LootKind::Placed(r) = read(&ix, id).unwrap().kind else {
            panic!()
        };
        assert_eq!(r.cell, Some(0x900));
        assert_eq!(
            r.effective_ownership(&ix).unwrap(),
            Ownership {
                owner: Some(owner),
                faction_rank: rank
            }
        );
    }
}

#[test]
fn lock_levels_flags_and_book_string_tables_remain_distinguishable() {
    for (raw, level) in [
        (1, LockLevel::Novice),
        (25, LockLevel::Apprentice),
        (50, LockLevel::Adept),
        (75, LockLevel::Expert),
        (100, LockLevel::Master),
        (255, LockLevel::NeedsKey),
        (42, LockLevel::Other(42)),
    ] {
        assert_eq!(LockLevel::from(raw), level);
    }
    for b in [0, 1, 2, 4, 8, 0xf0, 0xff] {
        assert_eq!(LockFlags(b).leveled(), b & 4 != 0);
        let f = LeveledFlags(b);
        assert_eq!(
            [
                f.all_levels_at_or_below_player(),
                f.calculate_for_each_item(),
                f.use_all(),
                f.special_loot()
            ],
            [1, 2, 4, 8].map(|bit| b & bit != 0)
        );
        let f = BookFlags(b);
        assert_eq!(
            [
                f.teaches_skill(),
                f.cannot_be_taken(),
                f.teaches_spell(),
                f.has_been_read()
            ],
            [1, 2, 4, 8].map(|bit| b & bit != 0)
        );
    }
    let fields = [
        field(b"FULL", &RAW.to_le_bytes()),
        field(b"DESC", &RAW.to_le_bytes()),
        field(b"CNAM", &RAW.to_le_bytes()),
        field(b"DATA", &[0; 16]),
    ]
    .concat();
    let r = read(&index(b"BOOK", &fields, &[]), 0x900).unwrap();
    let localized = |table| {
        Some(Text::Localized {
            contributor: 1,
            id: RAW,
            table,
        })
    };
    assert_eq!(r.name, localized(Table::Strings));
    let LootKind::Item(Item {
        details: ItemDetails::Book {
            text, description, ..
        },
        ..
    }) = r.kind
    else {
        panic!()
    };
    assert_eq!(text, localized(Table::DlStrings));
    assert_eq!(text, description);
}

#[test]
fn short_lvlo_defaults_only_the_omitted_count() {
    for kind in [b"LVLI", b"LVLN"] {
        let head = [&11u16.to_le_bytes()[..], &[0xa5, 0x5a], &RAW.to_le_bytes()].concat();
        let fields = [
            field(b"LVLO", &head),
            field(b"LVLO", &[&head[..], &0u16.to_le_bytes()].concat()),
            lvlo(RAW, 11, 7),
        ]
        .concat();
        let LootKind::Leveled(l) = read(&index(kind, &fields, &[]), 0x900).unwrap().kind else {
            panic!()
        };
        assert_eq!(
            l.entries
                .iter()
                .map(|e| (e.level, e.form, e.count))
                .collect::<Vec<_>>(),
            [1, 0, 7].map(|count| (11, Some(GLOBAL), count))
        );
    }
}

#[test]
fn critical_on_death_depends_only_on_bit_zero_in_both_layouts() {
    for (width, effect_at) in [(16, 12), (24, 16)] {
        for (byte, on_death) in [(0xfe, false), (0xff, true)] {
            let mut critical = vec![0; width];
            critical[8] = byte;
            critical[effect_at..effect_at + 4].copy_from_slice(&RAW.to_le_bytes());
            let fields = [field(b"DATA", &[0; 10]), field(b"CRDT", &critical)].concat();
            let LootKind::Item(Item {
                details:
                    ItemDetails::Weapon {
                        critical: Some(c), ..
                    },
                ..
            }) = read(&index(b"WEAP", &fields, &[]), 0x900).unwrap().kind
            else {
                panic!()
            };
            assert_eq!((c.on_death, c.effect), (on_death, Some(GLOBAL)));
        }
    }
}

#[test]
fn audit_checks_singletons_per_record_and_per_rank_even_when_decoding_fails() {
    let fields = [
        field(b"RNAM", &[0; 4]),
        field(b"MNAM", &[0; 4]),
        field(b"RNAM", &[1; 4]),
        field(b"MNAM", &[1; 4]),
        field(b"MNAM", &[2; 4]),
        field(b"ZZZZ", &[]),
        field(b"DATA", &[0]),
        field(b"DATA", &[0; 4]),
    ]
    .concat();
    let ix = index(b"FACT", &fields, &[]);
    let mut issues = Vec::new();
    assert!(read_audited(&ix, 0x900, |_| Ok(()), |i| issues.push(i)).is_err());
    assert_eq!(
        issues,
        [
            TagIssue::Repeated(*b"MNAM"),
            TagIssue::Unknown(*b"ZZZZ"),
            TagIssue::Repeated(*b"DATA")
        ]
    );
}

#[test]
fn leveled_ordinals_include_unreadable_entries_but_exclude_their_extra_fields() {
    for tag in [b"LVLI", b"LVLN"] {
        let fields = [
            field(b"LLCT", &[5]),
            lvlo(RAW, 1, 1),
            field(b"LVLO", &[0; 3]),
            field(b"COED", &[0; 12]),
            lvlo(0, 2, 1),
            lvlo(0x0100_1901, 3, 1), // object exceeds the light plugin's 12-bit range
            field(b"COED", &[0; 12]),
            lvlo(RAW, 4, 1),
        ]
        .concat();
        let r = read(&index(tag, &fields, &[]), 0x900).unwrap();
        let LootKind::Leveled(l) = r.kind else {
            panic!()
        };
        assert_eq!(r.issues.len(), 2);
        assert_eq!(
            l.entries
                .iter()
                .map(|e| (e.ordinal, e.form))
                .collect::<Vec<_>>(),
            [(0, Some(GLOBAL)), (2, None), (4, Some(GLOBAL))]
        );
    }
}

#[test]
fn malformed_entries_and_counts_report_issues_but_truncated_framing_fails() {
    for (bad, message) in [
        (field(b"LVLO", &[0; 11]), "LVLO has 11 bytes"),
        (field(b"LLCT", &[0]), "LLCT declares 0 entries"),
        (field(b"COED", &[0; 12]), "COED without preceding LVLO"),
    ] {
        let fields = [bad, lvlo(RAW, 1, 1)].concat();
        let r = read(&index(b"LVLI", &fields, &[]), 0x900).unwrap();
        assert!(r.issues.iter().any(|s| s.contains(message)));
        assert!(
            matches!(r.kind,LootKind::Leveled(l) if l.entries.len()==1 && l.entries[0].form==Some(GLOBAL))
        );
    }
    assert!(read(
        &index(b"LVLI", &[lvlo(0, 1, 1), vec![1]].concat(), &[]),
        0x900
    )
    .is_err());
}

#[test]
fn bad_owners_counts_and_dead_targets_preserve_the_other_outcomes() {
    let fields = [
        field(b"LLCT", &[9]),
        lvlo(RAW, 1, 1),
        field(
            b"COED",
            &[
                RAW.to_le_bytes(),
                0xdeadbeefu32.to_le_bytes(),
                0.5f32.to_le_bytes(),
            ]
            .concat(),
        ),
        lvlo(RAW + 1, 1, 1),
        lvlo(RAW + 2, 1, 1),
        lvlo(RAW + 3, 1, 1),
    ]
    .concat();
    let siblings = [
        record(b"MISC", 0, RAW, &[]),
        record(b"WEAP", kiln_formats::esm::REC_DELETED, RAW + 2, &[]),
        record(b"BOOK", 0, RAW + 3, &[]),
    ]
    .concat();
    let ix = index(b"LVLI", &fields, &siblings);
    let r = read(&ix, 0x900).unwrap();
    let LootKind::Leveled(l) = r.kind else {
        panic!()
    };
    assert_eq!(
        l.entries[0].extra.as_ref().unwrap().requirement,
        OwnerRequirement::Unknown(0xdeadbeef)
    );
    let walk = outcomes(&ix, 0x900).unwrap();
    assert_eq!(walk.values, [GLOBAL, GLOBAL + 3]);
    for clue in ["LLCT declares", "owner FE000901", "FE000902", "FE000903"] {
        assert!(
            walk.issues.iter().any(|s| s.contains(clue)),
            "{clue}: {:?}",
            walk.issues
        );
    }
}

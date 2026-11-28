#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;
use fixture::{group, record};
use kiln_formats::esm::{actor::*, loot, MergedIndex, G_TOP};
use profile::{field, Profile};

const ACTOR: u32 = 0x900;
const RAW: u32 = 0x0100_0901;
const TARGET: u32 = 0xfe00_0901;

// The winner belongs to the master but its payload is supplied by a light plugin.
fn winner(fields: &[u8], targets: &[(&[u8; 4], u32)]) -> MergedIndex {
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &record(b"NPC_", 0, ACTOR, &[]));
    let mut rows = group(
        u32::from_le_bytes(*b"NPC_"),
        G_TOP,
        &record(b"NPC_", 1 << 29, ACTOR, fields),
    );
    for &(tag, raw) in targets {
        rows.extend(group(
            u32::from_le_bytes(*tag),
            G_TOP,
            &record(tag, 0, raw, &[]),
        ));
    }
    profile.plugin("Roster.esl", 0x281, &["Skyrim.esm"], &rows);
    MergedIndex::build(&profile.order("*Roster.esl")).unwrap()
}

#[test]
fn actor_npc_reads_acbs_ai_skills_face_and_the_winners_links() {
    let mut acbs = (npc_flags::UNIQUE | npc_flags::PC_LEVEL_MULT)
        .to_le_bytes()
        .to_vec();
    for value in [
        -6i16,
        7,
        1250,
        5,
        40,
        105,
        -3,
        loot::TemplateFlags::AI_PACKAGES as i16,
        -10,
        50,
    ] {
        acbs.extend(value.to_le_bytes());
    }
    let mut ai = vec![2, 4, 62, 3, 6, 1, 1, 0];
    for r in [500u32, 75, 12] {
        ai.extend(r.to_le_bytes());
    }
    let mut skills: Vec<u8> = (1..=36).collect();
    for a in [80u16, 90, 100, 0] {
        skills.extend(a.to_le_bytes());
    }
    skills.extend(99.5f32.to_le_bytes());
    skills.extend([2, 0, 0, 0]);
    let mut fields = [
        field(b"EDID", b"RosterFixture\0"),
        field(b"FULL", &71u32.to_le_bytes()),
        field(b"SHRT", &72u32.to_le_bytes()),
        field(b"ACBS", &acbs),
        field(b"AIDT", &ai),
        field(b"DNAM", &skills),
        field(b"NAM6", &1.125f32.to_le_bytes()),
        field(b"NAM7", &75.0f32.to_le_bytes()),
        field(b"NAM9", &[0; 76]),
        field(
            b"NAMA",
            &[
                1u32.to_le_bytes(),
                (-1i32).to_le_bytes(),
                2u32.to_le_bytes(),
                3u32.to_le_bytes(),
            ]
            .concat(),
        ),
        field(b"TINI", &7u16.to_le_bytes()),
        field(b"TINC", &[1, 2, 3, 4]),
        field(b"TINV", &50u32.to_le_bytes()),
        field(b"TIAS", &(-2i16).to_le_bytes()),
        field(b"TINI", &8u16.to_le_bytes()),
        field(b"PKID", &RAW.to_le_bytes()),
        field(b"PKID", &0u32.to_le_bytes()),
    ]
    .concat();
    let targets: &[(&[u8; 4], &[u8; 4])] = &[
        (b"RNAM", b"RACE"),
        (b"CNAM", b"CLAS"),
        (b"VTCK", b"VTYP"),
        (b"ZNAM", b"CSTY"),
        (b"CRIF", b"FACT"),
        (b"SPLO", b"SHOU"),
        (b"DOFT", b"OTFT"),
        (b"SOFT", b"OTFT"),
        (b"WNAM", b"ARMO"),
        (b"PNAM", b"HDPT"),
        (b"HCLF", b"CLFM"),
        (b"FTST", b"TXST"),
        (b"KWDA", b"KYWD"),
    ];
    let mut siblings = vec![(b"PACK", RAW)];
    for (i, &(field_tag, target_tag)) in targets.iter().enumerate() {
        let raw = RAW + 1 + i as u32;
        fields.extend(field(field_tag, &raw.to_le_bytes()));
        siblings.push((target_tag, raw));
    }
    fields.extend(field(
        b"SNAM",
        &[(RAW + 5).to_le_bytes(), [254, 0, 0, 0]].concat(),
    ));
    fields.extend(field(
        b"PRKR",
        &[(RAW + 14).to_le_bytes(), [4, 0, 0, 0]].concat(),
    ));
    siblings.push((b"PERK", RAW + 14));
    let ix = winner(&fields, &siblings);
    let decoded = npc(&ix, ACTOR).unwrap();
    assert!(
        decoded.audit.damaged.is_empty(),
        "{:?}",
        decoded.audit.damaged
    );
    assert!(
        decoded.audit.issues.is_empty(),
        "{:?}",
        decoded.audit.issues
    );
    assert!(decoded.audit.missing.is_empty());
    let npc = decoded.value;
    assert_eq!(npc.record_flags, 1 << 29);
    assert!(npc.is_unique());
    let config = npc.configuration.unwrap();
    assert_eq!(
        (config.level, config.calc_min, config.calc_max),
        (NpcLevel::PlayerMultiplier(1250), 5, 40)
    );
    assert_eq!(
        (
            config.health_offset,
            config.magicka_offset,
            config.stamina_offset
        ),
        (-10, -6, 7)
    );
    assert_eq!(
        (
            config.speed_multiplier,
            config.disposition_base,
            config.bleedout_override
        ),
        (105, -3, 50)
    );
    assert_eq!(npc.template_flags.0, loot::TemplateFlags::AI_PACKAGES);
    assert_eq!(npc.packages, vec![Some(TARGET), None]);
    let ai = npc.ai.unwrap();
    assert_eq!(
        (ai.aggression, ai.confidence, ai.morality),
        (
            Aggression::VeryAggressive,
            Confidence::Foolhardy,
            Morality::NoCrime
        )
    );
    assert_eq!(
        (ai.energy, ai.mood, ai.assistance),
        (62, Mood::Puzzled, Assistance::Allies)
    );
    assert_eq!(
        (ai.warn_radius, ai.warn_attack_radius, ai.attack_radius),
        (500, 75, 12)
    );
    let s = npc.skills.unwrap();
    assert_eq!(
        (
            s.values[17],
            s.offsets[0],
            s.health,
            s.magicka,
            s.stamina,
            s.far_away_model_distance,
            s.geared_up_weapons
        ),
        (18, 19, 80, 90, 100, 99.5, 2)
    );
    let links = [
        npc.race,
        npc.class,
        npc.voice,
        npc.combat_style,
        npc.crime_faction,
        npc.spells[0],
        npc.default_outfit,
        npc.sleep_outfit,
        npc.worn_armour,
        npc.head_parts[0],
        npc.hair_colour,
        npc.face_texture_set,
        npc.keywords[0],
    ];
    for (i, id) in links.iter().enumerate() {
        assert_eq!(*id, Some(TARGET + 1 + i as u32));
    }
    assert_eq!(
        (npc.factions[0].faction, npc.factions[0].rank),
        (npc.crime_faction, -2)
    );
    assert_eq!(
        (npc.perks[0].perk, npc.perks[0].rank),
        (Some(TARGET + 14), 4)
    );
    assert_eq!(
        npc.name,
        Some(loot::Text::Localized {
            contributor: 1,
            table: loot::Table::Strings,
            id: 71
        })
    );
    assert_eq!(
        npc.short_name,
        Some(loot::Text::Localized {
            contributor: 1,
            table: loot::Table::Strings,
            id: 72
        })
    );
    assert_eq!((npc.weight, npc.height), (Some(75.0), Some(1.125)));
    assert_eq!(
        npc.face_parts.unwrap(),
        FaceParts {
            nose: 1,
            unknown: -1,
            eyes: 2,
            mouth: 3
        }
    );
    assert_eq!(npc.face_morph.unwrap().values, [0.0; 18]);
    assert_eq!(
        npc.tints[0],
        TintLayer {
            index: 7,
            color_rgba: Some([1, 2, 3, 4]),
            interpolation: Some(50),
            preset: Some(-2)
        }
    );
    assert_eq!(
        npc.tints[1],
        TintLayer {
            index: 8,
            ..Default::default()
        }
    );
}

#[test]
fn actor_npc_damaged_entries_and_unknown_ai_leave_neighbours_readable() {
    let mut ai = [0; 20];
    ai[0] = 247;
    let fields = [
        field(b"AIDT", &ai),
        field(b"ZZZZ", &[0x51, 0x73]),
        field(b"SNAM", &[RAW.to_le_bytes(), [3, 0, 0, 0]].concat()),
        field(b"SNAM", &[9]),
        field(b"SNAM", &[RAW.to_le_bytes(), [7, 0, 0, 0]].concat()),
        field(
            b"CNTO",
            &[(RAW + 1).to_le_bytes(), (-2i32).to_le_bytes()].concat(),
        ),
        field(
            b"COED",
            &[
                RAW.to_le_bytes(),
                (-3i32).to_le_bytes(),
                0.5f32.to_le_bytes(),
            ]
            .concat(),
        ),
        field(b"PRKR", &[1]),
        field(b"PRKR", &[(RAW + 2).to_le_bytes(), [6, 0, 0, 0]].concat()),
        field(b"TINI", &1u16.to_le_bytes()),
        field(b"TINI", &[9]),
        field(b"TINC", &[1, 2, 3, 4]),
        field(b"TINI", &6u16.to_le_bytes()),
        field(b"TINC", &[4, 3, 2, 1]),
    ]
    .concat();
    let ix = winner(
        &fields,
        &[(b"FACT", RAW), (b"MISC", RAW + 1), (b"PERK", RAW + 2)],
    );
    let output = npc(&ix, ACTOR).unwrap();
    let a = output.audit;
    assert!(a
        .unknown
        .iter()
        .any(|e| &e.tag == b"AIDT" && e.bytes == [247]));
    assert!(a
        .unclassified
        .iter()
        .any(|e| &e.tag == b"ZZZZ" && e.bytes == [0x51, 0x73]));
    assert!(a
        .damaged
        .iter()
        .any(|e| &e.tag == b"SNAM" && e.bytes == [9]));
    assert!(a
        .damaged
        .iter()
        .any(|e| &e.tag == b"PRKR" && e.bytes == [1]));
    let npc = output.value;
    assert_eq!(
        npc.factions.iter().map(|f| f.rank).collect::<Vec<_>>(),
        [3, 7]
    );
    assert_eq!(npc.ai.unwrap().aggression, Aggression::Unknown(247));
    assert_eq!(npc.inventory[0].item, Some(TARGET + 1));
    assert_eq!(npc.inventory[0].count, -2);
    assert_eq!(
        npc.inventory[0].extra.as_ref().unwrap().requirement,
        loot::OwnerRequirement::Rank(-3)
    );
    assert_eq!(
        npc.perks,
        vec![PerkRank {
            perk: Some(TARGET + 2),
            rank: 6
        }]
    );
    assert_eq!(npc.tints[0].color_rgba, None);
    assert_eq!(npc.tints[1].color_rgba, Some([4, 3, 2, 1]));
}

#[test]
fn actor_npc_preserves_loots_skipped_inventory_and_unresolved_owner_union() {
    let unknown = 0xa56f_4258u32;
    let fields = [
        field(b"CNTO", &[7, 9]),
        field(b"CNTO", &[RAW.to_le_bytes(), 3i32.to_le_bytes()].concat()),
        field(
            b"COED",
            &[
                (RAW + 1).to_le_bytes(),
                unknown.to_le_bytes(),
                0.75f32.to_le_bytes(),
            ]
            .concat(),
        ),
    ]
    .concat();
    let ix = winner(&fields, &[(b"MISC", RAW)]);
    let result = npc(&ix, ACTOR).unwrap();
    assert!(result
        .audit
        .damaged
        .iter()
        .any(|e| &e.tag == b"CNTO" && e.bytes == [7, 9]));
    assert!(result
        .audit
        .unknown
        .iter()
        .any(|e| &e.tag == b"COED" && e.bytes == unknown.to_le_bytes()));
    let entry = &result.value.inventory[0];
    assert_eq!(entry.item, Some(TARGET));
    assert_eq!(
        entry.extra.as_ref().unwrap().requirement,
        loot::OwnerRequirement::Unknown(unknown)
    );
}

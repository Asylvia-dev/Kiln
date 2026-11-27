#[path = "support/order_records.rs"]
#[allow(dead_code)]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use kiln_formats::bsa::Archives;
use kiln_formats::esm::{
    strings::{Strings, Table},
    MergedIndex,
};
use profile::Profile;

fn table(id: u32, text: &[u8], sized: bool) -> Vec<u8> {
    let mut pool = Vec::new();
    if sized {
        pool.extend((text.len() as u32).to_le_bytes());
    }
    pool.extend(text);
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.extend((pool.len() as u32).to_le_bytes());
    bytes.extend(id.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(pool);
    bytes
}

#[test]
fn winning_plugin_localizes_each_field_with_per_key_english_fallback() {
    use std::fs;
    let p = Profile::new();
    let record = fixture::record(b"QUST", 0, 0x800, &[]);
    p.plugin("Skyrim.esm", 0x81, &[], &record);
    p.plugin("Story.esp", 0x80, &["Skyrim.esm"], &record);
    let order = p.order("*Story.esp\n");
    let ix = MergedIndex::build(&order).unwrap();
    let rec = ix.get(0x800).unwrap();
    let assets = Archives::from_load_order(&order).unwrap();
    let dir = order.data_dir().join("Strings");
    fs::create_dir(&dir).unwrap();
    let missing = Strings::load(&ix, &assets, "French").unwrap();
    assert_eq!(missing.lookup(rec, Table::Strings, &9u32.to_le_bytes()).unwrap(), None);
    fs::write(dir.join("Skyrim_English.strings"), table(9, b"base\0", false)).unwrap();
    fs::write(dir.join("Story_English.strings"), table(12, b"\x93yes\x94\0", false)).unwrap();
    let fallback = Strings::load(&ix, &assets, "French").unwrap();
    let quote = fallback
        .text(rec, Table::Strings, &12u32.to_le_bytes())
        .unwrap()
        .unwrap();
    assert_eq!(quote.utf8_or_windows1252(), "“yes”");
    for (kind, ext) in [
        (Table::Strings, "strings"),
        (Table::DlStrings, "dlstrings"),
        (Table::IlStrings, "ilstrings"),
    ] {
        fs::write(
            dir.join(format!("Story_French.{ext}")),
            table(3, b"oui\0", kind != Table::Strings),
        )
        .unwrap();
        fs::write(
            dir.join(format!("Story_English.{ext}")),
            table(9, b"yes\0", kind != Table::Strings),
        )
        .unwrap();
        let strings = Strings::load(&ix, &assets, "French").unwrap();
        assert_eq!(
            strings.lookup(rec, kind, &3u32.to_le_bytes()).unwrap(),
            Some(&b"oui"[..])
        );
        assert_eq!(
            strings.lookup(rec, kind, &9u32.to_le_bytes()).unwrap(),
            Some(&b"yes"[..])
        );
        assert_eq!(strings.lookup(rec, kind, &0u32.to_le_bytes()).unwrap(), None);
        assert_eq!(strings.lookup(rec, kind, &10u32.to_le_bytes()).unwrap(), None);
    }
}

fn override_index(tag: &[u8; 4]) -> (Profile, MergedIndex) {
    let p = Profile::new();
    let record = fixture::record(tag, 0, 0x800, &[]);
    p.plugin("Skyrim.esm", 1, &[], &record);
    p.plugin("Other.esp", 0, &["Skyrim.esm"], &[]);
    p.plugin("Story.esp", 0, &["Skyrim.esm"], &record);
    let ix = MergedIndex::build(&p.order("*Other.esp\n*Story.esp\n")).unwrap();
    (p, ix)
}

#[test]
fn vmad_resolves_object_arrays_in_supplier_and_checks_fragment_boundary() {
    use kiln_formats::esm::script::{Object, Trigger, Value};
    let (_p, ix) = override_index(b"INFO");
    let rec = ix.get(0x800).unwrap();
    let mut vm = vec![5, 0, 2, 0, 1, 0, 1, 0, b'S', 0, 1, 0, 1, 0, b'P', 11, 1, 2, 0, 0, 0];
    vm.extend([0, 0, 4, 0, 1, 8, 0, 1, 0, 0, 255, 255, 0, 0, 0, 0]);
    vm.extend([2, 2, 0, 0, 0, 1, 0, b'S', 1, 0, b'F']);
    let result = ix.vmad(rec, &vm).unwrap();
    assert_eq!(
        result.scripts[0].properties[0].values,
        [
            Value::Object(Object {
                raw: 0x01000801,
                form: Some(0x02000801),
                alias: 4
            }),
            Value::Object(Object {
                raw: 0,
                form: None,
                alias: -1
            })
        ]
    );
    assert_eq!(result.fragments.unwrap().entries[0].trigger, Trigger::End);
    assert!(ix.vmad(rec, &vm[..vm.len() - 1]).is_err());
    vm.push(0);
    assert!(ix.vmad(rec, &vm).is_err());
}

#[test]
fn conditions_resolve_global_and_both_parameter_kinds_and_keep_string_scope() {
    use kiln_formats::esm::condition::{Argument, Comparison, Condition, Operator, RunOn};
    let (_p, ix) = override_index(b"INFO");
    let rec = ix.get(0x800).unwrap();
    let mut bytes = [0u8; 32];
    bytes[0] = 0x64;
    bytes[4..8].copy_from_slice(&0x01000801u32.to_le_bytes());
    bytes[8..10].copy_from_slice(&629u16.to_le_bytes()); // GetVMQuestVariable
    bytes[12..16].copy_from_slice(&0x01000802u32.to_le_bytes());
    bytes[20] = 5;
    bytes[28] = 3;
    let (c, n) = ix
        .condition(rec, &[(*b"CTDA", &bytes), (*b"CIS2", b"phase\0"), (*b"NEXT", &[])])
        .unwrap();
    let Condition::Known(c) = c else {
        panic!("expected known CTDA")
    };
    assert_eq!(n, 2);
    assert_eq!(c.operator, Operator::GreaterEqual);
    assert_eq!(c.comparison, Comparison::Global(Some(0x02000801)));
    assert_eq!(c.parameters[0].value, Argument::Form(Some(0x02000802)));
    assert_eq!(c.parameters[1].value, Argument::Variable);
    assert_eq!(c.parameters[1].string.as_deref(), Some("phase"));
    assert_eq!(c.run_on, RunOn::QuestAlias(3));
    bytes[0] = 2;
    bytes[8..10].copy_from_slice(&1u16.to_le_bytes());
    let (aliased, _) = ix.condition(rec, &[(*b"CTDA", &bytes)]).unwrap();
    let Condition::Known(aliased) = aliased else {
        panic!("expected known CTDA")
    };
    assert_eq!(aliased.parameters[0].value, Argument::Alias(0x01000802));
}

#[test]
fn quest_groups_conditions_and_resolves_dialogue_scene_and_voice_in_the_winning_file() {
    use fixture::{group, record};
    use kiln_formats::esm::quest::{AliasLink, AliasValue, QuestReader};
    use profile::field;
    use std::fs;
    let p = Profile::new();
    let mut stage = field(b"INDX", &[30, 0, 2, 0]);
    stage.extend(field(b"QSDT", &[1]));
    stage.extend(field(b"CTDA", &[0; 32]));
    stage.extend(field(b"CNAM", b"journal\0"));
    stage.extend(field(b"QOBJ", &[9, 0]));
    stage.extend(field(b"NNAM", b"talk\0"));
    stage.extend(field(b"QSTA", &[2, 0, 0, 0, 1, 0, 0, 0]));
    stage.extend(field(b"CTDA", &[0; 32]));
    stage.extend(field(b"ALST", &2u32.to_le_bytes()));
    // An excess file index normalizes to the contributor's self slot.
    stage.extend(field(b"ALFR", &0x03000999u32.to_le_bytes()));
    stage.extend(field(b"CNTO", &[1, 8, 0, 1, 1, 0, 0, 0]));
    stage.extend(field(b"COED", &[0x10, 8, 0, 1, 0x11, 8, 0, 1, 0, 0, 128, 63]));
    stage.extend(field(b"ALED", &[]));
    let quest = record(b"QUST", 0, 0x801, &stage);
    let mut response = field(
        b"TRDT",
        &[0, 0, 0, 0, 30, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
    );
    response.extend(field(b"NAM1", b"hello\0"));
    let topic = record(b"DIAL", 0, 0x802, &field(b"BNAM", &0x01000803u32.to_le_bytes()));
    let mut dial = topic;
    let mut children = record(b"INFO", 0, 0x804, &response);
    children.extend(record(b"INFO", 0, 0x806, &field(b"DNAM", &0x804u32.to_le_bytes())));
    children.extend(record(b"INFO", 0, 0x807, &field(b"DNAM", &0x807u32.to_le_bytes())));
    dial.extend(group(0x802, 7, &children));
    let mut patch = group(u32::from_le_bytes(*b"DIAL"), 0, &dial);
    patch.extend(quest);
    patch.extend(record(b"NPC_", 0, 0x01000810, &[]));
    patch.extend(record(b"DLBR", 0, 0x01000803, &field(b"SNAM", &0x802u32.to_le_bytes())));
    let mut scene = field(b"HNAM", &[]);
    scene.extend(field(b"CTDA", &[0; 32]));
    scene.extend(field(b"NEXT", &[]));
    scene.extend(field(b"CTDA", &[0; 32]));
    scene.extend(field(b"HNAM", &[]));
    scene.extend(field(b"ALID", &2u32.to_le_bytes()));
    scene.extend(field(b"ANAM", &[0, 0]));
    scene.extend(field(b"DATA", &0x802u32.to_le_bytes()));
    scene.extend(field(b"ANAM", &[]));
    scene.extend(field(b"PNAM", &0x801u32.to_le_bytes()));
    patch.extend(record(b"SCEN", 0, 0x805, &scene));
    let mut original = record(b"DIAL", 0, 0x900, &[]);
    original.extend(group(0x900, 7, &record(b"INFO", 0, 0x804, &[])));
    p.plugin("Skyrim.esm", 1, &[], &group(u32::from_le_bytes(*b"DIAL"), 0, &original));
    p.plugin("Other.esp", 0, &["Skyrim.esm"], &[]);
    p.plugin("Story.esp", 0, &["Skyrim.esm"], &patch);
    let order = p.order("*Other.esp\n*Story.esp\n");
    let dir = order.data_dir().join("Sound/Voice/Skyrim.esm/Actor");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("topic_00000804_1.fuz"), []).unwrap();
    let ix = MergedIndex::build(&order).unwrap();
    let reader = QuestReader::new(&ix, &Archives::from_load_order(&order).unwrap(), "English").unwrap();
    let q = reader.quest(0x801).unwrap();
    assert_eq!(q.stages[0].logs[0].conditions.len(), 1);
    assert_eq!(q.stages[0].logs[0].journal.as_deref(), Some(b"journal".as_slice()));
    assert_eq!(q.objectives[0].targets[0].target, 2);
    assert_eq!(q.objectives[0].targets[0].conditions.len(), 1);
    assert_eq!(q.clamped_links, [(0x03000999, 0x02000999)]);
    assert!(matches!(
        q.aliases[0].fields[2].value,
        AliasValue::InventoryExtra {
            owner: Some(0x02000810),
            rule: kiln_formats::esm::quest::OwnershipRule::Global(Some(0x02000811)),
            ..
        }
    ));
    assert!(matches!(
        q.aliases[0].fields[0].value,
        AliasValue::Form(AliasLink::ForcedReference, Some(0x02000999))
    ));
    let info = reader.info(0x804).unwrap();
    assert_eq!(info.topic, Some(0x802)); // Moved by the winning override.
    let (chain, source) = reader.response_source(0x806).unwrap();
    assert_eq!(chain, [0x804]);
    assert_eq!(source.responses[0].voice_paths, info.responses[0].voice_paths);
    assert!(reader.response_source(0x807).is_err());
    let topic = reader.topic(info.topic.unwrap()).unwrap();
    assert_eq!(reader.branch(topic.branch.unwrap()).unwrap().starting_topic, info.topic);
    assert_eq!(info.responses[0].intensity, 30);
    assert_eq!(
        info.responses[0].voice_paths,
        [r"sound\voice\skyrim.esm\actor\topic_00000804_1.fuz"]
    );
    let s = reader.scene(0x805).unwrap();
    assert_eq!(s.quest, Some(0x801));
    assert_eq!(s.phases[0].completion.len(), s.phases[0].start.len());
    assert_eq!(s.actions[0].topic, Some(info.topic));
}

#[test]
fn reader_preserves_unknown_fields_and_continues_at_the_next_boundary() {
    use kiln_formats::esm::{condition::Condition, quest::QuestReader, script::Value};
    use profile::field;
    let p = Profile::new();
    let mut unknown = [0u8; 32];
    unknown[0] = 7 << 5;
    unknown[8..10].copy_from_slice(&65535u16.to_le_bytes());
    unknown[20] = 12;
    let mut fields = field(b"CTDA", &unknown);
    fields.extend(field(b"CIS1", b"argument"));
    fields.extend(field(b"CTDA", &[9; 19]));
    fields.extend(field(b"MODX", &[1, 2, 3]));
    fields.extend(field(b"VMAD", &[3, 0, 2, 0, 0xaa]));
    fields.extend(field(b"FULL", &1u32.to_le_bytes()));
    p.plugin("Skyrim.esm", 0x81, &[], &fixture::record(b"QUST", 0, 0x800, &fields));
    let order = p.order("");
    let dir = order.data_dir().join("Strings");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("Skyrim_French.strings"), [1, 2]).unwrap();
    std::fs::write(dir.join("Skyrim_English.strings"), table(1, b"fallback\0", false)).unwrap();
    let ix = MergedIndex::build(&order).unwrap();
    let reader = QuestReader::new(&ix, &Archives::from_load_order(&order).unwrap(), "French").unwrap();
    let q = reader.quest(0x800).unwrap();
    assert_eq!(q.name.as_deref(), Some(b"fallback".as_slice()));
    assert!(reader
        .strings
        .issues
        .iter()
        .any(|s| s.contains("Skyrim_French.strings")));
    assert_eq!(q.unlisted, [(*b"MODX", vec![1, 2, 3])]);
    assert_eq!(
        q.scripts.as_ref().unwrap().opaque_tail.as_ref().unwrap().1,
        [3, 0, 2, 0, 0xaa]
    );
    assert!(matches!(&q.dialogue_conditions[..], [
        Condition::Unknown { bytes, strings, issues },
        Condition::Unknown { bytes: short, .. }
    ] if bytes == &unknown && strings == &[(*b"CIS1", b"argument".to_vec())] && issues.len()==3 && short==&[9;19]));
    let (_p, ix) = override_index(b"INFO");
    let rec = ix.get(0x800).unwrap();
    let vm = ix
        .vmad(
            rec,
            &[5, 0, 2, 0, 1, 0, 1, 0, b'S', 0, 2, 0, 1, 0, b'P', 88, 1, 7, 8, 9],
        )
        .unwrap();
    assert_eq!(vm.scripts[0].properties[0].values, [Value::UnknownTail(vec![7, 8, 9])]);
    let vm = ix.vmad(rec, &[5, 0, 2, 0, 0, 0, 2, 0x80, 15]).unwrap();
    assert_eq!(vm.opaque_tail.unwrap().1, [2, 0x80, 15]);
}

fn with_reader(tag: &[u8; 4], fields: &[u8], check: impl FnOnce(&kiln_formats::esm::quest::QuestReader)) {
    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &fixture::record(tag, 0, 0x800, fields));
    let order = p.order("");
    let ix = MergedIndex::build(&order).unwrap();
    let reader =
        kiln_formats::esm::quest::QuestReader::new(&ix, &Archives::from_load_order(&order).unwrap(), "English")
            .unwrap();
    check(&reader);
}

#[test]
fn action_timer_uses_snam_after_end_phase_even_without_start_phase() {
    use profile::field;
    let mut fields = Vec::new();
    for start in [None, Some(4u32)] {
        fields.extend(field(b"ANAM", &2u16.to_le_bytes()));
        fields.extend(field(b"LNAM", &[3, 1, 4, 1]));
        if let Some(start) = start {
            fields.extend(field(b"SNAM", &start.to_le_bytes()));
        }
        fields.extend(field(b"ENAM", &9u32.to_le_bytes()));
        fields.extend(field(b"SNAM", &2.5f32.to_le_bytes()));
        fields.extend(field(b"ANAM", &[]));
    }
    with_reader(b"SCEN", &fields, |r| {
        let scene = r.scene(0x800).unwrap();
        assert_eq!(scene.actions[0].start, None);
        assert_eq!(scene.actions[1].start, Some(4));
        for action in &scene.actions {
            assert_eq!(action.seconds, Some(2.5));
            assert_eq!(action.end, Some(9));
            assert_eq!(action.lnam.as_deref(), Some([3, 1, 4, 1].as_slice()));
        }
    });
}

#[test]
fn repeated_scalars_are_reported_without_merging_distinct_scopes() {
    use profile::field;
    let mut fields = Vec::new();
    for n in 0..2 {
        for (tag, bytes) in [
            (b"EDID", &[b'Q', 0][..]),
            (b"FULL", b"Quest"),
            (b"DNAM", &[0; 12]),
            (b"VMAD", &[5, 0, 2, 0, 0, 0]),
        ] {
            fields.extend(field(tag, bytes));
        }
        fields.extend(field(b"INDX", &[n, 0, 0, 0]));
        fields.extend(field(b"QSDT", &[0]));
        fields.extend(field(b"CNAM", b"log"));
    }
    with_reader(b"QUST", &fields, |r| {
        let q = r.quest(0x800).unwrap();
        for tag in ["EDID", "FULL", "DNAM", "VMAD"] {
            assert!(q.issues.iter().any(|s| s.contains(tag)));
        }
        assert!(!q.issues.iter().any(|s| s.contains("CNAM")));
    });
    let mut fields = field(b"DATA", &[1, 0, 0, 0]);
    fields.extend(field(b"DATA", &[2, 0, 0, 0]));
    with_reader(b"DIAL", &fields, |r| {
        let t = r.topic(0x800).unwrap();
        assert_eq!(t.flags, 2);
        assert!(t.issues.iter().any(|s| s.contains("DATA")));
    });
}

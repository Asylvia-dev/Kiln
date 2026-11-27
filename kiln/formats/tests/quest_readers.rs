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
    fs::write(dir.join("Skyrim_English.strings"), table(9, b"base\0", false)).unwrap();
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
                form: Some(0x02000801),
                alias: 4
            }),
            Value::Object(Object { form: None, alias: -1 })
        ]
    );
    assert_eq!(result.fragments.unwrap().entries[0].trigger, Trigger::End);
    assert!(ix.vmad(rec, &vm[..vm.len() - 1]).is_err());
    vm.push(0);
    assert!(ix.vmad(rec, &vm).is_err());
}

#[test]
fn conditions_resolve_global_and_both_parameter_kinds_and_keep_string_scope() {
    use kiln_formats::esm::condition::{Argument, Comparison, Operator, RunOn};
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
    stage.extend(field(b"ALFR", &0x01000999u32.to_le_bytes()));
    stage.extend(field(b"ALED", &[]));
    let quest = record(b"QUST", 0, 0x801, &stage);
    let mut response = field(
        b"TRDT",
        &[0, 0, 0, 0, 30, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
    );
    response.extend(field(b"NAM1", b"hello\0"));
    let topic = record(b"DIAL", 0, 0x802, &field(b"BNAM", &0x01000803u32.to_le_bytes()));
    let mut dial = topic.clone();
    dial.extend(group(0x802, 7, &record(b"INFO", 0, 0x804, &response)));
    let mut patch = group(u32::from_le_bytes(*b"DIAL"), 0, &dial);
    patch.extend(quest);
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
    p.plugin("Skyrim.esm", 1, &[], &[]);
    p.plugin("Other.esp", 0, &["Skyrim.esm"], &[]);
    p.plugin("Story.esp", 0, &["Skyrim.esm"], &patch);
    let order = p.order("*Other.esp\n*Story.esp\n");
    let dir = order.data_dir().join("sound/voice/skyrim.esm/actor");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("topic_00000804_1.fuz"), []).unwrap();
    let ix = MergedIndex::build(&order).unwrap();
    let reader = QuestReader::new(&ix, &Archives::from_load_order(&order).unwrap(), "English").unwrap();
    let q = reader.quest(0x801).unwrap();
    assert_eq!(q.stages[0].logs[0].conditions.len(), 1);
    assert_eq!(q.stages[0].logs[0].journal.as_deref(), Some(b"journal".as_slice()));
    assert_eq!(q.objectives[0].targets[0].target, 2);
    assert_eq!(q.objectives[0].targets[0].conditions.len(), 1);
    assert!(matches!(
        q.aliases[0].fields[0].value,
        AliasValue::Form(AliasLink::ForcedReference, Some(0x02000999))
    ));
    let info = reader.info(0x804).unwrap();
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

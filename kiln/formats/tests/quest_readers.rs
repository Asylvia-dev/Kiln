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

#[test]
fn named_flags_reset_interval_and_empty_property_array_follow_the_disk_fields() {
    use fixture::{group, record};
    use kiln_formats::esm::{
        condition::flags as condition_flags,
        quest::{flags, QuestReader},
        script::PropertyType,
    };
    use profile::field;
    let p = Profile::new();
    let quest = record(b"QUST", 0, 0x800, &field(b"INDX", &[10, 0, 0x8e, 0]));
    let mut topic = record(b"DIAL", 0, 0x801, &[]);
    let mut payload = field(b"ENAM", &[0x05, 0, 0x55, 0x05]);
    // One script, one empty Object[] property.
    payload.extend(field(
        b"VMAD",
        &[5, 0, 2, 0, 1, 0, 1, 0, b'S', 0, 1, 0, 1, 0, b'P', 11, 1, 0, 0, 0, 0],
    ));
    let mut infos = record(b"INFO", 0, 0x802, &payload);
    infos.extend(record(b"INFO", 0, 0x803, &field(b"ENAM", &[0, 0, 0xff, 0xff])));
    topic.extend(group(0x801, 7, &infos));
    let mut records = group(u32::from_le_bytes(*b"DIAL"), 0, &topic);
    records.extend(quest);
    p.plugin("Skyrim.esm", 1, &[], &records);
    let ix = MergedIndex::build(&p.order("")).unwrap();
    let reader = QuestReader::new(&ix, &Archives::from_load_order(ix.order()).unwrap(), "English").unwrap();
    let quest = reader.quest(0x800).unwrap();
    assert_eq!(
        quest.stages[0].flags,
        0x80 | flags::stage::START_UP | flags::stage::SHUT_DOWN | flags::stage::KEEP_INSTANCE
    );
    assert_eq!(condition_flags::OR | condition_flags::SWAP_SUBJECT_AND_TARGET, 0x11);
    let info = reader.info(0x802).unwrap();
    assert_eq!(info.flags, flags::info::GOODBYE | flags::info::SAY_ONCE);
    assert_eq!(info.reset_hours_raw, 1365);
    assert_eq!(info.reset_hours(), 24.0 * 1365.0 / f32::from(u16::MAX));
    let full_day = reader.info(0x803).unwrap();
    assert_eq!(full_day.reset_hours_raw, u16::MAX);
    assert_eq!(full_day.reset_hours(), 24.0);
    let property = &info.scripts.as_ref().unwrap().scripts[0].properties[0];
    assert_eq!(property.kind, PropertyType::ObjectArray);
    assert!(property.values.is_empty());
    for byte in 0..=u8::MAX {
        assert_eq!(PropertyType::from(byte).raw(), byte);
    }
}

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
    let assets = Archives::from_load_order(&order).unwrap();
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
        let assets = Archives::from_load_order(&order).unwrap();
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
    let with_tail = ix.vmad(rec, &vm).unwrap();
    assert_eq!(with_tail.fragments.unwrap().entries[0].trigger, Trigger::End);
    let (issue, bytes) = with_tail.opaque_tail.unwrap();
    assert!(issue.contains("trailing VMAD"));
    assert_eq!(bytes, [0]);
}

#[test]
fn vmad_keeps_all_four_bytes_of_quest_stage_and_scene_phase_indices() {
    use kiln_formats::esm::script::{phase_flags, Trigger};
    use profile::field;

    let stage = 0x8123_4567u32;
    let mut quest = vec![5, 0, 2, 0, 0, 0, 2, 1, 0, 0, 0]; // One fragment, empty filename.
    quest.extend(stage.to_le_bytes());
    quest.extend(3i32.to_le_bytes()); // Log entry.
    quest.extend([0xab, 1, 0, b'S', 1, 0, b'F', 0, 0]); // Unknown byte, names, zero aliases.
    with_reader(b"QUST", &field(b"VMAD", &quest), |r| {
        let vm = r.quest(0x800).unwrap().scripts.unwrap();
        let fragments = vm.fragments.unwrap();
        assert_eq!(fragments.entries[0].trigger, Trigger::Stage { stage, log: 3 });
    });

    let phase = 0x9234_5678u32;
    let flags = phase_flags::ON_COMPLETION;
    let mut scene = vec![5, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, flags]; // One phase fragment.
    scene.extend(phase.to_le_bytes());
    scene.extend([0xcd, 1, 0, b'S', 1, 0, b'F']); // Unknown byte, script and function names.
    with_reader(b"SCEN", &field(b"VMAD", &scene), |r| {
        let vm = r.scene(0x800).unwrap().scripts.unwrap();
        let fragments = vm.fragments.unwrap();
        assert_eq!(fragments.entries[0].trigger, Trigger::Phase { phase, flags });
    });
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
    assert!(!reader.topic_infos(0x900).contains(&0x804));
    assert!(reader.topic_infos(0x802).contains(&0x804));
    let (chain, source) = reader.response_source(0x806).unwrap();
    assert_eq!(chain, [0x804]);
    assert_eq!(source.responses[0].voice, info.responses[0].voice);
    assert!(reader.response_source(0x807).is_err());
    let topic = reader.topic(info.topic.unwrap()).unwrap();
    assert_eq!(reader.branch(topic.branch.unwrap()).unwrap().starting_topic, info.topic);
    assert_eq!(info.responses[0].intensity, 30);
    assert_eq!(
        info.responses[0]
            .voice
            .recordings
            .iter()
            .flat_map(|file| file.paths())
            .collect::<Vec<_>>(),
        [r"sound\voice\skyrim.esm\actor\topic_00000804_1.fuz"]
    );
    let s = reader.scene(0x805).unwrap();
    assert_eq!(s.quest, Some(0x801));
    assert_eq!(s.phases[0].completion.len(), s.phases[0].start.len());
    assert_eq!(s.actions[0].topic, Some(info.topic));
}

#[test]
fn voice_stems_use_the_quest_topic_and_local_info_even_when_audio_is_missing() {
    use fixture::{group, record};
    use kiln_formats::esm::quest::{QuestReader, VoiceFormats};
    use profile::field;
    use std::fs;

    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &[]);
    p.plugin("Other.esp", 0, &["Skyrim.esm"], &[]);
    let quest = record(b"QUST", 0, 0x01000800, &field(b"EDID", b"MS13"));
    let mut topic = field(b"QNAM", &0x01000800u32.to_le_bytes());
    topic.extend(field(b"EDID", b"ThisIsALongerTopicNameForDialogue"));
    let mut children = record(b"DIAL", 0, 0x01000801, &topic);
    let mut line = [0u8; 24];
    line[12] = 3;
    children.extend(group(
        0x01000801,
        7,
        &record(b"INFO", 0, 0x01000abc, &field(b"TRDT", &line)),
    ));
    let mut records = group(u32::from_le_bytes(*b"DIAL"), 0, &children);
    records.extend(quest);
    p.plugin("Story.esp", 0, &["Skyrim.esm"], &records);

    let order = p.order("*Other.esp\n*Story.esp\n");
    let dir = order.data_dir().join("Sound/Voice/Story.esp/Bard");
    fs::create_dir_all(&dir).unwrap();
    let filename = "ms13_thisisalongertopicnam_00000abc_3";
    for ext in ["WAV", "LiP"] {
        fs::write(dir.join(format!("{filename}.{ext}")), []).unwrap();
    }
    fs::write(dir.join("oldname_00000abc_3.fuz"), []).unwrap();
    let ix = MergedIndex::build(&order).unwrap();
    let reader = QuestReader::new(&ix, &Archives::from_load_order(&order).unwrap(), "English").unwrap();
    let info = reader.info(0x02000abc).unwrap();
    let voice = &info.responses[0].voice;
    let bard = voice.for_voice_type("BaRd");
    assert_eq!(bard.stem, format!(r"sound\voice\story.esp\bard\{filename}"));
    assert_eq!(
        bard.formats,
        VoiceFormats {
            wav: true,
            lip: true,
            ..Default::default()
        }
    );
    let missing = voice.for_voice_type("Priest");
    assert_eq!(missing.stem, format!(r"sound\voice\story.esp\priest\{filename}"));
    assert_eq!(missing.formats, VoiceFormats::default());
}

#[test]
fn topic_infos_replay_pnam_at_load_and_keep_deleted_anchors_out_of_evaluation() {
    use fixture::{group, record};
    use kiln_formats::esm::{quest::QuestReader, REC_DELETED};
    use profile::field;

    fn info(id: u32, flags: u32, prev: Option<u32>) -> Vec<u8> {
        let fields = prev.map(|v| field(b"PNAM", &v.to_le_bytes())).unwrap_or_default();
        record(b"INFO", flags, id, &fields)
    }
    fn topic(children: Vec<u8>, branch: u32) -> Vec<u8> {
        let mut data = record(b"DIAL", 0, 0x900, &field(b"BNAM", &branch.to_le_bytes()));
        data.extend(group(0x900, 7, &children));
        group(u32::from_le_bytes(*b"DIAL"), 0, &data)
    }
    let p = Profile::new();
    let mut base = info(0xb00, 0, None);
    base.extend(info(0xc00, 0, Some(0xb00)));
    base.extend(info(0xa00, 0, Some(0xc00)));
    p.plugin("Skyrim.esm", 1, &[], &topic(base, 0x910));
    let mut patch = info(0xc00, REC_DELETED, Some(0xb00));
    patch.extend(info(0x01000a02, 0, Some(0xc00)));
    patch.extend(info(0x01000a01, 0, Some(0xc00)));
    patch.extend(info(0xa00, 0, Some(0)));
    patch.extend(info(0x01000a03, 0, None));
    p.plugin("Story.esp", 0, &["Skyrim.esm"], &topic(patch, 0x911));
    let order = p.order("*Story.esp\n");
    let ix = MergedIndex::build(&order).unwrap();
    let reader = QuestReader::new(&ix, &Archives::from_load_order(&order).unwrap(), "English").unwrap();
    assert!(reader.dialogue_issues().is_empty());
    assert_eq!(
        reader.topic_infos(0x900),
        &[0xa00, 0xb00, 0x01000a01, 0x01000a02, 0x01000a03]
    );
    assert_eq!(reader.branch_topics(0x911), &[0x900]);
    assert!(reader.branch_topics(0x910).is_empty());
}

#[test]
fn topic_preserves_an_unlinked_override_moves_a_linked_one_and_appends_a_new_info() {
    use fixture::{group, record};
    use kiln_formats::esm::quest::QuestReader;
    use profile::field;

    let topic = 0x900;
    let dial = |infos: Vec<u8>| {
        let mut records = record(b"DIAL", 0, topic, &[]);
        records.extend(group(topic, 7, &infos));
        group(u32::from_le_bytes(*b"DIAL"), 0, &records)
    };
    let [first, middle, moved, last] = [0x901, 0x902, 0x903, 0x904u32];
    let new = 0x01000800;
    let p = Profile::new();
    let base = [first, middle, moved, last]
        .into_iter()
        .flat_map(|id| record(b"INFO", 0, id, &[]))
        .collect();
    p.plugin("Skyrim.esm", 1, &[], &dial(base));
    let mut patch = record(b"INFO", 0, middle, &field(b"EDID", b"Updated"));
    patch.extend(record(b"INFO", 0, moved, &field(b"PNAM", &last.to_le_bytes())));
    patch.extend(record(b"INFO", 0, new, &[]));
    p.plugin("Story.esp", 0, &["Skyrim.esm"], &dial(patch));
    let order = p.order("*Story.esp\n");
    let ix = MergedIndex::build(&order).unwrap();
    let reader = QuestReader::new(&ix, &Archives::from_load_order(&order).unwrap(), "English").unwrap();
    assert_eq!(reader.topic_infos(topic), &[first, middle, last, moved, new]);
    assert_eq!(reader.info(middle).unwrap().editor_id, "Updated");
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
fn repeated_condition_strings_keep_their_bytes_and_the_next_condition() {
    use kiln_formats::esm::condition::Condition;
    use profile::field;
    let mut ctda = [0; 32];
    ctda[8..10].copy_from_slice(&629u16.to_le_bytes());
    let strings = [(*b"CIS2", vec![0x80, 0]), (*b"CIS1", vec![0]), (*b"CIS2", vec![0xff])];
    let mut fields = field(b"CTDA", &ctda);
    for (tag, b) in &strings {
        fields.extend(field(tag, b));
    }
    fields.extend(field(b"CTDA", &ctda));
    with_reader(b"QUST", &fields, |reader| {
        let q = reader.quest(0x800).unwrap();
        assert!(q.issues.iter().any(|s| s.contains("repeated CIS2")));
        assert!(matches!(&q.dialogue_conditions[..], [
            Condition::Unknown { bytes, strings: raw, .. }, Condition::Known(_)
        ] if bytes == &ctda && raw == &strings));
    });
}

#[test]
fn unknown_action_keeps_its_body_and_a_nonempty_marker_still_ends_it() {
    use kiln_formats::esm::quest::ActionKind;
    use profile::field;
    let mut fields = field(b"ANAM", &0x1234u16.to_le_bytes());
    fields.extend(field(b"SNAM", &[0xff]));
    fields.extend(field(b"CTDA", &[0x80]));
    fields.extend(field(b"CIS2", &[0]));
    fields.extend(field(b"ANAM", &[0xac, 0xdc]));
    fields.extend(field(b"ANAM", &2u16.to_le_bytes()));
    fields.extend(field(b"INAM", &7u32.to_le_bytes()));
    fields.extend(field(b"ANAM", &[]));
    with_reader(b"SCEN", &fields, |reader| {
        let s = reader.scene(0x800).unwrap();
        assert!(s.issues.iter().any(|i| i.contains("unknown scene action")));
        assert!(s.issues.iter().any(|i| i.contains("ANAM marker")));
        assert_eq!(s.marker_payloads, [(*b"ANAM", vec![0xac, 0xdc])]);
        assert!(matches!(&s.actions[0].kind, ActionKind::Unknown { code: 0x1234, fields }
            if fields == &[(*b"SNAM", vec![0xff]), (*b"CTDA", vec![0x80]), (*b"CIS2", vec![0])]));
        assert!(matches!(s.actions[1].kind, ActionKind::Timer));
        assert_eq!(s.actions[1].index, 7);
    });
}

#[test]
fn an_unbounded_property_reports_the_unread_attachment_on_the_owning_record() {
    use kiln_formats::esm::script::Value;
    use profile::field;
    // One valid property followed by type 88. The bytes after its status could
    // resemble another script or fragment but there is no length to justify a cut.
    let script = [1, 0, b'S', 0, 2, 0, 1, 0, b'I', 3, 1, 7, 0, 0, 0, 1, 0, b'P', 88, 1];
    let tail = [1, 0, b'X', 0, 0, 0, 2, 0, 0, 0, 0, 0, 0];
    for alias in [false, true] {
        let mut bytes = vec![5, 0, 2, 0];
        if alias {
            bytes.extend([0, 0, 2, 0, 0, 0, 0, 2, 0]); // No top-level scripts or fragments, two aliases.
            bytes.extend([0, 0, 1, 0, 0, 8, 0, 0, 5, 0, 2, 0]);
        }
        bytes.extend([2, 0]); // Two declared scripts.
        bytes.extend(script);
        bytes.extend(tail);
        let mut fields = field(b"VMAD", &bytes);
        fields.extend(field(b"EDID", b"StillReadable"));
        with_reader(b"QUST", &fields, |reader| {
            let q = reader.quest(0x800).unwrap();
            assert_eq!(q.editor_id, "StillReadable");
            let vm = q.scripts.unwrap();
            let issue = vm.issue().unwrap();
            assert!(issue.contains("S.P") && issue.contains("88") && issue.contains("could not be read"));
            assert_eq!(q.issues, [issue]);
            let scripts = if alias {
                let aliases = &vm.fragments.as_ref().unwrap().aliases;
                assert_eq!(aliases.len(), 1);
                &aliases[0].scripts
            } else {
                assert!(vm.fragments.is_none());
                &vm.scripts
            };
            assert_eq!(scripts.len(), 1);
            assert_eq!(scripts[0].properties[0].values, [Value::Integer(7)]);
            assert_eq!(scripts[0].properties[1].values, [Value::UnknownTail(tail.to_vec())]);
        });
    }
}

#[test]
fn trailing_vmad_bytes_leave_the_quest_and_fragment_table_readable() {
    use profile::field;
    let mut fields = field(b"VMAD", &[5, 0, 2, 0, 0, 0, 2, 0, 0, 1, 0, b'F', 0, 0, 0xfe, 0xff]);
    fields.extend(field(b"EDID", b"QuestAfterVMAD"));
    with_reader(b"QUST", &fields, |reader| {
        let q = reader.quest(0x800).unwrap();
        assert_eq!(q.editor_id, "QuestAfterVMAD");
        assert!(q.issues.iter().any(|i| i.contains("trailing VMAD")));
        let vm = q.scripts.unwrap();
        assert_eq!(vm.fragments.unwrap().filename, "F");
        assert_eq!(vm.opaque_tail.unwrap().1, [0xfe, 0xff]);
    });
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

#[test]
fn alias_fill_and_runtime_attachments_are_scoped_to_the_quest_and_alias() {
    use kiln_formats::esm::quest::{AliasFill, CreateAt, ReaderError};
    use profile::field;
    fn assert_send<T: Send>() {}
    assert_send::<ReaderError>();
    let mut vm = vec![5, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0]; // No quest scripts or fragments; two alias bindings.
    for (quest, name) in [(0x800u32, b'S'), (0x801, b'X')] {
        vm.extend([0, 0, 1, 0]); // object format 2: unused, alias ID
        vm.extend(quest.to_le_bytes());
        vm.extend([5, 0, 2, 0, 1, 0, 1, 0, name, 0, 0, 0]);
    }
    let mut fields = field(b"VMAD", &vm);
    for (i, entries) in [
        vec![(b"ALFR", 0x901)],
        vec![
            (b"ALUA", 0x902),
            (b"ALSP", 0x910),
            (b"ALSP", 0x911),
            (b"ALFC", 0x912),
            (b"ALPC", 0x913),
        ],
        vec![(b"ALFA", 9), (b"ALRT", 0x903)],
        vec![(b"ALEQ", 0x904), (b"ALEA", 3)],
        vec![(b"ALCO", 0x905), (b"ALCA", 0x8000_0001), (b"ALCL", 3)],
        vec![(b"ALNA", 2), (b"ALNT", 0)],
        vec![(b"ALFE", u32::from_le_bytes(*b"ACTI")), (b"ALFD", 0x3152)],
        vec![(b"ALFA", 1), (b"KNAM", 0x906)],
        vec![(b"ALFL", 0x907)],
    ]
    .into_iter()
    .enumerate()
    {
        fields.extend(field(if i >= 7 { b"ALLS" } else { b"ALST" }, &(i as u32).to_le_bytes()));
        for (tag, v) in entries {
            fields.extend(field(tag, &v.to_le_bytes()));
        }
        if i == 1 {
            fields.extend(field(b"CNTO", &[0x14, 9, 0, 0, 2, 0, 0, 0]));
            fields.extend(field(b"COED", &[0; 12]));
        }
        if matches!(i, 5 | 6) {
            fields.extend(field(b"CTDA", &[0; 32]));
        }
        fields.extend(field(b"ALED", &[]));
    }
    with_reader(b"QUST", &fields, |r| {
        let result: Result<_, ReaderError> = r.quest(0x800);
        let q = result.unwrap();
        let a = &q.aliases;
        assert_eq!(a[0].fill(), AliasFill::ForcedReference(Some(0x901)));
        assert_eq!(a[1].fill(), AliasFill::UniqueActor(Some(0x902)));
        assert_eq!(
            a[2].fill(),
            AliasFill::LocationAliasReference {
                alias: 9,
                ref_type: Some(0x903)
            }
        );
        assert_eq!(
            a[3].fill(),
            AliasFill::ExternalAlias {
                quest: Some(0x904),
                alias: Some(3)
            }
        );
        assert_eq!(
            a[4].fill(),
            AliasFill::CreatedObject {
                object: Some(0x905),
                placement: Some(CreateAt::InAlias(1)),
                level: Some(3)
            }
        );
        assert!(
            matches!(a[5].fill(),AliasFill::FindMatchingReference{near_alias:Some(2),near_type:Some(0),conditions} if conditions.len()==1)
        );
        assert!(
            matches!(a[6].fill(),AliasFill::FromEvent{event,member,conditions} if event==*b"ACTI" && member==Some(0x3152u32.to_le_bytes().as_slice()) && conditions.len()==1)
        );
        assert_eq!(
            a[7].fill(),
            AliasFill::ReferenceAliasLocation {
                alias: 1,
                keyword: Some(0x906)
            }
        );
        assert_eq!(a[8].fill(), AliasFill::SpecificLocation(Some(0x907)));
        assert_eq!(a[1].packages().collect::<Vec<_>>(), [Some(0x913)]);
        assert_eq!(a[1].spells().collect::<Vec<_>>(), [Some(0x910), Some(0x911)]);
        assert_eq!(a[1].factions().collect::<Vec<_>>(), [Some(0x912)]);
        assert_eq!(a[1].scripts.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["S"]);
        let item = a[1].inventory().next().unwrap();
        assert_eq!((item.item, item.count), (Some(0x914), 2));
        assert!(item.ownership.is_some());
    });
}

#[test]
fn aliases_only_search_when_the_record_supplies_match_criteria() {
    use kiln_formats::esm::quest::{flags, AliasFill};
    use profile::field;
    let mut fields = Vec::new();
    for (i, (tag, flag)) in [
        (b"ALST", flags::reference_alias::OPTIONAL),
        (b"ALLS", flags::location_alias::FORCED_BY_ALIASES),
        (b"ALST", 0),
        (b"ALLS", flags::location_alias::OPTIONAL),
        (b"ALST", flags::reference_alias::OPTIONAL),
    ].into_iter().enumerate() {
        fields.extend(field(tag, &(i as u32).to_le_bytes()));
        fields.extend(field(b"FNAM", &flag.to_le_bytes()));
        if i == 2 {
            fields.extend(field(b"ALNA", &0u32.to_le_bytes()));
        }
        if i >= 3 {
            fields.extend(field(b"CTDA", &[0; 32]));
        }
        fields.extend(field(b"ALED", &[]));
    }
    with_reader(b"QUST", &fields, |reader| {
        let q = reader.quest(0x800).unwrap();
        assert_eq!(q.aliases[0].fill(), AliasFill::NoFill);
        assert_eq!(q.aliases[1].fill(), AliasFill::NoFill);
        assert!(matches!(q.aliases[2].fill(), AliasFill::FindMatchingReference { near_alias: Some(0), conditions, .. } if conditions.is_empty()));
        assert!(matches!(q.aliases[3].fill(), AliasFill::FindMatchingLocation { conditions } if conditions.len() == 1));
        assert!(matches!(q.aliases[4].fill(), AliasFill::FindMatchingReference { conditions, .. } if conditions.len() == 1));
    });
}

#[test]
fn skyrim_condition_target_and_parameter_selectors_are_independent() {
    use kiln_formats::esm::condition::{flags, Argument, Condition, RunOn};
    let (_p, ix) = override_index(b"INFO");
    let rec = ix.get(0x800).unwrap();
    let mut bytes = [0; 32];
    bytes[8..10].copy_from_slice(&161u16.to_le_bytes()); // GetIsCurrentPackage
    bytes[12..16].copy_from_slice(&0x01000802u32.to_le_bytes());
    bytes[24..28].copy_from_slice(&0x01000801u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&0x34u32.to_le_bytes());
    for (code, expected) in [
        (2, RunOn::Reference(Some(0x02000801))),
        (4, RunOn::LinkedReference),
        (5, RunOn::QuestAlias(0x34)),
        (6, RunOn::PackageData(0x34)),
        (7, RunOn::EventData(0x34)),
    ] {
        bytes[20] = code;
        for (flag, arg) in [
            (0, Argument::Form(Some(0x02000802))),
            (flags::USE_ALIASES, Argument::Alias(0x01000802)),
        ] {
            bytes[0] = flag;
            let (Condition::Known(c), _) = ix.condition(rec, &[(*b"CTDA", &bytes)]).unwrap() else {
                panic!("known Skyrim CTDA")
            };
            assert_eq!(c.raw_reference, 0x01000801);
            assert_eq!(c.run_on, expected);
            assert_eq!(c.parameters[0].value, arg);
        }
    }
}

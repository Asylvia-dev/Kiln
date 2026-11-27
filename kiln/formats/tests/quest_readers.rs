#[path = "support/order_records.rs"]
#[allow(dead_code)]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use kiln_formats::bsa::Archives;
use kiln_formats::esm::{strings::{Strings, Table}, MergedIndex};
use profile::Profile;

fn table(id: u32, text: &[u8], sized: bool) -> Vec<u8> {
    let mut pool = Vec::new();
    if sized { pool.extend((text.len() as u32).to_le_bytes()); }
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
    for (kind, ext) in [(Table::Strings,"strings"), (Table::DlStrings,"dlstrings"), (Table::IlStrings,"ilstrings")] {
        fs::write(dir.join(format!("Story_French.{ext}")), table(3,b"oui\0",kind != Table::Strings)).unwrap();
        fs::write(dir.join(format!("Story_English.{ext}")), table(9,b"yes\0",kind != Table::Strings)).unwrap();
        let strings = Strings::load(&ix,&assets,"French").unwrap();
        assert_eq!(strings.lookup(rec,kind,&3u32.to_le_bytes()).unwrap(),Some(&b"oui"[..]));
        assert_eq!(strings.lookup(rec,kind,&9u32.to_le_bytes()).unwrap(),Some(&b"yes"[..]));
        assert_eq!(strings.lookup(rec,kind,&0u32.to_le_bytes()).unwrap(),None);
        assert_eq!(strings.lookup(rec,kind,&10u32.to_le_bytes()).unwrap(),None);
    }
}

fn override_index(tag: &[u8;4]) -> (Profile, MergedIndex) {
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
    use kiln_formats::esm::script::{Trigger,Value,Object};
    let (_p, ix) = override_index(b"INFO");
    let rec = ix.get(0x800).unwrap();
    let mut vm = vec![5,0, 2,0, 1,0, 1,0,b'S', 0, 1,0, 1,0,b'P', 11,1, 2,0,0,0];
    vm.extend([0,0, 4,0, 1,8,0,1, 0,0,255,255, 0,0,0,0]);
    vm.extend([2,2, 0,0, 0, 1,0,b'S', 1,0,b'F']);
    let result = ix.vmad(rec, &vm).unwrap();
    assert_eq!(result.scripts[0].properties[0].values, [
        Value::Object(Object{form: Some(0x02000801),alias:4}), Value::Object(Object{form:None,alias:-1})
    ]);
    assert_eq!(result.fragments.unwrap().entries[0].trigger, Trigger::End);
    assert!(ix.vmad(rec,&vm[..vm.len()-1]).is_err());
    vm.push(0);
    assert!(ix.vmad(rec,&vm).is_err());
}

#[test]
fn conditions_resolve_global_and_both_parameter_kinds_and_keep_string_scope() {
    use kiln_formats::esm::condition::{Argument, Comparison, Operator, RunOn};
    let (_p,ix) = override_index(b"INFO");
    let rec = ix.get(0x800).unwrap();
    let mut bytes = [0u8;32];
    bytes[0] = 0x64;
    bytes[4..8].copy_from_slice(&0x01000801u32.to_le_bytes());
    bytes[8..10].copy_from_slice(&629u16.to_le_bytes()); // GetVMQuestVariable
    bytes[12..16].copy_from_slice(&0x01000802u32.to_le_bytes());
    bytes[20] = 5;
    bytes[28] = 3;
    let (c,n) = ix.condition(rec,&[(*b"CTDA",&bytes),(*b"CIS2",b"phase\0"),(*b"NEXT",&[])]).unwrap();
    assert_eq!(n,2);
    assert_eq!(c.operator,Operator::GreaterEqual);
    assert_eq!(c.comparison,Comparison::Global(Some(0x02000801)));
    assert_eq!(c.parameters[0].value,Argument::Form(Some(0x02000802)));
    assert_eq!(c.parameters[1].value,Argument::Variable);
    assert_eq!(c.parameters[1].string.as_deref(),Some("phase"));
    assert_eq!(c.run_on,RunOn::QuestAlias(3));
    bytes[0] = 2;
    bytes[8..10].copy_from_slice(&1u16.to_le_bytes());
    let (aliased,_) = ix.condition(rec,&[(*b"CTDA",&bytes)]).unwrap();
    assert_eq!(aliased.parameters[0].value,Argument::Alias(0x01000802));
}

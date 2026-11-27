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

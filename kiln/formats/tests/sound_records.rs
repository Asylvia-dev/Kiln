#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;
use fixture::{group, record};
use kiln_formats::esm::{sound::{SoundData, SoundRecord}, MergedIndex, G_TOP};
use profile::{field, Profile};

fn sound(index: &MergedIndex, id: u32) -> SoundData {
    SoundRecord::read(index, id).unwrap().data
}

fn index(records: &[u8]) -> MergedIndex {
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], records);
    MergedIndex::build(&profile.order("")).unwrap()
}

#[test]
fn descriptor_override_uses_its_own_master_table_and_keeps_sound_controls() {
    let p = Profile::new();
    let descriptor = |fields| group(u32::from_le_bytes(*b"SNDR"), G_TOP, &record(b"SNDR", 0, 0x850, fields));
    p.plugin("Skyrim.esm", 1, &[], &descriptor(&[]));
    let category = 0x0100_08aau32.to_le_bytes();
    let settings = [
        field(b"GNAM", &category), field(b"ONAM", &0u32.to_le_bytes()),
        field(b"ANAM", b"fx\\a.wav\0"), field(b"ANAM", b"fx\\b.wav\0"),
        field(b"LNAM", &[0, 8, 0, 23]), field(b"BNAM", &[252, 255, 77, 3, 200, 1]),
        field(b"CTDA", &[3; 32]),
    ].concat();
    let category_fields = [field(b"VNAM", &32000u16.to_le_bytes()), field(b"UNAM", &40000u16.to_le_bytes())].concat();
    p.plugin("Small.esl", 0x201, &["Skyrim.esm"], &[
        descriptor(&settings), record(b"SNCT", 0, 0x0100_08aa, &category_fields)
    ].concat());
    let ix = MergedIndex::build(&p.order("*Small.esl")).unwrap();
    let SoundData::Descriptor(d) = sound(&ix, 0x850) else { panic!() };
    assert_eq!(d.files, ["fx\\a.wav", "fx\\b.wav"]);
    assert_eq!((d.category, d.output_model, d.alternate_for), (Some(0xfe00_08aa), Some(0), None));
    assert_eq!(d.playback.unwrap().looping, 8);
    let levels = d.levels.unwrap();
    assert_eq!((levels.frequency_shift_percent, levels.frequency_variance_percent, levels.priority,
        levels.variance_db, levels.attenuation_hundredths_db), (-4, -1, 77, 3, 456));
    assert_eq!(d.conditions[0].bytes, [3; 32]);
    let SoundData::Category(c) = sound(&ix, d.category.unwrap()) else { panic!() };
    assert_eq!((c.volume, c.menu_value), (Some(32000), Some(40000)));
}

#[test]
fn marker_and_output_preserve_routing_and_distance_curve() {
    let mut curve = vec![0; 4];
    curve.extend(12.5f32.to_le_bytes());
    curve.extend(125.0f32.to_le_bytes());
    curve.extend([100, 80, 60, 40, 0, 0, 0, 0]);
    let routing: Vec<_> = (0..24).collect();
    let ix = index(&[
        record(b"SOUN", 0, 0x820, &field(b"SDSC", &0x830u32.to_le_bytes())),
        record(b"SOPM", 0, 0x831, &[field(b"ONAM", &routing), field(b"ANAM", &curve), field(b"NAM1", &[3,0,0,51])].concat()),
        record(b"SNDR", 0, 0x830, &field(b"ONAM", &0x831u32.to_le_bytes())),
    ].concat());
    let SoundData::Marker(m) = sound(&ix, 0x820) else { panic!() };
    let SoundData::Descriptor(d) = sound(&ix, m.descriptor.unwrap()) else { panic!() };
    let SoundData::Output(o) = sound(&ix, d.output_model.unwrap()) else { panic!() };
    assert_eq!(o.routing.unwrap().concat(), routing);
    let a = o.attenuation.unwrap();
    assert_eq!((a.min_distance, a.max_distance, a.curve), (12.5, 125.0, [100,80,60,40,0]));
    assert_eq!((o.flags, o.reverb_send_percent), (Some(3), Some(51)));
}

#[test]
fn errors_on_local_id_out_of_range_incomplete_field_or_trailing_byte() {
    let mut trailing = field(b"BNAM", &[0;6]);
    trailing.push(0xff);
    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &[]);
    p.plugin("Small.esl", 0x201, &["Skyrim.esm"], &[
        record(b"SNDR", 0, 0x810, &field(b"GNAM", &0x0100_1234u32.to_le_bytes())),
        record(b"SNDR", 0, 0x811, &field(b"BNAM", &[0;7])),
        record(b"SNDR", 0, 0x812, &trailing),
    ].concat());
    let ix = MergedIndex::build(&p.order("*Small.esl")).unwrap();
    for id in [0x810, 0x811, 0x812] { assert!(SoundRecord::read(&ix, id).is_err()); }
}

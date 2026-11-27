#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;
use fixture::{group, record};
use kiln_formats::esm::{
    sound::{SoundData, SoundRecord},
    MergedIndex, G_TOP,
};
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
fn extensions_and_duplicate_scalars_preserve_the_record_and_report_their_bytes() {
    use kiln_formats::esm::sound::{FieldIssue, RawField};
    let fields = [
        field(b"EDID", b"original\0"),
        field(b"ANAM", b"first.wav\0"),
        field(b"MODX", &[0xfa, 0x04]),
        field(b"GNAM", &0u32.to_le_bytes()),
        field(b"GNAM", &0x810u32.to_le_bytes()),
        field(b"EDID", b"replacement\0"),
        field(b"ANAM", b"second.wav\0"),
    ]
    .concat();
    let ix = index(&record(b"SNDR", 0, 0x820, &fields));
    let form = SoundRecord::read(&ix, 0x820).unwrap();
    assert_eq!(form.editor_id.as_deref(), Some("original"));
    let SoundData::Descriptor(d) = form.data else { panic!() };
    assert_eq!(d.category, Some(0));
    assert_eq!(d.files, ["first.wav", "second.wav"]);
    let raw = |tag, bytes: &[u8]| RawField {
        tag,
        bytes: bytes.to_vec(),
    };
    assert_eq!(
        form.issues,
        [
            FieldIssue::Unknown(raw(*b"MODX", &[0xfa, 0x04])),
            FieldIssue::RepeatedScalar(raw(*b"GNAM", &0x810u32.to_le_bytes())),
            FieldIssue::RepeatedScalar(raw(*b"EDID", b"replacement\0")),
        ]
    );
}

#[test]
fn descriptor_override_uses_its_own_master_table_and_keeps_sound_controls() {
    let p = Profile::new();
    let descriptor = |fields| group(u32::from_le_bytes(*b"SNDR"), G_TOP, &record(b"SNDR", 0, 0x850, fields));
    p.plugin("Skyrim.esm", 1, &[], &descriptor(&[]));
    let category = 0x0100_08aau32.to_le_bytes();
    let settings = [
        field(b"GNAM", &category),
        field(b"ONAM", &0u32.to_le_bytes()),
        field(b"ANAM", b"fx\\a.wav\0"),
        field(b"ANAM", b"fx\\b.wav\0"),
        field(b"LNAM", &[0, 8, 0, 23]),
        field(b"BNAM", &[252, 255, 77, 3, 200, 1]),
        field(b"CTDA", &[3; 32]),
    ]
    .concat();
    let category_fields = [
        field(b"VNAM", &32000u16.to_le_bytes()),
        field(b"UNAM", &40000u16.to_le_bytes()),
    ]
    .concat();
    p.plugin(
        "Small.esl",
        0x201,
        &["Skyrim.esm"],
        &[descriptor(&settings), record(b"SNCT", 0, 0x0100_08aa, &category_fields)].concat(),
    );
    let ix = MergedIndex::build(&p.order("*Small.esl")).unwrap();
    let SoundData::Descriptor(d) = sound(&ix, 0x850) else {
        panic!()
    };
    assert_eq!(d.files, ["fx\\a.wav", "fx\\b.wav"]);
    assert_eq!(
        (d.category, d.output_model, d.alternate_for),
        (Some(0xfe00_08aa), Some(0), None)
    );
    assert_eq!(d.playback.unwrap().looping, 8);
    let levels = d.levels.unwrap();
    assert_eq!(
        (
            levels.frequency_shift_percent,
            levels.frequency_variance_percent,
            levels.priority,
            levels.variance_db,
            levels.attenuation_hundredths_db
        ),
        (-4, -1, 77, 3, 456)
    );
    assert_eq!(d.conditions[0].bytes, [3; 32]);
    let SoundData::Category(c) = sound(&ix, d.category.unwrap()) else {
        panic!()
    };
    assert_eq!((c.volume, c.menu_value), (Some(32000), Some(40000)));
}

#[test]
fn marker_and_output_preserve_routing_and_distance_curve() {
    let mut curve = vec![0; 4];
    curve.extend(12.5f32.to_le_bytes());
    curve.extend(125.0f32.to_le_bytes());
    curve.extend([100, 80, 60, 40, 0, 0, 0, 0]);
    let routing: Vec<_> = (0..24).collect();
    let ix = index(
        &[
            record(b"SOUN", 0, 0x820, &field(b"SDSC", &0x830u32.to_le_bytes())),
            record(
                b"SOPM",
                0,
                0x831,
                &[
                    field(b"ONAM", &routing),
                    field(b"ANAM", &curve),
                    field(b"NAM1", &[3, 0, 0, 51]),
                ]
                .concat(),
            ),
            record(b"SNDR", 0, 0x830, &field(b"ONAM", &0x831u32.to_le_bytes())),
        ]
        .concat(),
    );
    let SoundData::Marker(m) = sound(&ix, 0x820) else {
        panic!()
    };
    let SoundData::Descriptor(d) = sound(&ix, m.descriptor.unwrap()) else {
        panic!()
    };
    let SoundData::Output(o) = sound(&ix, d.output_model.unwrap()) else {
        panic!()
    };
    assert_eq!(o.routing.unwrap().concat(), routing);
    let a = o.attenuation.unwrap();
    assert_eq!(
        (a.min_distance, a.max_distance, a.curve),
        (12.5, 125.0, [100, 80, 60, 40, 0])
    );
    assert_eq!((o.flags, o.reverb_send_percent), (Some(3), Some(51)));
}

#[test]
fn unknown_output_bytes_and_each_region_sound_header_tail_survive() {
    let attenuation: Vec<u8> = (1..=20).collect();
    let nam1 = [1, 42, 137, 9];
    let region_header = [7, 0, 0, 0, 1, 2];
    let tail = [0, 0xfe, 0x80, 0];
    let ix = index(
        &[
            record(
                b"SOPM",
                0,
                0x830,
                &[field(b"NAM1", &nam1), field(b"ANAM", &attenuation)].concat(),
            ),
            record(
                b"REGN",
                0,
                0x831,
                &[
                    field(b"RDAT", &[&region_header[..], &tail].concat()),
                    field(b"RDAT", &region_header),
                ]
                .concat(),
            ),
        ]
        .concat(),
    );
    let SoundData::Output(o) = sound(&ix, 0x830) else {
        panic!()
    };
    assert_eq!(o.unknown_nam1.unwrap(), nam1[1..3]);
    let a = o.attenuation.unwrap();
    assert_eq!(a.unknown_prefix, attenuation[..4]);
    assert_eq!(a.unknown_tail, attenuation[17..]);
    let SoundData::Region(r) = sound(&ix, 0x831) else {
        panic!()
    };
    assert_eq!(r.entries[0].unknown_tail, tail);
    assert!(r.entries[1].unknown_tail.is_empty());
}

#[test]
fn errors_on_local_id_out_of_range_incomplete_field_or_trailing_byte() {
    let mut trailing = field(b"BNAM", &[0; 6]);
    trailing.push(0xff);
    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &[]);
    p.plugin(
        "Small.esl",
        0x201,
        &["Skyrim.esm"],
        &[
            record(b"SNDR", 0, 0x810, &field(b"GNAM", &0x0100_1234u32.to_le_bytes())),
            record(b"SNDR", 0, 0x811, &field(b"BNAM", &[0; 7])),
            record(b"SNDR", 0, 0x812, &trailing),
        ]
        .concat(),
    );
    let ix = MergedIndex::build(&p.order("*Small.esl")).unwrap();
    for id in [0x810, 0x811, 0x812] {
        assert!(SoundRecord::read(&ix, id).is_err());
    }
}

#[test]
fn cnam_hashes_identify_known_sound_kinds_and_preserve_extensions() {
    use kiln_formats::esm::sound::{DescriptorKind, TrackKind};
    let extension = 0xdead_beefu32;
    for (hash, expected) in [
        (0x1eef_540a, DescriptorKind::Standard),
        (extension, DescriptorKind::Unknown(extension)),
    ] {
        let ix = index(&record(b"SNDR", 0, 0x820, &field(b"CNAM", &hash.to_le_bytes())));
        let SoundData::Descriptor(d) = sound(&ix, 0x820) else {
            panic!()
        };
        assert_eq!(d.kind, Some(expected));
    }
    for (hash, expected) in [
        (0x23f6_78c3, TrackKind::Palette),
        (0x6ed7_e048, TrackKind::Single),
        (0xa1a9_c4d5, TrackKind::Silent),
        (extension, TrackKind::Unknown(extension)),
    ] {
        let ix = index(&record(b"MUST", 0, 0x820, &field(b"CNAM", &hash.to_le_bytes())));
        let SoundData::Track(t) = sound(&ix, 0x820) else {
            panic!()
        };
        assert_eq!(t.kind, Some(expected));
    }
}

#[test]
fn music_keeps_palette_repetitions_cues_loop_and_condition_bytes() {
    let tracks = [0x850u32, 0, 0x850].map(u32::to_le_bytes).concat();
    let loop_data = [1.5f32.to_le_bytes(), 8.25f32.to_le_bytes(), 3u32.to_le_bytes()].concat();
    let ix = index(
        &[
            record(
                b"MUSC",
                0,
                0x821,
                &[
                    field(b"TNAM", &tracks),
                    field(b"PNAM", &[10, 0, 44, 1]),
                    field(b"WNAM", &2.5f32.to_le_bytes()),
                ]
                .concat(),
            ),
            record(
                b"MUST",
                0,
                0x850,
                &[
                    field(b"LNAM", &loop_data),
                    field(b"FNAM", &[1.5f32, 8.25].map(f32::to_le_bytes).concat()),
                    field(b"FLTV", &10.0f32.to_le_bytes()),
                    field(b"SNAM", &tracks),
                    field(b"ANAM", b"a.wav\0"),
                    field(b"BNAM", b"b.wav\0"),
                    field(b"CTDA", &[0xab; 32]),
                    field(b"CIS1", b"value\0"),
                ]
                .concat(),
            ),
            record(b"MUST", 0, 0x851, &field(b"FNAM", &[0; 5])),
        ]
        .concat(),
    );
    let SoundData::Music(m) = sound(&ix, 0x821) else {
        panic!()
    };
    assert_eq!(
        (m.priority, m.ducking_hundredths_db, m.fade_seconds),
        (Some(10), Some(300), Some(2.5))
    );
    assert_eq!(m.tracks, [0x850, 0, 0x850]);
    let SoundData::Track(t) = sound(&ix, m.tracks[0]) else {
        panic!()
    };
    assert_eq!(t.palette, m.tracks);
    let l = t.loop_data.unwrap();
    assert_eq!((l.begins, l.ends, l.count), (1.5, 8.25, 3));
    assert_eq!(t.duration_seconds, Some(10.0));
    assert_eq!(t.cue_points, [1.5, 8.25]);
    assert_eq!((t.file.as_deref(), t.finale.as_deref()), (Some("a.wav"), Some("b.wav")));
    assert_eq!(t.conditions[0].bytes, [0xab; 32]);
    assert_eq!(
        (t.conditions[1].tag, t.conditions[1].bytes.as_slice()),
        (*b"CIS1", &b"value\0"[..])
    );
    assert!(SoundRecord::read(&ix, 0x851).is_err());
}

#[test]
fn acoustic_space_links_reverb_and_ordered_region_sound_groups() {
    let sound_entry = [0x820u32.to_le_bytes(), 10u32.to_le_bytes(), 0.3525f32.to_le_bytes()].concat();
    let header = field(b"RDAT", &[7, 0, 0, 0, 1, 12, 0, 0]);
    let region = [
        header.clone(),
        field(b"RDSA", &sound_entry),
        field(b"RDAT", &[3, 0, 0, 0, 0, 0, 0, 0]),
        header,
        field(b"RDMO", &0u32.to_le_bytes()),
    ]
    .concat();
    let ix = index(
        &[
            record(
                b"ASPC",
                0,
                0x819,
                &[
                    field(b"RDAT", &0x822u32.to_le_bytes()),
                    field(b"SNAM", &0x820u32.to_le_bytes()),
                    field(b"BNAM", &0x821u32.to_le_bytes()),
                ]
                .concat(),
            ),
            record(b"SNDR", 0, 0x820, &[]),
            record(
                b"REVB",
                0,
                0x821,
                &field(b"DATA", &[1, 2, 3, 4, 255, 254, 253, 252, 5, 6, 7, 8, 9, 10]),
            ),
            record(b"REGN", 0, 0x822, &region),
            record(b"REGN", 0, 0x823, &field(b"RDSA", &sound_entry)),
        ]
        .concat(),
    );
    let SoundData::Space(s) = sound(&ix, 0x819) else {
        panic!()
    };
    let SoundData::Region(r) = sound(&ix, s.region.unwrap()) else {
        panic!()
    };
    assert_eq!(r.entries.len(), 2);
    let e = &r.entries[0];
    assert_eq!((e.flags, e.priority, e.music), (1, 12, None));
    let a = &e.sounds[0];
    assert_eq!((Some(a.sound), a.flags, a.chance), (s.ambient, 10, 0.3525));
    assert_eq!(r.entries[1].music, Some(0));
    let SoundData::Reverb(r) = sound(&ix, s.reverb.unwrap()) else {
        panic!()
    };
    let p = r.parameters.unwrap();
    assert_eq!(
        (
            p.decay_ms,
            p.hf_reference_hz,
            p.room_filter,
            p.reverb_amplitude,
            p.density_percent
        ),
        (513, 1027, -1, -4, 9)
    );
    assert!(SoundRecord::read(&ix, 0x823).is_err());
}

#[test]
fn world_music_and_cell_region_links_use_the_winning_contributor() {
    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &[]);
    let regions = [0x0100_0901u32, 0, 0x0100_0902].map(u32::to_le_bytes).concat();
    let music = 0x0100_0910u32.to_le_bytes();
    p.plugin(
        "Small.esl",
        0x201,
        &["Skyrim.esm"],
        &[
            record(b"WRLD", 0, 0x812, &field(b"ZNAM", &music)),
            record(
                b"CELL",
                0,
                0x811,
                &[
                    field(b"XCLR", &regions),
                    field(b"XCAS", &0u32.to_le_bytes()),
                    field(b"XCMO", &music),
                ]
                .concat(),
            ),
            record(b"CELL", 0, 0x810, &field(b"XCLR", &[0; 5])),
        ]
        .concat(),
    );
    let ix = MergedIndex::build(&p.order("*Small.esl")).unwrap();
    let SoundData::World { music } = sound(&ix, 0x812) else {
        panic!()
    };
    let SoundData::Cell(c) = sound(&ix, 0x811) else {
        panic!()
    };
    assert_eq!(music, Some(0xfe00_0910));
    assert_eq!(c.music, music);
    assert_eq!(c.acoustic_space, Some(0));
    assert_eq!(c.regions, [0xfe00_0901, 0, 0xfe00_0902]);
    assert!(SoundRecord::read(&ix, 0x810).is_err());
}

#[test]
fn asset_view_finds_authored_wav_before_its_xwm_substitute() {
    use kiln_formats::{bsa::Archives, esm::sound::AudioDirectory};
    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &[]);
    let dir = p.0.join("Data/Music");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("theme.xwm"), []).unwrap();
    let assets = Archives::from_load_order(&p.order("")).unwrap();
    let find = |p| AudioDirectory::Music.find_file(&assets, p).unwrap();
    assert_eq!(find("THEME.WAV").as_deref(), Some("music\\theme.xwm"));
    std::fs::write(dir.join("theme.wav"), []).unwrap();
    let assets = Archives::from_load_order(&p.order("")).unwrap();
    let find = |p| AudioDirectory::Music.find_file(&assets, p).unwrap();
    assert_eq!(find("Data/Music/THEME.WAV").as_deref(), Some("music\\theme.wav"));
    assert_eq!(
        find(r"C:\Build\PC\Data\Music\theme.wav").as_deref(),
        Some("music\\theme.wav")
    );
    assert_eq!(find("missing.wav"), None);
}

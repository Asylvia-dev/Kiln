use kiln_formats::hkx;

fn put(bytes: &mut [u8], at: usize, word: u32) {
    bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
}

fn section(header: &mut [u8], name: &[u8], start: usize, cuts: [usize; 6]) {
    header[..name.len()].copy_from_slice(name);
    put(header, 20, start as u32);
    for (i, cut) in cuts.into_iter().enumerate() {
        put(header, 24 + i * 4, cut as u32);
    }
}

// One absolute, constant track with two frames in one block, and an implicit bone binding.
fn pack() -> Vec<u8> {
    let names = b"hkaSplineCompressedAnimation\0hkaAnimationBinding\0";
    let start = 160 + names.len();
    let mut bytes = vec![0; start + 304];
    bytes[..8].copy_from_slice(&[0x57, 0xe0, 0xe0, 0x57, 0x10, 0xc0, 0xc0, 0x10]);
    put(&mut bytes, 12, 8);
    bytes[16..18].copy_from_slice(&[8, 1]);
    put(&mut bytes, 20, 2);
    section(&mut bytes[64..112], b"__classnames__", 160, [names.len(); 6]);
    section(&mut bytes[112..160], b"__data__", start, [264, 280, 280, 304, 304, 304]);
    bytes[160..start].copy_from_slice(names);
    let data = &mut bytes[start..];
    for (field, value) in [(20, 1.0f32.to_bits()), (24, 1), (56, 2), (60, 1),
        (64, 2), (68, 4), (96, 1), (160, 4)] {
        put(data, field, value);
    }
    // Local pointers to the block-offset array and the four track-mask bytes.
    for (field, value) in [(264, 88), (268, 256), (272, 152), (276, 260),
        (292, 176), (300, "hkaSplineCompressedAnimation".len() as u32 + 1)] {
        put(data, field, value);
    }
    bytes
}

#[test]
fn spline_output_requires_stored_blocks_and_track_masks() {
    let bytes = pack();
    let clip = hkx::animation(&bytes).unwrap();
    assert_eq!(clip.bone_indices, [0]);
    assert_eq!(clip.frames.len(), 2);
    assert!(clip.frames.iter().all(|f| f[0].scale == [1.; 3]));

    let start = bytes.len() - 304;
    for (at, value, reason) in [(start + 24, 1024, "mask length"), (start + 256, 5, "block offsets"),
        (start + 96, 2, "block offsets"), (144, 0, "overlapping")] {
        let mut changed = bytes.clone();
        put(&mut changed, at, value);
        assert!(hkx::animation(&changed).err().unwrap().contains(reason));
    }
    for len in [16, 100, bytes.len() - 1] {
        assert!(hkx::animation(&bytes[..len]).is_err());
    }
}

#[test]
fn fourth_vector_lane_keeps_the_constant_pose_and_next_channel_aligned() {
    let mut bytes = pack();
    let start = bytes.len() - 304;
    // Translation's fourth lane carries a knot table and no XYZ control points.
    // The following scale channel carries a single static X value.
    bytes[start + 261] = 0x80;
    bytes[start + 263] = 1;
    let mut tail = vec![0; 8]; // one degree-zero control, two zero knots, alignment
    tail.extend(2f32.to_le_bytes());
    bytes.splice(start + 264..start + 264, tail);
    put(&mut bytes, start + 160, 16);
    section(&mut bytes[112..160], b"__data__", start, [276, 292, 292, 316, 316, 316]);
    let clip = hkx::animation(&bytes).unwrap();
    for pose in clip.frames {
        assert_eq!(pose[0].translation, [0.; 3]);
        assert_eq!(pose[0].scale, [2., 1., 1.]);
    }
}

fn named_skeleton(bones: usize, name: &str) -> Vec<u8> {
    let class = b"hkaSkeleton\0";
    let start = 160 + class.len();
    let parents = 80;
    let names = parents + bones * 2;
    let poses = names + bones * 16;
    let text = poses + bones * 48;
    let mut data = vec![0; text];
    data.extend(name.as_bytes());
    data.push(0);
    for field in [24, 40, 56] { put(&mut data, field + 8, bones as u32); }
    for i in 0..bones { data[parents + 2*i..parents + 2*i+2].copy_from_slice(&(-1i16).to_le_bytes()); }
    let fixups = data.len();
    for (field, dest) in [(24, parents), (40, names), (56, poses)].into_iter()
        .chain((0..bones).map(|i| (names + 16*i, text))) {
        data.extend((field as u32).to_le_bytes());
        data.extend((dest as u32).to_le_bytes());
    }
    let objects = data.len();
    data.extend([0; 12]); // skeleton at data offset zero, class in section zero
    let end = data.len();
    let mut bytes = pack()[..160].to_vec();
    section(&mut bytes[64..112], b"__classnames__", 160, [class.len(); 6]);
    section(&mut bytes[112..160], b"__data__", start, [fixups, objects, objects, end, end, end]);
    bytes.extend(class);
    bytes.extend(data);
    bytes
}

#[test]
fn shared_bone_names_are_preserved_within_the_section_copy_budget() {
    let name = "joint".repeat(256);
    let small = hkx::skeleton(&named_skeleton(2, &name)).unwrap();
    assert_eq!(small.names, [name.as_str(), name.as_str()]);
    let error = hkx::skeleton(&named_skeleton(24, &name)).err().unwrap();
    assert!(error.contains("copied strings"), "{error}");
}

#[test]
fn annotations_share_one_text_allowance_across_tracks() {
    fn annotated(tracks: usize, events_per_track: usize) -> Vec<u8> {
        let mut bytes = pack();
        let start = bytes.len() - 304;
        let mut data = bytes.split_off(start);
        let tables = data.split_off(264);
        let tracks_at = data.len();
        data.resize(data.len() + 24 * tracks, 0);
        let records = data.len();
        data.resize(data.len() + 16 * events_per_track, 0);
        let label = data.len();
        data.extend("event".repeat(256).bytes());
        data.push(0);
        let fixups = data.len();
        data.extend(&tables[..16]); // original offset and spline data pointers
        put(&mut data, 48, tracks as u32);
        for i in 0..tracks { put(&mut data, tracks_at + 24*i + 16, events_per_track as u32); }
        for (field, dest) in std::iter::once((40, tracks_at))
            .chain((0..tracks).map(|i| (tracks_at + i*24 + 8, records)))
            .chain((0..events_per_track).map(|i| (records + i*16 + 8, label))) {
            data.extend((field as u32).to_le_bytes());
            data.extend((dest as u32).to_le_bytes());
        }
        let objects = data.len();
        data.extend(&tables[16..]);
        let end = data.len();
        section(&mut bytes[112..160], b"__data__", start, [fixups, objects, objects, end, end, end]);
        bytes.extend(data);
        bytes
    }
    let ok = hkx::animation(&annotated(2, 2)).unwrap();
    assert_eq!(ok.events.len(), 4);
    assert!(ok.events.iter().all(|(_, name)| name == &ok.events[0].1));
    let error = hkx::animation(&annotated(4, 5)).err().unwrap();
    assert!(error.contains("copied strings"), "{error}");
}

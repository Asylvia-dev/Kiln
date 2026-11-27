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

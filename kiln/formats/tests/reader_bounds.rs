use kiln_formats::{dds, esm::Plugin, lod, magic::MagicRecords, navmesh};

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn dds_levels_fit_the_payload_for_raw_and_block_formats() {
    for compressed in [false, true] {
        let mut dds = vec![0; 128];
        dds[..4].copy_from_slice(b"DDS ");
        put32(&mut dds, 12, 4);
        put32(&mut dds, 16, 4);
        put32(&mut dds, 28, 2);
        if compressed {
            put32(&mut dds, 80, 4);
            dds[84..88].copy_from_slice(b"DXT5");
        } else {
            put32(&mut dds, 88, 32);
        }
        let level = if compressed { 16 } else { 64 };
        dds.resize(128 + level, 0xab);
        // An absent lower mip still leaves a usable complete top level.
        assert_eq!(dds::parse(&dds).unwrap().levels, vec![&dds[128..]]);
        assert!(dds::parse(&dds[..dds.len() - 1]).is_none());
        for size in [0, 65536, u32::MAX] {
            put32(&mut dds, 12, size);
            put32(&mut dds, 16, size);
            assert!(dds::parse(&dds).is_none());
        }
    }
}

#[test]
fn tree_lod_counts_require_whole_records() {
    let mut types = vec![0; 36];
    put32(&mut types, 0, 1);
    put32(&mut types, 4, 17);
    assert_eq!(lod::tree_types(&types).unwrap()[0].index, 17);
    assert!(lod::tree_types(&types[..35]).is_err());
    put32(&mut types, 0, u32::MAX);
    assert!(lod::tree_types(&types).is_err());

    let mut refs = vec![0; 44];
    put32(&mut refs, 0, 1);
    put32(&mut refs, 4, 17);
    put32(&mut refs, 8, 1);
    assert_eq!(lod::tree_refs(&refs).unwrap()[0].kind, 17);
    assert!(lod::tree_refs(&refs[..43]).is_err());
}

#[test]
fn navmesh_grid_needs_a_count_even_for_an_empty_square() {
    let mut bytes = vec![0; 76];
    put32(&mut bytes, 0, navmesh::VERSION);
    put32(&mut bytes, 4, navmesh::MAGIC);
    put32(&mut bytes, 36, 1);
    assert_eq!(navmesh::Navmesh::read(13, &bytes).unwrap().cells, [Vec::<u16>::new()]);
    assert!(navmesh::Navmesh::read(13, &bytes[..75]).is_err());
    put32(&mut bytes, 36, 1024);
    assert!(navmesh::Navmesh::read(13, &bytes).is_err());
}

fn spell(tags: &[&[u8; 4]]) -> Plugin {
    let mut bytes = vec![0; 24];
    bytes[..4].copy_from_slice(b"SPEL");
    for tag in std::iter::once(b"SPIT").chain(tags.iter().copied()) {
        let size = match tag { b"SPIT" => 24u16, b"EFID" => 4, _ => 12 };
        bytes.extend_from_slice(tag);
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.resize(bytes.len() + usize::from(size), 0);
    }
    let size = (bytes.len() - 24) as u32;
    put32(&mut bytes, 4, size);
    Plugin { name: String::new(), data: bytes }
}

#[test]
fn spell_effects_require_an_ordered_id_and_data_pair() {
    let records = MagicRecords::read(&spell(&[b"EFID", b"EFIT"])).unwrap();
    assert_eq!(records.spells[&0].effects.len(), 1);
    for (tags, reason) in [
        (&[b"EFIT"][..], "EFIT without preceding EFID"),
        (&[b"EFID"][..], "missing EFIT after EFID"),
        (&[b"EFID", b"EFID"][..], "second EFID before EFIT"),
    ] {
        let err = MagicRecords::read(&spell(tags)).err().unwrap();
        assert!(err.0.contains(reason), "{err}");
    }
}

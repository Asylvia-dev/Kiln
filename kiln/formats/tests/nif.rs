use kiln_formats::nif;

const LINE: &[u8] = b"Gamebryo File Format, Version 20.2.0.7\n";

fn header(bs: u32, count: u32) -> Vec<u8> {
    let mut b = LINE.to_vec();
    b.extend(0x1402_0007u32.to_le_bytes());
    b.push(1);
    b.extend(12u32.to_le_bytes());
    b.extend(count.to_le_bytes());
    b.extend(bs.to_le_bytes());
    b.extend([0; 3]); // empty export strings
    b
}

fn single(kind: &[u8], data: &[u8]) -> Vec<u8> {
    let mut b = header(100, 1);
    b.extend(1u16.to_le_bytes());
    b.extend((kind.len() as u32).to_le_bytes());
    b.extend(kind);
    b.extend(0u16.to_le_bytes());
    b.extend((data.len() as u32).to_le_bytes());
    b.extend([0; 12]); // no strings, max length or groups
    b.extend(data);
    b.extend(1u32.to_le_bytes());
    b.extend(0u32.to_le_bytes()); // root
    b
}

#[test]
fn header_diagnostics_distinguish_unsupported_and_truncated() {
    let base = single(b"UnknownBlock", &[]);
    for bs in [83u32, 100] {
        let mut b = base.clone();
        b[LINE.len()+13..LINE.len()+17].copy_from_slice(&bs.to_le_bytes());
        assert_eq!(nif::parse(&b).unwrap().block_types["UnknownBlock"], 1);
    }
    for (offset, reason) in [(0,"version"), (4,"endianness"), (5,"user version"), (13,"BS version")] {
        let mut b = base.clone();
        b[LINE.len() + offset] ^= 0x40;
        let err = nif::parse(&b).unwrap_err();
        let message = nif::explain(&b, &err);
        assert_eq!(err.0, LINE.len() + offset);
        assert!(message.contains("unsupported") && message.contains(reason), "{message}");
    }
    let short = &base[..LINE.len() + 8];
    assert!(nif::explain(short, &nif::parse(short).unwrap_err()).contains("end of data"));
}

#[test]
fn each_header_table_must_fit_before_reserving_entries() {
    let mut b = header(100, u32::MAX);
    b.extend(0u16.to_le_bytes());
    assert!(nif::parse(&b).is_err());
    let mut b = header(100, 0);
    b.extend(u16::MAX.to_le_bytes());
    assert!(nif::parse(&b).is_err());
    let mut b = header(100, 0);
    b.extend(0u16.to_le_bytes());
    b.extend(u32::MAX.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    assert!(nif::parse(&b).is_err());
}

fn tri_shape(desc: u64, extra: &[u8]) -> Vec<u8> {
    let mut data = vec![0; 100]; // AV object, bounds, skin/shader/alpha refs
    data.extend(desc.to_le_bytes());
    data.extend(0u16.to_le_bytes()); // no triangles
    data.extend(1u16.to_le_bytes()); // one vertex
    let stride = (desc as u32 & 15) * 4;
    data.extend(stride.to_le_bytes());
    data.resize(data.len() + stride as usize, 0);
    data.extend(0u32.to_le_bytes()); // particle words
    data.extend(extra);
    single(b"BSTriShape", &data)
}

#[test]
fn vertex_offsets_fit_their_own_stride_and_complete_blocks_end_at_the_header_size() {
    // Position, UV, normal, tangent, colour, and four skin weights/indices in 44 bytes.
    let desc = (0x7bu64 << 44) | (8 << 28) | (7 << 24) | (6 << 20) | (5 << 16) | (4 << 8) | 11;
    let mesh = nif::parse(&tri_shape(desc, &[])).unwrap();
    assert!(mesh.size_mismatches.is_empty());
    assert_eq!(mesh.skipped["no lighting shader"], 1);
    for field in [8, 16, 20, 24, 28] {
        let invalid = desc | (15 << field);
        assert!(!nif::parse(&tri_shape(invalid, &[])).unwrap().size_mismatches.is_empty());
    }
    let mesh = nif::parse(&tri_shape(desc, &[1])).unwrap();
    assert!(mesh.size_mismatches[0].contains("consumed"));
}

#[test]
fn node_children_and_dynamic_arrays_need_physical_storage() {
    let mut node = vec![0; 72];
    node.extend(u32::MAX.to_le_bytes());
    assert!(nif::parse(&single(b"NiNode", &node)).is_err());

    let mut dynamic = vec![0; 100];
    dynamic.extend(((1u64 << 44) | 4).to_le_bytes());
    dynamic.extend([0, 0, 1, 0]);
    dynamic.extend(16u32.to_le_bytes());
    dynamic.extend([0; 20]); // one vertex and zero particle words
    dynamic.extend((u32::MAX - 15).to_le_bytes());
    assert!(nif::parse(&single(b"BSDynamicTriShape", &dynamic)).is_err());
}

fn blocks(parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut b = header(100, parts.len() as u32);
    b.extend((parts.len() as u16).to_le_bytes());
    for (kind, _) in parts {
        b.extend((kind.len() as u32).to_le_bytes());
        b.extend(kind.as_bytes());
    }
    for i in 0..parts.len() { b.extend((i as u16).to_le_bytes()); }
    for (_, data) in parts { b.extend((data.len() as u32).to_le_bytes()); }
    b.extend([0; 12]);
    for (_, data) in parts { b.extend(data); }
    b.extend(1u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b
}

fn put(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn av() -> Vec<u8> {
    let mut b = vec![0; 72];
    for at in [28, 44, 60, 64] { put(&mut b, at, 1f32.to_bits()); }
    b
}

fn triangle(shader: u32) -> Vec<u8> {
    let mut b = av();
    b.resize(100, 0xff);
    put(&mut b, 92, shader);
    b.extend(((1u64 << 44) | 4).to_le_bytes()); // float positions, 16-byte stride
    b.extend(1u16.to_le_bytes());
    b.extend(3u16.to_le_bytes());
    b.extend(54u32.to_le_bytes());
    for p in [[0f32, 0., 0., 0.], [1., 0., 0., 0.], [0., 1., 0., 0.]] {
        for v in p { b.extend(v.to_le_bytes()); }
    }
    b.extend([0, 0, 1, 0, 2, 0]);
    b.extend(0u32.to_le_bytes()); // particle size
    b
}

fn lighting(texture_set: u32) -> Vec<u8> {
    let mut b = vec![0; 92];
    put(&mut b, 40, texture_set);
    b
}

#[test]
fn stale_geometry_size_and_texture_count_keep_the_readable_triangle_and_slots() {
    let mut tri = triangle(1);
    put(&mut tri, 112, 1);
    let mut textures = 99u32.to_le_bytes().to_vec();
    for path in ["oak.dds", "oak_n.dds"] {
        textures.extend((path.len() as u32).to_le_bytes());
        textures.extend(path.as_bytes());
    }
    let mesh = nif::parse(&blocks(&[("BSTriShape", tri), ("BSLightingShaderProperty", lighting(2)),
        ("BSShaderTextureSet", textures)])).unwrap();
    assert!(mesh.size_mismatches.iter().any(|m| m.contains("geometry size")));
    assert!(mesh.size_mismatches.iter().any(|m| m.contains("short texture set")));
    let shape = &mesh.shapes[0];
    assert_eq!(shape.indices, [0, 1, 2]);
    assert_eq!(shape.positions, [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]);
    assert_eq!(shape.diffuse.as_deref(), Some("oak.dds"));
    assert_eq!(shape.normal_map.as_deref(), Some("oak_n.dds"));
}

fn node(children: &[u32]) -> Vec<u8> {
    let mut b = av();
    b.extend((children.len() as u32).to_le_bytes());
    for child in children { b.extend(child.to_le_bytes()); }
    b.extend(0u32.to_le_bytes()); // effects
    b
}

#[test]
fn invalid_type_keeps_block_numbers_and_later_siblings() {
    let mut parts = blocks(&[("NiNode", node(&[1, 2])), ("Unused", vec![7; 5]),
        ("BSTriShape", triangle(3)), ("BSLightingShaderProperty", lighting(u32::MAX))]);
    let index_table = header(100, 4).len() + 2 + 4 * 4
        + ["NiNode", "Unused", "BSTriShape", "BSLightingShaderProperty"].iter().map(|s| s.len()).sum::<usize>();
    parts[index_table + 2..index_table + 4].copy_from_slice(&100u16.to_le_bytes());
    let mesh = nif::parse(&parts).unwrap();
    assert_eq!(mesh.shapes.len(), 1);
    assert_eq!(mesh.shapes[0].indices, [0, 1, 2]);
    assert!(mesh.size_mismatches.iter().any(|m| m.contains("type index")));
}

#[test]
fn short_optional_tails_leave_both_siblings_drawable() {
    let mut parent = node(&[1, 2]);
    let last = parent.len() - 4;
    put(&mut parent, last, 1); // effects reference missing after complete children
    for (kind, missing, tail, diagnostic) in [
        ("BSTriShape", 4, &[][..], "particle"),
        ("BSSubIndexTriShape", 0, &[1, 0, 0, 0, 0], "segment"),
        ("BSMeshLODTriShape", 0, &[0; 8], "LOD"),
    ] {
        let mut short = triangle(3);
        short.truncate(short.len() - missing);
        short.extend(tail);
        let mesh = nif::parse(&blocks(&[("NiNode", parent.clone()), ("BSTriShape", triangle(3)),
            (kind, short), ("BSLightingShaderProperty", lighting(u32::MAX))])).unwrap();
        assert_eq!(mesh.shapes.len(), 2, "{kind}");
        assert!(mesh.shapes.iter().all(|s| s.indices == [0, 1, 2] && s.segments.is_empty()));
        assert!(mesh.size_mismatches.iter().any(|m| m.contains("effects")));
        assert!(mesh.size_mismatches.iter().any(|m| m.contains(diagnostic)));
    }
}

#[test]
fn nonempty_particle_arrays_end_at_the_segment_table() {
    for stored in [21, 1] { // 3 vertices * 6 words + 1 triangle * 3 words
        let mut tri = triangle(1);
        let size = tri.len() - 4;
        put(&mut tri, size, stored);
        tri.extend([0xa5; 42]); // two half-vector arrays and triangle indices
        tri.extend(1u32.to_le_bytes());
        tri.extend([0; 5]); // flags and first index
        tri.extend(1u32.to_le_bytes());
        let mesh = nif::parse(&blocks(&[("BSSubIndexTriShape", tri),
            ("BSLightingShaderProperty", lighting(u32::MAX))])).unwrap();
        assert_eq!(mesh.shapes[0].segments, [0..3]);
        assert_eq!(mesh.size_mismatches.is_empty(), stored == 21);
    }
}

// A small instanced mesh with one independent triangle visited after the instances.
fn instanced_mesh(skinned: bool, instances: u32) -> Vec<u8> {
    let shader = instances + 2;
    let data = shader + 1;
    let mut parts = vec![("NiNode", node(&(1..=instances + 1).collect::<Vec<_>>())),
        ("BSTriShape", triangle(shader))];
    let vertices = 512u16;
    if skinned {
        let mut tri = triangle(shader);
        tri.truncate(116);
        put(&mut tri, 88, data); // skin instance carries the geometry
        put(&mut tri, 112, 0);
        tri.extend(0u32.to_le_bytes());
        parts.extend((0..instances).map(|_| ("BSTriShape", tri.clone())));
        parts.push(("BSLightingShaderProperty", lighting(u32::MAX)));
        let mut skin = vec![0; 16];
        put(&mut skin, 0, u32::MAX);
        put(&mut skin, 4, data + 1);
        parts.push(("NiSkinInstance", skin));
        let mut part = 1u32.to_le_bytes().to_vec();
        let stride = 16u32;
        part.extend((u32::from(vertices) * stride).to_le_bytes());
        part.extend(stride.to_le_bytes());
        part.extend(((1u64 << 44) | 4).to_le_bytes());
        part.resize(part.len() + vertices as usize * stride as usize, 0);
        for n in [vertices, 1, 0, 0, 0] { part.extend(n.to_le_bytes()); }
        part.extend([0; 14]); // no local arrays; LOD, global VB and descriptor
        part.extend([0, 0, 1, 0, 2, 0]); // indices in the shared VB
        parts.push(("NiSkinPartition", part));
    } else {
        let mut tri = av();
        tri.extend(data.to_le_bytes());
        tri.resize(89, 0); // skin, materials, active, needs update
        tri.extend(shader.to_le_bytes());
        tri.extend(u32::MAX.to_le_bytes());
        parts.extend((0..instances).map(|_| ("NiTriShape", tri.clone())));
        parts.push(("BSLightingShaderProperty", lighting(u32::MAX)));
        let mut geo = vec![0; 4];
        geo.extend(vertices.to_le_bytes());
        geo.extend([0, 0, 1]); // uncompressed positions present
        geo.resize(geo.len() + vertices as usize * 12, 0);
        geo.extend([0; 30]); // flags, CRC, normals, bounds, colors, consistency, extra
        geo.extend(1u16.to_le_bytes());
        geo.extend(3u32.to_le_bytes());
        geo.extend([1, 0, 0, 1, 0, 2, 0]);
        parts.push(("NiTriShapeData", geo));
    }
    blocks(&parts)
}

#[test]
fn shared_geometry_has_a_file_relative_budget_and_independent_shapes_survive() {
    for skinned in [false, true] {
        let ordinary = nif::parse(&instanced_mesh(skinned, 2)).unwrap();
        assert_eq!(ordinary.shapes.len(), 3);
        assert!(ordinary.size_mismatches.is_empty());
        let bytes = instanced_mesh(skinned, 24);
        let mesh = nif::parse(&bytes).unwrap();
        assert!(mesh.size_mismatches.iter().any(|s| s.contains("copy budget")));
        assert!((2..25).contains(&mesh.shapes.len()));
        assert_eq!(mesh.shapes.last().unwrap().positions.len(), 3);
        assert!(mesh.shapes.iter().all(|s| s.indices == [0, 1, 2]));
    }
}

#[test]
fn a_stale_size_with_missing_vertices_keeps_the_other_shape() {
    let mut short = triangle(3);
    put(&mut short, 112, 1);
    short.truncate(116); // no vertex or index bytes in this block
    let mesh = nif::parse(&blocks(&[("NiNode", node(&[1, 2])), ("BSTriShape", triangle(3)),
        ("BSTriShape", short), ("BSLightingShaderProperty", lighting(u32::MAX))])).unwrap();
    assert_eq!(mesh.shapes.len(), 1);
    assert_eq!(mesh.shapes[0].indices, [0, 1, 2]);
    assert!(mesh.size_mismatches.iter().any(|m| m.contains("geometry size")));
}

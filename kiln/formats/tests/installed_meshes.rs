//! Compatibility record for the player's shipped Skyrim SE meshes, including terrain and object LOD.
use kiln_formats::{bsa::Bsa, nif::{self, Shape, Xf}};
use std::path::PathBuf;

// An ordered, length-prefixed stream of words, independent of host endian and Rust's Hash impls.
struct Digest(u64);

impl Digest {
    fn word(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x100_0000_01b3);
    }
    fn text(&mut self, s: &str) {
        self.word(s.len() as u64);
        for b in s.bytes() { self.word(b.into()); }
    }
    fn floats<const N: usize>(&mut self, rows: &[[f32; N]]) {
        self.word(rows.len() as u64);
        for row in rows { for x in row { self.word(x.to_bits().into()); } }
    }
    fn xf(&mut self, xf: &Xf) {
        self.floats(&xf.m);
        self.floats(&[xf.t]);
        self.floats(&[[xf.s]]);
    }
    fn shape(&mut self, s: &Shape) {
        self.text(&s.name);
        self.floats(&s.positions);
        self.floats(&s.normals);
        self.floats(&s.uvs);
        self.floats(&s.tangents);
        self.floats(&s.bitangents);
        self.word(s.colors.len() as u64);
        for &rgba in &s.colors { self.word(u32::from_le_bytes(rgba).into()); }
        self.word(s.indices.len() as u64);
        for &i in &s.indices { self.word(i.into()); }
        self.word(s.segments.len() as u64);
        for r in &s.segments { self.word(r.start as u64); self.word(r.end as u64); }
        for path in [&s.diffuse, &s.normal_map, &s.glow] {
            self.word(path.is_some() as u64);
            if let Some(path) = path { self.text(path); }
        }
        self.word(s.face_maps.is_some() as u64);
        if let Some(paths) = &s.face_maps { for path in paths { self.text(path); } }
        self.floats(s.hair_tint.as_slice());
        self.word(s.skin.is_some() as u64);
        if let Some(sk) = &s.skin {
            self.word(sk.bones.len() as u64);
            for name in &sk.bones { self.text(name); }
            self.xf(&sk.skin_xf);
            self.word(sk.bone_xf.len() as u64);
            for xf in &sk.bone_xf { self.xf(xf); }
            self.floats(&sk.positions);
            self.floats(&sk.normals);
            self.floats(&sk.tangents);
            self.floats(&sk.bitangents);
            self.floats(&sk.weights);
            self.word(sk.indices.len() as u64);
            for &ids in &sk.indices { self.word(u32::from_le_bytes(ids).into()); }
        }
        let m = &s.mat;
        for value in [m.flags1, m.flags2, m.shader_type] { self.word(value.into()); }
        self.floats(&[m.uv_offset, m.uv_scale]);
        self.floats(&[m.emissive, m.specular]);
        self.floats(&[[m.emissive_mult, m.alpha, m.glossiness, m.specular_strength]]);
        self.word(s.alpha_test.map_or(256, u64::from));
        for flag in [s.effect_controller, s.alpha_blend, s.two_sided, s.billboard.is_some()] {
            self.word(flag as u64);
        }
        if let Some((xf, mode)) = &s.billboard { self.xf(xf); self.word((*mode).into()); }
    }
}

#[test]
#[ignore = "reads the player's shipped Skyrim SE archives"]
fn installed_mesh_digest() {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let mut digest = Digest(0xcbf29ce484222325);
    let mut count = 0;
    // These are the shipped archives containing NIFs. A player's extra mod archives
    // must not enter the compatibility record.
    for archive in [
        "Skyrim - Animations.bsa", "Skyrim - Meshes0.bsa", "Skyrim - Meshes1.bsa",
        "ccBGSSSE001-Fish.bsa", "ccBGSSSE025-AdvDSGS.bsa", "ccBGSSSE037-Curios.bsa",
        "ccQDRSSE001-SurvivalMode.bsa", "_ResourcePack.bsa",
    ] {
        let bsa = Bsa::open(&data.join(archive)).unwrap();
        let mut names: Vec<_> = bsa.names().filter(|p| [".nif", ".bto", ".btr"].iter().any(|e| p.ends_with(e))).collect();
        names.sort_unstable();
        digest.text(archive);
        for name in names {
            let bytes = bsa.read(name).unwrap().unwrap();
            digest.text(name);
            let mesh = nif::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            digest.word(mesh.shapes.len() as u64);
            for shape in &mesh.shapes { digest.shape(shape); }
            // Only these blocks distinguish the spell-art path from the world reader.
            if mesh.block_types.contains_key("BSEffectShaderProperty") || mesh.block_types.contains_key("NiBillboardNode") {
                let effect = nif::parse_effect(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
                digest.word(effect.shapes.len() as u64);
                for shape in &effect.shapes { digest.shape(shape); }
            }
            count += 1;
        }
    }
    eprintln!("{count} installed meshes: {:016x}", digest.0);
    // This digest changes only when decoding of the shipped files changes.
    // Update an intentional change in its own commit after reviewing the decoded differences.
    assert_eq!(digest.0, 0x4aca_0bb6_0068_df9c);
}

//! Native trunk and branch geometry for the same trees the far atlas represents.
//! BTT has source reference IDs and world positions. Its rotation field differs
//! from REFR rotation, so both the mesh selection and transform come from REFR.
use super::*;

pub(super) struct Stands {
    cards: HashSet<u32>,
    trees: BTreeMap<u32, Vec<(u32, Mat4)>>,
    pub(super) hidden: HashSet<u32>,
}

impl Stands {
    pub(super) fn new(refs: &[lod::TreeRef], ix: &esm::MergedIndex) -> Self {
        let cards: HashSet<u32> = refs.iter().map(|r| r.form).collect();
        // Deleted references never reach observe(), but their archived billboards can survive.
        let hidden = cards.iter().copied().filter(|&id| ix.get(id).is_some_and(|r|
            r.header.tag == *b"REFR" && r.header.flags & esm::REC_DELETED != 0
        )).collect();
        Self { cards, trees: BTreeMap::new(), hidden }
    }

    pub(super) fn observe(&mut self, files: &WorldFiles, r: &esm::Reference) -> bool {
        if !self.cards.contains(&r.form) {
            return false;
        }
        if !files.visible(r) {
            self.hidden.insert(r.form);
        } else if files.index().base_tag().get(&r.base) == Some(b"TREE") {
            self.trees.entry(r.base).or_default().push((r.form, placement(r)));
        }
        true
    }

    pub(super) fn upload(&mut self, ld: &mut Loader, files: &WorldFiles) -> HashSet<u32> {
        let mut matched = HashSet::new();
        for (base, trees) in std::mem::take(&mut self.trees) {
            let Some(model) = files.index().models().get(&base) else { continue };
            let snow = files.index().dir_material().get(&base).and_then(|&(_, material)| {
                files.index().materials().get(&material).and_then(|m| Snow::from_mato(&m.data))
            });
            let Some(shapes) = ld.model(model, false, true, true, snow, surf::TREE_STAND) else { continue };
            if shapes.is_empty() || shapes.iter().any(|&i| ld.parts[i].texture == 0) {
                continue;
            }
            for shape in shapes {
                ld.parts[shape].instances.extend(trees.iter().map(|&(_, m)| m));
            }
            matched.extend(trees.iter().map(|&(form, _)| form));
        }
        matched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_winning_reference_deletion_hides_the_archive_card() {
        use crate::test_install::{group, record, Profile};
        let profile = Profile::new();
        let trees = |flags| group(u32::from_le_bytes(*b"REFR"), esm::G_TOP, &record(b"REFR", flags, 0x900, &[]));
        profile.plugin("Skyrim.esm", 1, &[], &trees(0));
        let deleted = [trees(esm::REC_DELETED), record(b"STAT", esm::REC_DELETED, 0x901, &[])].concat();
        profile.plugin("Cut.esp", 0, &["Skyrim.esm"], &deleted);
        profile.plugin("Restore.esp", 0, &["Skyrim.esm"], &trees(0));
        // The BTT also names a non-reference tombstone and a form with no winning record.
        let cards = [0x900, 0x901, 0x902].map(|form| lod::TreeRef {
            form, kind: 0, pos: [0.; 3], scale: 1., rot: 0.,
        });
        for (active, expected) in [("*Cut.esp", HashSet::from([0x900])), ("*Cut.esp\n*Restore.esp", HashSet::new())] {
            let ix = esm::MergedIndex::build(&profile.order(active)).unwrap();
            assert_eq!(Stands::new(&cards, &ix).hidden, expected);
        }
    }

    #[test]
    #[ignore = "compares Tamriel tree LOD against the installed Whiterun conifers"]
    fn wall_pines_keep_the_reference_transform_and_an_atlas_fallback() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let block = files.assets().read(r"meshes\terrain\tamriel\trees\tamriel.4.4.-4.btt").unwrap().unwrap();
        let cards = lod::tree_refs(&block).unwrap();
        let refs = files.references(CellRect { lo: (4, -4), hi: (7, -1) }).unwrap();
        let scene = files.load_start(6, -6, 0).unwrap();
        // Dawnguard deletes trees in this shipped BTT. Compare the rendered card roots
        // with the winning records, including the surviving trees in the same block.
        let block = files.assets().read(r"meshes\terrain\tamriel\trees\tamriel.4.44.-16.btt").unwrap().unwrap();
        let dawnguard_cards = lod::tree_refs(&block).unwrap();
        let roots: HashSet<_> = scene.parts.iter().filter(|p| p.surface.flags & surf::BILLBOARD != 0)
            .flat_map(|p| p.vertices.iter().map(|v| v.pos.map(f32::to_bits))).collect();
        let mut deleted = 0;
        let mut surviving = 0;
        for card in dawnguard_cards {
            let Some(rec) = files.index().get(card.form) else { continue };
            let root = game_to_render().transform_point3(Vec3::from(card.pos)).to_array().map(f32::to_bits);
            if rec.header.tag == *b"REFR" && rec.header.flags & esm::REC_DELETED != 0 {
                assert!(!roots.contains(&root), "deleted BTT reference {:08X} still has a billboard", card.form);
                deleted += 1;
            } else if roots.contains(&root) {
                surviving += 1;
            }
        }
        assert!(deleted > 0 && surviving > 0, "expected both deleted and surviving tree cards");

        let mut verified = 0;
        for card in cards {
            let Some(r) = refs.iter().find(|r| r.form == card.form && files.visible(r)) else { continue };
            let model = format!(r"meshes\{}", kiln_formats::norm_path(&files.index().models()[&r.base]));
            let mut shapes = HashSet::new();
            let mut atlas = false;
            let root = game_to_render().transform_point3(Vec3::from(card.pos));
            for p in scene.parts.iter().filter(|p| p.surface.flags & surf::TREE_STAND != 0) {
                assert!(!p.solid && !p.water);
                if p.surface.flags & surf::BILLBOARD != 0 {
                    atlas |= p.vertices.iter().any(|v| Vec3::from(v.pos) == root);
                } else if let Some((mesh, shape)) = &p.mesh_key {
                    if mesh != &model {
                        continue;
                    }
                    for _ in p.instances.iter().filter(|&&m| m == placement(r)) {
                        assert!(shapes.insert(shape), "duplicate native tree shape");
                        let tex = &scene.textures[p.texture];
                        assert!(p.texture != 0 && tex.width.max(tex.height) <= 256);
                    }
                }
            }
            assert!(atlas && shapes.len() >= 2, "expected a BTT card plus trunk and branch geometry");
            verified += 1;
        }
        assert!(verified > 0);
        let mut tex_ids = HashSet::new();
        let mut bytes = 0usize;
        for p in scene.parts.iter().filter(|p| p.surface.flags & surf::TREE_STAND != 0 && p.mesh_key.is_some()) {
            bytes += p.vertices.len() * (std::mem::size_of::<Vertex>() + 4)
                + 4 * p.indices.len()
                + 128 * p.instances.len();
            tex_ids.insert(p.texture);
            tex_ids.extend(p.normal);
        }
        let textures: usize =
            tex_ids.into_iter().map(|t| scene.textures[t].levels.iter().map(Vec::len).sum::<usize>()).sum();
        println!(
            "native tree band: {:.2} MiB of meshes and transforms, {:.2} MiB of capped texture mips",
            bytes as f64 / 1048576.,
            textures as f64 / 1048576.
        );
    }
}

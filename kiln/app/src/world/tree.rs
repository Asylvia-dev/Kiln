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
    pub(super) fn new(refs: &[lod::TreeRef]) -> Self {
        Self { cards: refs.iter().map(|r| r.form).collect(), trees: BTreeMap::new(), hidden: HashSet::new() }
    }

    pub(super) fn observe(&mut self, files: &WorldFiles, r: &esm::Reference) -> bool {
        if !self.cards.contains(&r.form) {
            return false;
        }
        if !files.visible(r) {
            self.hidden.insert(r.form);
        } else if files.ix.base_tag().get(&r.base) == Some(b"TREE") {
            self.trees.entry(r.base).or_default().push((r.form, placement(r)));
        }
        true
    }

    pub(super) fn upload(&mut self, ld: &mut Loader, files: &WorldFiles) -> HashSet<u32> {
        let mut matched = HashSet::new();
        for (base, trees) in std::mem::take(&mut self.trees) {
            let Some(model) = files.ix.models().get(&base) else { continue };
            let snow = files.ix.dir_material().get(&base).and_then(|&(_, material)| {
                files.ix.materials().get(&material).and_then(|m| Snow::from_mato(&m.data))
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
    #[ignore = "compares Tamriel tree LOD against the installed Whiterun conifers"]
    fn wall_pines_keep_the_reference_transform_and_an_atlas_fallback() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap();
        let block = files.arch.read(r"meshes\terrain\tamriel\trees\tamriel.4.4.-4.btt").unwrap().unwrap();
        let cards = lod::tree_refs(&block).unwrap();
        let refs = files.references(CellRect { lo: (4, -4), hi: (7, -1) }).unwrap();
        let scene = files.load_start(6, -6, 0).unwrap();
        let mut verified = 0;
        for card in cards {
            let Some(r) = refs.iter().find(|r| r.form == card.form && files.visible(r)) else { continue };
            let model = format!(r"meshes\{}", kiln_formats::norm_path(&files.ix.models()[&r.base]));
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

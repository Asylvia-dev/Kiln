//! Walled cities keep their own detailed exteriors. Match only a placed architectural
//! stand-in with the same transform in a child world and with verifiable native BTO faces.
use super::*;

type Cell = (i32, i32);
type Cutout = (Option<u8>, bool);
type ShapeFaces = HashMap<usize, BTreeMap<usize, Cutout>>;

#[derive(Default)]
pub(super) struct Architecture {
    pub(super) proxies: HashSet<u32>,
    pub(super) blocks: HashMap<Cell, ShapeFaces>,
    detail: Vec<esm::Reference>,
}

fn mesh(arch: &Archives, path: &str) -> Option<nif::Mesh> {
    nif::parse(&arch.read(path).ok()??).ok()
}

fn bounds(mesh: &nif::Mesh) -> (Vec3, Vec3) {
    mesh.shapes
        .iter()
        .flat_map(|s| &s.positions)
        .fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &v| {
            (lo.min(Vec3::from(v)), hi.max(Vec3::from(v)))
        })
}

impl Architecture {
    pub(super) fn read(files: &WorldFiles) -> Result<Self, esm::EsmError> {
        let ix = &files.ix;
        let mut result = Self::default();
        // The suffix is a candidate, never sufficient proof of an exterior counterpart.
        let mut proxies_by_model = HashMap::<String, Vec<u32>>::new();
        for (&id, model) in &ix.models {
            let path = kiln_formats::norm_path(model);
            if ix.base_tag.get(&id) == Some(b"STAT") && path.starts_with(r"architecture\") {
                if let Some(stem) = path.strip_suffix("lod.nif") {
                    proxies_by_model.entry(format!("{stem}.nif")).or_default().push(id);
                }
            }
        }
        let candidates: HashMap<_, _> = ix
            .models
            .iter()
            .filter_map(|(&id, m)| proxies_by_model.get(&kiln_formats::norm_path(m)).map(|proxies| (id, proxies)))
            .collect();
        let children: HashSet<_> =
            ix.world_parent.iter().filter_map(|(&w, &p)| (p == files.world).then_some(w)).collect();
        let groups = ix
            .cells
            .iter()
            .filter(|(key, _)| children.contains(&key.0))
            .filter_map(|(key, c)| c.children.map(|group| (key.0, group)))
            .chain(ix.persistent.iter().filter(|(w, _)| children.contains(w)).map(|(&world, &g)| (world, g)));
        let mut possible = Vec::new();
        for (world, group) in groups {
            possible.extend(
                esm::Index::references(&files.plugin, group)?
                    .into_iter()
                    .filter(|r| candidates.contains_key(&r.base) && files.visible(r))
                    .map(|r| (world, r)),
            );
        }
        possible.sort_by_key(|(_, r)| r.form);
        possible.dedup_by_key(|(_, r)| r.form);
        let mut exteriors = HashMap::new();
        let mut blocks = HashMap::new();
        let mut triangles = 0;
        let mut pairs = Vec::new();
        for (world, detail) in possible {
            let cell = ((detail.pos[0] / 4096.).floor() as i32, (detail.pos[1] / 4096.).floor() as i32);
            let refs = match exteriors.entry(cell) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(files.references(CellRect::square(cell.0, cell.1, 0))?)
                }
            };
            let Some(proxy) = refs.iter().find(|p| {
                candidates[&detail.base].contains(&p.base)
                    && p.pos == detail.pos
                    && p.rot == detail.rot
                    && p.scale == detail.scale
                    && files.visible(p)
            }) else {
                continue;
            };
            if let Some(parts) = assembly(files, world, detail)? {
                pairs.push((proxy.clone(), parts, cell));
            }
        }
        // Bound the visual addition. Spend the budget on the largest silhouettes first.
        let mut ranked = Vec::new();
        for (proxy, detail, cell) in pairs {
            let Some(low) = mesh(&files.arch, &format!(r"meshes\{}", ix.models[&proxy.base])) else { continue };
            let (mut high_min, mut high_max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            let Some(tris) = detail.iter().try_fold(0usize, |total, member| {
                let high = mesh(&files.arch, &format!(r"meshes\{}", ix.models[&member.base]))?;
                // Assembly members have the anchor's rotation and scale. Compare their
                // combined silhouette in proxy space; a matching pivot alone may be only a lower hall.
                let offset = ref_rotation(proxy.rot).transpose() * (Vec3::from(member.pos) - Vec3::from(proxy.pos))
                    / proxy.scale;
                let (lo, hi) = bounds(&high);
                high_min = high_min.min(lo + offset);
                high_max = high_max.max(hi + offset);
                let member_tris: usize = high.shapes.iter().map(|s| s.indices.len() / 3).sum();
                (member_tris != 0).then_some(total + member_tris)
            }) else {
                continue;
            };
            if tris == 0 || tris > 32_768 {
                continue;
            }
            let (lo, hi) = bounds(&low);
            let tolerance = ((hi - lo) * 0.15).max(Vec3::splat(128.));
            if (high_min - lo).cmpgt(tolerance).any() || (hi - high_max).cmpgt(tolerance).any() {
                continue;
            }
            ranked.push(((hi - lo).length() * proxy.scale.abs(), proxy, detail, cell, low, tris));
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.form.cmp(&b.1.form)));
        for (_, proxy, detail, cell, low, tris) in ranked {
            if triangles + tris > 131_072 || result.proxies.contains(&proxy.form) {
                continue;
            }
            let block = (cell.0.div_euclid(4) * 4, cell.1.div_euclid(4) * 4);
            let bto = blocks.entry(block).or_insert_with(|| {
                mesh(&files.arch, &format!(r"meshes\terrain\tamriel\objects\tamriel.4.{}.{}.bto", block.0, block.1))
            });
            let Some(bto) = bto else { continue };
            let Some(found) = match_faces(bto, &low, &proxy, cell) else { continue };
            let taken = result.blocks.entry(block).or_default();
            if found.iter().any(|&(shape, start, _)| taken.get(&shape).is_some_and(|s| s.contains_key(&start))) {
                continue;
            }
            for (shape, start, cutout) in found {
                taken.entry(shape).or_default().insert(start, cutout);
            }
            result.proxies.insert(proxy.form);
            result.detail.extend(detail);
            triangles += tris;
        }
        Ok(result)
    }

    pub(super) fn place(&self, ld: &mut Loader, files: &WorldFiles) {
        for r in &self.detail {
            if let Some(shapes) = ld.model(&files.ix.models[&r.base], false, false, false, None, surf::CITY_DETAIL) {
                for i in shapes {
                    ld.parts[i].instances.push(placement(r));
                }
            }
        }
    }
}

/// Dragonsreach's one exterior proxy combines four separately placed WhiterunWorld
/// meshes. The stone tower and porch already have independent Tamriel placements.
/// These offsets are in the main hall's local game coordinates, measured from its
/// installed REFRs. Only admit the assembly if every member and transform agrees.
fn assembly(
    files: &WorldFiles,
    world: u32,
    main: esm::Reference,
) -> Result<Option<Vec<esm::Reference>>, esm::EsmError> {
    let path = kiln_formats::norm_path(&files.ix.models[&main.base]);
    let mut refs = Vec::new();
    if let Some(directory) = path.strip_suffix(r"\wrcastlemainbuilding01.nif") {
        for (name, offset) in [
            ("wrcastlewoodtower01.nif", [0., 0., 2213.6733]),
            ("wrcastlestonetowertop01.nif", [0., 1280., 1024.]),
            ("wrcastleentrance01.nif", [0., -1024., -512.]),
        ] {
            let expected = Vec3::from(main.pos) + ref_rotation(main.rot) * (Vec3::from(offset) * main.scale);
            let cell = ((expected.x / 4096.).floor() as i32, (expected.y / 4096.).floor() as i32);
            let model = format!(r"{directory}\{name}");
            let mut matches = |r: &esm::Reference| {
                files.ix.models.get(&r.base).is_some_and(|m| kiln_formats::norm_path(m) == model)
                    && r.rot == main.rot
                    && r.scale == main.scale
                    && files.visible(r)
                    && Vec3::from(r.pos).distance_squared(expected) <= 0.25 * 0.25
            };
            if files.references(CellRect::square(cell.0, cell.1, 0))?.iter().any(&mut matches) {
                return Ok(None);
            }
            let groups = [
                files.ix.cells.get(&(world, cell.0, cell.1)).and_then(|c| c.children),
                files.ix.persistent.get(&world).copied(),
            ];
            let mut member = None;
            for group in groups.into_iter().flatten() {
                member = esm::Index::references(&files.plugin, group)?.into_iter().find(&mut matches);
                if member.is_some() {
                    break;
                }
            }
            let Some(member) = member else { return Ok(None) };
            refs.push(member);
        }
    }
    refs.push(main);
    Ok(Some(refs))
}

/// Match all three transformed vertices and consume each BTO triangle once. Native
/// level-four geometry preserves these vertices to floating-point export precision.
/// Fail the entire building if the installed BTO was simplified or regenerated.
fn match_faces(
    bto: &nif::Mesh,
    model: &nif::Mesh,
    r: &esm::Reference,
    cell: Cell,
) -> Option<Vec<(usize, usize, Cutout)>> {
    let slot = (cell.0.rem_euclid(4) * 4 + cell.1.rem_euclid(4)) as usize;
    let mut native = Vec::new();
    for (si, sh) in bto.shapes.iter().enumerate() {
        if sh.segments.len() > 16 {
            continue;
        }
        let Some(range) = sh.segments.get(slot) else { continue };
        for start in range.clone().step_by(3) {
            let v = std::array::from_fn::<_, 3, _>(|k| Vec3::from(sh.positions[sh.indices[start + k] as usize]));
            native.push(((v[0].x + v[1].x + v[2].x) / 3., si, start, v));
        }
    }
    native.sort_by(|a, b| a.0.total_cmp(&b.0));
    let rot = ref_rotation(r.rot);
    let mut found = Vec::new();
    let mut used = HashSet::new();
    const EPS: f32 = 0.125; // less than 2 mm in render space
    for sh in &model.shapes {
        let pos: Vec<_> = sh.positions.iter().map(|&p| Vec3::from(r.pos) + rot * (Vec3::from(p) * r.scale)).collect();
        for face in sh.indices.chunks_exact(3) {
            let v = [pos[face[0] as usize], pos[face[1] as usize], pos[face[2] as usize]];
            let x = (v[0].x + v[1].x + v[2].x) / 3.;
            let first = native.partition_point(|t| t.0 < x - EPS);
            let (_, si, start, _) =
                native[first..].iter().take_while(|t| t.0 <= x + EPS).find(|(_, si, start, n)| {
                    !used.contains(&(*si, *start))
                        && (0..3).any(|offset| {
                            [1, 2].iter().any(|stride| {
                                (0..3).all(|k| v[k].distance_squared(n[(offset + k * stride) % 3]) <= EPS * EPS)
                            })
                        })
                })?;
            used.insert((*si, *start));
            found.push((*si, *start, (sh.alpha_test, sh.two_sided)));
        }
    }
    (!found.is_empty()).then_some(found)
}

/// The baked object atlas contains many unrelated surfaces. Restore the source cutout
/// threshold and sidedness only on triangles proven to belong to that source material.
pub(super) fn add_proxy_parts(ld: &mut Loader, sh: &nif::Shape, split: &BTreeMap<usize, Cutout>, transform: Mat4) {
    let mut groups = BTreeMap::<Cutout, Vec<u32>>::new();
    for (&start, &cutout) in split {
        groups.entry(cutout).or_default().extend_from_slice(&sh.indices[start..start + 3]);
    }
    let texture = ld.texture(sh.diffuse.as_deref());
    for ((threshold, two_sided), indices) in groups {
        let mut remap = HashMap::new();
        let mut vertices = Vec::new();
        let indices = indices
            .into_iter()
            .map(|i| {
                *remap.entry(i).or_insert_with(|| {
                    let k = i as usize;
                    vertices.push(Vertex {
                        pos: sh.positions[k],
                        normal: sh.normals[k],
                        uv: sh.uvs[k],
                        color: sh.colors.get(k).copied().unwrap_or([255; 4]),
                    });
                    (vertices.len() - 1) as u32
                })
            })
            .collect();
        let mut surface = Surface::from_nif(sh, false, false);
        surface.emissive = [0.; 3];
        surface.flags |= surf::DISTANT | surf::CITY_PROXY;
        ld.parts.push(Part {
            lod_cells: Vec::new(),
            mesh_key: None,
            vertices,
            indices,
            texture,
            normal: None,
            tangents: Vec::new(),
            surface,
            alpha_test: threshold.map(|t| t as f32 / 255.),
            two_sided: two_sided || threshold.is_some(),
            instances: vec![transform],
            solid: false,
            water: false,
            land: None,
            pbr: Pbr::NONE,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "validates the installed exterior/child references and exact BTO ownership"]
    fn installed_whiterun_city_replacements() {
        let files = WorldFiles::open(&find_data_dir(None).unwrap()).unwrap();
        let city = &files.city;
        let replaced: usize = city.blocks.values().flat_map(|b| b.values()).map(|s| s.len()).sum();
        println!("{} paired city exteriors, {} identified BTO triangles", city.proxies.len(), replaced);
        for r in &city.detail {
            println!("child {:06x} {}", r.form, files.ix.models[&r.base]);
        }
        let castle = city.detail.iter().find(|r| r.form == 0x056ac0).expect("Dragonsreach child REFR");
        assert!(city.proxies.contains(&0x05d2be));
        for form in [0x08fc42, 0x056ac2, 0x056abf] {
            assert!(city.detail.iter().any(|r| r.form == form));
        }
        let near = load_near(&files, CellRect::square(6, 0, 0), true).unwrap();
        let proxy: Vec<_> = near
            .ld
            .parts
            .iter()
            .filter(|p| p.surface.flags & surf::COLLISION_ONLY != 0 && p.instances.contains(&placement(castle)))
            .collect();
        assert!(proxy.iter().all(|p| p.solid));
        assert_eq!(proxy.iter().map(|p| p.indices.len() / 3).sum::<usize>(), 1328);
        let scene = files.load_start(6, -6, 0).unwrap();
        let high: Vec<_> = scene
            .parts
            .iter()
            .filter(|p| p.surface.flags & surf::CITY_DETAIL != 0 && p.instances.contains(&placement(castle)))
            .collect();
        assert_eq!(high.iter().map(|p| p.indices.len() / 3).sum::<usize>(), 12394);
        assert!(high
            .iter()
            .all(|p| !p.solid && p.texture != 0 && p.normal.is_some() && scene.textures[p.texture].width <= 1024));
        let parts: Vec<_> = scene.parts.iter().filter(|p| p.surface.flags & surf::CITY_DETAIL != 0).collect();
        let triangles: usize = parts.iter().map(|p| p.indices.len() / 3 * p.instances.len()).sum();
        let maps: HashSet<_> = parts.iter().flat_map(|p| [Some(p.texture), p.normal]).flatten().collect();
        let texture_bytes: usize =
            maps.iter().map(|&i| scene.textures[i].levels.iter().map(|m| m.len()).sum::<usize>()).sum();
        println!(
            "{triangles} detailed city triangles, {} native maps, {:.1} MiB before GPU sharing",
            maps.len(),
            texture_bytes as f64 / 1048576.
        );
        let distant: Vec<_> = scene.parts.iter().filter(|p| p.surface.flags & surf::CITY_PROXY != 0).collect();
        assert_eq!(distant.iter().map(|p| p.indices.len() / 3).sum::<usize>(), replaced);
        assert!(distant.iter().any(|p| p.alpha_test == Some(128. / 255.)));
    }
}

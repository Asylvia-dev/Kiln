//! A CELL and its local reference geometry. Exterior terrain, water, LOD and streaming never
//! enter this coordinate space. Both game modes pick the nearest visible mesh from the eye.
use super::*;
use std::error::Error;

impl WorldFiles {
    pub(crate) fn index(&self) -> &esm::MergedIndex { &self.ix }
    pub(crate) fn archives(&self) -> &Archives { &self.arch }
    pub(crate) fn world_id(&self) -> u32 { self.world }

    pub(crate) fn item_names(&self) -> Result<HashMap<u32, String>, Box<dyn Error>> {
        // Localized FULLs already prefer loose STRINGS. Keep their archive fallback
        // in the same directory order as the rest of the game.
        let mut strings = Archives::from_load_order(self.ix.order())?;
        strings.archives = Archives::open_data_dir(self.ix.order().data_dir())?;
        self.ix.item_names(&strings)
    }

    pub(crate) fn references_at(&self, cell: (i32, i32), radius: i32) -> Result<Vec<esm::Reference>, esm::EsmError> {
        self.references(CellRect::square(cell.0, cell.1, radius))
    }

    /// The caller scopes the taken session-global reference IDs to this interior.
    pub(crate) fn load_interior(&self, cell: u32, taken: &HashSet<u32>) -> Result<WorldData, Box<dyn Error>> {
        let mut point_lights = Vec::new();
        let mut refs = self.ix.placements_with_lights(cell, |r, l| {
            if !taken.contains(&r.form) && self.visible(r) && l.flags & esm::lights::OFF_BY_DEFAULT == 0
                && l.radius > 0.0 && l.fade > 0.0 {
                point_lights.push(PlacedLight {
                    form: r.form, pos: game_to_render().transform_point3(r.pos.into()),
                    radius: l.radius * UNIT_M, color: l.color, fade: l.fade, flags: l.flags,
                    period: l.period, intensity_amplitude: l.intensity_amplitude,
                    movement_amplitude: l.movement_amplitude * UNIT_M,
                    near_clip: l.near_clip * UNIT_M, shadow_bias: l.shadow_bias,
                });
            }
        })?;
        point_lights.sort_unstable_by_key(|light| light.form);
        refs.retain(|r| !taken.contains(&r.form));
        let light = self.ix.interior_lighting(cell)?;
        let mut interior_instances = Vec::new();
        let (mut ld, placed, count, hidden, no_model) = place_references(self, &refs, true, Some(&mut interior_instances));
        let overrides = finish_materials(&mut ld, &mut []);
        let stats = format!("interior {cell:08X}: {count} placed ({hidden} hidden, {no_model} without a model), {} parts, {} textures ({} missing); {overrides}",
            ld.parts.len(), ld.textures.len(), ld.missing_tex);
        // The shared water bind group is mandatory even in dry rooms. Texture 0 is white
        // and the neutral flow pixel has zero strength. There are no water draws.
        let water_look = WaterLook {
            flow: TexData { format: dds::Format::Rgba8, width: 1, height: 1, levels: vec![vec![128,128,0,0]] },
            flow_origin: [0.; 2], flow_size: 1., still: 0, flowing: 0,
        };
        Ok(WorldData {
            point_lights, interior_light: Some(light), interior_instances, centre: (0, 0), placed, texture_keys: ld.texture_keys,
            textures: ld.textures, parts: ld.parts, land_textures: Vec::new(), terrain: HashMap::new(),
            water_look, water: Vec::new(), snow_maps: [None; 4], cloud_maps: None, stats,
        })
    }

    /// Only the eligible references of the current place are retained. Geometry uses the
    /// same decoded visual triangles and reference transform as the world loader.
    pub(crate) fn activation_meshes(&self, refs: &[esm::Reference]) -> Result<ActivationMeshes, Box<dyn Error>> {
        let mut targets = Vec::new();
        let mut meshes = HashMap::new();
        for r in refs.iter().filter(|r| self.visible(r)) {
            let Some(model) = self.ix.models().get(&r.base) else { continue };
            if !meshes.contains_key(model) {
                let model_path = kiln_formats::norm_path(model);
                if hidden_model(&model_path) { continue; }
                let path = format!("meshes\\{model_path}");
                let Some(bytes) = self.arch.read(&path)? else { continue };
                let mesh = nif::parse(&bytes)?;
                meshes.insert(model, mesh.shapes);
            }
            let m = placement(r);
            let mut triangles = Vec::new();
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for shape in meshes[model].iter().filter(|s| !fire_refraction(s)) {
                let vertices: Vec<_> = shape.positions.iter().map(|&p| m.transform_point3(p.into())).collect();
                for f in shape.indices.chunks_exact(3) {
                    let triangle = [f[0], f[1], f[2]].map(|i| vertices[i as usize]);
                    for &p in &triangle {
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                    triangles.push(triangle);
                }
            }
            if !triangles.is_empty() {
                targets.push(Target { form: r.form, lo, hi, triangles });
            }
        }
        Ok(ActivationMeshes(targets))
    }
}

impl WorldData {
    /// Keep native mesh batches intact while removing every shape of precisely one reference.
    /// Returns the batches whose GPU instance counts and transforms need refreshing.
    pub(crate) fn remove_interior_reference(&mut self, form: u32) -> Vec<usize> {
        self.point_lights.retain(|light| light.form != form);
        let mut changed = Vec::new();
        for (i, forms) in self.interior_instances.iter_mut().enumerate() {
            if let Some(slot) = forms.iter().position(|&f| f == form) {
                forms.swap_remove(slot);
                self.parts[i].instances.swap_remove(slot);
                changed.push(i);
            }
        }
        if !changed.is_empty() { self.placed.retain(|p| p.form != form); }
        changed
    }
}

struct Target {
    form: u32,
    lo: Vec3,
    hi: Vec3,
    triangles: Vec<[Vec3; 3]>,
}

#[derive(Default)]
pub(crate) struct ActivationMeshes(Vec<Target>);

impl ActivationMeshes {
    pub(crate) fn centre(&self, form: u32) -> Option<Vec3> {
        self.0.iter().find(|t| t.form == form).map(|t| (t.lo + t.hi) * 0.5)
    }

    pub(crate) fn remove(&mut self, form: u32) {
        self.0.retain(|t| t.form != form);
    }

    pub(crate) fn pick(&self, eye: Vec3, forward: Vec3, reach: f32, collision: &Collision) -> Option<u32> {
        self.pick_from_camera(eye, forward, eye, reach, collision)
    }

    /// The crosshair selects the actual camera-visible surface. In third person the player's
    /// eye must independently be able to reach that point with no intervening wall.
    pub(crate) fn pick_from_camera(&self, camera: Vec3, forward: Vec3, eye: Vec3, reach: f32, collision: &Collision) -> Option<u32> {
        let dir = forward.try_normalize()?;
        let mut nearest = camera.distance(eye) + reach;
        let end = camera + dir * nearest;
        let (lo, hi) = (camera.min(end), camera.max(end));
        let mut hit = None;
        for t in &self.0 {
            if t.hi.cmplt(lo).any() || t.lo.cmpgt(hi).any() { continue; }
            for &tri in &t.triangles {
                if let Some(d) = ray_distance(camera, dir, tri).filter(|&d| d <= nearest) {
                    hit = Some(t.form);
                    nearest = d;
                }
            }
        }
        let hit = hit?;
        // A solid target itself will also appear in the collision query at the same distance.
        let blocked = |from, ray, distance| collision.raycast_distance(from, ray, distance).is_some_and(|d| d + 0.0001 < distance);
        if blocked(camera, dir, nearest) { return None; }
        if camera != eye {
            let to_hit = camera + dir * nearest - eye;
            let distance = to_hit.length();
            if distance > reach || blocked(eye, to_hit, distance) { return None; }
        }
        Some(hit)
    }
}

impl Collision {
    /// Nearest solid mesh face on a finite ray, in metres.
    pub(crate) fn raycast_distance(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<f32> {
        let dir = dir.try_normalize()?;
        let end = origin + dir * max_distance;
        let mut hit = None;
        self.tris_in_box(origin.min(end), origin.max(end), |tri| {
            if let Some(d) = ray_distance(origin, dir, tri).filter(|&d| d <= hit.unwrap_or(max_distance)) {
                hit = Some(d);
            }
        });
        hit
    }
}

fn ray_distance(eye: Vec3, dir: Vec3, [a,b,c]: [Vec3; 3]) -> Option<f32> {
    let (ab, ac) = (b - a, c - a);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-9 { return None; }
    let offset = eye - a;
    let u = offset.dot(p) / det;
    let q = offset.cross(ab);
    let v = dir.dot(q) / det;
    let distance = ac.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && distance >= 0.0).then_some(distance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_hits_the_nearest_visible_triangle_in_reach() {
        let target = |form, z| {
            let tri = [Vec3::new(-1., -1., z), Vec3::new(1., -1., z), Vec3::new(-1., 1., z)];
            Target { form, lo: tri[0], hi: Vec3::new(1., 1., z), triangles: vec![tri] }
        };
        let mut meshes = ActivationMeshes(vec![target(1, 2.), target(2, 1.)]);
        let collision = Collision::from_parts((0, 0), &[], vec![], HashMap::new());
        let eye = Vec3::new(-0.25, -0.25, 0.);
        assert_eq!(meshes.pick(eye, Vec3::Z, 3., &collision), Some(2));
        assert_eq!(meshes.pick(eye, Vec3::NEG_Z, 3., &collision), None);
        assert_eq!(meshes.pick(eye, Vec3::Z, 0.5, &collision), None);
        // Upper right corner is in the object's AABB but outside its actual shape.
        assert_eq!(meshes.pick(Vec3::new(0.75, 0.75, 0.), Vec3::Z, 3., &collision), None);
        meshes.remove(2);
        assert_eq!(meshes.pick(eye, Vec3::Z, 3., &collision), Some(1));
        // The shoulder camera sights a point the parallel eye ray misses.
        let shoulder = Vec3::new(-0.25, -0.25, -2.);
        let side_eye = Vec3::new(1.1, -0.25, 1.5);
        assert_eq!(meshes.pick(side_eye, Vec3::Z, 2., &collision), None);
        assert_eq!(meshes.pick_from_camera(shoulder, Vec3::Z, side_eye, 2., &collision), Some(1));
        assert_eq!(meshes.pick_from_camera(shoulder, Vec3::Z, side_eye, 1., &collision), None);
        let wall = Part {
            mesh_key: None, lod_cells: vec![], vertices: target(0, 1.).triangles[0].map(|pos| Vertex {
                pos: pos.into(), normal: Vec3::Z.into(), uv: [0.; 2], color: [255; 4]
            }).to_vec(), indices: vec![0, 1, 2], texture: 0, normal: None, tangents: vec![],
            surface: Surface::PLAIN, alpha_test: None, two_sided: true, instances: vec![Mat4::IDENTITY],
            solid: true, water: false, land: None, pbr: Pbr::NONE
        };
        let collision = Collision::from_parts((0, 0), &[wall], vec![], HashMap::new());
        assert_eq!(meshes.pick(eye, Vec3::Z, 3., &collision), None);
        // An eye past the wall cannot reach a point the camera can't see. Conversely, a
        // camera that can see over or around a wall cannot reach through it for the eye.
        assert_eq!(meshes.pick_from_camera(shoulder, Vec3::Z, side_eye, 2., &collision), None);
        let clear_camera = Vec3::new(-0.25, -0.25, 1.5);
        assert_eq!(meshes.pick_from_camera(clear_camera, Vec3::Z, eye, 3., &collision), None);
    }

    #[test]
    #[ignore = "installed Skyrim SE"]
    fn both_stops_offer_only_drawn_reference_meshes() {
        let data = find_data_dir(None).expect("installed Skyrim");
        let files = WorldFiles::open(&data).unwrap();
        let names = files.item_names().unwrap();
        for edid in ["RiverwoodRiverwoodTrader", "RiverwoodSleepingGiantInn"] {
            let cell = files.ix.interior_by_edid()[edid];
            let refs = files.ix.placements(cell).unwrap();
            let eligible: Vec<_> = refs.into_iter().filter(|r| r.teleport.is_some() || names.contains_key(&r.base)).collect();
            let targets = files.activation_meshes(&eligible).unwrap();
            let mut room = files.load_interior(cell, &HashSet::new()).unwrap();
            assert!(room.terrain.is_empty() && room.water.is_empty() && room.interior_light.is_some());
            // Independent survey of the installed REFR/LIGH data. Candle flame add-ons
            // are particle art; each hearth has one separate shadow light above its wood.
            let (n, id, radius, pos) = if edid == "RiverwoodSleepingGiantInn" {
                (8, 0x9dcf1, 521.6769, [-512.7169, -0.1004, 170.9169])
            } else {
                (5, 0x5abcd, 575.8381, [-193.6641, 59.4741, 85.0553])
            };
            assert_eq!(room.point_lights.len(), n);
            assert!(room.point_lights.windows(2).all(|p| p[0].form < p[1].form));
            let fire = room.point_lights.iter().find(|l| l.form == id).unwrap();
            assert_eq!((fire.color, fire.flags, fire.fade), ([173, 103, 52], 0x1009, 3.0));
            assert!((fire.radius - radius * UNIT_M).abs() < 1e-5);
            assert!(fire.pos.distance(game_to_render().transform_point3(pos.into())) < 1e-5);
            // The source has no mesh, so removing it only updates the light list.
            assert!(room.remove_interior_reference(id).is_empty());
            assert_eq!(room.point_lights.len(), n - 1);
            assert!(room.point_lights.iter().all(|l| l.form != id));
            if edid == "RiverwoodSleepingGiantInn" {
                // Keep the actual hearth wood and ash. Its heat haze is a separate NIF
                // shape with a distortion map; a solid coloured polygon here blocks the view.
                let hearth: Vec<_> = room.parts.iter().filter_map(|p| p.mesh_key.as_ref())
                    .filter(|(path, _)| path.ends_with("fireplacewood01burning.nif")).map(|(_, shape)| *shape).collect();
                assert_eq!(hearth, [0, 1]);
            }
            for r in &eligible {
                let drawn = room.placed.iter().any(|placed| placed.form == r.form);
                assert_eq!(targets.centre(r.form).is_some(), drawn, "{edid} {:06X}", r.form);
            }
        }
    }

    #[test]
    #[ignore = "installed Skyrim SE"]
    fn trader_pickup_preserves_sibling_instances_and_matches_a_fresh_load() {
        let data = find_data_dir(None).expect("installed Skyrim");
        let files = WorldFiles::open(&data).unwrap();
        let cell = files.ix.interior_by_edid()["RiverwoodRiverwoodTrader"];
        let refs = files.ix.placements(cell).unwrap();
        let mut room = files.load_interior(cell, &HashSet::new()).unwrap();
        let mut seen = HashMap::new();
        let (sibling, item) = refs.iter().filter(|r|
            files.ix.base_tag().get(&r.base).is_some_and(esm::interior::takeable)
            && room.placed.iter().any(|p| p.form == r.form)
        ).find_map(|r| seen.insert(r.base, r.form).map(|first| (first, r.form))).expect("two instances of one item");
        let changed = room.remove_interior_reference(item);
        assert!(!changed.is_empty());
        assert!(room.remove_interior_reference(item).is_empty());
        assert!(room.placed.iter().any(|p| p.form == sibling));
        assert!(!room.placed.iter().any(|p| p.form == item));
        assert!(room.parts.iter().zip(&room.interior_instances).all(|(p, forms)| p.instances.len() == forms.len()));
        let fresh = files.load_interior(cell, &HashSet::from([item])).unwrap();
        let total_instances = |w: &WorldData| w.parts.iter().map(|p| p.instances.len()).sum::<usize>();
        assert_eq!(total_instances(&room), total_instances(&fresh));
        assert_eq!(Collision::build(&room).triangle_count(), Collision::build(&fresh).triangle_count());
    }
}

//! Select the coordinate space before preparing a stream. The install, assets and
//! material cache can be shared, but a CELL or a persistent group belongs to one WRLD.
use super::*;

const USE_LAND: u16 = 0x01;
const USE_LOD: u16 = 0x02;
const USE_WATER: u16 = 0x08;
pub(super) const NO_LOD_WATER: u8 = 0x08;
pub(super) const NO_GRASS: u8 = 0x80;

type Cell = (i32, i32);

pub(super) struct Landscape {
    /// Grid coordinate to the CELL supplying its landscape, including inherited terrain.
    pub(super) cells: HashMap<Cell, u32>,
    // Keys identify one vertex shared by up to four cells. Only child worlds
    // with inherited LAND need this index.
    edge_heights: HashMap<(i32, i32), f32>,
}

fn boundary() -> impl Iterator<Item = (usize, usize)> {
    (0..=32).flat_map(|i| [(i, 0), (i, 32)])
        .chain((1..32).flat_map(|j| [(0, j), (32, j)]))
}

impl Landscape {
    pub(super) fn read(ix: &esm::MergedIndex, world: u32, inherited: Option<&Self>) -> Result<Self, esm::EsmError> {
        let mut cells = HashMap::new();
        let mut child_grids = BTreeMap::new();
        for ((w, x, y), cell) in ix.cells() {
            if w != world { continue; }
            let key = (x, y);
            if ix.children(cell.form).iter().any(|&id| ix.get(id).is_some_and(|r| r.header.tag == *b"LAND")) {
                cells.insert(key, cell.form);
                if inherited.is_some() { child_grids.insert(key, cell.form); }
            } else if let Some(&source) = inherited.and_then(|land| land.cells.get(&key)) {
                cells.insert(key, source);
            }
        }
        let mut edge_heights = HashMap::new();
        if let Some(parent) = inherited {
            // Several Whiterun LAND overrides sculpt right up to a cell boundary.
            // The adjacent inherited grid still has Tamriel's height. Publish the
            // sculpted height to every copy, including a diagonal neighbor at corners.
            // Ordered cells also give a stable owner if two edits share a vertex.
            for ((x, y), cell) in child_grids {
                let Some(child) = ix.land(cell)? else { continue };
                let parent = parent.land(ix, (x, y))?;
                for (i, j) in boundary() {
                    let h = child.heights[j * 33 + i];
                    if parent.as_ref().is_none_or(|p| p.heights[j * 33 + i] != h) {
                        edge_heights.entry((x * 32 + i as i32, y * 32 + j as i32)).or_insert(h);
                    }
                }
            }
        }
        Ok(Self { cells, edge_heights })
    }

    pub(super) fn land(&self, ix: &esm::MergedIndex, (x, y): Cell) -> Result<Option<esm::Land>, esm::EsmError> {
        let Some(&cell) = self.cells.get(&(x, y)) else { return Ok(None) };
        let mut land = ix.land(cell)?;
        if let Some(land) = land.as_mut().filter(|_| !self.edge_heights.is_empty()) {
            for (i, j) in boundary() {
                if let Some(&h) = self.edge_heights.get(&(x * 32 + i as i32, y * 32 + j as i32)) {
                    land.heights[j * 33 + i] = h;
                }
            }
        }
        Ok(land)
    }
}

impl WorldFiles {
    pub(crate) fn child_world(self: &Arc<Self>, edid: &str) -> Result<Arc<Self>, Box<dyn std::error::Error>> {
        let &world = self.session.index.world_by_edid().get(edid).ok_or_else(|| format!("missing worldspace {edid}"))?;
        if self.session.index.world_parent().get(&world) != Some(&self.world) {
            return Err(format!("{edid} does not belong to the active parent worldspace").into());
        }
        let flags = self.session.index.world_parent_flags().get(&world).copied().unwrap_or(0);
        if flags & USE_LOD == 0 {
            return Err(format!("{edid} needs its own distant asset set").into());
        }
        let inherited = (flags & USE_LAND != 0).then_some(&self.landscape);
        let landscape = Landscape::read(&self.session.index, world, inherited)?;
        let mut child = Self {
            session: self.session.clone(), world,
            parent: Some(self.clone()), landscape, city: Default::default(), persistent: Default::default(),
            persistent_ids: Default::default(), disabled: self.disabled.clone(), overrides: self.overrides.clone(),
            texture_cache: self.texture_cache.clone(),
        };
        child.index_persistent()?;
        Ok(Arc::new(child))
    }

    pub(super) fn index_persistent(&mut self) -> Result<(), esm::EsmError> {
        if let Some(&cell) = self.session.index.persistent_cells.get(&self.world) {
            for r in self.session.index.placements(cell)? {
                let key = ((r.pos[0] / 4096.0).floor() as i32, (r.pos[1] / 4096.0).floor() as i32);
                if self.persistent_ids.insert(r.form) { self.persistent.entry(key).or_default().push(r); }
            }
        }
        Ok(())
    }

    pub(crate) fn has_land(&self, cell: Cell) -> bool { self.landscape.cells.contains_key(&cell) }

    /// The renderer marks a published square ready for objects. In a child
    /// world every cell in that square must actually replace its parent's LOD.
    pub(crate) fn stream_radius(&self, (x, y): Cell, requested: i32) -> i32 {
        if self.parent.is_none() { return requested; }
        if !self.has_land((x, y)) { return 0; }
        for r in 1..=requested {
            if (-r..=r).any(|i| [(x + i, y - r), (x + i, y + r), (x - r, y + i), (x + r, y + i)]
                .into_iter().any(|cell| !self.has_land(cell))) {
                return r - 1;
            }
        }
        requested
    }

    pub(crate) fn persistent_doors(&self) -> impl Iterator<Item = &esm::Reference> {
        self.persistent.values().flatten().filter(|r| {
            r.teleport.is_some() && self.session.index.base_tag().get(&r.base) == Some(b"DOOR") && self.visible(r)
        })
    }

    pub(super) fn flags(&self) -> u8 { self.session.index.world_flags().get(&self.world).copied().unwrap_or(0) }

    pub(super) fn default_water(&self) -> Option<f32> {
        let flags = self.session.index.world_parent_flags().get(&self.world).copied().unwrap_or(0);
        if let Some(parent) = self.parent.as_ref().filter(|_| flags & USE_WATER != 0) {
            return parent.default_water();
        }
        self.session.index.world_water().get(&self.world).copied()
    }

    pub(super) fn lod_source(&self) -> &Self {
        self.parent.as_deref().map_or(self, Self::lod_source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "checks a sparse static Whiterun view against the installed Tamriel backdrop"]
    fn southern_city_edge_keeps_parent_lod_in_missing_cells() {
        let parent = Arc::new(WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap());
        let city = parent.child_world("WhiterunWorld").unwrap();
        let view = city.load_static(4, -5, 1).unwrap();
        let to_render = game_to_render();
        // The southern row of this nominal 3x3 block has no child cells.
        // Its parent LAND must remain visible right up to the child grid.
        for x in 3..=5 {
            for (y, far) in [(-5, false), (-6, true)] {
                assert_eq!(view.terrain.contains_key(&(x, y)), !far);
                let land = parent.source_land((x, y)).unwrap().unwrap();
                let mid = to_render.transform_point3(Vec3::new(
                    (x as f32 + 0.5) * 4096., (y as f32 + 0.5) * 4096., land.heights[16 * 33 + 16],
                ));
                let found = view.parts.iter().filter(|p| p.surface.flags & surf::LAND_PAINT != 0)
                    .any(|p| p.vertices.iter().any(|v| Vec3::from(v.pos).distance(mid) < 0.001));
                assert_eq!(found, far, "parent LOD midpoint at ({x}, {y})");
            }
        }
        assert!(view.parts.iter().flat_map(|p| &p.lod_cells)
            .any(|(indices, (x, y))| *y == -6 && (3..=5).contains(x) && !indices.is_empty()),
            "missing native Tamriel object LOD in the uncovered southern row");
    }

    #[test]
    #[ignore = "checks the local Whiterun LAND overrides and water against the installed load order"]
    fn child_inherits_only_missing_land_and_preserves_its_water() {
        let parent = Arc::new(WorldFiles::open(&find_data_dir(None).expect("Skyrim SE Data")).unwrap());
        let city = parent.child_world("WhiterunWorld").unwrap();
        assert!(Arc::ptr_eq(&parent.session, &city.session));
        assert!(std::ptr::eq(city.lod_source(), parent.as_ref()));
        assert!(city.flags() & NO_GRASS != 0 && city.flags() & NO_LOD_WATER != 0);
        assert_eq!(city.default_water(), Some(-14000.0));
        for wet in [(8, -4), (9, -2)] {
            assert_eq!(city.cell_water(wet), Some(-5050.0));
        }
        let mut checked = 0;
        let mut inherited = 0;
        for (x, y) in city.land_cells() {
            let cell = city.index().cell_at(city.world, x, y).unwrap();
            let raw = city.index().land(cell.form).unwrap();
            let expected = raw.unwrap_or_else(|| {
                inherited += 1;
                parent.source_land((x, y)).unwrap().expect("inherited parent LAND")
            });
            checked += 1;
            let actual = city.source_land((x, y)).unwrap().unwrap();
            assert_eq!(actual.base_tex, expected.base_tex, "LAND paint ({x},{y})");
            for j in 1..32 {
                assert_eq!(actual.heights[33*j + 1 .. 33*j + 32], expected.heights[33*j + 1 .. 33*j + 32],
                    "authored LAND interior ({x},{y}) row {j}");
            }
        }
        assert_eq!((checked - inherited, inherited), (7, 106));
        assert!(!city.has_land((5, -11)) && parent.has_land((5, -11)));
    }
}

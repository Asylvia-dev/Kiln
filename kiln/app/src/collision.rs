//! Collision against the world's own triangles (terrain + solid meshes), in render space.
//! A uniform grid of triangles; the character is two stacked spheres above a step height.

use crate::world::{terrain_height, Part, WorldData};
use std::collections::{BTreeMap, HashMap};
use glam::Vec3;
use kiln_core::player::{Ground, STEP};

const CELL: f32 = 4.0;

struct Tri {
    a: Vec3,
    b: Vec3,
    c: Vec3,
    n: Vec3,
}

/// Each chunk owns an independently built triangle grid. Geometry is queried by its actual
/// extent, since a bridge or rock can project well beyond its placement's exterior cell.
pub struct Collision {
    chunks: BTreeMap<(i32, i32), Grid>,
    pub half_extent: (f32, f32, f32, f32),
}

struct Grid {
    tris: Vec<Tri>,
    /// Only used by regions that supply native painted faces in place of a Skyrim height grid.
    native_land: Vec<bool>,
    cells: Vec<Vec<u32>>,
    origin: (f32, f32),
    dims: (usize, usize),
    extent: (f32, f32, f32, f32), // min x, max x, min z, max z
    water: Vec<(f32, f32, f32, f32, f32)>,
    terrain: HashMap<(i32, i32), Vec<f32>>,
}

impl Collision {
    pub fn build(w: &WorldData) -> Collision {
        Self::from_parts(w.centre, &w.parts, w.water.clone(), w.terrain.clone())
    }

    pub(crate) fn from_parts(centre: (i32, i32), parts: &[Part], water: Vec<(f32, f32, f32, f32, f32)>, terrain: HashMap<(i32, i32), Vec<f32>>) -> Collision {
        let faces = parts.iter().filter(|p| p.solid).map(|p| (p.indices.len() / 3) * p.instances.len()).sum();
        let mut tris = Vec::with_capacity(faces);
        let native = terrain.is_empty() && parts.iter().any(|p| p.solid && p.land.is_some());
        let mut native_land = Vec::with_capacity(if native { faces } else { 0 });
        let mut vertices = Vec::new();
        for p in parts.iter().filter(|p| p.solid) {
            for m in &p.instances {
                vertices.clear();
                vertices.extend(p.vertices.iter().map(|v| m.transform_point3(Vec3::from(v.pos))));
                for t in p.indices.chunks_exact(3) {
                    let (a, b, c) = (vertices[t[0] as usize], vertices[t[1] as usize], vertices[t[2] as usize]);
                    let n = (b - a).cross(c - a);
                    if n.length_squared() < 1e-10 {
                        continue;
                    }
                    tris.push(Tri { a, b, c, n: n.normalize() });
                    if native { native_land.push(p.land.is_some()); }
                }
            }
        }
        let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for t in &tris {
            for p in [t.a, t.b, t.c] {
                x0 = x0.min(p.x); x1 = x1.max(p.x); z0 = z0.min(p.z); z1 = z1.max(p.z);
            }
        }
        if tris.is_empty() {
            (x0, x1, z0, z1) = (0.0, 0.0, 0.0, 0.0);
        }
        let dims = (((x1 - x0) / CELL) as usize + 1, ((z1 - z0) / CELL) as usize + 1);
        let mut cells = vec![Vec::new(); dims.0 * dims.1];
        for (i, t) in tris.iter().enumerate() {
            let (lx, hx) = (t.a.x.min(t.b.x).min(t.c.x), t.a.x.max(t.b.x).max(t.c.x));
            let (lz, hz) = (t.a.z.min(t.b.z).min(t.c.z), t.a.z.max(t.b.z).max(t.c.z));
            let (cx0, cx1) = (((lx - x0) / CELL) as usize, ((hx - x0) / CELL) as usize);
            let (cz0, cz1) = (((lz - z0) / CELL) as usize, ((hz - z0) / CELL) as usize);
            for cz in cz0..=cz1.min(dims.1 - 1) {
                for cx in cx0..=cx1.min(dims.0 - 1) {
                    cells[cz * dims.0 + cx].push(i as u32);
                }
            }
        }
        let extent = (x0, x1, z0, z1);
        let grid = Grid { tris, native_land, cells, origin: (x0, z0), dims, extent, water, terrain };
        Collision { chunks: BTreeMap::from([(centre, grid)]), half_extent: extent }
    }

    pub fn add_chunk(&mut self, centre: (i32, i32), mut chunk: Collision) {
        let grid = chunk.chunks.remove(&centre).expect("collision chunk centre");
        self.chunks.insert(centre, grid);
        self.update_extent();
    }

    pub fn remove_chunk(&mut self, centre: (i32, i32)) -> Option<Collision> {
        let grid = self.chunks.remove(&centre)?;
        self.update_extent();
        Some(Collision { half_extent: grid.extent, chunks: BTreeMap::from([(centre, grid)]) })
    }

    fn update_extent(&mut self) {
        self.half_extent = self.chunks.values().map(|g| g.extent).reduce(|a, b| {
            (a.0.min(b.0), a.1.max(b.1), a.2.min(b.2), a.3.max(b.3))
        }).unwrap_or_default();
    }

    pub fn land_heights(&self, cell: (i32, i32)) -> Option<&[f32]> {
        self.chunks.values().find_map(|g| g.terrain.get(&cell).map(Vec::as_slice))
    }

    pub fn terrain(&self, x: f32, z: f32) -> Option<f32> {
        self.chunks.values().find_map(|g| {
            if g.native_land.is_empty() { return terrain_height(&g.terrain, x, z); }
            g.cell(x, z)?.iter().find_map(|&i| {
                let id = i as usize;
                if g.native_land[id] { projected_height(&g.tris[id], x, z) } else { None }
            })
        })
    }

    pub fn tris_in_box(&self, lo: Vec3, hi: Vec3, mut f: impl FnMut([Vec3; 3])) {
        for grid in self.chunks.values().filter(|g| g.overlaps(lo.x, hi.x, lo.z, hi.z)) {
            grid.tris_in_box(lo, hi, &mut f);
        }
    }

    /// Heap capacity of the geometry vectors, excluding map nodes and allocator overhead.
    #[cfg(test)]
    pub(crate) fn buffer_bytes(&self) -> usize {
        fn bytes<T>(v: &Vec<T>) -> usize { v.capacity() * std::mem::size_of::<T>() }
        self.chunks.values().map(|g| {
            bytes(&g.tris) + bytes(&g.native_land) + bytes(&g.cells) + bytes(&g.water)
                + g.cells.iter().map(bytes).sum::<usize>() + g.terrain.values().map(bytes).sum::<usize>()
        }).sum()
    }

    pub fn triangle_count(&self) -> usize {
        self.chunks.values().map(|g| g.tris.len()).sum()
    }

    fn triangles_at(&self, x: f32, z: f32) -> impl Iterator<Item = &Tri> {
        self.chunks.values().flat_map(move |g| {
            g.cell(x, z).into_iter().flatten().map(|&i| &g.tris[i as usize])
        })
    }

    pub fn surfaces_at(&self, x: f32, z: f32) -> Vec<f32> {
        let mut v: Vec<f32> = self.triangles_at(x, z).filter_map(|t| height_on(t, x, z)).collect();
        v.sort_by(|a, b| b.total_cmp(a));
        v
    }
}

impl Grid {
    fn overlaps(&self, x0: f32, x1: f32, z0: f32, z1: f32) -> bool {
        self.extent.0 <= x1 && self.extent.1 >= x0 && self.extent.2 <= z1 && self.extent.3 >= z0
    }

    fn tris_in_box(&self, lo: Vec3, hi: Vec3, f: &mut impl FnMut([Vec3; 3])) {
        let cx0 = (((lo.x - self.origin.0) / CELL).floor().max(0.0)) as usize;
        let cz0 = (((lo.z - self.origin.1) / CELL).floor().max(0.0)) as usize;
        let cx1 = (((hi.x - self.origin.0) / CELL).floor().max(0.0) as usize).min(self.dims.0 - 1);
        let cz1 = (((hi.z - self.origin.1) / CELL).floor().max(0.0) as usize).min(self.dims.1 - 1);
        let mut ids: Vec<u32> = Vec::new();
        for cz in cz0..=cz1 {
            for cx in cx0..=cx1 {
                ids.extend_from_slice(&self.cells[cz * self.dims.0 + cx]);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        for i in ids {
            let t = &self.tris[i as usize];
            let tlo = t.a.min(t.b).min(t.c);
            let thi = t.a.max(t.b).max(t.c);
            if tlo.x <= hi.x && thi.x >= lo.x && tlo.y <= hi.y && thi.y >= lo.y && tlo.z <= hi.z && thi.z >= lo.z {
                f([t.a, t.b, t.c]);
            }
        }
    }

    fn cell(&self, x: f32, z: f32) -> Option<&Vec<u32>> {
        let cx = ((x - self.origin.0) / CELL).floor();
        let cz = ((z - self.origin.1) / CELL).floor();
        if cx < 0.0 || cz < 0.0 || cx as usize >= self.dims.0 || cz as usize >= self.dims.1 {
            return None;
        }
        Some(&self.cells[cz as usize * self.dims.0 + cx as usize])
    }


}

/// Height of a triangle's plane at (x, z) if the point lies inside its XZ projection and it faces up.
fn height_on(t: &Tri, x: f32, z: f32) -> Option<f32> {
    if t.n.y < 0.45 {
        return None; // too steep to stand on
    }
    projected_height(t, x, z)
}

fn projected_height(t: &Tri, x: f32, z: f32) -> Option<f32> {
    let (v0x, v0z) = (t.b.x - t.a.x, t.b.z - t.a.z);
    let (v1x, v1z) = (t.c.x - t.a.x, t.c.z - t.a.z);
    let (v2x, v2z) = (x - t.a.x, z - t.a.z);
    let den = v0x * v1z - v1x * v0z;
    if den.abs() < 1e-9 {
        return None;
    }
    let v = (v2x * v1z - v1x * v2z) / den;
    let w = (v0x * v2z - v2x * v0z) / den;
    if v < -1e-4 || w < -1e-4 || v + w > 1.0001 {
        return None;
    }
    Some(t.a.y + v * (t.b.y - t.a.y) + w * (t.c.y - t.a.y))
}

fn closest_on_tri(p: Vec3, t: &Tri) -> Vec3 {
    let (a, b, c) = (t.a, t.b, t.c);
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 { return a; }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 { return b; }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 { return a + ab * (d1 / (d1 - d3)); }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 { return c; }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 { return a + ac * (d2 / (d2 - d6)); }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 { return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))); }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

impl Collision {
    /// The surface `floor` would pick at (x, z) for feet at `feet`, with its normal (render space).
    pub fn floor_normal(&self, x: f32, feet: f32, z: f32) -> Option<(f32, Vec3)> {
        let limit = feet + STEP;
        let mut best: Option<(f32, Vec3)> = None;
        for t in self.triangles_at(x, z) {
            if let Some(h) = height_on(t, x, z) {
                if h <= limit && best.is_none_or(|b| h > b.0) {
                    best = Some((h, t.n));
                }
            }
        }
        best
    }
}

impl Ground for Collision {
    fn water(&self, x: f32, z: f32) -> f32 {
        self.chunks.values().flat_map(|g| &g.water).find(|r| x >= r.0 && x < r.1 && z >= r.2 && z < r.3).map(|r| r.4).unwrap_or(f32::NEG_INFINITY)
    }

    fn floor(&self, x: f32, feet: f32, z: f32) -> f32 {
        let mut best = self.floor_normal(x, feet, z).map_or(f32::NEG_INFINITY, |(y, _)| y);
        // Terrain is a heightfield: never below it, however steep. Steep slopes push back as
        // walls in `collide`, so you can't simply walk up a cliff.
        if let Some(t) = self.terrain(x, z) {
            best = best.max(t);
        }
        best
    }

    fn collide(&self, mut x: f32, feet: f32, mut z: f32, r: f32) -> (f32, f32) {
        let centres = [feet + STEP + r, feet + STEP + 3.0 * r];
        for _ in 0..3 {
            let mut push = Vec3::ZERO;
            for grid in self.chunks.values().filter(|g| g.overlaps(x - r, x + r, z - r, z + r)) {
                let mut ids: Vec<u32> = Vec::new();
                for (dx, dz) in [(-r, -r), (r, -r), (-r, r), (r, r)] {
                    if let Some(c) = grid.cell(x + dx, z + dz) {
                        ids.extend_from_slice(c);
                    }
                }
                ids.sort_unstable();
                ids.dedup();
                for &i in &ids {
                    let t = &grid.tris[i as usize];
                    if t.n.y >= 0.7 {
                        continue; // floors are handled by `floor`
                    }
                    for &cy in &centres {
                        let c = Vec3::new(x, cy, z);
                        let q = closest_on_tri(c, t);
                        let d = c - q;
                        let h = Vec3::new(d.x, 0.0, d.z);
                        let dist = d.length();
                        if dist < r && h.length_squared() > 1e-8 {
                            let p = h.normalize() * (r - dist);
                            if p.length_squared() > push.length_squared() {
                                push = p;
                            }
                        }
                    }
                }
            }
            if push == Vec3::ZERO {
                break;
            }
            x += push.x;
            z += push.z;
        }
        (x, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Pbr, Surface, Vertex};
    use glam::Mat4;

    #[test]
    fn native_land_is_a_floor_even_on_a_steep_slope() {
        let vertices = [[0., 0., 0.], [0., 0., 1.], [1., 4., 0.]].map(|pos|
            Vertex { pos, normal: [0., 1., 0.], uv: [0.; 2], color: [255; 4] }
        ).to_vec();
        let part = Part {
            lod_cells: Vec::new(), mesh_key: None, vertices, indices: vec![0, 1, 2], texture: 0,
            normal: None, tangents: Vec::new(), surface: Surface::PLAIN, pbr: Pbr::NONE,
            alpha_test: None, two_sided: false, instances: vec![Mat4::IDENTITY], solid: true,
            water: false, land: Some(crate::world::LandPart { weights: vec![], palette: vec![] }),
        };
        let ground = Collision::from_parts((0, 0), &[part], vec![], HashMap::new());
        assert!(ground.floor_normal(0.25, 0., 0.25).is_none());
        assert_eq!(ground.terrain(0.25, 0.25), Some(1.));
        assert_eq!(ground.floor(0.25, -10., 0.25), 1.);
        assert_eq!(ground.terrain(0.9, 0.9), None);
    }

    // A bridge placed in the next chunk spans the existing chunk's floor. Its deck, side
    // and water must all join the active queries on publish, and leave together on retirement.
    #[test]
    fn projecting_geometry_follows_its_resident_chunk() {
        let part = |positions: &[[f32; 3]], indices: &[u32]| Part {
            lod_cells: Vec::new(), mesh_key: None,
            vertices: positions.iter().map(|&pos| Vertex { pos, normal: [0., 1., 0.], uv: [0.; 2], color: [255; 4] }).collect(),
            indices: indices.to_vec(), texture: 0, normal: None, tangents: Vec::new(), surface: Surface::PLAIN,
            alpha_test: None, two_sided: false, instances: vec![Mat4::IDENTITY], solid: true,
            water: false, land: None, pbr: Pbr::NONE,
        };
        let ground = part(&[[0., 0., 0.], [0., 0., 4.], [4., 0., 0.]], &[0, 1, 2]);
        let deck = part(&[[0., 1., 0.], [0., 1., 3.], [3., 1., 0.]], &[0, 1, 2]);
        let wall = part(&[[1., 0., 0.], [1., 4., 0.], [1., 0., 4.]], &[0, 1, 2]);
        let water = vec![(0., 2., 0., 1., 0.5)];
        let mut resident = Collision::from_parts((0, 0), &[ground], Vec::new(), HashMap::new());
        let bridge = Collision::from_parts((1, 0), &[deck, wall], water, HashMap::new());
        let (x, z) = (0.82, 0.5);
        resident.add_chunk((1, 0), bridge);
        assert_eq!(resident.floor(x, 1.1, z), 1.0);
        assert_eq!(resident.water(x, z), 0.5);
        assert!(resident.collide(x, 1.0, z, 0.35).0 < x - 0.1);
        let mut found = 0;
        resident.tris_in_box(Vec3::new(0.5, 0.8, 0.2), Vec3::new(1.1, 2.0, 1.0), |_| found += 1);
        assert_eq!(found, 2);
        let old = resident.remove_chunk((1, 0)).unwrap();
        assert_eq!(resident.floor(x, 1.1, z), 0.0);
        assert_eq!(resident.water(x, z), f32::NEG_INFINITY);
        assert_eq!(resident.collide(x, 1.0, z, 0.35), (x, z));
        resident.add_chunk((1, 0), old);
        assert_eq!(resident.triangle_count(), 3);
    }
}

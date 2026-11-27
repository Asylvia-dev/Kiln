//! Skyrim's own navigation meshes for the cells around a spot, joined into one mesh the bandit
//! can search (`kiln_core::nav`).
//!
//! Each winning NAVM is read exactly as it loads (`kiln_formats::navmesh`), so the layout is
//! checked against the whole install each time; the cells within `radius` of the centre are kept.
//! Links between meshes are joined only where the edge really meets the other mesh's triangle.

use glam::Vec3;
use kiln_core::m::{v3, V3};
use kiln_core::nav::{NavMesh, NONE};
use crate::world::SkyrimFiles;
use kiln_formats::navmesh::{Navmesh, Parent};
use kiln_formats::UNIT_M;
use std::collections::HashMap;
use std::path::Path;

/// Skyrim.esm's Tamriel worldspace.
const TAMRIEL: u32 = 0x3C;

/// How far (m, in x and y) a linked edge's ends may lie from the other mesh's triangle.
const LINK_TOLERANCE: f32 = 0.25;

pub struct Nav {
    pub mesh: NavMesh,
    /// Winning NAVM records read in the active load order, meshes kept, links joined and links dropped.
    pub read: usize,
    pub kept: usize,
    pub joined: usize,
    pub dropped: usize,
    /// Neighbours named across an edge they do not share, across the active order and in how many
    /// meshes (left unjoined).
    pub broken: usize,
    pub internal: usize,
    pub broken_meshes: usize,
    pub seconds: f32,
}

/// Render space (y up, metres) to the mesh's frame (z up, metres).
pub fn to_nav(p: Vec3) -> V3 {
    v3(p.x, -p.z, p.y)
}

pub fn from_nav(p: V3) -> Vec3 {
    Vec3::new(p.x, p.z, -p.y)
}

fn seg_dist(p: V3, a: V3, b: V3) -> f32 {
    let (p, a, b) = (v3(p.x, p.y, 0.0), v3(a.x, a.y, 0.0), v3(b.x, b.y, 0.0));
    let d = b - a;
    let l = d.len_sq();
    let s = if l == 0.0 { 0.0 } else { ((p - a).dot(d) / l).clamp(0.0, 1.0) };
    (p - (a + d * s)).len()
}

impl Nav {
    pub fn load(data: &Path, centre: (i32, i32), radius: i32) -> Result<Nav, String> {
        let start = std::time::Instant::now();
        let session = SkyrimFiles::open(data).map_err(|e| e.to_string())?;
        let index = &session.index;
        let all = Navmesh::in_merged_range(&index, ..).map_err(|e| e.to_string())?;
        let read = all.len();
        let broken = all.iter().map(|m| m.broken.len()).sum();
        let internal = all.iter().flat_map(|m| &m.tris)
            .map(|t| (0..3).filter(|&k| !t.external(k) && t.edge[k] >= 0).count()).sum();
        let broken_meshes = all.iter().filter(|m| !m.broken.is_empty()).count();
        let near = |p: &Parent| matches!(*p, Parent::Grid { world, x, y } if world == TAMRIEL && (x as i32 - centre.0).abs() <= radius && (y as i32 - centre.1).abs() <= radius);
        let meshes: Vec<&Navmesh> = all.iter().filter(|m| near(&m.parent)).collect();
        let kept = meshes.len();
        let (mesh, joined, dropped) = assemble(&meshes);
        Ok(Nav { mesh, read, kept, joined, dropped, broken, internal, broken_meshes, seconds: start.elapsed().as_secs_f32() })
    }
}

/// Join meshes in contributor and file order. Interior cells and bounded exterior routes use
/// the same link and clearance rules as the bandit's exterior search.
pub(super) fn assemble(meshes: &[&Navmesh]) -> (NavMesh, usize, usize) {
        // Every kept mesh's triangles get one index range, in file order.
        let mut base = HashMap::new();
        let (mut verts, mut tris, mut next) = (Vec::new(), Vec::new(), Vec::new());
        let mut vbase = Vec::new();
        for &m in meshes {
            base.insert(m.form, (tris.len() as u32, m.tris.len() as u32));
            vbase.push(verts.len() as u32);
            verts.extend(m.verts.iter().map(|v| v3(v[0], v[1], v[2]) * UNIT_M));
            let vb = *vbase.last().unwrap();
            for t in &m.tris {
                tris.push(t.v.map(|i| vb + i as u32));
            }
        }
        let (mut joined, mut dropped) = (0, 0);
        for (mi, m) in meshes.iter().enumerate() {
            let tb = base[&m.form].0;
            let vb = vbase[mi];
            for (ti, t) in m.tris.iter().enumerate() {
                let mut n = [NONE; 3];
                for k in 0..3 {
                    if !t.external(k) {
                        if t.edge[k] >= 0 && !m.broken.contains(&(ti as u16, k as u8)) { n[k] = tb + t.edge[k] as u32; }
                        continue;
                    }
                    let link = m.links[t.edge[k] as usize];
                    let target = (link.kind == 0).then(|| base.get(&link.mesh)).flatten().copied();
                    let Some((ob, count)) = target else { continue };
                    if link.tri as u32 >= count {
                        dropped += 1;
                        continue;
                    }
                    let other = ob + link.tri as u32;
                    // The edge's two ends must lie on the other triangle's edges.
                    let (a, b) = (verts[(vb + t.v[k] as u32) as usize], verts[(vb + t.v[(k + 1) % 3] as u32) as usize]);
                    let o = tris[other as usize].map(|i| verts[i as usize]);
                    let near = |p: V3| (0..3).map(|j| seg_dist(p, o[j], o[(j + 1) % 3])).fold(f32::MAX, f32::min) <= LINK_TOLERANCE;
                    if near(a) && near(b) {
                        n[k] = other;
                        joined += 1;
                    } else {
                        dropped += 1;
                    }
                }
                next.push(n);
            }
        }
        (NavMesh::new(verts, tris, next), joined, dropped)
}

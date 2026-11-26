//! Paths across a navigation mesh: which triangles lead from one point to another, and the taut
//! line through them, kept a body's radius off the mesh's outer edges.
//!
//! Positions are metres with z up. Deterministic: plain arrays, an A* whose ties break on the
//! triangle index, and a funnel over the portals it found; no hashing, no clock.

use crate::m::{v3, V3};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// No neighbour across an edge.
pub const NONE: u32 = u32::MAX;

/// Side of a bucket in the lookup grid (m).
const BUCKET: f32 = 4.0;

pub struct NavMesh {
    pub verts: Vec<V3>,
    pub tris: Vec<[u32; 3]>,
    /// The triangle across edge k (v[k] → v[k+1]) of each triangle, or [`NONE`].
    pub next: Vec<[u32; 3]>,
    /// Vertices on the mesh's outer edge: portal ends there are pulled in by a body's radius.
    rim: Vec<bool>,
    /// Lookup grid over the triangles' extents in x and y.
    origin: (f32, f32),
    size: (usize, usize),
    buckets: Vec<Vec<u32>>,
}

fn cross2(a: V3, b: V3) -> f32 {
    a.x * b.y - a.y * b.x
}

fn flat(a: V3) -> V3 {
    v3(a.x, a.y, 0.0)
}

impl NavMesh {
    pub fn new(verts: Vec<V3>, tris: Vec<[u32; 3]>, next: Vec<[u32; 3]>) -> NavMesh {
        let mut rim = vec![false; verts.len()];
        for (t, n) in tris.iter().zip(&next) {
            for k in 0..3 {
                if n[k] == NONE {
                    rim[t[k] as usize] = true;
                    rim[t[(k + 1) % 3] as usize] = true;
                }
            }
        }
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for v in &verts {
            lo = (lo.0.min(v.x), lo.1.min(v.y));
            hi = (hi.0.max(v.x), hi.1.max(v.y));
        }
        if verts.is_empty() {
            (lo, hi) = ((0.0, 0.0), (0.0, 0.0));
        }
        let size = (((hi.0 - lo.0) / BUCKET) as usize + 1, ((hi.1 - lo.1) / BUCKET) as usize + 1);
        let mut buckets = vec![Vec::new(); size.0 * size.1];
        for (i, t) in tris.iter().enumerate() {
            let p = t.map(|v| verts[v as usize]);
            let (x0, x1) = (p[0].x.min(p[1].x).min(p[2].x), p[0].x.max(p[1].x).max(p[2].x));
            let (y0, y1) = (p[0].y.min(p[1].y).min(p[2].y), p[0].y.max(p[1].y).max(p[2].y));
            let cx = |x: f32| (((x - lo.0) / BUCKET) as usize).min(size.0 - 1);
            let cy = |y: f32| (((y - lo.1) / BUCKET) as usize).min(size.1 - 1);
            for by in cy(y0)..=cy(y1) {
                for bx in cx(x0)..=cx(x1) {
                    buckets[by * size.0 + bx].push(i as u32);
                }
            }
        }
        NavMesh { verts, tris, next, rim, origin: lo, size, buckets }
    }

    fn corners(&self, t: u32) -> [V3; 3] {
        self.tris[t as usize].map(|v| self.verts[v as usize])
    }

    /// Whether `p` lies over triangle `t` in x and y (edges included), and the triangle's height
    /// there.
    fn over(&self, t: u32, p: V3) -> Option<f32> {
        let [a, b, c] = self.corners(t);
        let area = cross2(b - a, c - a);
        if area.abs() < 1e-9 {
            return None;
        }
        let (u, v) = (cross2(c - b, p - b) / area, cross2(a - c, p - c) / area);
        let w = 1.0 - u - v;
        let eps = -1e-5;
        (u >= eps && v >= eps && w >= eps).then(|| a.z * u + b.z * v + c.z * w)
    }

    /// The triangle under or over `p` whose surface is nearest it in height, within `reach`
    /// metres. Ties go to the lower index.
    pub fn locate(&self, p: V3, reach: f32) -> Option<u32> {
        let bx = (p.x - self.origin.0) / BUCKET;
        let by = (p.y - self.origin.1) / BUCKET;
        if bx < 0.0 || by < 0.0 || bx as usize >= self.size.0 || by as usize >= self.size.1 {
            return None;
        }
        let mut best: Option<(f32, u32)> = None;
        for &t in &self.buckets[by as usize * self.size.0 + bx as usize] {
            if let Some(z) = self.over(t, p) {
                let d = (z - p.z).abs();
                if d <= reach && best.is_none_or(|(bd, bt)| d < bd || (d == bd && t < bt)) {
                    best = Some((d, t));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Nearest point on the walkable surface within a sphere around an authored marker. Beds
    /// and doors can be beside the polygon or above it. Equal distances use the lower index.
    pub fn project(&self, p: V3, reach: f32) -> Option<(u32, V3)> {
        if !p.is_finite() || !reach.is_finite() || reach < 0.0 { return None; }
        let bucket = |v: f32, origin: f32, count: usize| (((v - origin) / BUCKET) as usize).min(count - 1);
        let xs = bucket(p.x - reach, self.origin.0, self.size.0)..=bucket(p.x + reach, self.origin.0, self.size.0);
        let ys = bucket(p.y - reach, self.origin.1, self.size.1)..=bucket(p.y + reach, self.origin.1, self.size.1);
        let mut best: Option<(f32, u32, V3)> = None;
        for y in ys {
            for x in xs.clone() {
                for &tri in &self.buckets[y * self.size.0 + x] {
                    let [a, b, c] = self.corners(tri);
                    let normal = (b - a).cross(c - a);
                    if normal.z.abs() < 1e-9 { continue; }
                    let projection = p - normal * ((p - a).dot(normal) / normal.len_sq());
                    let mut consider = |q: V3| {
                        let dist = (q - p).len_sq();
                        if dist <= reach * reach && best.is_none_or(|(d, t, _)| dist < d || (dist == d && tri < t)) {
                            best = Some((dist, tri, q));
                        }
                    };
                    if self.over(tri, projection).is_some() {
                        consider(projection);
                    } else {
                        for (v, w) in [(a, b), (b, c), (c, a)] {
                            let edge = w - v;
                            consider(v + edge * ((p - v).dot(edge) / edge.len_sq()).clamp(0.0, 1.0));
                        }
                    }
                }
            }
        }
        best.map(|(_, t, q)| (t, q))
    }

    /// Whether the straight line from `a` (on triangle `from`) to `b` stays on the mesh: it
    /// crosses only edges that have a triangle beyond them, until it reaches the one under `b`,
    /// at `b`'s height within `reach` (not a deck above or the ground below).
    pub fn clear(&self, from: u32, a: V3, b: V3, reach: f32) -> bool {
        let height = b.z;
        let (a, b) = (flat(a), flat(b));
        let d = b - a;
        let mut t = from;
        let mut came = NONE;
        for _ in 0..4096 {
            if let Some(z) = self.over(t, b) {
                return (z - height).abs() <= reach;
            }
            // Leave through the edge the line crosses outward first (beyond where it came in).
            let [p0, p1, p2] = self.corners(t).map(flat);
            let p = [p0, p1, p2];
            let ccw = cross2(p1 - p0, p2 - p0) > 0.0;
            let mut exit: Option<(f32, usize)> = None;
            for k in 0..3 {
                if self.next[t as usize][k] == came && came != NONE {
                    continue;
                }
                let (e0, e1) = (p[k], p[(k + 1) % 3]);
                let edge = e1 - e0;
                // Outward means toward the side away from the triangle's interior.
                let side = cross2(edge, d) * if ccw { 1.0 } else { -1.0 };
                if side >= 0.0 {
                    continue;
                }
                let denom = cross2(d, edge);
                if denom.abs() < 1e-12 {
                    continue;
                }
                let s = cross2(e0 - a, edge) / denom;
                if exit.is_none_or(|(es, _)| s < es) {
                    exit = Some((s, k));
                }
            }
            let Some((_, k)) = exit else { return false };
            let n = self.next[t as usize][k];
            if n == NONE {
                return false;
            }
            came = t;
            t = n;
        }
        false
    }

    /// The path from `a` on triangle `ta` to `b` on `tb` for a body of `radius`, as the corners
    /// to walk through (ending at `b`), into `out`. Returns its length, or `None` if no path
    /// was found within `budget` triangle expansions.
    pub fn path(&self, a: V3, ta: u32, b: V3, tb: u32, radius: f32, budget: usize, out: &mut Vec<V3>) -> Option<f32> {
        out.clear();
        let portals = self.corridor(a, ta, b, tb, radius, budget)?;
        let mut corners = Vec::new();
        funnel(&portals, &mut corners);
        // A taut path turns only at the mesh's outer edge. A turn at an inner vertex means the
        // search's corridor was not the shortest: walk straight past it where the mesh allows.
        let mut i = 0;
        while i + 1 < corners.len() {
            let (_, free) = corners[i];
            let prev = if i == 0 { a } else { corners[i - 1].0 };
            let next = corners[i + 1].0;
            let shortcut = free && self.locate(prev, 2.0).is_some_and(|t| self.clear(t, prev, next, 2.0));
            if shortcut {
                corners.remove(i);
                i = i.saturating_sub(1);
            } else {
                i += 1;
            }
        }
        out.extend(corners.iter().map(|c| c.0));
        let mut len = 0.0;
        let mut prev = a;
        for &p in out.iter() {
            len += (p - prev).len();
            prev = p;
        }
        Some(len)
    }

    /// A surface polyline including both endpoints and every crossed triangle edge. The
    /// horizontal funnel can cross a crest between corners: each crossing takes its height
    /// from the portal, so distant walkers follow exactly the same slopes as nearby walkers.
    pub fn grounded_path(&self, a: V3, ta: u32, b: V3, tb: u32, radius: f32, budget: usize) -> Option<Vec<V3>> {
        let portals = self.corridor(a, ta, b, tb, radius, budget)?;
        let mut out = vec![a];
        let mut first = 1;
        let mut to_corner = |corner, i, _| {
            // Successive turns can land on the same portal when the path grazes a vertex.
            if i < first { return; }
            let start = *out.last().unwrap();
            for portal in &portals[first..i] {
                let crossing = portal.toward(start, corner);
                if out.last() != Some(&crossing) { out.push(crossing); }
            }
            if out.last() != Some(&corner) { out.push(corner); }
            first = i + 1;
        };
        if !funnel_turns(&portals, &mut to_corner) { return None; }
        to_corner(b, portals.len() - 1, false);
        Some(out)
    }

    fn corridor(&self, a: V3, ta: u32, b: V3, tb: u32, radius: f32, budget: usize) -> Option<Vec<Portal>> {
        let n = self.tris.len();
        if ta as usize >= n || tb as usize >= n { return None; }
        let (ta, tb) = (ta as usize, tb as usize);
        let mut g = vec![f32::MAX; n];
        let mut from = vec![NONE; n];
        let mut at = vec![V3::ZERO; n];
        let mut heap = BinaryHeap::new();
        g[ta] = 0.0;
        at[ta] = a;
        heap.push(Reverse(((b - a).len().to_bits(), ta as u32)));
        let mut spent = 0;
        let mut found = ta == tb;
        while let Some(Reverse((_, t))) = heap.pop() {
            let t = t as usize;
            if t == tb {
                found = true;
                break;
            }
            spent += 1;
            if spent > budget {
                return None;
            }
            for k in 0..3 {
                let m = self.next[t][k];
                if m == NONE {
                    continue;
                }
                let Some(p) = self.portal(t as u32, k, radius) else { continue };
                // Each triangle is reached at the point of its portal nearest the line on to the
                // goal, which keeps the costs close to the taut path's.
                let x = p.toward(at[t], b);
                let cost = g[t] + (x - at[t]).len();
                let m = m as usize;
                if cost < g[m] {
                    g[m] = cost;
                    from[m] = t as u32;
                    at[m] = x;
                    heap.push(Reverse(((cost + (b - x).len()).to_bits(), m as u32)));
                }
            }
        }
        if !found {
            return None;
        }
        // The portals from a to b, then the funnel over them.
        let mut chain = vec![tb as u32];
        while *chain.last().unwrap() as usize != ta {
            chain.push(from[*chain.last().unwrap() as usize]);
        }
        chain.reverse();
        let mut portals = vec![Portal::point(a)];
        for w in chain.windows(2) {
            let k = (0..3).find(|&k| self.next[w[0] as usize][k] == w[1]).unwrap();
            portals.push(self.portal(w[0], k, radius).unwrap());
        }
        portals.push(Portal::point(b));
        Some(portals)
    }

    /// Edge `k` of triangle `t` as a portal seen from inside `t`: its left and right ends, each
    /// pulled in by `radius` where it sits on the mesh's outer edge. `None` if the gap is too
    /// narrow for the body.
    fn portal(&self, t: u32, k: usize, radius: f32) -> Option<Portal> {
        let tri = self.tris[t as usize];
        let (vp, vq) = (tri[k] as usize, tri[(k + 1) % 3] as usize);
        let (p, q) = (self.verts[vp], self.verts[vq]);
        let [a, b, c] = self.corners(t);
        // Inside a counter-clockwise triangle, looking out across p → q, q is on the left.
        let (mut l, mut r, rim_l, rim_r) = if cross2(b - a, c - a) > 0.0 { (q, p, self.rim[vq], self.rim[vp]) } else { (p, q, self.rim[vp], self.rim[vq]) };
        let span = flat(l - r).len();
        let pull = radius * (rim_l as u8 + rim_r as u8) as f32;
        if span <= pull {
            return None;
        }
        let dir = (l - r) / span;
        if rim_l { l = l - dir * radius; }
        if rim_r { r = r + dir * radius; }
        Some(Portal { l, r, free_l: !rim_l, free_r: !rim_r })
    }
}

/// A gap between two triangles as seen walking through it: its left and right ends, and whether
/// each is an inner vertex (free) rather than a point held off the mesh's outer edge.
#[derive(Clone, Copy, Debug)]
pub struct Portal {
    pub l: V3,
    pub r: V3,
    pub free_l: bool,
    pub free_r: bool,
}

impl Portal {
    pub fn point(p: V3) -> Portal {
        Portal { l: p, r: p, free_l: false, free_r: false }
    }

    /// The point of the portal nearest the line from `from` to `to`, in x and y.
    fn toward(&self, from: V3, to: V3) -> V3 {
        let d = flat(to - from);
        let e = flat(self.r - self.l);
        let den = cross2(e, d);
        let u = if den.abs() < 1e-12 { 0.5 } else { (-cross2(flat(self.l - from), d) / den).clamp(0.0, 1.0) };
        self.l + (self.r - self.l) * u
    }
}

/// The taut line through `portals` from the first to the last, which are single points: the
/// corners where it turns, each with whether it is an inner vertex, ending at the last point
/// (the start is left out).
pub fn funnel(portals: &[Portal], out: &mut Vec<(V3, bool)>) {
    funnel_turns(portals, |corner, _, free| out.push((corner, free)));
    let goal = portals[portals.len() - 1].l;
    if out.last().is_none_or(|p| flat(p.0 - goal).len_sq() > 1e-12) {
        out.push((goal, false));
    }
}

fn funnel_turns(portals: &[Portal], mut turn: impl FnMut(V3, usize, bool)) -> bool {
    let mut apex = portals[0].l;
    let (mut left, mut right) = (portals[0].l, portals[0].r);
    let (mut li, mut ri) = (0usize, 0usize);
    let mut i = 1;
    let mut guard = 0;
    while i < portals.len() && guard < 16 * portals.len() + 16 {
        guard += 1;
        let (l, r) = (portals[i].l, portals[i].r);
        // The right side closes in when the new right end is left of the current right ray.
        if cross2(flat(right - apex), flat(r - apex)) >= 0.0 {
            if flat(apex - right).len_sq() < 1e-12 || cross2(flat(left - apex), flat(r - apex)) < 0.0 {
                right = r;
                ri = i;
            } else {
                // It crossed the left side: the left end is a corner.
                apex = left;
                turn(apex, li, portals[li].free_l);
                ri = li;
                right = apex;
                i = li + 1;
                continue;
            }
        }
        if cross2(flat(left - apex), flat(l - apex)) <= 0.0 {
            if flat(apex - left).len_sq() < 1e-12 || cross2(flat(right - apex), flat(l - apex)) > 0.0 {
                left = l;
                li = i;
            } else {
                apex = right;
                turn(apex, ri, portals[ri].free_r);
                li = ri;
                left = apex;
                i = ri + 1;
                continue;
            }
        }
        i += 1;
    }
    i == portals.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square grid of `n` × `n` one-metre cells, each split into two triangles, with the cells
    /// in `holes` left out.
    fn grid(n: usize, holes: &[(usize, usize)]) -> NavMesh {
        let mut verts = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                verts.push(v3(x as f32, y as f32, 0.0));
            }
        }
        let id = |x: usize, y: usize| (y * (n + 1) + x) as u32;
        let mut tris = Vec::new();
        for y in 0..n {
            for x in 0..n {
                if holes.contains(&(x, y)) { continue; }
                tris.push([id(x, y), id(x + 1, y), id(x + 1, y + 1)]);
                tris.push([id(x, y), id(x + 1, y + 1), id(x, y + 1)]);
            }
        }
        let mut next = vec![[NONE; 3]; tris.len()];
        for i in 0..tris.len() {
            for k in 0..3 {
                let (a, b) = (tris[i][k], tris[i][(k + 1) % 3]);
                for j in 0..tris.len() {
                    if j != i && tris[j].contains(&a) && tris[j].contains(&b) {
                        next[i][k] = j as u32;
                    }
                }
            }
        }
        NavMesh::new(verts, tris, next)
    }

    #[test]
    fn open_ground_is_a_straight_line() {
        let m = grid(6, &[]);
        let (a, b) = (v3(0.5, 0.5, 0.0), v3(5.5, 4.5, 0.0));
        let (ta, tb) = (m.locate(a, 1.0).unwrap(), m.locate(b, 1.0).unwrap());
        assert!(m.clear(ta, a, b, 1.0));
        let mut out = Vec::new();
        let len = m.path(a, ta, b, tb, 0.3, 1000, &mut out).unwrap();
        assert_eq!(out, vec![b]);
        assert!((len - (b - a).len()).abs() < 1e-5);
    }

    #[test]
    fn a_wall_is_walked_round_a_radius_off_its_end() {
        // A wall along x = 3 from y = 0 to y = 4 on a 6 × 6 grid: the gap is at y 4..6.
        let holes: Vec<(usize, usize)> = (0..4).map(|y| (3, y)).collect();
        let m = grid(6, &holes);
        let (a, b) = (v3(1.5, 1.0, 0.0), v3(5.5, 1.0, 0.0));
        let (ta, tb) = (m.locate(a, 1.0).unwrap(), m.locate(b, 1.0).unwrap());
        assert!(!m.clear(ta, a, b, 1.0), "the wall blocks the straight line");
        let mut out = Vec::new();
        let r = 0.3;
        let len = m.path(a, ta, b, tb, r, 1000, &mut out).unwrap();
        // It turns only round the wall's end, one radius off its two corners, and ends at b.
        let (c0, c1) = (v3(3.0, 4.0, 0.0), v3(4.0, 4.0, 0.0));
        for p in &out[..out.len() - 1] {
            let d = (*p - c0).len().min((*p - c1).len());
            assert!((d - r).abs() < 1e-4, "a turn {d:.3} m from the wall's end: {out:?}");
        }
        assert_eq!(*out.last().unwrap(), b);
        assert!(len > 8.0 && len < 9.0, "{len}");
        // The same search gives the same bits.
        let mut again = Vec::new();
        assert_eq!(m.path(a, ta, b, tb, r, 1000, &mut again).unwrap().to_bits(), len.to_bits());
        assert_eq!(again, out);
    }

    #[test]
    fn grounded_funnel_follows_a_crest_and_projects_off_mesh_markers() {
        let mut mesh = grid(4, &[]);
        for v in &mut mesh.verts { v.z = (2.0 - (v.x - 2.0).abs()).max(0.0); }
        let a = v3(0.25, 1.4, 0.25);
        let b = v3(3.75, 2.6, 0.25);
        let (ta, tb) = (mesh.locate(a, 0.01).unwrap(), mesh.locate(b, 0.01).unwrap());
        let out = mesh.grounded_path(a, ta, b, tb, 0.2, 1000).unwrap();
        assert_eq!((out[0], *out.last().unwrap()), (a, b));
        assert!(out.iter().any(|p| (p.z - 2.0).abs() < 1e-5));
        for pair in out.windows(2) {
            let mid = (pair[0] + pair[1]) * 0.5;
            assert!((mid.z - (2.0 - (mid.x - 2.0).abs())).abs() < 1e-5, "{mid:?}");
        }
        let marker = v3(-0.4, 1.5, 0.1);
        assert!(mesh.project(marker, 0.3).is_none());
        assert_eq!(mesh.project(marker, 0.5).unwrap().1, v3(0.0, 1.5, 0.0));
        assert!(mesh.project(marker, f32::INFINITY).is_none());
    }

    #[test]
    fn a_gap_narrower_than_the_body_is_closed() {
        // A wall along x = 3 with a one-metre gap at y 2..3.
        let holes = [(3, 0), (3, 1), (3, 3), (3, 4), (3, 5)];
        let m = grid(6, &holes);
        let (a, b) = (v3(1.5, 2.5, 0.0), v3(5.5, 2.5, 0.0));
        let (ta, tb) = (m.locate(a, 1.0).unwrap(), m.locate(b, 1.0).unwrap());
        let mut out = Vec::new();
        assert!(m.path(a, ta, b, tb, 0.3, 1000, &mut out).is_some(), "a 0.6 m body fits a 1 m gap");
        assert!(m.path(a, ta, b, tb, 0.6, 1000, &mut out).is_none(), "a 1.2 m body does not");
        assert!(m.path(a, ta, b, tb, 0.3, 2, &mut out).is_none(), "the budget caps the search");
    }

    #[test]
    fn height_picks_the_deck_not_the_ground_below() {
        // Two overlapping squares, one 3 m above the other.
        let verts = vec![v3(0.0, 0.0, 0.0), v3(2.0, 0.0, 0.0), v3(2.0, 2.0, 0.0), v3(0.0, 0.0, 3.0), v3(2.0, 0.0, 3.0), v3(2.0, 2.0, 3.0)];
        let m = NavMesh::new(verts, vec![[0, 1, 2], [3, 4, 5]], vec![[NONE; 3]; 2]);
        assert_eq!(m.locate(v3(1.5, 0.5, 0.1), 1.0), Some(0));
        assert_eq!(m.locate(v3(1.5, 0.5, 2.9), 1.0), Some(1));
        assert_eq!(m.locate(v3(1.5, 0.5, 1.5), 1.0), None);
        // From the ground to someone on the deck above: not a straight walk.
        assert!(!m.clear(0, v3(1.5, 0.5, 0.0), v3(1.6, 0.6, 3.0), 1.0));
        assert!(m.clear(0, v3(1.5, 0.5, 0.0), v3(1.6, 0.6, 0.0), 1.0));
    }
}

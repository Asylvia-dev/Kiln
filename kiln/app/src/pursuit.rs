//! His way to you round what stands between: a path over Skyrim's navigation mesh, used only
//! while the straight walk is cut off. In the open, or with either of you off the mesh, nothing
//! here changes what he does.

use crate::collision::Collision;
use crate::nav::{from_nav, to_nav, Nav};
use glam::Vec3;
use kiln_core::m::V3;
use std::sync::Arc;

/// His body's radius for the path (m): it keeps him this far off walls and fence ends.
const RADIUS: f32 = 0.35;
/// How far above or below the mesh a foot may be and still stand on it (m).
const REACH: f32 = 1.0;
/// Triangles one search may expand: a cap on the work in one tick.
const BUDGET: usize = 6000;
/// How long the straight line must stay open before he stops following the path (s).
const CLEAR_HOLD: f32 = 0.25;
/// How much longer than the straight line a path must be before he leaves the fight to walk it
/// (m): a notch in the mesh between you at sword's length is not worth turning away for.
const MIN_DETOUR: f32 = 1.0;
/// A path corner counts as reached within this distance (m).
const REACHED: f32 = 0.4;
/// He heads for the point this far ahead along the path (m), so he takes corners as curves.
const LOOK_AHEAD: f32 = 1.0;
/// How fast the way he walks may turn toward that point (rad/s): a new plan or a corner bends
/// his course instead of snapping it.
const TURN: f32 = 4.0;

#[derive(Default)]
pub struct Pursuit {
    pub nav: Option<Arc<Nav>>,
    /// Off: he walks straight at you whatever is in the way (checks compare).
    pub off: bool,
    /// Following a path round something.
    pub blocked: bool,
    clear_for: f32,
    /// The corners ahead (mesh frame), the triangles it was planned between, and when.
    pub path: Vec<V3>,
    planned: Option<(u32, u32)>,
    since_plan: f32,
    /// Progress along the path: the shortest remaining length seen, and how long since it fell.
    best: f32,
    stalled: f32,
    pub plans: u32,
    /// The way he is walking along the path (unit, x and y of the mesh frame).
    heading: Option<V3>,
}

impl Pursuit {
    /// A fresh round: the mesh stays, the path goes.
    pub fn reset(&mut self) {
        let (nav, off) = (self.nav.take(), self.off);
        *self = Pursuit { nav, off, ..Pursuit::default() };
    }

    /// The point he should head for this tick (a look-ahead along the path) and how far he has
    /// to go along it, or `None` to walk straight at you as he always has.
    pub fn steer(&mut self, ground: &Collision, me: Vec3, you: Vec3, dt: f32) -> Option<(Vec3, f32)> {
        let nav = self.nav.clone()?;
        if self.off {
            return None;
        }
        let m = &nav.mesh;
        let (a, b) = (to_nav(me), to_nav(you));
        let (Some(ta), Some(tb)) = (m.locate(a, REACH), m.locate(b, REACH)) else {
            self.blocked = false;
            return None;
        };
        let clear = m.clear(ta, a, b, REACH);
        if self.blocked && clear {
            self.clear_for += dt;
            if self.clear_for >= CLEAR_HOLD {
                self.blocked = false;
            }
        } else {
            self.clear_for = 0.0;
        }
        // The mesh has notches round small props that a body walks through: only scenery
        // actually across the line sends him round.
        if !clear && !self.blocked && line_open(ground, me, you) {
            return None;
        }
        if !clear && !self.blocked {
            let mut path = Vec::new();
            let straight = (V3 { z: 0.0, ..b } - V3 { z: 0.0, ..a }).len();
            match m.path(a, ta, b, tb, RADIUS, BUDGET, &mut path) {
                Some(len) if len - straight >= MIN_DETOUR => {
                    self.blocked = true;
                    self.path = path;
                    self.best = len;
                    self.planned = Some((ta, tb));
                    (self.since_plan, self.stalled) = (0.0, 0.0);
                    self.plans += 1;
                }
                _ => return None,
            }
        }
        if !self.blocked {
            self.heading = None;
            self.path.clear();
            self.planned = None;
            return None;
        }
        self.since_plan += dt;
        // Plan again when either of you moves to another triangle, every second, or when he
        // stops getting closer (the mesh and the collision disagree).
        let replan = match self.planned {
            None => true,
            Some((pa, pb)) => pb != tb || (pa != ta && !self.path.is_empty() && self.since_plan > 0.25) || self.since_plan > 1.0 || self.stalled > 0.75,
        };
        if replan {
            let mut path = Vec::new();
            match m.path(a, ta, b, tb, RADIUS, BUDGET, &mut path) {
                Some(len) => {
                    self.path = path;
                    self.best = len;
                }
                None => self.path.clear(),
            }
            self.planned = Some((ta, tb));
            self.since_plan = 0.0;
            self.stalled = 0.0;
            self.plans += 1;
        }
        let flat = |p: V3| V3 { z: 0.0, ..p };
        while self.path.len() > 1 && (flat(self.path[0]) - flat(a)).len() < REACHED {
            self.path.remove(0);
        }
        let first = *self.path.first()?;
        let mut left = (flat(first) - flat(a)).len();
        for w in self.path.windows(2) {
            left += (w[1] - w[0]).len();
        }
        if left < self.best - 0.05 {
            self.best = left;
            self.stalled = 0.0;
        } else {
            self.stalled += dt;
        }
        // The point LOOK_AHEAD along the path from him.
        let mut from = flat(a);
        let mut budget = LOOK_AHEAD;
        let mut aim = first;
        for &c in &self.path {
            let seg = (flat(c) - from).len();
            if seg >= budget {
                let p = from + (flat(c) - from) * (budget / seg.max(1e-6));
                aim = V3 { z: c.z, ..p };
                break;
            }
            budget -= seg;
            from = flat(c);
            aim = c;
        }
        let want = (flat(aim) - flat(a)).norm_or(V3::X);
        let h = match self.heading {
            None => want,
            Some(h) => {
                // Turn by at most TURN * dt toward the wanted way.
                let ang = (h.x * want.y - h.y * want.x).atan2(h.dot(want));
                let step = ang.clamp(-TURN * dt, TURN * dt);
                let (s, c) = step.sin_cos();
                V3 { x: h.x * c - h.y * s, y: h.x * s + h.y * c, z: 0.0 }
            }
        };
        self.heading = Some(h);
        Some((from_nav(a + h * LOOK_AHEAD), left))
    }

    pub fn hash(&self) -> u32 {
        let mut h = (self.blocked as u32) ^ self.plans.rotate_left(3) ^ (self.path.len() as u32).rotate_left(11);
        for p in &self.path {
            h = h.rotate_left(5) ^ p.x.to_bits() ^ p.y.to_bits().rotate_left(9);
        }
        h ^ self.clear_for.to_bits().rotate_left(17) ^ self.stalled.to_bits().rotate_left(23)
    }
}

/// Whether the straight line from `a` to `b` (feet, render space) is free of scenery at knee and
/// chest height.
pub fn line_open(ground: &Collision, a: Vec3, b: Vec3) -> bool {
    for h in [0.5f32, 1.2] {
        let (p, q) = (a + Vec3::Y * h, b + Vec3::Y * h);
        let d = q - p;
        let mut hit = false;
        ground.tris_in_box(p.min(q) - Vec3::splat(0.1), p.max(q) + Vec3::splat(0.1), |[v0, v1, v2]| {
            if hit { return; }
            // Moller-Trumbore, the segment as t in 0..1.
            let (e1, e2) = (v1 - v0, v2 - v0);
            let pv = d.cross(e2);
            let det = e1.dot(pv);
            if det.abs() < 1e-9 { return; }
            let inv = 1.0 / det;
            let tv = p - v0;
            let u = tv.dot(pv) * inv;
            if !(0.0..=1.0).contains(&u) { return; }
            let qv = tv.cross(e1);
            let v = d.dot(qv) * inv;
            if v < 0.0 || u + v > 1.0 { return; }
            let t = e2.dot(qv) * inv;
            if (0.0..=1.0).contains(&t) { hit = true; }
        });
        if hit { return false; }
    }
    true
}

use super::{Input, Kind, Spell, DT};
use crate::m::{v3, V3};
use crate::physics::{closest_between_segments, segment_triangle, Body, Empty, Physics, StaticWorld};
use crate::refs::RefId;
use std::cmp::Ordering;
use std::sync::Arc;

/// Poses are sampled at this tick boundary. Offset translates actor-local metres to flight space.
/// Pass the targetable body indices only (no anchors or swords). IDs must be unique.
pub struct Actor<'a> {
    pub id: RefId,
    pub offset: V3,
    pub parts: &'a [usize],
    pub physics: &'a mut Physics,
}

#[derive(Debug)]
pub struct MagicHit {
    pub target: RefId,
    pub body: usize,
    /// Flight-space contact in metres, followed by momentum already applied (N s).
    pub point: V3,
    pub impulse: V3,
    pub direct: bool,
    /// (source effect form, damage kind, magnitude delivered). Health consumes this once.
    pub amounts: Vec<(u32, Kind, f32)>,
}

#[derive(Debug)]
pub struct Impact {
    pub point: V3,
    pub hits: Vec<MagicHit>,
}

pub struct Bolt {
    flight: Physics,
    caster: RefId,
    shoulder: Option<V3>,
    spell: Arc<Spell>,
    remaining: f32,
    pub visual_seed: u32,
    active: bool,
}

#[derive(Clone, Copy)]
struct Contact {
    t: f32,
    point: V3,
    actor: Option<(RefId, usize)>,
}

/// Minimum distance from a *prefix* of the sweep to a convex shape is monotone. Bisect the
/// first overlapping prefix, even when both endpoints of the complete tick miss a thin wall.
fn sweep(start: V3, delta: V3, radius: f32, closest: impl Fn(V3) -> (V3, V3)) -> Option<(f32, V3)> {
    let overlaps = |t| {
        let (a, b) = closest(start + delta * t);
        ((a - b).len_sq() <= radius * radius).then_some(b)
    };
    let mut point = overlaps(1.0)?;
    if let Some(p) = overlaps(0.0) { return Some((0.0, p)); }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        if let Some(p) = overlaps(mid) { hi = mid; point = p; } else { lo = mid; }
    }
    Some((hi, point))
}

fn near_triangles(world: &dyn StaticWorld, a: V3, b: V3, radius: f32) -> Vec<[V3; 3]> {
    let pad = v3(radius, radius, radius);
    let mut tris = Vec::new();
    world.triangles(v3(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)) - pad,
        v3(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)) + pad, &mut tris);
    tris
}

fn blocked(world: &dyn StaticWorld, from: V3, to: V3) -> bool {
    near_triangles(world, from, to, 0.0).iter().any(|tri| {
        let (a, b) = segment_triangle(from, to, tri);
        (a - b).len_sq() < 1e-10 && (a - from).len_sq() > 1e-10
    })
}

fn order(a: Contact, b: Contact) -> Ordering {
    // Scenery wins coincident contacts. Stable IDs and coordinates break remaining ties.
    a.t.total_cmp(&b.t).then_with(|| a.actor.cmp(&b.actor))
        .then_with(|| a.point.x.total_cmp(&b.point.x)).then_with(|| a.point.y.total_cmp(&b.point.y))
        .then_with(|| a.point.z.total_cmp(&b.point.z))
}

impl Actor<'_> {
    fn spine(&self, body: usize) -> (V3, V3, f32) {
        let b = &self.physics.bodies[body];
        (b.world_point(b.cap_a) + self.offset, b.world_point(b.cap_b) + self.offset, b.radius)
    }

    fn nearest(&self, from: V3) -> Option<(usize, V3, f32)> {
        self.parts.iter().map(|&body| {
            let (a, b, radius) = self.spine(body);
            let (_, axis) = closest_between_segments(from, from, a, b);
            let d = axis - from;
            let dist = (d.len() - radius).max(0.0);
            (body, from + d.norm_or(V3::Z) * dist, dist)
        }).min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)))
    }
}

impl Bolt {
    pub(super) fn new(spell: Arc<Spell>, input: Input, mass: f32, visual_seed: u32, caster: RefId) -> Self {
        let m = spell.missile;
        let (mut ball, _) = Body::capsule(mass, input.palm, input.palm, m.radius);
        ball.v = input.aim.norm_or(V3::Y) * m.speed;
        let mut flight = Physics::new();
        flight.bodies.push(ball);
        flight.gravity = flight.gravity * m.gravity_scale;
        flight.substeps = 1; // unconstrained free body; sweep the whole step for contacts
        Self { flight, caster, shoulder: Some(input.shoulder), remaining: m.range, spell, active: true, visual_seed }
    }

    pub fn body(&self) -> &Body { &self.flight.bodies[0] }
    pub fn spell(&self) -> &Arc<Spell> { &self.spell }
    pub fn projectile_form(&self) -> u32 { self.spell.missile.form }
    pub fn active(&self) -> bool { self.active }

    fn first_contact(&self, world: &dyn StaticWorld, actors: &[Actor<'_>], start: V3, delta: V3) -> Option<Contact> {
        let radius = self.body().radius;
        let mut first = None;
        let mut consider = |c| {
            if first.is_none_or(|old| order(c, old).is_lt()) { first = Some(c); }
        };
        for tri in near_triangles(world, start, start + delta, radius) {
            if let Some((t, point)) = sweep(start, delta, radius, |end| segment_triangle(start, end, &tri)) {
                consider(Contact { t, point, actor: None });
            }
        }
        for actor in actors.iter().filter(|actor| actor.id != self.caster) {
            for &body in actor.parts {
                let (a, b, part_radius) = actor.spine(body);
                if let Some((t, axis)) = sweep(start, delta, radius + part_radius, |end|
                    closest_between_segments(start, end, a, b)) {
                    let centre = start + delta * t;
                    let point = axis + (centre - axis).norm_or(-delta.norm_or(V3::Z)) * part_radius;
                    consider(Contact { t, point, actor: Some((actor.id, body)) });
                }
            }
        }
        first
    }

    pub fn tick(&mut self, world: &dyn StaticWorld, actors: &mut [Actor<'_>], splash_ratio: f32) -> Option<Impact> {
        if !self.active { return None; }
        let start = self.body().x;
        if let Some(shoulder) = self.shoulder.take() {
            let reach = start - shoulder;
            if reach.len_sq() > 0.0 {
                if let Some(contact) = self.first_contact(world, actors, shoulder, reach) {
                    return Some(self.impact(world, actors, contact, shoulder + reach * contact.t, splash_ratio));
                }
            }
        }
        self.flight.step(DT, &Empty);
        let path = self.body().x - start;
        let travel = path.len().min(self.remaining);
        let delta = path.norm_or(V3::ZERO) * travel;
        self.remaining -= travel;
        let Some(contact) = self.first_contact(world, actors, start, delta) else {
            if self.remaining <= 0.0 {
                self.flight.bodies[0].x = start + delta;
                self.active = false;
            }
            return None;
        };
        Some(self.impact(world, actors, contact, start + delta * contact.t, splash_ratio))
    }

    fn impact(&mut self, world: &dyn StaticWorld, actors: &mut [Actor<'_>], contact: Contact, centre: V3, splash_ratio: f32) -> Impact {
        self.active = false;
        self.flight.bodies[0].x = centre;
        let momentum = self.body().momentum().0;
        let mut hits = Vec::new();
        for actor in actors.iter_mut().filter(|actor| actor.id != self.caster) {
            let directly_hit = contact.actor.filter(|&(id, _)| id == actor.id);
            let (body, point, distance) = if let Some((_, body)) = directly_hit {
                (body, contact.point, 0.0)
            } else if let Some(nearest) = actor.nearest(contact.point) { nearest } else { continue };
            let direct = directly_hit.is_some();
            let mut amounts = Vec::new();
            let mut strength = 0.0_f32;
            for e in &self.spell.effects {
                if direct || (e.radius > 0.0 && distance < e.radius) {
                    amounts.push((e.id, e.kind, e.magnitude));
                    if e.radius > 0.0 { strength = strength.max(1.0 - distance / e.radius); }
                }
            }
            if amounts.is_empty() || (!direct && blocked(world, centre, point)) { continue; }
            let impulse = if direct { momentum } else {
                (point - contact.point).norm_or(V3::Z) * (momentum.len() * strength * splash_ratio.max(0.0))
            };
            actor.physics.impulse(body, point - actor.offset, impulse);
            hits.push(MagicHit { target: actor.id, body, point, impulse, direct, amounts });
        }
        hits.sort_unstable_by_key(|h| h.target);
        Impact { point: contact.point, hits }
    }
}

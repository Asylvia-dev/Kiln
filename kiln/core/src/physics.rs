//! Rigid-body physics for bodies: XPBD (Müller et al. 2020), following the author's own joint code
//! (one solve pass per substep, signed-angle limits). Capsule bodies, ball and hinge joints with
//! Skyrim-style limits, pose drives with damping, and contacts with friction against static
//! triangles. Pure and deterministic. Simulate in a local frame near the origin: f32 positions far
//! from it make XPBD's position-derived velocities noisy.

use crate::m::*;

#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub x: V3,
    pub q: Q,
    pub v: V3,
    pub w: V3,
    pub inv_mass: f32,
    /// Body-frame inertia and its inverse.
    pub inertia: M3,
    pub inv_inertia: M3,
    /// Capsule in the body frame (relative to the centre of mass).
    pub cap_a: V3,
    pub cap_b: V3,
    pub radius: f32,
    /// Use the full capsule spine for contacts with thin scenery (held weapons).
    pub precise_capsule: bool,
    pub friction: f32,
    pub lin_damping: f32,
    pub ang_damping: f32,
    /// Spin damping while touching the ground, per second (rolling and pivot resistance).
    pub rolling: f32,
    pub x_prev: V3,
    pub q_prev: Q,
}

impl Body {
    /// A solid capsule from a to b (any frame); its centre of mass becomes the body origin.
    pub fn capsule(mass: f32, a: V3, b: V3, radius: f32) -> (Body, V3) {
        let mid = (a + b) * 0.5;
        let axis = b - a;
        let len = axis.len();
        let (i_perp, i_axis, u) = if len < 1e-4 {
            let i = 0.4 * mass * radius * radius;
            (i, i, V3::X)
        } else {
            (mass * (3.0 * radius * radius + len * len) / 12.0 + 0.25 * mass * radius * radius * 0.5, 0.5 * mass * radius * radius, axis / len)
        };
        let inertia = M3::iso_plus_axis(i_perp, i_axis - i_perp, u);
        let inv_inertia = M3::iso_plus_axis(1.0 / i_perp, 1.0 / i_axis - 1.0 / i_perp, u);
        let body = Body {
            x: mid,
            q: Q::ID,
            v: V3::ZERO,
            w: V3::ZERO,
            inv_mass: 1.0 / mass,
            inertia,
            inv_inertia,
            cap_a: a - mid,
            cap_b: b - mid,
            radius,
            precise_capsule: false,
            friction: 0.6,
            lin_damping: 0.0,
            ang_damping: 0.0,
            rolling: 2.0,
            x_prev: mid,
            q_prev: Q::ID,
        };
        (body, mid)
    }
    /// An immovable body (an anchor).
    pub fn fixed(x: V3) -> Body {
        Body { x, q: Q::ID, v: V3::ZERO, w: V3::ZERO, inv_mass: 0.0, inertia: M3::ZERO, inv_inertia: M3::ZERO, cap_a: V3::ZERO, cap_b: V3::ZERO, radius: 0.0, precise_capsule: false, friction: 0.6, lin_damping: 0.0, ang_damping: 0.0, rolling: 0.0, x_prev: x, q_prev: Q::ID }
    }
    /// World inverse inertia times a world vector.
    pub fn iiw(&self, v: V3) -> V3 {
        self.q.rotate(self.inv_inertia.mul_v(self.q.conj().rotate(v)))
    }
    pub fn world_point(&self, local: V3) -> V3 {
        self.x + self.q.rotate(local)
    }
    pub fn momentum(&self) -> (V3, V3) {
        let m = if self.inv_mass > 0.0 { 1.0 / self.inv_mass } else { 0.0 };
        let l = self.q.rotate(self.inertia.mul_v(self.q.conj().rotate(self.w)));
        (self.v * m, l)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Limit {
    None,
    /// Cone around the twist axis, and twist about it (radians).
    Ball { cone: f32, twist_min: f32, twist_max: f32 },
    /// Hinge about the axis, angle between the reference perps (radians).
    Hinge { min: f32, max: f32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Joint {
    /// Parent and child bodies.
    pub a: usize,
    pub b: usize,
    /// Pivots in each body's frame.
    pub pa: V3,
    pub pb: V3,
    /// Twist or hinge axis, and the reference perpendicular, in each body's frame.
    pub axis_a: V3,
    pub perp_a: V3,
    pub axis_b: V3,
    pub perp_b: V3,
    pub limit: Limit,
    /// Target orientation of the child relative to the parent (conj(q_a) * q_b).
    pub drive: Option<Q>,
    /// XPBD compliance of the drive (0 = rigid). Higher is softer.
    pub drive_compliance: f32,
    /// Drive damping as a time constant (seconds): 2·zeta/omega for a spring of omega rad/s.
    /// Applied inside the constraint (XPBD damping), so it damps motion about the joint, not the body.
    pub drive_damping: f32,
    /// Accumulated drive multipliers this substep (XPBD), one per world axis.
    pub drive_lambda: [f32; 3],
    /// Positional compliance (0 = rigid joint). Soft joints make springs, like the root assist.
    pub pos_compliance: f32,
    /// Positional damping as a time constant (seconds), XPBD-style.
    pub pos_damping: f32,
    /// Multiplier on the positional compliance of the vertical (Z) row only.
    pub pos_z_scale: f32,
    pub pos_lambda: [f32; 3],
    /// Strongest force (N) the positional spring may pull with on each axis, and strongest torque
    /// (N·m) the drive may twist with: a sword arm is strong, not infinitely strong.
    pub pos_max: f32,
    pub drive_max: f32,
}

impl Joint {
    /// Sets the drive to behave like a spring of `freq_hz` with damping ratio `zeta` (1 = critical),
    /// for a child of the given inertia about the joint (kg·m²).
    pub fn set_drive(&mut self, target: Q, freq_hz: f32, zeta: f32, inertia: f32) {
        let omega = core::f32::consts::TAU * freq_hz;
        self.drive = Some(target);
        self.drive_compliance = 1.0 / (inertia.max(1e-4) * omega * omega);
        self.drive_damping = 2.0 * zeta / omega;
    }
    pub fn ball(a: usize, b: usize, pa: V3, pb: V3) -> Joint {
        Joint { a, b, pa, pb, axis_a: V3::X, perp_a: V3::Y, axis_b: V3::X, perp_b: V3::Y, limit: Limit::None, drive: None, drive_compliance: 0.0, drive_damping: 0.0, drive_lambda: [0.0; 3], pos_compliance: 0.0, pos_damping: 0.0, pos_z_scale: 1.0, pos_lambda: [0.0; 3], pos_max: f32::INFINITY, drive_max: f32::INFINITY }
    }
}

/// The static world, as triangles near a box.
pub trait StaticWorld {
    fn triangles(&self, min: V3, max: V3, out: &mut Vec<[V3; 3]>);
    /// Terrain height under (x, y), if there is terrain: a backstop so nothing ends up below it.
    fn ground(&self, _x: f32, _y: f32) -> Option<f32> {
        None
    }
}

/// No world at all.
pub struct Empty;
impl StaticWorld for Empty {
    fn triangles(&self, _min: V3, _max: V3, _out: &mut Vec<[V3; 3]>) {}
}

#[derive(Clone, Copy, Debug)]
struct Contact {
    body: usize,
    n: V3,
    local: V3,
    /// Normal velocity change this substep's position correction implies (m/s).
    dvn: f32,
}

pub struct Physics {
    pub bodies: Vec<Body>,
    pub joints: Vec<Joint>,
    pub gravity: V3,
    pub substeps: u32,
    /// Static friction as a multiple of each body's friction.
    pub static_friction: f32,
    /// External torque on each body (N·m), held for the whole step: muscles, gravity compensation.
    pub torque: Vec<V3>,
    /// Body pairs that collide with each other (capsule against capsule): limbs against the torso,
    /// legs against each other, with an allowed overlap (shapes that already touch at rest).
    /// Jointed neighbours are left out by whoever fills this.
    pub self_pairs: Vec<(usize, usize, f32)>,
    /// Per self pair, over the last step: the impulse its contacts gave the pair's second body
    /// (N·s), and where (the last contact point). This is how a blade knows what it hit and how hard.
    pub pair_impulse: Vec<V3>,
    pub pair_point: Vec<V3>,
    /// Total normal impulse (N·s) and fastest inward contact (m/s) on static geometry this tick.
    pub surface_hits: Vec<(f32, f32)>,
    tris: Vec<Vec<[V3; 3]>>,
    ground: Vec<Option<f32>>,
    contacts: Vec<Contact>,
}

fn positional(bodies: &mut [Body], a: usize, b: Option<usize>, pa: V3, pb: V3, corr: V3, compliance: f32, h: f32) -> f32 {
    let c = corr.len();
    if c < 1e-9 {
        return 0.0;
    }
    let n = corr / c;
    let ra = pa - bodies[a].x;
    let rna = ra.cross(n);
    let mut w = bodies[a].inv_mass + rna.dot(bodies[a].iiw(rna));
    let rb = b.map(|b| pb - bodies[b].x).unwrap_or(V3::ZERO);
    if let Some(b) = b {
        let rnb = rb.cross(n);
        w += bodies[b].inv_mass + rnb.dot(bodies[b].iiw(rnb));
    }
    if w <= 0.0 {
        return 0.0;
    }
    let lambda = c / (w + compliance / (h * h));
    let p = n * lambda;
    {
        let ba = &mut bodies[a];
        ba.x += p * ba.inv_mass;
        let dw = ba.iiw(ra.cross(p));
        ba.q = ba.q.integrate(dw, 1.0);
    }
    if let Some(b) = b {
        let bb = &mut bodies[b];
        bb.x -= p * bb.inv_mass;
        let dw = bb.iiw(rb.cross(p));
        bb.q = bb.q.integrate(-dw, 1.0);
    }
    lambda
}

/// Rotates body a by `corr` (a rotation vector) and body b the opposite way, weighted by inertia.
fn angular(bodies: &mut [Body], a: usize, b: usize, corr: V3, compliance: f32, h: f32) -> f32 {
    let c = corr.len();
    if c < 1e-9 {
        return 0.0;
    }
    let n = corr / c;
    let w = n.dot(bodies[a].iiw(n)) + n.dot(bodies[b].iiw(n));
    if w <= 0.0 {
        return 0.0;
    }
    let lambda = c / (w + compliance / (h * h));
    let p = n * lambda;
    let da = bodies[a].iiw(p);
    bodies[a].q = bodies[a].q.integrate(da, 1.0);
    let db = bodies[b].iiw(p);
    bodies[b].q = bodies[b].q.integrate(-db, 1.0);
    lambda
}

/// A compliant angular constraint solved as three rows on fixed world axes, each with its own
/// accumulated multiplier and XPBD damping (Macklin 2016). One row along the error would leave
/// motion *around* the target undamped: a kicked ball joint would orbit forever.
/// `error` is the rotation to apply to body a (and the opposite to b) to reach the target.
fn angular_xpbd(bodies: &mut [Body], a: usize, b: usize, error: impl Fn(&[Body]) -> V3, compliance: f32, damping: f32, max: f32, lambda: &mut [f32; 3], h: f32) {
    let at = compliance / (h * h);
    let cap = max * h * h;
    let gamma = damping / h;
    let spin = |b: &Body| {
        let d = b.q * b.q_prev.conj();
        let r = d.xyz() * 2.0;
        if d.w < 0.0 { -r } else { r }
    };
    for (k, n) in [V3::X, V3::Y, V3::Z].into_iter().enumerate() {
        let w = n.dot(bodies[a].iiw(n)) + n.dot(bodies[b].iiw(n));
        if w <= 0.0 {
            continue;
        }
        let c = error(bodies).dot(n);
        // Error shrinks as a turns along +n and b along -n.
        let grow = spin(&bodies[b]).dot(n) - spin(&bodies[a]).dot(n);
        let dl = (c - at * lambda[k] + gamma * grow) / ((1.0 + gamma) * w + at);
        let dl = (lambda[k] + dl).clamp(-cap, cap) - lambda[k];
        lambda[k] += dl;
        let p = n * dl;
        let da = bodies[a].iiw(p);
        bodies[a].q = bodies[a].q.integrate(da, 1.0);
        let db = bodies[b].iiw(p);
        bodies[b].q = bodies[b].q.integrate(-db, 1.0);
    }
}

/// A soft positional constraint between local pivots, as three rows on fixed world axes with
/// accumulated multipliers and XPBD damping, so sway in every direction is damped.
fn positional_xpbd(bodies: &mut [Body], a: usize, b: usize, la: V3, lb: V3, compliance: f32, z_scale: f32, damping: f32, max: f32, lambda: &mut [f32; 3], h: f32) {
    let gamma = damping / h;
    let cap = max * h * h;
    for (k, n) in [V3::X, V3::Y, V3::Z].into_iter().enumerate() {
        let at = compliance * if k == 2 { z_scale } else { 1.0 } / (h * h);
        let (pa, pb) = (bodies[a].world_point(la), bodies[b].world_point(lb));
        let ra = pa - bodies[a].x;
        let rb = pb - bodies[b].x;
        let (rna, rnb) = (ra.cross(n), rb.cross(n));
        let w = bodies[a].inv_mass + rna.dot(bodies[a].iiw(rna)) + bodies[b].inv_mass + rnb.dot(bodies[b].iiw(rnb));
        if w <= 0.0 {
            continue;
        }
        let c = (pb - pa).dot(n);
        let prev = |bd: &Body, l: V3| bd.x_prev + bd.q_prev.rotate(l);
        let grow = (pb - prev(&bodies[b], lb) - (pa - prev(&bodies[a], la))).dot(n);
        let dl = (c - at * lambda[k] + gamma * grow) / ((1.0 + gamma) * w + at);
        let dl = (lambda[k] + dl).clamp(-cap, cap) - lambda[k];
        lambda[k] += dl;
        let p = n * dl;
        {
            let ba = &mut bodies[a];
            ba.x += p * ba.inv_mass;
            let dw = ba.iiw(ra.cross(p));
            ba.q = ba.q.integrate(dw, 1.0);
        }
        let bb = &mut bodies[b];
        bb.x -= p * bb.inv_mass;
        let dw = bb.iiw(rb.cross(p));
        bb.q = bb.q.integrate(-dw, 1.0);
    }
}

fn limit_angle(bodies: &mut [Body], a: usize, b: usize, n: V3, va: V3, vb: V3, min: f32, max: f32, compliance: f32, h: f32) {
    let phi = signed_angle(n, va, vb);
    if phi >= min && phi <= max {
        return;
    }
    let ra = Q::axis_angle(n, phi.clamp(min, max)).rotate(va);
    angular(bodies, a, b, ra.cross(vb), compliance, h);
}

/// Closest points between segments p1-q1 and p2-q2 (Ericson, Real-Time Collision Detection 5.1.9).
pub fn closest_between_segments(p1: V3, q1: V3, p2: V3, q2: V3) -> (V3, V3) {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.len_sq(), d2.len_sq(), d2.dot(r));
    let eps = 1e-10;
    let (s, t);
    if a <= eps && e <= eps {
        return (p1, p2);
    }
    if a <= eps {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= eps {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut ss = if denom != 0.0 { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut tt = (b * ss + f) / e;
            if tt < 0.0 {
                tt = 0.0;
                ss = (-c / a).clamp(0.0, 1.0);
            } else if tt > 1.0 {
                tt = 1.0;
                ss = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = ss;
            t = tt;
        }
    }
    (p1 + d1 * s, p2 + d2 * t)
}

fn closest_on_tri(p: V3, t: &[V3; 3]) -> V3 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 { return a; }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 { return b; }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 { return a + ab * (d1 / (d1 - d3)); }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 { return c; }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 { return a + ac * (d2 / (d2 - d6)); }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 { return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))); }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// Closest points of a segment and triangle. A narrow post can pass between all three
/// samples of a long blade; check the blade spine against the face and each of its edges.
pub fn segment_triangle(a: V3, b: V3, tri: &[V3; 3]) -> (V3, V3) {
    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
    let den = (b - a).dot(n);
    if den.abs() > 1e-10 {
        let t = (tri[0] - a).dot(n) / den;
        if (0.0..=1.0).contains(&t) {
            let p = a + (b - a) * t;
            if (p - closest_on_tri(p, tri)).len_sq() < 1e-10 { return (p, p); }
        }
    }
    let mut pair = (a, closest_on_tri(a, tri));
    let mut best = (pair.0 - pair.1).len_sq();
    let mut consider = |p: V3, q: V3| {
        let d = (p - q).len_sq();
        if d < best { best = d; pair = (p, q); }
    };
    consider(b, closest_on_tri(b, tri));
    for i in 0..3 {
        let (p, q) = closest_between_segments(a, b, tri[i], tri[(i + 1) % 3]);
        consider(p, q);
    }
    pair
}

impl Physics {
    pub fn new() -> Physics {
        Physics { bodies: Vec::new(), joints: Vec::new(), gravity: v3(0.0, 0.0, -9.81), substeps: 32, static_friction: 1.2, torque: Vec::new(), self_pairs: Vec::new(), pair_impulse: Vec::new(), pair_point: Vec::new(), surface_hits: Vec::new(), tris: Vec::new(), ground: Vec::new(), contacts: Vec::new() }
    }

    /// One frame of `dt` seconds. Nearby static triangles are gathered once; contacts are solved
    /// every substep against that set.
    pub fn step(&mut self, dt: f32, world: &dyn StaticWorld) {
        let n = self.bodies.len();
        self.surface_hits.clear();
        self.surface_hits.resize(n, (0.0, 0.0));
        self.tris.resize_with(n, Vec::new);
        self.ground.resize(n, None);
        for (i, b) in self.bodies.iter().enumerate() {
            self.tris[i].clear();
            self.ground[i] = world.ground(b.x.x, b.x.y);
            if b.inv_mass == 0.0 || b.radius <= 0.0 {
                continue;
            }
            let (pa, pb) = (b.world_point(b.cap_a), b.world_point(b.cap_b));
            let spin_reach = if b.precise_capsule { b.w.len() * b.cap_a.len().max(b.cap_b.len()) } else { 0.0 };
            let reach = b.radius + 0.25 + (b.v.len() + spin_reach) * dt;
            let lo = v3(pa.x.min(pb.x), pa.y.min(pb.y), pa.z.min(pb.z)) - v3(reach, reach, reach);
            let hi = v3(pa.x.max(pb.x), pa.y.max(pb.y), pa.z.max(pb.z)) + v3(reach, reach, reach);
            world.triangles(lo, hi, &mut self.tris[i]);
        }
        let h = dt / self.substeps as f32;
        self.pair_impulse.clear();
        self.pair_impulse.resize(self.self_pairs.len(), V3::ZERO);
        self.pair_point.resize(self.self_pairs.len(), V3::ZERO);
        for _ in 0..self.substeps {
            self.integrate(h);
            self.contacts.clear();
            for j in &mut self.joints {
                j.drive_lambda = [0.0; 3];
                j.pos_lambda = [0.0; 3];
            }
            self.solve_joints(h);
            self.solve_joints(h);
            self.solve_contacts(h);
            self.solve_self(h);
            self.update_velocities(h);
            self.velocity_pass(h);
        }
    }

    fn integrate(&mut self, h: f32) {
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if b.inv_mass == 0.0 {
                // Kinematic: moved by whoever owns it, through its velocity, so it sweeps smoothly
                // across the substeps and the springs pulling on it see its true speed.
                b.x_prev = b.x;
                b.q_prev = b.q;
                b.x += b.v * h;
                b.q = b.q.integrate(b.w, h);
                continue;
            }
            if let Some(t) = self.torque.get(i) {
                let dw = b.iiw(*t) * h;
                b.w += dw;
            }
            b.x_prev = b.x;
            b.q_prev = b.q;
            b.v += self.gravity * h;
            b.x += b.v * h;
            // Gyroscopic term, so a free tumbling body keeps its angular momentum.
            let wl = b.q.conj().rotate(b.w);
            let gyro = wl.cross(b.inertia.mul_v(wl));
            let wl = wl - b.inv_inertia.mul_v(gyro) * h;
            b.w = b.q.rotate(wl);
            b.q = b.q.integrate(b.w, h);
        }
    }

    fn solve_joints(&mut self, h: f32) {
        for ji in 0..self.joints.len() {
            let j = self.joints[ji];
            let bodies = &mut self.bodies[..];
            match j.limit {
                Limit::None => {}
                Limit::Hinge { min, max } => {
                    let (aa, ab) = (bodies[j.a].q.rotate(j.axis_a), bodies[j.b].q.rotate(j.axis_b));
                    angular(bodies, j.a, j.b, aa.cross(ab), 0.0, h);
                    let nax = bodies[j.a].q.rotate(j.axis_a);
                    let (pa, pb) = (bodies[j.a].q.rotate(j.perp_a), bodies[j.b].q.rotate(j.perp_b));
                    limit_angle(bodies, j.a, j.b, nax, pa, pb, min, max, 0.0, h);
                }
                Limit::Ball { cone, twist_min, twist_max } => {
                    let (a0, a1) = (bodies[j.a].q.rotate(j.axis_a), bodies[j.b].q.rotate(j.axis_b));
                    let c = a0.cross(a1);
                    if c.len() > 1e-6 {
                        limit_angle(bodies, j.a, j.b, c.norm_or(V3::Z), a0, a1, 0.0, cone, 0.0, h);
                    }
                    let (a0, a1) = (bodies[j.a].q.rotate(j.axis_a), bodies[j.b].q.rotate(j.axis_b));
                    let nt = (a0 + a1).norm_or(a0);
                    let p0 = bodies[j.a].q.rotate(j.perp_a);
                    let p1 = bodies[j.b].q.rotate(j.perp_b);
                    let b0 = (p0 - nt * nt.dot(p0)).norm_or(p0);
                    let b1 = (p1 - nt * nt.dot(p1)).norm_or(p1);
                    limit_angle(bodies, j.a, j.b, nt, b0, b1, twist_min, twist_max, 0.0, h);
                }
            }
            if let Some(t) = j.drive {
                let error = move |bs: &[Body]| {
                    let mut dq = (bs[j.a].q * t) * bs[j.b].q.conj();
                    if dq.w < 0.0 {
                        dq = Q::new(-dq.x, -dq.y, -dq.z, -dq.w);
                    }
                    -(dq.xyz() * 2.0)
                };
                angular_xpbd(bodies, j.a, j.b, error, j.drive_compliance, j.drive_damping, j.drive_max, &mut self.joints[ji].drive_lambda, h);
            }
            let bodies = &mut self.bodies[..];
            let (pa, pb) = (bodies[j.a].world_point(j.pa), bodies[j.b].world_point(j.pb));
            if j.pos_compliance > 0.0 {
                positional_xpbd(bodies, j.a, j.b, j.pa, j.pb, j.pos_compliance, j.pos_z_scale, j.pos_damping, j.pos_max, &mut self.joints[ji].pos_lambda, h);
            } else {
                positional(bodies, j.a, Some(j.b), pa, pb, pb - pa, 0.0, h);
            }
        }
    }

    fn solve_contacts(&mut self, h: f32) {
        for i in 0..self.bodies.len() {
            if self.tris[i].is_empty() {
                continue;
            }
            let b = self.bodies[i];
            let samples: &[V3] = if (b.cap_b - b.cap_a).len() > 1e-4 { &[b.cap_a, (b.cap_a + b.cap_b) * 0.5, b.cap_b] } else { &[b.cap_a] };
            for (sample_index, &s) in samples.iter().enumerate() {
                for ti in 0..self.tris[i].len() {
                    let tri = self.tris[i][ti];
                    let body = self.bodies[i];
                    let (c, q) = if body.precise_capsule && sample_index == 1 {
                        segment_triangle(body.world_point(body.cap_a), body.world_point(body.cap_b), &tri)
                    } else {
                        let c = body.world_point(s);
                        (c, closest_on_tri(c, &tri))
                    };
                    let d = c - q;
                    let dist = d.len();
                    if dist >= body.radius {
                        continue;
                    }
                    let n = if dist > 1e-6 { d / dist } else { (tri[1] - tri[0]).cross(tri[2] - tri[0]).norm_or(V3::Z) };
                    let depth = body.radius - dist;
                    let p = c - n * body.radius;
                    let local = body.q.conj().rotate(p - body.x);
                    let rn = (p - body.x).cross(n);
                    let wn = body.inv_mass + rn.dot(body.iiw(rn));
                    let lambda = positional(&mut self.bodies, i, None, p, p, n * depth, 0.0, h);
                    let inbound = -(body.v + body.w.cross(p - body.x)).dot(n);
                    let hit = &mut self.surface_hits[i];
                    hit.0 += lambda / h;
                    hit.1 = hit.1.max(inbound);
                    // Static friction: undo tangential slip of the contact point this substep.
                    let body = self.bodies[i];
                    let now = body.world_point(local);
                    let before = body.x_prev + body.q_prev.rotate(local);
                    let dp = now - before;
                    let dpt = dp - n * n.dot(dp);
                    if dpt.len() < body.friction * self.static_friction * depth {
                        positional(&mut self.bodies, i, None, now, now, -dpt, 0.0, h);
                    }
                    self.contacts.push(Contact { body: i, n, local, dvn: lambda * wn / h });
                }
                // Backstop: a sphere pushed well below the terrain is lifted straight back out,
                // whatever the triangle contacts said (they can flip once a centre is underneath).
                if let Some(gz) = self.ground[i] {
                    let body = self.bodies[i];
                    let c = body.world_point(s);
                    let below = gz - (c.z - body.radius);
                    if below > 0.05 {
                        let p = c - V3::Z * body.radius;
                        positional(&mut self.bodies, i, None, p, p, V3::Z * below, 0.0, h);
                    }
                }
            }
        }
    }

    /// Capsule-against-capsule contacts between listed body pairs: no limb passes into the body.
    fn solve_self(&mut self, h: f32) {
        for k in 0..self.self_pairs.len() {
            let (i, j, allow) = self.self_pairs[k];
            let (a, b) = (self.bodies[i], self.bodies[j]);
            let (ca, cb) = closest_between_segments(a.world_point(a.cap_a), a.world_point(a.cap_b), b.world_point(b.cap_a), b.world_point(b.cap_b));
            let d = cb - ca;
            let dist = d.len();
            let pen = a.radius + b.radius - dist - allow;
            if pen <= 0.0 {
                continue;
            }
            let n = if dist > 1e-6 { d / dist } else { V3::Z };
            let (pa, pb) = (ca + n * a.radius, cb - n * b.radius);
            let lambda = positional(&mut self.bodies, i, Some(j), pa, pb, -(n * pen), 0.0, h);
            self.pair_impulse[k] += n * (lambda / h);
            self.pair_point[k] = (pa + pb) * 0.5;
        }
    }

    /// A static contact still supporting this body or a dynamic contact that pushed it last tick.
    pub fn in_contact(&self, body: usize) -> bool {
        self.surface_hits.get(body).is_some_and(|hit| hit.0 > 0.0) || self.self_pairs.iter().zip(&self.pair_impulse)
            .any(|(&(a, b, _), j)| (a == body || b == body) && j.len_sq() > 0.0)
    }

    /// Deepest overlap among the self-collision pairs right now (metres).
    pub fn self_penetration(&self) -> f32 {
        self.self_pairs.iter().map(|&(i, j, allow)| {
            let (a, b) = (&self.bodies[i], &self.bodies[j]);
            let (ca, cb) = closest_between_segments(a.world_point(a.cap_a), a.world_point(a.cap_b), b.world_point(b.cap_a), b.world_point(b.cap_b));
            a.radius + b.radius - (cb - ca).len() - allow
        }).fold(0.0, f32::max)
    }

    fn update_velocities(&mut self, h: f32) {
        for b in &mut self.bodies {
            if b.inv_mass == 0.0 {
                continue;
            }
            b.v = (b.x - b.x_prev) / h;
            let dq = b.q * b.q_prev.conj();
            let w = dq.xyz() * (2.0 / h);
            b.w = if dq.w < 0.0 { -w } else { w };
        }
    }

    fn velocity_pass(&mut self, h: f32) {
        // Contacts: dynamic friction, and no bouncing back out.
        for k in 0..self.contacts.len() {
            let c = self.contacts[k];
            let b = &mut self.bodies[c.body];
            let r = b.q.rotate(c.local);
            let v = b.v + b.w.cross(r);
            let vn = c.n.dot(v);
            let vt = v - c.n * vn;
            let vtl = vt.len();
            let mut dv = if vtl > 1e-9 { vt * (-(b.friction * c.dvn).min(vtl) / vtl) } else { V3::ZERO };
            if vn < 0.0 {
                dv += c.n * -vn;
            }
            let dl = dv.len();
            if dl < 1e-9 {
                continue;
            }
            let dir = dv / dl;
            let rn = r.cross(dir);
            let w = b.inv_mass + rn.dot(b.iiw(rn));
            if w <= 0.0 {
                continue;
            }
            let p = dir * (dl / w);
            b.v += p * b.inv_mass;
            let dw = b.iiw(r.cross(p));
            b.w += dw;
        }
        for k in 0..self.contacts.len() {
            let b = &mut self.bodies[self.contacts[k].body];
            b.w = b.w * (1.0 - b.rolling * h).max(0.0);
        }
        for b in &mut self.bodies {
            if b.inv_mass == 0.0 {
                continue;
            }
            b.v = b.v * (1.0 - b.lin_damping * h).max(0.0);
            b.w = b.w * (1.0 - b.ang_damping * h).max(0.0);
        }
    }

    /// Adds an instantaneous change of velocity at a world point (a shove, a hit).
    pub fn impulse(&mut self, body: usize, point: V3, impulse: V3) {
        let b = &mut self.bodies[body];
        if b.inv_mass == 0.0 {
            return;
        }
        b.v += impulse * b.inv_mass;
        let r = point - b.x;
        let dw = b.iiw(r.cross(impulse));
        b.w += dw;
    }

    /// FNV-1a over body positions, orientations and linear velocities, in body order.
    pub fn hash(&self) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        let mut mix = |v: f32| {
            for byte in v.to_bits().to_le_bytes() {
                h ^= byte as u32;
                h = h.wrapping_mul(0x0100_0193);
            }
        };
        for b in &self.bodies {
            for v in [b.x.x, b.x.y, b.x.z, b.q.x, b.q.y, b.q.z, b.q.w, b.v.x, b.v.y, b.v.z] {
                mix(v);
            }
        }
        h
    }
}

impl Default for Physics {
    fn default() -> Self {
        Physics::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DT, TICK_HZ};

    /// A flat or tilted plane through the origin, as two big triangles.
    struct Plane {
        tilt: f32,
    }
    impl StaticWorld for Plane {
        fn triangles(&self, _min: V3, _max: V3, out: &mut Vec<[V3; 3]>) {
            let r = Q::axis_angle(V3::Y, self.tilt);
            let s = 50.0;
            let (a, b, c, d) = (r.rotate(v3(-s, -s, 0.0)), r.rotate(v3(s, -s, 0.0)), r.rotate(v3(s, s, 0.0)), r.rotate(v3(-s, s, 0.0)));
            out.push([a, b, c]);
            out.push([a, c, d]);
        }
    }

    fn sim(p: &mut Physics, secs: f32, world: &dyn StaticWorld, mut each: impl FnMut(&Physics)) {
        for _ in 0..(secs * TICK_HZ as f32) as usize {
            p.step(DT, world);
            each(p);
        }
    }

    #[test]
    fn free_spin_keeps_angular_momentum() {
        let mut p = Physics::new();
        p.gravity = V3::ZERO;
        let (mut b, _) = Body::capsule(5.0, v3(-0.3, 0.0, 0.0), v3(0.3, 0.0, 0.0), 0.1);
        b.w = v3(0.3, 4.0, 1.0);
        p.bodies.push(b);
        let l0 = p.bodies[0].momentum().1;
        sim(&mut p, 5.0, &Empty, |_| {});
        let l1 = p.bodies[0].momentum().1;
        let err = (l1 - l0).len() / l0.len();
        assert!(err < 0.02, "angular momentum drifted {:.3}%", err * 100.0);
    }

    #[test]
    fn pendulum_period_matches_theory() {
        let mut p = Physics::new();
        p.bodies.push(Body::fixed(V3::ZERO));
        let (mut b, _) = Body::capsule(1.0, V3::ZERO, V3::ZERO, 0.05);
        let len = 1.0;
        let a0 = 0.1f32;
        b.x = v3(libm::sinf(a0) * len, 0.0, -libm::cosf(a0) * len);
        b.x_prev = b.x;
        p.bodies.push(b);
        p.joints.push(Joint::ball(0, 1, V3::ZERO, v3(-libm::sinf(a0) * len, 0.0, libm::cosf(a0) * len)));
        // Time between successive crossings of x = 0 going the same way.
        let mut crossings = Vec::new();
        let mut prev_x = p.bodies[1].x.x;
        let mut t = 0.0f32;
        sim(&mut p, 12.0, &Empty, |p| {
            t += DT;
            let x = p.bodies[1].x.x;
            if prev_x > 0.0 && x <= 0.0 {
                crossings.push(t - (x / (x - prev_x)) / TICK_HZ as f32);
            }
            prev_x = x;
        });
        let measured = (crossings[crossings.len() - 1] - crossings[0]) / (crossings.len() - 1) as f32;
        let i_pivot = 0.4 * 0.05 * 0.05 + len * len;
        let theory = core::f32::consts::TAU * libm::sqrtf(i_pivot / (9.81 * len));
        let err = (measured - theory).abs() / theory;
        assert!(err < 0.02, "period {measured:.4} s vs theory {theory:.4} s ({:.2}% off)", err * 100.0);
    }

    fn chain(n: usize, limit: Limit) -> Physics {
        let mut p = Physics::new();
        p.bodies.push(Body::fixed(V3::ZERO));
        for i in 0..n {
            let top = v3(0.3 * i as f32, 0.0, 0.0);
            let (b, _) = Body::capsule(2.0, top, top + v3(0.3, 0.0, 0.0), 0.05);
            p.bodies.push(b);
            let parent = i;
            let child = i + 1;
            let pa = if parent == 0 { V3::ZERO } else { v3(0.15, 0.0, 0.0) };
            let mut j = Joint::ball(parent, child, pa, v3(-0.15, 0.0, 0.0));
            j.limit = limit;
            p.joints.push(j);
        }
        p
    }

    #[test]
    fn hanging_chain_holds_together_within_limits() {
        let mut p = chain(5, Limit::Ball { cone: 0.6, twist_min: -0.2, twist_max: 0.2 });
        let mut worst_gap = 0f32;
        let mut settled_gap = 0f32;
        let mut worst_cone = 0f32;
        let mut t = 0.0f32;
        sim(&mut p, 4.0, &Empty, |p| {
            t += DT;
            for j in &p.joints {
                let (a, b) = (&p.bodies[j.a], &p.bodies[j.b]);
                let gap = (a.world_point(j.pa) - b.world_point(j.pb)).len();
                worst_gap = worst_gap.max(gap);
                if t > 3.0 { settled_gap = settled_gap.max(gap); }
                if j.a > 0 {
                    let (a0, a1) = (a.q.rotate(j.axis_a), b.q.rotate(j.axis_b));
                    worst_cone = worst_cone.max(libm::acosf(a0.dot(a1).clamp(-1.0, 1.0)));
                }
            }
        });
        assert!(settled_gap < 0.001 && worst_gap < 0.003, "joint gap: settled {settled_gap:.4} m, worst during the fall {worst_gap:.4} m");
        assert!(worst_cone < 0.6 + 0.05, "cone limit exceeded: {worst_cone:.3} rad");
    }

    #[test]
    fn driven_hinge_reaches_target_without_much_overshoot() {
        let mut p = Physics::new();
        p.gravity = V3::ZERO;
        p.bodies.push(Body::fixed(V3::ZERO));
        let (b, _) = Body::capsule(2.0, V3::ZERO, v3(0.4, 0.0, 0.0), 0.05);
        p.bodies.push(b);
        let mut j = Joint::ball(0, 1, V3::ZERO, v3(-0.2, 0.0, 0.0));
        j.axis_a = V3::Z;
        j.axis_b = V3::Z;
        j.perp_a = V3::X;
        j.perp_b = V3::X;
        j.limit = Limit::Hinge { min: -3.0, max: 3.0 };
        let target = 1.0f32;
        // A 2 kg, 0.4 m rod about one end: I = m L^2 / 3.
        j.set_drive(Q::axis_angle(V3::Z, target), 3.0, 1.0, 2.0 * 0.16 / 3.0);
        p.joints.push(j);
        let mut peak = 0f32;
        let angle = |p: &Physics| signed_angle(V3::Z, V3::X, p.bodies[1].q.rotate(V3::X));
        sim(&mut p, 3.0, &Empty, |p| peak = peak.max(angle(p)));
        let end = angle(&p);
        assert!((end - target).abs() < 0.03, "ended at {end:.3} rad, target {target}");
        assert!(peak < target + 0.15, "overshot to {peak:.3} rad");
    }

    #[test]
    fn ball_drive_damps_motion_around_its_target() {
        // Error on one axis and spin on a perpendicular one: must settle, not orbit.
        let mut p = Physics::new();
        p.gravity = V3::ZERO;
        p.bodies.push(Body::fixed(V3::ZERO));
        let (mut b, _) = Body::capsule(2.0, V3::ZERO, v3(0.4, 0.0, 0.0), 0.05);
        b.q = Q::axis_angle(V3::Z, 0.3);
        b.x = b.q.rotate(v3(0.2, 0.0, 0.0));
        b.x_prev = b.x;
        b.q_prev = b.q;
        b.w = v3(0.0, 3.0, 0.0);
        p.bodies.push(b);
        let mut j = Joint::ball(0, 1, V3::ZERO, v3(-0.2, 0.0, 0.0));
        j.set_drive(Q::ID, 3.0, 1.0, 2.0 * 0.16 / 3.0);
        p.joints.push(j);
        sim(&mut p, 1.5, &Empty, |_| {});
        let b = &p.bodies[1];
        let err = 2.0 * libm::acosf(b.q.w.abs().min(1.0));
        assert!(b.w.len() < 0.05 && err < 0.02, "still moving after 1.5 s: spin {:.3} rad/s, error {err:.3} rad", b.w.len());
    }

    #[test]
    fn soft_spring_damps_sideways_sway_under_gravity() {
        // A body hung on a soft positional spring, kicked sideways: the sway must die out.
        let mut p = Physics::new();
        p.bodies.push(Body::fixed(V3::ZERO));
        let (mut b, _) = Body::capsule(80.0, v3(0.0, 0.0, -0.2), v3(0.0, 0.0, 0.2), 0.15);
        b.v = v3(1.0, 0.0, 0.0);
        p.bodies.push(b);
        let mut j = Joint::ball(0, 1, V3::ZERO, V3::ZERO);
        let w = core::f32::consts::TAU * 2.0;
        j.pos_compliance = 1.0 / (80.0 * w * w);
        j.pos_damping = 2.0 * 1.0 / w;
        j.set_drive(Q::ID, 2.5, 1.0, 3.0);
        p.joints.push(j);
        sim(&mut p, 2.0, &Empty, |_| {});
        let v = p.bodies[1].v;
        assert!(v3(v.x, v.y, 0.0).len() < 0.02, "still swaying at {:.3} m/s after 2 s", v3(v.x, v.y, 0.0).len());
    }

    /// A held blade: a capsule on a stiff spring and drive behind a kinematic anchor.
    fn held_blade(p: &mut Physics, at: V3, max_force: f32) {
        p.gravity = V3::ZERO;
        p.bodies.push(Body::fixed(at));
        let (b, mid) = Body::capsule(1.2, at, at + v3(0.0, 0.0, 0.9), 0.025);
        p.bodies.push(b);
        let mut j = Joint::ball(0, 1, V3::ZERO, at - mid);
        let w = core::f32::consts::TAU * 8.0;
        j.pos_compliance = 1.0 / (1.2 * w * w);
        j.pos_damping = 2.0 * 1.0 / w;
        j.pos_max = max_force;
        j.set_drive(Q::ID, 8.0, 1.0, 0.33);
        p.joints.push(j);
    }

    #[test]
    fn a_moving_anchor_drags_its_body_with_little_lag() {
        let mut p = Physics::new();
        held_blade(&mut p, V3::ZERO, f32::INFINITY);
        p.bodies[0].v = v3(4.0, 0.0, 0.0);
        let mut lag = 0f32;
        sim(&mut p, 1.0, &Empty, |p| lag = p.bodies[0].x.x - p.bodies[1].x.x);
        // XPBD damping acts on relative velocity, so once up to speed the body trails a
        // constant-speed anchor by almost nothing. (An anchor teleported once per frame would
        // look 32 times too fast to the damping and drag the body far behind.)
        assert!((p.bodies[0].x.x - 4.0).abs() < 1e-3, "anchor ended at {:.4}", p.bodies[0].x.x);
        assert!(lag.abs() < 0.01, "lag {lag:.4} m");
        assert!((p.bodies[1].v.x - 4.0).abs() < 0.05, "body speed {:.3}", p.bodies[1].v.x);
    }

    #[test]
    fn a_capped_spring_pulls_no_harder_than_its_cap() {
        let mut p = Physics::new();
        held_blade(&mut p, V3::ZERO, 50.0);
        p.bodies[0].x = v3(1.0, 0.0, 0.0);
        p.step(DT, &Empty);
        // 50 N on 1.2 kg for 1/60 s: at most 0.69 m/s.
        let v = p.bodies[1].v.x;
        assert!(v > 0.3 && v < 0.7, "speed after one capped step {v:.3} m/s");
    }

    #[test]
    fn a_swung_blade_stops_on_a_body_and_reports_the_impulse() {
        // A blade swept sideways into a heavy free capsule: it must not pass through, the struck
        // body must gain the momentum reported, and a miss must report nothing.
        for (offset, should_hit) in [(0.0f32, true), (1.5, false)] {
            let mut p = Physics::new();
            held_blade(&mut p, v3(-0.6, 0.0, 0.0), 400.0);
            let (target, _) = Body::capsule(30.0, v3(0.0, offset - 0.3, 0.5), v3(0.0, offset + 0.3, 0.5), 0.12);
            p.bodies.push(target);
            p.self_pairs.push((1, 2, 0.0));
            p.bodies[0].v = v3(6.0, 0.0, 0.0);
            let (mut total, mut worst) = (V3::ZERO, 0f32);
            for _ in 0..12 {
                p.step(DT, &Empty);
                total += p.pair_impulse[0];
                worst = worst.max(p.self_penetration());
            }
            let gained = p.bodies[2].momentum().0;
            if should_hit {
                assert!(worst < 0.01, "blade sank {worst:.4} m into the body");
                assert!(total.x > 1.0, "reported impulse {:.3} N·s", total.x);
                assert!((gained - total).len() < 0.05 * total.len() + 0.05, "body gained {:?} N·s, reported {:?}", gained, total);
            } else {
                assert!(total.len() == 0.0 && gained.len() < 1e-6, "a miss reported {:.3} N·s", total.len());
            }
        }
    }

    #[test]
    fn capsules_in_a_self_pair_do_not_pass_through_each_other() {
        let mut p = Physics::new();
        p.gravity = V3::ZERO;
        let (mut a, _) = Body::capsule(5.0, v3(-0.5, 0.0, 0.0), v3(-0.1, 0.0, 0.0), 0.08);
        let (mut b, _) = Body::capsule(5.0, v3(0.1, -0.2, 0.0), v3(0.1, 0.2, 0.0), 0.08);
        a.v = v3(3.0, 0.0, 0.0);
        b.v = v3(-3.0, 0.0, 0.0);
        p.bodies.push(a);
        p.bodies.push(b);
        p.self_pairs.push((0, 1, 0.0));
        let mut worst = 0f32;
        sim(&mut p, 1.0, &Empty, |p| worst = worst.max(p.self_penetration()));
        assert!(worst < 0.005, "capsules overlapped by {worst:.4} m");
        assert!(p.bodies[0].v.x < 0.5, "didn't bounce apart: {:.3}", p.bodies[0].v.x);
    }

    #[test]
    fn segment_closest_points_are_right() {
        let (a, b) = closest_between_segments(v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.5, 1.0, -1.0), v3(0.5, 1.0, 1.0));
        assert!((a - v3(0.5, 0.0, 0.0)).len() < 1e-5 && (b - v3(0.5, 1.0, 0.0)).len() < 1e-5);
    }

    #[test]
    fn dropped_capsule_comes_to_rest_on_the_ground() {
        let mut p = Physics::new();
        let (mut b, _) = Body::capsule(10.0, v3(-0.3, 0.0, 1.0), v3(0.3, 0.0, 1.2), 0.1);
        b.w = v3(1.0, 2.0, 0.5);
        p.bodies.push(b);
        let world = Plane { tilt: 0.0 };
        sim(&mut p, 3.0, &world, |_| {});
        let b = &p.bodies[0];
        let lowest = b.world_point(b.cap_a).z.min(b.world_point(b.cap_b).z) - b.radius;
        assert!(b.v.len() < 0.02 && b.w.len() < 0.05, "still moving: v {:.3} w {:.3}", b.v.len(), b.w.len());
        assert!(lowest > -0.005, "sunk {lowest:.4} m into the ground");
    }

    #[test]
    fn friction_holds_on_a_gentle_slope_and_lets_go_on_a_steep_one() {
        let run = |tilt: f32| -> f32 {
            let mut p = Physics::new();
            // A flat-lying capsule on its side (like a log), so it can't roll down: axis along the slope's fall line is X; lay it along Y.
            let r = Q::axis_angle(V3::Y, tilt);
            let (mut b, _) = Body::capsule(10.0, r.rotate(v3(0.0, -0.3, 0.1)), r.rotate(v3(0.0, 0.3, 0.1)), 0.1);
            b.friction = 0.6;
            // Two capsules side by side would be needed to stop rolling; instead pin rotation by damping.
            b.ang_damping = 1000.0;
            p.bodies.push(b);
            let start = p.bodies[0].x;
            sim(&mut p, 2.0, &Plane { tilt }, |_| {});
            (p.bodies[0].x - start).len()
        };
        let gentle = run(0.25); // tan 0.25 = 0.26 < 0.6
        let steep = run(0.9); // tan 0.9 = 1.26 > 0.6
        assert!(gentle < 0.05, "slid {gentle:.3} m on a gentle slope");
        assert!(steep > 1.0, "only slid {steep:.3} m on a steep slope");
    }

    #[test]
    fn huge_impulse_stays_finite_and_runs_are_deterministic() {
        let run = || {
            let mut p = chain(6, Limit::Ball { cone: 0.8, twist_min: -0.3, twist_max: 0.3 });
            p.impulse(3, p.bodies[3].x, v3(0.0, 4000.0, 900.0));
            sim(&mut p, 3.0, &Plane { tilt: 0.0 }, |_| {});
            assert!(p.bodies.iter().all(|b| b.x.is_finite() && b.q.is_finite()), "NaN after a huge impulse");
            p.hash()
        };
        assert_eq!(run(), run());
    }
}

//! Mesh-level grip check used by --player. Work in the physical sword's local millimetres.
use crate::body::{Character, Prop};
use glam::{Mat4, Vec3};
use kiln_formats::UNIT_M;

#[derive(Clone, Copy)]
struct Face {
    p: [Vec3; 3],
    lo: Vec3,
    hi: Vec3,
}
impl Face {
    fn new(p: [Vec3; 3]) -> Self {
        Self {
            lo: p[0].min(p[1]).min(p[2]),
            hi: p[0].max(p[1]).max(p[2]),
            p,
        }
    }
    fn overlaps(&self, b: &Self) -> bool {
        self.lo.cmple(b.hi).all() && b.lo.cmple(self.hi).all()
    }
    fn ray(&self, o: Vec3, d: Vec3) -> Option<f32> {
        let [a, b, c] = self.p;
        let ab = b - a;
        let ac = c - a;
        let h = d.cross(ac);
        let det = ab.dot(h);
        if det.abs() < 1e-6 {
            return None;
        }
        let q = (o - a).cross(ab);
        let u = (o - a).dot(h) / det;
        let v = d.dot(q) / det;
        let t = ac.dot(q) / det;
        (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
    }
    fn distance(&self, p: Vec3) -> f32 {
        let [a, b, c] = self.p;
        let n = (b - a).cross(c - a);
        let n2 = n.length_squared();
        let edges = [(a, b), (b, c), (c, a)];
        if n2 > 1e-8
            && edges
                .iter()
                .all(|&(v, w)| (w - v).cross(p - v).dot(n) >= 0.0)
        {
            return n.dot(p - a).abs() / n2.sqrt();
        }
        edges
            .iter()
            .map(|&(v, w)| {
                let d = w - v;
                (v + d * ((p - v).dot(d) / d.length_squared().max(1e-8)).clamp(0.0, 1.0))
                    .distance(p)
            })
            .fold(f32::INFINITY, f32::min)
    }
}

fn sword_faces(prop: &Prop) -> Vec<Face> {
    let mm = UNIT_M * 1000.0;
    prop.parts.iter().flat_map(|(vertices, indices, ..)| {
        indices.chunks_exact(3).map(|t| Face::new([t[0], t[1], t[2]].map(|i| Vec3::from(vertices[i as usize].pos) * mm)))
    }).collect()
}

/// The pommel extends 168 mm behind the socket, and the guard extends to either side.
/// Test the drawn sword's triangles against chest plates in the sword mesh's own frame.
pub(super) struct SwordSurface {
    faces: Vec<Face>,
    lo: Vec3,
    hi: Vec3,
}

impl SwordSurface {
    pub(super) fn new(prop: &Prop) -> Self {
        let faces = sword_faces(prop);
        let lo = faces.iter().map(|f| f.lo).fold(Vec3::splat(f32::INFINITY), Vec3::min);
        let hi = faces.iter().map(|f| f.hi).fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max);
        Self { faces, lo, hi }
    }

    pub(super) fn crosses(&self, plate: [Vec3; 3]) -> bool {
        let plate = Face::new(plate);
        if !self.lo.cmple(plate.hi).all() || !plate.lo.cmple(self.hi).all() { return false; }
        let crosses = |a: &Face, b: &Face| {
            (0..3).any(|i| b.ray(a.p[i], a.p[(i + 1) % 3] - a.p[i]).is_some_and(|t| t < 1.0))
        };
        self.faces.iter().any(|s| s.overlaps(&plate) && (crosses(s, &plate) || crosses(&plate, s)))
    }
}

// Independent casts distinguish a point inside a closed surface from a finger above it.
// Partial digit shells are open where they join the palm; require agreement on every ray.
fn inside_depth(p: Vec3, shell: &[Face]) -> f32 {
    for ray in [
        Vec3::new(0.94, 0.19, 0.27),
        Vec3::new(-0.31, 0.87, 0.39),
        Vec3::new(-0.23, -0.27, -0.89),
    ] {
        let mut hits: Vec<_> = shell.iter().filter_map(|t| t.ray(p, ray)).collect();
        hits.sort_by(f32::total_cmp);
        hits.dedup_by(|x, y| (*x - *y).abs() < 0.005);
        if hits.len() % 2 == 0 {
            return 0.0;
        }
    }
    shell
        .iter()
        .map(|t| t.distance(p))
        .fold(f32::INFINITY, f32::min)
}

/// Both directions matter: a strap can pass through the middle of a long hilt triangle.
/// Sample the interior of the intersection as well as the original triangle vertices.
fn overlap(source: &[Face], target: &[Face]) -> f32 {
    let mut worst = 0.0f32;
    let lo = target
        .iter()
        .map(|t| t.lo)
        .fold(Vec3::splat(f32::INFINITY), Vec3::min);
    let hi = target
        .iter()
        .map(|t| t.hi)
        .fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max);
    for a in source {
        if !a.lo.cmple(hi).all() || !lo.cmple(a.hi).all() {
            continue;
        }
        let mut sum = Vec3::ZERO;
        let mut count = 0;
        for b in target.iter().filter(|b| a.overlaps(b)) {
            for (from, to) in [(a, b), (b, a)] {
                for i in 0..3 {
                    let origin = from.p[i];
                    let d = from.p[(i + 1) % 3] - origin;
                    if let Some(t) = to.ray(origin, d).filter(|&t| t <= 1.0) {
                        sum += origin + d * t;
                        count += 1;
                    }
                }
            }
        }
        for p in a.p {
            if p.cmpge(lo).all() && p.cmple(hi).all() {
                worst = worst.max(inside_depth(p, target));
            }
        }
        if count > 0 {
            worst = worst.max(inside_depth(sum / count as f32, target));
        }
    }
    worst
}

/// Upper bound on the gap: sampled surface vertices must approach the other actual triangles.
fn separation(pads: &[Face], target: &[Face]) -> f32 {
    pads.iter()
        .flat_map(|p| p.p)
        .flat_map(|p| target.iter().map(move |t| t.distance(p)))
        .fold(f32::INFINITY, f32::min)
}

// The fingertip pads can all touch while the palm hangs open. Across the middle
// of the wrapped handle, measure the radial gap to the actual palm triangles.
fn palm_clearance(palm: &[Face], wrap: &[Face]) -> f32 {
    [-48.0, -30.0, -12.0].into_iter().map(|y| {
        let origin = Vec3::Y * y;
        (0..60).filter_map(|i| {
            let (s, c) = (i as f32 * std::f32::consts::TAU / 60.0).sin_cos();
            let ray = Vec3::new(c, 0.0, s);
            let nearest = |faces: &[Face]| faces.iter().filter_map(|f| f.ray(origin, ray)).min_by(f32::total_cmp);
            Some(nearest(palm)? - nearest(wrap)?)
        }).fold(f32::INFINITY, f32::min)
    }).fold(0.0, f32::max)
}

pub(super) fn inspect(
    ch: &Character,
    kit: [&str; 2],
    pose: &[Mat4],
    weapon: usize,
    prop: &Prop,
    label: &str,
) -> bool {
    let mm = UNIT_M * 1000.0;
    let sword = sword_faces(prop);
    let inv = pose[weapon].inverse();
    let mut armor = Vec::new();
    let mut palm = Vec::new();
    let mut pads: [Vec<Face>; 5] = std::array::from_fn(|_| Vec::new());
    let mut digits: [Vec<Face>; 5] = std::array::from_fn(|_| Vec::new());
    for (i, p) in ch
        .parts
        .iter()
        .enumerate()
        .filter(|(_, p)| kit.iter().any(|k| p.name.starts_with(k)))
    {
        let names: Vec<_> = p
            .weights
            .iter()
            .zip(&p.bone_slots)
            .map(|(w, s)| {
                let k = (0..4).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap();
                &ch.skel.names[p.slot_bone[s[k] as usize]]
            })
            .collect();
        let xyz: Vec<_> = ch
            .skin(i, pose)
            .iter()
            .map(|v| inv.transform_point3(Vec3::from(v.pos)) * mm)
            .collect();
        for t in p.indices.chunks_exact(3) {
            let ids = [t[0] as usize, t[1] as usize, t[2] as usize];
            if !ids.iter().any(|&k| {
                ["NPC R Hand", "NPC R Finger", "NPC R Forearm"]
                    .iter()
                    .any(|prefix| names[k].starts_with(prefix))
            }) {
                continue;
            }
            let face = Face::new(ids.map(|k| xyz[k]));
            armor.push(face);
            if ids.iter().all(|&k| names[k].starts_with("NPC R Hand")) { palm.push(face); }
            let digit = ids.map(|k| {
                names[k]
                    .strip_prefix("NPC R Finger")
                    .and_then(|n| n.chars().next()?.to_digit(10))
            });
            if let [Some(a), Some(b), Some(c)] = digit {
                if a == b && b == c && a < 5 {
                    digits[a as usize].push(face);
                    if ids.iter().all(|&i| {
                        names[i]
                            .strip_prefix("NPC R Finger")
                            .and_then(|n| n.as_bytes().get(1))
                            .is_some_and(|j| *j >= b'1')
                    }) {
                        pads[a as usize].push(face);
                    }
                }
            }
        }
    }
    let sword_depth = overlap(&armor, &sword);
    let mut finger_depth = 0.0f32;
    for i in 0..5 {
        for j in i + 1..5 {
            finger_depth = finger_depth
                .max(overlap(&digits[i], &digits[j]))
                .max(overlap(&digits[j], &digits[i]));
        }
    }
    let nodes: Option<Vec<_>> = (0..5)
        .map(|d| {
            (0..3)
                .map(|link| {
                    ch.skel
                        .find(&format!("NPC R Finger{d}{link} [RF{d}{link}]"))
                        .map(|i| inv.transform_point3(pose[i].w_axis.truncate()) * mm)
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect();
    let ordered = nodes.is_some_and(|j| {
        // All three links progress around the wrap. The thumb crosses in opposition
        // above the middle finger and the four sets of knuckles keep their axial order.
        let turn = |a: Vec3, b: Vec3| (a.x * b.z - a.z * b.x).atan2(a.x * b.x + a.z * b.z);
        j.iter().enumerate().all(|(d, v)| {
            v.windows(2).all(|q| {
                if d == 0 {
                    turn(q[0], q[1]) > 0.10
                } else {
                    turn(q[0], q[1]) < -0.15
                }
            })
        }) && j[1..]
            .windows(2)
            .all(|p| (0..3).all(|k| p[0][k].y > p[1][k].y + 4.0))
            && j[0][2].y > j[2][2].y
    });
    let wrap: Vec<_> = sword
        .iter()
        .filter(|p| p.lo.y > -125. && p.hi.y < 38.)
        .copied()
        .collect();
    let thumb_gap = separation(&pads[0], &digits[1]).min(separation(&digits[1], &pads[0]));
    let finger_gap = (1..5)
        .map(|d| separation(&pads[d], &wrap))
        .fold(0.0_f32, f32::max);
    let palm_gap = palm_clearance(&palm, &wrap);
    let ok = palm_gap <= 4.0 && thumb_gap <= 3.0
        && finger_gap <= 3.0
        && ordered
        && digits.iter().all(|d| !d.is_empty())
        && sword_depth <= 2.0
        && finger_depth <= 2.0;
    println!("{} {label} posed glove and sleeve against full sword: {sword_depth:.2} mm maximum intrusion, separate digits {finger_depth:.2} mm, max pad/wrap gap {finger_gap:.2} mm, palm/wrap gap {palm_gap:.2} mm, thumb/index {thumb_gap:.2} mm, ordered curl {ordered}",if ok {"PASS"} else {"FAIL"});
    ok
}

impl super::PlayerBody {
    /// Count visible upper-arm plate and any cuirass surface clipping the eye.
    /// Return coverage across the screen and the central half-width/half-height target area.
    pub(crate) fn armor_coverage(&self, pose: &[Mat4], yaw: f32, pitch: f32) -> (f32, f32) {
        use crate::gpu::Camera;
        const W: usize = 32;
        const H: usize = 20;
        const NEAR: f32 = 0.03;
        const FAR: f32 = 0.60;
        let feet = Vec3::ZERO;
        let eye = super::first_eye(feet + Vec3::Y * crate::EYE, yaw, pitch);
        let lens = self.clear_collar(eye, yaw, pose, feet, yaw);
        let camera = Camera { pos: lens, yaw, pitch, fov_y: 70.0_f32.to_radians() };
        let model = camera.view() * crate::char_model(feet, yaw);
        let sy = (0.5 * camera.fov_y).tan();
        let sx = sy * W as f32 / H as f32;
        let mut upper_arm = vec![false; self.ch.skel.names.len()];
        for (i, &parent) in self.ch.skel.parent.iter().enumerate() {
            let upper = self.arms.iter().any(|arm| i == arm.root);
            let forearm = self.arms.iter().any(|arm| i == arm.mid);
            upper_arm[i] = upper || (!forearm && parent.is_some_and(|p| upper_arm[p]));
        }
        // Keep the closest drawn surface per ray. A glove in front of the shoulder
        // occupies its proper pixels and cannot be mistaken for a pauldron.
        let mut nearest = [[(FAR, false); W]; H];
        for (i, part) in self.ch.parts.iter().enumerate().filter(|(i, _)| self.first_visible[*i]) {
            let cuirass = part.name.starts_with(self.kit[0]);
            let vertices: Vec<_> = self.ch.skin(i, pose).iter().map(|v| model.transform_point3(Vec3::from(v.pos))).collect();
            let upper_weight: Vec<f32> = part.weights.iter().zip(&part.bone_slots).map(|(weights, slots)| {
                weights.iter().zip(slots).filter_map(|(&w, &slot)| {
                    part.slot_bone.get(slot as usize).filter(|&&bone| upper_arm[bone]).map(|_| w)
                }).sum()
            }).collect();
            for face in part.indices.chunks_exact(3) {
                let ids = [face[0] as usize, face[1] as usize, face[2] as usize];
                let tri = Face::new(ids.map(|j| vertices[j]));
                if tri.lo.z > -NEAR || tri.hi.z < -FAR { continue; }
                let proximal = cuirass && ids.iter().map(|&j| upper_weight[j]).sum::<f32>() > 1.5;
                let (mut x0, mut y0, mut x1, mut y1) = (0, 0, W, H);
                if tri.hi.z < -NEAR {
                    // A triangle entirely in front of the near plane can only hit rays
                    // inside its projected bounds. Straddlers use the whole grid.
                    let projected = tri.p.map(|v| glam::Vec2::new(
                        0.5 * W as f32 * (1.0 - v.x / (v.z * sx)),
                        0.5 * H as f32 * (1.0 + v.y / (v.z * sy)),
                    ));
                    let lo = projected[0].min(projected[1]).min(projected[2]).floor();
                    let hi = projected[0].max(projected[1]).max(projected[2]).ceil();
                    (x0, y0, x1, y1) = (lo.x as usize, lo.y as usize, (hi.x as usize).min(W), (hi.y as usize).min(H));
                }
                for y in y0..y1 {
                    for x in x0..x1 {
                        let ray = Vec3::new((2.0 * (x as f32 + 0.5) / W as f32 - 1.0) * sx,
                            (1.0 - 2.0 * (y as f32 + 0.5) / H as f32) * sy, -1.0);
                        let pixel = &mut nearest[y][x];
                        if let Some(z) = tri.ray(Vec3::ZERO, ray).filter(|&z| z >= NEAR && z < pixel.0) {
                            *pixel = (z, proximal || (cuirass && z < 0.10));
                        }
                    }
                }
            }
        }
        let screen = nearest.iter().flatten().filter(|hit| hit.1).count();
        let center = nearest[H/4..3*H/4].iter().flat_map(|row| &row[W/4..3*W/4]).filter(|hit| hit.1).count();
        (screen as f32 / (W*H) as f32, center as f32 / (W*H/4) as f32)
    }
}

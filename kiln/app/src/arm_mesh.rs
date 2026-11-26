//! Round the leather and plate contours between authored finger vertices at arm's length.
//! Work in bind space once at load. Original vertices, seams and crease edges stay put.
use crate::{
    body::{Skeleton, SkinPart},
    world::Vertex,
};
use glam::{Mat4, Vec3};
use kiln_formats::UNIT_M;
use std::collections::BTreeMap;

type Edge = (u32, u32);
fn key(a: u32, b: u32) -> Edge {
    (a.min(b), a.max(b))
}

struct Adjacency {
    face: Vec3,
    count: usize,
    smooth: bool,
}

/// Prefer the original bone palette. A face crossing separate pieces of plate, a
/// pivot between finger links, or a UV/normal island boundary keeps its stock edge.
pub(super) fn round_fingers(p: &mut SkinPart, names: &[String]) {
    let finger: Vec<_> = p
        .weights
        .iter()
        .zip(&p.bone_slots)
        .map(|(w, s)| {
            let k = (0..4).max_by(|a, b| w[*a].total_cmp(&w[*b])).unwrap();
            let slot = s[k];
            (w[k] >= 0.55 && names[p.slot_bone[slot as usize]].contains("Finger")).then_some(slot)
        })
        .collect();
    let mut edges = BTreeMap::<Edge, Adjacency>::new();
    for tri in p.indices.chunks_exact(3) {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| Vec3::from(p.base[i as usize].pos));
        let face = (b - a).cross(c - a).normalize_or_zero();
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            if finger[a as usize].is_none() || finger[a as usize] != finger[b as usize] {
                continue;
            }
            let adj = edges.entry(key(a, b)).or_insert(Adjacency {
                face,
                count: 0,
                smooth: true,
            });
            adj.count += 1;
            adj.smooth &= adj.face.dot(face) > 0.72;
        }
    }
    let mut splits = BTreeMap::new();
    for ((a, b), adj) in edges {
        if adj.count != 2 || !adj.smooth {
            continue;
        }
        if let Some(i) = curved_midpoint(p, a as usize, b as usize, adj.face) {
            splits.insert((a, b), i);
        }
    }
    let original = std::mem::take(&mut p.indices);
    p.indices.reserve(original.len() + splits.len() * 6);
    for tri in original.chunks_exact(3) {
        let edges = [0, 1, 2].map(|i| splits.get(&key(tri[i], tri[(i + 1) % 3])).copied());
        let count = edges.iter().flatten().count();
        match count {
            0 => p.indices.extend_from_slice(tri),
            3 => {
                let [ab, bc, ca] = edges.map(Option::unwrap);
                p.indices
                    .extend([tri[0], ab, ca, ab, tri[1], bc, ca, bc, tri[2], ab, bc, ca]);
            }
            _ => {
                // Rotate once so AB is the unique split edge (one) or unsplit edge (two).
                let i = edges
                    .iter()
                    .position(|e| e.is_some() == (count == 1))
                    .unwrap();
                let [a, b, c] = [tri[i], tri[(i + 1) % 3], tri[(i + 2) % 3]];
                if let Some(ab) = edges[i] {
                    p.indices.extend([a, ab, c, ab, b, c]);
                } else {
                    let bc = edges[(i + 1) % 3].unwrap();
                    let ca = edges[(i + 2) % 3].unwrap();
                    p.indices.extend([a, b, bc, a, bc, ca, ca, bc, c]);
                }
            }
        }
    }
}

fn curved_midpoint(p: &mut SkinPart, a: usize, b: usize, face: Vec3) -> Option<u32> {
    let [u, v] = [p.base[a], p.base[b]];
    let [na, nb] = [u.normal, v.normal].map(|n| Vec3::from(n).normalize_or_zero());
    if na.dot(nb) < 0.35 || na.dot(face) < 0.5 || nb.dot(face) < 0.5 {
        return None;
    }
    let [pa, pb] = [u.pos, v.pos].map(Vec3::from);
    let chord = pb - pa;
    // The midpoint of a circular arc lies above its chord. The endpoint tangent
    // planes give the second-order estimate; limit to 1.8 mm on this 1:1 armor.
    let lift = ((nb * nb.dot(chord) - na * na.dot(chord)) * 0.125)
        .clamp_length_max((0.0018 / UNIT_M).min(0.12 * chord.length()));
    if lift.length_squared() < (0.00025 / UNIT_M).powi(2) {
        return None;
    }
    let n = (na + nb).try_normalize()?;
    let tangent = if p.bind_tangents.is_empty() {
        None
    } else {
        let (x, y) = (p.bind_tangents[a], p.bind_tangents[b]);
        if x.w != y.w {
            return None;
        }
        let sum = x.truncate() + y.truncate();
        Some((sum - n * n.dot(sum)).try_normalize()?.extend(x.w))
    };
    let (mut slots, mut weights) = ([0u8; 4], [0.0f32; 4]);
    for i in [a, b] {
        for (&s, &w) in p.bone_slots[i].iter().zip(&p.weights[i]) {
            if w <= 0.0 {
                continue;
            }
            let at = (0..4)
                .find(|&k| weights[k] > 0.0 && slots[k] == s)
                .or_else(|| weights.iter().position(|&v| v == 0.0))?;
            slots[at] = s;
            weights[at] += 0.5 * w;
        }
    }
    let index = p.base.len() as u32;
    p.base.push(Vertex {
        pos: ((pa + pb) * 0.5 + lift).into(),
        normal: n.into(),
        uv: std::array::from_fn(|k| (u.uv[k] + v.uv[k]) * 0.5),
        color: std::array::from_fn(|k| (u.color[k] as u16 + v.color[k] as u16).div_ceil(2) as u8),
    });
    p.bone_slots.push(slots);
    p.weights.push(weights);
    if let Some(t) = tangent {
        p.bind_tangents.push(t);
    }
    Some(index)
}

/// Shape a right-handed grip in each finger's own flexion plane. The thumb opposes
/// the index. The other fingers bend from knuckle to tip in order around the wrap.
pub(super) fn fit_grip(skel: &Skeleton, local: &mut [Mat4], weapon: usize, blades: bool) {
    // MCP/PIP/DIP flexion about each link's local X, then MCP opposition and splay
    // (Y and Z). Degrees, calibrated on the fitted gauntlet and installed hilt.
    const BLADES: [[f32; 5]; 5] = [
        [-24.9, 21.1, 55.2, 17.9, -37.8],
        [30.8, 33.4, 22.0, -16.7, 3.5],
        [26.3, 49.8, 11.4, 0.0, -2.2],
        [26.2, 36.2, 22.4, 13.5, -13.0],
        [19.2, 16.0, 35.8, 14.5, -9.4],
    ];
    const IRON: [[f32; 5]; 5] = [
        [-24.9, 21.1, 48.9, 16.4, -43.8],
        [28.4, 32.8, 25.6, -14.3, 3.5],
        [17.3, 51.9, 17.7, -4.5, 0.8],
        [27.7, 33.8, 29.9, 10.5, -13.0],
        [17.7, 16.0, 34.9, 9.1, -9.4],
    ];
    // The rigid hand bone leaves the palm flat in its open-hand bind shape. Seat the
    // wrap deeper in the glove and carry the five knuckle pivots with it: the pads
    // keep their fitted curl while the hand-weighted leather meets the handle.
    let fitted_socket = Mat4::from_translation(Vec3::new(0.037194, -0.010073, 0.002000) / UNIT_M)
        * skel.bind_local[weapon] * Mat4::from_rotation_x(-8.0_f32.to_radians());
    // Tip the pommel into the palm more than the guard. A parallel shift pinches the
    // thumb web at the guard while leaving space under the little finger.
    let (depth, tilt) = if blades { (0.0042, 3.9_f32) } else { (0.0032, 3.1_f32) };
    let seated = fitted_socket * Mat4::from_translation(Vec3::NEG_Z * (depth / UNIT_M))
        * Mat4::from_rotation_x(tilt.to_radians());
    let seat = seated * fitted_socket.inverse();
    local[weapon] = seated;
    let fingers = if blades { &BLADES } else { &IRON };
    for (d, a) in fingers.iter().enumerate() {
        for link in 0..3 {
            if let Some(i) = skel.find(&format!("NPC R Finger{d}{link} [RF{d}{link}]")) {
                let spread = if link == 0 {
                    Mat4::from_rotation_z(a[4].to_radians())
                        * Mat4::from_rotation_y(a[3].to_radians())
                } else {
                    Mat4::IDENTITY
                };
                local[i] =
                    skel.bind_local[i] * spread * Mat4::from_rotation_x(a[link].to_radians());
                if link == 0 { local[i] = seat * local[i]; }
            }
        }
    }
}

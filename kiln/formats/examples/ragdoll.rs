//! Prints a skeleton's ragdoll and checks it: pivots meet at bind, capsules lie along bones.
//! cargo run -p kiln-formats --example ragdoll -- "<Data>" "meshes\...\skeleton.nif"
use kiln_formats::{bsa::Archives, nif, UNIT_M};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let arch = Archives::open_data_dir(std::path::Path::new(&a[1])).unwrap();
    let bytes = arch.read(&a[2]).unwrap().expect("not found");
    let bones = nif::skeleton(&bytes).unwrap();
    let rag = nif::ragdoll(&bytes).unwrap();
    let mut world: Vec<nif::Xf> = Vec::new();
    for b in &bones {
        let w = match b.parent { Some(p) => world[p].then(&b.local), None => b.local };
        world.push(w);
    }
    // Hypothesis under test: Havok units are metres, bone frames are game units, so a body-space
    // point p maps to game units as bone_world(p / UNIT_M).
    let hk = 1.0 / UNIT_M;
    let to_world = |bi: usize, p: [f32; 3]| -> [f32; 3] {
        let w = &world[rag.bodies[bi].bone];
        let r = w.apply([p[0] * hk, p[1] * hk, p[2] * hk]);
        [r[0] * UNIT_M, r[1] * UNIT_M, r[2] * UNIT_M]
    };
    for (i, b) in rag.bodies.iter().enumerate() {
        let (pa, pb) = (to_world(i, b.a), to_world(i, b.b));
        let bw = world[b.bone].t;
        println!(
            "body {i:2} {:<26} mass {:5.1} r {:.3} capsule ({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2}) bone ({:.2},{:.2},{:.2}) T {:?} R {:?} joints {}",
            bones[b.bone].name, b.mass, b.radius, pa[0], pa[1], pa[2], pb[0], pb[1], pb[2], bw[0] * UNIT_M, bw[1] * UNIT_M, bw[2] * UNIT_M, b.translation, b.rotation, b.constraints.len()
        );
    }
    let mut worst = 0f32;
    for c in &rag.constraints {
        let (pa, pb, kind, lim) = match &c.joint {
            nif::RagJoint::Ragdoll { pivot_a, pivot_b, cone_max, twist_min, twist_max, plane_min, plane_max, .. } => (*pivot_a, *pivot_b, "ragdoll", format!("cone {cone_max:.2} plane {plane_min:.2}..{plane_max:.2} twist {twist_min:.2}..{twist_max:.2}")),
            nif::RagJoint::Hinge { pivot_a, pivot_b, min, max, .. } => (*pivot_a, *pivot_b, "hinge", format!("{min:.2}..{max:.2}")),
        };
        let (wa, wb) = (to_world(c.a, pa), to_world(c.b, pb));
        let gap = ((wa[0] - wb[0]).powi(2) + (wa[1] - wb[1]).powi(2) + (wa[2] - wb[2]).powi(2)).sqrt();
        worst = worst.max(gap);
        println!("{kind:7} {} -> {}: pivots {gap:.3} m apart at ({:.2},{:.2},{:.2}); limits {lim}", bones[rag.bodies[c.a].bone].name, bones[rag.bodies[c.b].bone].name, wa[0], wa[1], wa[2]);
    }
    println!("{} bodies, {} joints; worst pivot gap at bind {worst:.4} m", rag.bodies.len(), rag.constraints.len());
}

//! Prints a skeleton's bones with world positions, and checks height and left/right symmetry.
use kiln_formats::{bsa::Archives, nif, UNIT_M};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let arch = Archives::open_data_dir(std::path::Path::new(&a[1])).unwrap();
    let bones = nif::skeleton(&arch.read(&a[2]).unwrap().expect("not found")).unwrap();
    let mut world = Vec::with_capacity(bones.len());
    for b in &bones {
        let w = match b.parent { Some(p) => { let pw: &nif::Xf = &world[p]; pw.then(&b.local) } None => b.local };
        world.push(w);
    }
    for (i, b) in bones.iter().enumerate() {
        let p = world[i].t;
        println!("{i:3} {:<28} parent {:>3}  at ({:6.3}, {:6.3}, {:6.3}) m", b.name, b.parent.map(|p| p as i32).unwrap_or(-1), p[0] * UNIT_M, p[1] * UNIT_M, p[2] * UNIT_M);
    }
    let find = |n: &str| bones.iter().position(|b| b.name == n);
    if let (Some(h), Some(f)) = (find("NPC Head [Head]"), find("NPC L Foot [Lft ]")) {
        println!("head to foot: {:.2} m", (world[h].t[2] - world[f].t[2]) * UNIT_M);
    }
    let mut worst = 0f32;
    for (i, b) in bones.iter().enumerate() {
        if b.name.contains(" L ") {
            if let Some(j) = find(&b.name.replace(" L ", " R ").replace("[L", "[R").replace("Lft", "Rt").replace("[LUp", "[RUp")) {
                let (l, r) = (world[i].t, world[j].t);
                worst = worst.max((l[0] + r[0]).abs()).max((l[1] - r[1]).abs()).max((l[2] - r[2]).abs());
            }
        }
    }
    println!("worst left/right mismatch: {:.3} m", worst * UNIT_M);
}

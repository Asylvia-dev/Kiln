//! Lists Tamriel references whose model path contains every given word, in a cell rectangle:
//!   refs <Data> X0 Y0 X1 Y1 word word...
//! Prints form ID, base type, model, game position, rotation in degrees and scale, plus the
//! render-space X/Z in metres that Kiln's checks use. Read-only.
use kiln_formats::esm::{Index, Plugin, Reference};
use kiln_formats::UNIT_M;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::path::Path::new(&a[1]);
    let n = |i: usize| a[i].parse::<i32>().expect("cell coordinate");
    let (x0, y0, x1, y1) = (n(2), n(3), n(4), n(5));
    let words: Vec<String> = a[6..].iter().map(|w| w.to_ascii_lowercase()).collect();
    let plugin = Plugin::open(&data.join("Skyrim.esm")).unwrap();
    let ix = Index::build(&plugin).unwrap();
    let world = ix.world_by_edid["Tamriel"];
    let mut refs: Vec<Reference> = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            if let Some(g) = ix.cells.get(&(world, x, y)).and_then(|c| c.children) {
                refs.extend(Index::references(&plugin, g).unwrap());
            }
        }
    }
    if let Some(&g) = ix.persistent.get(&world) {
        for r in Index::references(&plugin, g).unwrap() {
            let (cx, cy) = ((r.pos[0] / 4096.0).floor() as i32, (r.pos[1] / 4096.0).floor() as i32);
            if cx >= x0 && cx <= x1 && cy >= y0 && cy <= y1 { refs.push(r); }
        }
    }
    refs.sort_by_key(|r| r.form);
    refs.dedup_by_key(|r| r.form);
    let mut shown = 0;
    for r in &refs {
        let model = ix.models.get(&r.base).map(|m| m.to_ascii_lowercase()).unwrap_or_default();
        let tag = ix.base_tag.get(&r.base).map(|t| String::from_utf8_lossy(t).into_owned()).unwrap_or_default();
        let hay = format!("{model} {tag}").to_ascii_lowercase();
        if !words.iter().all(|w| hay.contains(w.as_str())) { continue; }
        let cell = ((r.pos[0] / 4096.0).floor() as i32, (r.pos[1] / 4096.0).floor() as i32);
        println!("{:06X} {tag} {model} cell {cell:?} game ({:.1}, {:.1}, {:.1}) rot ({:.1}, {:.1}, {:.1}) scale {:.3} flags {:08x} parent {:06X} | X/Z ({:.3}, {:.3}) m, up {:.3} m",
            r.form, r.pos[0], r.pos[1], r.pos[2], r.rot[0].to_degrees(), r.rot[1].to_degrees(), r.rot[2].to_degrees(), r.scale, r.flags, r.enable_parent,
            r.pos[0] * UNIT_M, -r.pos[1] * UNIT_M, r.pos[2] * UNIT_M);
        shown += 1;
    }
    println!("({shown} of {} references)", refs.len());
}

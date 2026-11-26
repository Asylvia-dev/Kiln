//! Prints what a mesh contains: block types, shapes, skipped shapes.
//! cargo run -p kiln-formats --example nifinfo -- "<Skyrim>/Data" meshes\path\to.nif
use kiln_formats::{bsa::Archives, nif};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let arch = Archives::open_data_dir(std::path::Path::new(&a[1])).unwrap();
    let bytes = arch.read(&a[2]).unwrap().expect("not in archives");
    let m = nif::parse(&bytes).unwrap();
    let mut bt: Vec<_> = m.block_types.iter().collect();
    bt.sort();
    println!("blocks: {bt:?}");
    println!("skipped: {:?}", m.skipped);
    for s in &m.shapes {
        let lo = s.positions.iter().fold([f32::MAX; 3], |m, p| std::array::from_fn(|k| m[k].min(p[k])));
        let hi = s.positions.iter().fold([f32::MIN; 3], |m, p| std::array::from_fn(|k| m[k].max(p[k])));
        println!("shape {:?}: {} verts, {} tris, tex {:?}, alpha {:?}, bounds {lo:.0?}..{hi:.0?}", s.name, s.positions.len(), s.indices.len() / 3, s.diffuse, s.alpha_test);
    }
}

//! Prints the water heights of cells around a point.
use kiln_formats::esm;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = esm::Plugin::open(&std::path::Path::new(&a[1]).join("Skyrim.esm")).unwrap();
    let ix = esm::Index::build(&p).unwrap();
    let w = ix.world_by_edid["Tamriel"];
    println!("world default water {:?}", ix.world_water.get(&w));
    for y in -12..=-10 { for x in 4..=6 { let c = ix.cells[&(w, x, y)]; println!("({x},{y}) xclw {:?} has_water {}", c.water, c.has_water); } }
}

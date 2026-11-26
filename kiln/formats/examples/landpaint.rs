//! Maps where a painted land texture lies in a rectangle of Tamriel cells:
//!   landpaint <Data> X0 Y0 X1 Y1            list the land textures painted there
//!   landpaint <Data> X0 Y0 X1 Y1 word...    print a map of vertices whose matching layers reach 50%
//! Each map character is one LAND vertex (1.83 m). North is up. Read-only.
use kiln_formats::esm::{Index, Land, Plugin};
use std::collections::{BTreeMap, HashMap};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::path::Path::new(&a[1]);
    let n = |i: usize| a[i].parse::<i32>().expect("cell coordinate");
    let (x0, y0, x1, y1) = (n(2), n(3), n(4), n(5));
    let words: Vec<String> = a[6..].iter().map(|w| w.to_ascii_lowercase()).collect();
    let plugin = Plugin::open(&data.join("Skyrim.esm")).unwrap();
    let ix = Index::build(&plugin).unwrap();
    let world = ix.world_by_edid["Tamriel"];
    let name = |ltex: u32| ix.ltex_txst.get(&ltex).and_then(|t| ix.txst_diffuse.get(t)).cloned().unwrap_or_else(|| format!("ltex {ltex:06X}")).to_ascii_lowercase();
    let mut lands: HashMap<(i32, i32), Land> = HashMap::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            if let Some(g) = ix.cells.get(&(world, x, y)).and_then(|c| c.children) {
                if let Some(l) = Index::land(&plugin, g).unwrap() { lands.insert((x, y), l); }
            }
        }
    }
    if words.is_empty() {
        let mut uses: BTreeMap<String, (usize, f32)> = BTreeMap::new();
        for land in lands.values() {
            for &b in &land.base_tex { let e = uses.entry(name(b)).or_default(); e.0 += 1; e.1 += 289.0; }
            for l in &land.layers { let e = uses.entry(name(l.ltex)).or_default(); e.0 += 1; e.1 += l.opacity.iter().sum::<f32>(); }
        }
        for (k, (count, weight)) in uses { println!("{k}: {count} quadrant uses, painted weight {weight:.0}"); }
        return;
    }
    let matches = |ltex: u32| { let s = name(ltex); words.iter().any(|w| s.contains(w.as_str())) };
    // Road weight at one vertex of one quadrant: alpha-over of the layers in order, base included.
    let weight = |land: &Land, q: usize, v: usize| -> f32 {
        let mut w = if matches(land.base_tex[q]) { 1.0 } else { 0.0 };
        let mut layers: Vec<_> = land.layers.iter().filter(|l| l.quadrant as usize == q).collect();
        layers.sort_by_key(|l| l.layer);
        for l in layers {
            let o = l.opacity[v];
            w = w * (1.0 - o) + if matches(l.ltex) { o } else { 0.0 };
        }
        w
    };
    let cols = (x1 - x0 + 1) * 32;
    let rows = (y1 - y0 + 1) * 32;
    for gy in (0..rows).rev() {
        let mut line = String::new();
        for gx in 0..cols {
            let (cx, cy) = (x0 + gx / 32, y0 + gy / 32);
            let (i, j) = ((gx % 32) as usize, (gy % 32) as usize);
            let c = lands.get(&(cx, cy)).map_or(' ', |land| {
                let q = (i / 16).min(1) + 2 * (j / 16).min(1);
                let v = (j - 16 * (j / 16)) * 17 + (i - 16 * (i / 16));
                if weight(land, q, v) >= 0.5 { '#' } else { '.' }
            });
            line.push(c);
        }
        if gy % 32 == 31 { println!("-- row y={} (Z {:.1} m at its north edge), columns start at cell x={x0}", y0 + gy / 32, -((y0 + gy / 32 + 1) as f32) * 58.52); }
        println!("{line}");
    }
}

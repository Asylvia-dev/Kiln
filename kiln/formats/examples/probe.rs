//! Format checks against the user's own install. Prints PASS/FAIL lines; exits 1 on any FAIL.
//! cargo run -p kiln-formats --example probe --release -- "<Skyrim>/Data" [cellX cellY]

use kiln_formats::{bsa::Archives, dds, esm, nif};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let data = PathBuf::from(args.get(1).cloned().or_else(|| std::env::var("SKYRIM_DATA").ok()).expect("pass the Skyrim Data folder"));
    let mut fails = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        if !ok { fails += 1; }
    };

    // 1. Archives.
    let t = Instant::now();
    let arch = Archives::open_data_dir(&data).expect("open archives");
    for b in &arch.list {
        check(b.len() == b.declared_files as usize, format!("{}: {} names / {} declared (v{})", b.path.file_name().unwrap().to_string_lossy(), b.len(), b.declared_files, b.version));
    }
    println!("     archives opened in {:?}", t.elapsed());
    let mesh0 = arch.list.iter().find(|b| b.path.to_string_lossy().contains("Meshes0")).expect("Meshes0");
    let mut sample_nifs: Vec<&String> = mesh0.names().filter(|n| n.ends_with(".nif")).collect();
    sample_nifs.sort();
    let (mut ok_n, mut bad_n) = (0, 0);
    for n in sample_nifs.iter().take(400) {
        match mesh0.read(n) {
            Ok(Some(b)) => match nif::parse(&b) { Ok(_) => ok_n += 1, Err(_) => bad_n += 1 },
            _ => bad_n += 1,
        }
    }
    check(bad_n == 0, format!("400 meshes from Meshes0 read and parsed: {ok_n} ok, {bad_n} failed"));
    let tex = arch.list.iter().find(|b| b.path.to_string_lossy().contains("Textures1")).expect("Textures1");
    let mut sample_dds: Vec<&String> = tex.names().filter(|n| n.ends_with(".dds")).collect();
    sample_dds.sort();
    let mut fmts: BTreeMap<String, usize> = BTreeMap::new();
    let mut dds_bad = 0;
    for n in sample_dds.iter().take(200) {
        match tex.read(n).ok().flatten().as_deref().and_then(dds::parse) {
            Some(d) => *fmts.entry(format!("{:?}", d.format)).or_default() += 1,
            None => dds_bad += 1,
        }
    }
    check(dds_bad == 0, format!("200 textures parsed ({dds_bad} failed): {fmts:?}"));

    // 2. Plugin walk.
    let t = Instant::now();
    let skyrim = esm::Plugin::open(&data.join("Skyrim.esm")).expect("Skyrim.esm");
    let ix = esm::Index::build(&skyrim);
    check(ix.is_ok(), format!("Skyrim.esm walked to EOF with consistent sizes ({:?})", t.elapsed()));
    let ix = ix.unwrap();
    println!("     {} records, {} groups, {} models, {} exterior cells, {} land textures", ix.records, ix.groups, ix.models.len(), ix.cells.len(), ix.ltex_txst.len());
    let tamriel = *ix.world_by_edid.get("Tamriel").expect("Tamriel");
    println!("     Tamriel = {tamriel:08X}; persistent group: {:?}", ix.persistent.get(&tamriel));
    let rw = ix.location_by_edid.get("RiverwoodLocation").copied().unwrap_or(0);
    let mut rw_cells: Vec<(i32, i32)> = ix.cells.iter().filter(|((w, _, _), c)| *w == tamriel && c.location == rw).map(|((_, x, y), _)| (*x, *y)).collect();
    rw_cells.sort();
    check(!rw_cells.is_empty(), format!("RiverwoodLocation {rw:08X} cells: {rw_cells:?}"));
    let (cx, cy) = if args.len() >= 4 { (args[2].parse().unwrap(), args[3].parse().unwrap()) } else {
        let n = rw_cells.len().max(1) as i32;
        (rw_cells.iter().map(|c| c.0).sum::<i32>() / n, rw_cells.iter().map(|c| c.1).sum::<i32>() / n)
    };
    println!("     centre cell ({cx}, {cy})");

    // 3. Terrain seams.
    let land = |x: i32, y: i32| ix.cells.get(&(tamriel, x, y)).and_then(|c| c.children).and_then(|g| esm::Index::land(&skyrim, g).ok().flatten());
    let (mut seams, mut worst) = (0, 0f32);
    for dy in -2..=2 {
        for dx in -2..2 {
            if let (Some(a), Some(b)) = (land(cx + dx, cy + dy), land(cx + dx + 1, cy + dy)) {
                for r in 0..33 { worst = worst.max((a.heights[r * 33 + 32] - b.heights[r * 33]).abs()); }
                seams += 1;
            }
            if let (Some(a), Some(b)) = (land(cx + dx, cy + dy), land(cx + dx, cy + dy + 1)) {
                for col in 0..33 { worst = worst.max((a.heights[32 * 33 + col] - b.heights[col]).abs()); }
                seams += 1;
            }
        }
    }
    check(seams > 10 && worst < 0.01, format!("{seams} terrain seams around ({cx},{cy}) match; worst gap {worst} units"));

    // 4. References and their meshes around the centre.
    let mut refs = Vec::new();
    for dy in -1..=1 {
        for dx in -1..=1 {
            if let Some(g) = ix.cells.get(&(tamriel, cx + dx, cy + dy)).and_then(|c| c.children) {
                refs.extend(esm::Index::references(&skyrim, g).expect("refs"));
            }
        }
    }
    let disabled = refs.iter().filter(|r| r.flags & esm::REC_DISABLED != 0).count();
    let with_parent = refs.iter().filter(|r| r.enable_parent != 0).count();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut models: Vec<String> = Vec::new();
    for r in &refs {
        let k = ix.base_tag.get(&r.base).map(|t| String::from_utf8_lossy(t).to_string()).unwrap_or_else(|| "(no model)".into());
        *kinds.entry(k).or_default() += 1;
        if let Some(m) = ix.models.get(&r.base) { models.push(m.clone()); }
    }
    models.sort();
    models.dedup();
    println!("     {} refs in 3x3 cells ({disabled} initially disabled, {with_parent} with enable parents): {kinds:?}", refs.len());
    let mut hist: HashMap<String, usize> = HashMap::new();
    let mut skipped: HashMap<&str, usize> = HashMap::new();
    let (mut missing, mut failed, mut shapes, mut mism) = (0, 0, 0, 0);
    let mut textures: Vec<String> = Vec::new();
    let mut normal_maps: Vec<String> = Vec::new();
    // Tangent frames against UV gradients: (sum T.dU, sum B.dV, triangles).
    let mut frame = (0f64, 0f64, 0usize);
    for m in &models {
        let path = format!("meshes\\{m}");
        match arch.read(&path) {
            Ok(Some(b)) => match nif::parse(&b) {
                Ok(mesh) => {
                    for (k, v) in mesh.block_types { *hist.entry(k).or_default() += v; }
                    for (k, v) in mesh.skipped { *skipped.entry(k).or_default() += v; }
                    mism += mesh.size_mismatches.len();
                    shapes += mesh.shapes.len();
                    textures.extend(mesh.shapes.iter().filter_map(|s| s.diffuse.clone()));
                    normal_maps.extend(mesh.shapes.iter().filter_map(|s| s.normal_map.clone()));
                    for sh in mesh.shapes.iter().filter(|s| !s.tangents.is_empty()) {
                        let (dt, db, n) = tangent_alignment(sh);
                        frame.0 += dt;
                        frame.1 += db;
                        frame.2 += n;
                    }
                }
                Err(e) => { failed += 1; println!("     parse fail {path}: {e}"); }
            },
            _ => missing += 1,
        }
    }
    check(failed == 0 && mism == 0, format!("{} unique meshes: {shapes} shapes, {failed} failed, {missing} not in archives, {mism} stride mismatches", models.len()));
    println!("     skipped shapes: {skipped:?}");
    let mut h: Vec<_> = hist.into_iter().collect();
    h.sort_by(|a, b| b.1.cmp(&a.1));
    println!("     block types: {:?}", &h[..h.len().min(25)]);
    textures.sort();
    textures.dedup();
    let missing_list: Vec<&String> = textures.iter().filter(|t| !arch.contains(&kiln_formats::texture_path(t))).collect();
    let tex_missing = missing_list.len();
    if tex_missing > 0 { println!("     missing: {:?}", &missing_list[..tex_missing.min(5)]); }
    check(tex_missing == 0, format!("{} diffuse textures referenced, {tex_missing} not found", textures.len()));
    if let Some(t) = textures.first() { println!("     e.g. texture path as stored: {t}"); }
    normal_maps.sort();
    normal_maps.dedup();
    let nm_missing = normal_maps.iter().filter(|t| !arch.contains(&kiln_formats::texture_path(t))).count();
    check(nm_missing == 0, format!("{} normal maps referenced, {nm_missing} not found", normal_maps.len()));
    let (tu, bv) = (frame.0 / frame.2.max(1) as f64, frame.1 / frame.2.max(1) as f64);
    check(frame.2 > 1000 && tu > 0.8 && bv > 0.8, format!("tangent frames follow the UVs over {} triangles: mean T.dU {tu:.3}, B.dV {bv:.3}", frame.2));

    // 5. Terrain layers: well-formed, and every land texture resolves to files in the archives.
    let (mut layers, mut most, mut bad, mut ltex) = (0, 0, 0, std::collections::HashSet::new());
    for dy in -1..=1 {
        for dx in -1..=1 {
            let Some(l) = land(cx + dx, cy + dy) else { continue };
            for q in 0..4u8 {
                most = most.max(l.layers.iter().filter(|a| a.quadrant == q).count());
            }
            layers += l.layers.len();
            bad += l.layers.iter().filter(|a| a.quadrant > 3 || a.opacity.iter().any(|o| !(0.0..=1.0).contains(o))).count();
            ltex.extend(l.base_tex.iter().copied().filter(|&t| t != 0));
            ltex.extend(l.layers.iter().map(|a| a.ltex).filter(|&t| t != 0)); // 0: the default land texture
        }
    }
    let unresolved = ltex.iter().filter(|t| {
        let txst = ix.ltex_txst.get(t);
        let ok = |p: Option<&String>| p.is_some_and(|p| arch.contains(&kiln_formats::texture_path(p)));
        !(ok(txst.and_then(|x| ix.txst_diffuse.get(x))) && ok(txst.and_then(|x| ix.txst_normal.get(x))))
    }).count();
    check(layers > 0 && bad == 0 && most <= 8 && unresolved == 0, format!("{layers} terrain layers in 3x3 cells (at most {most} per quadrant, {bad} malformed); {} land textures, {unresolved} without diffuse and normal map", ltex.len()));

    // 6. Distant land: every tree LOD list parses to its last byte, and the object LOD around the centre reads.
    let types = arch.read(r"meshes\terrain\tamriel\trees\tamriel.lst").ok().flatten().and_then(|b| kiln_formats::lod::tree_types(&b).ok()).unwrap_or_default();
    let btt: Vec<String> = arch.list.iter().flat_map(|b| b.names()).filter(|n| n.starts_with(r"meshes\terrain\tamriel\trees\") && n.ends_with(".btt")).cloned().collect();
    let (mut trees, mut bad_btt, mut unknown) = (0, 0, 0);
    for p in &btt {
        match arch.read(p).ok().flatten().map(|b| kiln_formats::lod::tree_refs(&b)) {
            Some(Ok(refs)) => {
                unknown += refs.iter().filter(|r| !types.iter().any(|t| t.index == r.kind)).count();
                trees += refs.len();
            }
            _ => bad_btt += 1,
        }
    }
    check(!types.is_empty() && !btt.is_empty() && bad_btt == 0 && unknown == 0, format!("{} tree LOD types; {} tree lists hold {trees} trees ({bad_btt} unreadable, {unknown} of unknown type)", types.len(), btt.len()));
    let (bx, by) = (cx.div_euclid(4) * 4, cy.div_euclid(4) * 4);
    let bto = format!(r"meshes\terrain\tamriel\objects\tamriel.4.{bx}.{by}.bto");
    let lod_shapes = arch.read(&bto).ok().flatten().and_then(|b| nif::parse(&b).ok()).map(|m| m.shapes.len()).unwrap_or(0);
    check(lod_shapes > 0, format!("{bto}: {lod_shapes} object LOD shapes"));

    println!("{}", if fails == 0 { "ALL PASS" } else { "SOME FAILED" });
    std::process::exit(if fails == 0 { 0 } else { 1 });
}

/// Per triangle, the stored tangent against the UV +U gradient and the bitangent against +V.
fn tangent_alignment(s: &nif::Shape) -> (f64, f64, usize) {
    let sub = |x: [f32; 3], y: [f32; 3]| [x[0] - y[0], x[1] - y[1], x[2] - y[2]];
    let dot = |x: [f32; 3], y: [f32; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
    let norm = |x: [f32; 3]| {
        let l = dot(x, x).sqrt().max(1e-12);
        [x[0] / l, x[1] / l, x[2] / l]
    };
    let (mut dt, mut db, mut n) = (0f64, 0f64, 0);
    for t in s.indices.chunks_exact(3) {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let (e1, e2) = (sub(s.positions[b], s.positions[a]), sub(s.positions[c], s.positions[a]));
        let (d1, d2) = ([s.uvs[b][0] - s.uvs[a][0], s.uvs[b][1] - s.uvs[a][1]], [s.uvs[c][0] - s.uvs[a][0], s.uvs[c][1] - s.uvs[a][1]]);
        let det = d1[0] * d2[1] - d2[0] * d1[1];
        if det.abs() < 1e-8 {
            continue;
        }
        let du = norm([0, 1, 2].map(|k| (e1[k] * d2[1] - e2[k] * d1[1]) / det));
        let dv = norm([0, 1, 2].map(|k| (e2[k] * d1[0] - e1[k] * d2[0]) / det));
        dt += dot(norm(s.tangents[a]), du) as f64;
        db += dot(norm(s.bitangents[a]), dv) as f64;
        n += 1;
    }
    (dt, db, n)
}

//! matkit: the Rust half of Kiln's material pipeline (the image work is in `matkit.py`).
//!
//!   matkit survey  <Data> <cx> <cy> <radius>    textures the area uses, as JSON on stdout
//!   matkit extract <Data> <out_dir> <path>...  copies textures out of the archives
//!   matkit ddsinfo <file>...                    reads DDS files with the engine's own parser
//!
//! Reads the user's own install. Anything written is a derived copy that stays on their PC.

use kiln_formats::{bsa::Archives, dds, esm, nif, norm_path, texture_path, UNIT_M};
use std::collections::HashMap;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = match a.get(1).map(|s| s.as_str()) {
        Some("survey") if a.len() == 6 => survey(Path::new(&a[2]), a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap()),
        Some("extract") if a.len() >= 4 => extract(Path::new(&a[2]), Path::new(&a[3]), &a[4..]),
        Some("ddsinfo") => ddsinfo(&a[2..]),
        _ => {
            eprintln!("usage: matkit survey <Data> <cx> <cy> <radius> | matkit extract <Data> <out_dir> <path>...");
            std::process::exit(2);
        }
    };
    if let Err(e) = r {
        eprintln!("matkit: {e}");
        std::process::exit(1);
    }
}

type R = Result<(), Box<dyn std::error::Error>>;

fn extract(data: &Path, out: &Path, paths: &[String]) -> R {
    let arch = Archives::open_data_dir(data)?;
    for p in paths {
        let key = texture_path(p);
        match arch.read(&key)? {
            Some(b) => {
                let dst = out.join(key.replace('\\', "/"));
                std::fs::create_dir_all(dst.parent().unwrap())?;
                std::fs::write(&dst, &b)?;
                println!("{}", dst.display());
            }
            None => eprintln!("missing {key}"),
        }
    }
    Ok(())
}

/// One line per file: format, size and mip count as Kiln's renderer will see them, or "unreadable".
fn ddsinfo(files: &[String]) -> R {
    for f in files {
        let b = std::fs::read(f)?;
        match dds::parse(&b) {
            Some(d) => {
                // Every level must hold exactly the bytes its size needs, or the GPU upload breaks.
                let (mut w, mut h, mut ok) = (d.width, d.height, true);
                for l in &d.levels {
                    ok &= l.len() == d.format.level_size(w, h);
                    w = (w / 2).max(1);
                    h = (h / 2).max(1);
                }
                println!("{f}	{:?}	{}	{}	{}	{}", d.format, d.width, d.height, d.levels.len(), if ok { "ok" } else { "bad-levels" });
            }
            None => println!("{f}	unreadable"),
        }
    }
    Ok(())
}

/// Per texture: where it's used and how many metres one UV unit spans there.
#[derive(Default)]
struct Use {
    kind: &'static str,
    refs: usize,
    area_m2: f64,
    /// (metres per UV unit, world area) samples, one per shape use, for an area-weighted median.
    m_per_uv: Vec<(f64, f64)>,
    normal: Option<String>,
    alpha_test: bool,
    alpha_blend: bool,
    skinned: bool,
    /// UVs leave 0..1 by more than a little: the texture tiles on this surface.
    tiles: bool,
    /// Terrain: a render-space point (metres) where this texture covers the ground most fully,
    /// with its coverage there, for camera placement in A/B shots.
    spot: Option<(f64, [f32; 3])>,
}

fn survey(data: &Path, cx: i32, cy: i32, radius: i32) -> R {
    let arch = Archives::open_data_dir(data)?;
    let plugin = esm::Plugin::open(&data.join("Skyrim.esm"))?;
    let ix = esm::Index::build(&plugin)?;
    let world = *ix.world_by_edid.get("Tamriel").ok_or("no Tamriel worldspace")?;

    let mut refs = Vec::new();
    for y in cy - radius..=cy + radius {
        for x in cx - radius..=cx + radius {
            if let Some(g) = ix.cells.get(&(world, x, y)).and_then(|c| c.children) {
                refs.extend(esm::Index::references(&plugin, g)?);
            }
        }
    }
    let cell = 4096.0f32;
    let (x0, x1) = ((cx - radius) as f32 * cell, (cx + radius + 1) as f32 * cell);
    let (y0, y1) = ((cy - radius) as f32 * cell, (cy + radius + 1) as f32 * cell);
    if let Some(&g) = ix.persistent.get(&world) {
        refs.extend(esm::Index::references(&plugin, g)?.into_iter().filter(|r| r.pos[0] >= x0 && r.pos[0] < x1 && r.pos[1] >= y0 && r.pos[1] < y1));
    }

    let mut uses: HashMap<String, Use> = HashMap::new();
    let mut meshes: HashMap<String, Option<nif::Mesh>> = HashMap::new();
    for r in refs.iter().filter(|r| r.flags & esm::REC_DISABLED == 0) {
        let Some(model) = ix.models.get(&r.base) else { continue };
        let lm = model.to_ascii_lowercase();
        if lm.contains("marker") || lm.starts_with("effects\\") || lm.contains("\\fx") { continue; }
        let path = format!("meshes\\{}", norm_path(model));
        let mesh = meshes.entry(path.clone()).or_insert_with(|| arch.read(&path).ok().flatten().and_then(|b| nif::parse(&b).ok()));
        let Some(mesh) = mesh else { continue };
        let s2 = (r.scale as f64 * UNIT_M as f64).powi(2);
        for s in &mesh.shapes {
            let Some(d) = s.diffuse.as_deref() else { continue };
            let (mut wa, mut ua) = (0.0f64, 0.0f64);
            let mut tiles = false;
            let su = s.mat.uv_scale;
            for t in s.indices.chunks_exact(3) {
                let p = |i: u32| s.positions[i as usize].map(|v| v as f64);
                let uv = |i: u32| { let u = s.uvs.get(i as usize).copied().unwrap_or([0.0; 2]); [u[0] as f64 * su[0] as f64, u[1] as f64 * su[1] as f64] };
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let cr = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                wa += 0.5 * (cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]).sqrt() * s2;
                let (ta, tb, tc) = (uv(t[0]), uv(t[1]), uv(t[2]));
                ua += 0.5 * ((tb[0] - ta[0]) * (tc[1] - ta[1]) - (tc[0] - ta[0]) * (tb[1] - ta[1])).abs();
                tiles |= [ta, tb, tc].iter().any(|u| u[0] < -0.05 || u[0] > 1.05 || u[1] < -0.05 || u[1] > 1.05);
            }
            let u = uses.entry(texture_path(d)).or_default();
            u.kind = "mesh";
            u.refs += 1;
            u.area_m2 += wa;
            if ua > 1e-9 && wa > 1e-9 { u.m_per_uv.push(((wa / ua).sqrt(), wa)); }
            if u.normal.is_none() { u.normal = s.normal_map.as_deref().map(texture_path); }
            u.alpha_test |= s.alpha_test.is_some();
            u.alpha_blend |= s.alpha_blend;
            u.skinned |= s.skin.is_some();
            u.tiles |= tiles;
        }
    }

    // Terrain: one base texture per quadrant plus blended layers. Kiln's terrain UVs are its own
    // (metres), so record area only; the renderer tiles scans by their real size.
    let quad_m2 = (2048.0 * UNIT_M as f64).powi(2);
    // Spots prefer dry ground near the village spawn (Kiln's default --spawn), so A/B cameras see land.
    let centre = [328.0f32, 665.0f32];
    let world_water = ix.world_water.get(&world).copied();
    for y in cy - radius..=cy + radius {
        for x in cx - radius..=cx + radius {
            let Some(land) = ix.cells.get(&(world, x, y)).and_then(|c| c.children).and_then(|g| esm::Index::land(&plugin, g).ok().flatten()) else { continue };
            let tex = |f: u32| -> Option<(String, Option<String>)> {
                if f == 0 { return Some(("textures\\landscape\\dirt02.dds".into(), Some("textures\\landscape\\dirt02_n.dds".into()))); }
                let t = ix.ltex_txst.get(&f)?;
                Some((texture_path(ix.txst_diffuse.get(t)?), ix.txst_normal.get(t).map(|n| texture_path(n))))
            };
            let water_m = ix.cells.get(&(world, x, y)).and_then(|c| c.water.or(if c.has_water { world_water } else { None })).map(|h| h * UNIT_M).unwrap_or(f32::MIN);
            let at = |q: usize, i: usize, j: usize| -> [f32; 3] {
                let (gi, gj) = ((q % 2) * 16 + i, (q / 2) * 16 + j);
                let gx = x as f32 * 4096.0 + gi as f32 * 128.0;
                let gy = y as f32 * 4096.0 + gj as f32 * 128.0;
                [gx * UNIT_M, land.heights[gj.min(32) * 33 + gi.min(32)] * UNIT_M, -gy * UNIT_M]
            };
            let mut add = |f: u32, share: f64, spot: (f64, [f32; 3])| {
                if let Some((d, n)) = tex(f) {
                    let u = uses.entry(d).or_default();
                    u.kind = "terrain";
                    u.refs += 1;
                    u.area_m2 += quad_m2 * share;
                    u.tiles = true;
                    if u.normal.is_none() { u.normal = n; }
                    // Full coverage first; among equals, nearest the area's centre (inside the loaded cells).
                let score = |sp: &(f64, [f32; 3])| sp.0 - 1e-5 * (((sp.1[0] - centre[0]).powi(2) + (sp.1[2] - centre[1]).powi(2)) as f64).sqrt() - if sp.1[1] < water_m + 0.5 { 1.0 } else { 0.0 };
                if u.spot.map_or(true, |s| score(&spot) > score(&s)) { u.spot = Some(spot); }
                }
            };
            for q in 0..4 {
                // The base shows where no layer covers it: score it by how bare the quadrant centre is.
                let covered: f32 = land.layers.iter().filter(|l| l.quadrant as usize == q).map(|l| l.opacity.get(8 * 17 + 8).copied().unwrap_or(0.0)).sum();
                add(land.base_tex[q], 1.0, ((1.0 - covered.min(1.0)) as f64 * 0.9, at(q, 8, 8)));
            }
            for l in &land.layers {
                let (k, o) = l.opacity.iter().enumerate().fold((0, 0.0f32), |b, (k, &o)| if o > b.1 { (k, o) } else { b });
                let spot = (o as f64, at(l.quadrant as usize, k % 17, k / 17));
                let share = l.opacity.iter().map(|&o| o as f64).sum::<f64>() / 289.0;
                add(l.ltex, share, spot);
            }
        }
    }

    let mut list: Vec<(String, Use)> = uses.into_iter().collect();
    list.sort_by(|a, b| b.1.area_m2.partial_cmp(&a.1.area_m2).unwrap());
    println!("[");
    let n = list.len();
    for (i, (path, u)) in list.iter_mut().enumerate() {
        let (w, h, fmt, bytes) = match arch.read(path).ok().flatten() {
            Some(b) => match dds::parse(&b) { Some(d) => (d.width, d.height, format!("{:?}", d.format), b.len()), None => (0, 0, "unreadable".into(), b.len()) },
            None => (0, 0, "missing".into(), 0),
        };
        u.m_per_uv.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let total: f64 = u.m_per_uv.iter().map(|s| s.1).sum();
        let mut acc = 0.0;
        let med = u.m_per_uv.iter().find(|s| { acc += s.1; acc >= total / 2.0 }).map(|s| s.0);
        // Paths are ASCII in practice, but a few carry stray control bytes: escape them.
        let js = |s: &str| {
            let mut o = String::from("\"");
            for c in s.replace('\\', "/").chars() {
                match c {
                    '"' => o.push_str("\\\""),
                    c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c => o.push(c),
                }
            }
            o + "\""
        };
        println!(
            "  {{\"path\": {}, \"kind\": \"{}\", \"refs\": {}, \"area_m2\": {:.1}, \"m_per_uv\": {}, \"normal\": {}, \"w\": {w}, \"h\": {h}, \"format\": \"{fmt}\", \"bytes\": {bytes}, \"alpha_test\": {}, \"alpha_blend\": {}, \"skinned\": {}, \"tiles\": {}, \"spot\": {}}}{}",
            js(path), u.kind, u.refs, u.area_m2,
            med.map(|m| format!("{m:.3}")).unwrap_or("null".into()),
            u.normal.as_deref().map(js).unwrap_or("null".into()),
            u.alpha_test, u.alpha_blend, u.skinned, u.tiles,
            u.spot.map(|(c, p)| format!("[{:.1}, {:.1}, {:.1}, {c:.2}]", p[0], p[1], p[2])).unwrap_or("null".into()),
            if i + 1 < n { "," } else { "" }
        );
    }
    println!("]");
    eprintln!("{} textures, {} meshes, {} refs", list.len(), meshes.len(), refs.len());
    Ok(())
}

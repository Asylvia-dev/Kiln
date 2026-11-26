//! Read the gates, child cells and raw landscape behind Whiterun's walls.
use kiln_formats::esm::{Index, Land, Plugin};
use std::{collections::BTreeMap, env, error::Error, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let data = PathBuf::from(env::args_os().nth(1).ok_or("pass the Skyrim Data directory")?);
    let p = Plugin::open(&data.join("Skyrim.esm"))?;
    let ix = Index::build(&p)?;
    let world = ix.world_by_edid["WhiterunWorld"];
    let parent = ix.world_parent[&world];
    assert_eq!(parent, ix.world_by_edid["Tamriel"]);
    println!("WhiterunWorld {world:08X}, parent {parent:08X}, parent flags {:04X}, world flags {:02X}, parent default water {}",
        ix.world_parent_flags[&world], ix.world_flags[&world], ix.world_water[&parent]);

    let outside = Index::references(&p, ix.persistent[&parent])?;
    let inside = Index::references(&p, ix.persistent[&world])?;
    let gate = outside.iter().find(|r| r.form == 0x1b1f1).ok_or("Tamriel gate missing")?;
    let entry = gate.teleport.ok_or("no inbound XTEL")?;
    let reverse = inside.iter().find(|r| r.form == entry.door).ok_or("no destination gate")?;
    let exit = reverse.teleport.filter(|link| link.door == gate.form).ok_or("no return XTEL")?;
    println!("Gate {:08X} at {:?} -> {:08X} at {:?}, XTEL in {:?}, XTEL out {:?}",
        gate.form, gate.pos, reverse.form, reverse.pos, entry, exit);

    let mut heights = BTreeMap::new();
    let mut local = Vec::new();
    let mut temporary = 0;
    let mut water = Vec::new();
    for (&(w, x, y), cell) in &ix.cells {
        if w != world { continue; }
        if let Some(height) = cell.water { water.push(((x, y), height)); }
        let own_land = if let Some(group) = cell.children {
            temporary += Index::references(&p, group)?.len();
            Index::land(&p, group)?
        } else { None };
        let grid = if let Some(land) = own_land {
            local.push((x, y));
            land
        } else {
            let group = ix.cells.get(&(parent, x, y)).and_then(|c| c.children)
                .ok_or_else(|| format!("no parent CELL at {x},{y}"))?;
            Index::land(&p, group)?.ok_or_else(|| format!("no parent LAND at {x},{y}"))?
        };
        heights.insert((x, y), grid);
    }
    local.sort_unstable();
    water.sort_by_key(|&(cell, _)| cell);
    println!("{} spatial cells + the persistent cell, {} temporary and {} persistent references",
        heights.len(), temporary, inside.len());
    println!("{} local LAND grids at {local:?}, cell water levels {water:?}", local.len());

    // Raw source discrepancy is distinct from the playable loader's boundary policy.
    let mut edges = 0;
    let mut unequal = 0;
    let mut peak = 0.0f32;
    for (&(x, y), a) in &heights {
        for (next, east) in [((x + 1, y), true), ((x, y + 1), false)] {
            let Some(b) = heights.get(&next) else { continue };
            let delta = edge_delta(a, b, east);
            edges += 1;
            unequal += usize::from(delta > 0.);
            peak = peak.max(delta);
        }
    }
    println!("{edges} raw shared LAND edges, {unequal} unequal, max difference {peak} game units");
    Ok(())
}

fn edge_delta(a: &Land, b: &Land, east: bool) -> f32 {
    (0..33).map(|k| {
        let (i, j) = if east { (k * 33 + 32, k * 33) } else { (32 * 33 + k, k) };
        (a.heights[i] - b.heights[j]).abs()
    }).fold(0., f32::max)
}

//! Read the active Skyrim SE profile and reproduce the installed official-record survey.
use kiln_formats::bin::latin1;
use kiln_formats::esm::{subrecords, REC_DELETED};
use kiln_formats::loadorder::{FormId, History, LoadOrder, Version};
use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::path::PathBuf;
use std::time::Instant;

#[path = "loadorder_probe/parity.rs"]
mod parity;

const GAME: &str = "Skyrim.esm";
const UPDATE: &str = "Update.esm";
const DAWN: &str = "Dawnguard.esm";
const CURIOS: &str = "ccBGSSSE037-Curios.esl";
const TEMPER: u32 = 0x0010_e0fb;
const TAMRIEL: u32 = 0x0000_003c;
const DIMHOLLOW: u32 = 0x0000_8ff1;
const LAMP_BASE: u32 = 0x0003_e62f;

// The parity module also uses this spelling for its borrowed query arguments.
type MergedIndex<'a> = kiln_formats::esm::MergedIndex;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn field<'a>(v: &'a Version<'_>, tag: &[u8; 4]) -> Result<&'a [u8]> {
    subrecords(&v.data)
        .into_iter()
        .find(|(t, _)| t == tag)
        .map(|(_, b)| b)
        .ok_or_else(|| format!("{} {:08X} lacks {}", latin1(&v.header.tag), v.form.global, latin1(tag)).into())
}

fn number(v: &Version<'_>, tag: &[u8; 4]) -> Result<u32> {
    Ok(u32::from_le_bytes(field(v, tag)?.try_into()?))
}

fn winner<'a, 'p>(set: &'a HashMap<u32, History<'p>>, id: u32, tag: &[u8; 4]) -> Result<&'a Version<'p>> {
    let v = set
        .get(&id)
        .and_then(History::winner)
        .ok_or_else(|| format!("missing winner for {id:08X}"))?;
    if v.header.tag != *tag || v.header.flags & REC_DELETED != 0 {
        return Err(format!("expected live {} {id:08X}, got {:?}", latin1(tag), v.header).into());
    }
    Ok(v)
}

fn print_order(order: &LoadOrder) {
    for (i, p) in order.plugins().iter().enumerate() {
        let h = &p.header;
        println!(
            "{i:2}  {:6} {:30} TES4={:08X} HEDR={:.2} master={} light={}  MAST [{}]",
            p.prefix,
            h.name,
            h.flags,
            h.version,
            h.is_master(),
            h.is_light(),
            h.masters.join(", ")
        );
    }
}

fn survey(order: &LoadOrder, merged: &MergedIndex) -> Result<()> {
    let lamp = order.form(DAWN, 0x014e70)?;
    let soap = order.form(CURIOS, 0x81e)?;
    // The installed Dragonborn CELL has the identical raw header ID as Dawnguard's lamp.
    let other = order.form("Dragonborn.esm", lamp.local)?;
    let set = order.histories(&[
        TEMPER,
        lamp.global,
        LAMP_BASE,
        DIMHOLLOW,
        TAMRIEL,
        soap.global,
        other.global,
    ])?;
    let temper = winner(&set, TEMPER, b"GMST")?;
    let mut official = Vec::new();
    for v in &set[&TEMPER].versions {
        let plugin = &order.plugins()[v.contributor].header.name;
        let value = f32::from_bits(number(v, b"DATA")?);
        let edid = latin1(field(v, b"EDID")?);
        println!(
            "{} {}:{:06X} {edid}  {plugin} raw={:08X} value={value}",
            v.form.source, v.form.plugin, v.form.local, v.header.form
        );
        if plugin == GAME || plugin == UPDATE {
            assert_eq!(edid, "fTemperingSkillUseMult");
            official.push((plugin.as_str(), value));
        }
    }
    assert_eq!(official, [(GAME, 2.0), (UPDATE, 1.0)]);
    let winning_plugin = &order.plugins()[temper.contributor].header.name;
    println!("  winner {winning_plugin}  global={:08X}", temper.form.global);
    assert_eq!(winning_plugin, UPDATE);

    let placement = winner(&set, lamp.global, b"REFR")?;
    assert_eq!(placement.form, lamp);
    assert_eq!(
        set[&lamp.global]
            .versions
            .first()
            .map(|v| order.plugins()[v.contributor].header.name.as_str()),
        Some(DAWN)
    );
    let world = winner(&set, placement.world.ok_or("lamp outside a WRLD group")?, b"WRLD")?;
    let cell = winner(&set, placement.cell.ok_or("lamp outside a CELL group")?, b"CELL")?;
    assert_eq!(
        (world.form.global, cell.form.global, cell.world),
        (TAMRIEL, DIMHOLLOW, Some(TAMRIEL))
    );
    let world_name = latin1(field(world, b"EDID")?);
    let cell_name = latin1(field(cell, b"EDID")?);
    assert_eq!(
        (world_name.as_str(), cell_name.as_str()),
        ("Tamriel", "DLC1DimhollowExterior01")
    );
    let xy = field(cell, b"XCLC")?.get(..8).ok_or("short XCLC")?;
    let x = i32::from_le_bytes(xy[..4].try_into()?);
    let y = i32::from_le_bytes(xy[4..].try_into()?);
    assert_eq!((x, y), (1, 15));
    let raw_base = number(placement, b"NAME")?;
    let base = order
        .resolve(placement.contributor, raw_base)?
        .ok_or("null lamp NAME")?;
    let object = winner(&set, base.global, b"STAT")?;
    assert_eq!((base.plugin, base.local), (GAME, LAMP_BASE));
    let edid = latin1(field(object, b"EDID")?);
    assert_eq!(edid, "CaveLamp01");
    println!(
        "{world_name} WRLD {:08X} / {cell_name} CELL {:08X} ({x},{y}): {DAWN} REFR raw={:08X} global={:08X}",
        world.form.global, cell.form.global, placement.header.form, lamp.global
    );
    println!(
        "  NAME {raw_base:08X} -> {}:{:06X} STAT {edid} ({}) from {}",
        base.plugin,
        base.local,
        latin1(field(object, b"MODL")?),
        order.plugins()[object.contributor].header.name
    );
    let collision = winner(&set, other.global, b"CELL")?;
    assert_eq!(collision.header.form, placement.header.form);
    assert_ne!(collision.form.global, placement.form.global);
    println!(
        "  same on-disk ID {:08X} in Dragonborn.esm resolves to CELL {:08X}",
        collision.header.form, collision.form.global
    );

    let ingredient = winner(&set, soap.global, b"INGR")?;
    let name = latin1(field(ingredient, b"EDID")?);
    assert_eq!(name, "ccBGSSSE037_SloadSoap");
    assert_eq!(ingredient.header.form, 0x0500_081e);
    assert_eq!(ingredient.form, soap);
    let raw_effect = number(ingredient, b"EFID")?;
    let effect = order
        .resolve(ingredient.contributor, raw_effect)?
        .ok_or("null ingredient EFID")?;
    assert_eq!((effect.plugin, effect.local), (GAME, 0x03_eaea));
    println!(
        "{CURIOS} INGR {name} raw={:08X} global={:08X}, first EFID -> {}:{:06X}",
        ingredient.header.form, soap.global, effect.plugin, effect.local
    );
    // Use the independent history reader to check the contributor, group and payload
    // of every merged winner before exercising the typed world and placement queries.
    for (&global, history) in &set {
        let expected = history.winner().ok_or("missing history winner")?;
        let actual = merged
            .get(global)
            .ok_or_else(|| format!("missing merged {global:08X}"))?;
        assert_eq!(
            (
                actual.contributor,
                actual.header.form,
                actual.header.tag,
                actual.header.flags
            ),
            (
                expected.contributor,
                expected.header.form,
                expected.header.tag,
                expected.header.flags
            ),
            "{global:08X}"
        );
        assert_eq!(
            (actual.world, actual.cell),
            (expected.world, expected.cell),
            "{global:08X}"
        );
        assert_eq!(merged.data(actual)?.as_ref(), expected.data.as_slice(), "{global:08X}");
    }
    assert!(merged.get(TEMPER).unwrap().overridden);
    assert_eq!(merged.world_by_edid()["Tamriel"], TAMRIEL);
    assert_eq!(merged.cell_at(TAMRIEL, x, y).unwrap().form, DIMHOLLOW);
    assert!(merged.children(DIMHOLLOW).contains(&lamp.global));
    let placements = merged.placements(DIMHOLLOW)?;
    let placed = placements
        .iter()
        .find(|r| r.form == lamp.global)
        .ok_or("missing typed Dawnguard lamp")?;
    assert_eq!(placed.base, LAMP_BASE);
    assert_eq!(merged.base_tag()[&placed.base], *b"STAT");
    assert_eq!(merged.models()[&placed.base], latin1(field(object, b"MODL")?));
    assert_eq!(merged.base_tag()[&soap.global], *b"INGR");
    let lamp_record = merged
        .get(lamp.identity().global(order)?)
        .ok_or("missing Dawnguard lamp")?;
    let soap_record = merged
        .get(soap.identity().global(order)?)
        .ok_or("missing Rare Curios soap")?;
    assert_eq!(
        merged
            .resolve(lamp_record, raw_base)?
            .ok_or("null merged NAME")?
            .identity(),
        FormId::new(GAME, LAMP_BASE)
    );
    assert_eq!(
        merged
            .resolve(soap_record, raw_effect)?
            .ok_or("null merged EFID")?
            .identity(),
        FormId::new(GAME, 0x03_eaea)
    );
    assert_eq!(FormId::new(GAME, TEMPER).global(order)?, temper.form.global);
    Ok(())
}

fn build(order: &LoadOrder) -> Result<kiln_formats::esm::MergedIndex> {
    let start = Instant::now();
    let merged = MergedIndex::build(order)?;
    println!("Merged build {:.3} s", start.elapsed().as_secs_f64());
    Ok(merged)
}

fn counts(merged: &MergedIndex) {
    let mut tags = BTreeMap::new();
    let mut total = 0;
    let mut overridden = 0;
    for (_, winner) in merged.records() {
        total += 1;
        if winner.overridden {
            *tags.entry(winner.header.tag).or_insert(0) += 1;
            overridden += 1;
        }
    }
    println!("{total} winning records (including tombstones), {overridden} overridden forms by winning tag:");
    for (tag, count) in tags {
        println!("  {} {count}", latin1(&tag));
    }
    println!("{} merged index issues", merged.issues.len());
    for issue in &merged.issues {
        println!("  {issue}");
    }
}

fn magic_parity(merged: &MergedIndex, magic: &kiln_formats::magic::MagicRecords, file: &kiln_formats::esm::Plugin,
    contributor: usize,
) -> Result<()> {
    use kiln_formats::magic::MagicRecords;
    let order = merged.order();
    let mut single = MagicRecords::read(file)?;
    let link = |raw| -> Result<u32> { Ok(order.resolve(contributor, raw)?.map_or(0, |f| f.global)) };
    for spell in single.spells.values_mut() {
        for e in &mut spell.effects { e.effect = link(e.effect)?; }
    }
    for e in single.effects.values_mut() {
        for id in [&mut e.projectile, &mut e.explosion, &mut e.casting_art, &mut e.hit_art] { *id = link(*id)?; }
    }
    macro_rules! compare {
        ($map:ident) => {{
            let mut winners = 0;
            for (raw, record) in single.$map {
                let id = link(raw)?;
                let rec = merged.get(id).ok_or("missing magic winner")?;
                let actual = magic.$map.get(&id);
                if rec.contributor == contributor {
                    assert_eq!(actual, Some(&record), "{} {:08X}", file.name, id);
                    winners += 1;
                } else if contributor == 0 && actual != Some(&record) {
                    println!("  {} {:08X} {} changed by {}", stringify!($map), id, record.editor_id,
                        order.plugins()[rec.contributor].header.name);
                }
            }
            winners
        }};
    }
    let counts = (compare!(spells), compare!(effects), compare!(projectiles));
    let mut art = Vec::new();
    file.walk(0, file.data.len(), &mut |it| {
        use kiln_formats::esm::{Item, G_TOP, REC_IGNORED};
        match it {
            Item::Group { kind: G_TOP, label, .. } => matches!(label, b"ARTO" | b"EXPL"),
            Item::Record(h) if matches!(&h.tag, b"ARTO" | b"EXPL") && h.flags & REC_IGNORED == 0 => {
                art.push(*h);
                false
            }
            _ => false,
        }
    })?;
    for h in art {
        let id = link(h.form)?;
        let rec = merged.get(id).ok_or("missing art winner")?;
        let data = file.record_data(&h)?;
        let fields = subrecords(&data);
        let field = |tag| fields.iter().find(|(t, _)| t == tag).map(|(_, b)| latin1(b));
        let model = if h.flags & REC_DELETED == 0 { field(b"MODL") } else { None };
        let actual = merged.art_model(id)?;
        if rec.contributor == contributor {
            assert_eq!(model, actual, "art model {id:08X}");
        } else if contributor == 0 && model != actual {
            println!("  {} {id:08X} {} changed by {}", latin1(&h.tag), field(b"EDID").unwrap_or_default(),
                order.plugins()[rec.contributor].header.name);
        }
    }
    println!("{} matching magic winners: {} spells, {} effects, {} projectiles", file.name, counts.0, counts.1, counts.2);
    Ok(())
}

fn navmesh_parity(merged: &MergedIndex, file: &kiln_formats::esm::Plugin, contributor: usize) -> Result<usize> {
    use kiln_formats::esm::{Item, G_CELL_CHILDREN};
    use kiln_formats::navmesh::{Navmesh, Parent};
    let link = |raw| -> Result<u32> { Ok(merged.order().resolve(contributor, raw)?.map_or(0, |f| f.global)) };
    let mut groups = Vec::new();
    file.walk(0, file.data.len(), &mut |it| {
        if let Item::Group { kind: G_CELL_CHILDREN, label, start, end } = *it {
            groups.push((u32::from_le_bytes(label), (start - 24, end)));
            return false;
        }
        true
    })?;
    let mut total = 0;
    let mut matching = 0;
    for (cell, range) in groups {
        let single = Navmesh::in_cell(file, range)?;
        if single.is_empty() { continue; }
        let cell = link(cell)?;
        let current = Navmesh::in_merged_cell(merged, cell)?;
        for mut mesh in single {
            total += 1;
            mesh.form = link(mesh.form)?;
            let parent = match &mut mesh.parent { Parent::Cell(cell) => cell, Parent::Grid { world, .. } => world };
            *parent = link(*parent)?;
            for l in &mut mesh.links { l.mesh = link(l.mesh)?; }
            for d in &mut mesh.doors { d.door = link(d.door)?; }
            let rec = merged.get(mesh.form).ok_or("missing NAVM winner")?;
            let actual = current.iter().find(|m| m.form == mesh.form);
            if rec.contributor == contributor {
                if actual != Some(&mesh) { return Err(format!("NAVM {:08X} differs in {}", mesh.form, file.name).into()); }
                matching += 1;
            } else if contributor == 0 && actual != Some(&mesh) {
                let cell_record = merged.get(cell).ok_or("missing NAVM cell")?;
                let data = merged.data(cell_record)?;
                let place = subrecords(&data).into_iter().find(|(t, _)| t == b"EDID").map(|(_, b)| latin1(b))
                    .unwrap_or_else(|| match mesh.parent {
                        Parent::Grid { world, x, y } => {
                            let name = merged.world_by_edid().iter().find(|(_, id)| **id == world).map(|(name, _)| name.as_str());
                            format!("{} ({x},{y})", name.unwrap_or("unnamed world"))
                        }
                        Parent::Cell(_) => format!("CELL {cell:08X}"),
                    });
                println!("  NAVM {:08X} in {place} changed by {}", mesh.form, merged.order().plugins()[rec.contributor].header.name);
            }
        }
    }
    println!("{}: {total} source navmeshes, {matching} matching winners", file.name);
    Ok(total)
}

fn readers(merged: &MergedIndex) -> Result<()> {
    use kiln_formats::bsa::Archives;
    use kiln_formats::esm::{resident, Index, Plugin};
    let order = merged.order();
    let magic = kiln_formats::magic::MagicRecords::read_merged(merged)?;
    for (i, plugin) in order.plugins().iter().enumerate() {
        let file = Plugin::open(&order.data_dir().join(&plugin.header.name))?;
        magic_parity(merged, &magic, &file, i)?;
        let meshes = navmesh_parity(merged, &file, i)?;
        if i == 0 {
            // Independent whole-file tally also catches NAVMs omitted by cell enumeration.
            let mut live = 0;
            file.walk(0, file.data.len(), &mut |it| {
                if let kiln_formats::esm::Item::Record(h) = it {
                    if &h.tag == b"NAVM" && h.flags & (REC_DELETED | kiln_formats::esm::REC_IGNORED) == 0 { live += 1; }
                }
                true
            })?;
            assert_eq!(meshes, live);
            let index = Index::build(&file)?;
            let old = resident::embry(&file, &index)?;
            let new = resident::embry_merged(merged)?;
            assert_eq!(old, new, "Embry's records");
            let archives = Archives::open_data_dir(order.data_dir())?;
            let assets = Archives::from_load_order(order)?;
            for (a, b) in old.packages.iter().zip(&new.packages) {
                assert_eq!(a.seat(&archives, &index)?, b.seat_merged(&assets, merged)?, "{}", a.editor_id);
                assert_eq!(a.seat_approach(&archives, &index, 28.)?, b.seat_approach_merged(&assets, merged, 28.)?, "{}", a.editor_id);
            }
            println!("Embry: matching actor, race, skeleton, outfit, {} packages, interactions, seats and approaches", old.packages.len());
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct BenchCell {
    form: u32,
    group: (usize, usize),
}

fn cell_time(cells: &[BenchCell], threads: usize, read: &(dyn Fn(BenchCell) + Sync)) -> std::time::Duration {
    let start = Instant::now();
    std::thread::scope(|scope| {
        for chunk in cells.chunks(cells.len().div_ceil(threads)) {
            scope.spawn(move || {
                for &cell in chunk { read(cell); }
            });
        }
    });
    start.elapsed()
}

fn bench_cells(merged: &MergedIndex) -> Result<()> {
    use kiln_formats::esm::{Index, Plugin};
    let file = Plugin::open(&merged.order().data_dir().join(GAME))?;
    let old = Index::build(&file)?;
    let mut candidates: Vec<_> = old.cells.iter().filter_map(|(&(world, x, y), c)| {
        (world == TAMRIEL && merged.cell_at(world, x, y)?.form == c.form).then_some(BenchCell {
            form: c.form, group: c.children?,
        })
    }).collect();
    // A stable sample spread over Tamriel. Require identical decoded work, including placements.
    candidates.sort_unstable_by_key(|c| c.form.wrapping_mul(2654435761));
    let mut cells = Vec::new();
    let mut placements = 0;
    for cell in candidates {
        let refs = Index::references(&file, cell.group)?;
        if refs.is_empty() { continue; }
        let land = Index::land(&file, cell.group)?;
        if land.is_some() && land == merged.land(cell.form)? && refs == merged.placements(cell.form)? {
            placements += refs.len();
            cells.push(cell);
            if cells.len() == 1000 { break; }
        }
    }
    assert_eq!(cells.len(), 1000, "not enough comparable Tamriel cells");
    println!("Benchmark sample: 1000 matching LAND records and {placements} matching placements");
    for threads in [1, 16] {
        let measure = |name, single: &(dyn Fn(BenchCell) + Sync), merged: &(dyn Fn(BenchCell) + Sync)| {
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..7 {
                for side in [round % 2, 1 - round % 2] {
                    let read = [single, merged][side];
                    times[side].push(cell_time(&cells, threads, read));
                }
            }
            let [single, merged] = times.map(|mut t| { t.sort_unstable(); t[3].as_secs_f64() * 1000. });
            println!("{name} 1000 cells, {threads} thread(s), median of 7: single {single:.2} ms, merged {merged:.2} ms ({:.2}x)", merged / single);
        };
        measure("land", &|c| { std::hint::black_box(Index::land(&file, c.group).unwrap()); },
            &|c| { std::hint::black_box(merged.land(c.form).unwrap()); });
        measure("placements", &|c| { std::hint::black_box(Index::references(&file, c.group).unwrap()); },
            &|c| { std::hint::black_box(merged.placements(c.form).unwrap()); });
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: loadorder_probe <Skyrim Data> [--measure|--bench-cells]";
    let data = args.next().map(PathBuf::from).ok_or(usage)?;
    let mode = args.next();
    if mode.as_ref().is_some_and(|v| v != "--measure" && v != "--bench-cells") || args.next().is_some() {
        return Err(usage.into());
    }
    let order = LoadOrder::open(&data)?;
    let merged = build(&order)?;
    if mode.as_deref() == Some(std::ffi::OsStr::new("--bench-cells")) { return bench_cells(&merged); }
    if mode.is_some() {
        return Ok(());
    }
    print_order(&order);
    counts(&merged);
    survey(&order, &merged)?;
    readers(&merged)?;
    parity::compare(&order, &merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_formats::loadorder::Prefix;
    use std::path::Path;

    fn installed() -> Result<LoadOrder> {
        LoadOrder::open(Path::new(&std::env::var_os("SKYRIM_DATA").ok_or("set SKYRIM_DATA")?)).map_err(Into::into)
    }

    #[test]
    #[ignore = "reads the player's installed Skyrim SE profile and official plugins"]
    fn official_order_and_prefixes() -> Result<()> {
        use Prefix::{Full, Light};
        let order = installed()?;
        let expected = [
            (GAME, Full(0)),
            (UPDATE, Full(1)),
            (DAWN, Full(2)),
            ("HearthFires.esm", Full(3)),
            ("Dragonborn.esm", Full(4)),
            ("ccBGSSSE001-Fish.esm", Full(5)),
            ("ccQDRSSE001-SurvivalMode.esl", Light(0)),
            (CURIOS, Light(1)),
            ("ccBGSSSE025-AdvDSGS.esm", Full(6)),
            ("_ResourcePack.esl", Light(2)),
        ];
        let entries: Vec<_> = order
            .plugins()
            .iter()
            .take(expected.len())
            .map(|p| (p.header.name.as_str(), p.prefix))
            .collect();
        assert_eq!(entries, expected);
        assert_eq!(order.form(CURIOS, 0x81e)?.global, 0xfe00_181e);
        Ok(())
    }

    #[test]
    #[ignore = "surveys Skyrim SE master records, Tamriel groups and a Creation Club ESL"]
    fn official_record_histories() -> Result<()> {
        let order = installed()?;
        survey(&order, &build(&order)?)
    }
}

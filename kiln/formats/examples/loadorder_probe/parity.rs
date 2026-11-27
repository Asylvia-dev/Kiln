//! Compare the installed master to winners selected independently from the active plugin headers.
use super::{LoadOrder, MergedIndex, Result};
use kiln_formats::bsa::Archives;
use kiln_formats::esm::{
    subrecords, CellLoc, Index, Item, MergedCell, Plugin, RecHeader, Reference, G_CELL_CHILDREN, REC_DELETED, REC_IGNORED,
};
use std::collections::{HashMap, HashSet};
use std::fmt::Debug;

fn global(order: &LoadOrder, contributor: usize, raw: u32) -> u32 {
    order
        .resolve(contributor, raw)
        .expect("installed FormID")
        .map_or(0, |f| f.global)
}

// Collect only forms owned by the master from later files, including injected records.
// Ignored versions have no effect. A deletion is a winning version.
fn later_versions(order: &LoadOrder) -> Result<HashMap<u32, usize>> {
    let mut winners = HashMap::new();
    for (i, entry) in order.plugins().iter().enumerate().skip(1) {
        let file = Plugin::open(&order.data_dir().join(&entry.header.name))?;
        file.walk(0, file.data.len(), &mut |item| {
            if let Item::Record(h) = item {
                if h.form != 0 && h.flags & REC_IGNORED == 0 {
                    let id = global(order, i, h.form);
                    if id >> 24 == 0 {
                        winners.insert(id, i);
                    }
                }
            }
            true
        })?;
    }
    Ok(winners)
}

struct Baseline<'a> {
    order: &'a LoadOrder,
    // Global -> winning on-disk master header, after independently excluding later versions.
    unchanged: HashMap<u32, RecHeader>,
}

impl Baseline<'_> {
    fn id(&self, raw: u32) -> u32 {
        global(self.order, 0, raw)
    }

    fn live(&self, id: u32) -> Option<&RecHeader> {
        self.unchanged.get(&id).filter(|h| h.flags & REC_DELETED == 0)
    }

    fn live_raw(&self, raw: u32) -> bool {
        self.live(self.id(raw)).is_some_and(|h| h.form == raw)
    }

    // Include keys present on just one side. Project legacy source-local links to global IDs.
    fn map<T: Debug + PartialEq>(
        &self,
        name: &str,
        old: &HashMap<u32, T>,
        new: &HashMap<u32, T>,
        normalize: impl Fn(&T) -> T,
    ) {
        for (&raw, expected) in old {
            if self.live_raw(raw) {
                let id = self.id(raw);
                assert_eq!(new.get(&id), Some(&normalize(expected)), "{name} {id:08X}");
            }
        }
        for id in new.keys() {
            if let Some(h) = self.live(*id) {
                assert!(old.contains_key(&h.form), "extra {name} {id:08X}");
            }
        }
    }
}

fn check_payloads(base: &Baseline<'_>, file: &Plugin, merged: &MergedIndex<'_>) -> Result<()> {
    let mut rows: Vec<_> = base.unchanged.iter().collect();
    rows.sort_unstable_by_key(|(_, h)| h.offset);
    let mut deleted = 0;
    let mut noncanonical = 0;
    for (&id, h) in rows {
        let m = merged
            .get(id)
            .unwrap_or_else(|| panic!("missing Skyrim winner {id:08X}"));
        assert_eq!((m.contributor, m.overridden), (0, false), "{id:08X}");
        assert_eq!(
            (
                m.header.form,
                m.header.tag,
                m.header.flags,
                m.header.size,
                m.header.offset
            ),
            (h.form, h.tag, h.flags, h.size, h.offset),
            "{id:08X}"
        );
        assert!(
            merged.data(m)?.as_ref() == file.record_data(h)?.as_ref(),
            "payload {id:08X}"
        );
        deleted += usize::from(h.flags & REC_DELETED != 0);
        noncanonical += usize::from(id != h.form);
    }
    println!("{} unchanged Skyrim winning payloads match, including {deleted} tombstones and {noncanonical} noncanonical raw IDs",
        base.unchanged.len());
    Ok(())
}

fn check_cell(base: &Baseline<'_>, old: &CellLoc, new: MergedCell) {
    assert_eq!(
        (new.form, new.flags, new.location, new.water, new.has_water),
        (
            base.id(old.form),
            old.flags,
            base.id(old.location),
            old.water,
            old.has_water
        ),
        "CELL {:08X}",
        old.form
    );
}

fn maps(base: &Baseline<'_>, old: &Index, new: &MergedIndex<'_>) {
    macro_rules! same {
        ($($name:ident),+) => {
            $(base.map(stringify!($name), &old.$name, new.$name(), Clone::clone);)+
        };
    }
    same!(
        models,
        base_tag,
        scenery_without_lod,
        txst_diffuse,
        txst_normal,
        grass,
        materials,
        world_parent_flags,
        world_flags,
        world_water
    );
    base.map("LTEX TNAM", &old.ltex_txst, new.ltex_txst(), |t| base.id(*t));
    base.map("LTEX GNAM", &old.ltex_grass, new.ltex_grass(), |v| {
        v.iter().map(|&g| base.id(g)).collect()
    });
    base.map("WRLD WNAM", &old.world_parent, new.world_parent(), |p| base.id(*p));
    base.map("STAT DNAM", &old.dir_material, new.dir_material(), |&(s, m)| {
        (s, base.id(m))
    });
    for (before, after) in [
        (&old.location_by_edid, new.location_by_edid()),
        (&old.world_by_edid, new.world_by_edid()),
        (&old.interior_by_edid, new.interior_by_edid()),
    ] {
        for (name, &raw) in before {
            if base.live_raw(raw) {
                assert_eq!(after.get(name), Some(&base.id(raw)), "EDID {name}");
            }
        }
        for (name, &id) in after {
            if let Some(h) = base.live(id) {
                assert_eq!(before.get(name), Some(&h.form), "EDID {name}");
            }
        }
    }
    for (&raw, cell) in &old.interiors {
        if base.live_raw(raw) {
            check_cell(base, cell, new.interior(base.id(raw)).unwrap());
        }
    }
    for cell in new.interiors() {
        let id = cell.form;
        if let Some(h) = base.live(id) {
            assert!(old.interiors.contains_key(&h.form), "extra interior {id:08X}");
        }
    }
    let mut expected_cells = HashSet::new();
    for (&(world, x, y), cell) in &old.cells {
        if base.live_raw(cell.form) {
            let key = (base.id(world), x, y);
            check_cell(base, cell, new.cell_at(key.0, x, y).unwrap());
            expected_cells.insert(key);
        }
    }
    for (key, cell) in new.cells() {
        if base.live(cell.form).is_some() {
            assert!(
                expected_cells.contains(&key),
                "extra exterior CELL {:08X} at {key:?}",
                cell.form
            );
        }
    }
}

fn normalize_reference(base: &Baseline<'_>, r: &mut Reference) {
    r.form = base.id(r.form);
    r.base = base.id(r.base);
    r.enable_parent = base.id(r.enable_parent);
    if let Some(t) = &mut r.teleport {
        t.door = base.id(t.door);
    }
}

fn groups(
    base: &Baseline<'_>,
    file: &Plugin,
    old: &Index,
    merged: &MergedIndex<'_>,
    ranges: &[(u32, (usize, usize))],
) -> Result<()> {
    let mut placements = 0;
    let mut landscapes = 0;
    let mut children = 0;
    let mut lights = 0;
    for &(cell, range) in ranges {
        let mut expected_children = Vec::new();
        let mut land = None;
        file.walk(range.0 + 24, range.1, &mut |item| {
            if let Item::Record(h) = item {
                if base.live(base.id(h.form)).is_some_and(|v| v.offset == h.offset) {
                    expected_children.push(base.id(h.form));
                }
                // Index::land selects the last non-deleted LAND in this group.
                if &h.tag == b"LAND" && h.flags & REC_DELETED == 0 {
                    land = Some(*h);
                }
            }
            true
        })?;
        expected_children.sort_unstable();
        let mut actual_children: Vec<_> = merged
            .children(cell)
            .iter()
            .copied()
            .filter(|id| base.live(*id).is_some())
            .collect();
        actual_children.sort_unstable();
        assert_eq!(expected_children, actual_children, "children of {cell:08X}");
        children += expected_children.len();
        let mut old_lights = HashMap::new();
        let original = old.references_with_lights(file, range, |r, light| {
            if base.live_raw(r.form) && base.live_raw(r.base) {
                old_lights.insert(base.id(r.form), light);
            }
        })?;
        let mut new_lights = HashMap::new();
        let actual = merged.placements_with_lights(cell, |r, light| {
            if base.live(r.form).is_some_and(|h| &h.tag == b"REFR") && base.live(r.base).is_some() {
                new_lights.insert(r.form, light);
            }
        })?;
        assert_eq!(new_lights, old_lights, "lights of {cell:08X}");
        lights += old_lights.len();
        let mut originals = HashMap::new();
        for mut r in original {
            if base.live_raw(r.form) {
                normalize_reference(base, &mut r);
                originals.insert(r.form, r);
            }
        }
        for r in actual {
            if base.live(r.form).is_some_and(|h| &h.tag == b"REFR") {
                assert_eq!(
                    originals.remove(&r.form).as_ref(),
                    Some(&r),
                    "REFR {:08X} in {cell:08X}",
                    r.form
                );
                placements += 1;
            }
        }
        assert!(originals.is_empty(), "missing {} REFRs in {cell:08X}", originals.len());
        // An independently added LAND with a distinct ID may now supply this cell's surface.
        let winning_land: Vec<_> = merged
            .children(cell)
            .iter()
            .filter(|id| merged.get(**id).is_some_and(|r| &r.header.tag == b"LAND"))
            .collect();
        if let Some(h) = land.filter(|h| base.live_raw(h.form)) {
            if winning_land == [&base.id(h.form)] {
                let mut original = Index::land(file, range)?;
                if let Some(surface) = &mut original {
                    surface.base_tex = surface.base_tex.map(|t| base.id(t));
                    for l in &mut surface.layers {
                        l.ltex = base.id(l.ltex);
                    }
                }
                assert!(merged.land(cell)? == original, "LAND {:08X} in {cell:08X}", h.form);
                landscapes += 1;
            }
        } else if land.is_none() && winning_land.is_empty() {
            assert!(merged.land(cell)?.is_none(), "unexpected LAND in {cell:08X}");
        }
    }
    println!("{children} unchanged Skyrim child memberships, {placements} placements, {lights} placed lights and {landscapes} landscapes match");
    Ok(())
}

fn interiors(base: &Baseline<'_>, file: &Plugin, old: &Index, merged: &MergedIndex<'_>) -> Result<()> {
    let mut checked = 0;
    for (&raw, cell) in &old.interiors {
        if !base.live_raw(raw) {
            continue;
        }
        let Item::Record(header) = file.item_at(cell.rec)? else {
            return Err("expected legacy CELL".into());
        };
        let data = file.record_data(&header)?;
        let template = subrecords(&data)
            .iter()
            .find(|(t, _)| t == b"LTMP")
            .and_then(|(_, b)| b.get(..4))
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(0);
        if template != 0 && !base.live_raw(template) {
            continue;
        }
        let expected = old.interior_lighting(file, raw);
        let actual = merged.interior_lighting(base.id(raw));
        match (expected, actual) {
            (Ok(mut old), Ok(new)) => {
                old.template = old.template.map(|id| base.id(id));
                assert_eq!(new, old, "lighting {raw:08X}");
            }
            (Err(_), Err(_)) => {}
            (before, after) => panic!("lighting {raw:08X}: legacy {before:?}, merged {after:?}"),
        }
        checked += 1;
    }
    println!("{checked} unchanged Skyrim interior lighting queries match");
    Ok(())
}

pub(super) fn compare(order: &LoadOrder, merged: &MergedIndex<'_>) -> Result<()> {
    let later = later_versions(order)?;
    let file = Plugin::open(&order.data_dir().join(&order.plugins()[0].header.name))?;
    let mut unchanged = HashMap::new();
    let mut ignored = HashSet::new();
    let mut ranges = Vec::new();
    file.walk(0, file.data.len(), &mut |item| {
        match *item {
            Item::Record(h) if h.form != 0 => {
                let id = global(order, 0, h.form);
                if h.flags & REC_IGNORED != 0 {
                    ignored.insert(id);
                } else if let Some(i) = later.get(&id) {
                    let row = merged.get(id).unwrap_or_else(|| panic!("missing override {id:08X}"));
                    assert_eq!(row.contributor, *i, "override {id:08X}");
                    assert!(row.overridden, "unmarked override {id:08X}");
                } else {
                    unchanged.insert(id, h);
                }
            }
            Item::Group {
                kind: G_CELL_CHILDREN,
                label,
                start,
                end,
            } => {
                ranges.push((global(order, 0, u32::from_le_bytes(label)), (start - 24, end)));
            }
            _ => {}
        }
        true
    })?;
    let mut absent = 0;
    for id in ignored {
        if !unchanged.contains_key(&id) && !later.contains_key(&id) {
            assert!(
                merged.get(id).is_none(),
                "ignored-only Skyrim form {id:08X} has a winner"
            );
            absent += 1;
        }
    }
    println!("{absent} ignored-only Skyrim forms have no winner");
    let base = Baseline { order, unchanged };
    check_payloads(&base, &file, merged)?;
    let old = Index::build(&file)?;
    maps(&base, &old, merged);
    let mut persistent = HashSet::new();
    for (&world, &(start, _)) in &old.persistent {
        let Item::Group { label, .. } = file.item_at(start)? else {
            return Err("expected persistent CELL group".into());
        };
        let raw = u32::from_le_bytes(label);
        if base.live_raw(raw) {
            assert_eq!(
                merged.persistent_cells.get(&base.id(world)),
                Some(&base.id(raw)),
                "persistent CELL of {world:08X}"
            );
            persistent.insert((base.id(world), base.id(raw)));
        }
    }
    for (&world, &cell) in &merged.persistent_cells {
        if base.live(cell).is_some() {
            assert!(
                persistent.contains(&(world, cell)),
                "extra persistent CELL {cell:08X} in {world:08X}"
            );
        }
    }
    groups(&base, &file, &old, merged, &ranges)?;
    interiors(&base, &file, &old, merged)?;
    let old_names = old.item_names(&Archives::open_data_dir(order.data_dir())?, order.data_dir(), &file)?;
    let assets = Archives::from_load_order(order)?;
    for issue in &assets.issues {
        eprintln!("Skipping archive: {issue}");
    }
    let new_names = merged.item_names(&assets)?;
    base.map("item name", &old_names, &new_names, Clone::clone);
    println!("Unchanged Skyrim typed metadata and English item names match the single-master index");
    Ok(())
}

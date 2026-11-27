#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use kiln_formats::esm::MergedIndex;
use profile::Profile;

#[test]
fn session_ids_round_trip_through_their_owners() {
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &[]);
    profile.plugin("Light.esl", 0x201, &["Skyrim.esm"], &[]);
    profile.plugin("Patch.esp", 0, &["Light.esl", "Skyrim.esm"], &[]);
    let order = profile.order("*Light.esl\n*Patch.esp");
    for (name, local) in [("Skyrim.esm", 0x3c), ("Patch.esp", 0xff_ffff), ("Light.esl", 0xfff)] {
        let form = order.form(name, local).unwrap();
        let saved = order.identity(form.global).unwrap();
        assert_eq!(saved, form.identity());
        assert_eq!(saved.global(&order).unwrap(), form.global);
    }
    assert_eq!(order.identity(0xfe00_0fff), order.identity(order.resolve(2, 0xfff).unwrap().unwrap().global));
    for unknown in [0, 0x0200_0800, 0xfe00_1800, 0xff00_0800] {
        assert!(order.identity(unknown).is_none());
    }
}

#[test]
fn streaming_thread_owns_its_snapshot() {
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &fixture::group(0, 0, &[]));
    let index = std::sync::Arc::new(MergedIndex::build(&profile.order("")).unwrap());
    let worker = index.clone();
    assert_eq!(std::thread::spawn(move || worker.order().plugins().len()).join().unwrap(), 1);
    assert!(index.issues.is_empty());
}

use fixture::{group, record};
use profile::field;
use kiln_formats::esm::{G_CELL_CHILDREN, G_WORLD_CHILDREN, G_TOP, REC_DELETED};
use kiln_formats::navmesh::{self, Navmesh, Parent};
use kiln_formats::magic::MagicRecords;

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn patched(profile: &Profile, game: &[u8], small: &[u8], late: &[u8]) -> MergedIndex {
    profile.plugin("Skyrim.esm", 1, &[], game);
    profile.plugin("Small.esl", 0x201, &["Skyrim.esm"], small);
    // Late's slots are Small, Skyrim and self. Its HEDR reserves low IDs for Skyrim.
    profile.plugin_version("Late.esp", 1.70, 0, &["Small.esl", "Skyrim.esm"], late);
    let index = MergedIndex::build(&profile.order("*Small.esl\n*Late.esp")).unwrap();
    assert!(index.issues.is_empty(), "{:?}", index.issues);
    index
}

#[test]
fn winning_spell_follows_its_effect_projectile_and_art() {
    let profile = Profile::new();
    let spell = |effects: &[u32]| {
        let mut fields = field(b"SPIT", &[0; 24]);
        for &effect in effects {
            fields.extend(field(b"EFID", &words(&[effect])));
            fields.extend(field(b"EFIT", &[0; 12]));
        }
        fields
    };
    let effect = |ids: [u32; 4]| {
        let mut data = [0; 100];
        data[72..80].copy_from_slice(&words(&ids[..2]));
        data[92..100].copy_from_slice(&words(&ids[2..]));
        field(b"DATA", &data)
    };
    let records = |slot: u32, path: &[u8]| [
        record(b"MGEF", 0, slot | 0x801, &effect([0x802, 0x803, 0x804, 0])),
        record(b"PROJ", 0, slot | 0x802, &[field(b"DATA", &[0; 76]), field(b"MODL", path)].concat()),
        record(b"EXPL", 0, slot | 0x803, &field(b"MODL", path)),
        record(b"ARTO", 0, slot | 0x804, &field(b"MODL", path)),
    ].concat();
    let index = patched(&profile, &[
        record(b"SPEL", 0, 0x800, &spell(&[0])), record(b"MGEF", 0, 0x731, &effect([0; 4])),
    ].concat(),
        &records(0x0100_0000, b"old.nif"), &[
            record(b"SPEL", 0, 0x0100_0800, &spell(&[0x801, 0x0200_0731, 0x0200_0806])),
            record(b"MGEF", 0, 0x0200_0806, &effect([0; 4])), records(0, b"new.nif"),
            record(b"ARTO", REC_DELETED, 0x805, &[]),
        ].concat());
    let magic = MagicRecords::read_merged(&index).unwrap();
    let effects = &magic.spells[&0x800].effects;
    let added = index.order().form("Late.esp", 0x806).unwrap().global;
    assert_eq!((effects[1].effect, effects[2].effect), (0x731, added));
    assert!(magic.effects.contains_key(&0x731) && magic.effects.contains_key(&added));
    let id = magic.spells[&0x800].effects[0].effect;
    assert_eq!(id, 0xfe00_0801);
    let effect = &magic.effects[&id];
    assert_eq!(effect.hit_art, 0);
    assert_eq!(magic.projectiles[&effect.projectile].model.as_deref(), Some("new.nif"));
    for id in [effect.casting_art, effect.explosion] {
        assert_eq!(index.art_model(id).unwrap().as_deref(), Some("new.nif"));
    }
    assert!(index.art_model(0xfe00_0805).unwrap().is_none());
}

#[test]
fn malformed_magic_winner_reports_its_supplier_and_global_id() {
    use kiln_formats::esm::REC_COMPRESSED;
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &[]);
    profile.plugin("Small.esl", 0x201, &["Skyrim.esm"], &record(b"SPEL", 0, 0x0100_0800, &[]));
    let mut compressed = 2u32.to_le_bytes().to_vec(); // advertises two bytes but inflates to one
    compressed.extend(miniz_oxide::deflate::compress_to_vec_zlib(&[0], 1));
    for (flags, payload, cause) in [(0, &[][..], "missing record data"), (REC_COMPRESSED, &compressed, "inflated")] {
        let winner = record(b"SPEL", flags, 0x0100_0800, payload);
        profile.plugin("Late.esp", 0, &["Skyrim.esm", "Small.esl"], &winner);
        let index = MergedIndex::build(&profile.order("*Small.esl\n*Late.esp")).unwrap();
        let error = MagicRecords::read_merged(&index).err().expect("malformed spell").0;
        assert!(error.contains("Late.esp SPEL fe000800") && error.contains(cause), "{error}");
        assert!(!error.contains("01000800"), "{error}");
        let single = MagicRecords::read(&index.plugin("Late.esp").unwrap()).err().expect("malformed spell").0;
        assert!(single.contains("01000800") && single.contains(cause), "{single}");
    }
}

fn nav_record(id: u32, world: u32, cell_or_grid: u32, target: u32) -> Vec<u8> {
    let mut data = words(&[navmesh::VERSION, navmesh::MAGIC, world, cell_or_grid, 1]);
    data.extend([0; 12]); // one vertex
    data.extend(words(&[1]));
    data.extend([0; 6]);
    data.extend([255; 6]); // no adjoining triangles
    data.extend([0; 4]);
    data.extend(words(&[1, 0, target])); // one external link
    data.extend([0; 2]);
    data.extend(words(&[1])); // one door on triangle 0
    data.extend([0; 2]);
    data.extend(words(&[0x1234, target + 1, 0, 0]));
    data.extend([0; 32]);
    record(b"NAVM", 0, id, &field(b"NVNM", &data))
}

#[test]
fn merged_cell_and_range_return_the_same_relocated_navmesh() {
    let profile = Profile::new();
    let index = patched(&profile, &group(0x810, G_CELL_CHILDREN, &nav_record(0x820, 0, 0x810, 0x830)),
        &[], &group(0x811, G_CELL_CHILDREN, &[
            nav_record(0x0100_0820, 0x812, 0, 0x832), nav_record(0x821, 0, 0x811, 0x833),
            record(b"NAVM", REC_DELETED, 0x822, &[]),
        ].concat()));
    assert!(Navmesh::in_merged_cell(&index, 0x810).unwrap().is_empty());
    let cell = Navmesh::in_merged_cell(&index, 0xfe00_0811).unwrap();
    assert_eq!(cell, Navmesh::in_merged_range(&index, ..).unwrap());
    assert_eq!(cell.len(), 2);
    assert_eq!(cell[0].parent, Parent::Grid { world: 0xfe00_0812, x: 0, y: 0 });
    assert_eq!(cell[0].links[0].mesh, 0xfe00_0832);
    assert_eq!(cell[0].doors[0].door, 0xfe00_0833);
    assert_eq!(cell[1].parent, Parent::Cell(0xfe00_0811));
    assert_eq!(Navmesh::in_merged_range(&index, ..=0x820).unwrap(), cell[..1]);
}

#[test]
fn old_navmesh_override_uses_the_game_world_and_a_mesh_added_by_its_supplier() {
    let profile = Profile::new();
    let game = [
        record(b"WRLD", 0, 0x3c, &[]),
        group(0x810, G_CELL_CHILDREN, &nav_record(0x820, 0, 0x810, 0x830)),
    ].concat();
    let late = group(0x0100_0810, G_CELL_CHILDREN, &[
        nav_record(0x0100_0820, 0x0200_003c, 0, 0x0200_0832),
        nav_record(0x0200_0832, 0, 0x0100_0810, 0x0100_0820),
    ].concat());
    let index = patched(&profile, &game, &[], &late);
    let meshes = Navmesh::in_merged_cell(&index, 0x810).unwrap();
    assert_eq!(meshes, Navmesh::in_merged_range(&index, ..).unwrap());
    let added = index.order().form("Late.esp", 0x832).unwrap().global;
    let mesh = meshes.iter().find(|m| m.form == 0x820).unwrap();
    assert_eq!(mesh.parent, Parent::Grid { world: 0x3c, x: 0, y: 0 });
    assert_eq!(mesh.links[0].mesh, added);
    assert!(meshes.iter().any(|m| m.form == added));
}

// Minimal SSE furniture NIF with one enabled SIT slot, two units above its placement.
fn chair_nif() -> Vec<u8> {
    let kind = b"BSFurnitureMarkerNode";
    let mut nif = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
    nif.extend(words(&[0x1402_0007]));
    nif.push(1);
    nif.extend(words(&[12, 1, 100]));
    nif.extend([0; 3]);
    nif.extend(1u16.to_le_bytes());
    nif.extend(words(&[kind.len() as u32]));
    nif.extend(kind);
    nif.extend(0u16.to_le_bytes());
    nif.extend(words(&[28, 0, 0, 0, u32::MAX, 1, 0, 0, 2f32.to_bits(), 0]));
    nif.extend(1u16.to_le_bytes());
    nif.extend(1u16.to_le_bytes());
    nif.extend(words(&[1, 0]));
    nif
}

#[test]
fn embry_follows_each_winning_record_and_uses_the_active_seat_asset() {
    use kiln_formats::bsa::Archives;
    use kiln_formats::esm::resident;
    let profile = Profile::new();
    let placed = |tag, id, base, owner| record(tag, 0, id, &[
        field(b"DATA", &[0; 24]), field(b"NAME", &words(&[base])), field(b"XOWN", &words(&[owner])),
    ].concat());
    let game = [
        group(u32::from_le_bytes(*b"CELL"), G_TOP, &[
            record(b"CELL", 0, 0x810, &[field(b"EDID", b"RiverwoodSleepingGiantInn"), field(b"DATA", &[1])].concat()),
            group(0x810, G_CELL_CHILDREN, &placed(b"ACHR", 0x3550c, 0x840, 0)),
        ].concat()),
        record(b"WRLD", 0, 0x3c, &field(b"EDID", b"Tamriel")),
        group(0x3c, G_WORLD_CHILDREN, &record(b"CELL", 0, 0x811, &[])),
        record(b"NPC_", 0, 0x840, &[]),
        record(b"FACT", 0, 0x71, &[]),
    ].concat();
    let small = [
        record(b"RACE", 0, 0x0100_0841, &[field(b"MNAM", &[]), field(b"ANAM", b"skeleton.nif")].concat()),
        record(b"OTFT", 0, 0x0100_0842, &field(b"INAM", &words(&[0x0100_0843]))),
        record(b"ARMO", 0, 0x0100_0843, &field(b"MODL", &words(&[0x0100_0844]))),
        record(b"ARMA", 0, 0x0100_0844, &[]),
        record(b"FURN", 0, 0x0100_0845, &field(b"MODL", b"old.nif")),
        record(b"PACK", 0, 0x0100_0846, &[]),
        record(b"PACK", 0, 0x0100_0847, &[
            field(b"EDID", b"Sandbox"), field(b"XNAM", &[]), field(b"PNAM", b"Sandbox"),
        ].concat()),
        record(b"IDLM", 0, 0x0100_0848, &field(b"IDLA", &words(&[0x0100_0849]))),
        record(b"IDLE", 0, 0x0100_0849, &field(b"ENAM", b"old")),
    ].concat();
    let pkg = |id, slot| record(b"PACK", 0, id, &[
        field(b"EDID", b"visit"), field(b"PSDT", &[255, 255, 0, 12, 0, 0, 0, 0, 1, 0, 0, 0]),
        field(b"PKCU", &words(&[2, 0x847])), field(b"PLDT", &words(&[0, 0x851, 64])),
        field(b"CNAM", &[1]), field(b"UNAM", &[0]), field(b"UNAM", &[slot]),
    ].concat());
    let late = [
        group(0x0100_0810, G_CELL_CHILDREN, &[
            placed(b"ACHR", 0x0103_550c, 0x0100_0840, 0),
            placed(b"REFR", 0x851, 0x845, 0x71), // game faction owns the seat, also the package anchor
            placed(b"REFR", 0x852, 0x848, 0x0100_0840), // NPC-owned idle
        ].concat()),
        record(b"NPC_", 0, 0x0100_0840, &[
            field(b"EDID", b"Embry"), field(b"ACBS", &words(&[0])), field(b"NAM7", &words(&[50f32.to_bits()])),
            field(b"RNAM", &words(&[0x841])), field(b"DOFT", &words(&[0x842])),
            field(b"SNAM", &words(&[0x0200_0071, 1])), field(b"PKID", &words(&[0x846])),
            field(b"PKID", &words(&[0x84a])), field(b"PKID", &words(&[0x0200_084b])),
        ].concat()),
        record(b"ARMA", 0, 0x844, &[field(b"RNAM", &words(&[0x841])), field(b"MOD2", b"wear.nif")].concat()),
        record(b"FURN", 0, 0x845, &[field(b"MODL", b"chair.nif"), field(b"FNPR", &[1, 0]), field(b"MNAM", &words(&[1]))].concat()),
        pkg(0x846, 6), pkg(0x84a, 5), pkg(0x0200_084b, 6), record(b"IDLE", 0, 0x849, &field(b"ENAM", b"new")),
    ].concat();
    let index = patched(&profile, &game, &small, &late);
    let actor = resident::embry_merged(&index).unwrap();
    assert_eq!((actor.form, actor.home.cell, actor.race, actor.outfit), (0x840, 0x810, 0xfe00_0841, 0xfe00_0842));
    assert_eq!(actor.skeleton, "skeleton.nif");
    assert_eq!(actor.model_paths, ["wear.nif"]);
    let chair = &actor.packages[0];
    assert_eq!((chair.form, chair.anchor.form), (0xfe00_0846, 0xfe00_0851));
    assert_eq!(chair.interaction.unwrap().base, 0xfe00_0845);
    assert_eq!(actor.packages[1].idle_events, ["new"]);
    let added = index.order().form("Late.esp", 0x84b).unwrap().global;
    assert_eq!(actor.packages[2].form, added);
    let meshes = profile.0.join("Data/Meshes");
    std::fs::create_dir(&meshes).unwrap();
    std::fs::write(meshes.join("chair.nif"), chair_nif()).unwrap();
    let assets = Archives::from_load_order(index.order()).unwrap();
    assert_eq!(chair.seat_merged(&assets, &index).unwrap().unwrap().pos, [0., 0., 2.]);
}

#[test]
fn caller_shares_the_retained_game_master_without_reopening_it() {
    let profile = Profile::new();
    let original = field(b"EDID", b"original");
    profile.plugin("Skyrim.esm", 1, &[], &record(b"GLOB", 0, 0x801, &original));
    let index = MergedIndex::build(&profile.order("")).unwrap();
    drop(profile);

    let master = index.plugin("SKYRIM.ESM").unwrap();
    let rec = index.get(0x801).unwrap();
    let data = master.record_data(&rec.header).unwrap();
    assert_eq!(data.as_ref(), original);
    assert_eq!(data.as_ptr(), index.data(rec).unwrap().as_ptr());
    assert!(index.plugin("Inactive.esp").is_none());
}

#[test]
fn retained_payload_is_bounded_and_survives_replacing_the_source() {
    let profile = Profile::new();
    let original = field(b"EDID", b"original");
    profile.plugin("Skyrim.esm", 1, &[], &record(b"GLOB", 0, 0x801, &original));
    let index = MergedIndex::build(&profile.order("")).unwrap();
    profile.plugin("Skyrim.esm", 1, &[], &[]);
    let mut rec = *index.get(0x801).unwrap();
    assert_eq!(index.data(&rec).unwrap().as_ref(), original);
    rec.header.size = u32::MAX;
    assert!(index.data(&rec).is_err());
    rec.header.offset = usize::MAX;
    assert!(index.data(&rec).is_err());
}

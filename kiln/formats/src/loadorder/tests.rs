use super::*;

fn header(name: &str, flags: u32, masters: &[&str]) -> (Header, bool) {
    (
        Header {
            name: name.into(),
            flags,
            version: 1.71,
            masters: masters.iter().map(|s| s.to_string()).collect(),
        },
        name == "Skyrim.esm",
    )
}

#[test]
fn config_uses_ccc_order_and_only_starred_profile_entries() {
    let names: Vec<_> = active_names(
        "\u{feff}B.esl\r\n# note\nA.esm\n",
        "# comment\r\nOff.esp\r\n*Z.esp\n*Y.esp",
    )
    .skip(5)
    .collect();
    assert_eq!(
        names,
        [("B.esl", true), ("A.esm", true), ("Z.esp", false), ("Y.esp", false)]
    );
    assert_eq!(windows_1252(b"Test\x96mod"), "Test–mod");
}

#[test]
fn compact_slots_do_not_change_precedence_or_master_indices() {
    let order = LoadOrder::assemble(
        Path::new(""),
        vec![
            header("Skyrim.esm", 1, &[]),
            header("Last.esp", 0, &["Small.esl", "Hoisted.esp", "Skyrim.esm"]),
            header("First.esm", 0, &["hoisted.ESP"]),
            header("Small.esl", 0, &["Skyrim.esm"]),
            header("LightMaster.ESP", 0x201, &["Skyrim.esm"]),
            header("Hoisted.esp", 0, &[]),
            header("SmallPatch.esp", 0x200, &["Small.esl"]),
        ],
    )
    .unwrap();
    let entries: Vec<_> = order
        .plugins()
        .iter()
        .map(|p| (p.header.name.as_str(), p.prefix))
        .collect();
    use Prefix::{Full, Light};
    assert_eq!(
        entries,
        [
            ("Skyrim.esm", Full(0)),
            ("Hoisted.esp", Full(1)),
            ("First.esm", Full(2)),
            ("Small.esl", Light(0)),
            ("LightMaster.ESP", Light(1)),
            ("Last.esp", Full(3)),
            ("SmallPatch.esp", Light(2)),
        ]
    );
    let id = |raw| order.resolve(5, raw).unwrap().unwrap().global;
    assert_eq!(id(0x0000_0abc), 0xfe00_0abc); // full ESP overriding a light master
    assert_eq!(id(0x0100_0abc), 0x0100_0abc);
    assert_eq!(id(0x0223_4567), 0x0023_4567);
    assert_eq!(id(0x0323_4567), 0x0323_4567);
    assert!(order.resolve(5, 0).unwrap().is_none());
    assert!(order.resolve(5, 0x0000_1000).is_err());
    assert_eq!(id(0x0400_0abc), 0x0300_0abc);
}

#[test]
fn old_header_redirects_low_object_ids_to_the_game_master() {
    let mut old = header("Old.esl", 0x201, &["Skyrim.esm"]);
    old.0.version = 1.70;
    let mut old_solo = header("OldSolo.esl", 0x201, &[]);
    old_solo.0.version = 1.70;
    let order = LoadOrder::assemble(
        Path::new(""),
        vec![
            header("Skyrim.esm", 1, &[]),
            old,
            header("New.esl", 0x201, &["Skyrim.esm"]),
            old_solo,
            header("NewSolo.esl", 0x201, &[]),
        ],
    )
    .unwrap();
    assert_eq!(order.resolve(1, 0x0100_003c).unwrap().unwrap().global, 0x3c);
    assert_eq!(order.resolve(2, 0x0100_003c).unwrap().unwrap().global, 0xfe00_103c);
    assert_eq!(order.resolve(2, 0x0000_003c).unwrap().unwrap().plugin, "Skyrim.esm");
    for (contributor, entry) in order.plugins().iter().enumerate().skip(1) {
        let name = &entry.header.name;
        let self_slot = (entry.header.masters.len() as u32) << 24;
        for local in [0x14, 0x7ff, 0x800] {
            let decoded = order.resolve(contributor, self_slot | local).unwrap().unwrap();
            let named = order.form(name, local).unwrap();
            assert_eq!(named, decoded, "{name} object {local:06x}");
            let expected_owner = if local >= 0x800 || name == "New.esl" { name.as_str() } else { "Skyrim.esm" };
            assert_eq!(named.plugin, expected_owner);
            let saved = order.identity(named.global).unwrap();
            assert_eq!(saved, decoded.identity());
            assert_eq!(saved.global(&order).unwrap(), decoded.global);
        }
    }
}

#[test]
fn a_low_id_injected_by_a_newer_supplier_keeps_its_saved_owner() {
    let mut old = header("Old.esm", 1, &["Skyrim.esm"]);
    old.0.version = 1.70;
    let order = LoadOrder::assemble(Path::new(""), vec![
        header("Skyrim.esm", 1, &[]), old, header("New.esp", 0, &["Skyrim.esm", "Old.esm"]),
    ]).unwrap();
    let injected = order.resolve(2, 0x0100_0014).unwrap().unwrap();
    assert_eq!(injected.plugin, "Old.esm");
    let saved = order.identity(injected.global).unwrap();
    assert_eq!(saved, FormId::new("Old.esm", 0x14));
    assert_eq!(saved.global(&order).unwrap(), injected.global);
    assert_eq!(order.form("Old.esm", 0x14).unwrap().plugin, "Skyrim.esm");
}

#[test]
fn durable_identity_derives_its_slot_again_after_reordering() {
    let order = |before| {
        let mut files = vec![header("Skyrim.esm", 1, &[])];
        if before {
            files.push(header("Earlier.esl", 0x201, &["Skyrim.esm"]));
        }
        files.push(header("Small.esl", 0x201, &["Skyrim.esm"]));
        LoadOrder::assemble(Path::new(""), files).unwrap()
    };
    let (first, second) = (order(false), order(true));
    let form = first.form("Small.esl", 0x81e).unwrap();
    let identity = form.identity();
    assert_eq!(identity, FormId::new("SMALL.ESL", 0x81e));
    let global = identity.global(&second).unwrap();
    assert_eq!(global, second.form("Small.esl", 0x81e).unwrap().global);
    assert_ne!(global, form.global);
}

#[test]
fn missing_late_and_circular_masters_have_diagnostics() {
    for (files, problem) in [
        (
            vec![header("Patch.esp", 0, &["Absent.esl"])],
            "missing or inactive Absent.esl",
        ),
        (
            vec![header("Patch.esp", 0, &["Later.esp"]), header("Later.esp", 0, &[])],
            "later plugin Later.esp",
        ),
        (
            vec![header("A.esm", 0, &["B.esm"]), header("B.esm", 0, &["A.esm"])],
            "cyclic dependency",
        ),
    ] {
        let all = std::iter::once(header("Skyrim.esm", 1, &[])).chain(files).collect();
        assert!(LoadOrder::assemble(Path::new(""), all).unwrap_err().0.contains(problem));
    }
}

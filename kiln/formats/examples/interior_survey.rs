//! Survey the two Riverwood stops in the installed base master.

use kiln_formats::{bsa::Archives, esm::{interior::Teleport, Index, Plugin}};
use std::{env, error::Error, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let data = PathBuf::from(env::args_os().nth(1).ok_or("pass the Skyrim Data directory")?);
    let p = Plugin::open(&data.join("Skyrim.esm"))?;
    let ix = Index::build(&p)?;
    let items = ix.item_names(&Archives::open_data_dir(&data)?, &data, &p)?;
    let tamriel = ix.world_by_edid["Tamriel"];
    let persistent = Index::references(&p, ix.persistent[&tamriel])?;
    for (name, expected_id, doors) in [
        ("RiverwoodRiverwoodTrader", 0x133c9, &TRADER[..]),
        ("RiverwoodSleepingGiantInn", 0x133c6, &INN[..]),
    ] {
        let id = ix.interior_by_edid[name];
        assert_eq!(id, expected_id, "{name}");
        let refs = Index::references(&p, ix.interiors[&id].children.ok_or("missing interior group")?)?;
        let item_refs: Vec<_> = refs.iter().filter(|r| items.contains_key(&r.base)).collect();
        let light = ix.interior_lighting(&p, id)?;
        assert_eq!(light.template, Some(0xa1196), "{name} lighting template");
        assert_eq!(light.ambient, [45, 48, 48], "{name} ambient");
        assert_eq!(light.directional, [65, 70, 80], "{name} inherited directional color");
        assert_eq!(light.rotation, [0, 150], "{name} local rotation");
        assert_eq!(light.directional_fade, 0.0, "{name} local fade");
        println!("{name} {id:08x}: {} references, {} named item placements, {:?}",
            refs.len(), item_refs.len(), light);
        assert_eq!(refs.iter().filter(|r| r.teleport.is_some()).count(), doors.len(), "{name} teleport count");
        for door in doors {
            let inside = refs.iter().find(|r| r.form == door.inside).ok_or("missing expected interior door")?;
            let exit = inside.teleport.ok_or("interior door has no XTEL")?;
            let outside = persistent.iter().find(|r| r.form == exit.door).ok_or("missing Tamriel door")?;
            let entry = outside.teleport.filter(|t| t.door == inside.form).ok_or("no reciprocal XTEL")?;
            assert_eq!(outside.form, door.outside, "{name} exterior door");
            marker(entry, door.entry);
            marker(exit, door.exit);
            let item = item_refs.iter().find(|r| r.form == door.item.0).ok_or("missing expected item")?;
            assert_eq!(item.base, door.item.1, "{name} item base");
            assert_eq!(items[&item.base], door.item.2, "{name} item FULL");
            println!("  Tamriel {:08x} {:?} -> cell {:08x} {:?}, arrival {:?}, return {:?}",
                outside.form, outside.pos, inside.form, inside.pos, entry, exit);
            println!("  {} (ref {:08x}, base {:08x}, count {}, pos {:?})",
                items[&item.base], item.form, item.base, item.count, item.pos);
        }
    }
    Ok(())
}

struct Pair {
    inside: u32,
    outside: u32,
    entry: [f32; 4], // xyz in game units and yaw in radians
    exit: [f32; 4],
    item: (u32, u32, &'static str),
}

const TRADER: [Pair; 2] = [
    Pair {
        inside: 0x133e9, outside: 0x1341f, item: (0x5c002, 0x13982, "Iron Mace"),
        entry: [-190.7488, -472.0914, 0.0, 0.24159744], exit: [21949.959, -45679.828, -118.2727, -0.7834056],
    },
    Pair {
        inside: 0x70e68, outside: 0x70e69, item: (0x5abdc, 0x12fea, "Basket"),
        entry: [-196.9988, -403.1861, 240.7732, 0.041598815], exit: [21953.832, -45643.793, 105.0174, -0.8187976],
    },
];
const INN: [Pair; 1] = [Pair {
    inside: 0x13419, outside: 0x13424, item: (0x60189, 0x319e3, "Tankard"),
    entry: [-250.3426, -360.3993, 0.0, -0.008405585], exit: [23259.771, -44476.164, -8.2548, -0.84180164],
}];

fn marker(marker: Teleport, expected: [f32; 4]) {
    for (v, e) in marker.pos.iter().zip(expected) {
        assert!((v-e).abs() < 0.01, "door {:08x}: expected {expected:?}, got {marker:?}", marker.door);
    }
    assert_eq!(marker.rot[..2], [0.0, 0.0], "door {:08x} pitch/roll", marker.door);
    assert!((marker.rot[2] - expected[3]).abs() < 0.00001, "door {:08x} yaw", marker.door);
}

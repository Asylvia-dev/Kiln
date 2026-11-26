//! Read the active Skyrim SE profile and reproduce the installed official-record survey.
use kiln_formats::bin::latin1;
use kiln_formats::esm::{subrecords, REC_DELETED};
use kiln_formats::loadorder::{History, LoadOrder, Version};
use std::collections::HashMap;
use std::error::Error;
use std::path::PathBuf;

const GAME: &str = "Skyrim.esm";
const UPDATE: &str = "Update.esm";
const DAWN: &str = "Dawnguard.esm";
const CURIOS: &str = "ccBGSSSE037-Curios.esl";
const TEMPER: u32 = 0x0010_e0fb;
const TAMRIEL: u32 = 0x0000_003c;
const DIMHOLLOW: u32 = 0x0000_8ff1;
const LAMP_BASE: u32 = 0x0003_e62f;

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

fn survey(order: &LoadOrder) -> Result<()> {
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
    Ok(())
}

fn main() -> Result<()> {
    let data = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: loadorder_probe <Skyrim Data>")?;
    let order = LoadOrder::open(&data)?;
    print_order(&order);
    survey(&order)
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
        survey(&installed()?)
    }
}

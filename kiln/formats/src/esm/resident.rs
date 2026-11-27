//! Embry's ordinary Riverwood packages in Skyrim.esm. Layouts follow xEdit's
//! Core/wbDefinitionsTES5.pas (PACK, OTFT, ARMA, FURN and IDLM).

use super::{
    err, f32_of, sub, subrecords, u32_of, EsmError, Index, Item, MergedIndex, Plugin, RecHeader, G_TOP, REC_DELETED, REC_DISABLED,
    REC_IGNORED,
};
use crate::bin::latin1;
use crate::{bsa::{Archives, Assets}, nif};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

const EMBRY_REF: u32 = 0x3550c;
type Fields<'a> = [([u8; 4], &'a [u8])];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    pub form: u32,
    pub base: u32,
    /// The owning CELL group (persistent references can belong to a world's persistent CELL).
    pub cell: u32,
    pub world: Option<u32>,
    /// Native game units, Z up and clockwise rotation in radians.
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub scale: f32,
}

#[derive(Debug, PartialEq)]
pub struct Package {
    pub form: u32,
    pub editor_id: String,
    pub template: String,
    /// Procedure tree PNAM leaves in file order, including conditional branches.
    pub procedures: Vec<String>,
    pub hour: Option<u8>,
    pub minute: u8,
    pub duration_minutes: u32,
    pub anchor: Marker,
    pub radius: u32,
    /// Eligible furniture or idle marker within the authored search, if one exists.
    pub interaction: Option<Marker>,
    /// IDLM.IDLA -> IDLE.ENAM, in record order.
    pub idle_events: Vec<String>,
    seat_mask: u32,
}

impl Package {
    /// The enabled SIT slot nearest the package anchor, at the seat's model height.
    pub fn seat(&self, archives: &Archives, index: &Index) -> Result<Option<Marker>, EsmError> {
        self.seat_position(&index.models, |p| archives.read(p), None)
    }

    /// A standing capsule tangent to the furniture's outermost vertex on the allowed entry
    /// side, facing the chosen slot. All distances are native Skyrim units.
    pub fn seat_approach(&self, archives: &Archives, index: &Index, radius: f32) -> Result<Option<Marker>, EsmError> {
        if !radius.is_finite() || radius < 0. {
            return err("resident: invalid approach radius".into());
        }
        self.seat_position(&index.models, |p| archives.read(p), Some(radius))
    }

    /// Resolve the winning furniture model through the active loose-file and archive view.
    pub fn seat_merged(&self, assets: &Assets, index: &MergedIndex) -> Result<Option<Marker>, EsmError> {
        self.seat_position(index.models(), |p| assets.read(p), None)
    }

    pub fn seat_approach_merged(&self, assets: &Assets, index: &MergedIndex, radius: f32) -> Result<Option<Marker>, EsmError> {
        if !radius.is_finite() || radius < 0. {
            return err("resident: invalid approach radius".into());
        }
        self.seat_position(index.models(), |p| assets.read(p), Some(radius))
    }

    fn seat_position(
        &self,
        models: &HashMap<u32, String>,
        read: impl FnOnce(&str) -> std::io::Result<Option<Vec<u8>>>,
        radius: Option<f32>,
    ) -> Result<Option<Marker>, EsmError> {
        let Some(marker) = self.interaction.filter(|_| self.seat_mask != 0) else {
            return Ok(None);
        };
        let model = models.get(&marker.base).ok_or_else(|| EsmError("resident: missing seat model".into()))?;
        let bytes = read(&format!(r"Meshes\{model}"))
            .map_err(|e| EsmError(e.to_string()))?
            .ok_or_else(|| EsmError(format!("resident: missing {model}")))?;
        let slots = nif::furniture_slots(&bytes).map_err(|e| EsmError(format!("{model}: {e}")))?;
        if marker.rot[0] != 0. || marker.rot[1] != 0. {
            return err(format!("resident: tilted seat {model}"));
        }
        let (sin, cos) = (-marker.rot[2]).sin_cos();
        let mut nearest = None;
        for (i, slot) in slots.iter().enumerate() {
            if i >= 24 || self.seat_mask & (1 << i) == 0 || slot.animation != 1 || slot.entries == 0 {
                continue;
            }
            let [x, y, z] = slot.offset.map(|x| x * marker.scale);
            let pos = [marker.pos[0] + cos * x - sin * y, marker.pos[1] + sin * x + cos * y, marker.pos[2] + z];
            let d2 = distance_squared(pos, self.anchor.pos);
            if nearest.is_none_or(|(d, _, _)| d2 < d) {
                nearest = Some((d2, slot, Marker { pos, rot: [0., 0., marker.rot[2] - slot.heading], ..marker }));
            }
        }
        let (_, slot, seat) = nearest.ok_or_else(|| EsmError(format!("resident: no enabled seat slot in {model}")))?;
        let Some(radius) = radius else {
            return Ok(Some(seat));
        };
        let mesh = nif::parse(&bytes).map_err(|e| EsmError(format!("{model}: {e}")))?;
        // Front, behind, right and left, relative to a seat facing +Y at zero heading.
        use std::f32::consts::{FRAC_PI_2, PI};
        let mut best = None;
        for (bit, turn) in [(1, 0.), (2, PI), (4, FRAC_PI_2), (8, -FRAC_PI_2)] {
            if slot.entries & bit == 0 {
                continue;
            }
            let (dx, dy) = (turn - slot.heading).sin_cos();
            let mut edge = f32::NEG_INFINITY;
            let mut floor = f32::INFINITY;
            for vertex in mesh.shapes.iter().flat_map(|s| &s.positions) {
                edge = edge.max((vertex[0] - slot.offset[0]) * dx + (vertex[1] - slot.offset[1]) * dy);
                floor = floor.min(vertex[2]);
            }
            if !edge.is_finite() {
                return err(format!("resident: no seat geometry in {model}"));
            }
            let clearance = edge.max(0.) * marker.scale + radius;
            let (world_x, world_y) = (cos * dx - sin * dy, sin * dx + cos * dy);
            let pos = [
                seat.pos[0] + world_x * clearance,
                seat.pos[1] + world_y * clearance,
                marker.pos[2] + floor * marker.scale,
            ];
            let d2 = distance_squared(pos, self.anchor.pos);
            if best.is_none_or(|(d, _)| d2 < d) {
                best = Some((d2, Marker { pos, rot: [0., 0., (-world_x).atan2(-world_y)], ..marker }));
            }
        }
        best.map(|(_, m)| Some(m)).ok_or_else(|| EsmError(format!("resident: no standing entry on {model}")))
    }
}

fn distance_squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}

#[derive(Debug, PartialEq)]
pub struct Resident {
    pub form: u32,
    pub editor_id: String,
    pub home: Marker,
    pub race: u32,
    pub outfit: u32,
    pub female: bool,
    pub weight: f32,
    pub skeleton: String,
    pub model_paths: Vec<String>,
    /// NPC_.PKID order determines precedence when time windows overlap.
    pub packages: Vec<Package>,
}

fn required<'a>(s: &'a Fields<'a>, tag: &[u8; 4]) -> Result<&'a [u8], EsmError> {
    sub(s, tag).ok_or_else(|| EsmError(format!("resident: missing {}", latin1(tag))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn check_inn_beds(p: &Plugin, index: &Index, sleep: &Package) {
        let db = Records::read(p).unwrap();
        let (start, end) = index.interiors[&sleep.anchor.cell].children.unwrap();
        let mut furniture = 0;
        let mut beds = Vec::new();
        // Audit every placement independent of the resident's enable/ownership filters.
        // FURN.MNAM bit 31 is the separate "Has Sleep Marker" flag.
        p.walk(start, end, &mut |item| {
            if let Item::Record(h) = item {
                if &h.tag != b"REFR" { return false; }
                let bytes = p.record_data(h).unwrap();
                let fields = subrecords(&bytes);
                let base = id(&fields, b"NAME").unwrap();
                if index.base_tag.get(&base) != Some(b"FURN") { return false; }
                furniture += 1;
                let base_data = db.data(base, b"FURN").unwrap();
                let marker_flags = id(&subrecords(&base_data), b"MNAM").unwrap();
                if marker_flags & (1 << 31) != 0 {
                    let pose = required(&fields, b"DATA").unwrap();
                    let pos = [f32_of(pose, 0), f32_of(pose, 1), f32_of(pose, 2)];
                    let distance = distance_squared(pos, sleep.anchor.pos).sqrt();
                    assert!(distance > sleep.radius as f32);
                    assert!(sub(&fields, b"XESP").is_none() && sub(&fields, b"XGLB").is_none());
                    beds.push((h.form, base, id(&fields, b"XOWN").unwrap(), distance.round() as u32));
                }
            }
            true
        }).unwrap();
        beds.sort_unstable();
        assert_eq!(furniture, 25);
        assert_eq!(beds, [(0x539db, 0x3b420, 0x35d44, 1357), (0x5eda7, 0x3b41e, 0x35d44, 1142),
            (0x93bdc, 0x6b36b, 0x13478, 1019)]);
    }

    #[test]
    #[ignore = "requires the player's Skyrim.esm"]
    fn installed_embry() {
        let data = std::env::var_os("SKYRIM_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("E:/SteamLibrary/steamapps/common/Skyrim Special Edition/Data"));
        let p = Plugin::open(&data.join("Skyrim.esm")).unwrap();
        let mut timescale = None;
        p.walk(0, p.data.len(), &mut |item| match *item {
            Item::Group { label, .. } => &label == b"GLOB",
            Item::Record(h) => {
                if h.form == 0x3a && &h.tag == b"GLOB" {
                    let data = p.record_data(&h).unwrap();
                    let fields = subrecords(&data);
                    assert_eq!(name(&fields).unwrap(), "TimeScale");
                    timescale = Some(f32_of(required(&fields, b"FLTV").unwrap(), 0));
                }
                false
            }
        }).unwrap();
        assert_eq!(timescale, Some(20.0));
        let index = Index::build(&p).unwrap();
        let resident = embry(&p, &index).unwrap();
        assert_eq!(
            (resident.form, resident.home.cell, resident.race, resident.outfit),
            (0x3550b, 0x133c6, 0x13746, 0xb0108)
        );
        assert_eq!(resident.model_paths.len(), 3);
        check_inn_beds(&p, &index, &resident.packages[0]);
        let actual = resident
            .packages
            .iter()
            .map(|p| (p.form, p.hour, p.duration_minutes, p.anchor.form, p.interaction.map(|v| v.form)))
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            [
                (0x8afc3, Some(0), 420, EMBRY_REF, None),
                (0x8afc5, Some(7), 60, 0x8afc4, Some(0x9dce5)),
                (0x8afc2, Some(17), 480, EMBRY_REF, Some(0x9dcf9)),
                (0x8b827, Some(8), 540, 0x8b823, Some(0x8b82f)),
                (0x35535, None, 0, 0x8b829, None),
            ]
        );
        assert_eq!(resident.packages[3].idle_events[0], "idle_A_sway_fastTrans");
        let archives = Archives::open_data_dir(&data).unwrap();
        let seat = |package: usize| resident.packages[package].seat(&archives, &index).unwrap().unwrap().pos;
        assert!(distance_squared(seat(1), [-228.2342, 271.0580, 33.84065]) < 0.0001);
        assert!(distance_squared(seat(2), [-64.7998, 163.5818, 34.24232]) < 0.0001);
        // Independent mesh survey: rear bench edge local Y=102.19476, front chair edge
        // local Y=29.31000. The chair back rises on the opposite side, Y=-28.0..-18.1.
        for (i, expected) in [(1, [-228.2342, 226.8632, 0.01425]), (2, [-82.5200, 113.7418, 0.40168])] {
            let entry = resident.packages[i].seat_approach(&archives, &index, 28.).unwrap().unwrap();
            assert!(distance_squared(entry.pos, expected) < 0.0001);
            let seat = seat(i);
            let direction = (seat[0] - entry.pos[0]).atan2(seat[1] - entry.pos[1]);
            assert!((entry.rot[2] - direction).cos() > 0.99999);
        }
    }
}

fn word(v: &[u8]) -> Result<u32, EsmError> {
    u32_of(v).ok_or_else(|| EsmError("resident: short 32-bit value".into()))
}

fn id(s: &Fields, tag: &[u8; 4]) -> Result<u32, EsmError> {
    word(required(s, tag)?)
}
fn name(s: &Fields) -> Result<String, EsmError> {
    Ok(latin1(required(s, b"EDID")?))
}

enum Records<'a> {
    Single { p: &'a Plugin, heads: HashMap<u32, RecHeader> },
    Merged(&'a MergedIndex),
}

impl<'a> Records<'a> {
    fn read(p: &'a Plugin) -> Result<Self, EsmError> {
        let mut heads = HashMap::new();
        p.walk(0, p.data.len(), &mut |item| match *item {
            Item::Group { kind: G_TOP, label, .. } => matches!(
                &label,
                b"NPC_" | b"RACE" | b"OTFT" | b"ARMO" | b"ARMA" | b"PACK" | b"FURN" | b"IDLM" | b"IDLE"
            ),
            Item::Record(h) => {
                if h.flags & (REC_DELETED | REC_IGNORED) == 0 {
                    heads.insert(h.form, h);
                }
                false
            }
            _ => false,
        })?;
        Ok(Self::Single { p, heads })
    }

    fn tag(&self, form: u32) -> Option<[u8; 4]> {
        match self {
            Self::Single { heads, .. } => heads.get(&form).map(|h| h.tag),
            Self::Merged(index) => index.get(form).filter(|r| r.header.flags & REC_DELETED == 0).map(|r| r.header.tag),
        }
    }

    fn data(&self, form: u32, tag: &[u8; 4]) -> Result<Cow<'_, [u8]>, EsmError> {
        let missing = || EsmError(format!("resident: missing {} {form:08x}", latin1(tag)));
        match self {
            Self::Single { p, heads } => p.record_data(heads.get(&form).filter(|h| &h.tag == tag).ok_or_else(missing)?),
            Self::Merged(index) => index.data(index.get(form)
                .filter(|r| &r.header.tag == tag && r.header.flags & REC_DELETED == 0).ok_or_else(missing)?),
        }
    }

    fn link(&self, supplier: u32, raw: u32) -> Result<u32, EsmError> {
        match self {
            Self::Single { .. } => Ok(raw),
            Self::Merged(index) => index.link(index.get(supplier).ok_or_else(|| EsmError(format!("missing record {supplier:08x}")))?, raw),
        }
    }

    fn outfit(&self, outfit: u32, race: u32, female: bool) -> Result<Vec<String>, EsmError> {
        let data = self.data(outfit, b"OTFT")?;
        let f = subrecords(&data);
        let items = required(&f, b"INAM")?;
        if items.len() % 4 != 0 {
            return err("resident: partial outfit form".into());
        }
        let mut models = Vec::new();
        for item in items.chunks_exact(4) {
            let armor_id = self.link(outfit, word(item)?)?;
            let data = self.data(armor_id, b"ARMO")?;
            let armor = subrecords(&data);
            let before = models.len();
            for (_, addon) in armor.iter().filter(|(t, _)| t == b"MODL") {
                let addon_id = self.link(armor_id, word(addon)?)?;
                let data = self.data(addon_id, b"ARMA")?;
                let a = subrecords(&data);
                for raw in a.iter().filter(|(t, _)| matches!(t, b"RNAM" | b"MODL")).filter_map(|(_, v)| u32_of(v)) {
                    if self.link(addon_id, raw)? == race {
                        models.push(latin1(required(&a, if female { b"MOD3" } else { b"MOD2" })?));
                        break;
                    }
                }
            }
            if models.len() == before {
                return err(format!("resident: no wearable mesh for {}", name(&armor)?));
            }
        }
        Ok(models)
    }
}

#[derive(Clone, Copy)]
struct Placement {
    marker: Marker,
    owner: u32,
    rank: i32,
}

/// Only the inn, the referenced world-persistent group and the cells intersecting an actual
/// search radius are needed. No permanent additions to the world or streaming indices.
fn placements(p: &Plugin, group: (usize, usize), world: Option<u32>, out: &mut Vec<Placement>) -> Result<(), EsmError> {
    let Item::Group { label, .. } = p.item_at(group.0)? else { return err("resident: expected CELL group".into()) };
    let cell = u32::from_le_bytes(label);
    let mut result = Ok(());
    p.walk(group.0 + 24, group.1, &mut |item| {
        if let Item::Record(h) = item {
            if result.is_ok()
                && matches!(&h.tag, b"REFR" | b"ACHR")
                && h.flags & (REC_DELETED | REC_IGNORED | REC_DISABLED) == 0
            {
                result = (|| {
                    let bytes = p.record_data(h)?;
                    push_placement(h.form, cell, world, &bytes, Ok, out)
                })();
            }
        }
        true
    })?;
    result
}

fn merged_placements(index: &MergedIndex, cell: u32, out: &mut Vec<Placement>) -> Result<(), EsmError> {
    for &id in index.children(cell) {
        let rec = index.get(id).expect("indexed child");
        if matches!(&rec.header.tag, b"REFR" | b"ACHR") && rec.header.flags & REC_DISABLED == 0 {
            push_placement(id, cell, rec.world, &index.data(rec)?, |raw| index.link(rec, raw), out)?;
        }
    }
    Ok(())
}

fn push_placement(form: u32, cell: u32, world: Option<u32>, bytes: &[u8],
    link: impl Fn(u32) -> Result<u32, EsmError>, out: &mut Vec<Placement>,
) -> Result<(), EsmError> {
    let s = subrecords(bytes);
    // This slice does not evaluate conditional enable parents or ownership globals.
    if sub(&s, b"XESP").is_some() || sub(&s, b"XGLB").is_some() {
        return Ok(());
    }
    let d = required(&s, b"DATA")?;
    if d.len() != 24 {
        return err(format!("resident: invalid reference pose {:08x}", form));
    }
    let marker = Marker {
        form,
        base: link(id(&s, b"NAME")?)?,
        cell,
        world,
        scale: sub(&s, b"XSCL").map_or(1., |v| f32_of(v, 0)),
        pos: [f32_of(d, 0), f32_of(d, 1), f32_of(d, 2)],
        rot: [f32_of(d, 3), f32_of(d, 4), f32_of(d, 5)],
    };
    out.push(Placement {
        marker,
        owner: link(sub(&s, b"XOWN").and_then(u32_of).unwrap_or(0))?,
        rank: sub(&s, b"XRNK").and_then(u32_of).unwrap_or(0) as i32,
    });
    Ok(())
}

#[derive(Clone, Copy)]
enum Search {
    None,
    Bed,
    Chair,
    Sandbox { idle: bool, sit: bool },
}

fn package(db: &Records, form: u32, home: Marker, placed: &[Placement]) -> Result<(Package, Search), EsmError> {
    let data = db.data(form, b"PACK")?;
    let s = subrecords(&data);
    let schedule = required(&s, b"PSDT")?;
    if schedule.len() != 12 || schedule[..3] != [255, 255, 0] || sub(&s, b"CTDA").is_some() {
        return err(format!("resident: conditional or non-daily package {form:08x}"));
    }
    let any = |v: u8, max| -> Result<Option<u8>, EsmError> {
        match v {
            255 => Ok(None),
            n if n <= max => Ok(Some(n)),
            _ => err("resident: invalid package time".into()),
        }
    };
    let template_form = db.link(form, word(required(&s, b"PKCU")?.get(4..).unwrap_or_default())?)?;
    let template_data = db.data(template_form, b"PACK")?;
    let tree = subrecords(&template_data);
    let template = name(&tree)?;
    let procedures = tree
        .iter()
        .skip_while(|(t, _)| t != b"XNAM")
        .take_while(|(t, _)| t != b"UNAM")
        .filter(|(t, _)| t == b"PNAM")
        .map(|(_, v)| latin1(v))
        .collect::<Vec<_>>();
    if procedures.is_empty() {
        return err(format!("resident: empty procedure tree for {template}"));
    }

    // ANAM values appear in order before XNAM. The parallel UNAM array assigns each its
    // template input slot. Slot numbers can jump; the child's order differs from its template.
    let values: Vec<_> = s
        .iter()
        .skip_while(|(t, _)| t != b"PKCU")
        .take_while(|(t, _)| t != b"XNAM")
        .filter(|(t, _)| matches!(t, b"PLDT" | b"PTDA" | b"CNAM"))
        .collect();
    let slots: Vec<_> = s.iter().take_while(|(t, _)| t != b"XNAM").filter(|(t, _)| t == b"UNAM").collect();
    if slots.len() != values.len() || values.len() != id(&s, b"PKCU")? as usize {
        return err(format!("resident: incomplete input table in {form:08x}"));
    }
    let at = |slot: u8, tag: &[u8; 4]| {
        slots
            .iter()
            .position(|(_, v)| *v == [slot])
            .and_then(|i| values.get(i))
            .filter(|(t, _)| t == tag)
            .map(|(_, v)| *v)
    };
    let target_kind = |slot, expected| {
        at(slot, b"PTDA").is_some_and(|v| v.len() == 12 && u32_of(v) == Some(2) && u32_of(&v[4..]) == Some(expected))
    };
    let search = match template.as_str() {
        "Eat" if target_kind(5, 27) => Search::Chair,
        "Sleep" if target_kind(1, 26) => Search::Bed,
        "Sandbox" => Search::Sandbox { idle: at(5, b"CNAM") == Some(&[1]), sit: at(6, b"CNAM") == Some(&[1]) },
        "Patrol" => Search::None,
        _ => return err(format!("resident: unsupported {template} package inputs")),
    };
    let loc = at(0, b"PLDT")
        .or_else(|| at(0, b"PTDA"))
        .filter(|v| v.len() == 12)
        .ok_or_else(|| EsmError(format!("resident: missing target on {form:08x}")))?;
    let anchor = match word(loc)? {
        3 if sub(&s, b"PLDT").is_some() => home,
        0 => {
            let target = db.link(form, word(&loc[4..])?)?;
            placed
                .iter()
                .find(|p| p.marker.form == target)
                .map(|p| p.marker)
                .ok_or_else(|| EsmError(format!("resident: missing package reference {target:08x}")))?
        }
        n => return err(format!("resident: unsupported location {n} on {form:08x}")),
    };
    Ok((
        Package {
            form,
            editor_id: name(&s)?,
            template,
            procedures,
            hour: any(schedule[3], 23)?,
            minute: any(schedule[4], 59)?.unwrap_or(0),
            duration_minutes: word(&schedule[8..])?,
            anchor,
            radius: word(&loc[8..])?,
            interaction: None,
            idle_events: Vec::new(),
            seat_mask: 0,
        },
        search,
    ))
}

fn find_interaction(
    db: &Records,
    pkg: &mut Package,
    search: Search,
    placed: &[Placement],
    npc: u32,
    factions: &HashMap<u32, i32>,
) -> Result<(), EsmError> {
    if matches!(search, Search::None) {
        return Ok(());
    }
    let mut best = None;
    for &Placement { marker, owner, rank } in placed {
        if marker.world != pkg.anchor.world
            || (marker.world.is_none() && marker.cell != pkg.anchor.cell)
            || (owner != 0 && owner != npc && !factions.get(&owner).is_some_and(|r| *r >= rank))
        {
            continue;
        }
        let d2 = distance_squared(marker.pos, pkg.anchor.pos);
        if !(d2 <= (pkg.radius as f32).powi(2)) {
            continue;
        }
        let Some(tag) = db.tag(marker.base) else { continue };
        let priority = match (&tag, search) {
            (b"IDLM", Search::Sandbox { idle: true, .. }) => 0,
            (b"FURN", Search::Chair | Search::Bed | Search::Sandbox { sit: true, .. }) => {
                let desired = if matches!(search, Search::Bed) { 2u16 } else { 1u16 };
                let data = db.data(marker.base, b"FURN")?;
                if !subrecords(&data).iter().any(|(t, v)| t == b"FNPR" && v.starts_with(&desired.to_le_bytes())) {
                    continue;
                }
                1
            }
            _ => continue,
        };
        // Prefer an authored idle before ordinary seats; ties are stable across file iteration.
        let key = (priority, d2.to_bits(), marker.form);
        if best.is_none_or(|(old, _)| key < old) {
            best = Some((key, marker));
        }
    }
    if let Some((_, marker)) = best {
        pkg.interaction = Some(marker);
        if db.tag(marker.base) == Some(*b"FURN") && !matches!(search, Search::Bed) {
            let data = db.data(marker.base, b"FURN")?;
            pkg.seat_mask = id(&subrecords(&data), b"MNAM")? & 0x00ff_ffff;
        }
        if db.tag(marker.base) == Some(*b"IDLM") {
            let data = db.data(marker.base, b"IDLM")?;
            let s = subrecords(&data);
            let list = required(&s, b"IDLA")?;
            if list.len() % 4 != 0 {
                return err("resident: partial idle form".into());
            }
            for idle in list.chunks_exact(4) {
                let data = db.data(db.link(marker.base, word(idle)?)?, b"IDLE")?;
                pkg.idle_events.push(latin1(required(&subrecords(&data), b"ENAM")?));
            }
        }
    }
    Ok(())
}

pub fn embry(p: &Plugin, index: &Index) -> Result<Resident, EsmError> {
    read_embry(Records::read(p)?, index)
}

/// Read Embry's placements, equipment and packages from live winners.
pub fn embry_merged(index: &MergedIndex) -> Result<Resident, EsmError> {
    read_embry(Records::Merged(index), &index.index)
}

fn read_embry(db: Records, index: &Index) -> Result<Resident, EsmError> {
    let inn = index
        .interior_by_edid
        .get("RiverwoodSleepingGiantInn")
        .and_then(|i| index.interiors.get(i))
        .ok_or_else(|| EsmError("resident: missing Sleeping Giant Inn".into()))?;
    let world = *index.world_by_edid.get("Tamriel").ok_or_else(|| EsmError("resident: missing Tamriel".into()))?;
    let mut placed = Vec::new();
    match &db {
        Records::Single { p, .. } => placements(p, inn.children.ok_or_else(|| EsmError("resident: missing Sleeping Giant Inn".into()))?, None, &mut placed)?,
        Records::Merged(index) => merged_placements(index, inn.form, &mut placed)?,
    }
    let home = placed
        .iter()
        .find(|p| p.marker.form == EMBRY_REF)
        .map(|p| p.marker)
        .ok_or_else(|| EsmError("resident: missing Embry's placed actor".into()))?;
    let missing = || EsmError("resident: missing Tamriel persistent cell".into());
    match &db {
        Records::Single { p, .. } => placements(p, *index.persistent.get(&world).ok_or_else(missing)?, Some(world), &mut placed)?,
        Records::Merged(index) => merged_placements(index, *index.persistent_cells.get(&world).ok_or_else(missing)?, &mut placed)?,
    }
    let data = db.data(home.base, b"NPC_")?;
    let s = subrecords(&data);
    let female = id(&s, b"ACBS")? & 1 != 0;
    let weight = f32::from_bits(id(&s, b"NAM7")?);
    let race = db.link(home.base, id(&s, b"RNAM")?)?;
    let outfit = db.link(home.base, id(&s, b"DOFT")?)?;
    let race_data = db.data(race, b"RACE")?;
    let race_fields = subrecords(&race_data);
    let skeleton = race_fields
        .windows(2)
        .find(|a| a[0].0 == *if female { b"FNAM" } else { b"MNAM" } && a[1].0 == *b"ANAM")
        .map(|a| latin1(a[1].1))
        .ok_or_else(|| EsmError("resident: race missing sex-specific skeleton".into()))?;
    let mut factions = HashMap::new();
    for (_, v) in s.iter().filter(|(t, _)| t == b"SNAM") {
        factions
            .insert(db.link(home.base, word(v)?)?, *v.get(4).ok_or_else(|| EsmError("resident: missing faction rank".into()))? as i8 as i32);
    }
    let mut packages = Vec::new();
    let mut visited = HashSet::new();
    for (_, v) in s.iter().filter(|(t, _)| t == b"PKID") {
        let (mut pkg, search) = package(&db, db.link(home.base, word(v)?)?, home, &placed)?;
        if let Some(world) = pkg.anchor.world {
            let radius = pkg.radius as f32;
            let cells =
                |center: f32| ((center - radius) / 4096.).floor() as i32..=((center + radius) / 4096.).floor() as i32;
            let (xs, ys) = (cells(pkg.anchor.pos[0]), cells(pkg.anchor.pos[1]));
            for (&key, cell) in &index.cells {
                if key.0 == world && xs.contains(&key.1) && ys.contains(&key.2) && visited.insert(key) {
                    match &db {
                        Records::Single { p, .. } => if let Some(group) = cell.children {
                            placements(p, group, Some(world), &mut placed)?;
                        },
                        Records::Merged(index) => merged_placements(index, cell.form, &mut placed)?,
                    }
                }
            }
        }
        find_interaction(&db, &mut pkg, search, &placed, home.base, &factions)?;
        packages.push(pkg);
    }
    if packages.is_empty() {
        return err("resident: no packages".into());
    }
    Ok(Resident {
        form: home.base,
        editor_id: name(&s)?,
        home,
        race,
        outfit,
        female,
        weight,
        skeleton,
        model_paths: db.outfit(outfit, race, female)?,
        packages,
    })
}

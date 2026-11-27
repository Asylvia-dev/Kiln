//! Kiln's save. Each inventory stack keeps the placed REFR it came from, so
//! that exact instance stays absent when its cell is loaded again.
use kiln_formats::loadorder::{FormId, LoadOrder};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const V1: &str = "KILN-SAVE\t1\n";
const V2: &str = "KILN-SAVE\t2\n";
const SOURCE: &str = "SkyrimSE";
const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

// Simulation and merged record lookups use session IDs. Only the owning filename
// and local number cross the disk boundary, even for references injected by an override.
fn identity(order: &LoadOrder, global: u32) -> io::Result<(&str, u32)> {
    let id = order.identity(global).ok_or_else(|| invalid(&format!("no plugin owns form {global:08x}")))?;
    let owner = order.plugins().iter().find(|p| p.header.name.to_lowercase() == id.plugin())
        .expect("identity comes from an active owner");
    Ok((&owner.header.name, id.local))
}

fn saved_form((name, local): (&str, u32)) -> String {
    format!("{name}\t{local:06x}")
}

fn read_form(order: &LoadOrder, plugin: &str, local: &str) -> io::Result<u32> {
    resolve_form(order, plugin, parse_local(local)?)
}

fn parse_local(local: &str) -> io::Result<u32> {
    u32::from_str_radix(local, 16).map_err(|_| invalid("invalid local form ID"))
}

fn resolve_form(order: &LoadOrder, plugin: &str, local: u32) -> io::Result<u32> {
    let global = FormId::new(plugin, local).global(order).map_err(|e| invalid(&e.to_string()))?;
    if global == 0 { return Err(invalid("null saved form ID")); }
    Ok(global)
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Kind {
    Worldspace,
    Interior,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place {
    kind: Kind,
    pub global: u32,
}

impl Place {
    pub fn world(id: u32) -> Self {
        Self { kind: Kind::Worldspace, global: id }
    }

    pub fn interior(id: u32) -> Self {
        Self { kind: Kind::Interior, global: id }
    }

    pub fn is_interior(self) -> bool {
        self.kind == Kind::Interior
    }

    pub fn reference(self, global: u32) -> ObjectId {
        ObjectId { place: self, global }
    }

    fn fields(self, order: &LoadOrder) -> io::Result<String> {
        let kind = if self.is_interior() { "cell" } else { "world" };
        Ok(format!("{SOURCE}\t{kind}\t{}", saved_form(identity(order, self.global)?)))
    }

    fn parse(order: &LoadOrder, source: &str, kind: &str, plugin: &str, id: &str) -> io::Result<Self> {
        if source != SOURCE {
            return Err(invalid("save uses an unsupported source game"));
        }
        let kind = match kind {
            "world" => Kind::Worldspace,
            "cell" => Kind::Interior,
            _ => return Err(invalid("unknown place kind")),
        };
        Ok(Self { kind, global: read_form(order, plugin, id)? })
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ObjectId {
    pub place: Place,
    pub global: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Item {
    pub base: u32,
    pub count: u32,
}

/// Absolute simulation time identifies even a point partway along a resident's route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentState {
    pub actor: u32,
    pub package: u32,
    pub tick: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub place: Place,
    pub position: [f32; 3],
    pub yaw: f32,
    pub inventory: BTreeMap<ObjectId, Item>,
    pub resident: Option<ResidentState>,
}

impl Save {
    pub fn new(place: Place, position: [f32; 3], yaw: f32) -> Self {
        Self { place, position, yaw, inventory: BTreeMap::new(), resident: None }
    }

    pub fn is_taken(&self, id: &ObjectId) -> bool {
        self.inventory.contains_key(id)
    }

    pub fn take(&mut self, id: ObjectId, base: u32, count: u32) -> bool {
        if count == 0 {
            return false;
        }
        if let std::collections::btree_map::Entry::Vacant(slot) = self.inventory.entry(id) {
            slot.insert(Item { base, count });
            true
        } else {
            false
        }
    }

    // Skyrim.esm owns full slot zero in every supported profile. V1 allowed only its forms.
    fn needs_v2(&self) -> bool {
        let later = |id| id > 0x00ff_ffff;
        later(self.place.global) || self.resident.is_some_and(|r| later(r.actor) || later(r.package))
            || self.inventory.iter().any(|(id, item)| later(id.place.global) || later(id.global) || later(item.base))
    }

    fn encode(&self, order: &LoadOrder) -> io::Result<String> {
        if !self.position.iter().chain([&self.yaw]).all(|v| v.is_finite()) {
            return Err(invalid("player pose is not finite"));
        }
        let mut text = String::from(if self.needs_v2() { V2 } else { V1 });
        let [x, y, z] = self.position;
        writeln!(text, "player\t{}\t{x}\t{y}\t{z}\t{}", self.place.fields(order)?, self.yaw).unwrap();
        if let Some(r) = self.resident {
            let actor = identity(order, r.actor)?;
            let package = identity(order, r.package)?;
            write!(text, "resident\t{}\t", saved_form(actor)).unwrap();
            if actor.0 != package.0 {
                write!(text, "{}\t", package.0).unwrap();
            }
            writeln!(text, "{:06x}\t{}", package.1, r.tick).unwrap();
        }
        for (id, item) in &self.inventory {
            if item.count == 0 {
                return Err(invalid("invalid item count"));
            }
            writeln!(text, "taken\t{}\t{}\t{}\t{}", id.place.fields(order)?,
                saved_form(identity(order, id.global)?), saved_form(identity(order, item.base)?), item.count).unwrap();
        }
        let sum = checksum(&text);
        writeln!(text, "end\t{sum:08x}").unwrap();
        if text.len() as u64 > MAX_BYTES {
            return Err(invalid("save exceeds the v1 size limit"));
        }
        Ok(text)
    }

    fn decode(text: &str, order: &LoadOrder) -> io::Result<Self> {
        let v2 = text.starts_with(V2);
        if !v2 && !text.starts_with(V1) {
            return Err(invalid("unrecognized Kiln save or unsupported version"));
        }
        let (body, sum) = text.rsplit_once("\nend\t").ok_or_else(|| invalid("missing save footer"))?;
        let sum = sum.strip_suffix('\n').filter(|s| s.len() == 8)
            .and_then(|s| u32::from_str_radix(s, 16).ok()).ok_or_else(|| invalid("invalid save footer or trailing data"))?;
        if checksum(&text[..body.len() + 1]) != sum {
            return Err(invalid("save checksum mismatch"));
        }
        let mut lines = body.lines().skip(1);
        let player: Vec<_> = lines.next().unwrap_or_default().splitn(10, '\t').collect();
        let ["player", source, kind, plugin, local, x, y, z, yaw] = player.as_slice() else {
            return Err(invalid("missing or malformed player record"));
        };
        let float = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| invalid("invalid player pose"));
        let mut save = Self::new(Place::parse(order, source, kind, plugin, local)?, [float(x)?, float(y)?, float(z)?], float(yaw)?);
        for line in lines {
            let fields: Vec<_> = line.splitn(11, '\t').collect();
            if fields.first() == Some(&"resident") {
                let (actor_plugin, actor, package_plugin, package, tick) = match fields.as_slice() {
                    ["resident", owner, actor, package, tick] => (owner, actor, owner, package, tick),
                    ["resident", owner, actor, other, package, tick] if v2 => (owner, actor, other, package, tick),
                    _ => return Err(invalid("malformed resident record")),
                };
                // An inactive optional owner has no session ID. The null fingerprint
                // forces rescheduling at this tick. Player and pickup identities stay strict.
                let resident_form = |plugin: &str, local: &str| {
                    let local = parse_local(local)?;
                    if !v2 && !plugin.eq_ignore_ascii_case("Skyrim.esm") {
                        return Err(invalid("v1 save uses an unsupported plugin"));
                    }
                    let owner = plugin.to_lowercase();
                    if order.plugins().iter().any(|p| p.header.name.to_lowercase() == owner) {
                        resolve_form(order, plugin, local)
                    } else {
                        Ok(0)
                    }
                };
                let state = ResidentState {
                    actor: resident_form(actor_plugin, actor)?,
                    package: resident_form(package_plugin, package)?,
                    tick: tick.parse().map_err(|_| invalid("invalid resident tick"))?,
                };
                if save.resident.replace(state).is_some() { return Err(invalid("duplicate resident")); }
                continue;
            }
            let ["taken", source, kind, plugin, local, ref_plugin, reference, base_plugin, base, count] = fields.as_slice() else {
                return Err(invalid("malformed taken item record"));
            };
            let place = Place::parse(order, source, kind, plugin, local)?;
            let id = place.reference(read_form(order, ref_plugin, reference)?);
            let base = read_form(order, base_plugin, base)?;
            let count = count.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| invalid("invalid item count"))?;
            if save.inventory.insert(id, Item { base, count }).is_some() {
                return Err(invalid("duplicate taken reference"));
            }
        }
        if !v2 && save.needs_v2() { return Err(invalid("v1 save uses an unsupported plugin")); }
        Ok(save)
    }

    pub fn read(path: &Path, order: &LoadOrder) -> io::Result<Self> {
        let mut text = String::new();
        File::open(path)?.take(MAX_BYTES + 1).read_to_string(&mut text)?;
        if text.len() as u64 > MAX_BYTES {
            return Err(invalid("save exceeds the v1 size limit"));
        }
        Self::decode(&text, order)
    }

    pub fn write(&self, path: &Path, order: &LoadOrder) -> io::Result<()> {
        self.write_in(&save_dir()?, path, order)
    }

    fn write_in(&self, dir: &Path, path: &Path, order: &LoadOrder) -> io::Result<()> {
        if path.parent() != Some(dir) {
            return Err(invalid("save destination lies outside the profile saves directory"));
        }
        let contents = self.encode(order)?;
        fs::create_dir_all(dir)?;
        let (temp, file) = create_unique(dir, "quicksave", "tmp")?;
        let result = write_file(file, &contents).and_then(|_| fs::rename(&temp, path));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    pub fn write_trip(&self, order: &LoadOrder) -> io::Result<PathBuf> {
        self.write_trip_in(&save_dir()?, order)
    }

    pub(crate) fn write_trip_in(&self, dir: &Path, order: &LoadOrder) -> io::Result<PathBuf> {
        let contents = self.encode(order)?;
        fs::create_dir_all(dir)?;
        let (path, file) = create_unique(dir, "interior-trip", "kiln")?;
        if let Err(err) = write_file(file, &contents) {
            let _ = fs::remove_file(&path);
            return Err(err);
        }
        Ok(path)
    }
}

// FNV-1a catches truncated or accidentally altered records before applying any state.
fn checksum(text: &str) -> u32 {
    text.bytes().fold(0x811c9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x01000193))
}

fn save_dir() -> io::Result<PathBuf> {
    let profile = std::env::var_os("USERPROFILE").ok_or_else(|| invalid("USERPROFILE is missing"))?;
    let profile = PathBuf::from(profile);
    if !profile.is_absolute() {
        return Err(invalid("USERPROFILE must be an absolute path"));
    }
    Ok(profile.join("Kiln-data").join("saves"))
}

pub fn quicksave_path() -> io::Result<PathBuf> {
    Ok(save_dir()?.join("quicksave.kiln"))
}

fn create_unique(dir: &Path, stem: &str, ext: &str) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{stem}-{}-{seq}.{ext}", std::process::id()));
        match File::create_new(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn write_file(mut file: File, text: &str) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_install::Profile;

    fn profile() -> Profile {
        let p = Profile::new();
        p.plugin("Skyrim.esm", 1, &[], &[]);
        p
    }

    #[test]
    fn complete_v1_and_v2_saves_encode_byte_for_byte() {
        let p = profile();
        p.plugin("Room.esp", 0, &["Skyrim.esm"], &[]);
        let order = p.order("*Room.esp");
        let shared = concat!(
            "KILN-SAVE\t1\n",
            "player\tSkyrimSE\tworld\tSkyrim.esm\t00003c\t1\t2\t3\t0\n",
            "resident\tSkyrim.esm\t03550c\t08b827\t23\n",
            "taken\tSkyrimSE\tcell\tSkyrim.esm\t000042\tSkyrim.esm\t000043\tSkyrim.esm\t000044\t2\n",
            "end\taaa192a9\n",
        );
        let split = concat!(
            "KILN-SAVE\t2\n",
            "player\tSkyrimSE\tworld\tSkyrim.esm\t00003c\t1\t2\t3\t0\n",
            "resident\tSkyrim.esm\t03550c\tRoom.esp\t08b827\t23\n",
            "taken\tSkyrimSE\tcell\tSkyrim.esm\t000042\tSkyrim.esm\t000043\tSkyrim.esm\t000044\t2\n",
            "end\tffe6c722\n",
        );
        for fixture in [shared, split] {
            let save = Save::decode(fixture, &order).unwrap();
            assert_eq!(save.encode(&order).unwrap(), fixture);
        }
    }

    #[test]
    fn one_placed_stack_stays_taken_after_a_save() {
        let order = profile().order("");
        let world = Place::world(0x3c);
        let cell = Place::interior(0x3c);
        let item = cell.reference(0x1234);
        let mut save = Save::new(world, [1.5, -0.01, 60.0], -1.332);
        assert!(save.take(item, 0xff, 3));
        assert!(!save.take(item, 0xff, 3));
        assert!(!save.is_taken(&world.reference(item.global)));
        let encoded = save.encode(&order).unwrap();
        assert!(encoded.starts_with(V1) && encoded.contains("Skyrim.esm"));
        assert_eq!(Save::decode(&encoded, &order).unwrap(), save);
        assert!(Save::decode(&encoded.replace("-1.332", "-1.333"), &order).is_err());
        assert!(Save::decode(&format!("{encoded}junk"), &order).is_err());
        assert!(Save::decode(&encoded.replace("KILN-SAVE\t1", "KILN-SAVE\t2"), &order).is_err());
        assert!(Save::decode(&encoded[..encoded.len() - 4], &order).is_err());
    }

    #[test]
    fn rejects_semantically_invalid_data_with_a_valid_checksum() {
        let order = profile().order("");
        let player = "player\tSkyrimSE\tworld\tSkyrim.esm\t00003c\t1\t2\t3\t0";
        let taken = "taken\tSkyrimSE\tcell\tSkyrim.esm\t000042\tSkyrim.esm\t000043\tSkyrim.esm\t000044\t2";
        for records in [
            player.replace("SkyrimSE", "OtherGame"),
            player.replace("Skyrim.esm", "Other.esm"),
            player.replace("00003c", "0100003c"),
            player.replace("\t1\t2", "\tNaN\t2"),
            format!("{player}\n{taken}\n{taken}"),
            format!("{player}\n{}", taken.replace("000044\t2", "000044\t0")),
        ] {
            let body = format!("{V1}{records}\n");
            assert!(Save::decode(&format!("{body}end\t{:08x}\n", checksum(&body)), &order).is_err());
        }
    }

    #[test]
    fn saved_places_stacks_and_residents_follow_their_owners_after_reordering() {
        let p = profile();
        for name in ["Room.esp", "Earlier.esp", "Item.esl", "Earlier.esl"] {
            p.plugin(name, 0, &["Skyrim.esm"], &[]);
        }
        let before = p.order("*Room.esp\n*Item.esl");
        let after = p.order("*Earlier.esp\n*Room.esp\n*Earlier.esl\n*Item.esl");
        let state = |order: &LoadOrder| {
            let id = |plugin, local| FormId::new(plugin, local).global(order).unwrap();
            let cell = Place::interior(id("Room.esp", 0x900));
            let mut save = Save::new(cell, [0.; 3], 0.);
            let placed = cell.reference(id("Item.esl", 0x901));
            let base = id("Room.esp", 0x901);
            assert!(save.take(placed, base, 2));
            save.resident = Some(ResidentState { actor: base, package: id("Item.esl", 0x902), tick: 23 });
            save
        };
        let first = state(&before);
        let later = state(&after);
        assert_ne!(first.place, later.place);
        assert_ne!(first.inventory.keys().next().unwrap().global, later.inventory.keys().next().unwrap().global);
        let text = first.encode(&before).unwrap();
        assert!(text.starts_with(V2) && text.contains("Room.esp") && text.contains("Item.esl"));
        assert_eq!(Save::decode(&text, &after).unwrap(), later);
        let (body, _) = text.rsplit_once("end\t").unwrap();
        for (body, valid) in [(body.replace("Room.esp", "rOoM.eSp"), true), (body.replacen(V2, V1, 1), false)] {
            assert_eq!(Save::decode(&format!("{body}end\t{:08x}\n", checksum(&body)), &after).is_ok(), valid);
        }
        assert!(Save::decode(&text, &p.order("*Room.esp")).is_err());
    }

    #[test]
    fn each_non_skyrim_owner_requires_v2_even_without_a_split_resident_row() {
        let p = profile();
        p.plugin("Room.esp", 0, &["Skyrim.esm"], &[]);
        let order = p.order("*Room.esp");
        let later = FormId::new("Room.esp", 0x801).global(&order).unwrap();
        for (player, place, object, base, actor, package) in [
            (later, 1, 2, 3, 4, 5), (1, later, 2, 3, 4, 5), (1, 1, later, 3, 4, 5),
            (1, 1, 2, later, 4, 5), (1, 1, 2, 3, later, 5), (1, 1, 2, 3, 4, later),
        ] {
            let mut save = Save::new(Place::world(player), [0.; 3], 0.);
            save.take(Place::interior(place).reference(object), base, 1);
            save.resident = Some(ResidentState { actor, package, tick: 9 });
            let text = save.encode(&order).unwrap();
            assert!(text.starts_with(V2));
            assert_eq!(Save::decode(&text, &order).unwrap(), save);
        }
    }

    #[test]
    fn an_inactive_resident_package_keeps_the_clock_pose_and_inventory() {
        let p = profile();
        p.plugin("Routine.esp", 0, &["Skyrim.esm"], &[]);
        let active = p.order("*Routine.esp");
        let mut original = Save::new(Place::interior(42), [1., 2., 3.], 0.5);
        original.take(original.place.reference(11), 12, 3);
        original.resident = Some(ResidentState { actor: 10, package: 0x01000800, tick: 12345 });
        let text = original.encode(&active).unwrap();
        let restored = Save::decode(&text, &p.order("")).unwrap();
        original.resident.as_mut().unwrap().package = 0;
        assert_eq!(restored, original);
    }

    #[test]
    fn v1_resident_with_a_shared_owner_still_loads() {
        let order = profile().order("");
        let body = format!("{V1}player\tSkyrimSE\tworld\tSkyrim.esm\t00003c\t1\t2\t3\t0\nresident\tSkyrim.esm\t03550c\t08b827\t23\n");
        let save = Save::decode(&format!("{body}end\t{:08x}\n", checksum(&body)), &order).unwrap();
        assert_eq!(save.resident, Some(ResidentState { actor: 0x3550c, package: 0x8b827, tick: 23 }));
    }

    #[test]
    fn replace_a_unique_slot_without_touching_the_quicksave() -> io::Result<()> {
        let profile = profile();
        let dir = profile.0.join("saves");
        let order = profile.order("");
        let mut save = Save::new(Place::interior(42), [0.0; 3], 0.0);
        let path = save.write_trip_in(&dir, &order)?;
        save.yaw = 2.0;
        save.write_in(&dir, &path, &order)?;
        assert_eq!(Save::read(&path, &order)?, save);
        save.yaw = f32::NAN;
        assert!(save.write_in(&dir, &path, &order).is_err());
        assert_eq!(Save::read(&path, &order)?.yaw, 2.0);
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        assert!(!dir.join("quicksave.kiln").exists());
        Ok(())
    }
}

//! Kiln's v1 save. Each inventory stack keeps the placed REFR it came from, so
//! that exact instance stays absent when its cell is loaded again.
use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const HEADER: &str = "KILN-SAVE\t1\n";
const SOURCE: &str = "SkyrimSE";
const MASTER: &str = "Skyrim.esm";
const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Form {
    plugin: &'static str,
    pub local: u32,
}

impl Form {
    fn skyrim(local: u32) -> Self {
        Self { plugin: MASTER, local }
    }

    fn validate(self) -> io::Result<()> {
        if (1..=0xff_ffff).contains(&self.local) {
            Ok(())
        } else {
            Err(invalid("expected a nonzero plugin-local form ID"))
        }
    }

    fn parse(plugin: &str, local: &str) -> io::Result<Self> {
        if !plugin.eq_ignore_ascii_case(MASTER) {
            return Err(invalid("save uses an unsupported plugin"));
        }
        let id = u32::from_str_radix(local, 16).map_err(|_| invalid("invalid local form ID"))?;
        let form = Self::skyrim(id);
        form.validate()?;
        Ok(form)
    }
}

impl fmt::Display for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\t{:06x}", self.plugin, self.local)
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Kind {
    Worldspace,
    Interior,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place {
    source: &'static str,
    kind: Kind,
    form: Form,
}

impl Place {
    pub fn world(id: u32) -> Self {
        Self { source: SOURCE, kind: Kind::Worldspace, form: Form::skyrim(id) }
    }

    pub fn interior(id: u32) -> Self {
        Self { kind: Kind::Interior, ..Self::world(id) }
    }

    pub fn is_interior(self) -> bool {
        self.kind == Kind::Interior
    }

    pub fn local(self) -> u32 {
        self.form.local
    }

    pub fn reference(self, local: u32) -> ObjectId {
        ObjectId { place: self, form: Form::skyrim(local) }
    }

    fn parse(source: &str, kind: &str, plugin: &str, id: &str) -> io::Result<Self> {
        if source != SOURCE {
            return Err(invalid("save uses an unsupported source game"));
        }
        let kind = match kind {
            "world" => Kind::Worldspace,
            "cell" => Kind::Interior,
            _ => return Err(invalid("unknown place kind")),
        };
        Ok(Self { source: SOURCE, kind, form: Form::parse(plugin, id)? })
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.is_interior() { "cell" } else { "world" };
        write!(f, "{}\t{kind}\t{}", self.source, self.form)
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ObjectId {
    pub place: Place,
    form: Form,
}

impl ObjectId {
    pub fn local(self) -> u32 {
        self.form.local
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Item {
    pub base: Form,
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
            slot.insert(Item { base: Form::skyrim(base), count });
            true
        } else {
            false
        }
    }

    fn encode(&self) -> io::Result<String> {
        self.place.form.validate()?;
        if !self.position.iter().chain([&self.yaw]).all(|v| v.is_finite()) {
            return Err(invalid("player pose is not finite"));
        }
        let mut text = String::from(HEADER);
        let [x, y, z] = self.position;
        writeln!(text, "player\t{}\t{x}\t{y}\t{z}\t{}", self.place, self.yaw).unwrap();
        if let Some(r) = self.resident {
            Form::skyrim(r.actor).validate()?;
            Form::skyrim(r.package).validate()?;
            writeln!(text, "resident\t{}\t{:06x}\t{}", Form::skyrim(r.actor), r.package, r.tick).unwrap();
        }
        for (id, item) in &self.inventory {
            id.place.form.validate()?;
            id.form.validate()?;
            item.base.validate()?;
            if item.count == 0 {
                return Err(invalid("invalid item count"));
            }
            writeln!(text, "taken\t{}\t{}\t{}\t{}", id.place, id.form, item.base, item.count).unwrap();
        }
        let sum = checksum(&text);
        writeln!(text, "end\t{sum:08x}").unwrap();
        if text.len() as u64 > MAX_BYTES {
            return Err(invalid("save exceeds the v1 size limit"));
        }
        Ok(text)
    }

    fn decode(text: &str) -> io::Result<Self> {
        if !text.starts_with(HEADER) {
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
        let mut save = Self::new(Place::parse(source, kind, plugin, local)?, [float(x)?, float(y)?, float(z)?], float(yaw)?);
        for line in lines {
            let fields: Vec<_> = line.splitn(11, '\t').collect();
            if let ["resident", plugin, actor, package, tick] = fields.as_slice() {
                let state = ResidentState {
                    actor: Form::parse(plugin, actor)?.local,
                    package: Form::parse(plugin, package)?.local,
                    tick: tick.parse().map_err(|_| invalid("invalid resident tick"))?,
                };
                if save.resident.replace(state).is_some() { return Err(invalid("duplicate resident")); }
                continue;
            }
            let ["taken", source, kind, plugin, local, ref_plugin, reference, base_plugin, base, count] = fields.as_slice() else {
                return Err(invalid("malformed taken item record"));
            };
            let place = Place::parse(source, kind, plugin, local)?;
            let id = ObjectId { place, form: Form::parse(ref_plugin, reference)? };
            let base = Form::parse(base_plugin, base)?;
            let count = count.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| invalid("invalid item count"))?;
            if save.inventory.insert(id, Item { base, count }).is_some() {
                return Err(invalid("duplicate taken reference"));
            }
        }
        Ok(save)
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let mut text = String::new();
        File::open(path)?.take(MAX_BYTES + 1).read_to_string(&mut text)?;
        if text.len() as u64 > MAX_BYTES {
            return Err(invalid("save exceeds the v1 size limit"));
        }
        Self::decode(&text)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let dir = save_dir()?;
        if path.parent() != Some(dir.as_path()) {
            return Err(invalid("save destination lies outside the profile saves directory"));
        }
        let contents = self.encode()?;
        fs::create_dir_all(&dir)?;
        let (temp, file) = create_unique(&dir, "quicksave", "tmp")?;
        let result = write_file(file, &contents).and_then(|_| fs::rename(&temp, path));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    pub fn write_trip(&self) -> io::Result<PathBuf> {
        let contents = self.encode()?;
        let dir = save_dir()?;
        fs::create_dir_all(&dir)?;
        let (path, file) = create_unique(&dir, "interior-trip", "kiln")?;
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

    #[test]
    fn one_placed_stack_stays_taken_after_a_save() {
        let world = Place::world(0x3c);
        let cell = Place::interior(0x3c);
        let item = cell.reference(0x1234);
        let mut save = Save::new(world, [1.5, -0.01, 60.0], -1.332);
        assert!(save.take(item, 0xff, 3));
        assert!(!save.take(item, 0xff, 3));
        assert!(!save.is_taken(&world.reference(item.local())));
        let encoded = save.encode().unwrap();
        assert_eq!(Save::decode(&encoded).unwrap(), save);
        assert!(Save::decode(&encoded.replace("-1.332", "-1.333")).is_err());
        assert!(Save::decode(&format!("{encoded}junk")).is_err());
        assert!(Save::decode(&encoded.replace("KILN-SAVE\t1", "KILN-SAVE\t2")).is_err());
        assert!(Save::decode(&encoded[..encoded.len() - 4]).is_err());
    }

    #[test]
    fn rejects_semantically_invalid_data_with_a_valid_checksum() {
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
            let body = format!("{HEADER}{records}\n");
            assert!(Save::decode(&format!("{body}end\t{:08x}\n", checksum(&body))).is_err());
        }
    }

    #[test]
    fn replace_a_unique_slot_without_touching_the_quicksave() -> io::Result<()> {
        let mut save = Save::new(Place::interior(42), [0.0; 3], 0.0);
        let path = save.write_trip()?;
        let result = (|| -> io::Result<()> {
            save.yaw = 2.0;
            save.write(&path)?;
            assert_eq!(Save::read(&path)?, save);
            save.yaw = f32::NAN;
            assert!(save.write(&path).is_err());
            assert_eq!(Save::read(&path)?.yaw, 2.0);
            Ok(())
        })();
        fs::remove_file(path)?;
        result
    }
}

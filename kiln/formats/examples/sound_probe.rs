//! Census of live Skyrim sound forms and the sound fields of REGN/CELL/WRLD.
//! NAMED totals count each winning file's uncompressed bytes once. Dialogue paths are
//! derived from response and voice metadata and belong to a separate inventory.
//! --list emits individual records, links and paths for comparison with quest_survey.
use kiln_formats::bin::latin1;
use kiln_formats::bsa::{Archives, Assets};
use kiln_formats::esm::{
    sound::{AudioDirectory, FieldIssue, SoundData, SoundRecord},
    MergedIndex, REC_DELETED,
};
use kiln_formats::loadorder::LoadOrder;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const TYPES: [&[u8; 4]; 11] = [
    b"SNDR", b"SOUN", b"SNCT", b"SOPM", b"MUSC", b"MUST", b"ASPC", b"REVB", b"REGN", b"CELL", b"WRLD",
];

#[derive(Default)]
struct Counts {
    live: usize,
    decoded: usize,
    field_issues: usize,
    linked: usize,
    null: usize,
    missing_targets: usize,
    wrong_type: usize,
    found: usize,
    missing: usize,
    directories: usize,
}

#[derive(Default)]
struct References<'a> {
    links: Vec<(&'static str, u32, &'static str)>,
    files: Vec<(&'static str, AudioDirectory, &'a str)>,
}

impl<'a> References<'a> {
    fn link(&mut self, tag: &'static str, id: Option<u32>, target: &'static str) {
        if let Some(id) = id {
            self.links.push((tag, id, target));
        }
    }
    fn file(&mut self, tag: &'static str, root: AudioDirectory, path: Option<&'a str>) {
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            self.files.push((tag, root, path));
        }
    }
    fn of(data: &'a SoundData) -> Self {
        use AudioDirectory::{Music, Sound};
        let mut r = Self::default();
        match data {
            SoundData::Descriptor(d) => {
                r.link("GNAM", d.category, "SNCT");
                r.link("ONAM", d.output_model, "SOPM");
                r.link("SNAM", d.alternate_for, "SNDR");
                for p in &d.files {
                    r.file("ANAM", Sound, Some(p));
                }
            }
            SoundData::Category(c) => r.link("PNAM", c.parent, "SNCT"),
            SoundData::Marker(m) => {
                r.link("SDSC", m.descriptor, "SNDR");
                r.file("FNAM", Sound, m.legacy_file.as_deref());
            }
            SoundData::Music(m) => {
                for &id in &m.tracks {
                    r.link("TNAM", Some(id), "MUST");
                }
            }
            SoundData::Track(t) => {
                for &id in &t.palette {
                    r.link("SNAM", Some(id), "MUST");
                }
                r.file("ANAM", Music, t.file.as_deref());
                r.file("BNAM", Music, t.finale.as_deref());
            }
            SoundData::Space(s) => {
                r.link("SNAM", s.ambient, "SNDR");
                r.link("RDAT", s.region, "REGN");
                r.link("BNAM", s.reverb, "REVB");
            }
            SoundData::Region(rgn) => {
                for e in &rgn.entries {
                    r.link("RDMO", e.music, "MUSC");
                    for s in &e.sounds {
                        r.link("RDSA", Some(s.sound), "SNDR SOUN");
                    }
                }
            }
            SoundData::Cell(c) => {
                r.link("XCMO", c.music, "MUSC");
                r.link("XCAS", c.acoustic_space, "ASPC");
                for &id in &c.regions {
                    r.link("XCLR", Some(id), "REGN");
                }
            }
            SoundData::World { music } => r.link("ZNAM", *music, "MUSC"),
            SoundData::Output(_) | SoundData::Reverb(_) => {}
        }
        r
    }
}

struct Census<'a> {
    index: &'a MergedIndex,
    assets: &'a Assets,
    list: bool,
    named: BTreeSet<String>,
}

impl Census<'_> {
    fn inspect(&mut self, id: u32, tag: &str, form: &SoundRecord, n: &mut Counts) -> Result<()> {
        if self.list {
            println!("RECORD {id:08X} {tag} {}", form.editor_id.as_deref().unwrap_or(""));
        }
        for issue in &form.issues {
            let (reason, field) = match issue {
                FieldIssue::Unknown(f) => ("unknown", f),
                FieldIssue::RepeatedScalar(f) => ("repeated scalar", f),
            };
            println!("FIELD-ISSUE {tag} {id:08X} {} {reason}", latin1(&field.tag));
            n.field_issues += 1;
        }
        let refs = References::of(&form.data);
        for (field, target, types) in refs.links {
            let state = if target == 0 {
                n.null += 1;
                "null"
            } else {
                match self.index.get(target) {
                    None => {
                        n.missing_targets += 1;
                        "missing"
                    }
                    Some(r) if r.header.flags & REC_DELETED != 0 => {
                        n.missing_targets += 1;
                        "deleted"
                    }
                    Some(r) if types.split_whitespace().any(|t| t.as_bytes() == r.header.tag) => {
                        n.linked += 1;
                        "resolved"
                    }
                    Some(_) => {
                        n.wrong_type += 1;
                        "wrong-type"
                    }
                }
            };
            if self.list || !matches!(state, "resolved" | "null") {
                let supplier = &self.index.order().plugins()[self.index.get(id).unwrap().contributor]
                    .header
                    .name;
                println!("LINK {id:08X} {field} {target:08X} {state} expected={types} source={supplier}:{tag}");
            }
        }
        for (field, root, path) in refs.files {
            if path.ends_with(['\\', '/']) {
                n.directories += 1;
                if self.list {
                    println!("DIRECTORY {id:08X} {field} {path}");
                }
                continue;
            }
            let found = match root.find_file(self.assets, path) {
                Ok(found) => found,
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                    println!("INVALID-PATH {id:08X} {field} {path} ({e})");
                    None
                }
                Err(e) => return Err(e.into()),
            };
            if let Some(found) = found {
                n.found += 1;
                if self.list {
                    println!("FILE {id:08X} {field} found {found}");
                }
                self.named.insert(found);
            } else {
                n.missing += 1;
                println!("FILE {id:08X} {field} missing {path}");
            }
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("usage: sound_probe <Skyrim Data> [--list]")?;
    let list = match (args.next().as_deref(), args.next()) {
        (None, None) => false,
        (Some("--list"), None) => true,
        _ => return Err("expected --list".into()),
    };
    let order = LoadOrder::open(Path::new(&dir))?;
    let index = MergedIndex::build(&order)?;
    let assets = Archives::from_load_order(&order)?;
    for issue in &assets.issues {
        eprintln!("archive: {issue}");
    }
    println!(
        "PROFILE plugins={} archives={}",
        order.plugins().len(),
        assets.archives.list.len()
    );
    let mut census = Census {
        index: &index,
        assets: &assets,
        list,
        named: BTreeSet::new(),
    };
    let mut counts: BTreeMap<_, _> = TYPES.iter().map(|&&tag| (tag, Counts::default())).collect();
    let mut ids: Vec<_> = index
        .records()
        .filter(|(_, r)| r.header.flags & REC_DELETED == 0 && counts.contains_key(&r.header.tag))
        .map(|(id, r)| (r.header.tag, id))
        .collect();
    ids.sort_unstable();
    for (tag, id) in ids {
        let n = counts.get_mut(&tag).unwrap();
        n.live += 1;
        match SoundRecord::read(&index, id) {
            Ok(form) => {
                n.decoded += 1;
                census.inspect(id, &latin1(&tag), &form, n)?;
            }
            Err(e) => println!("DECODE-ERROR {} {id:08X} {e}", latin1(&tag)),
        }
    }
    let mut broken = false;
    let mut missing_targets = 0;
    let mut missing_files = 0;
    for (tag, n) in counts {
        println!("TYPE {} live={} decoded_to_end={} field_issues={} links={} null={} missing_targets={} wrong_type={} files_found={} files_missing={} directory_names={}",
            latin1(&tag), n.live,n.decoded,n.field_issues,n.linked,n.null,n.missing_targets,n.wrong_type,n.found,n.missing,n.directories);
        broken |= n.live != n.decoded || n.wrong_type != 0 || n.field_issues != 0;
        missing_targets += n.missing_targets;
        missing_files += n.missing;
    }
    if missing_targets != 0 || missing_files != 0 {
        println!(
            "NOTE missing_targets={missing_targets} missing_files={missing_files} (listed in LINK and FILE rows above)"
        );
    }
    let mut sizes = BTreeMap::<String, (usize, u64)>::new();
    for path in census.named {
        let bytes = assets
            .read(&path)?
            .ok_or_else(|| format!("asset disappeared: {path}"))?;
        let entry = sizes
            .entry(path.rsplit_once('.').map_or("", |(_, ext)| ext).to_owned())
            .or_default();
        entry.0 += 1;
        entry.1 += bytes.len() as u64;
    }
    for ext in ["wav", "xwm", "fuz"] {
        sizes.entry(ext.to_owned()).or_default();
    }
    for (ext, (count, size)) in sizes {
        println!("NAMED {ext} unique={count} bytes={size}");
    }
    if broken {
        return Err("incomplete sound census; see diagnostics".into());
    }
    Ok(())
}

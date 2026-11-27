//! Compare the former directory scan with the profile's archive and loose-file view.
use kiln_formats::bsa::{Archives, AssetSource, Bsa};
use kiln_formats::loadorder::LoadOrder;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::PathBuf;

fn name(b: &Bsa) -> &str {
    b.path.file_name().unwrap().to_str().unwrap()
}

fn main() -> Result<(), Box<dyn Error>> {
    let data = PathBuf::from(std::env::args_os().nth(1).ok_or("pass the Skyrim SE Data directory")?);
    let old = Archives::open_data_dir(&data)?;
    let assets = Archives::from_load_order(&LoadOrder::open(&data)?)?;
    if !assets.issues.is_empty() {
        return Err(assets.issues.join("\n").into());
    }
    // The legacy scan skips unreadable BSAs. An incomplete comparison must fail visibly.
    let mut disk = BTreeSet::new();
    for entry in data.read_dir()? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("bsa")) {
            disk.insert(path.file_name().unwrap().to_string_lossy().to_lowercase());
        }
    }
    for b in &old.list {
        disk.remove(&name(b).to_lowercase());
    }
    if !disk.is_empty() {
        return Err(format!("could not index on-disk archives {disk:?}").into());
    }

    let active: BTreeSet<_> = assets.archives.list.iter().map(|b| name(b).to_lowercase()).collect();
    let mut winners = BTreeMap::new();
    for b in &old.list {
        for path in b.names() {
            winners.insert(path.as_str(), b);
        }
    }
    let mut paths: BTreeSet<_> = winners.keys().copied().collect();
    paths.extend(assets.loose_names().map(String::as_str));
    println!("NOTE {} paths compared ({} legacy archives, {} active archives, {} loose names)",
        paths.len(), old.list.len(), active.len(), assets.loose_names().count());
    let mut excluded_only = BTreeSet::new();
    for b in old.list.iter().filter(|b| !active.contains(&name(b).to_lowercase())) {
        let mut count = 0;
        for path in b.names() {
            if assets.source(path)?.is_none() {
                count += 1;
                excluded_only.insert(path);
            }
        }
        println!("NOTE excluded {}: {count} paths unavailable in the new view", name(b));
    }
    println!("NOTE {} distinct paths held only by excluded archives", excluded_only.len());

    let mut identical = BTreeMap::new();
    let mut different = 0;
    let mut availability = 0;
    for path in paths {
        let before = winners.get(path).copied();
        let after = assets.source(path)?;
        let from = before.map_or("(absent)", name);
        let to = match &after {
            Some(AssetSource::Archive(b)) => name(b).to_owned(),
            Some(AssetSource::Loose(_)) => format!("loose Data\\{path}"),
            None => "(absent)".into(),
        };
        if from.eq_ignore_ascii_case(&to) { continue }
        if let (Some(b), Some(_)) = (before, after) {
            if b.read(path)?.ok_or("legacy winner disappeared")? ==
                assets.read(path)?.ok_or("profile winner disappeared")? {
                *identical.entry((from, to)).or_insert(0usize) += 1;
                continue;
            }
            different += 1;
            println!("NOTE different bytes | {path} | {from} | {to}");
        } else {
            availability += 1;
            println!("NOTE availability | {path} | {from} | {to}");
        }
    }
    for ((from, to), count) in identical {
        println!("NOTE identical bytes | {count} | {from} | {to}");
    }
    println!("NOTE {different} changed payloads present on both sides; {availability} paths changed availability");
    Ok(())
}

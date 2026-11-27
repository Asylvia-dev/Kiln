//! Check every winning quest-family record and every top-level VMAD/CTDA in the active order.
use kiln_formats::{
    bin::latin1,
    bsa::Archives,
    esm::{
        condition::{Argument, Comparison, Condition, DecodedCondition, RunOn},
        quest::{AliasFill, AliasKind, AliasValue, QuestReader, Record},
        script::{Value, Vmad},
        subrecords, MergedIndex, REC_DELETED,
    },
    loadorder::LoadOrder,
};
use std::{collections::BTreeMap, error::Error, path::Path};

#[derive(Default)]
struct Links {
    // Each target keeps one source for diagnostics, including links to deleted records.
    source: u32,
    self_slot: usize,
    clamped: Vec<(u32, u32, u32)>,
    targets: BTreeMap<u32, (usize, u32)>,
    empty: usize,
    issues: usize,
}
impl Links {
    fn add(&mut self, links: impl IntoIterator<Item = Option<u32>>) {
        for link in links {
            if let Some(id) = link {
                self.targets.entry(id).or_insert((0, self.source)).0 += 1;
            } else {
                self.empty += 1;
            }
        }
    }
    fn raw(&mut self, raw: u32, link: Option<u32>) {
        self.add([link]);
        if let Some(global) = link {
            if (raw >> 24) as usize > self.self_slot {
                self.clamped.push((self.source, raw, global));
            }
        }
    }
    fn issue(&mut self, reason: impl std::fmt::Display) {
        self.issues += 1;
        println!("ISSUE {:08X} {reason}", self.source);
    }
    fn record<T>(&mut self, record: &Record<T>) {
        for issue in &record.issues {
            self.issue(issue);
        }
        for (tag, b) in &record.unlisted {
            self.issue(format_args!("unlisted {} ({} bytes)", latin1(tag), b.len()));
        }
        let pairs = &record.clamped_links;
        self.clamped
            .extend(pairs.iter().map(|&(raw, id)| (self.source, raw, id)));
    }
    fn vmad(&mut self, vm: &Vmad, reports_record_issues: bool) {
        if !reports_record_issues {
            if let Some((issue, b)) = &vm.opaque_tail {
                self.issue(format_args!("{issue} ({} bytes retained)", b.len()));
            }
        }
        let aliases = vm.fragments.iter().flat_map(|table| &table.aliases);
        for alias in aliases.clone() {
            self.raw(alias.object.raw, alias.object.form);
        }
        for script in vm.scripts.iter().chain(aliases.flat_map(|a| &a.scripts)) {
            for p in &script.properties {
                if let Some(Value::UnknownTail(b)) = p.values.last() {
                    self.issue(format_args!(
                        "VMAD {}.{} unknown type {:?} ({} bytes retained)",
                        script.name,
                        p.name,
                        p.kind,
                        b.len()
                    ));
                }
            }
            for value in script.properties.iter().flat_map(|p| &p.values) {
                if let Value::Object(obj) = value {
                    self.raw(obj.raw, obj.form);
                }
            }
        }
    }
    fn condition(&mut self, c: &DecodedCondition) {
        if let Comparison::Global(link) = c.comparison {
            self.raw(c.raw_comparison, link);
        }
        if let RunOn::Reference(link) = c.run_on {
            self.raw(c.raw_reference, link);
        }
        for p in &c.parameters {
            if let Argument::Form(link) = p.value {
                self.raw(p.raw, link);
            }
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).ok_or("usage: quest_probe <Skyrim Data>")?;
    let index = MergedIndex::build(&LoadOrder::open(Path::new(&dir))?)?;
    let assets = Archives::from_load_order(index.order())?;
    let reader = QuestReader::new(&index, &assets, "English")?;
    let mut failures = 0usize;
    for issue in index.issues.iter().chain(&assets.issues) {
        eprintln!("FAIL {issue}");
        failures += 1;
    }
    let mut records: Vec<_> = index
        .records()
        .filter(|(_, r)| r.header.flags & REC_DELETED == 0)
        .collect();
    records.sort_unstable_by_key(|(_, r)| (r.contributor, r.header.offset));
    let mut counts = BTreeMap::new();
    let mut fills = BTreeMap::new();
    let mut functions = BTreeMap::new();
    let mut shared = BTreeMap::new();
    let mut scanned = 0;
    let mut links = Links::default();
    for issue in reader.strings.issues.iter().chain(reader.dialogue_issues()) {
        println!("ISSUE {issue}");
        links.issues += 1;
    }
    for (id, rec) in records {
        scanned += 1;
        links.source = id;
        links.self_slot = index.order().plugins()[rec.contributor].header.masters.len();
        let mut fail = |detail: &str| {
            failures += 1;
            eprintln!(
                "FAIL {} {} {id:08X} at {}: {detail}",
                index.order().plugins()[rec.contributor].header.name,
                latin1(&rec.header.tag),
                rec.header.offset
            );
        };
        let data = match index.data(rec) {
            Ok(data) => data,
            Err(e) => {
                fail(&e.to_string());
                continue;
            }
        };
        let fields = subrecords(&data);
        let reports_record_issues = matches!(&rec.header.tag, b"QUST" | b"DIAL" | b"INFO" | b"DLBR" | b"SCEN");
        if !data.is_empty() && fields.last().map(|(_, b)| b.as_ptr_range().end) != Some(data.as_ptr_range().end) {
            fail("incomplete subrecord stream");
            continue;
        }
        let mut i = 0;
        while i < fields.len() {
            let (tag, b) = fields[i];
            match &tag {
                b"VMAD" => match index.vmad(rec, b) {
                    Ok(vm) => {
                        links.vmad(&vm, reports_record_issues);
                        let entry = shared.entry((rec.header.tag, tag)).or_insert((0usize, 0usize));
                        entry.0 += 1;
                        entry.1 += b.len();
                        *counts.entry(tag).or_insert(0) += 1;
                    }
                    Err(e) => fail(&format!("VMAD: {e}")),
                },
                b"CTDA" => match index.condition(rec, &fields[i..]) {
                    Ok((c, n)) => {
                        match &c {
                            Condition::Known(c) => {
                                links.condition(c);
                                *functions.entry((c.function, c.name)).or_insert(0) += 1;
                            }
                            Condition::Unknown { issues, bytes, .. } => {
                                if let Some(id) = bytes.get(8..10) {
                                    let id = u16::from_le_bytes(id.try_into().unwrap());
                                    *functions
                                        .entry((
                                            id,
                                            kiln_formats::esm::condition::signature(id).map_or("unknown", |s| s.0),
                                        ))
                                        .or_insert(0) += 1;
                                }
                                if !reports_record_issues {
                                    for issue in issues {
                                        links.issue(issue);
                                    }
                                }
                            }
                        }
                        let entry = shared.entry((rec.header.tag, tag)).or_insert((0usize, 0usize));
                        entry.0 += 1;
                        entry.1 += fields[i..i + n].iter().map(|(_, b)| b.len()).sum::<usize>();
                        *counts.entry(tag).or_insert(0) += 1;
                        i += n - 1;
                    }
                    Err(e) => fail(&e.to_string()),
                },
                b"CIS1" | b"CIS2" => fail("condition string outside CTDA"),
                _ => {}
            }
            i += 1;
        }
        let result = match &rec.header.tag {
            b"QUST" => reader.quest(id).map(|q| {
                links.record(&q);
                links.add(q.globals.iter().copied());
                links.add(q.stages.iter().flat_map(|s| &s.logs).map(|l| l.next_quest));
                links.add(q.targets.iter().map(|t| t.target));
                for alias in &q.aliases {
                    let fill = match alias.fill() {
                        AliasFill::NoFill if alias.kind == AliasKind::Reference => "NoFill (reference)",
                        AliasFill::NoFill => "NoFill (location)",
                        AliasFill::ForcedReference(_) => "ForcedReference",
                        AliasFill::UniqueActor(_) => "UniqueActor",
                        AliasFill::SpecificLocation(_) => "SpecificLocation",
                        AliasFill::LocationAliasReference { .. } => "LocationAliasReference",
                        AliasFill::ReferenceAliasLocation { .. } => "ReferenceAliasLocation",
                        AliasFill::ExternalAlias { .. } => "ExternalAlias",
                        AliasFill::CreatedObject { .. } => "CreatedObject",
                        AliasFill::FindMatchingReference { .. } => "FindMatchingReference",
                        AliasFill::FindMatchingLocation { .. } => "FindMatchingLocation",
                        AliasFill::FromEvent { .. } => "FromEvent",
                    };
                    *fills.entry(fill).or_insert(0usize) += 1;
                }
                for f in q.aliases.iter().flat_map(|a| &a.fields) {
                    match &f.value {
                        AliasValue::Form(_, v) | AliasValue::Inventory { item: v, .. } => links.add([*v]),
                        AliasValue::Keywords(v) => links.add(v.iter().copied()),
                        AliasValue::InventoryExtra { owner, rule, .. } => {
                            links.add([*owner]);
                            if let kiln_formats::esm::quest::OwnershipRule::Global(id) = rule {
                                links.add([*id]);
                            }
                        }
                        _ => {}
                    }
                }
            }),
            b"DIAL" => reader.topic(id).and_then(|t| {
                if t.branch
                    .is_some_and(|b| reader.branch_topics(b).binary_search(&id).is_err())
                {
                    return Err("branch lookup lost its winning topic".into());
                }
                links.record(&t);
                links.add([t.branch, t.quest]);
                Ok(())
            }),
            b"DLBR" => reader.branch(id).map(|b| {
                links.record(&b);
                links.add([b.quest, b.starting_topic])
            }),
            b"INFO" => reader.info(id).and_then(|info| {
                if !info
                    .topic
                    .is_some_and(|t| reader.topic_infos(t).iter().filter(|&&i| i == id).count() == 1)
                {
                    return Err("INFO must occur once in its parent topic".into());
                }
                links.record(&info);
                links.add([
                    info.topic,
                    info.explicit_topic,
                    info.previous,
                    info.shared,
                    info.walk_away,
                    info.speaker,
                    info.output,
                ]);
                links.add(info.links.iter().chain(&info.legacy_quest_links).copied());
                for r in &info.responses {
                    links.add([r.sound, r.speaker_idle, r.listener_idle]);
                }
                if info.shared.is_some() {
                    reader.response_source(id)?;
                }
                Ok(())
            }),
            b"SCEN" => reader.scene(id).map(|s| {
                links.record(&s);
                links.add([s.quest]);
                links.add(s.legacy_refs.iter().copied());
                for a in &s.actions {
                    links.add(a.topic);
                    links.add(a.packages.iter().copied());
                }
            }),
            _ => continue,
        };
        match result {
            Ok(()) => *counts.entry(rec.header.tag).or_insert(0) += 1,
            Err(e) => fail(&e.to_string()),
        }
    }
    for (tag, count) in counts {
        println!("{} {count}", latin1(&tag));
    }
    for (fill, count) in fills {
        println!("Alias fill {fill}: {count}");
    }
    for ((parent, field), (count, bytes)) in shared {
        println!("{} {} {count} ({bytes} payload bytes)", latin1(&parent), latin1(&field));
    }
    for ((index, name), count) in functions {
        println!("CTDA-function {index} {name} {count}");
    }
    println!("Reported reader issues {}", links.issues);
    let empty = links.empty;
    println!("Out-of-range payload slots normalized to self: {}", links.clamped.len());
    for &(source, raw, global) in &links.clamped {
        println!("Clamped {raw:08X} -> {global:08X} in {source:08X}");
        let rec = index.get(source).ok_or("missing source of normalized link")?;
        let self_slot = index.order().plugins()[rec.contributor].header.masters.len() as u32;
        let canonical = (self_slot << 24) | (raw & 0x00ff_ffff);
        if index.resolve(rec, canonical)?.map(|f| f.global) != Some(global) {
            eprintln!("FAIL normalized link disagrees with contributor self slot in {source:08X}");
            failures += 1;
        }
    }
    let mut absent = BTreeMap::new();
    for (&link, &(n, source)) in &links.targets {
        let identity = index.order().identity(link);
        if !identity.is_some_and(|f| f.global(index.order()).is_ok_and(|id| id == link)) {
            eprintln!("FAIL link {link:08X} has no round-tripping active owner");
            failures += 1;
        }
        if !index.get(link).is_some_and(|r| r.header.flags & REC_DELETED == 0) {
            absent.insert(link, (n, source));
        }
    }
    println!(
        "Form links {} resolved, {empty} empty slots, {} distinct identities",
        links.targets.values().map(|(n, _)| n).sum::<usize>(),
        links.targets.len()
    );
    for (link, (n, source)) in absent {
        let r = index.get(source).expect("source came from the merged index");
        let status = if link == 0x14 {
            "engine-defined PlayerRef"
        } else if index.get(link).is_some() {
            "deleted"
        } else {
            "absent"
        };
        println!(
            "Target {status} {link:08X} ({n} references, first from {} {} {source:08X})",
            index.order().plugins()[r.contributor].header.name,
            latin1(&r.header.tag)
        );
    }
    if failures != 0 {
        return Err(format!("{failures} decoding failures").into());
    }
    println!("PASS quest_probe {scanned} live winners scanned");
    Ok(())
}

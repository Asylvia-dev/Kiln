//! Audit loot fields on every live winner. Optionally compare the ordered entries
//! and lock data against the independent text emitted by quest_survey.
use kiln_formats::{
    bin::latin1,
    esm::{
        loot::{self, LootKind},
        MergedIndex, REC_DELETED,
    },
    loadorder::LoadOrder,
};
use std::{cell::Cell, collections::BTreeMap, error::Error, path::Path};
type R<T> = Result<T, Box<dyn Error>>;

#[derive(Debug, PartialEq)]
enum Row {
    List([u8; 4], u8, u8, u32),
    Entry(u16, u32, u16),
    Traits(Vec<u32>),
    Container,
    Stack(u32, i32),
    Lock(loot::LockLevel, u32, u8),
}

fn form(name: &str) -> R<u32> {
    let hex = name
        .rsplit_once('[')
        .map_or(name, |(_, tail)| tail.trim_end_matches(']'));
    Ok(u32::from_str_radix(hex, 16)?)
}

fn value<'a>(s: &'a str, prefix: &str) -> R<&'a str> {
    s.strip_prefix(prefix)
        .ok_or_else(|| format!("invalid survey field {s}").into())
}

fn survey(path: &str) -> R<BTreeMap<u32, Vec<Row>>> {
    let mut expected = BTreeMap::<_, Vec<_>>::new();
    for line in std::fs::read_to_string(path)?.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        let (id, row) = match fields.as_slice() {
            ["LEVEL-LIST", id, ch, fl, g] => {
                let tag = id
                    .split_once(':')
                    .ok_or("missing list type")?
                    .0
                    .as_bytes()
                    .try_into()?;
                (
                    form(id)?,
                    Row::List(
                        tag,
                        value(ch, "chance-none=")?.parse()?,
                        value(fl, "flags=")?.parse()?,
                        form(&value(g, "global=")?)?,
                    ),
                )
            }
            ["LEVEL-ENTRY", id, lv, item, n] => (
                form(id)?,
                Row::Entry(
                    value(lv, "level=")?.parse()?,
                    form(item)?,
                    value(n, "x")?.parse()?,
                ),
            ),
            ["ACTOR-TRAITS", id, count, ..] => {
                let (_, choices) = line.split_once(" [").ok_or("missing trait sources")?;
                let choices = choices
                    .strip_suffix(']')
                    .ok_or("unterminated trait sources")?;
                let sources = choices
                    .split(", ")
                    .filter(|s| !s.is_empty())
                    .map(|s| form(s.split_once(" (").ok_or("missing trait source race")?.0))
                    .collect::<R<Vec<_>>>()?;
                if sources.len() != count.parse::<usize>()? {
                    return Err(format!("trait source count mismatch: {line}").into());
                }
                (form(id)?, Row::Traits(sources))
            }
            ["CONTAINER", id] => (form(id)?, Row::Container),
            ["INVENTORY", id, item, n] if id.starts_with("CONT:") => {
                (form(id)?, Row::Stack(form(item)?, value(n, "x")?.parse()?))
            }
            ["LOCK", _, id, lv, k, fl] => (
                form(id)?,
                Row::Lock(
                    value(lv, "level=")?.parse::<u8>()?.into(),
                    form(&value(k, "key=")?)?,
                    value(fl, "flags=")?.parse()?,
                ),
            ),
            ["LEVEL-LIST" | "LEVEL-ENTRY" | "CONTAINER" | "LOCK" | "ACTOR-TRAITS", ..] => {
                return Err(format!("malformed survey row {line}").into())
            }
            ["INVENTORY", id, ..] if id.starts_with("CONT:") => {
                return Err(format!("malformed survey row {line}").into())
            }
            _ => continue,
        };
        expected.entry(id).or_default().push(row);
    }
    if expected.is_empty() {
        return Err("survey contained no loot records".into());
    }
    Ok(expected)
}

fn rows(tag: [u8; 4], kind: &LootKind) -> Vec<Row> {
    match kind {
        LootKind::Leveled(l) => std::iter::once(Row::List(
            tag,
            l.chance_none,
            l.flags.0,
            l.global.unwrap_or(0),
        ))
        .chain(
            l.entries
                .iter()
                .map(|e| Row::Entry(e.level, e.form.unwrap_or(0), e.count)),
        )
        .collect(),
        LootKind::Container(c) => std::iter::once(Row::Container)
            .chain(
                c.inventory
                    .iter()
                    .map(|e| Row::Stack(e.item.unwrap_or(0), e.count)),
            )
            .collect(),
        LootKind::Placed(p) => p
            .lock
            .iter()
            .map(|l| Row::Lock(l.level, l.key.unwrap_or(0), l.flags.0))
            .collect(),
        _ => Vec::new(),
    }
}

#[derive(Default)]
struct Count {
    ok: usize,
    bad: usize,
    issues: usize,
    missing: Cell<usize>,
    tags: BTreeMap<loot::TagIssue, (usize, u32)>,
    links: Cell<usize>,
    nulls: Cell<usize>,
}
fn main() -> R<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (data, expected) = match args.as_slice() {
        [data] => (data, BTreeMap::new()),
        [data, option, path] if option == "--survey" => (data, survey(path)?),
        _ => return Err("usage: loot_probe <Skyrim Data> [--survey <quest_survey.txt>]".into()),
    };
    let ix = MergedIndex::build(&LoadOrder::open(Path::new(data))?)?;
    audit(&ix, expected).map(|_| ())
}

fn audit(ix: &MergedIndex, mut expected: BTreeMap<u32, Vec<Row>>) -> R<usize> {
    println!("{} active plugins. Checking complete subrecord framing and live targets of decoded loot links.",ix.order().plugins().len());
    let mut records: Vec<_> = ix
        .records()
        .filter(|(_, r)| loot::supports(&r.header.tag) && r.header.flags & REC_DELETED == 0)
        .collect();
    records.sort_unstable_by_key(|(_, r)| (r.contributor, r.header.offset));
    // Audit every supported winner, including records with malformed loot fields.
    let mut counts = BTreeMap::<_, Count>::new();
    let mut compared = BTreeMap::<_, (usize, usize)>::new();
    let mut dnam_sizes = BTreeMap::<usize, usize>::new();
    let mut spell_bases = 0;
    let mut failures = ix.issues.len();
    for issue in &ix.issues {
        eprintln!("FAIL index {issue}");
    }
    for (id, r) in records {
        let tag = r.header.tag;
        let count = counts.entry(tag).or_default();
        let result = loot::read_audited(
            ix,
            id,
            |link| {
                if let Some(target) = link {
                    if !ix
                        .get(target)
                        .is_some_and(|r| r.header.flags & REC_DELETED == 0)
                    {
                        count.missing.set(count.missing.get() + 1);
                        eprintln!(
                            "LINK {} {id:08X} missing or deleted target {target:08X}",
                            latin1(&tag)
                        );
                    } else {
                        count.links.set(count.links.get() + 1);
                    }
                } else {
                    count.nulls.set(count.nulls.get() + 1);
                }
                Ok(())
            },
            |issue| {
                let (n, _) = count.tags.entry(issue).or_insert((0, id));
                *n += 1;
                failures += 1;
            },
        );
        match result {
            Ok(record) => {
                count.ok += 1;
                if matches!(&record.kind, LootKind::Placed(p) if &tag == b"REFR"
                    && p.base.as_ref().and_then(|b| b.tag) == Some(*b"SPEL"))
                {
                    spell_bases += 1;
                }
                if let LootKind::Item(loot::Item {
                    details:
                        loot::ItemDetails::Weapon {
                            handling: Some(h), ..
                        },
                    ..
                }) = &record.kind
                {
                    *dnam_sizes.entry(h.raw.len()).or_default() += 1;
                }
                for issue in record.issues {
                    eprintln!("FAIL {} {id:08X} {issue}", latin1(&tag));
                    count.issues += 1;
                    failures += 1;
                }
                if let Some(want) = expected.remove(&id) {
                    let actual = if matches!(record.kind, LootKind::Actor { .. }) {
                        let mut sources = loot::actor_sources(ix, id, loot::TemplateFlags::TRAITS)?;
                        if !sources.issues.is_empty() {
                            return Err(
                                format!("survey actor {id:08X}: {:?}", sources.issues).into()
                            );
                        }
                        // quest_survey emits its BTreeSet in ascending global FormID order.
                        sources.values.sort_unstable();
                        vec![Row::Traits(sources.values)]
                    } else {
                        rows(tag, &record.kind)
                    };
                    if actual != want {
                        failures += 1;
                        eprintln!(
                            "FAIL survey {} {id:08X} expected {want:?}, read {actual:?}",
                            latin1(&tag)
                        );
                    } else {
                        let (forms, rows) = compared.entry(tag).or_default();
                        *forms += 1;
                        *rows += actual.len();
                    }
                }
            }
            Err(e) => {
                count.bad += 1;
                failures += 1;
                eprintln!(
                    "FAIL {} {} {id:08X} at {}: {e}",
                    ix.order().plugins()[r.contributor].header.name,
                    latin1(&tag),
                    r.header.offset
                );
            }
        }
    }
    for (id, _) in expected {
        eprintln!("FAIL survey {id:08X} was never decoded");
        failures += 1;
    }
    let mut missing = 0;
    for (tag, c) in counts {
        missing += c.missing.get();
        for (issue, (n, first)) in &c.tags {
            eprintln!(
                "FAIL {} {issue} occurrences={n} first={first:08X}",
                latin1(&tag)
            );
        }
        println!(
            "{} decoded={} links={} explicit-null={} errors={} record-issues={} missing-targets={} tag-issues={}",
            latin1(&tag),
            c.ok,
            c.links.get(),
            c.nulls.get(),
            c.bad,
            c.issues,
            c.missing.get(),
            c.tags.values().map(|(n, _)| n).sum::<usize>()
        );
    }
    for (tag, (forms, rows)) in compared {
        println!(
            "survey {} matched={forms} ordered-rows={rows}",
            latin1(&tag)
        );
    }
    for (size, weapons) in dnam_sizes {
        let prefix = if size == loot::WeaponHandling::SIZE {
            ""
        } else {
            "NOTE "
        };
        println!("{prefix}WEAP DNAM bytes={size} records={weapons}");
    }
    println!("REFR spell-bases={spell_bases}");
    if missing > 0 {
        println!("NOTE loot missing-targets={missing} (absent or deleted, listed in LINK rows)");
    }
    if failures > 0 {
        return Err(format!("{failures} audit failures").into());
    }
    println!("PASS loot records");
    Ok(missing)
}

#[cfg(test)]
#[path = "../tests/support/order_records.rs"]
mod fixture;
#[cfg(test)]
#[path = "../tests/support/order_profile.rs"]
mod profile;

#[cfg(test)]
mod tests {
    use super::*;
    use fixture::record;
    use profile::{field, Profile};

    fn run(records: Vec<Vec<u8>>) -> R<usize> {
        let p = Profile::new();
        let mut groups = Vec::new();
        for record in records {
            let tag = u32::from_le_bytes(record[..4].try_into().unwrap());
            groups.extend(fixture::group(tag, kiln_formats::esm::G_TOP, &record));
        }
        p.plugin("Skyrim.esm", 1, &[], &groups);
        audit(&MergedIndex::build(&p.order(""))?, BTreeMap::new())
    }

    #[test]
    fn a_spell_can_be_a_placed_base_while_a_keyword_cannot() {
        let placement = || record(b"REFR", 0, 0x900, &field(b"NAME", &0x901u32.to_le_bytes()));
        assert_eq!(
            run(vec![placement(), record(b"SPEL", 0, 0x901, &[])]).unwrap(),
            0
        );
        assert!(run(vec![placement(), record(b"KYWD", 0, 0x901, &[])]).is_err());
    }

    #[test]
    fn absent_and_deleted_targets_are_counted_while_schema_and_type_errors_fail() {
        let outfit = field(b"DOFT", &0x901u32.to_le_bytes());
        let actor = |fields: &[u8]| record(b"NPC_", 0, 0x900, fields);
        assert_eq!(run(vec![actor(&outfit)]).unwrap(), 1);
        assert_eq!(
            run(vec![
                actor(&outfit),
                record(b"OTFT", REC_DELETED, 0x901, &[])
            ])
            .unwrap(),
            1
        );
        assert_eq!(
            run(vec![actor(&outfit), record(b"OTFT", 0, 0x901, &[])]).unwrap(),
            0
        );
        assert!(run(vec![actor(&outfit), record(b"KYWD", 0, 0x901, &[])]).is_err());
        for invalid in [
            field(b"ZZZZ", &[]),
            [outfit.clone(), outfit].concat(),
            field(b"DOFT", &[0]),
        ] {
            assert!(run(vec![actor(&invalid)]).is_err());
        }
        // The missing owner makes the COED union unknowable. It is one missing
        // link, while the union's second word is not known to be a link at all.
        let inventory = [
            field(b"CNTO", &[0; 8]),
            field(
                b"COED",
                &[0x902u32.to_le_bytes(), 0x903u32.to_le_bytes(), [0; 4]].concat(),
            ),
        ]
        .concat();
        assert_eq!(run(vec![actor(&inventory)]).unwrap(), 1);
    }
}

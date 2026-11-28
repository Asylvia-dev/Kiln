//! Read every live actor, placement, encounter zone and class in the merged load order.
//! The exit status covers schema coverage, complete decoding, target types and known quest actors.
use kiln_formats::{
    bin::latin1,
    esm::{actor, loot, MergedIndex, REC_DELETED},
    loadorder::LoadOrder,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    error::Error,
    path::PathBuf,
    process::ExitCode,
};

type R<T> = Result<T, Box<dyn Error>>;
type Tag = [u8; 4];
const TAGS: [Tag; 4] = [*b"ACHR", *b"NPC_", *b"ECZN", *b"CLAS"];
const EMBRY_REF: u32 = 0x0003550c;
const PLAYER_REF: u32 = 0x14;
const CLAW: [(u32, &str); 3] = [
    (0x0001347a, "LucanValerius"),
    (0x0001347b, "CamillaValerius"),
    (0x00039646, "MS13Arvel"),
];

#[derive(Default)]
struct Problems {
    count: usize,
    examples: Vec<String>,
}

impl Problems {
    fn add(&mut self, msg: String) {
        self.count += 1;
        if self.examples.len() < 8 {
            self.examples.push(msg.replace(['\r', '\n'], " "));
        }
    }

    fn show(&self, label: &str) {
        if self.count != 0 {
            println!(
                "{label} count={} first={}",
                self.count,
                self.examples.join(" | ")
            );
        }
    }
}

#[derive(Default)]
struct Count {
    seen: usize,
    decoded: usize,
    links: usize,
    nulls: usize,
}

struct UnknownValues {
    first_record: u32,
    counts: BTreeMap<Vec<u8>, usize>,
}

#[derive(Default)]
struct Findings {
    counts: BTreeMap<Tag, Count>,
    missing: BTreeMap<u32, (usize, u32)>,
    unknown: BTreeMap<(Tag, Tag, String), UnknownValues>,
    failures: Problems,
    trainer_classes: usize,
    multipliers: usize,
    uncapped: usize,
    skill_values: usize,
}

impl Findings {
    fn record(&mut self, id: u32, tag: Tag, audit: actor::Audit) {
        let count = self.counts.entry(tag).or_default();
        count.decoded += 1;
        count.links += audit.links;
        count.nulls += audit.nulls;
        for target in audit.missing {
            self.missing.entry(target).or_insert((0, id)).0 += 1;
        }
        for value in audit.unknown {
            let values = self
                .unknown
                .entry((tag, value.tag, value.reason))
                .or_insert_with(|| UnknownValues {
                    first_record: id,
                    counts: BTreeMap::new(),
                });
            *values.counts.entry(value.bytes).or_default() += 1;
        }
        for issue in audit.issues {
            self.failures
                .add(format!("{} {id:08X} {issue}", latin1(&tag)));
        }
        for value in audit.damaged.into_iter().chain(audit.unclassified) {
            self.failures.add(format!(
                "{} {id:08X} {} {}",
                latin1(&tag),
                latin1(&value.tag),
                value.reason
            ));
        }
    }

    fn npc_numbers(&mut self, npc: &actor::Npc) {
        if let Some(c) = &npc.configuration {
            if matches!(c.level, actor::NpcLevel::PlayerMultiplier(_)) {
                self.multipliers += 1;
                match c.level_cap() {
                    None => self.uncapped += 1,
                    Some(max) if c.calc_min > max.get() => self.failures.add(format!(
                        "NPC_ {:08X} level minimum {} exceeds maximum {max}",
                        npc.form, c.calc_min
                    )),
                    Some(_) => (),
                }
            }
        }
        if let Some(skills) = &npc.skills {
            self.skill_values += skills.values.len();
            for (skill, value) in actor::Skill::ORDER.into_iter().zip(skills.values) {
                if value > 100 {
                    self.failures.add(format!(
                        "NPC_ {:08X} {skill:?} skill {value} exceeds 100",
                        npc.form
                    ));
                }
            }
        }
    }

    fn trainer(&mut self, class: &actor::Class) {
        let Some(name) = class
            .editor_id
            .as_deref()
            .and_then(|id| id.strip_prefix("Trainer"))
        else {
            return;
        };
        self.trainer_classes += 1;
        let expected = trainer_expectation(name);
        let actual = class
            .data
            .as_ref()
            .map(|d| (d.teaches, d.max_training_level));
        if expected.is_none() || actual != expected {
            self.failures.add(format!(
                "CLAS {:08X} Trainer{name} expected {expected:?}, decoded {actual:?}",
                class.form
            ));
        }
    }

    fn show_unknown_values(&self) {
        if self.unknown.is_empty() {
            println!("preserved unknown values=0");
            return;
        }
        let groups: Vec<_> = self
            .unknown
            .iter()
            .map(|((tag, field, reason), values)| {
                let counts = values
                    .counts
                    .iter()
                    .map(|(bytes, count)| {
                        let hex = bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
                        format!("{hex}:{count}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(
                    "{}/{} {} first={:08X} [{counts}]",
                    latin1(tag),
                    latin1(field),
                    reason.replace(['\r', '\n'], " "),
                    values.first_record
                )
            })
            .collect();
        // Leave room for counts, links, errors and the result inside the 40-line summary.
        for row in groups.chunks(groups.len().div_ceil(16)) {
            println!("NOTE unknown (bytes in file order) {}", row.join(" | "));
        }
    }
}

// Trainer EDIDs give the skill and rank independently of CLAS/DATA's byte indices.
fn trainer_expectation(name: &str) -> Option<(actor::TrainingSkill, u8)> {
    use actor::Skill::*;
    let (skill, cap) = [("Journeyman", 50), ("Expert", 75), ("Master", 90)]
        .into_iter()
        .find_map(|(rank, cap)| Some((name.strip_suffix(rank)?, cap)))?;
    let skill = match skill {
        "OneHanded" => OneHanded,
        "TwoHanded" => TwoHanded,
        "Marksman" => Archery,
        "Block" => Block,
        "Smithing" => Smithing,
        "HeavyArmor" => HeavyArmor,
        "LightArmor" => LightArmor,
        "Pickpocket" => Pickpocket,
        "Lockpick" => Lockpicking,
        "Sneak" => Sneak,
        "Alchemy" => Alchemy,
        "Speechcraft" => Speech,
        "Alteration" => Alteration,
        "Conjuration" => Conjuration,
        "Destruction" => Destruction,
        "Illusion" => Illusion,
        "Restoration" => Restoration,
        "Enchanting" => Enchanting,
        _ => return None,
    };
    Some((actor::TrainingSkill::Skill(skill), cap))
}

fn tag_names(tags: &[Tag]) -> String {
    tags.iter()
        .map(|tag| latin1(tag))
        .collect::<Vec<_>>()
        .join(",")
}

fn ids(forms: &[u32]) -> String {
    forms
        .iter()
        .map(|id| format!("{id:08X}"))
        .collect::<Vec<_>>()
        .join(",")
}

type LootTemplates = BTreeMap<u32, (loot::TemplateFlags, loot::Link)>;

// actor_sources expands LVLN entries. Verify the prefix from loot's own TPLT
// and ACBS projection so two distinct list holders with identical outcomes
// cannot pass as the same boundary.
fn compare_category(
    ix: &MergedIndex,
    templates: &LootTemplates,
    id: u32,
    category: u16,
    suppliers: &actor::Suppliers,
) -> R<bool> {
    let sources = loot::actor_sources(ix, id, category)?.values;
    let chain = suppliers
        .categories
        .iter()
        .find(|c| c.category == category)
        .ok_or("missing roster category")?;
    if chain.actors.first() != Some(&id) {
        return Err("wrong roster root".into());
    }
    let next = |npc: &u32| -> R<loot::Link> {
        let &(flags, template) = templates
            .get(npc)
            .ok_or_else(|| format!("no loot NPC_ {npc:08X}"))?;
        Ok(if flags.uses(category) { template } else { None })
    };
    for edge in chain.actors.windows(2) {
        if next(&edge[0])? != Some(edge[1]) {
            return Err(format!("loot does not inherit {:08X} -> {:08X}", edge[0], edge[1]).into());
        }
    }
    let holder = *chain.actors.last().expect("checked root");
    let target = next(&holder)?
        .and_then(|id| Some((id, ix.get(id)?)))
        .filter(|(_, r)| r.header.flags & REC_DELETED == 0);
    let list = match target {
        Some((id, r)) if r.header.tag == *b"LVLN" => Some(id),
        Some((id, r)) if r.header.tag == *b"NPC_" && !chain.actors.contains(&id) => {
            return Err(format!("roster stops at {holder:08X} before loot NPC_ {id:08X}").into());
        }
        _ => None,
    };
    if chain.needs_pick != list.is_some() || (chain.needs_pick && list != suppliers.leveled) {
        return Err(format!(
            "holder {holder:08X} loot LVLN={list:08X?}, roster pick={} LVLN={:08X?}",
            chain.needs_pick, suppliers.leveled
        )
        .into());
    }
    if !chain.needs_pick && sources != [holder] {
        return Err(format!(
            "roster supplier {holder:08X}, loot suppliers [{}]",
            ids(&sources)
        )
        .into());
    }
    if chain.needs_pick
        && holder != id
        && loot::actor_sources(ix, holder, category)?.values != sources
    {
        return Err(
            format!("loot outcomes differ starting at the list holder {holder:08X}").into(),
        );
    }
    Ok(chain.needs_pick)
}

fn run() -> R<()> {
    let mut args = env::args_os().skip(1);
    let data = PathBuf::from(args.next().ok_or("usage: actor_probe <Skyrim Data>")?);
    if args.next().is_some() {
        return Err("usage: actor_probe <Skyrim Data>".into());
    }
    let ix = MergedIndex::build(&LoadOrder::open(&data)?)?;
    let roster = actor::RosterIndex::build(&ix)?;
    let mut findings = Findings::default();
    for issue in &ix.issues {
        findings.failures.add(format!("index {issue}"));
    }
    for issue in &roster.issues {
        findings.failures.add(format!("roster {issue}"));
    }
    let mut plugins = vec![[0usize; 4]; ix.order().plugins().len()];
    let mut actors = BTreeMap::new();
    let mut loot_templates = LootTemplates::new();
    let (mut concrete, mut deferred, mut disagreements) = (0, 0, 0);
    let mut placements = BTreeMap::new();
    let mut depth_counts = BTreeMap::<usize, usize>::new();
    let mut inherited = vec![0usize; actor::CATEGORIES.len()];
    let mut with_lists = BTreeSet::new();
    let mut differing_unique = Problems::default();
    let mut broken_chains = Problems::default();
    let mut records: Vec<_> = ix
        .records()
        .filter(|(_, r)| TAGS.contains(&r.header.tag) && r.header.flags & REC_DELETED == 0)
        .collect();
    records.sort_unstable_by_key(|(_, r)| (r.contributor, r.header.offset));
    for (id, rec) in records {
        let tag = rec.header.tag;
        let col = TAGS.iter().position(|t| *t == tag).unwrap();
        plugins[rec.contributor][col] += 1;
        findings.counts.entry(tag).or_default().seen += 1;
        let audit = match &tag {
            b"ACHR" => actor::placed(&ix, id).map(|r| {
                placements.insert(id, r.value.base);
                r.audit
            }),
            b"NPC_" => actor::npc(&ix, id).map(|r| {
                match loot::read(&ix, id).map(|row| row.kind) {
                    Ok(loot::LootKind::Actor {
                        template_flags,
                        template,
                        ..
                    }) => {
                        loot_templates.insert(id, (template_flags, template));
                    }
                    Ok(_) => findings
                        .failures
                        .add(format!("loot {id:08X} is not an actor")),
                    Err(e) => findings.failures.add(format!("loot NPC_ {id:08X}: {e}")),
                }
                findings.npc_numbers(&r.value);
                for (&(bit, _), total) in actor::CATEGORIES.iter().zip(&mut inherited) {
                    *total += usize::from(r.value.template_flags.uses(bit));
                }
                actors.insert(id, r.value.editor_id);
                r.audit
            }),
            b"ECZN" => actor::zone(&ix, id).map(|r| r.audit),
            b"CLAS" => actor::class(&ix, id).map(|r| {
                findings.trainer(&r.value);
                r.audit
            }),
            _ => unreachable!(),
        };
        match audit {
            Ok(a) => findings.record(id, tag, a),
            Err(e) => findings.failures.add(format!(
                "{} {} {id:08X} at {}: {e}",
                ix.order().plugins()[rec.contributor].header.name,
                latin1(&tag),
                rec.header.offset
            )),
        }
    }

    for &id in actors.keys() {
        match roster.suppliers(id) {
            Ok(s) => {
                for &(category, name) in actor::CATEGORIES {
                    match compare_category(&ix, &loot_templates, id, category, &s) {
                        Ok(false) => concrete += 1,
                        Ok(true) => deferred += 1,
                        Err(e) => {
                            disagreements += 1;
                            findings
                                .failures
                                .add(format!("supplier {id:08X} {name}: {e}"));
                        }
                    }
                }
                if let (Some(own), Some(supplier)) = (s.recorded_unique, s.base_data_unique) {
                    if own != supplier {
                        differing_unique.add(format!("{id:08X} own={own} supplier={supplier}"));
                    }
                }
                // Each path starts with this actor. A deferred leveled pick is the final edge.
                let depth = s
                    .categories
                    .iter()
                    .map(|c| c.actors.len().saturating_sub(1) + usize::from(c.needs_pick))
                    .max()
                    .unwrap_or(0);
                if s.categories.iter().any(|c| c.needs_pick) != s.leveled.is_some()
                    || s.categories.iter().any(|c| c.actors.first() != Some(&id))
                {
                    findings
                        .failures
                        .add(format!("inconsistent template chains for {id:08X}"));
                }
                *depth_counts.entry(depth).or_default() += 1;
                if s.leveled.is_some() {
                    with_lists.insert(id);
                }
                for msg in s.issues {
                    broken_chains.add(format!("{id:08X} {msg}"));
                }
            }
            Err(e) => {
                disagreements += actor::CATEGORIES.len();
                findings.failures.add(format!("suppliers {id:08X} {e}"));
            }
        }
    }

    // Group by record type so a long mod list cannot turn the summary into one line per plugin.
    for (col, tag) in TAGS.into_iter().enumerate() {
        let c = findings.counts.entry(tag).or_default();
        let by_plugin = ix
            .order()
            .plugins()
            .iter()
            .zip(&plugins)
            .map(|(p, counts)| format!("{}={}", p.header.name, counts[col]))
            .collect::<Vec<_>>()
            .join(" ");
        println!(
            "{} winners={} decoded={} live-links={} explicit-null={} by-plugin {by_plugin}",
            latin1(&tag),
            c.seen,
            c.decoded,
            c.links,
            c.nulls
        );
        let (consumed, ignored) = actor::tags(&tag).ok_or("missing actor schema")?;
        println!(
            "{} consumed=[{}] ignored=[{}]",
            latin1(&tag),
            tag_names(consumed),
            tag_names(ignored)
        );
    }
    println!("NPC_ template-depth (edges from base, includes deferred list) {depth_counts:?}");
    let categories = actor::CATEGORIES
        .iter()
        .zip(inherited)
        .map(|(&(_, name), total)| format!("{name}={total}"))
        .collect::<Vec<_>>()
        .join(" ");
    println!("NPC_ inherited-categories {categories}");
    println!("loot::actor_sources NPC_={} categories={} concrete={concrete} deferred={deferred} disagreements={disagreements}",
        actors.len(), actor::CATEGORIES.len());
    let awaiting_pick = placements
        .values()
        .flatten()
        .filter(|base| with_lists.contains(*base))
        .count();
    println!(
        "deferred LVLN template ACHR={awaiting_pick} NPC_={}",
        with_lists.len()
    );

    let mut never = Vec::new();
    let mut duplicates = Vec::new();
    let mut once = 0;
    for (base, refs) in roster.unique_placements() {
        match refs {
            [] => never.push(base),
            [_] => once += 1,
            _ => duplicates.push(format!("{base:08X}=[{}]", ids(refs))),
        }
    }
    println!(
        "unique bases={} placed-once={once}",
        once + never.len() + duplicates.len()
    );
    differing_unique.show("NOTE own and base-data unique bits differ");
    if !never.is_empty() {
        println!(
            "NOTE unique bases never placed={} first=[{}]",
            never.len(),
            ids(&never[..never.len().min(8)])
        );
    }
    if !duplicates.is_empty() {
        println!(
            "NOTE unique bases placed more than once={} {}",
            duplicates.len(),
            duplicates.join(" ")
        );
    }

    let mut anchors = Vec::new();
    for (base, expected) in CLAW {
        let refs = roster.unique(base).unwrap_or_default();
        let name = actors.get(&base).and_then(Option::as_deref);
        match refs {
            [placed] if name == Some(expected) && placements.get(placed) == Some(&Some(base)) => {
                anchors.push(format!("{expected}={base:08X}->{placed:08X}"))
            }
            _ => findings.failures.add(format!(
                "Golden Claw {expected} {base:08X} EDID={name:?} refs=[{}]",
                ids(refs)
            )),
        }
    }
    match placements.get(&EMBRY_REF).copied().flatten() {
        Some(base) if actors.get(&base).and_then(Option::as_deref) == Some("Embry") => {
            anchors.push(format!("Embry={base:08X}->{EMBRY_REF:08X}"))
        }
        base => findings.failures.add(format!(
            "expected Embry at {EMBRY_REF:08X}, decoded base {base:08X?}"
        )),
    }
    if ix.get(PLAYER_REF).is_some() {
        findings
            .failures
            .add("player reference 00000014 has a record".into());
    } else {
        anchors.push("player=00000014 absent".into());
    }
    // https://en.uesp.net/wiki/Skyrim:Lydia and https://en.uesp.net/wiki/Skyrim:J%27zargo
    // Both scale with the player from level six. Only Lydia stops at fifty.
    for (id, edid, name, cap) in [
        (0x000a2c8e, "HousecarlWhiterun", "Lydia", 50),
        (0x0001c195, "Jzargo", "J'zargo", 0),
    ] {
        let actual = actor::npc(&ix, id)
            .ok()
            .and_then(|r| r.value.configuration)
            .map(|c| (c.level, c.calc_min, c.calc_max));
        let range = if cap == 0 { "6+" } else { "6..50" };
        if actors.get(&id).and_then(Option::as_deref) == Some(edid)
            && actual == Some((actor::NpcLevel::PlayerMultiplier(1000), 6, cap))
        {
            anchors.push(format!("{name}=PCx1({range})"));
        } else {
            findings.failures.add(format!(
                "{name} {id:08X} expected {edid} PCx1({range}), decoded {actual:?}"
            ));
        }
    }
    println!("known actors {}", anchors.join(" "));
    if findings.trainer_classes == 0 || findings.skill_values == 0 {
        findings
            .failures
            .add("no Trainer classes or NPC skill values checked".into());
    }
    println!(
        "numeric anchors Trainer classes={} multiplier ranges={} uncapped={} skill values={}",
        findings.trainer_classes, findings.multipliers, findings.uncapped, findings.skill_values
    );

    if let Some((n, first)) = findings.missing.remove(&PLAYER_REF) {
        println!(
            "NOTE engine-defined player reference {PLAYER_REF:08X} links={n} first={first:08X}"
        );
    }
    if !findings.missing.is_empty() {
        let missing: Vec<_> = findings
            .missing
            .iter()
            .map(|(target, (n, first))| format!("{target:08X} x{n} first={first:08X}"))
            .collect();
        println!("NOTE absent or deleted targets {}", missing.join(" | "));
    }
    findings.show_unknown_values();
    broken_chains.show("NOTE incomplete template chains");
    findings.failures.show("FAIL reader");
    if findings.failures.count != 0 {
        return Err(format!("{} actor audit failures", findings.failures.count).into());
    }
    println!("PASS actor records");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("FAIL {}", e.to_string().replace(['\r', '\n'], " "));
            ExitCode::FAILURE
        }
    }
}

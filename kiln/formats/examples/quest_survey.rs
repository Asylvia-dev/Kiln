//! Installed quest census. Layouts: xEdit, Core/wbDefinitionsTES5.pas (QUST,
//! CTDA, VMAD, INFO, SCEN, CELL, placed references and their base records).
//! https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas
//! PEX: https://github.com/Orvid/Champollion/tree/main/Pex (FileReader and Instruction).
use kiln_formats::bin::{latin1, Cur};
use kiln_formats::bsa::{Archives, Assets};
use kiln_formats::esm::{
    condition::{Argument, Comparison, Condition, RunOn},
    quest::{ActionKind, AliasFill, AliasIndex, AliasKind, AliasLink, AliasValue, QuestReader, Text},
    script::{Script, Trigger, Value, Vmad},
    strings::Table,
};
use kiln_formats::esm::{subrecords, MergedIndex, MergedRecord, REC_DELETED};
use kiln_formats::loadorder::LoadOrder;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::path::Path;

type R<T> = Result<T, Box<dyn Error>>;
type Tag = [u8; 4];
type Fields<'a> = [(Tag, &'a [u8])];
type Set<T> = BTreeSet<T>;
type Counts = BTreeMap<String, usize>;

fn field<'a>(fields: &Fields<'a>, tag: &Tag) -> Option<&'a [u8]> {
    fields.iter().find(|(t, _)| t == tag).map(|(_, b)| *b)
}
fn word(b: &[u8], at: usize) -> R<u16> {
    Ok(Cur::at(b, at).u16()?)
}
fn num(b: &[u8], at: usize) -> R<u32> {
    Ok(Cur::at(b, at).u32()?)
}
fn inc(counts: &mut Counts, key: &str) {
    *counts.entry(key.to_owned()).or_default() += 1;
}
fn summary(counts: &Counts) -> String {
    counts
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(" ")
}

struct Db<'a> {
    ix: &'a MergedIndex,
    named_types: std::cell::RefCell<Set<Tag>>,
    assets: Assets,
    reader: QuestReader<'a>,
}
impl Db<'_> {
    fn rec(&self, id: u32) -> R<&MergedRecord> {
        self.ix
            .get(id)
            .filter(|r| r.header.flags & REC_DELETED == 0)
            .ok_or_else(|| format!("missing live {id:08X}").into())
    }
    fn data(&self, id: u32) -> R<Vec<u8>> {
        Ok(self.ix.data(self.rec(id)?)?.into_owned())
    }
    fn tag(&self, id: u32) -> Tag {
        self.ix.get(id).map_or(*b"????", |r| r.header.tag)
    }
    fn link(&self, id: u32, raw: u32) -> R<u32> {
        Ok(self.ix.resolve(self.rec(id)?, raw)?.map_or(0, |f| f.global))
    }
    fn linked(&self, id: u32, fields: &Fields, tag: &Tag) -> R<u32> {
        field(fields, tag).map_or(Ok(0), |b| self.link(id, num(b, 0)?))
    }
    fn edid(&self, id: u32) -> R<String> {
        Ok(field(&subrecords(&self.data(id)?), b"EDID")
            .map(latin1)
            .unwrap_or_default())
    }
    fn name(&self, id: u32) -> R<String> {
        if self.rec(id).is_err() {
            return Ok(format!("{id:08X}"));
        }
        self.named_types.borrow_mut().insert(self.tag(id));
        Ok(format!("{}:{}[{id:08X}]", latin1(&self.tag(id)), self.edid(id)?))
    }
    fn ids(&self, tag: &Tag) -> Vec<u32> {
        let mut r: Vec<_> = self
            .ix
            .records()
            .filter(|(_, r)| &r.header.tag == tag && r.header.flags & REC_DELETED == 0)
            .collect();
        r.sort_unstable_by_key(|(_, r)| (r.contributor, r.header.offset));
        r.into_iter().map(|(id, _)| id).collect()
    }
    fn local(&self, id: u32, bytes: &[u8], table: Table) -> R<String> {
        Ok(self
            .reader
            .strings
            .lookup(self.rec(id)?, table, bytes)?
            .map(latin1)
            .unwrap_or_default())
    }
}

fn text(field: &Text) -> String {
    field.as_deref().map(latin1).unwrap_or_default()
}

#[derive(Default)]
struct Slice {
    scripts: BTreeMap<String, Set<String>>,
    people: Set<u32>,
    refs: Set<u32>,
    cells: Set<u32>,
    related: Set<u32>,
    quest_contexts: Set<String>,
    packages: Set<u32>,
    rewards: Set<u32>,
    spawn_lists: Set<u32>,
    counts: Counts,
    conditions: BTreeMap<String, Counts>,
}
fn bindings(db: &Db, id: u32, scripts: &[Script], context: &str, slice: &mut Slice) -> R<()> {
    for script in scripts {
        let mut props = Vec::new();
        for property in &script.properties {
            let mut values = Vec::new();
            for value in &property.values {
                let rendered = match value {
                    Value::None => "None".into(),
                    Value::Object(obj) => {
                        let target = obj.form.unwrap_or(0);
                        if db.tag(id) == *b"QUST" && db.tag(target) == *b"QUST" && target != id {
                            slice.related.insert(target);
                        }
                        if db.tag(id) == *b"QUST" && db.tag(target) == *b"LVLI" {
                            slice.rewards.insert(target);
                        }
                        if property.name.to_lowercase().ends_with("crittertypes") && db.tag(target) == *b"FLST" {
                            slice.spawn_lists.insert(target);
                        }
                        let mut name = db.name(target)?;
                        if obj.alias >= 0 {
                            name.push_str(&format!("/alias{}", obj.alias));
                        }
                        name
                    }
                    Value::UnknownTail(bytes) => format!("unknown ({} bytes)", bytes.len()),
                    Value::Text(v) => format!("{v:?}"),
                    Value::Integer(v) => v.to_string(),
                    Value::Float(v) => v.to_string(),
                    Value::Bool(v) => v.to_string(),
                };
                values.push(rendered);
            }
            props.push(format!("{}={}", property.name, values.join(",")));
        }
        println!("BIND {context} {} {}", script.name, props.join(" "));
        slice
            .scripts
            .entry(script.name.to_lowercase())
            .or_default()
            .insert(context.to_owned());
    }
    Ok(())
}

fn show_vmad(db: &Db, id: u32, vm: Option<&Vmad>, slice: &mut Slice) -> R<()> {
    let Some(vm) = vm else { return Ok(()) };
    let context = db.name(id)?;
    bindings(db, id, &vm.scripts, &context, slice)?;
    if let Some(table) = &vm.fragments {
        for f in &table.entries {
            let event = match f.trigger {
                Trigger::Stage { stage, log } => {
                    inc(&mut slice.counts, "stage-fragments");
                    format!("stage={stage} log={log}")
                }
                Trigger::Begin => "event-bit=0".into(),
                Trigger::End => "event-bit=1".into(),
                Trigger::Change => "event-bit=2".into(),
                Trigger::Phase { phase, flags } => format!("phase={phase} flags={flags}"),
                Trigger::Perk { index } => format!("perk={index}"),
            };
            let label = format!("{context} {event}");
            println!("FRAGMENT {label} {}.{}", f.script, f.function);
            slice.scripts.entry(f.script.to_lowercase()).or_default().insert(label);
            inc(&mut slice.counts, "fragment-bindings");
        }
        for alias in &table.aliases {
            let label = format!(
                "{} alias={}",
                db.name(alias.object.form.unwrap_or(0))?,
                alias.object.alias
            );
            bindings(db, id, &alias.scripts, &label, slice)?;
        }
    }
    Ok(())
}

// Non-quest records in the world census can also have scripts.
fn vmad(db: &Db, id: u32, fields: &Fields, slice: &mut Slice) -> R<()> {
    if let Some(b) = field(fields, b"VMAD") {
        show_vmad(db, id, Some(&db.ix.vmad(db.rec(id)?, b)?), slice)?;
    }
    Ok(())
}

fn condition(id: u32, c: &Condition, scope: &str, context: &str, slice: &mut Slice) {
    let Condition::Known(c) = c else {
        println!("COND {context} {id:08X} {c:?}");
        return;
    };
    let value = match c.comparison {
        Comparison::Global(_) => format!("global:{:08X}", c.raw_comparison),
        Comparison::Value(v) => v.to_string(),
    };
    println!(
        "COND {context} {id:08X} {}({:08X},{:08X}) {} {value} flags={:02X} run-on={} ref={:08X} arg3={}",
        c.name,
        c.parameters[0].raw,
        c.parameters[1].raw,
        c.operator.symbol(),
        c.flags,
        c.run_on_code,
        c.raw_reference,
        c.argument3
    );
    inc(slice.conditions.entry(scope.to_owned()).or_default(), c.name);
    for p in &c.parameters {
        if let Some(s) = &p.string {
            println!("COND-STRING {s}");
        }
    }
}

fn quest(db: &Db, id: u32, s: &mut Slice) -> R<()> {
    let q = db.reader.quest(id)?;
    s.quest_contexts.insert(db.name(id)?);
    show_vmad(db, id, q.scripts.as_ref(), s)?;
    if q.name.is_some() {
        println!("QUEST {} {:?}", db.name(id)?, text(&q.name));
    }
    println!("QUEST-FLAGS {:04X} priority={}", q.flags, q.priority);
    for (scope, conditions) in [
        ("quest dialogue", &q.dialogue_conditions),
        ("quest event", &q.event_conditions),
    ] {
        for c in conditions {
            condition(id, c, "quest", scope, s);
        }
    }
    for stage in &q.stages {
        let scope = format!("stage {}", stage.number);
        println!("STAGE {scope} flags={}", stage.flags);
        inc(&mut s.counts, "stages");
        for (i, log) in stage.logs.iter().enumerate() {
            println!("LOG {scope} entry={i} flags={}", log.flags);
            inc(&mut s.counts, "log-entries");
            for c in &log.conditions {
                condition(id, c, "quest", &format!("{scope} log {i}"), s);
            }
            if log.journal.is_some() {
                println!("JOURNAL {scope} {:?}", text(&log.journal));
                inc(&mut s.counts, "journal-texts");
            }
        }
    }
    for obj in &q.objectives {
        inc(&mut s.counts, "objectives");
        let scope = format!("objective {}", obj.number);
        if obj.text.is_some() {
            println!("OBJECTIVE {scope} {:?}", text(&obj.text));
        }
        for target in &obj.targets {
            println!("TARGET {scope} {} flags={}", target.target, target.flags);
            for c in &target.conditions {
                condition(id, c, "quest", &format!("{scope} target {}", target.target), s);
            }
        }
    }
    let mut locations = HashMap::new();
    for alias in &q.aliases {
        let kind = if alias.kind == AliasKind::Location {
            "ALLS"
        } else {
            "ALST"
        };
        let scope = format!("alias {kind} {} {}", alias.id, alias.name);
        println!("ALIAS {scope}");
        inc(&mut s.counts, "aliases");
        let mut location_alias = None;
        for field in &alias.fields {
            let rendered = match &field.value {
                AliasValue::Flags(v) => format!("0x{v:08X}"),
                AliasValue::Form(kind, link) => {
                    let f = link.unwrap_or(0);
                    match kind {
                        AliasLink::UniqueActor => {
                            s.people.insert(f);
                        }
                        AliasLink::ForcedReference => {
                            s.refs.insert(f);
                        }
                        AliasLink::CreatedObject => quest_item(db, f)?,
                        AliasLink::Package => {
                            s.packages.insert(f);
                        }
                        AliasLink::SpecificLocation => {
                            locations.insert(alias.id as i32, f);
                        }
                        AliasLink::RefType => {
                            if let Some(loc) = location_alias.and_then(|a| locations.get(&a)).copied() {
                                for marker in location_refs(db, loc, f)? {
                                    println!("ALIAS-CANDIDATE {scope} {}", db.name(marker)?);
                                }
                            }
                        }
                        _ => {}
                    }
                    db.name(f)?
                }
                AliasValue::Alias(kind, n) => {
                    if *kind == AliasIndex::Location {
                        location_alias = Some(*n);
                    }
                    format!("alias {n}")
                }
                AliasValue::CreateAt { alias, mode } => {
                    format!("{} alias {alias}", if *mode == 0x8000 { "in" } else { "at" })
                }
                AliasValue::Level(n) | AliasValue::NearType(n) => n.to_string(),
                AliasValue::Count(n) => format!("{:02X?}", n.to_le_bytes()),
                AliasValue::FromEvent(b) => format!("{b:02X?}"),
                AliasValue::EventData(b) => format!("{b:02X?}"),
                AliasValue::Inventory { item, count } => format!("{} x{count}", db.name(item.unwrap_or(0))?),
                AliasValue::InventoryExtra {owner, rule, condition} => {
                    format!("owner={} rule={rule:?} condition={condition}", db.name(owner.unwrap_or(0))?)
                }
                AliasValue::Keywords(links) => links
                    .iter()
                    .map(|f| db.name(f.unwrap_or(0)))
                    .collect::<R<Vec<_>>>()?
                    .join(" "),
                AliasValue::Condition(c) => {
                    condition(id, c, "quest", &scope, s);
                    continue;
                }
            };
            println!("ALIAS-FIELD {scope} {} {rendered}", latin1(&field.tag));
        }
    }
    Ok(())
}
fn quest_item(db: &Db, id: u32) -> R<()> {
    let data = db.data(id)?;
    let ff = subrecords(&data);
    let title = field(&ff, b"FULL")
        .map(|b| db.local(id, b, Table::Strings))
        .transpose()?
        .unwrap_or_default();
    let text = if db.tag(id) == *b"BOOK" {
        field(&ff, b"DESC")
            .map(|b| db.local(id, b, Table::DlStrings))
            .transpose()?
    } else {
        None
    };
    println!(
        "QUEST-ITEM {} {title:?} model={} text={text:?}",
        db.name(id)?,
        field(&ff, b"MODL").map(latin1).unwrap_or_default()
    );
    Ok(())
}

fn ref_cell(db: &Db, id: u32) -> R<Option<u32>> {
    let r = db.rec(id)?;
    let Some(cell) = r.cell else { return Ok(None) };
    let Some(world) = r.world else { return Ok(Some(cell)) };
    if db.ix.persistent_cells.get(&world) != Some(&cell) {
        return Ok(Some(cell));
    }
    let data = db.data(id)?;
    let fields = subrecords(&data);
    let b = field(&fields, b"DATA").ok_or("placed ref without transform")?;
    let xy = |at| -> R<i32> { Ok((f32::from_bits(num(b, at)?) / 4096.).floor() as i32) };
    Ok(db.ix.cell_at(world, xy(0)?, xy(4)?).map(|c| c.form))
}
fn physical_anchors(db: &Db, s: &mut Slice) -> R<()> {
    for id in db.ids(b"ACHR") {
        let data = db.data(id)?;
        let base = db.linked(id, &subrecords(&data), b"NAME")?;
        if s.people.contains(&base) {
            s.refs.insert(id);
        }
    }
    for &id in &s.refs {
        if !matches!(&db.tag(id), b"REFR" | b"ACHR") {
            continue;
        }
        if let Some(cell) = ref_cell(db, id)? {
            println!("ANCHOR {} in {}", db.name(id)?, db.name(cell)?);
            s.cells.insert(cell);
        }
    }
    Ok(())
}

// Shortest connected walk in number of navmesh triangles. Endpoints are the
// actual exterior destination doors. A triangle route is one reproducible path.
fn outdoor_route(db: &Db, from: u32, to: u32) -> R<Vec<u32>> {
    use kiln_formats::navmesh::Navmesh;
    use std::collections::VecDeque;
    let cell = |id| -> R<u32> { ref_cell(db, id)?.ok_or_else(|| format!("door {id:08X} lacks cell").into()) };
    let start_cell = cell(from)?;
    let end_cell = cell(to)?;
    let cells: HashMap<_, _> = db.ix.cells().map(|((w, x, y), c)| (c.form, (w, x, y))).collect();
    let (world, x0, y0) = cells[&start_cell];
    let (w, x1, y1) = cells[&end_cell];
    if world != w {
        return Err("route spans different worldspaces".into());
    }
    let mut meshes = BTreeMap::new();
    let mut mesh_cell = HashMap::new();
    let mut endpoints = HashMap::new();
    for (&cell, &(w, x, y)) in &cells {
        if w != world
            || !(x0.min(x1) - 4..=x0.max(x1) + 4).contains(&x)
            || !(y0.min(y1) - 4..=y0.max(y1) + 4).contains(&y)
        {
            continue;
        }
        for &id in db.ix.children(cell) {
            if db.tag(id) != *b"NAVM" {
                continue;
            }
            let data = db.data(id)?;
            let fields = subrecords(&data);
            let Some(b) = field(&fields, b"NVNM") else { continue };
            let mut mesh = Navmesh::read(id, b)?;
            for link in &mut mesh.links {
                link.mesh = db.link(id, link.mesh)?;
            }
            for door in &mesh.doors {
                let d = db.link(id, door.door)?;
                if d == from || d == to {
                    endpoints.entry(d).or_insert_with(Set::new).insert((id, door.tri));
                }
            }
            mesh_cell.insert(id, cell);
            meshes.insert(id, mesh);
        }
    }
    // Some one-way exits have no NAVM door triangle. Anchor those at the
    // nearest exterior walkable triangle centre and print the gap in game units.
    for door in [from, to] {
        if endpoints.contains_key(&door) {
            continue;
        }
        let data = db.data(door)?;
        let fields = subrecords(&data);
        let other = db.linked(door, &fields, b"XTEL")?;
        let interior = db.data(other)?;
        let other_fields = subrecords(&interior);
        let teleport = field(&other_fields, b"XTEL").ok_or("interior door lacks XTEL")?;
        let mut c = Cur::at(teleport, 4);
        let pos = c.vec3()?;
        let mut nearest = None;
        for (&id, m) in &meshes {
            if mesh_cell[&id] != cell(door)? {
                continue;
            }
            for (i, t) in m.tris.iter().enumerate() {
                let dist = (0..3)
                    .map(|axis| {
                        let centre = t.v.iter().map(|&v| m.verts[v as usize][axis]).sum::<f32>() / 3.;
                        (centre - pos[axis]).powi(2)
                    })
                    .sum::<f32>();
                if nearest.is_none_or(|(best, _)| dist < best) {
                    nearest = Some((dist, (id, i as u16)));
                }
            }
        }
        if let Some((dist, node)) = nearest {
            println!(
                "ROUTE-ANCHOR {door:08X} XTEL arrival {pos:?} nearest triangle {:08X}/{} centre gap={:.1} units",
                node.0,
                node.1,
                dist.sqrt()
            );
            endpoints.insert(door, Set::from([node]));
        }
    }
    let start = endpoints
        .get(&from)
        .ok_or_else(|| format!("no navmesh triangle for door {from:08X}"))?;
    let end = endpoints
        .get(&to)
        .ok_or_else(|| format!("no navmesh triangle for door {to:08X}"))?;
    let mut queue = VecDeque::new();
    let mut prev = HashMap::new();
    for &node in start {
        queue.push_back(node);
        prev.insert(node, node);
    }
    while let Some(node @ (id, t)) = queue.pop_front() {
        if end.contains(&node) {
            let mut path = vec![mesh_cell[&id]];
            let mut step = node;
            while prev[&step] != step {
                step = prev[&step];
                path.push(mesh_cell[&step.0]);
            }
            path.reverse();
            path.dedup();
            return Ok(path);
        }
        let m = &meshes[&id];
        let tri = &m.tris[t as usize];
        for k in 0..3 {
            if tri.edge[k] < 0 || m.broken.contains(&(t, k as u8)) {
                continue;
            }
            let n = if tri.external(k) {
                let l = &m.links[tri.edge[k] as usize];
                if l.kind != 0 || !meshes.get(&l.mesh).is_some_and(|m| (l.tri as usize) < m.tris.len()) {
                    continue;
                }
                (l.mesh, l.tri)
            } else {
                (id, tri.edge[k] as u16)
            };
            if let std::collections::hash_map::Entry::Vacant(e) = prev.entry(n) {
                e.insert(node);
                queue.push_back(n);
            }
        }
    }
    Err("exterior door triangles disconnected inside search window".into())
}
fn route(db: &Db, quest: u32, s: &mut Slice) -> R<()> {
    physical_anchors(db, s)?;
    if !db.edid(quest)?.eq_ignore_ascii_case("MS13") {
        return Ok(());
    }
    // Scope the named itinerary, including the Sanctum shortcut back outside.
    // Other quests use only their own reference/unique-actor anchor cells.
    let interior = |edid: &str| {
        db.ix
            .interior_by_edid()
            .get(edid)
            .copied()
            .ok_or_else(|| format!("missing interior {edid}"))
    };
    let shop = interior("RiverwoodRiverwoodTrader")?;
    let temple = interior("BleakFallsBarrow01")?;
    let sanctum = interior("BleakFallsBarrow02")?;
    s.cells.extend([shop, temple, sanctum]);
    let exits = |cell| -> R<Vec<u32>> {
        let mut doors = Vec::new();
        for r in db.ix.placements(cell)? {
            if let Some(t) = r.teleport {
                if db.rec(t.door)?.world.is_some() {
                    doors.push(t.door);
                }
            }
        }
        doors.sort();
        Ok(doors)
    };
    let shop_doors = exits(shop)?;
    for (label, a, b) in [
        ("out", shop_doors.clone(), exits(temple)?),
        ("return", exits(sanctum)?, shop_doors),
    ] {
        let mut best = None;
        let mut errors = Vec::new();
        for &from in &a {
            for &to in &b {
                match outdoor_route(db, from, to) {
                    Ok(path)
                        if best
                            .as_ref()
                            .is_none_or(|(_, _, p): &(u32, u32, Vec<u32>)| path.len() < p.len()) =>
                    {
                        best = Some((from, to, path))
                    }
                    Ok(_) => {}
                    Err(e) => errors.push(e.to_string()),
                }
            }
        }
        let (from, to, path) = best.ok_or_else(|| format!("{label} route {a:x?} -> {b:x?}: {errors:?}"))?;
        let names = path.iter().map(|&c| db.name(c)).collect::<R<Vec<_>>>()?;
        println!("ROUTE {label} {from:08X} -> {to:08X} {}", names.join(" > "));
        s.cells.extend(path);
    }
    Ok(())
}

fn responses(db: &Db, id: u32, scope: &str, s: &mut Slice) -> R<()> {
    let (chain, source) = db.reader.response_source(id)?;
    for shared in chain {
        println!("SHARED {id:08X} -> {}", db.name(shared)?);
    }
    for response in &source.responses {
        if response.text.is_none() {
            continue;
        }
        let number = response.number;
        let text = text(&response.text);
        let mut audio = false;
        let mut lip = false;
        let mut files = Vec::new();
        for path in response.voice.recordings.iter().flat_map(|file| file.paths()) {
            let mut a = false;
            let mut l = false;
            if path.ends_with(".fuz") {
                let buf = db.assets.read(&path)?.ok_or("indexed voice missing")?;
                if buf.get(..4) != Some(b"FUZE") || num(&buf, 4)? != 1 {
                    return Err(format!("invalid FUZ {path}").into());
                }
                let len = num(&buf, 8)? as usize;
                if 12 + len > buf.len() {
                    return Err(format!("short FUZ {path}").into());
                }
                a = buf.len() > 12 + len;
                l = len > 0;
            } else if path.ends_with(".lip") {
                l = true;
            } else {
                a = true;
            }
            audio |= a;
            lip |= l;
            files.push(format!("{path}(audio={a},lip={l})"));
        }
        println!("RESPONSE {scope} {id:08X}/{number} {text:?} {}", files.join(" "));
        inc(&mut s.counts, &format!("{scope}-response-lines"));
        if audio {
            inc(&mut s.counts, &format!("{scope}-voiced-lines"));
        }
        if lip {
            inc(&mut s.counts, &format!("{scope}-lip-lines"));
        }
    }
    Ok(())
}
fn dialogue(db: &Db, q: u32, s: &mut Slice) -> R<()> {
    let edid = db.edid(q)?.to_lowercase();
    let mut family = Set::from([q]);
    for id in db.ids(b"QUST") {
        if db.edid(id)?.to_lowercase().starts_with(&edid) {
            family.insert(id);
        }
    }
    let mut actors = Set::new();
    for qid in db.ids(b"QUST") {
        let quest = db.reader.quest(qid)?;
        if family.contains(&qid) && q != qid {
            println!(
                "RELATED {} direct-quest-property={}",
                db.name(qid)?,
                s.related.contains(&qid)
            );
            show_vmad(db, qid, quest.scripts.as_ref(), s)?;
        }
        for alias in &quest.aliases {
            if alias.kind != AliasKind::Reference {
                continue;
            }
            if let AliasFill::UniqueActor(Some(id)) | AliasFill::ForcedReference(Some(id)) = alias.fill() {
                if s.people.contains(&id)
                    || (db.tag(id) == *b"ACHR"
                        && s.people.contains(&db.linked(id, &subrecords(&db.data(id)?), b"NAME")?))
                {
                    actors.insert((qid, alias.id));
                }
            }
        }
    }
    let mut topic_quests = BTreeMap::new();
    let mut topics = Set::new();
    let mut scene_topics = Set::new();
    for id in db.ids(b"DIAL") {
        topic_quests.insert(id, db.reader.topic(id)?.quest.unwrap_or(0));
    }
    for id in db.ids(b"SCEN") {
        let scene = db.reader.scene(id)?;
        let owner = scene.quest.unwrap_or(0);
        let actor = scene
            .actors
            .iter()
            .map(|a| a.alias)
            .chain(scene.actions.iter().filter_map(|a| a.actor))
            .any(|a| actors.contains(&(owner, a as u32)));
        if !family.contains(&owner) && !actor {
            continue;
        }
        let scope = if owner == q {
            "quest"
        } else if family.contains(&owner) {
            "related"
        } else {
            "speaker"
        };
        let name = db.name(id)?;
        if owner == q {
            s.quest_contexts.insert(name.clone());
        }
        println!("SCENE {scope} {name} owner={}", db.name(owner)?);
        inc(&mut s.counts, &format!("{scope}-scenes"));
        show_vmad(db, id, scene.scripts.as_ref(), s)?;
        for (i, p) in scene.phases.iter().enumerate() {
            println!("PHASE {name} {i}");
            inc(&mut s.counts, &format!("{scope}-phases"));
            if let Some(n) = &p.name {
                println!("SCENE-NAME {n:?}");
            }
            for (phase, conditions) in [("start", &p.start), ("completion", &p.completion)] {
                for c in conditions {
                    condition(id, c, "scene", &format!("{name} phase={i} {phase}"), s);
                }
            }
        }
        for a in &scene.actors {
            println!("SCENE-ALIAS {}", a.alias);
        }
        for a in &scene.actions {
            println!(
                "ACTION type={}",
                match a.kind {
                    ActionKind::Dialogue => 0,
                    ActionKind::Package => 1,
                    ActionKind::Timer => 2,
                    ActionKind::Unknown { code, .. } => code,
                }
            );
            if let Some(n) = &a.name {
                println!("SCENE-NAME {n:?}");
            }
            if let Some(actor) = a.actor {
                println!("SCENE-ALIAS {actor}");
            }
            if let Some(start) = a.start {
                println!("ACTION-SNAM {start:08X}");
            }
            if let Some(end) = a.end {
                println!("ACTION-ENAM {end:08X}");
            }
            if let Some(seconds) = a.seconds {
                println!("ACTION-SNAM {:08X}", seconds.to_bits());
            }
            for link in a.packages.iter().chain(a.topic.iter()) {
                let target = link.unwrap_or(0);
                println!("ACTION-LINK {}", db.name(target)?);
                match &db.tag(target) {
                    b"DIAL" => {
                        scene_topics.insert(target);
                    }
                    b"PACK" => {
                        s.packages.insert(target);
                    }
                    _ => {}
                }
            }
        }
        for c in &scene.conditions {
            condition(id, c, "scene", &name, s);
        }
    }
    for (&id, &topic) in db.reader.info_parents() {
        let owner = topic_quests.get(&topic).copied().unwrap_or(0);
        let info = db.reader.info(id)?;
        let mut explicit = info.speaker.is_some_and(|speaker| s.people.contains(&speaker));
        let mut quest_condition = false;
        for c in &info.conditions {
            let Condition::Known(c) = c else { continue };
            match (c.function, &c.parameters[0].value) {
                (72 | 84, Argument::Form(Some(f))) => explicit |= s.people.contains(f),
                (1 | 45 | 136 | 403 | 624, Argument::Form(Some(f))) => {
                    explicit |= s.refs.contains(f) && db.tag(*f) == *b"ACHR"
                }
                (566, Argument::Alias(a)) => explicit |= actors.contains(&(owner, *a as u32)),
                (56 | 58 | 59 | 79 | 543 | 629, Argument::Form(Some(f))) => quest_condition |= *f == q,
                _ => {}
            }
            if let RunOn::Reference(Some(f)) = c.run_on {
                explicit |= s.refs.contains(&f) && db.tag(f) == *b"ACHR";
            }
        }
        if !family.contains(&owner) && !explicit && !quest_condition && !scene_topics.contains(&topic) {
            continue;
        }
        let scope = if owner == q {
            "quest"
        } else if family.contains(&owner) {
            "related"
        } else {
            "speaker"
        };
        if topics.insert(topic) {
            let t = db.reader.topic(topic)?;
            let prompt = text(&t.name);
            println!(
                "TOPIC {scope} {} owner={} branch={} {prompt:?}",
                db.name(topic)?,
                db.name(owner)?,
                db.name(t.branch.unwrap_or(0))?
            );
            inc(&mut s.counts, &format!("{scope}-topics"));
        }
        let prompt = text(&info.prompt);
        println!(
            "INFO {scope} {id:08X} topic={topic:08X} speaker={} prompt={prompt:?}",
            db.name(info.speaker.unwrap_or(0))?
        );
        inc(&mut s.counts, &format!("{scope}-infos"));
        for link in &info.links {
            println!("INFO-LINK {}", db.name(link.unwrap_or(0))?);
        }
        for c in &info.conditions {
            condition(id, c, &format!("{scope}-talk"), "INFO", s);
        }
        if let Some(f) = info.walk_away {
            println!("INFO-LINK {}", db.name(f)?);
        }
        if owner == q {
            s.quest_contexts.insert(db.name(id)?);
        }
        show_vmad(db, id, info.scripts.as_ref(), s)?;
        responses(db, id, scope, s)?;
    }
    for (topic, owner) in topic_quests {
        if family.contains(&owner) && !topics.contains(&topic) {
            let scope = if owner == q { "quest" } else { "related" };
            inc(&mut s.counts, &format!("{scope}-topics"));
            println!(
                "TOPIC {scope} {} owner={} no winning child INFO",
                db.name(topic)?,
                db.name(owner)?
            );
        }
    }
    Ok(())
}

#[derive(Default)]
struct Content {
    inspected: Set<u32>,
    records: Set<Tag>,
    races: Set<u32>,
    npcs: Set<u32>,
    containers: Set<u32>,
    lists: Set<u32>,
    sound: Set<u32>,
    sound_files: BTreeMap<String, bool>,
    placements: Counts,
}

fn media(db: &Db, path: &str, dir: &str) -> R<(String, bool)> {
    let normalized = kiln_formats::norm_path(path);
    let path = normalized.strip_prefix("data\\").unwrap_or(&normalized).to_owned();
    let mut candidates = vec![path.clone()];
    if !path.starts_with(&format!("{dir}\\")) {
        candidates.push(format!("{dir}\\{path}"));
    }
    for name in candidates.clone() {
        if name.ends_with(".wav") {
            candidates.push(format!("{}.xwm", &name[..name.len() - 4]));
        }
    }
    for name in &candidates {
        if db.assets.contains(name)? {
            return Ok((name.clone(), true));
        }
    }
    Ok((candidates.join("|"), false))
}
fn sound(db: &Db, id: u32, c: &mut Content) -> R<()> {
    if id == 0 || !c.sound.insert(id) {
        return Ok(());
    }
    let tag = db.tag(id);
    c.records.insert(tag);
    let data = db.data(id)?;
    let fields = subrecords(&data);
    let name = db.name(id)?;
    println!("AUDIO-RECORD {name}");
    for (t, b) in fields {
        if matches!((&tag, &t), (b"SNDR", b"ANAM") | (b"MUST", b"ANAM" | b"BNAM")) {
            let p = latin1(b);
            if p.is_empty() {
                continue;
            }
            let (path, exists) = media(db, &p, if tag == *b"MUST" { "music" } else { "sound" })?;
            println!("AUDIO-FILE {name} {path} exists={exists}");
            c.sound_files.insert(path, exists);
        }
        let stride = match (&tag, &t) {
            (b"MUSC", b"TNAM")
            | (b"MUST", b"SNAM")
            | (b"ASPC", b"SNAM" | b"RDAT" | b"BNAM")
            | (b"REGN", b"RDMO")
            | (b"SOUN", b"SDSC")
            | (b"SNDR", b"SNAM" | b"GNAM" | b"ONAM") => 4,
            (b"REGN", b"RDSA") => 12,
            _ => continue,
        };
        for entry in b.chunks(stride) {
            let next = db.link(id, num(entry, 0)?)?;
            if next != 0 {
                println!("AUDIO-LINK {name} {} {}", latin1(&t), db.name(next)?);
                sound(db, next, c)?;
            }
        }
    }
    Ok(())
}
fn examine(db: &Db, id: u32, s: &mut Slice, c: &mut Content) -> R<()> {
    if id == 0 || !c.inspected.insert(id) {
        return Ok(());
    }
    let tag = db.tag(id);
    c.records.insert(tag);
    let data = db.data(id)?;
    let fields = subrecords(&data);
    vmad(db, id, &fields, s)?;
    match &tag {
        b"LVLI" | b"LVLN" => {
            c.lists.insert(id);
            println!(
                "LEVEL-LIST {} chance-none={} flags={} global={}",
                db.name(id)?,
                field(&fields, b"LVLD").and_then(|b| b.first()).unwrap_or(&0),
                field(&fields, b"LVLF").and_then(|b| b.first()).unwrap_or(&0),
                db.name(db.linked(id, &fields, b"LVLG")?)?
            );
            for (_, b) in fields.iter().filter(|(t, _)| t == b"LVLO") {
                let item = db.link(id, num(b, 4)?)?;
                println!(
                    "LEVEL-ENTRY {} level={} {} x{}",
                    db.name(id)?,
                    word(b, 0)?,
                    db.name(item)?,
                    word(b, 8)?
                );
                examine(db, item, s, c)?;
            }
        }
        b"NPC_" | b"CONT" => {
            if tag == *b"NPC_" {
                c.npcs.insert(id);
                let template = db.linked(id, &fields, b"TPLT")?;
                let race = db.linked(id, &fields, b"RNAM")?;
                let flags = field(&fields, b"ACBS").ok_or("NPC without ACBS")?;
                println!(
                    "ACTOR-BASE {} female={} declared-race={} template={} inherit={:04X} death-item={}",
                    db.name(id)?,
                    num(flags, 0)? & 1 != 0,
                    db.name(race)?,
                    db.name(template)?,
                    word(flags, 18)?,
                    db.name(db.linked(id, &fields, b"INAM")?)?
                );
                for (_, b) in fields.iter().filter(|(t, _)| t == b"PKID") {
                    let pkg = db.link(id, num(b, 0)?)?;
                    println!("ACTOR-PACKAGE {id:08X} {}", db.name(pkg)?);
                    examine(db, pkg, s, c)?;
                }
                examine(db, template, s, c)?;
                if word(flags, 18)? & 1 == 0 || template == 0 {
                    examine(db, race, s, c)?;
                }
                examine(db, db.linked(id, &fields, b"INAM")?, s, c)?;
            } else {
                c.containers.insert(id);
                println!("CONTAINER {}", db.name(id)?);
            }
            for (_, b) in fields.iter().filter(|(t, _)| t == b"CNTO") {
                let item = db.link(id, num(b, 0)?)?;
                println!("INVENTORY {} {} x{}", db.name(id)?, db.name(item)?, num(b, 4)? as i32);
                examine(db, item, s, c)?;
            }
        }
        b"RACE" => {
            c.races.insert(id);
            let mut graph = false;
            let mut sex = "";
            for (t, b) in fields {
                match &t {
                    b"MNAM" => sex = "male",
                    b"FNAM" => sex = "female",
                    b"NAM3" => graph = true,
                    b"NAM4" => graph = false,
                    b"ANAM" | b"MODL" if t == *b"ANAM" || graph => {
                        let (p, exists) = media(db, &latin1(b), "meshes")?;
                        println!(
                            "RIG {} {sex} {} {p} exists={exists}",
                            db.name(id)?,
                            if graph { "behavior" } else { "skeleton" }
                        );
                    }
                    _ => {}
                }
            }
        }
        b"SOUN" | b"ASPC" => sound(db, id, c)?,
        _ => {}
    }
    Ok(())
}
fn places(db: &Db, s: &mut Slice) -> R<()> {
    let mut content = Content::default();
    let c = &mut content;
    let mut actor_bases = Set::new();
    let mut placed_actors = Set::new();
    let mut residents: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &pc in db.ix.persistent_cells.values() {
        for &id in db.ix.children(pc) {
            if !matches!(&db.tag(id), b"REFR" | b"ACHR" | b"PHZD" | b"PGRE") {
                continue;
            }
            if let Some(cell) = ref_cell(db, id)? {
                if s.cells.contains(&cell) {
                    residents.entry(cell).or_default().push(id);
                }
            }
        }
    }
    let xy: HashMap<_, _> = db.ix.cells().map(|((_, x, y), c)| (c.form, (x, y))).collect();
    for cell in s.cells.clone() {
        let data = db.data(cell)?;
        let fields = subrecords(&data);
        let cell_name = db.name(cell)?;
        let mut counts = Counts::new();
        for (t, b) in &fields {
            if matches!(t, b"XCAS" | b"XCMO" | b"XCLR") {
                for raw in b.chunks(4) {
                    let id = db.link(cell, num(raw, 0)?)?;
                    println!("CELL-SOUND {cell_name} {} {}", latin1(t), db.name(id)?);
                    sound(db, id, c)?;
                }
            }
        }
        let mut ids = db.ix.children(cell).to_vec();
        ids.extend(residents.remove(&cell).unwrap_or_default());
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let tag = db.tag(id);
            c.records.insert(tag);
            if !matches!(
                &tag,
                b"REFR" | b"ACHR" | b"PHZD" | b"PGRE" | b"PMIS" | b"PARW" | b"PBAR" | b"PBEA" | b"PCON" | b"PFLA"
            ) {
                continue;
            }
            let data = db.data(id)?;
            let fields = subrecords(&data);
            let base = db.linked(id, &fields, b"NAME")?;
            let typ = latin1(&db.tag(base));
            inc(&mut counts, &typ);
            inc(&mut c.placements, &typ);
            if tag == *b"ACHR" {
                actor_bases.insert(base);
                placed_actors.insert(id);
            }
            inc(&mut s.counts, "placements");
            vmad(db, id, &fields, s)?;
            if matches!(
                &db.tag(base),
                b"ACTI" | b"CONT" | b"DOOR" | b"NPC_" | b"LVLN" | b"TACT" | b"KEYM" | b"SOUN"
            ) || field(&fields, b"VMAD").is_some()
            {
                println!(
                    "PLACED {cell_name} {} {} flags={:08X}",
                    db.name(id)?,
                    db.name(base)?,
                    db.rec(id)?.header.flags
                );
            }
            for (t, b) in &fields {
                match t {
                    b"XTEL" => {
                        let door = db.link(id, num(b, 0)?)?;
                        println!(
                            "DOOR {cell_name} {id:08X} {} -> {door:08X} {}",
                            db.name(base)?,
                            db.name(ref_cell(db, door)?.unwrap_or(0))?
                        );
                        inc(&mut s.counts, "teleport-ends");
                    }
                    b"XLOC" => {
                        println!(
                            "LOCK {cell_name} {id:08X} level={} key={} flags={}",
                            b[0],
                            db.name(db.link(id, num(b, 4)?)?)?,
                            b[8]
                        );
                        inc(&mut s.counts, "locks");
                    }
                    b"XLKR" if b.len() >= 4 => {
                        let linked = db.link(id, num(b, b.len() - 4)?)?;
                        println!("LINKED-REF {id:08X} -> {}", db.name(linked)?);
                    }
                    _ => {}
                }
            }
            examine(db, base, s, c)?;
        }
        inc(
            &mut s.counts,
            if xy.contains_key(&cell) {
                "exteriors"
            } else {
                "interiors"
            },
        );
        let region = xy.get(&cell).map_or("interior".into(), |(x, y)| format!("({x},{y})"));
        println!(
            "CELL {cell_name} {region} refs={} {}",
            counts.values().sum::<usize>(),
            summary(&counts)
        );
    }
    for id in s.rewards.clone() {
        examine(db, id, s, c)?;
    }
    for id in s.spawn_lists.clone() {
        let data = db.data(id)?;
        for (tag, b) in subrecords(&data) {
            if tag == *b"LNAM" {
                let form = db.link(id, num(b, 0)?)?;
                println!("SPAWN-CHOICE {} {}", db.name(id)?, db.name(form)?);
                examine(db, form, s, c)?;
            }
        }
    }
    let mut traits = Set::new();
    for id in &actor_bases {
        let mut names = Vec::new();
        for actor in outcomes(db, *id, true)? {
            traits.insert(actor);
            let data = db.data(actor)?;
            let race = db.linked(actor, &subrecords(&data), b"RNAM")?;
            names.push(format!("{} ({})", db.name(actor)?, db.name(race)?));
        }
        println!("ACTOR-TRAITS {} {} [{}]", db.name(*id)?, names.len(), names.join(", "));
    }
    let mut loot = Set::new();
    for &id in &c.containers {
        let items = outcomes(db, id, false)?;
        let names = items.iter().map(|&i| db.name(i)).collect::<R<Vec<_>>>()?;
        println!(
            "CONTAINER-OUTCOMES {} {} [{}]",
            db.name(id)?,
            items.len(),
            names.join(", ")
        );
        loot.extend(items);
    }
    external_inventory(db, &placed_actors)?;
    println!(
        "OUTCOMES actor-bases={} actor-trait-sources={} possible-container-items={}",
        actor_bases.len(),
        traits.len(),
        loot.len()
    );
    let mut audio_types = Counts::new();
    for &id in &c.sound {
        inc(&mut audio_types, &latin1(&db.tag(id)));
    }
    println!("AUDIO-TOTAL {}", summary(&audio_types));
    for id in s.packages.clone() {
        examine(db, id, s, c)?;
    }
    for tag in [*b"CELL", *b"WRLD", *b"QUST", *b"INFO", *b"DIAL", *b"SCEN", *b"DLBR"] {
        c.records.insert(tag);
    }
    println!("BASE-TOTAL {}", summary(&c.placements));
    c.records.extend(db.named_types.borrow().iter().copied());
    println!(
        "CONTENT-TYPES {}",
        c.records.iter().map(|t| latin1(t)).collect::<Vec<_>>().join(" ")
    );
    // Audit of kiln-formats/src (TES5 only). Generic record walking alone
    // is not a typed reader. "Yes" covers the data used by this census.
    let mut coverage: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for tag in &c.records {
        let status = match tag {
            b"NAVM" | b"LAND" => "yes",
            b"ACHR" | b"ACTI" | b"ALCH" | b"AMMO" | b"ARMO" | b"ARMA" | b"BOOK" | b"CELL" | b"CONT" | b"DOOR"
            | b"FLOR" | b"FURN" | b"IDLE" | b"IDLM" | b"INGR" | b"KEYM" | b"LCTN" | b"LIGH" | b"MISC" | b"MSTT"
            | b"NPC_" | b"OTFT" | b"PACK" | b"RACE" | b"REFR" | b"SCRL" | b"SLGM" | b"SPEL" | b"MGEF" | b"PROJ"
            | b"STAT" | b"TREE" | b"TXST" | b"WEAP" | b"WRLD" | b"ADDN" | b"MOVS" | b"TACT" | b"LTEX" | b"GRAS"
            | b"MATO" | b"LGTM" => "partly",
            _ => "no",
        };
        coverage.entry(status).or_default().push(latin1(tag));
    }
    for (status, tags) in coverage {
        println!("FORMAT-READERS {status} {}", tags.join(" "));
    }
    println!("CONTENT actors-and-templates={} races={} containers={} LVLN={} LVLI={} sound-records={} audio-files={} present={}",c.npcs.len(),c.races.len(),c.containers.len(),c.lists.iter().filter(|&&id|db.tag(id)==*b"LVLN").count(),c.lists.iter().filter(|&&id|db.tag(id)==*b"LVLI").count(),c.sound.len(),c.sound_files.len(),c.sound_files.values().filter(|&&v|v).count());
    Ok(())
}

// Skyrim PEX is big-endian. Only a call instruction creates a call edge. A
// matching string in the string table (or a function with the same name in an
// unrelated class) is not evidence of a native call.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Call {
    class: String,
    method: String,
}
#[derive(Clone, Default)]
struct Function {
    name: String,
    state: String,
    native: bool,
    calls: Set<Call>,
    sites: Vec<String>,
}
#[derive(Default)]
struct Pex {
    size: usize,
    name: String,
    parent: String,
    functions: Vec<Function>,
    auto: Set<String>,
    properties: Vec<String>,
    vars: HashMap<String, String>,
}
struct Bytecode<'a> {
    c: Cur<'a>,
    strings: Vec<String>,
}
impl Bytecode<'_> {
    fn u16(&mut self) -> R<u16> {
        Ok(u16::from_be_bytes(self.c.bytes(2)?.try_into()?))
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_be_bytes(self.c.bytes(4)?.try_into()?))
    }
    fn string(&mut self) -> R<String> {
        let n = self.u16()?;
        Ok(latin1(self.c.bytes(n as usize)?))
    }
    fn symbol(&mut self) -> R<String> {
        let i = self.u16()?;
        self.strings
            .get(i as usize)
            .cloned()
            .ok_or_else(|| format!("invalid PEX string index {i}").into())
    }
    fn value(&mut self) -> R<String> {
        Ok(match self.c.u8()? {
            0 => "None".into(),
            1 => self.symbol()?,
            2 => format!("{:?}", self.symbol()?),
            3 => (self.u32()? as i32).to_string(),
            4 => f32::from_bits(self.u32()?).to_string(),
            5 => (self.c.u8()? != 0).to_string(),
            t => return Err(format!("unknown PEX value {t}").into()),
        })
    }
    fn function(&mut self, name: String, state: &str, vars: &HashMap<String, String>) -> R<Function> {
        self.c.skip(8)?;
        let native = self.c.u8()? & 2 != 0;
        let mut types = vars.clone();
        for _ in 0..2 {
            for _ in 0..self.u16()? {
                let var = self.symbol()?.to_lowercase();
                types.insert(var, self.symbol()?);
            }
        }
        let mut f = Function {
            name,
            state: state.into(),
            native,
            ..Default::default()
        };
        const WIDTH: [u8; 36] = [
            0, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 1, 2, 2, 3, 2, 3, 1, 3, 3, 3, 2, 2, 3, 3, 4, 4,
        ];
        for _ in 0..self.u16()? {
            let op = self.c.u8()?;
            let width = *WIDTH
                .get(op as usize)
                .ok_or_else(|| format!("unknown Skyrim opcode {op}"))?;
            let mut a = Vec::new();
            for _ in 0..width {
                a.push(self.value()?);
            }
            if (23..=25).contains(&op) {
                if self.c.u8()? != 3 {
                    return Err("call arity is not integer".into());
                }
                let n = self.u32()?;
                for _ in 0..n {
                    a.push(self.value()?);
                }
            }
            let receiver = |v: &str| {
                if v.eq_ignore_ascii_case("self") {
                    "@self".into()
                } else {
                    types.get(&v.to_lowercase()).cloned().unwrap_or_else(|| format!("?{v}"))
                }
            };
            let (class, method) = match op {
                13 | 14 => {
                    f.sites.push(format!(
                        "{} {} <- {}",
                        if op == 13 { "assign" } else { "cast" },
                        a[0],
                        a[1]
                    ));
                    continue;
                }
                23 => (receiver(&a[1]), a[0].clone()),
                24 => ("@parent".to_owned(), a[0].clone()),
                25 => (a[0].clone(), a[1].clone()),
                28 | 29 => (
                    receiver(&a[1]),
                    format!("{}.{}", a[0], if op == 28 { "get" } else { "set" }),
                ),
                _ => continue,
            };
            f.sites.push(format!("{class}.{method}({})", a.join(",")));
            f.calls.insert(Call {
                class: class.to_lowercase(),
                method: method.to_lowercase(),
            });
        }
        Ok(f)
    }
    fn parse(bytes: &[u8]) -> R<Pex> {
        let mut r = Bytecode {
            c: Cur::new(bytes),
            strings: Vec::new(),
        };
        if r.u32()? != 0xFA57C0DE || r.c.u8()? != 3 || r.c.u8()? != 2 || r.u16()? != 1 {
            return Err("expected Skyrim PEX 3.2".into());
        }
        r.c.skip(8)?;
        for _ in 0..3 {
            r.string()?;
        }
        for _ in 0..r.u16()? {
            let s = r.string()?;
            r.strings.push(s);
        }
        if r.c.u8()? != 0 {
            r.c.skip(8)?;
            for _ in 0..r.u16()? {
                r.c.skip(7)?;
                let n = r.u16()?;
                r.c.skip(2 * n as usize)?;
            }
        }
        let flags = r.u16()?;
        r.c.skip(3 * flags as usize)?;
        if r.u16()? != 1 {
            return Err("expected one Skyrim PEX object".into());
        }
        let name = r.symbol()?;
        r.c.skip(4)?;
        let parent = r.symbol()?;
        r.c.skip(8)?;
        let mut p = Pex {
            name,
            parent,
            size: bytes.len(),
            ..Default::default()
        };
        let mut vars = HashMap::new();
        let mut defaults = HashMap::new();
        for _ in 0..r.u16()? {
            let var = r.symbol()?.to_lowercase();
            vars.insert(var.clone(), r.symbol()?);
            r.c.skip(4)?;
            defaults.insert(var, r.value()?);
        }
        for _ in 0..r.u16()? {
            let prop = r.symbol()?;
            let ty = r.symbol()?;
            r.c.skip(6)?;
            let flags = r.c.u8()?;
            if flags & 4 != 0 {
                let backing = r.symbol()?.to_lowercase();
                p.properties.push(format!(
                    "{prop}:{ty}={}",
                    defaults.get(&backing).map_or("<absent>", String::as_str)
                ));
                p.auto.insert(prop.to_lowercase());
            } else {
                p.properties.push(format!("{prop}:{ty} accessors={flags}"));
                for (flag, suffix) in [(1, "get"), (2, "set")] {
                    if flags & flag != 0 {
                        p.functions.push(r.function(format!("{prop}.{suffix}"), "", &vars)?);
                    }
                }
            }
        }
        for _ in 0..r.u16()? {
            let state = r.symbol()?;
            for _ in 0..r.u16()? {
                let name = r.symbol()?;
                p.functions.push(r.function(name, &state, &vars)?);
            }
        }
        if r.c.left() != 0 {
            return Err("unconsumed PEX bytes".into());
        }
        p.vars = vars;
        Ok(p)
    }
}
struct Library<'a> {
    db: &'a Db<'a>,
    classes: HashMap<String, Option<Pex>>,
}
impl Library<'_> {
    fn get(&mut self, class: &str) -> R<Option<&Pex>> {
        let key = class.to_lowercase();
        if !self.classes.contains_key(&key) {
            let p = self
                .db
                .assets
                .read(&format!(r"scripts\{key}.pex"))?
                .map(|b| Bytecode::parse(&b).map_err(|e| format!("{class}.pex: {e}")))
                .transpose()?;
            self.classes.insert(key.clone(), p);
        }
        Ok(self.classes[&key].as_ref())
    }
    fn hierarchy(&mut self, class: &str) -> R<Vec<String>> {
        let mut out = Vec::new();
        let mut next = class.to_lowercase();
        while !next.is_empty() {
            if out.contains(&next) {
                return Err(format!("cyclic PEX parent {class}").into());
            }
            out.push(next.clone());
            let Some(p) = self.get(&next)? else { break };
            next = p.parent.to_lowercase();
        }
        Ok(out)
    }
    // Resolve against the declared receiver and its ancestors. Include all
    // state bodies, and follow installed Papyrus wrappers until a native flag.
    fn trace(&mut self, root: &str, include_inherited_events: bool) -> R<(Set<String>, Set<String>, Set<String>)> {
        let mut direct = Set::new();
        let mut all = Set::new();
        let mut unknown = Set::new();
        let mut pending = Vec::new();
        let mut seen = Set::new();
        for class in self.hierarchy(root)? {
            let Some(p) = self.get(&class)? else { continue };
            for f in &p.functions {
                let inherited = class != root;
                if f.native
                    || (inherited
                        && !(include_inherited_events
                            && f.name.to_lowercase().starts_with("on")
                            && !f.calls.is_empty()))
                {
                    continue;
                }
                for edge in &f.calls {
                    pending.push((edge.clone(), root.to_owned(), p.parent.to_lowercase(), !inherited));
                }
            }
        }
        while let Some((edge, this, parent, is_direct)) = pending.pop() {
            let receiver = match edge.class.as_str() {
                "@self" => this.clone(),
                "@parent" => parent,
                var if var.starts_with('?') => {
                    let mut ty = None;
                    for ancestor in self.hierarchy(&this)? {
                        ty = self.get(&ancestor)?.and_then(|p| p.vars.get(&var[1..])).cloned();
                        if ty.is_some() {
                            break;
                        }
                    }
                    ty.unwrap_or_else(|| var.to_owned()).to_lowercase()
                }
                _ => edge.class.clone(),
            };
            let dispatch = if edge.class == "@parent" {
                this
            } else {
                receiver.clone()
            };
            if !seen.insert((receiver.clone(), dispatch.clone(), edge.method.clone(), is_direct)) {
                continue;
            }
            let mut resolved = false;
            for name in self.hierarchy(&receiver)? {
                let Some(p) = self.get(&name)? else { continue };
                if edge
                    .method
                    .rsplit_once('.')
                    .is_some_and(|(prop, _)| p.auto.contains(prop))
                {
                    resolved = true;
                    break;
                }
                // A state can replace a default implementation. Consider both
                // its specialized body and the inherited/default alternative.
                let mut default = false;
                for f in &p.functions {
                    if !f.name.eq_ignore_ascii_case(&edge.method) {
                        continue;
                    }
                    resolved = true;
                    default |= f.state.is_empty();
                    if f.native {
                        let key = format!("{}.{}", p.name, f.name);
                        all.insert(key.clone());
                        if is_direct {
                            direct.insert(key);
                        }
                    } else {
                        for call in &f.calls {
                            pending.push((call.clone(), dispatch.clone(), p.parent.to_lowercase(), false));
                        }
                    }
                }
                if default {
                    break;
                }
            }
            if !resolved {
                unknown.insert(format!("{receiver}.{}", edge.method));
            }
        }
        Ok((direct, all, unknown))
    }
}
fn joined(values: &Set<String>) -> String {
    values.iter().cloned().collect::<Vec<_>>().join(" ")
}
fn bytecode(db: &Db, q: u32, s: &Slice) -> R<()> {
    let mut lib = Library {
        db,
        classes: HashMap::new(),
    };
    let mut native = Set::new();
    let mut direct = Set::new();
    let mut unknown = Set::new();
    let mut core = Set::new();
    let mut missing = 0;
    let mut size = 0;
    let mut functions = 0;
    let mut core_roots = 0;
    let mut owned_roots = 0;
    let mut owned = Set::new();
    let qname = db.name(q)?;
    for (class, contexts) in &s.scripts {
        let Some(p) = lib.get(class)? else {
            println!("PEX {class} missing");
            missing += 1;
            continue;
        };
        let names = p
            .functions
            .iter()
            .map(|f| {
                if f.state.is_empty() {
                    f.name.clone()
                } else {
                    format!("{}::{}", f.state, f.name)
                }
            })
            .collect::<Vec<_>>();
        println!(
            "PEX {} bytes={} extends={} definitions={} [{}]",
            p.name,
            p.size,
            p.parent,
            names.len(),
            names.join(" ")
        );
        size += p.size;
        println!("PEX-PROPERTIES {} [{}]", p.name, p.properties.join(" "));
        functions += names.len();
        let quest_root = contexts.iter().any(|c| c.starts_with(&qname));
        if quest_root {
            core_roots += 1;
            for f in &p.functions {
                for site in &f.sites {
                    println!("QUEST-BYTECODE {}.{} {site}", p.name, f.name);
                }
            }
        }
        let (d, a, u) = lib.trace(class, true)?;
        if contexts.iter().any(|c| {
            c.split_whitespace()
                .next()
                .is_some_and(|r| s.quest_contexts.contains(r))
        }) {
            owned_roots += 1;
            owned.extend(a.clone());
        }
        println!(
            "PEX-CALLS {class} direct={} [{}] closure={} [{}] unresolved=[{}]",
            d.len(),
            joined(&d),
            a.len(),
            joined(&a),
            joined(&u)
        );
        direct.extend(d);
        unknown.extend(u);
        if quest_root {
            core.extend(a.clone());
        }
        native.extend(a);
    }
    println!("PEX-TOTAL roots={} missing={missing} bytes={size} definitions={functions} quest-roots={core_roots} quest-closure={} direct={} closure={} unresolved={}",s.scripts.len(),core.len(),direct.len(),native.len(),unknown.len());
    println!("QUEST-NATIVES {}", joined(&core));
    println!(
        "QUEST-DIALOGUE-SCENE-PEX roots={owned_roots} native={} [{}]",
        owned.len(),
        joined(&owned)
    );
    println!("DIRECT-NATIVES {}", joined(&direct));
    println!("NATIVES {}", joined(&native));
    println!("UNRESOLVED {}", joined(&unknown));
    Ok(())
}

// Expand one placement to its concrete traits or container loot. Keep the
// individual level/count/chance rules in LEVEL-ENTRY and INVENTORY above.
fn outcomes(db: &Db, root: u32, actor: bool) -> R<Set<u32>> {
    let mut stack = vec![root];
    let mut seen = Set::new();
    let mut out = Set::new();
    while let Some(id) = stack.pop() {
        if id == 0 || !seen.insert(id) {
            continue;
        }
        let tag = db.tag(id);
        if !matches!(&tag, b"LVLI" | b"LVLN" | b"CONT" | b"NPC_") {
            out.insert(id);
            continue;
        }
        let data = db.data(id)?;
        let fields = subrecords(&data);
        match &tag {
            b"NPC_" if actor => {
                let template = db.linked(id, &fields, b"TPLT")?;
                if template != 0 && word(field(&fields, b"ACBS").ok_or("missing ACBS")?, 18)? & 1 != 0 {
                    stack.push(template);
                } else {
                    out.insert(id);
                }
            }
            b"CONT" => {
                for (_, b) in fields.iter().filter(|(t, _)| t == b"CNTO") {
                    stack.push(db.link(id, num(b, 0)?)?);
                }
            }
            b"LVLI" | b"LVLN" => {
                for (_, b) in fields.iter().filter(|(t, _)| t == b"LVLO") {
                    stack.push(db.link(id, num(b, 4)?)?);
                }
            }
            _ => {
                out.insert(id);
            }
        }
    }
    Ok(out)
}
fn location_refs(db: &Db, location: u32, kind: u32) -> R<Set<u32>> {
    let data = db.data(location)?;
    let mut refs = Set::new();
    for (tag, b) in subrecords(&data) {
        if matches!(&tag, b"ACSR" | b"LCSR") {
            for entry in b.chunks(16) {
                if db.link(location, num(entry, 0)?)? == kind {
                    refs.insert(db.link(location, num(entry, 4)?)?);
                }
            }
        }
    }
    Ok(refs)
}
fn external_inventory(db: &Db, placed: &Set<u32>) -> R<()> {
    let mut unique = BTreeMap::new();
    let mut by_kind = BTreeMap::new();
    for &actor in placed {
        let data = db.data(actor)?;
        let fields = subrecords(&data);
        unique
            .entry(db.linked(actor, &fields, b"NAME")?)
            .or_insert_with(Set::new)
            .insert(actor);
        let Some(cell) = ref_cell(db, actor)? else { continue };
        let loc = db.linked(cell, &subrecords(&db.data(cell)?), b"XLCN")?;
        for (_, b) in fields.iter().filter(|(t, _)| t == b"XLRT") {
            for raw in b.chunks(4) {
                let kind = db.link(actor, num(raw, 0)?)?;
                println!("ACTOR-ROLE {} {} in {}", db.name(actor)?, db.name(kind)?, db.name(loc)?);
                by_kind.entry((loc, kind)).or_insert_with(Set::new).insert(actor);
            }
        }
    }
    for id in db.ids(b"QUST") {
        let data = db.data(id)?;
        let fields = subrecords(&data);
        let mut alias = 0;
        let mut created = 0;
        let mut forced = BTreeMap::new();
        let mut items = Vec::new();
        let mut locations = HashMap::new();
        let mut source = 0;
        let mut kinds = BTreeMap::new();
        for (t, b) in fields {
            match &t {
                b"ALST" | b"ALLS" => {
                    alias = num(b, 0)?;
                    created = 0;
                }
                b"ALFR" => {
                    let f = db.link(id, num(b, 0)?)?;
                    if placed.contains(&f) {
                        forced.insert(alias, Set::from([f]));
                    }
                }
                b"ALUA" => {
                    if let Some(refs) = unique.get(&db.link(id, num(b, 0)?)?) {
                        forced.insert(alias, refs.clone());
                    }
                }
                b"ALFL" => {
                    locations.insert(alias, db.link(id, num(b, 0)?)?);
                }
                b"ALFA" => source = num(b, 0)?,
                b"ALRT" => {
                    kinds.insert(alias, (source, db.link(id, num(b, 0)?)?));
                }
                b"ALCO" => created = db.link(id, num(b, 0)?)?,
                b"ALCA" if word(b, 2)? == 0x8000 => items.push((word(b, 0)? as u32, created)),
                _ => {}
            }
        }
        for (a, item) in items {
            if let Some((loc, kind)) = kinds.get(&a) {
                if let Some(&location) = locations.get(loc) {
                    let mut refs: Set<_> = location_refs(db, location, *kind)?
                        .intersection(placed)
                        .copied()
                        .collect();
                    if let Some(more) = by_kind.get(&(location, *kind)) {
                        refs.extend(more);
                    }
                    forced.insert(a, refs);
                }
            }
            for &f in forced.get(&a).into_iter().flatten() {
                println!(
                    "QUEST-INVENTORY {} creates {} in {}",
                    db.name(id)?,
                    db.name(item)?,
                    db.name(f)?
                );
            }
        }
    }
    Ok(())
}

fn main() -> R<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: quest_survey <Skyrim Data> <quest EDID>".into());
    }
    let order = LoadOrder::open(Path::new(&args[0]))?;
    let ix = MergedIndex::build(&order)?;
    let assets = Archives::from_load_order(&order)?;
    println!(
        "PROFILE {} plugins; index issues={} archive issues={}",
        order.plugins().len(),
        ix.issues.len(),
        assets.issues.len()
    );
    let reader = QuestReader::new(&ix, &assets, "English")?;
    let mut db = Db {
        ix: &ix,
        assets,
        reader,
        named_types: Default::default(),
    };
    let mut found = None;
    for id in db.ids(b"QUST") {
        if db.edid(id)?.eq_ignore_ascii_case(&args[1]) {
            found = Some(id);
            break;
        }
    }
    let id = found.ok_or_else(|| format!("unknown quest {}", args[1]))?;
    let mut slice = Slice::default();
    quest(&mut db, id, &mut slice)?;
    println!("QUEST-TOTAL {}", summary(&slice.counts));
    route(&db, id, &mut slice)?;
    dialogue(&mut db, id, &mut slice)?;
    places(&db, &mut slice)?;
    bytecode(&db, id, &slice)?;
    for (scope, counts) in &slice.conditions {
        println!(
            "CONDITIONS {scope} {} total={}",
            summary(counts),
            counts.values().sum::<usize>()
        );
    }
    println!("TOTAL {}", summary(&slice.counts));
    for key in [
        "topics",
        "infos",
        "response-lines",
        "voiced-lines",
        "lip-lines",
        "scenes",
        "phases",
    ] {
        let total = ["quest", "related", "speaker"]
            .iter()
            .map(|p| slice.counts.get(&format!("{p}-{key}")).copied().unwrap_or(0))
            .sum::<usize>();
        println!("DIALOGUE-TOTAL {key}={total}");
    }
    Ok(())
}

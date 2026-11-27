//! Validate the winning Skyrim scripts and count statically bound native call sites.
use kiln_formats::{
    bsa::{Archives, Assets},
    loadorder::LoadOrder,
    norm_path,
    pex::{
        flags, DebugEvidence, DebugMismatch, Function, FunctionKind, Instruction, Object, Pex,
        StringId, ValidationError, Value,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    error::Error,
    fs,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn script_paths(data: &Path, assets: &Assets) -> Result<BTreeSet<String>> {
    let mut paths = BTreeSet::new();
    for archive in &assets.archives.list {
        for name in archive.names() {
            if name
                .strip_prefix("scripts\\")
                .is_some_and(|file| !file.contains('\\') && file.ends_with(".pex"))
            {
                paths.insert(name.clone());
            }
        }
    }
    for entry in fs::read_dir(data)? {
        let entry = entry?;
        if !entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case("Scripts")
        {
            continue;
        }
        for script in fs::read_dir(entry.path())? {
            let script = script?;
            let name = norm_path(&script.file_name().to_string_lossy());
            if name.ends_with(".pex") && script.path().metadata()?.is_file() {
                paths.insert(format!("scripts\\{name}"));
            }
        }
    }
    Ok(paths)
}

// Used only on indices already checked by the class indexer or by validation.
fn name(pex: &Pex, id: StringId) -> &str {
    pex.string(id).expect("validated PEX string index")
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Method,
    Global,
    Get,
    Set,
}

#[derive(Default)]
struct Class {
    name: String,
    parent: String,
    types: BTreeMap<String, String>,
    // None shadows parent declarations, including scripted methods and auto properties.
    declarations: BTreeMap<(Slot, String), Option<String>>,
    native_count: usize,
    audited: bool,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Receiver {
    Class(String),
    // A member's type can be declared in a later-loaded parent.
    Member { owner: String, name: String },
}

#[derive(Default)]
struct Census {
    opcodes: BTreeMap<&'static str, usize>,
    values: BTreeMap<&'static str, usize>,
    classes: BTreeMap<String, Class>,
    sites: BTreeMap<(Receiver, Slot, String), usize>,
}

fn receiver(pex: &Pex, obj: &Object, func: &Function, value: Value) -> Option<Receiver> {
    let Value::Identifier(id) = value else {
        return None;
    };
    let symbol = name(pex, id);
    let owner = name(pex, obj.name).to_ascii_lowercase();
    if symbol.eq_ignore_ascii_case("self") {
        return Some(Receiver::Class(owner));
    }
    for local in func.locals.iter().chain(&func.params) {
        if name(pex, local.name).eq_ignore_ascii_case(symbol) {
            return Some(Receiver::Class(name(pex, local.ty).to_ascii_lowercase()));
        }
    }
    Some(Receiver::Member {
        owner,
        name: symbol.to_ascii_lowercase(),
    })
}

impl Census {
    fn index(&mut self, pex: &Pex) -> Result<()> {
        for obj in &pex.objects {
            let mut class = Class {
                name: pex.string(obj.name)?.to_owned(),
                parent: pex.string(obj.parent)?.to_ascii_lowercase(),
                ..Class::default()
            };
            let variables = obj.variables.iter().map(|v| (v.name, v.ty));
            let properties = obj.properties.iter().map(|p| (p.name, p.ty));
            for (name, ty) in variables.chain(properties) {
                class.types.insert(
                    pex.string(name)?.to_ascii_lowercase(),
                    pex.string(ty)?.to_ascii_lowercase(),
                );
            }
            let key = class.name.to_ascii_lowercase();
            if self.classes.contains_key(&key) {
                return Err(format!("multiple winning objects named {key}").into());
            }
            self.classes.insert(key, class);
        }
        Ok(())
    }

    fn record(&mut self, pex: &Pex, obj: &Object) {
        let class = self
            .classes
            .get_mut(&name(pex, obj.name).to_ascii_lowercase())
            .expect("indexed class");
        class.audited = true;
        for var in &obj.variables {
            *self.values.entry(var.default.kind()).or_default() += 1;
        }
        for prop in &obj.properties {
            let key = name(pex, prop.name).to_ascii_lowercase();
            class.declarations.insert((Slot::Get, key.clone()), None);
            class.declarations.insert((Slot::Set, key), None);
        }
        let mut state_overrides = BTreeSet::new();
        for (key, func) in obj.functions() {
            let native = func.flags & flags::NATIVE != 0;
            class.native_count += usize::from(native);
            let member = name(pex, key.name);
            let lower = member.to_ascii_lowercase();
            let slot = match key.kind {
                FunctionKind::Getter => Slot::Get,
                FunctionKind::Setter => Slot::Set,
                FunctionKind::Method if func.flags & flags::GLOBAL != 0 => Slot::Global,
                _ => Slot::Method,
            };
            if key.state.is_some_and(|state| !name(pex, state).is_empty()) {
                state_overrides.insert((slot, lower));
            } else {
                let suffix = match slot {
                    Slot::Get => ".get",
                    Slot::Set => ".set",
                    _ => "",
                };
                let declaration = native.then(|| format!("{}.{member}{suffix}", class.name));
                class.declarations.insert((slot, lower), declaration);
            }
            for inst in &func.instructions {
                *self.opcodes.entry(inst.mnemonic()).or_default() += 1;
                inst.visit_operands(|_, v| *self.values.entry(v.kind()).or_default() += 1);
                let (target, slot, member) = match *inst {
                    Instruction::CallMethod {
                        receiver: r,
                        method,
                        ..
                    } => (receiver(pex, obj, func, r), Slot::Method, method),
                    Instruction::CallParent { method, .. } => (
                        Some(Receiver::Class(class.parent.clone())),
                        Slot::Method,
                        method,
                    ),
                    Instruction::CallStatic {
                        class: c, method, ..
                    } => (
                        Some(Receiver::Class(name(pex, c).to_ascii_lowercase())),
                        Slot::Global,
                        method,
                    ),
                    Instruction::PropGet {
                        receiver: r,
                        property,
                        ..
                    } => (receiver(pex, obj, func, r), Slot::Get, property),
                    Instruction::PropSet {
                        receiver: r,
                        property,
                        ..
                    } => (receiver(pex, obj, func, r), Slot::Set, property),
                    _ => continue,
                };
                if let Some(target) = target {
                    *self
                        .sites
                        .entry((target, slot, name(pex, member).to_ascii_lowercase()))
                        .or_default() += 1;
                }
            }
        }
        // The current state at a call is a runtime value. Do not attribute an
        // overridden method to the native default-state or parent implementation.
        for key in state_overrides {
            class.declarations.insert(key, None);
        }
    }

    fn inherited<'a, T>(
        &'a self,
        mut class: &'a str,
        find: impl Fn(&'a Class) -> Option<T>,
    ) -> Option<T> {
        let mut seen = BTreeSet::new();
        while seen.insert(class) {
            let info = self.classes.get(class)?;
            if let Some(found) = find(info) {
                return Some(found);
            }
            class = &info.parent;
        }
        None
    }

    fn report(&self) {
        for &op in Instruction::MNEMONICS {
            println!("NOTE opcode {op} {}", self.opcodes.get(op).unwrap_or(&0));
        }
        for (kind, count) in &self.values {
            println!("NOTE value {kind} {count}");
        }
        let mut missing: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut total = 0;
        for class in self.classes.values() {
            if !class.parent.is_empty() && !self.classes.contains_key(&class.parent) {
                missing.entry(&class.parent).or_default().push(&class.name);
            }
            if class.native_count > 0 {
                println!(
                    "NOTE native declarations {} {}",
                    class.name, class.native_count
                );
            }
            total += class.native_count;
        }
        println!("NOTE native declarations total {total}");
        println!("NOTE missing parent classes {}", missing.len());
        for (parent, children) in missing {
            println!(
                "NOTE missing parent {parent} children={}",
                children.join(",")
            );
        }
        let mut calls = BTreeMap::new();
        let mut property_sites = 0;
        for ((target, slot, member), count) in &self.sites {
            let class = match target {
                Receiver::Class(name) => Some(name),
                Receiver::Member { owner, name } => self.inherited(owner, |c| c.types.get(name)),
            };
            let key = (*slot, member.clone());
            let native =
                class.and_then(|class| self.inherited(class, |c| c.declarations.get(&key)));
            if let Some(Some(decl)) = native {
                *calls.entry(decl).or_insert(0usize) += count;
                if matches!(slot, Slot::Get | Slot::Set) {
                    property_sites += count;
                }
            }
        }
        println!(
            "NOTE statically resolved native call sites {} distinct natives {} (including {property_sites} property accessors)",
            calls.values().sum::<usize>(), calls.len()
        );
        let mut ranked: Vec<_> = calls.into_iter().collect();
        ranked.sort_unstable_by_key(|&(decl, n)| (std::cmp::Reverse(n), decl));
        for (decl, n) in ranked.iter().take(40) {
            println!("NOTE native call sites {decl} {n}");
        }
    }
}

/// Compare the bodies and debug rows independently of state attribution. A group
/// contains one object, member name and kind, with one or more possible states.
#[derive(Default)]
struct DebugGroup {
    rows: HashMap<String, Vec<usize>>,
    bodies: HashMap<String, Vec<usize>>,
    state_candidates: bool,
    helper: bool,
}

#[derive(Default)]
struct GroupCounts {
    groups: usize,
    unequal: usize,
}

#[derive(Default)]
struct DebugAudit {
    rows: usize,
    exact_rows: usize,
    bodies: usize,
    no_row: usize,
    no_exact: usize,
    duplicate_rows: usize,
    duplicate_bodies: usize,
    helpers: usize,
    helper_files: usize,
    candidates: usize,
    candidate_files: usize,
    first_candidate: Option<String>,
    first_helper: Option<String>,
    zero_lines: usize,
    multiple: usize,
    has_own_row: usize,
    has_default_body: usize,
    named_rows: usize,
    exact_named_rows: usize,
    all: GroupCounts,
    nonhelper: GroupCounts,
    candidate_groups: GroupCounts,
}

impl DebugAudit {
    fn record(&mut self, path: &str, pex: &Pex, mismatches: &[DebugMismatch]) -> bool {
        let Some(debug) = &pex.debug else { return true };
        let mut groups: HashMap<_, DebugGroup> = HashMap::new();
        let key = |object, member, kind| {
            (
                name(pex, object).to_ascii_lowercase(),
                name(pex, member).to_ascii_lowercase(),
                kind,
            )
        };
        for object in &pex.objects {
            for (k, func) in object.functions() {
                let group = groups.entry(key(object.name, k.name, k.kind)).or_default();
                let state = k.state.map_or("", |id| name(pex, id)).to_ascii_lowercase();
                let lengths = group.bodies.entry(state).or_default();
                self.duplicate_bodies += usize::from(!lengths.is_empty());
                lengths.push(func.instructions.len());
            }
        }
        for row in &debug.functions {
            let group = groups
                .entry(key(row.object, row.name, row.kind))
                .or_default();
            let lengths = group
                .rows
                .entry(name(pex, row.state).to_ascii_lowercase())
                .or_default();
            self.duplicate_rows += usize::from(!lengths.is_empty());
            lengths.push(row.lines.len());
        }
        self.rows += debug.functions.len();
        self.exact_rows += debug.functions.len() - mismatches.len();
        let (mut helper_file, mut candidate_file, mut valid) = (false, false, true);
        for mismatch in mismatches {
            let row = &debug.functions[mismatch.entry];
            let group = groups
                .get_mut(&key(row.object, row.name, row.kind))
                .expect("indexed debug group");
            let owner = name(pex, row.object);
            let member = name(pex, row.name);
            let lines = row.lines.len();
            match &mismatch.evidence {
                DebugEvidence::EmptyStateHelper => {
                    group.helper = true;
                    helper_file = true;
                    self.helpers += 1;
                    self.first_helper.get_or_insert_with(|| {
                        format!(
                            "{owner}.{member} lines={lines} instructions={:?}",
                            mismatch.instructions
                        )
                    });
                }
                DebugEvidence::NamedStateCandidates(states) => {
                    group.state_candidates = true;
                    candidate_file = true;
                    self.candidates += 1;
                    self.zero_lines += usize::from(lines == 0);
                    self.multiple += usize::from(states.len() > 1);
                    self.has_default_body += usize::from(mismatch.instructions.is_some());
                    self.has_own_row += usize::from(states.iter().any(|&id| {
                        group
                            .rows
                            .get(&name(pex, id).to_ascii_lowercase())
                            .is_some_and(|v| v.contains(&lines))
                    }));
                    self.first_candidate.get_or_insert_with(|| {
                        format!(
                            "{owner}.{member} lines={lines} same-length named states={}",
                            states.len()
                        )
                    });
                }
                DebugEvidence::Unexplained => {
                    eprintln!("FAIL {path}: debug row {} {owner}.{member} state {:?} kind {:?}, lines {lines}, instructions {:?}",
                        mismatch.entry, name(pex, row.state), row.kind, mismatch.instructions);
                    valid = false;
                }
            }
        }
        self.helper_files += usize::from(helper_file);
        self.candidate_files += usize::from(candidate_file);
        if candidate_file {
            let named = debug
                .functions
                .iter()
                .filter(|row| !name(pex, row.state).is_empty())
                .count();
            self.named_rows += named;
            let named_mismatches = mismatches
                .iter()
                .filter(|m| !name(pex, debug.functions[m.entry].state).is_empty())
                .count();
            self.exact_named_rows += named - named_mismatches;
        }
        for group in groups.values() {
            for (state, lengths) in &group.bodies {
                let rows = group.rows.get(state);
                self.bodies += lengths.len();
                if rows.is_none() {
                    self.no_row += lengths.len();
                }
                self.no_exact += lengths
                    .iter()
                    .filter(|n| !rows.is_some_and(|r| r.contains(n)))
                    .count();
            }
            let mut row_lengths: Vec<_> = group.rows.values().flatten().collect();
            let mut body_lengths: Vec<_> = group.bodies.values().flatten().collect();
            row_lengths.sort_unstable();
            body_lengths.sort_unstable();
            let unequal = usize::from(row_lengths != body_lengths);
            self.all.groups += 1;
            self.all.unequal += unequal;
            if !group.helper {
                self.nonhelper.groups += 1;
                self.nonhelper.unequal += unequal;
            }
            if group.state_candidates {
                self.candidate_groups.groups += 1;
                self.candidate_groups.unequal += unequal;
            }
        }
        valid
    }

    fn report(&self) {
        println!(
            "NOTE debug rows checked {} exact matches {}",
            self.rows, self.exact_rows
        );
        println!("NOTE debug bodies {} without keyed row {} without exact keyed row and length {} duplicate row keys {} duplicate body keys {}",
            self.bodies, self.no_row, self.no_exact, self.duplicate_rows, self.duplicate_bodies);
        if let Some(first) = &self.first_helper {
            println!("NOTE generated state helpers with empty line tables rows={} scripts={} first={first}", self.helpers, self.helper_files);
        }
        if let Some(first) = &self.first_candidate {
            println!("NOTE mismatched empty-state rows with same-length named-state candidates rows={} scripts={} first={first}", self.candidates, self.candidate_files);
            println!("NOTE candidate rows with zero lines {} with multiple candidates {} with a candidate already having its own exact row {} with an encoded-state body {}",
                self.zero_lines, self.multiple, self.has_own_row, self.has_default_body);
            println!("NOTE in scripts with candidate rows, named-state rows matching their encoded body {}/{}", self.exact_named_rows, self.named_rows);
        }
        println!("NOTE object/name/kind groups with unequal row/body length multisets all {}/{} excluding generated helpers {}/{} groups with candidate rows {}/{}",
            self.all.unequal, self.all.groups, self.nonhelper.unequal, self.nonhelper.groups, self.candidate_groups.unequal, self.candidate_groups.groups);
    }
}

fn main() -> Result<()> {
    let dir = std::env::args_os()
        .nth(1)
        .ok_or("usage: pex_probe <Skyrim Data>")?;
    let data = Path::new(&dir);
    let order = LoadOrder::open(data)?;
    let assets = Archives::from_load_order(&order)?;
    let paths = script_paths(data, &assets)?;
    let mut failures = assets.issues.len();
    for issue in &assets.issues {
        eprintln!("FAIL archive {issue}");
    }
    if paths.is_empty() {
        return Err("no winning scripts found".into());
    }
    let mut census = Census::default();
    let mut scripts = Vec::new();
    let mut bytes = 0u64;
    let (mut trailing_files, mut trailing_bytes) = (0usize, 0usize);
    for path in &paths {
        let mut read = || -> Result<()> {
            let data = assets.read(path)?.ok_or("winner disappeared")?;
            bytes += data.len() as u64;
            let pex = Pex::parse(&data)?;
            census.index(&pex)?;
            if !pex.trailing.is_empty() {
                trailing_files += 1;
                trailing_bytes += pex.trailing.len();
                println!("NOTE {path} trailing bytes {}", pex.trailing.len());
            }
            scripts.push((path, pex));
            Ok(())
        };
        if let Err(e) = read() {
            eprintln!("FAIL {path}: {e}");
            failures += 1;
        }
    }
    let mut clean = 0;
    let mut noted = 0;
    let mut audit = DebugAudit::default();
    for (path, pex) in scripts {
        let validation = pex.validate_with(|obj, variable: &str| {
            let parent = name(&pex, obj.parent).to_ascii_lowercase();
            let variable = variable.to_ascii_lowercase();
            census
                .inherited(&parent, |c| c.types.get(&variable))
                .is_some()
        });
        match validation {
            Ok(()) => {
                audit.record(path, &pex, &[]);
                clean += 1;
            }
            Err(ValidationError::Debug(rows)) => {
                if !audit.record(path, &pex, &rows) {
                    failures += 1;
                    continue;
                }
                noted += 1;
            }
            Err(e) => {
                eprintln!("FAIL {path}: {e}");
                failures += 1;
                continue;
            }
        }
        for obj in &pex.objects {
            census.record(&pex, obj);
        }
    }
    audit.report();
    println!(
        "NOTE winning scripts {} bytes {bytes} clean {clean} with shipped debug notes {noted}",
        paths.len()
    );
    println!("NOTE trailing scripts {trailing_files} bytes {trailing_bytes}");
    census.classes.retain(|_, class| class.audited);
    census.report();
    if failures > 0 {
        return Err(format!("{failures} PEX audit failures").into());
    }
    println!("PASS PEX scripts");
    Ok(())
}

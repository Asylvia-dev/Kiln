//! Execute winning Skyrim quest stage fragments against a deterministic recording host.
use kiln_formats::{
    bsa::{Archives, AssetSource, Assets},
    esm::{
        quest::QuestReader,
        script::{self, property_status, script_status, Trigger},
        subrecords, MergedIndex, REC_DELETED,
    },
    loadorder::LoadOrder,
    pex::{survey::Survey, Instruction, Object, Pex},
};
use kiln_script::{
    ErrorKind, Host, Library, NativeArrays, NativeCall, Reply, StartError, Value, Vm,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    error::Error,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// Bound the work of authored loops and recursion for one independent invocation.
const BUDGET: usize = 10_000;
const SYNTHETIC: u64 = 1 << 63;

fn object_id(form: u32, alias: i16) -> u64 {
    // A form's upper word is zero. Alias 0 and the quest it belongs to are distinct.
    let upper = u64::from(u16::try_from(alias).ok().map_or(0, |n| n + 1));
    (upper << 32) | u64::from(form)
}

fn object_label(id: u64) -> String {
    if id >= SYNTHETIC {
        return format!("stand-in-{}", id - SYNTHETIC);
    }
    let form = id as u32;
    match id >> 32 {
        0 => format!("{form:08X}"),
        n => format!("{form:08X}/alias{}", n - 1),
    }
}

fn argument(v: &Value) -> String {
    match v {
        Value::Object { id, class } => format!("{class}[{}]", object_label(*id)),
        Value::Int(i) => i.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Float(f) => format!("{f:?}"),
        Value::String(s) => format!("{s:?}"),
        _ => format!("{v:?}"),
    }
}

struct RecordingHost<'a> {
    lib: &'a Library,
    index: Option<&'a MergedIndex>,
    calls: Vec<NativeCall>,
    // Returning the same stand-in for the same query preserves identity across repeated reads.
    objects: BTreeMap<String, u64>,
    declared: BTreeMap<u64, String>,
    pending: Option<u64>,
    requested: BTreeSet<(u64, String)>,
}

impl<'a> RecordingHost<'a> {
    fn new(lib: &'a Library, index: Option<&'a MergedIndex>) -> Self {
        Self {
            lib,
            index,
            calls: vec![],
            objects: BTreeMap::new(),
            declared: BTreeMap::new(),
            pending: None,
            requested: BTreeSet::new(),
        }
    }
}

impl Host for RecordingHost<'_> {
    fn call(&mut self, call: &NativeCall, arrays: &mut NativeArrays<'_>) -> Reply {
        self.calls.push(call.clone());
        // In the quest census, leave real waits pending. State checks drive the
        // complete transition synchronously so both event entries can be checked.
        if self.index.is_some()
            && call.class.eq_ignore_ascii_case("Utility")
            && matches!(
                call.method.to_ascii_lowercase().as_str(),
                "wait" | "waitmenumode" | "waitgametime"
            )
        {
            self.pending = Some(call.stack);
            return Reply::Later;
        }
        let ty = call.return_type.to_ascii_lowercase();
        let value = match ty.as_str() {
            "" | "none" => Value::None,
            "int" => Value::Int(0),
            "float" => Value::Float(0.0),
            "string" => Value::String(String::new()),
            "bool" => Value::Bool(false),
            _ if ty.ends_with("[]") => arrays.new_array(ty.trim_end_matches("[]"), vec![]),
            _ => {
                let key = format!(
                    "{}.{} {:?} {:?}",
                    call.class, call.method, call.receiver, call.args
                );
                let next = SYNTHETIC + self.objects.len() as u64;
                let id = *self.objects.entry(key).or_insert(next);
                self.declared.entry(id).or_insert(ty);
                Value::Object {
                    id,
                    class: call.return_type.clone(),
                }
            }
        };
        Reply::Ready(value)
    }

    fn cast_object(&mut self, id: u64, class: &str) -> bool {
        // A native may declare a base type (e.g. ReferenceAlias.GetReference). Its synthetic
        // result may stand in for a requested subclass. Real form casts need a bound script.
        let Some(known) = self.declared.get_mut(&id) else {
            // ACHR is a placed actor even when a VMAD property declares ObjectReference.
            if class.eq_ignore_ascii_case("Actor")
                && u32::try_from(id)
                    .ok()
                    .and_then(|form| self.index?.get(form))
                    .is_some_and(|r| r.header.tag == *b"ACHR" && r.header.flags & REC_DELETED == 0)
            {
                return true;
            }
            if id < SYNTHETIC {
                self.requested.insert((id, class.to_ascii_lowercase()));
            }
            return false;
        };
        let derives = |child: &str, parent: &str| {
            self.lib.hierarchy(child).any(|(p, o)| {
                p.string(o.name)
                    .is_ok_and(|name| name.eq_ignore_ascii_case(parent))
            })
        };
        if derives(known, class) {
            return true;
        }
        if derives(class, known) {
            *known = class.to_owned();
            return true;
        }
        false
    }
}

type Entry = (String, String, String);

fn expected_event(lib: &Library, class: &str, state: &str, event: &str) -> Result<Option<Entry>> {
    for candidate in [state, ""] {
        for (p, o) in lib.hierarchy(class) {
            for s in &o.states {
                let name = p.string(s.name)?;
                if !name.eq_ignore_ascii_case(candidate) {
                    continue;
                }
                for f in &s.functions {
                    let method = p.string(f.name)?;
                    if method.eq_ignore_ascii_case(event) {
                        return Ok(Some((p.string(o.name)?.into(), name.into(), method.into())));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn state_call(
    vm: &mut Vm,
    host: &mut RecordingHost,
    instance: usize,
    method: &str,
    args: Vec<Value>,
) -> Result<Value> {
    let lib = host.lib;
    let stack = vm.start(lib, instance, method, args)?;
    vm.run(lib, host, BUDGET);
    vm.result(stack)
        .cloned()
        .ok_or_else(|| format!("{method} did not finish: {:?}", vm.errors.first()).into())
}

fn check_states(lib: &Library) -> Result<()> {
    let mut checked = 0;
    let mut handlers = 0;
    for class in lib.names() {
        let (p, o) = lib.get(class).ok_or("indexed class missing")?;
        let auto = p.string(o.auto_state)?;
        let mut vm = Vm::default();
        vm.trace_calls = true;
        let i = vm.bind(lib, 1, class)?;
        let mut host = RecordingHost::new(lib, None);
        let before = state_call(&mut vm, &mut host, i, "GetState", vec![])?;
        if before != Value::String(auto.into()) {
            return Err(format!("{class}.GetState returned {before:?}, expected {auto:?}").into());
        }
        vm.entered.clear();
        state_call(
            &mut vm,
            &mut host,
            i,
            "GotoState",
            vec![Value::String("x".into())],
        )
        .map_err(|e| format!("{class}.GotoState: {e}"))?;
        let mut entries = vm.entered.iter();
        for (state, method) in [(auto, "OnEndState"), ("x", "OnBeginState")] {
            if let Some((owner, state, name)) = expected_event(lib, class, state, method)? {
                if !entries.any(|(c, s, f)| {
                    c.eq_ignore_ascii_case(&owner)
                        && s.eq_ignore_ascii_case(&state)
                        && f.eq_ignore_ascii_case(&name)
                }) {
                    return Err(format!(
                        "{class}: missing {owner}.{state}::{name} in {:?}",
                        vm.entered
                    )
                    .into());
                }
                handlers += 1;
            }
        }
        let after = state_call(&mut vm, &mut host, i, "GetState", vec![])?;
        if after != Value::String("x".into()) {
            return Err(format!("{class}.GetState after transition returned {after:?}").into());
        }
        if let Some(e) = vm
            .errors
            .iter()
            .find(|e| e.kind == ErrorKind::InvalidBytecode)
        {
            return Err(format!("{class} state helpers: {e:?}").into());
        }
        checked += 1;
    }
    if checked == 0 {
        return Err("empty script library".into());
    }
    println!("PASS state transitions classes={checked} defined-handlers={handlers}");
    Ok(())
}

struct Stage {
    stage: u32,
    log: i32,
    has_log_entry: bool,
    script: String,
    function: String,
}

// Bethesda VMAD entries whose target name is absent from the winning class's string table.
// A replacement script that supplies the function takes the ordinary execution path.
const MISSING_BODIES: &[(&str, u32, i32, &str, &str)] = &[
    ("WEDA02", 1, 0, "QF_WE00_0004A602", "Fragment_4"),
    (
        "DA11IntroScene",
        100,
        0,
        "QF_DA11IntroScene_000AEC22",
        "Fragment_1",
    ),
    ("WEJS16", 0, 0, "QF_WEJS16_000E8921", "Fragment_12"),
    (
        "DLC01SoulCairnHorseQuest",
        255,
        0,
        "DLC1_QF_DLC01SoulCairnHorseQu_0100BDD1",
        "Fragment_5",
    ),
];

#[derive(PartialEq)]
struct Declarations {
    parent: String,
    auto: String,
    // Include globals in the declaration census, though only instance methods can be stage entries.
    methods: BTreeMap<(String, String), u8>,
    strings: BTreeSet<String>,
}

impl Declarations {
    fn from_bytes(bytes: &[u8], class: &str) -> Result<Self> {
        let p = Pex::parse(bytes)?;
        let object = p
            .objects
            .iter()
            .find(|o| {
                p.string(o.name)
                    .is_ok_and(|n| n.eq_ignore_ascii_case(class))
            })
            .ok_or_else(|| format!("PEX does not contain an object named {class}"))?;
        Self::read(&p, object)
    }

    fn read(p: &Pex, o: &Object) -> Result<Self> {
        let mut methods = BTreeMap::new();
        for state in &o.states {
            let state_name = p.string(state.name)?.to_ascii_lowercase();
            for f in &state.functions {
                let method = p.string(f.name)?.to_ascii_lowercase();
                methods.insert((state_name.clone(), method), f.body.flags);
            }
        }
        Ok(Self {
            parent: p.string(o.parent)?.to_ascii_lowercase(),
            auto: p.string(o.auto_state)?.to_ascii_lowercase(),
            methods,
            strings: p.strings.iter().map(|s| s.to_ascii_lowercase()).collect(),
        })
    }
}

// An independent index for the entry-point oracle. It reads the winning asset again
// and follows the parent string in those bytes, independently of Library and VM lookup.
struct RawScripts<'a> {
    assets: &'a Assets,
    classes: BTreeMap<String, Declarations>,
}

impl RawScripts<'_> {
    fn get(&mut self, class: &str) -> Result<&Declarations> {
        let key = class.to_ascii_lowercase();
        if let std::collections::btree_map::Entry::Vacant(slot) = self.classes.entry(key.clone()) {
            let path = format!(r"scripts\{key}.pex");
            let bytes = self
                .assets
                .read(&path)?
                .ok_or_else(|| format!("missing raw asset {path}"))?;
            slot.insert(Declarations::from_bytes(&bytes, class)?);
        }
        Ok(&self.classes[&key])
    }

    fn hierarchy(&mut self, class: &str) -> Result<Vec<String>> {
        let mut chain = Vec::new();
        let mut next = class.to_ascii_lowercase();
        while !next.is_empty() {
            if chain.contains(&next) {
                return Err(format!("cyclic raw ancestry at {next}").into());
            }
            let parent = self.get(&next)?.parent.clone();
            chain.push(next);
            next = parent;
        }
        Ok(chain)
    }

    fn entry(&mut self, class: &str, method: &str) -> Result<Option<Entry>> {
        let chain = self.hierarchy(class)?;
        let auto = self.get(class)?.auto.clone();
        let method = method.to_ascii_lowercase();
        for state in [auto, String::new()] {
            for name in &chain {
                let key = (state.clone(), method.clone());
                if self.classes[name]
                    .methods
                    .get(&key)
                    .is_some_and(|mask| mask & kiln_formats::pex::flags::GLOBAL == 0)
                {
                    return Ok(Some((name.clone(), state, method)));
                }
            }
        }
        Ok(None)
    }

    fn verify_missing(
        &mut self,
        lib: &Library,
        quest: &Quest,
        stage: &Stage,
        attached: &[String],
    ) -> Result<String> {
        let known = MISSING_BODIES.iter().any(|&(q, s, log, class, method)| {
            q.eq_ignore_ascii_case(&quest.name)
                && s == stage.stage
                && log == stage.log
                && class.eq_ignore_ascii_case(&stage.script)
                && method.eq_ignore_ascii_case(&stage.function)
        });
        if !known
            || !stage.has_log_entry
            || !attached
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&stage.script))
        {
            return Err("unreviewed missing entry, stage/log record or script attachment".into());
        }
        let method = stage.function.to_ascii_lowercase();
        for attached_class in attached {
            for name in self.hierarchy(attached_class)? {
                let raw = self.get(&name)?;
                let (p, o) = lib
                    .get(&name)
                    .ok_or_else(|| format!("missing indexed {name}"))?;
                if *raw != Declarations::read(p, o)? {
                    return Err(format!("indexed {name} differs from its winning PEX").into());
                }
                if raw.methods.keys().any(|(_, f)| f == &method) {
                    return Err(format!(
                        "found {} on {name} in another state or attachment",
                        stage.function
                    )
                    .into());
                }
            }
        }
        if self.get(&stage.script)?.strings.contains(&method) {
            return Err("missing entry's name is present in the winning PEX string table".into());
        }
        let path = format!(r"scripts\{}.pex", stage.script);
        let source = match self.assets.source(&path)? {
            Some(AssetSource::Archive(a)) => a
                .path
                .file_name()
                .ok_or("archive without filename")?
                .to_string_lossy()
                .into_owned(),
            Some(AssetSource::Loose(_)) => "loose".into(),
            None => return Err(format!("missing winning asset {path}").into()),
        };
        let mut copies = vec![];
        for archive in &self.assets.archives.list {
            if let Some(bytes) = archive.read(&path)? {
                let class = Declarations::from_bytes(&bytes, &stage.script)?;
                let defines = class.methods.keys().any(|(_, f)| f == &method);
                let name = archive
                    .path
                    .file_name()
                    .ok_or("archive without filename")?
                    .to_string_lossy();
                copies.push(format!("{name} defines={defines}"));
            }
        }
        Ok(format!("source={source}, name-in-strings=false, stage-log-exists=true, attached={attached:?}, declaring=[], archive-copies={copies:?}"))
    }
}

struct Quest {
    id: u32,
    name: String,
    stages: Vec<Stage>,
    aliases: Vec<u64>,
}

// Index quest and alias attachments once. Read other winning records' attachments on demand.
struct Bindings<'a> {
    index: &'a MergedIndex,
    scripts: BTreeMap<u64, Vec<script::Script>>,
}

impl<'a> Bindings<'a> {
    fn read(index: &'a MergedIndex, reader: &QuestReader) -> Result<(Self, Vec<Quest>, usize)> {
        let mut bindings = Self {
            index,
            scripts: BTreeMap::new(),
        };
        let mut quests = Vec::new();
        let mut declared = 0;
        let mut ids: Vec<_> = index
            .records()
            .filter(|(_, r)| r.header.tag == *b"QUST" && r.header.flags & REC_DELETED == 0)
            .map(|(id, _)| id)
            .collect();
        ids.sort_unstable();
        for id in ids {
            let q = reader
                .quest(id)
                .map_err(|e| format!("quest {id:08X}: {e}"))?;
            let Some(vmad) = q.scripts else { continue };
            if let Some(issue) = vmad.issue() {
                return Err(format!("quest {id:08X}: {issue}").into());
            }
            bindings.scripts.insert(u64::from(id), vmad.scripts);
            let Some(table) = vmad.fragments else {
                continue;
            };
            // Count the complete VMAD entry table before projecting any stage records.
            declared += table.entries.len();
            let mut aliases = Vec::new();
            for alias in table.aliases {
                if let Some(form) = alias.object.form {
                    let key = object_id(form, alias.object.alias);
                    bindings
                        .scripts
                        .entry(key)
                        .or_default()
                        .extend(alias.scripts);
                    aliases.push(key);
                }
            }
            let mut stages = Vec::new();
            for frag in table.entries {
                let Trigger::Stage { stage, log } = frag.trigger else {
                    return Err(format!(
                        "quest {id:08X} has non-stage fragment {:?}",
                        frag.trigger
                    )
                    .into());
                };
                let has_log_entry = q.body.stages.iter().any(|s| {
                    u32::from(s.number) == stage
                        && usize::try_from(log).is_ok_and(|i| i < s.logs.len())
                });
                stages.push(Stage {
                    stage,
                    log,
                    has_log_entry,
                    script: frag.script,
                    function: frag.function,
                });
            }
            stages.sort_by_key(|s| (s.stage, s.log));
            if !stages.is_empty() {
                quests.push(Quest {
                    id,
                    name: q.editor_id,
                    stages,
                    aliases,
                });
            }
        }
        Ok((bindings, quests, declared))
    }

    fn scripts_on(&mut self, id: u64) -> Result<&[script::Script]> {
        if let std::collections::btree_map::Entry::Vacant(slot) = self.scripts.entry(id) {
            let mut scripts = Vec::new();
            if let Ok(form) = u32::try_from(id) {
                if let Some(record) = self
                    .index
                    .get(form)
                    .filter(|r| r.header.flags & REC_DELETED == 0)
                {
                    let data = self.index.data(record)?;
                    if let Some((_, bytes)) =
                        subrecords(&data).iter().find(|(tag, _)| tag == b"VMAD")
                    {
                        scripts = self.index.vmad(record, bytes)?.scripts;
                    }
                }
            }
            slot.insert(scripts);
        }
        Ok(&self.scripts[&id])
    }
}

fn property_type<'a>(lib: &'a Library, class: &str, name: &str) -> Result<Option<&'a str>> {
    for (p, o) in lib.hierarchy(class) {
        for prop in &o.properties {
            if p.string(prop.name)?.eq_ignore_ascii_case(name) {
                return Ok(Some(p.string(prop.ty)?));
            }
        }
    }
    Ok(None)
}

fn property_value(
    vm: &mut Vm,
    prop: &script::Property,
    ty: &str,
    links: &mut Vec<(u64, String)>,
) -> Result<Value> {
    let element = ty.strip_suffix("[]").unwrap_or(ty);
    let mut values = Vec::new();
    for v in &prop.values {
        values.push(match v {
            script::Value::None => Value::None,
            script::Value::Object(o) => match o.form {
                Some(f) => {
                    let id = object_id(f, o.alias);
                    links.push((id, element.to_owned()));
                    Value::Object {
                        id,
                        class: element.to_owned(),
                    }
                }
                None => Value::None,
            },
            script::Value::Text(s) => Value::String(s.clone()),
            script::Value::Integer(i) => Value::Int(*i),
            script::Value::Float(f) => Value::Float(*f),
            script::Value::Bool(b) => Value::Bool(*b),
            script::Value::UnknownTail(_) => {
                return Err(format!("unknown VMAD type at {}", prop.name).into())
            }
        });
    }
    if ty.ends_with("[]") {
        Ok(vm.array(element, values))
    } else {
        values
            .pop()
            .ok_or_else(|| format!("missing scalar VMAD value {}", prop.name).into())
    }
}

fn bind_scripts(
    lib: &Library,
    vm: &mut Vm,
    source: &mut Bindings,
    mut todo: VecDeque<(u64, script::Script)>,
    instances: &mut BTreeMap<(u64, String), usize>,
    stale: &mut BTreeSet<String>,
) -> Result<()> {
    while let Some((id, script)) = todo.pop_front() {
        let class = script.name.to_ascii_lowercase();
        if script.status & script_status::REMOVED != 0
            || instances.contains_key(&(id, class.clone()))
        {
            continue;
        }
        if lib.get(&class).is_none() {
            stale.insert(format!("absent class {class}"));
            continue;
        }
        let instance = vm.bind(lib, id, &class)?;
        instances.insert((id, class.clone()), instance);
        let mut links = Vec::new();
        for prop in &script.properties {
            if prop.status == property_status::REMOVED {
                continue;
            }
            let Some(ty) = property_type(lib, &class, &prop.name)? else {
                stale.insert(format!("absent property {class}.{}", prop.name));
                continue;
            };
            let value = property_value(vm, prop, ty, &mut links)?;
            vm.set_property(lib, instance, &prop.name, value)?;
        }
        // A typed VMAD link can refer to a custom script on a different quest or placed form.
        for (target, ty) in links {
            if instances.contains_key(&(target, ty.to_ascii_lowercase())) {
                continue;
            }
            for s in source.scripts_on(target)? {
                if s.name.eq_ignore_ascii_case(&ty) {
                    todo.push_back((target, s.clone()));
                }
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("usage: script_probe <Skyrim Data>")?;
    let order = LoadOrder::open(Path::new(&arg))?;
    let assets = Archives::from_load_order(&order)?;
    if !assets.issues.is_empty() {
        return Err(format!("asset issues: {:?}", assets.issues).into());
    }
    let lib = Library::load(&assets)?;
    check_states(&lib)?;

    let index = MergedIndex::build(&order)?;
    if !index.issues.is_empty() {
        return Err(format!("record issues: {:?}", index.issues).into());
    }
    let reader = QuestReader::new(&index, &assets, "English")?;
    let (mut bindings, quests, declared) = Bindings::read(&index, &reader)?;
    let mut raw = RawScripts {
        assets: &assets,
        classes: BTreeMap::new(),
    };
    let mut survey = Survey::new(&lib);
    let mut opcodes = [0u64; 36];
    let mut stale = BTreeSet::new();
    let mut unavailable = Vec::new();
    let mut errors = BTreeMap::new();
    let (mut ended, mut suspended, mut budgeted, mut natives, mut claw) = (0, 0, 0, 0, 0);
    for q in &quests {
        let mut base = Vm::default();
        let mut todo = VecDeque::new();
        let mut instances = BTreeMap::new();
        let owner = u64::from(q.id);
        for id in std::iter::once(owner).chain(q.aliases.iter().copied()) {
            for s in bindings.scripts_on(id)? {
                todo.push_back((id, s.clone()));
            }
        }
        bind_scripts(
            &lib,
            &mut base,
            &mut bindings,
            todo,
            &mut instances,
            &mut stale,
        )
        .map_err(|e| format!("{} [{:08X}] VMAD: {e}", q.name, q.id))?;
        let attached: Vec<_> = bindings
            .scripts_on(owner)?
            .iter()
            .filter(|s| s.status & script_status::REMOVED == 0)
            .map(|s| s.name.clone())
            .collect();
        'stages: for s in &q.stages {
            let label = format!(
                "{} stage={} log={} {}.{}",
                q.name, s.stage, s.log, s.script, s.function
            );
            let expected = raw
                .entry(&s.script, &s.function)
                .map_err(|e| format!("{label}: {e}"))?;
            let i = *instances
                .get(&(owner, s.script.to_ascii_lowercase()))
                .ok_or_else(|| format!("{label}: missing instance binding"))?;
            let (vm, host, stack, executed) = loop {
                let mut vm = base.clone();
                let mut host = RecordingHost::new(&lib, Some(&index));
                vm.trace_calls = true;
                let start = vm.start(&lib, i, &s.function, vec![]);
                vm.trace_calls = false;
                let stack = match start {
                    Ok(stack) => {
                        let actual = vm.entered.first().map(|(c, s, f)| {
                            (
                                c.to_ascii_lowercase(),
                                s.to_ascii_lowercase(),
                                f.to_ascii_lowercase(),
                            )
                        });
                        if actual.is_none() || actual != expected {
                            return Err(format!(
                                "{label}: entered {actual:?}, winning PEX resolves to {expected:?}"
                            )
                            .into());
                        }
                        stack
                    }
                    Err(StartError::MissingMethod { class, member })
                        if expected.is_none()
                            && class.eq_ignore_ascii_case(&s.script)
                            && member.eq_ignore_ascii_case(&s.function) =>
                    {
                        let evidence = raw
                            .verify_missing(&lib, q, s, &attached)
                            .map_err(|e| format!("{label}: {e}"))?;
                        unavailable.push(format!("{label}: absent body, {evidence}"));
                        continue 'stages;
                    }
                    Err(e) => {
                        return Err(
                            format!("{label}: {e}. Winning PEX resolves to {expected:?}").into(),
                        )
                    }
                };
                let executed = vm.run(&lib, &mut host, BUDGET);
                if executed as u64 != vm.opcodes.iter().sum::<u64>() {
                    return Err(format!(
                        "{label}: charged instructions differ from opcode counters"
                    )
                    .into());
                }
                // A generic Form/Quest-valued property can point to an attached custom script.
                // If bytecode requests that view, load its actual VMAD properties and replay
                // this independent fragment. Each replay adds a previously unbound script.
                let mut needed = VecDeque::new();
                for (id, requested) in &host.requested {
                    for script in bindings.scripts_on(*id)? {
                        if script.status & script_status::REMOVED == 0
                            && !instances.contains_key(&(*id, script.name.to_ascii_lowercase()))
                            && lib.hierarchy(&script.name).any(|(p, o)| {
                                p.string(o.name)
                                    .is_ok_and(|n| n.eq_ignore_ascii_case(requested))
                            })
                        {
                            needed.push_back((*id, script.clone()));
                        }
                    }
                }
                if needed.is_empty() {
                    break (vm, host, stack, executed);
                }
                bind_scripts(
                    &lib,
                    &mut base,
                    &mut bindings,
                    needed,
                    &mut instances,
                    &mut stale,
                )?;
            };
            let outcome = if host.pending == Some(stack) {
                if !vm.suspended(stack) || vm.result(stack).is_some() {
                    return Err(format!("{label}: returned while its native is pending").into());
                }
                suspended += 1;
                "suspended"
            } else if vm.result(stack).is_some() {
                ended += 1;
                "end"
            } else if executed == BUDGET {
                budgeted += 1;
                println!("NOTE exhausted instruction budget {label}");
                "budget"
            } else {
                return Err(format!(
                    "{label}: stopped with no result, suspension or exhausted budget"
                )
                .into());
            };
            if q.name.eq_ignore_ascii_case("MS13") {
                if let Some(e) = vm.errors.first() {
                    return Err(format!("{label}: {e:?}").into());
                }
                let allowed = survey.fragment_natives(&s.script, &s.function)?;
                println!("STAGE {label} {outcome} natives={}", host.calls.len());
                for call in &host.calls {
                    let name = format!("{}.{}", call.class, call.method);
                    if !allowed.iter().any(|n| name.eq_ignore_ascii_case(n)) {
                        return Err(
                            format!("{label}: {name} outside survey trace {allowed:?}").into()
                        );
                    }
                    let receiver = call.receiver.map_or_else(|| "global".into(), object_label);
                    let args = call
                        .args
                        .iter()
                        .map(argument)
                        .collect::<Vec<_>>()
                        .join(", ");
                    println!("  {name} self={receiver} args=({args})");
                }
                claw += 1;
            }
            for e in &vm.errors {
                if matches!(
                    e.kind,
                    ErrorKind::InvalidBytecode
                        | ErrorKind::MissingMethod
                        | ErrorKind::MissingProperty
                        | ErrorKind::TypeMismatch
                ) {
                    return Err(format!("{label}: {e:?}").into());
                }
                let entry = errors.entry(e.kind).or_insert_with(|| {
                    (
                        0usize,
                        format!("{label} {}@{} {}", e.class, e.pc, e.message),
                    )
                });
                entry.0 += 1;
            }
            for (total, count) in opcodes.iter_mut().zip(vm.opcodes) {
                *total += count;
            }
            natives += host.calls.len();
        }
    }
    if claw == 0 || ended + suspended + budgeted + unavailable.len() != declared {
        return Err("missing quest stage coverage".into());
    }
    println!("PASS MS13 per-fragment static trace fragments={claw}");
    for binding in &unavailable {
        println!("NOTE unavailable fragment {binding}");
    }
    println!("NOTE VMAD stale bindings={}", stale.len());
    for s in stale {
        println!("  {s}");
    }
    println!(
        "NOTE script errors {}",
        errors.values().map(|(n, _)| n).sum::<usize>()
    );
    for (kind, (count, first)) in errors {
        println!("  {kind:?} {count} first={first}");
    }
    for (op, count) in Instruction::MNEMONICS.iter().zip(opcodes) {
        println!("NOTE executed {op} {count}");
    }
    println!("PASS quest stage coverage quests={} VMAD-entries={declared} ended={ended} suspended={suspended} budget={budgeted} unavailable={} native-calls={natives}", quests.len(), unavailable.len());
    Ok(())
}

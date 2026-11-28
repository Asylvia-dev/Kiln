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
    Attachment, ErrorKind, Host, Library, NativeArrays, NativeCall, Reply, StartError, Value, Vm,
};
use std::{
    collections::{BTreeMap, BTreeSet},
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

struct RecordingHost<'a, 'b> {
    lib: &'a Library,
    index: Option<&'a MergedIndex>,
    calls: Vec<NativeCall>,
    // Returning the same stand-in for the same query preserves identity across repeated reads.
    objects: BTreeMap<String, u64>,
    declared: BTreeMap<u64, String>,
    pending: Option<u64>,
    bindings: Option<&'b mut Bindings<'a>>,
}

impl<'a, 'b> RecordingHost<'a, 'b> {
    fn new(lib: &'a Library, bindings: Option<&'b mut Bindings<'a>>) -> Self {
        Self {
            lib,
            index: bindings.as_ref().map(|b| b.index),
            calls: vec![],
            objects: BTreeMap::new(),
            declared: BTreeMap::new(),
            pending: None,
            bindings,
        }
    }
}

impl Host for RecordingHost<'_, '_> {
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

    fn default_view(&mut self, _object: u64, class: &str) -> bool {
        self.lib.get(class).is_some()
    }

    fn attachments(
        &mut self,
        id: u64,
        arrays: &mut NativeArrays<'_>,
    ) -> std::result::Result<Vec<Attachment>, String> {
        let Some(source) = self.bindings.as_mut() else {
            return Ok(Vec::new());
        };
        source
            .attachments(self.lib, id, arrays)
            .map_err(|e| e.to_string())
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
    vm.take_result(stack)
        .ok_or_else(|| format!("{method} did not finish: {:?}", vm.errors.first()).into())
}

fn check_states(lib: &Library, raw: &mut RawScripts) -> Result<()> {
    let mut checked = 0;
    let mut handlers = 0;
    for class in lib.names() {
        let chain = raw.hierarchy(class)?;
        let auto = raw.auto_state(&chain);
        let mut vm = Vm::default();
        vm.trace_calls = true;
        let i = vm.bind(lib, 1, class)?;
        let mut host = RecordingHost::new(lib, None);
        let before = state_call(&mut vm, &mut host, i, "GetState", vec![])?;
        if before != Value::String(auto.clone()) {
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
        for (state, method) in [(auto.as_str(), "OnEndState"), ("x", "OnBeginState")] {
            if let Some((owner, state, name)) = raw.method(&chain, state, method) {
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
            auto: p.string(o.auto_state)?.to_owned(),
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

    fn auto_state(&self, chain: &[String]) -> String {
        chain
            .iter()
            .map(|c| &self.classes[c].auto)
            .find(|state| !state.is_empty())
            .cloned()
            .unwrap_or_default()
    }

    fn entry(&mut self, class: &str, method: &str) -> Result<Option<Entry>> {
        let chain = self.hierarchy(class)?;
        Ok(self.method(&chain, &self.auto_state(&chain), method))
    }

    fn method(&self, chain: &[String], active: &str, method: &str) -> Option<Entry> {
        let method = method.to_ascii_lowercase();
        for state in [active.to_ascii_lowercase(), String::new()] {
            for class in chain {
                if self.classes[class]
                    .methods
                    .get(&(state.clone(), method.clone()))
                    .is_some_and(|flags| flags & kiln_formats::pex::flags::GLOBAL == 0)
                {
                    return Some((class.clone(), state, method));
                }
            }
        }
        None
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
    stale: BTreeSet<String>,
}

impl<'a> Bindings<'a> {
    fn read(index: &'a MergedIndex, reader: &QuestReader) -> Result<(Self, Vec<Quest>, usize)> {
        let mut bindings = Self {
            index,
            scripts: BTreeMap::new(),
            stale: BTreeSet::new(),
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

    // All real object identities available to a fragment originate in VMAD. Natives
    // yield synthetic IDs. Close over editor links before running initialization.
    fn reachable(&mut self, quest: &Quest) -> Result<Vec<u64>> {
        let mut ids = vec![u64::from(quest.id)];
        ids.extend_from_slice(&quest.aliases);
        let mut seen: BTreeSet<_> = ids.iter().copied().collect();
        let mut next = 0;
        while next < ids.len() {
            let id = ids[next];
            next += 1;
            for s in self.scripts_on(id)? {
                if s.status & script_status::REMOVED != 0 {
                    continue;
                }
                for prop in &s.properties {
                    if prop.status == property_status::REMOVED {
                        continue;
                    }
                    for value in &prop.values {
                        if let script::Value::Object(o) = value {
                            if let Some(form) = o.form {
                                let id = object_id(form, o.alias);
                                if seen.insert(id) {
                                    ids.push(id);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(ids)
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

fn property_value(arrays: &mut NativeArrays, prop: &script::Property, ty: &str) -> Result<Value> {
    let element = ty.strip_suffix("[]").unwrap_or(ty);
    let mut values = Vec::new();
    for v in &prop.values {
        values.push(match v {
            script::Value::None => Value::None,
            script::Value::Object(o) => match o.form {
                Some(f) => {
                    let id = object_id(f, o.alias);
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
        Ok(arrays.new_array(element, values))
    } else {
        values
            .pop()
            .ok_or_else(|| format!("missing scalar VMAD value {}", prop.name).into())
    }
}

impl Bindings<'_> {
    fn attachments(
        &mut self,
        lib: &Library,
        id: u64,
        arrays: &mut NativeArrays,
    ) -> Result<Vec<Attachment>> {
        let scripts = self.scripts_on(id)?.to_vec();
        let mut result = Vec::new();
        for script in scripts {
            if script.status & script_status::REMOVED != 0 {
                continue;
            }
            let class = script.name.to_ascii_lowercase();
            if lib.get(&class).is_none() {
                self.stale.insert(format!("absent class {class}"));
                continue;
            }
            let mut properties = Vec::new();
            for prop in &script.properties {
                if prop.status == property_status::REMOVED {
                    continue;
                }
                let Some(ty) = property_type(lib, &class, &prop.name)? else {
                    self.stale
                        .insert(format!("absent property {class}.{}", prop.name));
                    continue;
                };
                properties.push((prop.name.clone(), property_value(arrays, prop, ty)?));
            }
            result.push(Attachment { class, properties });
        }
        Ok(result)
    }
}

// Identify the actual PEX operand at a failed instruction. These categories describe
// the recording run; whether the same world value is missing in Skyrim needs gameplay.
fn error_source(
    lib: &Library,
    e: &kiln_script::ScriptError,
    host: &RecordingHost,
) -> Result<(&'static str, String)> {
    let (p, o) = lib.get(&e.class).ok_or("missing error class")?;
    let f = o
        .states
        .iter()
        .find(|s| p.string(s.name).ok() == Some(&e.state))
        .and_then(|s| {
            s.functions
                .iter()
                .find(|f| p.string(f.name).ok() == Some(&e.function))
        })
        .ok_or("missing error function")?;
    let op = f
        .body
        .instructions
        .get(e.pc)
        .ok_or("missing faulting opcode")?;
    if e.kind == ErrorKind::ArrayBounds
        && e.class.eq_ignore_ascii_case("DLC1RadiantScript")
        && e.function.eq_ignore_ascii_case("PlaceAtMeFromArray")
        && host
            .calls
            .iter()
            .rev()
            .find(|c| c.method.eq_ignore_ascii_case("RandomInt"))
            .is_some_and(|c| matches!(c.args.as_slice(), [Value::Int(1), Value::Int(n)] if *n >= 1))
    {
        return Ok((
            "stand-in RandomInt returned zero below its requested minimum",
            op.mnemonic().into(),
        ));
    }
    let receiver = match (e.kind, op) {
        (
            ErrorKind::NoneReceiver,
            Instruction::CallMethod { receiver, .. }
            | Instruction::PropGet { receiver, .. }
            | Instruction::PropSet { receiver, .. },
        ) => receiver,
        (
            ErrorKind::NoneReceiver,
            Instruction::ArrayGetElement { array, .. } | Instruction::ArraySetElement { array, .. },
        ) => array,
        _ => return Err(format!("unclassified script failure {e:?}").into()),
    };
    let kiln_formats::pex::Value::Identifier(id) = receiver else {
        return Err("unexpected literal receiver".into());
    };
    let operand = p.string(*id)?;
    let source = if f.body.params.iter().any(|v| v.name == *id) {
        "missing world value passed as an argument"
    } else if f.body.locals.iter().any(|v| v.name == *id) {
        "missing world value in a local or intermediate result"
    } else {
        "missing world value in instance storage"
    };
    Ok((source, format!("{} {operand}", op.mnemonic())))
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
    let mut raw = RawScripts {
        assets: &assets,
        classes: BTreeMap::new(),
    };
    check_states(&lib, &mut raw)?;

    let index = MergedIndex::build(&order)?;
    if !index.issues.is_empty() {
        return Err(format!("record issues: {:?}", index.issues).into());
    }
    let reader = QuestReader::new(&index, &assets, "English")?;
    let (mut bindings, quests, declared) = Bindings::read(&index, &reader)?;
    let mut survey = Survey::new(&lib);
    let mut opcodes = [0u64; 36];
    let mut unavailable = Vec::new();
    let mut errors = BTreeMap::new();
    let (mut ended, mut suspended, mut budgeted, mut natives, mut claw) = (0, 0, 0, 0, 0);
    let mut sites = BTreeMap::new();
    let mut causes = BTreeMap::new();
    let mut init_errors = BTreeMap::new();
    let mut init_stacks = 0;
    let mut init_suspended = 0;
    for q in &quests {
        let mut base = Vm::default();
        let owner = u64::from(q.id);
        let reachable = bindings.reachable(q)?;
        let mut host = RecordingHost::new(&lib, Some(&mut bindings));
        let mut initialization = Vec::new();
        for id in reachable {
            initialization.extend(base.attach(&lib, &mut host, id)?);
        }
        // Charge initialization once per quest snapshot, outside every fragment's budget and trace.
        base.run(&lib, &mut host, BUDGET * initialization.len().max(1));
        for stack in initialization {
            init_stacks += 1;
            if base.suspended(stack) {
                init_suspended += 1;
            } else if base.take_result(stack).is_none() {
                return Err(format!("{} initialization exhausted budget", q.name).into());
            }
        }
        for error in base.errors.drain(..) {
            let (source, _) = error_source(&lib, &error, &host)?;
            *init_errors.entry((error.kind, source)).or_insert(0usize) += 1;
        }
        if base.dropped_errors != 0 {
            return Err(format!("{} initialization diagnostics overflowed", q.name).into());
        }
        base.opcodes.fill(0);
        let objects = host.objects;
        let declared_objects = host.declared;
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
            let i = base
                .binding(&lib, owner, &s.script)
                .ok_or_else(|| format!("{label}: missing instance binding"))?;
            let mut vm = base.clone();
            let mut host = RecordingHost::new(&lib, Some(&mut bindings));
            host.objects.clone_from(&objects);
            host.declared.clone_from(&declared_objects);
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
                return Err(
                    format!("{label}: charged instructions differ from opcode counters").into(),
                );
            }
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
            if vm.dropped_errors != 0 {
                return Err(format!("{label}: incomplete diagnostics").into());
            }
            for e in &vm.errors {
                if matches!(
                    e.kind,
                    ErrorKind::InvalidBytecode
                        | ErrorKind::HostError
                        | ErrorKind::MissingMethod
                        | ErrorKind::MissingProperty
                        | ErrorKind::TypeMismatch
                ) {
                    return Err(format!("{label}: {e:?}").into());
                }
                let (source, operand) = error_source(&lib, e, &host)?;
                *causes.entry((e.kind, source)).or_insert(0usize) += 1;
                *sites
                    .entry((
                        e.class.clone(),
                        e.state.clone(),
                        e.function.clone(),
                        e.pc,
                        operand,
                    ))
                    .or_insert(0usize) += 1;
                let entry = errors.entry(e.kind).or_insert_with(|| {
                    (
                        0usize,
                        format!(
                            "{label} {}[{}].{}@{} {}",
                            e.class, e.state, e.function, e.pc, e.message
                        ),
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
    println!(
        "NOTE initializers stacks={init_stacks} suspended={init_suspended} errors={init_errors:?}"
    );
    for ((kind, cause), count) in causes {
        println!("NOTE error cause {kind:?} {count} {cause}");
    }
    for ((class, state, function, pc, operand), count) in sites {
        println!("  error site {count} {class}[{state}].{function}@{pc} {operand}");
    }
    println!("PASS MS13 per-fragment static trace fragments={claw}");
    for binding in &unavailable {
        println!("NOTE unavailable fragment {binding}");
    }
    println!("NOTE VMAD stale bindings={}", bindings.stale.len());
    for s in bindings.stale {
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

//! Deterministic stacks for Skyrim PEX. The caller supplies the class library and native host.
use kiln_formats::pex::{Pex, PropertyBody, Value as Operand};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
mod events;
mod execute;
mod lookup;
mod value;
pub use kiln_formats::pex::Library;
use lookup::{derives, method, name, property, Body, FunctionRef};
use value::Array;
pub use value::Value;

// Kiln limits: PEX uses a 16-bit string length. Keep per-VM diagnostics bounded.
pub const MAX_STRING_BYTES: usize = u16::MAX as usize;
pub const MAX_RECORDED_ERRORS: usize = 1024;

#[derive(Clone, Debug)]
pub struct NativeCall {
    pub stack: u64,
    pub class: String,
    pub method: String,
    pub receiver: Option<u64>,
    pub args: Vec<Value>,
    pub return_type: String,
}
pub enum Reply {
    Ready(Value),
    Error(String),
    Later,
}
/// The array portion of the machine that a native can access during a call.
/// A host may retain array handles. Their elements always live in the owning VM.
pub struct NativeArrays<'a> {
    heap: &'a mut Vec<Array>,
}
impl NativeArrays<'_> {
    pub fn new_array(&mut self, element_type: &str, values: Vec<Value>) -> Value {
        let id = self.heap.len();
        self.heap.push(Array {
            ty: element_type.into(),
            values,
        });
        Value::Array(id)
    }

    pub fn values(&self, value: &Value) -> Option<&[Value]> {
        let Value::Array(id) = value else { return None };
        Some(&self.heap.get(*id)?.values)
    }

    pub fn values_mut(&mut self, value: &Value) -> Option<&mut [Value]> {
        let Value::Array(id) = value else { return None };
        Some(&mut self.heap.get_mut(*id)?.values)
    }
}
pub struct Attachment {
    pub class: String,
    pub properties: Vec<(String, Value)>,
}

pub trait Host {
    /// Return all authored scripts in binding order, with their editor property values.
    fn attachments(
        &mut self,
        _object: u64,
        _arrays: &mut NativeArrays<'_>,
    ) -> Result<Vec<Attachment>, String> {
        Ok(Vec::new())
    }
    /// The host may supply a bare engine or simulated view for a typed receiver.
    /// Such views never receive attachment events.
    fn default_view(&mut self, _object: u64, _class: &str) -> bool {
        false
    }

    fn call(&mut self, call: &NativeCall, arrays: &mut NativeArrays<'_>) -> Reply;
    /// Knowledge of the game object's type beyond its currently bound script views.
    fn cast_object(&mut self, _id: u64, _class: &str) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ErrorKind {
    NoneReceiver,
    BadCast,
    DivideByZero,
    ArrayBounds,
    ArraySize,
    MissingMethod,
    MissingProperty,
    TypeMismatch,
    InvalidBytecode,
    StackLimit,
    HostError,
    StringLimit,
    ErrorLimit,
}
#[derive(Clone, Debug)]
pub struct ScriptError {
    pub stack: u64,
    pub kind: ErrorKind,
    pub message: String,
    pub class: String,
    pub function: String,
    pub state: String,
    pub pc: usize,
}

/// A host request that could not start a stack. A missing PEX body is
/// distinguishable from an invalid receiver handle or argument list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartError {
    UnknownInstance,
    MissingMethod { class: String, member: String },
    InvalidCall(String),
}
impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownInstance => f.write_str("unknown instance"),
            Self::MissingMethod { class, member } => write!(f, "missing {class}::{member}"),
            Self::InvalidCall(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for StartError {}

pub(crate) struct Fault {
    kind: ErrorKind,
    message: String,
}
impl Fault {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    fn bytecode(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidBytecode, msg)
    }
}
type Result<T, E = Fault> = std::result::Result<T, E>;

#[derive(Clone, Debug)]
struct Slot {
    ty: String,
    value: Value,
}
#[derive(Clone, Debug)]
struct Instance {
    object: u64,
    class: String,
    state: String,
    // Lexical ownership keeps private variables on two levels of a class hierarchy distinct.
    vars: BTreeMap<String, BTreeMap<String, Slot>>,
}
#[derive(Clone, Debug)]
enum Place {
    Local(String),
    Member(usize, String, String),
    State(usize),
    Discard,
}
#[derive(Clone, Debug)]
struct Setup {
    // None delivers OnInit in the state left by the property setters.
    code: Option<FunctionRef>,
    instance: usize,
    args: Vec<Value>,
}

#[derive(Clone, Debug)]
struct Frame {
    setup: VecDeque<Setup>,
    code: FunctionRef,
    instance: Option<usize>,
    pc: usize,
    locals: BTreeMap<String, Slot>,
    dest: Place,
}
#[derive(Clone, Debug)]
struct Event {
    instance: usize,
    name: String,
    args: Vec<Value>,
}

#[derive(Clone, Debug, Default)]
struct Stack {
    id: u64,
    frames: Vec<Frame>,
    event: Option<Event>,
    result: Option<Value>,
    waiting: bool,
}

#[derive(Clone, Debug)]
pub struct Vm {
    instances: Vec<Instance>,
    bindings: BTreeMap<u64, Vec<usize>>,
    loaded_objects: BTreeSet<u64>,
    default_views: BTreeMap<(u64, String), usize>,
    arrays: Vec<Array>,
    stacks: BTreeMap<u64, Stack>,
    ready: VecDeque<u64>,
    next_stack: u64,
    pub errors: Vec<ScriptError>,
    pub dropped_errors: u64,
    pub opcodes: [u64; 36],
    pub trace_calls: bool,
    /// Entered PEX bodies as (declaring class, state, member), when tracing is enabled.
    pub entered: Vec<(String, String, String)>,
}

impl Default for Vm {
    fn default() -> Self {
        Self {
            instances: Vec::new(),
            bindings: BTreeMap::new(),
            loaded_objects: BTreeSet::new(),
            default_views: BTreeMap::new(),
            arrays: Vec::new(),
            stacks: BTreeMap::new(),
            ready: VecDeque::new(),
            next_stack: 0,
            errors: Vec::new(),
            dropped_errors: 0,
            opcodes: [0; 36],
            trace_calls: false,
            entered: Vec::new(),
        }
    }
}

fn literal(p: &Pex, v: Operand) -> Result<Value> {
    Ok(match v {
        Operand::None => Value::None,
        Operand::Bool(v) => Value::Bool(v != 0),
        Operand::Integer(v) => Value::Int(v),
        Operand::Float(v) => Value::Float(v),
        Operand::String(id) => Value::String(name(p, id)?.into()),
        Operand::Identifier(_) => return Err(Fault::bytecode("identifier used as a literal")),
    })
}

impl Vm {
    fn record_error(&mut self, mut error: ScriptError) {
        if self.errors.len() < MAX_RECORDED_ERRORS {
            self.errors.push(error);
        } else {
            self.dropped_errors = self.dropped_errors.saturating_add(1);
            let last = &mut self.errors[MAX_RECORDED_ERRORS - 1];
            if last.kind != ErrorKind::ErrorLimit {
                // One retained diagnostic is also displaced by the overflow marker.
                self.dropped_errors = self.dropped_errors.saturating_add(1);
                error.kind = ErrorKind::ErrorLimit;
                error.message = format!("more than {MAX_RECORDED_ERRORS} script errors");
                *last = error;
            }
        }
    }

    pub fn bind(&mut self, lib: &Library, object: u64, class: &str) -> Result<usize, String> {
        if let Some(id) = self.bindings.get(&object).and_then(|ids| {
            ids.iter()
                .find(|&&i| self.instances[i].class.eq_ignore_ascii_case(class))
        }) {
            return Ok(*id);
        }
        let id = self.new_instance(lib, object, class)?;
        self.bindings.entry(object).or_default().push(id);
        Ok(id)
    }

    fn new_instance(&mut self, lib: &Library, object: u64, class: &str) -> Result<usize, String> {
        lib.get(class)
            .ok_or_else(|| format!("unknown script {class}"))?;
        let mut state = String::new();
        let mut vars = BTreeMap::new();
        for (p, o) in lib.hierarchy(class) {
            if state.is_empty() {
                state = p
                    .string(o.auto_state)
                    .map_err(|e| e.to_string())?
                    .to_owned();
            }
            let mut members = BTreeMap::new();
            for v in &o.variables {
                let key = p
                    .string(v.name)
                    .map_err(|e| e.to_string())?
                    .to_ascii_lowercase();
                let ty = p.string(v.ty).map_err(|e| e.to_string())?.to_owned();
                let value = if v.default == Operand::None {
                    Value::default_for(&ty)
                } else {
                    literal(p, v.default).map_err(|e| e.message)?
                };
                members.insert(key, Slot { ty, value });
            }
            vars.insert(
                p.string(o.name)
                    .map_err(|e| e.to_string())?
                    .to_ascii_lowercase(),
                members,
            );
        }
        let id = self.instances.len();
        self.instances.push(Instance {
            object,
            class: class.into(),
            state,
            vars,
        });
        Ok(id)
    }

    pub fn binding(&self, lib: &Library, object: u64, class: &str) -> Option<usize> {
        self.bindings
            .get(&object)?
            .iter()
            .copied()
            .find(|&id| derives(lib, &self.instances[id].class, class))
    }

    pub fn array(&mut self, element_type: &str, values: Vec<Value>) -> Value {
        NativeArrays {
            heap: &mut self.arrays,
        }
        .new_array(element_type, values)
    }

    /// Set an editor-supplied auto property before delivering events.
    pub fn set_property(
        &mut self,
        lib: &Library,
        instance: usize,
        member: &str,
        value: Value,
    ) -> Result<(), String> {
        let instance = self.instances.get_mut(instance).ok_or("unknown instance")?;
        let prop = property(lib, &instance.class, member)
            .ok_or_else(|| format!("missing property {}.{member}", instance.class))?;
        let PropertyBody::Auto { backing } = prop.property.body else {
            return Err(format!("{member} has no auto backing"));
        };
        let key = prop
            .p
            .string(backing)
            .map_err(|e| e.to_string())?
            .to_ascii_lowercase();
        let slot = instance
            .vars
            .get_mut(&prop.owner.to_ascii_lowercase())
            .and_then(|v| v.get_mut(&key))
            .ok_or_else(|| format!("missing backing for {member}"))?;
        slot.value = value;
        Ok(())
    }

    /// Load an object's authored attachments once. A failed batch leaves no partial bindings.
    pub fn attach(
        &mut self,
        lib: &Library,
        host: &mut impl Host,
        object: u64,
    ) -> Result<Vec<u64>, String> {
        let mut stacks = Vec::new();
        for setup in self.prepare(lib, host, object)? {
            let id = match setup.code {
                Some(code) => self.launch(lib, code, Some(setup.instance), setup.args)?,
                None => self.queue_event(setup.instance, "OnInit", Vec::new())?,
            };
            stacks.push(id);
        }
        Ok(stacks)
    }

    fn prepare(
        &mut self,
        lib: &Library,
        host: &mut impl Host,
        object: u64,
    ) -> Result<VecDeque<Setup>, String> {
        if self.loaded_objects.contains(&object) {
            return Ok(VecDeque::new());
        }
        let arrays_before = self.arrays.len();
        let instances_before = self.instances.len();
        let result = (|| {
            let scripts = host.attachments(
                object,
                &mut NativeArrays {
                    heap: &mut self.arrays,
                },
            )?;
            let mut setup = VecDeque::new();
            for script in scripts {
                let id = self.bind(lib, object, &script.class)?;
                if id < instances_before {
                    continue;
                }
                for (name, value) in script.properties {
                    let prop = property(lib, &script.class, &name)
                        .ok_or_else(|| format!("missing {}.{name}", script.class))?;
                    match &prop.property.body {
                        PropertyBody::Auto { .. } => self.set_property(lib, id, &name, value)?,
                        PropertyBody::Accessors { set: Some(_), .. } => setup.push_back(Setup {
                            instance: id,
                            args: vec![value],
                            code: Some(FunctionRef {
                                class: prop.owner.into(),
                                body: Body::Accessor {
                                    index: prop.index,
                                    set: true,
                                },
                            }),
                        }),
                        _ => return Err(format!("{}.{} has no setter", script.class, name)),
                    }
                }
            }
            for instance in instances_before..self.instances.len() {
                setup.push_back(Setup {
                    instance,
                    args: Vec::new(),
                    code: None,
                });
            }
            Ok(setup)
        })();
        if result.is_ok() {
            self.loaded_objects.insert(object);
        } else {
            self.arrays.truncate(arrays_before);
            self.instances.truncate(instances_before);
            if let Some(ids) = self.bindings.get_mut(&object) {
                ids.retain(|id| *id < instances_before);
            }
        }
        result
    }

    fn receiver(&mut self, lib: &Library, host: &mut impl Host, v: &Value) -> Result<usize> {
        match v {
            Value::Object { id, class } => {
                if let Some(i) = self.binding(lib, *id, class) {
                    return Ok(i);
                }
                let key = (*id, class.to_ascii_lowercase());
                if let Some(i) = self.default_views.get(&key) {
                    return Ok(*i);
                }
                if !host.default_view(*id, class) {
                    return Err(Fault::new(
                        ErrorKind::MissingMethod,
                        format!("no {class} attachment on object {id}"),
                    ));
                }
                let i = self
                    .new_instance(lib, *id, class)
                    .map_err(|e| Fault::new(ErrorKind::MissingMethod, e))?;
                self.default_views.insert(key, i);
                Ok(i)
            }
            Value::None => Err(Fault::new(ErrorKind::NoneReceiver, "operation on None")),
            _ => Err(Fault::new(
                ErrorKind::TypeMismatch,
                "expected an object receiver",
            )),
        }
    }

    fn push(
        &mut self,
        lib: &Library,
        s: &mut Stack,
        code: FunctionRef,
        instance: Option<usize>,
        args: Vec<Value>,
        dest: Place,
    ) -> Result<()> {
        // An unbounded recursive script must not consume unbounded frame memory.
        if s.frames.len() >= 256 {
            return Err(Fault::new(ErrorKind::StackLimit, "256 live frames"));
        }
        let d = code.get(lib)?;
        if args.len() != d.function.params.len() {
            return Err(Fault::new(
                ErrorKind::TypeMismatch,
                format!(
                    "{} expects {} arguments, got {}",
                    d.name,
                    d.function.params.len(),
                    args.len()
                ),
            ));
        }
        let mut locals = BTreeMap::new();
        let mut args = args.into_iter();
        for v in d.function.params.iter().chain(&d.function.locals) {
            let ty = name(d.file, v.ty)?.to_owned();
            let value = args.next().unwrap_or_else(|| Value::default_for(&ty));
            locals.insert(
                name(d.file, v.name)?.to_ascii_lowercase(),
                Slot { ty, value },
            );
        }
        if self.trace_calls {
            self.entered
                .push((code.class.clone(), d.state.into(), d.name.into()))
        }
        s.frames.push(Frame {
            setup: VecDeque::new(),
            code,
            instance,
            pc: 0,
            locals,
            dest,
        });
        Ok(())
    }

    pub fn start(
        &mut self,
        lib: &Library,
        instance: usize,
        member: &str,
        args: Vec<Value>,
    ) -> Result<u64, StartError> {
        let i = self
            .instances
            .get(instance)
            .ok_or(StartError::UnknownInstance)?;
        let code = method(lib, &i.class, &i.state, member, false).ok_or_else(|| {
            StartError::MissingMethod {
                class: i.class.clone(),
                member: member.into(),
            }
        })?;
        self.launch(lib, code, Some(instance), args)
            .map_err(StartError::InvalidCall)
    }

    pub fn start_static(
        &mut self,
        lib: &Library,
        class: &str,
        member: &str,
        args: Vec<Value>,
    ) -> Result<u64, String> {
        let code = method(lib, class, "", member, true)
            .ok_or_else(|| format!("missing global {class}.{member}"))?;
        self.launch(lib, code, None, args)
    }

    fn launch(
        &mut self,
        lib: &Library,
        code: FunctionRef,
        instance: Option<usize>,
        args: Vec<Value>,
    ) -> Result<u64, String> {
        let id = self.next_stack;
        let mut stack = Stack {
            id,
            ..Stack::default()
        };
        self.push(lib, &mut stack, code, instance, args, Place::Discard)
            .map_err(|e| e.message)?;
        self.enqueue(stack)
    }

    fn enqueue(&mut self, stack: Stack) -> Result<u64, String> {
        let id = stack.id;
        self.next_stack = id.checked_add(1).ok_or("stack IDs exhausted")?;
        self.stacks.insert(id, stack);
        self.ready.push_back(id);
        Ok(id)
    }

    fn place(&self, lib: &Library, f: &Frame, key: &str) -> Result<Place> {
        let key = key.to_ascii_lowercase();
        if key == "::nonevar" {
            return Ok(Place::Discard);
        }
        if f.locals.contains_key(&key) {
            return Ok(Place::Local(key));
        }
        if let Some(i) = f.instance {
            if key == "::state" {
                return Ok(Place::State(i));
            }
            let instance = &self.instances[i];
            for (p, o) in lib.hierarchy(&f.code.class) {
                let owner = name(p, o.name)?.to_ascii_lowercase();
                if instance
                    .vars
                    .get(&owner)
                    .is_some_and(|m| m.contains_key(&key))
                {
                    return Ok(Place::Member(i, owner, key));
                }
                // Inherited auto properties also appear as bare identifiers in shipped code.
                if let Some(prop) = o
                    .properties
                    .iter()
                    .find(|v| p.string(v.name).is_ok_and(|s| s.eq_ignore_ascii_case(&key)))
                {
                    if let PropertyBody::Auto { backing } = prop.body {
                        return Ok(Place::Member(
                            i,
                            owner,
                            name(p, backing)?.to_ascii_lowercase(),
                        ));
                    }
                }
            }
        }
        Err(Fault::bytecode(format!(
            "unknown slot {key} in {}",
            f.code.class
        )))
    }

    fn slot<'a>(&'a self, f: &'a Frame, place: &Place) -> Option<&'a Slot> {
        match place {
            Place::Local(k) => f.locals.get(k),
            Place::Member(i, owner, k) => self.instances.get(*i)?.vars.get(owner)?.get(k),
            _ => None,
        }
    }

    fn read(&self, lib: &Library, f: &Frame, p: &Pex, v: Operand) -> Result<Value> {
        let Operand::Identifier(id) = v else {
            return literal(p, v);
        };
        let key = name(p, id)?;
        if key.eq_ignore_ascii_case("self") {
            let i = f
                .instance
                .and_then(|i| self.instances.get(i))
                .ok_or_else(|| Fault::bytecode("self in global"))?;
            return Ok(Value::Object {
                id: i.object,
                class: i.class.clone(),
            });
        }
        let place = self.place(lib, f, key)?;
        match place {
            Place::State(i) => Ok(Value::String(self.instances[i].state.clone())),
            Place::Discard => Ok(Value::None),
            _ => self
                .slot(f, &place)
                .map(|v| v.value.clone())
                .ok_or_else(|| Fault::bytecode("missing variable")),
        }
    }

    fn store(&mut self, f: &mut Frame, dest: &Place, value: Value) -> Result<()> {
        match dest {
            Place::Discard => Ok(()),
            Place::State(i) => match value {
                Value::String(state) => {
                    self.instances[*i].state = state;
                    Ok(())
                }
                _ => Err(Fault::new(
                    ErrorKind::TypeMismatch,
                    "state must be a string",
                )),
            },
            _ => {
                let slot = match dest {
                    Place::Local(k) => f.locals.get_mut(k),
                    Place::Member(i, owner, k) => self
                        .instances
                        .get_mut(*i)
                        .and_then(|i| i.vars.get_mut(owner))
                        .and_then(|m| m.get_mut(k)),
                    _ => None,
                }
                .ok_or_else(|| Fault::bytecode("missing destination"))?;
                slot.value = value;
                Ok(())
            }
        }
    }

    fn finish(&mut self, s: &mut Stack, value: Value) -> Result<()> {
        let f = s
            .frames
            .pop()
            .ok_or_else(|| Fault::bytecode("empty return stack"))?;
        if let Some(caller) = s.frames.last_mut() {
            self.store(caller, &f.dest, value)
        } else {
            s.result = Some(value);
            Ok(())
        }
    }

    /// Remove a completed stack and transfer its return value to the host.
    pub fn take_result(&mut self, id: u64) -> Option<Value> {
        self.result(id)?;
        self.stacks.remove(&id)?.result
    }

    pub fn result(&self, stack: u64) -> Option<&Value> {
        self.stacks.get(&stack)?.result.as_ref()
    }
}

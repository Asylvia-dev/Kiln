//! Static Papyrus call graph used by the quest survey and recording-host checks.
use super::{self as pex, FunctionKey, FunctionKind, Instruction, Library, Object, OperandRole, Pex, PropertyBody};
use std::collections::{BTreeMap, BTreeSet as Set, HashMap};
use std::error::Error;

type R<T> = Result<T, Box<dyn Error>>;

// Only a call instruction or property access creates a call edge. A
// matching string in the string table (or a function with the same name in an
// unrelated class) is not evidence of a native call.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Call {
    class: String,
    method: String,
}
#[derive(Default)]
pub struct TraceFunction {
    pub name: String,
    pub state: String,
    native: bool,
    calls: Set<Call>,
    pub sites: Vec<String>,
}
#[derive(Default)]
pub struct SurveyClass {
    pub size: usize,
    pub name: String,
    pub parent: String,
    pub functions: Vec<TraceFunction>,
    auto: Set<String>,
    pub properties: Vec<String>,
    vars: HashMap<String, String>,
}
fn value_text(p: &Pex, value: pex::Value) -> R<String> {
    Ok(match value {
        pex::Value::None => "None".into(),
        pex::Value::Identifier(id) => p.string(id)?.to_owned(),
        pex::Value::String(id) => format!("{:?}", p.string(id)?),
        pex::Value::Integer(n) => n.to_string(),
        pex::Value::Float(n) => n.to_string(),
        pex::Value::Bool(n) => (n != 0).to_string(),
    })
}

impl TraceFunction {
    fn from_pex(p: &Pex, key: FunctionKey, f: &pex::Function, vars: &HashMap<String, String>) -> R<Self> {
        let mut types = vars.clone();
        for var in f.params.iter().chain(&f.locals) {
            types.insert(p.string(var.name)?.to_lowercase(), p.string(var.ty)?.to_owned());
        }
        let receiver_class = |receiver| -> R<String> {
            let name = value_text(p, receiver)?;
            Ok(if name.eq_ignore_ascii_case("self") {
                "@self".into()
            } else {
                types
                    .get(&name.to_lowercase())
                    .cloned()
                    .unwrap_or_else(|| format!("?{name}"))
            })
        };
        let name = p.string(key.name)?;
        let mut function = Self {
            name: match key.kind {
                FunctionKind::Method => name.to_owned(),
                FunctionKind::Getter => format!("{name}.get"),
                FunctionKind::Setter => format!("{name}.set"),
                FunctionKind::Unknown(kind) => return Err(format!("unknown PEX function kind {kind}").into()),
            },
            state: key
                .state
                .map(|id| p.string(id))
                .transpose()?
                .unwrap_or_default()
                .to_owned(),
            native: f.is_native(),
            ..Default::default()
        };
        for inst in &f.instructions {
            let (class, method) = match inst {
                Instruction::Assign { dest, source } | Instruction::Cast { dest, source } => {
                    function.sites.push(format!(
                        "{} {} <- {}",
                        inst.mnemonic(),
                        value_text(p, *dest)?,
                        value_text(p, *source)?
                    ));
                    continue;
                }
                Instruction::CallMethod { method, receiver, .. } => {
                    (receiver_class(*receiver)?, p.string(*method)?.to_owned())
                }
                Instruction::CallParent { method, .. } => ("@parent".into(), p.string(*method)?.to_owned()),
                Instruction::CallStatic { class, method, .. } => {
                    (p.string(*class)?.to_owned(), p.string(*method)?.to_owned())
                }
                Instruction::PropGet { property, receiver, .. } => {
                    (receiver_class(*receiver)?, format!("{}.get", p.string(*property)?))
                }
                Instruction::PropSet { property, receiver, .. } => {
                    (receiver_class(*receiver)?, format!("{}.set", p.string(*property)?))
                }
                _ => continue,
            };
            let mut operands = Vec::new();
            inst.visit_operands(|role, value| {
                if role != OperandRole::ArgumentCount {
                    operands.push(value_text(p, value));
                }
            });
            let operands = operands.into_iter().collect::<R<Vec<_>>>()?.join(",");
            function.sites.push(format!("{class}.{method}({operands})"));
            function.calls.insert(Call {
                class: class.to_lowercase(),
                method: method.to_lowercase(),
            });
        }
        Ok(function)
    }
}

impl SurveyClass {
    fn from_pex(p: &Pex, object: &Object, size: usize) -> R<Self> {
        let mut class = Self {
            size,
            name: p.string(object.name)?.to_owned(),
            parent: p.string(object.parent)?.to_owned(),
            ..Default::default()
        };
        let mut defaults = HashMap::new();
        for var in &object.variables {
            let name = p.string(var.name)?.to_lowercase();
            class.vars.insert(name.clone(), p.string(var.ty)?.to_owned());
            defaults.insert(name, value_text(p, var.default)?);
        }
        for prop in &object.properties {
            let name = p.string(prop.name)?;
            let ty = p.string(prop.ty)?;
            match &prop.body {
                PropertyBody::Auto { backing } => {
                    let backing = p.string(*backing)?.to_lowercase();
                    let default = defaults.get(&backing).map_or("<absent>", String::as_str);
                    class.properties.push(format!("{name}:{ty}={default}"));
                    class.auto.insert(name.to_lowercase());
                }
                PropertyBody::Accessors { .. } => {
                    class.properties.push(format!("{name}:{ty} accessors={}", prop.flags));
                }
            }
        }
        for (key, f) in object.functions() {
            class.functions.push(TraceFunction::from_pex(p, key, f, &class.vars)?);
        }
        Ok(class)
    }
}
/// Static call graph for the active class library. Bytecode comes from the same
/// winner and parent chain as the VM. Summarize only classes reached by the survey.
pub struct Survey<'a> {
    library: &'a Library,
    classes: BTreeMap<String, SurveyClass>,
}
impl<'a> Survey<'a> {
    pub fn new(library: &'a Library) -> Self {
        Self {
            library,
            classes: BTreeMap::new(),
        }
    }

    pub fn get(&mut self, class: &str) -> R<Option<&SurveyClass>> {
        let key = class.to_ascii_lowercase();
        if !self.classes.contains_key(&key) {
            let Some((file, obj)) = self.library.get(&key) else {
                return Ok(None);
            };
            let size = self.library.byte_len(&key).unwrap_or_default();
            self.classes
                .insert(key.clone(), SurveyClass::from_pex(file, obj, size)?);
        }
        Ok(self.classes.get(&key))
    }

    fn hierarchy(&self, class: &str) -> R<Vec<String>> {
        self.library
            .hierarchy(class)
            .map(|(p, o)| Ok(p.string(o.name)?.to_ascii_lowercase()))
            .collect()
    }

    pub fn fragment_natives(&mut self, class: &str, function: &str) -> R<Set<String>> {
        if !self
            .get(class)?
            .is_some_and(|c| c.functions.iter().any(|f| f.name.eq_ignore_ascii_case(function)))
        {
            return Err(format!("missing fragment {class}.{function}").into());
        }
        Ok(self.trace(class, Some(function))?.1)
    }

    // Resolve against the declared receiver and its ancestors. Include all
    // state bodies, and follow installed Papyrus wrappers until a native flag.
    pub fn trace(&mut self, root: &str, fragment: Option<&str>) -> R<(Set<String>, Set<String>, Set<String>)> {
        let mut direct = Set::new();
        let mut all = Set::new();
        let mut unknown = Set::new();
        let mut pending = Vec::new();
        let mut seen = Set::new();
        for class in self.hierarchy(root)? {
            let Some(p) = self.get(&class)? else { continue };
            for f in &p.functions {
                let inherited = !class.eq_ignore_ascii_case(root);
                let selected = match fragment {
                    Some(name) => !inherited && f.name.eq_ignore_ascii_case(name),
                    None => !inherited || f.name.to_lowercase().starts_with("on"),
                };
                if f.native || !selected {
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

use crate::{
    lookup::Definition,
    value::{equal, order},
    *,
};
use kiln_formats::pex::{Arguments, Instruction as I, PropertyBody, Value as Operand};
use std::cmp::Ordering;

fn destination(inst: &I) -> Option<Operand> {
    match *inst {
        I::IAdd { dest, .. }
        | I::FAdd { dest, .. }
        | I::ISub { dest, .. }
        | I::FSub { dest, .. }
        | I::IMul { dest, .. }
        | I::FMul { dest, .. }
        | I::IDiv { dest, .. }
        | I::FDiv { dest, .. }
        | I::IMod { dest, .. }
        | I::Not { dest, .. }
        | I::INeg { dest, .. }
        | I::FNeg { dest, .. }
        | I::Assign { dest, .. }
        | I::Cast { dest, .. }
        | I::CmpEq { dest, .. }
        | I::CmpLt { dest, .. }
        | I::CmpLte { dest, .. }
        | I::CmpGt { dest, .. }
        | I::CmpGte { dest, .. }
        | I::CallMethod { dest, .. }
        | I::CallParent { dest, .. }
        | I::CallStatic { dest, .. }
        | I::StrCat { dest, .. }
        | I::PropGet { dest, .. }
        | I::ArrayCreate { dest, .. }
        | I::ArrayLength { dest, .. }
        | I::ArrayGetElement { dest, .. }
        | I::ArrayFindElement { dest, .. }
        | I::ArrayRFindElement { dest, .. } => Some(dest),
        _ => None,
    }
}

enum Effect {
    Next,
    Write(Value),
    Jump(usize),
    Return(Value),
    Call(FunctionRef, Option<usize>, Vec<Value>),
}

fn int(v: Value) -> Result<i32> {
    match v {
        Value::Int(v) => Ok(v),
        v => Err(Fault::new(
            ErrorKind::TypeMismatch,
            format!("expected int, got {v:?}"),
        )),
    }
}
fn float(v: Value) -> Result<f32> {
    match v {
        Value::Float(v) => Ok(v),
        v => Err(Fault::new(
            ErrorKind::TypeMismatch,
            format!("expected float, got {v:?}"),
        )),
    }
}

impl Vm {
    /// Advance ready stacks in FIFO order, charging each executed PEX opcode once.
    pub fn run(&mut self, lib: &Library, host: &mut impl Host, budget: usize) -> usize {
        let mut executed = 0;
        while executed < budget {
            let Some(id) = self.ready.pop_front() else {
                break;
            };
            let Some(mut s) = self.stacks.remove(&id) else {
                continue;
            };
            while executed < budget && s.result.is_none() && !s.waiting {
                match self.tick(lib, host, &mut s) {
                    Ok(cost) => executed += cost,
                    Err(e) => {
                        self.record_frame_error(lib, &s, e);
                        // An invalid frame cannot execute a next instruction.
                        if self.finish(&mut s, Value::None).is_err() {
                            s.result = Some(Value::None);
                        }
                    }
                }
            }
            if s.result.is_none() && !s.waiting {
                self.ready.push_front(id)
            }
            self.stacks.insert(id, s);
        }
        executed
    }

    fn record_frame_error(&mut self, lib: &Library, s: &Stack, fault: Fault) {
        let frame = s.frames.last();
        let def = frame.and_then(|f| f.code.get(lib).ok());
        self.record_error(ScriptError {
            stack: s.id,
            kind: fault.kind,
            message: fault.message,
            class: frame.map_or_else(String::new, |f| f.code.class.clone()),
            function: def.as_ref().map_or("", |d| d.name).into(),
            state: def.as_ref().map_or("", |d| d.state).into(),
            pc: frame.map_or(0, |f| f.pc),
        });
    }

    pub(super) fn finish_native(
        &mut self,
        lib: &Library,
        s: &mut Stack,
        reply: Result<Value, String>,
    ) -> Result<()> {
        let frame = s
            .frames
            .last()
            .ok_or_else(|| Fault::bytecode("missing native frame"))?;
        let d = frame.code.get(lib)?;
        let ty = name(d.file, d.function.return_type)?;
        let answer = reply
            .map_err(|message| Fault::new(ErrorKind::HostError, message))
            .and_then(|value| {
                if matches!(&value, Value::String(text) if text.len() > MAX_STRING_BYTES) {
                    return Err(Fault::new(
                        ErrorKind::StringLimit,
                        "native string exceeds Kiln byte limit",
                    ));
                }
                let valid = match &value {
                    Value::None => !matches!(
                        ty.to_ascii_lowercase().as_str(),
                        "int" | "float" | "bool" | "string"
                    ),
                    Value::Int(_) => ty.eq_ignore_ascii_case("int"),
                    Value::Float(_) => ty.eq_ignore_ascii_case("float"),
                    Value::Bool(_) => ty.eq_ignore_ascii_case("bool"),
                    Value::String(_) => ty.eq_ignore_ascii_case("string"),
                    Value::Array(id) => self.arrays.get(*id).is_some_and(|a| {
                        ty.strip_suffix("[]")
                            .is_some_and(|t| a.ty.eq_ignore_ascii_case(t))
                    }),
                    Value::Object { id, class } => {
                        derives(lib, class, ty) || self.binding(lib, *id, ty).is_some()
                    }
                };
                if valid {
                    Ok(value)
                } else {
                    Err(Fault::new(
                        ErrorKind::TypeMismatch,
                        format!("native declared {ty}, returned {value:?}"),
                    ))
                }
            });
        let value = answer.unwrap_or_else(|e| {
            self.record_frame_error(lib, s, e);
            Value::default_for(ty)
        });
        self.finish(s, value)
    }

    fn array_id(&self, v: Value) -> Result<usize> {
        match v {
            Value::Array(i) if i < self.arrays.len() => Ok(i),
            Value::None => Err(Fault::new(
                ErrorKind::NoneReceiver,
                "array operation on None",
            )),
            _ => Err(Fault::new(
                ErrorKind::TypeMismatch,
                "invalid array reference",
            )),
        }
    }

    fn invoke(
        &self,
        lib: &Library,
        start: &str,
        instance: Option<usize>,
        member: &str,
        args: Vec<Value>,
    ) -> Result<Effect> {
        let state = instance
            .map(|i| self.instances[i].state.as_str())
            .unwrap_or("");
        if let Some(code) = method(lib, start, state, member, instance.is_none()) {
            Ok(Effect::Call(code, instance, args))
        } else if instance.is_some()
            && ["OnBeginState", "OnEndState"]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(member))
        {
            Ok(Effect::Write(Value::None))
        } else {
            Err(Fault::new(
                ErrorKind::MissingMethod,
                format!("missing {start}.{member} in state {state:?}"),
            ))
        }
    }

    fn evaluate(
        &mut self,
        lib: &Library,
        host: &mut impl Host,
        frame: &Frame,
        def: &Definition<'_>,
        inst: &I,
        ty: &str,
    ) -> Result<Effect> {
        let read = |v| self.read(lib, frame, def.file, v);
        let args = |list: &Arguments| {
            list.values
                .iter()
                .map(|v| read(*v))
                .collect::<Result<Vec<_>>>()
        };
        let symbol = |id| name(def.file, id);
        let jump = |offset: i32| {
            let target = frame
                .pc
                .checked_add_signed(offset as isize)
                .filter(|&pc| pc <= def.function.instructions.len())
                .ok_or_else(|| {
                    Fault::bytecode(format!("invalid jump at {} by {offset}", frame.pc))
                })?;
            Ok(Effect::Jump(target))
        };
        let value = match *inst {
            I::Nop {} => return Ok(Effect::Next),
            I::IAdd { left, right, .. }
            | I::ISub { left, right, .. }
            | I::IMul { left, right, .. }
            | I::IDiv { left, right, .. }
            | I::IMod { left, right, .. } => {
                let (l, r) = (int(read(left)?)?, int(read(right)?)?);
                Value::Int(match inst {
                    I::IAdd { .. } => l.wrapping_add(r),
                    I::ISub { .. } => l.wrapping_sub(r),
                    I::IMul { .. } => l.wrapping_mul(r),
                    _ if r == 0 => {
                        return Err(Fault::new(
                            ErrorKind::DivideByZero,
                            "integer division or remainder by zero",
                        ))
                    }
                    I::IDiv { .. } => l.wrapping_div(r),
                    _ => l.wrapping_rem(r),
                })
            }
            I::FAdd { left, right, .. }
            | I::FSub { left, right, .. }
            | I::FMul { left, right, .. }
            | I::FDiv { left, right, .. } => {
                let (l, r) = (float(read(left)?)?, float(read(right)?)?);
                Value::Float(match inst {
                    I::FAdd { .. } => l + r,
                    I::FSub { .. } => l - r,
                    I::FMul { .. } => l * r,
                    _ if r == 0.0 => {
                        return Err(Fault::new(
                            ErrorKind::DivideByZero,
                            "float division by zero",
                        ))
                    }
                    _ => l / r,
                })
            }
            I::INeg { source, .. } => Value::Int(int(read(source)?)?.wrapping_neg()),
            I::FNeg { source, .. } => Value::Float(-float(read(source)?)?),
            I::Not { source, .. } => Value::Bool(!self.truth(&read(source)?)),
            I::Assign { source, .. } => read(source)?,
            I::Cast { source, .. } => self.cast(lib, host, read(source)?, ty)?,
            I::CmpEq { left, right, .. } => Value::Bool(equal(&read(left)?, &read(right)?)),
            I::CmpLt { left, right, .. }
            | I::CmpLte { left, right, .. }
            | I::CmpGt { left, right, .. }
            | I::CmpGte { left, right, .. } => {
                let cmp = order(&read(left)?, &read(right)?)?;
                Value::Bool(match inst {
                    I::CmpLt { .. } => cmp == Some(Ordering::Less),
                    I::CmpLte { .. } => matches!(cmp, Some(Ordering::Less | Ordering::Equal)),
                    I::CmpGt { .. } => cmp == Some(Ordering::Greater),
                    _ => matches!(cmp, Some(Ordering::Greater | Ordering::Equal)),
                })
            }
            I::Jump { offset } => return jump(offset),
            I::JumpTrue { condition, offset } | I::JumpFalse { condition, offset } => {
                return if self.truth(&read(condition)?) == matches!(inst, I::JumpTrue { .. }) {
                    jump(offset)
                } else {
                    Ok(Effect::Next)
                }
            }
            I::Return { value } => return Ok(Effect::Return(read(value)?)),
            I::StrCat { left, right, .. } => {
                let mut out = String::new();
                self.append_value(&mut out, &read(left)?)?;
                self.append_value(&mut out, &read(right)?)?;
                Value::String(out)
            }
            I::CallMethod {
                method,
                receiver,
                args: ref list,
                ..
            } => {
                let receiver = read(receiver)?;
                let params = args(list)?;
                let i = self.receiver(lib, host, &receiver)?;
                return self.invoke(
                    lib,
                    &self.instances[i].class,
                    Some(i),
                    symbol(method)?,
                    params,
                );
            }
            I::CallParent {
                method,
                args: ref list,
                ..
            } => {
                return self.invoke(
                    lib,
                    symbol(def.object.parent)?,
                    frame.instance,
                    symbol(method)?,
                    args(list)?,
                )
            }
            I::CallStatic {
                class,
                method,
                args: ref list,
                ..
            } => return self.invoke(lib, symbol(class)?, None, symbol(method)?, args(list)?),
            I::PropGet {
                property: member,
                receiver,
                ..
            }
            | I::PropSet {
                property: member,
                receiver,
                ..
            } => {
                let receiver = read(receiver)?;
                let value = match *inst {
                    I::PropSet { value, .. } => Some(read(value)?),
                    _ => None,
                };
                let i = self.receiver(lib, host, &receiver)?;
                let class = &self.instances[i].class;
                let member = symbol(member)?;
                let missing = || {
                    Fault::new(
                        ErrorKind::MissingProperty,
                        format!("{class}.{member} lacks requested accessor"),
                    )
                };
                let prop = property(lib, class, member).ok_or_else(missing)?;
                match &prop.property.body {
                    PropertyBody::Auto { backing } => {
                        let slot = self.instances[i]
                            .vars
                            .get_mut(&prop.owner.to_ascii_lowercase())
                            .and_then(|m| {
                                m.get_mut(&prop.p.string(*backing).ok()?.to_ascii_lowercase())
                            })
                            .ok_or_else(|| {
                                Fault::bytecode(format!("missing auto backing for {member}"))
                            })?;
                        if let Some(value) = value {
                            slot.value = value;
                            return Ok(Effect::Next);
                        }
                        slot.value.clone()
                    }
                    PropertyBody::Accessors { get, set } => {
                        let writing = value.is_some();
                        if (if writing { set } else { get }).is_none() {
                            return Err(missing());
                        }
                        let code = FunctionRef {
                            class: prop.owner.into(),
                            body: Body::Accessor {
                                index: prop.index,
                                set: writing,
                            },
                        };
                        return Ok(Effect::Call(code, Some(i), value.into_iter().collect()));
                    }
                }
            }
            I::ArrayCreate { length, .. } => {
                let len = int(read(length)?)?;
                if !(1..=128).contains(&len) {
                    return Err(Fault::new(
                        ErrorKind::ArraySize,
                        format!("array length {len} outside 1..128"),
                    ));
                }
                let element = ty.strip_suffix("[]").ok_or_else(|| {
                    Fault::new(ErrorKind::TypeMismatch, "array destination has scalar type")
                })?;
                self.array(element, vec![Value::default_for(element); len as usize])
            }
            I::ArrayLength { array, .. } => {
                let a = read(array)?;
                Value::Int(if a == Value::None {
                    0
                } else {
                    self.arrays[self.array_id(a)?].values.len() as i32
                })
            }
            I::ArrayGetElement { array, index, .. } | I::ArraySetElement { array, index, .. } => {
                let a = self.array_id(read(array)?)?;
                let index = int(read(index)?)?;
                let slot = usize::try_from(index)
                    .ok()
                    .filter(|&i| i < self.arrays[a].values.len())
                    .ok_or_else(|| {
                        Fault::new(
                            ErrorKind::ArrayBounds,
                            format!(
                                "index {index} outside array of length {}",
                                self.arrays[a].values.len()
                            ),
                        )
                    })?;
                if let I::ArraySetElement { value, .. } = *inst {
                    self.arrays[a].values[slot] = read(value)?;
                    return Ok(Effect::Next);
                }
                self.arrays[a].values[slot].clone()
            }
            I::ArrayFindElement {
                array,
                element,
                start,
                ..
            }
            | I::ArrayRFindElement {
                array,
                element,
                start,
                ..
            } => {
                let a = &self.arrays[self.array_id(read(array)?)?].values;
                let needle = read(element)?;
                let start = int(read(start)?)?;
                let reverse = matches!(inst, I::ArrayRFindElement { .. });
                let start = if reverse && start == -1 {
                    a.len() as i32 - 1
                } else {
                    start
                };
                let found = usize::try_from(start)
                    .ok()
                    .filter(|&i| i < a.len())
                    .and_then(|start| {
                        if reverse {
                            a[..=start].iter().rposition(|v| equal(v, &needle))
                        } else {
                            a[start..]
                                .iter()
                                .position(|v| equal(v, &needle))
                                .map(|i| start + i)
                        }
                    });
                Value::Int(found.map_or(-1, |i| i as i32))
            }
        };
        Ok(Effect::Write(value))
    }

    // One instruction or one frame boundary. Host continuations leave the native frame in place.
    fn tick(&mut self, lib: &Library, host: &mut impl Host, s: &mut Stack) -> Result<usize> {
        if let Some(event) = s.event.take() {
            let i = &self.instances[event.instance];
            if let Some(code) = method(lib, &i.class, &i.state, &event.name, false) {
                let def = code.get(lib)?;
                if let Err(e) = self.push(
                    lib,
                    s,
                    code.clone(),
                    Some(event.instance),
                    event.args,
                    Place::Discard,
                ) {
                    self.record_error(ScriptError {
                        stack: s.id,
                        kind: e.kind,
                        message: e.message,
                        class: code.class,
                        state: def.state.into(),
                        function: def.name.into(),
                        pc: 0,
                    });
                    s.result = Some(Value::None);
                }
            } else {
                s.result = Some(Value::None);
            }
            return Ok(0);
        }
        let current = s
            .frames
            .last_mut()
            .ok_or_else(|| Fault::bytecode("empty live stack"))?;
        if let Some(job) = current.setup.pop_front() {
            let instance = &self.instances[job.instance];
            if let Some(code) = job
                .code
                .or_else(|| method(lib, &instance.class, &instance.state, "OnInit", false))
            {
                self.push(lib, s, code, Some(job.instance), job.args, Place::Discard)?;
            }
            return Ok(0);
        }
        let f = &*current;
        let def = f.code.get(lib)?;
        if def.function.is_native() {
            let args = def
                .function
                .params
                .iter()
                .map(|param| {
                    let k = name(def.file, param.name)?.to_ascii_lowercase();
                    f.locals
                        .get(&k)
                        .map(|v| v.value.clone())
                        .ok_or_else(|| Fault::bytecode("missing native parameter"))
                })
                .collect::<Result<_>>()?;
            let suffix = match f.code.body {
                Body::Accessor { set: true, .. } => ".set",
                Body::Accessor { set: false, .. } => ".get",
                _ => "",
            };
            let call = NativeCall {
                stack: s.id,
                class: f.code.class.clone(),
                method: format!("{}{suffix}", def.name),
                receiver: f.instance.map(|i| self.instances[i].object),
                args,
                return_type: name(def.file, def.function.return_type)?.into(),
            };
            match host.call(
                &call,
                &mut NativeArrays {
                    heap: &mut self.arrays,
                },
            ) {
                Reply::Ready(v) => self.finish_native(lib, s, Ok(v))?,
                Reply::Error(e) => self.finish_native(lib, s, Err(e))?,
                Reply::Later => s.waiting = true,
            }
            return Ok(0);
        }
        let Some(inst) = def.function.instructions.get(f.pc) else {
            self.finish(s, Value::None)?;
            return Ok(0);
        };
        // Load the complete attachment list before first dispatch or property access.
        // Accessor initializers run as ordinary frames before retrying this opcode.
        let operand = match *inst {
            I::CallMethod { receiver, .. }
            | I::PropGet { receiver, .. }
            | I::PropSet { receiver, .. } => Some(receiver),
            I::Cast { source, .. } => Some(source),
            _ => None,
        };
        let mut attach_error = None;
        if let Some(operand) = operand {
            if let Ok(Value::Object { id, .. }) = self.read(lib, f, def.file, operand) {
                if !self.loaded_objects.contains(&id) {
                    match self.prepare(lib, host, id) {
                        Ok(jobs) if !jobs.is_empty() => {
                            current.setup = jobs;
                            return Ok(0);
                        }
                        Err(e) => attach_error = Some(Fault::new(ErrorKind::HostError, e)),
                        Ok(_) => (),
                    }
                }
            }
        }
        self.opcodes[usize::from(inst.opcode())] += 1;
        let dest = match destination(inst) {
            Some(Operand::Identifier(id)) => self.place(lib, f, name(def.file, id)?)?,
            Some(_) => return Err(Fault::bytecode("literal destination")),
            None => Place::Discard,
        };
        let ty = match &dest {
            Place::State(_) => "string",
            _ => self.slot(f, &dest).map_or("none", |v| v.ty.as_str()),
        }
        .to_owned();
        let owner = f.code.class.clone();
        let pc = f.pc;
        let effect = match attach_error {
            Some(e) => Err(e),
            None => self.evaluate(lib, host, f, &def, inst, &ty),
        };
        let f = s
            .frames
            .last_mut()
            .ok_or_else(|| Fault::bytecode("missing executing frame"))?;
        f.pc += 1;
        let applied = match effect {
            Ok(Effect::Next) => Ok(()),
            Ok(Effect::Write(value)) => self.store(f, &dest, value),
            Ok(Effect::Jump(pc)) => {
                f.pc = pc;
                Ok(())
            }
            Ok(Effect::Return(value)) => self.finish(s, value),
            Ok(Effect::Call(code, i, params)) => self.push(lib, s, code, i, params, dest.clone()),
            Err(e) => Err(e),
        };
        if let Err(err) = applied {
            self.record_error(ScriptError {
                stack: s.id,
                kind: err.kind,
                message: err.message,
                class: owner,
                function: def.name.into(),
                state: def.state.into(),
                pc,
            });
            let fallback = if matches!(
                inst,
                I::ArrayFindElement { .. } | I::ArrayRFindElement { .. }
            ) {
                Value::Int(-1)
            } else {
                Value::default_for(&ty)
            };
            if let Some(f) = s.frames.last_mut() {
                self.store(f, &dest, fallback)?
            }
        }
        Ok(1)
    }
}

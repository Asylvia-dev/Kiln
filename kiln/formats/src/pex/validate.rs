use super::*;
use std::{
    collections::{HashMap, HashSet},
    fmt,
};

/// A debug row that did not identify a body with the independently recorded instruction count.
#[derive(Debug)]
pub struct DebugMismatch {
    pub entry: usize,
    /// None when the encoded object, state, function name and kind identify no body.
    pub instructions: Option<usize>,
    pub evidence: DebugEvidence,
}

/// What the file itself establishes about a mismatched row. A length match in a
/// different state does not establish which function the source lines belong to.
#[derive(Debug)]
pub enum DebugEvidence {
    EmptyStateHelper,
    NamedStateCandidates(Vec<StringId>),
    Unexplained,
}

#[derive(Debug)]
pub enum ValidationError {
    Invalid(Error),
    /// Every string reference and instruction passed. A VM can run the decoded
    /// bodies and omit these source mappings. The original rows remain on `Pex`.
    Debug(Vec<DebugMismatch>),
}

impl From<Error> for ValidationError {
    fn from(e: Error) -> Self {
        Self::Invalid(e)
    }
}
impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(e) => e.fmt(f),
            Self::Debug(rows) => write!(
                f,
                "{} debug line tables disagree with the encoded function bodies",
                rows.len()
            ),
        }
    }
}
impl std::error::Error for ValidationError {}

impl Function {
    /// Bytecode the Skyrim compiler emits to access the VM's implicit ::State slot.
    /// Callers also check that this is a method in the empty state.
    pub fn is_state_helper(&self, pex: &Pex, name: StringId) -> bool {
        let named = |id: StringId, expected: &str| pex.string(id).is_ok_and(|s| s.eq_ignore_ascii_case(expected));
        let identifier = |v: Value, expected: &str| matches!(v, Value::Identifier(id) if named(id, expected));
        let event_call = |i: &Instruction, event: &str| {
            matches!(i, Instruction::CallMethod { method, receiver, dest, args }
                if named(*method, event) && identifier(*receiver, "self") && identifier(*dest, "::NoneVar")
                    && args.values.is_empty() && args.count == 0)
        };
        if self.flags != 0 {
            return false;
        }
        match self.instructions.as_slice() {
            [Instruction::Return { value }] => named(name, "GetState") && identifier(*value, "::State"),
            [end, Instruction::Assign {
                dest,
                source: Value::Identifier(src),
            }, begin] => {
                named(name, "GotoState")
                    && identifier(*dest, "::State")
                    && self.params.len() == 1
                    && self.params[0].name == *src
                    && event_call(end, "OnEndState")
                    && event_call(begin, "OnBeginState")
            }
            _ => false,
        }
    }
}

impl Pex {
    /// Check a self-contained file. When a variable lives in another script, use
    /// `validate_with` and resolve it against the active load order's parent chain.
    pub fn validate(&self) -> Result<(), ValidationError> {
        self.validate_with(|_, _| false)
    }

    pub fn validate_with(&self, inherited: impl Fn(&Object, &str) -> bool) -> Result<(), ValidationError> {
        let mut bodies = HashMap::new();
        for flag in &self.user_flags {
            self.string(flag.name)?;
            if flag.bit >= u32::BITS as u8 {
                return Err(Error(format!("user flag bit {} is outside a 32-bit mask", flag.bit)).into());
            }
        }
        for obj in &self.objects {
            let object_name = self.string(obj.name)?;
            for id in [obj.parent, obj.doc, obj.auto_state] {
                self.string(id)?;
            }
            let mut members = HashSet::new();
            for var in &obj.variables {
                members.insert(self.string(var.name)?.to_ascii_lowercase());
                self.string(var.ty)?;
                self.check_value(var.default)?;
            }
            for prop in &obj.properties {
                members.insert(self.string(prop.name)?.to_ascii_lowercase());
                self.string(prop.ty)?;
                self.string(prop.doc)?;
                if let PropertyBody::Auto { backing } = prop.body {
                    self.string(backing)?;
                }
            }
            for state in &obj.states {
                self.string(state.name)?;
            }
            for (key, function) in obj.functions() {
                let name = self.string(key.name)?;
                let state = key.state.map(|id| self.string(id)).transpose()?.unwrap_or("");
                self.string(function.return_type)?;
                self.string(function.doc)?;
                let mut frame = HashSet::new();
                for var in function.params.iter().chain(&function.locals) {
                    frame.insert(self.string(var.name)?.to_ascii_lowercase());
                    self.string(var.ty)?;
                }
                let helper =
                    key.kind == FunctionKind::Method && state.is_empty() && function.is_state_helper(self, key.name);
                let bound = |variable: &str| {
                    let lower = variable.to_ascii_lowercase();
                    (lower == "self" && function.flags & flags::GLOBAL == 0)
                        || (helper && lower == "::state")
                        || frame.contains(&lower)
                        || members.contains(&lower)
                        || inherited(obj, variable)
                };
                for (pc, inst) in function.instructions.iter().enumerate() {
                    self.check_instruction(inst, pc, function.instructions.len(), &bound)
                        .map_err(|e| Error(format!("{object_name}.{state}::{name}, instruction {pc}: {e}")))?;
                }
                if self.debug.is_some() {
                    bodies.insert(
                        (
                            object_name.to_ascii_lowercase(),
                            state.to_ascii_lowercase(),
                            name.to_ascii_lowercase(),
                            key.kind,
                        ),
                        (function.instructions.len(), helper),
                    );
                }
            }
        }
        if let Some(debug) = &self.debug {
            let mut mismatches = Vec::new();
            for (entry, row) in debug.functions.iter().enumerate() {
                let key = (
                    self.string(row.object)?.to_ascii_lowercase(),
                    self.string(row.state)?.to_ascii_lowercase(),
                    self.string(row.name)?.to_ascii_lowercase(),
                    row.kind,
                );
                let body = bodies.get(&key);
                let instructions = body.map(|&(len, _)| len);
                if instructions != Some(row.lines.len()) {
                    let evidence = if row.lines.is_empty() && body.is_some_and(|&(_, helper)| helper) {
                        DebugEvidence::EmptyStateHelper
                    } else {
                        self.debug_state_candidates(row, &key.0, &key.1, &key.2)?
                    };
                    mismatches.push(DebugMismatch {
                        entry,
                        instructions,
                        evidence,
                    });
                }
            }
            if !mismatches.is_empty() {
                return Err(ValidationError::Debug(mismatches));
            }
        }
        Ok(())
    }

    fn debug_state_candidates(
        &self,
        row: &DebugFunction,
        owner: &str,
        state: &str,
        name: &str,
    ) -> Result<DebugEvidence, Error> {
        if row.kind != FunctionKind::Method || !state.is_empty() {
            return Ok(DebugEvidence::Unexplained);
        }
        let mut candidates = Vec::new();
        for obj in &self.objects {
            if !self.string(obj.name)?.eq_ignore_ascii_case(owner) {
                continue;
            }
            for state in &obj.states {
                if self.string(state.name)?.is_empty() {
                    continue;
                }
                for f in &state.functions {
                    if self.string(f.name)?.eq_ignore_ascii_case(name) && f.body.instructions.len() == row.lines.len() {
                        candidates.push(state.name);
                    }
                }
            }
        }
        Ok(if candidates.is_empty() {
            DebugEvidence::Unexplained
        } else {
            DebugEvidence::NamedStateCandidates(candidates)
        })
    }

    fn check_instruction(
        &self,
        inst: &Instruction,
        pc: usize,
        len: usize,
        bound: &impl Fn(&str) -> bool,
    ) -> Result<(), Error> {
        let mut result = Ok(());
        inst.visit_operands(|role, value| {
            if result.is_ok() {
                result = match (role, value) {
                    (OperandRole::Variable, Value::Identifier(id)) => self.string(id).and_then(|name| {
                        if bound(name) {
                            Ok(())
                        } else {
                            Err(Error(format!("undeclared variable {name}")))
                        }
                    }),
                    _ => self.check_value(value),
                };
            }
        });
        result?;
        match inst {
            Instruction::Jump { offset }
            | Instruction::JumpTrue { offset, .. }
            | Instruction::JumpFalse { offset, .. } => {
                let target = pc as i64 + i64::from(*offset);
                // A target equal to len returns None, just like falling off the end.
                if !(0..=len as i64).contains(&target) {
                    return Err(Error(format!("jump target {target} outside function")));
                }
            }
            Instruction::CallMethod { args, .. }
            | Instruction::CallParent { args, .. }
            | Instruction::CallStatic { args, .. }
                if usize::try_from(args.count) != Ok(args.values.len()) =>
            {
                return Err(Error(format!(
                    "call declares {} arguments, has {}",
                    args.count,
                    args.values.len()
                )));
            }
            _ => {}
        }
        Ok(())
    }

    fn check_value(&self, value: Value) -> Result<(), Error> {
        if let Value::String(id) | Value::Identifier(id) = value {
            self.string(id)?;
        }
        Ok(())
    }
}

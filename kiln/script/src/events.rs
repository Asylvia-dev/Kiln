use crate::{ErrorKind, Library, ScriptError, Value, Vm};

impl Vm {
    /// Deliver a host event once to each attached script that implements it.
    pub fn event(&mut self, lib: &Library, object: u64, name: &str, args: Vec<Value>) -> Vec<u64> {
        let mut stacks = Vec::new();
        for i in self.bindings.get(&object).cloned().unwrap_or_default() {
            let instance = &self.instances[i];
            if let Some(code) = crate::method(lib, &instance.class, &instance.state, name, false) {
                let class = instance.class.clone();
                match self.launch(lib, code, Some(i), args.clone()) {
                    Ok(id) => stacks.push(id),
                    Err(message) => self.errors.push(ScriptError {
                        kind: ErrorKind::TypeMismatch,
                        stack: self.next_stack,
                        class,
                        pc: 0,
                        message,
                    }),
                }
            }
        }
        stacks
    }

    pub fn suspended(&self, id: u64) -> bool {
        self.stacks.get(&id).is_some_and(|s| s.waiting)
    }

    /// Complete the native call exactly once, writing the value into its caller's saved destination.
    pub fn resume(&mut self, id: u64, value: Value) -> Result<(), String> {
        if !self.suspended(id) {
            return Err(format!("stack {id} is not suspended"));
        }
        let mut stack = self.stacks.remove(&id).ok_or("missing suspended stack")?;
        let outcome = self.finish(&mut stack, value).map_err(|e| e.message);
        stack.waiting = false;
        if outcome.is_err() {
            stack.result = Some(Value::None)
        }
        if stack.result.is_none() {
            self.ready.push_back(id)
        }
        self.stacks.insert(id, stack);
        outcome
    }
}

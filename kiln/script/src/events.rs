use crate::{Host, Library, Value, Vm};

impl Vm {
    /// Queue one delivery per attached script. An absent handler completes as a no-op.
    pub fn event(
        &mut self,
        lib: &Library,
        host: &mut impl Host,
        object: u64,
        name: &str,
        args: Vec<Value>,
    ) -> Result<Vec<u64>, String> {
        self.attach(lib, host, object)?;
        let mut stacks = Vec::new();
        for instance in self.bindings.get(&object).cloned().unwrap_or_default() {
            stacks.push(self.queue_event(instance, name, args.clone())?);
        }
        Ok(stacks)
    }

    pub(super) fn queue_event(
        &mut self,
        instance: usize,
        name: &str,
        args: Vec<Value>,
    ) -> Result<u64, String> {
        let event = crate::Event {
            instance,
            name: name.into(),
            args,
        };
        let stack = crate::Stack {
            id: self.next_stack,
            event: Some(event),
            ..Default::default()
        };
        self.enqueue(stack)
    }

    pub fn suspended(&self, id: u64) -> bool {
        self.stacks.get(&id).is_some_and(|s| s.waiting)
    }

    /// Complete the native call exactly once, writing the value into its caller's saved destination.
    pub fn resume(
        &mut self,
        lib: &Library,
        id: u64,
        reply: Result<Value, String>,
    ) -> Result<(), String> {
        if !self.suspended(id) {
            return Err(format!("stack {id} is not suspended"));
        }
        let mut stack = self.stacks.remove(&id).ok_or("missing suspended stack")?;
        let outcome = self
            .finish_native(lib, &mut stack, reply)
            .map_err(|e| e.message);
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

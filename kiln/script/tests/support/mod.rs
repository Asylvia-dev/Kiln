#![allow(dead_code)] // Each integration test crate uses a different subset of the PEX builder.

use kiln_formats::pex::{self, *};
use kiln_script::{Host, Library, NativeArrays, NativeCall, Reply, Vm};
use std::cell::RefCell;

/// Each synthetic file has its own string table, as an installed script does.
#[derive(Default)]
pub struct Names(RefCell<Vec<String>>);

impl Names {
    pub fn id(&self, name: &str) -> StringId {
        let mut strings = self.0.borrow_mut();
        if let Some(index) = strings.iter().position(|s| s == name) {
            return StringId(index.try_into().unwrap());
        }
        let index = strings.len().try_into().unwrap();
        strings.push(name.into());
        StringId(index)
    }

    pub fn var(&self, name: &str) -> Value {
        Value::Identifier(self.id(name))
    }

    pub fn string(&self, text: &str) -> Value {
        Value::String(self.id(text))
    }

    pub fn function(
        &self,
        ty: &str,
        params: &[(&str, &str)],
        locals: &[(&str, &str)],
        code: Vec<Instruction>,
    ) -> Function {
        let declare = |&(name, ty): &(&str, &str)| Declaration { name: self.id(name), ty: self.id(ty) };
        Function {
            return_type: self.id(ty),
            doc: self.id(""),
            flags: 0,
            user_flags: 0,
            params: params.iter().map(declare).collect(),
            locals: locals.iter().map(declare).collect(),
            instructions: code,
        }
    }

    pub fn state(&self, name: &str, methods: Vec<(&str, Function)>) -> State {
        State {
            name: self.id(name),
            functions: methods.into_iter().map(|(name, body)| NamedFunction { name: self.id(name), body }).collect(),
        }
    }

    pub fn object(&self, name: &str, parent: &str, auto_state: &str, states: Vec<State>) -> Object {
        Object {
            name: self.id(name),
            size: 0,
            parent: self.id(parent),
            doc: self.id(""),
            user_flags: 0,
            auto_state: self.id(auto_state),
            variables: vec![],
            properties: vec![],
            states,
        }
    }

    pub fn install(self, lib: &mut Library, object: Object) {
        let strings = self.0.into_inner();
        let class = strings[usize::from(object.name.0)].clone();
        let file = Pex {
            header: Header {
                magic: 0xfa57c0de,
                major: 3,
                minor: 2,
                game_id: 1,
                compile_time: 0,
                source: format!("{class}.psc"),
                user: String::new(),
                machine: String::new(),
            },
            strings,
            debug: None,
            user_flags: vec![],
            objects: vec![object],
            trailing: vec![],
        };
        lib.insert(&class, file).unwrap();
    }

    pub fn call(&self, name: &str, receiver: &str, dest: &str, args: Vec<pex::Value>) -> Instruction {
        Instruction::CallMethod {
            method: self.id(name),
            receiver: self.var(receiver),
            dest: self.var(dest),
            args: arguments(args),
        }
    }
}

pub fn arguments(values: Vec<Value>) -> Arguments {
    Arguments { count: values.len().try_into().unwrap(), values }
}

#[derive(Default)]
pub struct NoNatives;
impl Host for NoNatives {
    fn call(&mut self, call: &NativeCall, _: &mut NativeArrays<'_>) -> Reply {
        panic!("unexpected native call: {call:?}")
    }
}

pub fn run_function(
    lib: &Library,
    vm: &mut Vm,
    instance: usize,
    name: &str,
    args: Vec<kiln_script::Value>,
) -> kiln_script::Value {
    let stack = vm.start(lib, instance, name, args).unwrap();
    vm.run(lib, &mut NoNatives, 50_000);
    vm.result(stack).unwrap_or_else(|| panic!("{name} failed to return")).clone()
}

/// Exercise a single hand-authored body through the public binding and stack API.
pub fn program(names: Names, body: Function) -> (Vm, kiln_script::Value) {
    let obj = names.object("Test", "", "", vec![names.state("", vec![("Run", body)])]);
    let mut lib = Library::default();
    names.install(&mut lib, obj);
    let mut vm = Vm::default();
    let instance = vm.bind(&lib, 7, "Test").unwrap();
    let result = run_function(&lib, &mut vm, instance, "run", vec![]);
    (vm, result)
}

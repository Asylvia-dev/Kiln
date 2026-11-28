mod support;

use kiln_formats::pex::{flags, Instruction as Op, Property, PropertyBody, Value as P, Variable};
use kiln_script::{ErrorKind, Host, Library, NativeArrays, NativeCall, Reply, StartError, Value, Vm};
use support::*;

#[test]
fn external_entry_points_report_the_reason_a_stack_could_not_start() {
    let mut lib = Library::default();
    let n = Names::default();
    let stage = n.function("Int", &[("stage", "Int")], &[], vec![Op::Return { value: n.var("stage") }]);
    let parent = n.object("Parent", "", "", vec![n.state("", vec![("Stage", stage)])]);
    n.install(&mut lib, parent);
    let n = Names::default();
    let hidden = n.function("None", &[], &[], vec![]);
    let child =
        n.object("Child", "Parent", "", vec![n.state("", vec![]), n.state("Busy", vec![("OnlyWhenBusy", hidden)])]);
    n.install(&mut lib, child);
    let mut vm = Vm::default();
    let instance = vm.bind(&lib, 7, "Child").unwrap();

    for requested in ["Absent", "OnlyWhenBusy"] {
        assert!(matches!(vm.start(&lib, instance, requested, vec![]),
            Err(StartError::MissingMethod { class, member }) if class.eq_ignore_ascii_case("Child") && member == requested));
    }
    assert!(matches!(vm.start(&lib, instance, "Stage", vec![]), Err(StartError::InvalidCall(_))));
    assert!(matches!(vm.start(&lib, usize::MAX, "Stage", vec![]), Err(StartError::UnknownInstance)));
    assert_eq!(vm.run(&lib, &mut NoNatives, 100), 0);
    assert!(vm.errors.is_empty());
    assert_eq!(run_function(&lib, &mut vm, instance, "Stage", vec![Value::Int(37)]), Value::Int(37));
}

#[test]
fn methods_parent_and_globals_have_distinct_dispatch_and_frames() {
    let mut lib = Library::default();
    let n = Names::default();
    let method = n.function("Int", &[], &[], vec![Op::Return { value: P::Integer(11) }]);
    let specialized = n.function("Int", &[], &[], vec![Op::Return { value: P::Integer(22) }]);
    let mut global = n.function(
        "Int",
        &[("a", "Int"), ("b", "Int")],
        &[("tmp", "Int")],
        vec![Op::ISub { dest: n.var("tmp"), left: n.var("a"), right: n.var("b") }, Op::Return { value: n.var("tmp") }],
    );
    global.flags = flags::GLOBAL;
    let obj = n.object(
        "Parent",
        "",
        "",
        vec![
            n.state("", vec![("Answer", method), ("Difference", global)]),
            n.state("Busy", vec![("Answer", specialized)]),
        ],
    );
    n.install(&mut lib, obj);

    let n = Names::default();
    let child_default = n.function("Int", &[], &[], vec![Op::Return { value: P::Integer(33) }]);
    let run = n.function(
        "Int",
        &[],
        &[("tmp", "Int"), ("parentAnswer", "Int")],
        vec![
            n.call("Answer", "self", "tmp", vec![]),
            Op::CallParent { method: n.id("Answer"), dest: n.var("parentAnswer"), args: arguments(vec![]) },
            Op::CallStatic {
                class: n.id("pArEnT"),
                method: n.id("dIfFeReNcE"),
                dest: n.var("tmp"),
                args: arguments(vec![n.var("tmp"), n.var("parentAnswer")]),
            },
            Op::Return { value: n.var("tmp") },
        ],
    );
    let fetch = n.function(
        "Int",
        &[],
        &[("tmp", "Int")],
        vec![n.call("Answer", "self", "tmp", vec![]), Op::Return { value: n.var("tmp") }],
    );
    let obj = n.object(
        "Child",
        "parent",
        "busy",
        vec![n.state("", vec![("Answer", child_default), ("Run", run), ("Fetch", fetch)])],
    );
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    let id = vm.bind(&lib, 7, "child").unwrap();
    // A parent's active-state override precedes the child's empty-state fallback.
    assert_eq!(run_function(&lib, &mut vm, id, "Fetch", vec![]), Value::Int(22));
    assert_eq!(run_function(&lib, &mut vm, id, "Run", vec![]), Value::Int(0));
    assert!(vm.errors.is_empty(), "{:?}", vm.errors);

    // With an empty active state, self and explicit parent must resolve differently.
    let n = Names::default();
    let method = n.function("Int", &[], &[], vec![Op::Return { value: P::Integer(12) }]);
    let wrapper = n.function(
        "Int",
        &[],
        &[("p", "Int")],
        vec![
            Op::CallParent { method: n.id("Answer"), dest: n.var("p"), args: arguments(vec![]) },
            Op::Return { value: n.var("p") },
        ],
    );
    let obj = n.object("Second", "Parent", "", vec![n.state("", vec![("Answer", method), ("GetParent", wrapper)])]);
    n.install(&mut lib, obj);
    let id = vm.bind(&lib, 22, "Second").unwrap();
    assert_eq!(run_function(&lib, &mut vm, id, "GetParent", vec![]), Value::Int(11));
    assert_eq!(run_function(&lib, &mut vm, id, "Answer", vec![]), Value::Int(12));
    assert!(vm.errors.is_empty());
}

#[test]
fn inherited_properties_use_instance_storage_and_execute_accessor_bodies() {
    let mut lib = Library::default();
    let n = Names::default();
    let member = n.var("stored");
    let get = n.function(
        "Int",
        &[],
        &[("tmp", "Int")],
        vec![Op::IAdd { dest: n.var("tmp"), left: member, right: P::Integer(1) }, Op::Return { value: n.var("tmp") }],
    );
    let set = n.function(
        "None",
        &[("newValue", "Int")],
        &[],
        vec![Op::IMul { dest: member, left: n.var("newValue"), right: P::Integer(2) }],
    );
    let property = |name: &str, flags, body| Property {
        name: n.id(name),
        ty: n.id("Int"),
        doc: n.id(""),
        user_flags: 0,
        flags,
        body,
    };
    let mut parent = n.object("Parent", "", "", vec![n.state("", vec![])]);
    parent.variables.push(Variable { name: n.id("stored"), ty: n.id("Int"), user_flags: 0, default: P::Integer(3) });
    parent.properties.push(property(
        "Number",
        flags::AUTO | flags::READABLE | flags::WRITABLE,
        PropertyBody::Auto { backing: n.id("stored") },
    ));
    parent.properties.push(property(
        "Computed",
        flags::READABLE | flags::WRITABLE,
        PropertyBody::Accessors { get: Some(get), set: Some(set) },
    ));
    n.install(&mut lib, parent);

    let n = Names::default();
    let write = |property: &str| {
        n.function(
            "None",
            &[("other", "Child"), ("input", "Int")],
            &[],
            vec![Op::PropSet { property: n.id(property), receiver: n.var("other"), value: n.var("input") }],
        )
    };
    let read = |property: &str| {
        n.function(
            "Int",
            &[],
            &[("value", "Int")],
            vec![
                Op::PropGet { property: n.id(property), receiver: n.var("self"), dest: n.var("value") },
                Op::Return { value: n.var("value") },
            ],
        )
    };
    let child = n.object(
        "Child",
        "PARENT",
        "",
        vec![n.state(
            "",
            vec![
                ("Write", write("computed")),
                ("WriteAuto", write("NUMBER")),
                ("Read", read("Computed")),
                ("ReadAuto", read("Number")),
            ],
        )],
    );
    n.install(&mut lib, child);
    let mut vm = Vm::default();
    let first = vm.bind(&lib, 20, "Child").unwrap();
    let second = vm.bind(&lib, 21, "Child").unwrap();
    let other = Value::Object { id: 21, class: "Child".into() };
    assert_eq!(run_function(&lib, &mut vm, first, "Read", vec![]), Value::Int(4));
    vm.set_property(&lib, second, "nUmBeR", Value::Int(19)).unwrap();
    assert_eq!(run_function(&lib, &mut vm, second, "Read", vec![]), Value::Int(20));
    run_function(&lib, &mut vm, first, "Write", vec![other.clone(), Value::Int(7)]);
    assert_eq!(run_function(&lib, &mut vm, second, "ReadAuto", vec![]), Value::Int(14));
    assert_eq!(run_function(&lib, &mut vm, first, "ReadAuto", vec![]), Value::Int(3));
    run_function(&lib, &mut vm, first, "WriteAuto", vec![other, Value::Int(9)]);
    assert_eq!(run_function(&lib, &mut vm, second, "Read", vec![]), Value::Int(10));
    assert!(vm.errors.is_empty(), "{:?}", vm.errors);
}

#[test]
fn goto_state_calls_old_end_then_new_begin_and_preserves_fallback() {
    let n = Names::default();
    let mut lib = Library::default();
    let state = n.var("::State");
    let param = ("newState", "String");
    let get = n.function("String", &[], &[], vec![Op::Return { value: state }]);
    let set = n.function(
        "None",
        &[param],
        &[("::NoneVar", "None")],
        vec![
            n.call("OnEndState", "self", "::NoneVar", vec![]),
            Op::Assign { dest: state, source: n.var("newState") },
            n.call("OnBeginState", "self", "::NoneVar", vec![]),
        ],
    );
    let trace = n.var("history");
    let append =
        |event| n.function("None", &[], &[], vec![Op::StrCat { dest: trace, left: trace, right: n.string(event) }]);
    let read = n.function("String", &[], &[], vec![Op::Return { value: trace }]);
    let mut obj = n.object(
        "Test",
        "",
        "Closed",
        vec![
            n.state(
                "",
                vec![
                    ("GetState", get),
                    ("GotoState", set),
                    ("History", read),
                    ("OnBeginState", append("/default-begin")),
                ],
            ),
            n.state("Closed", vec![("OnEndState", append("/closed-end")), ("OnBeginState", append("/closed-begin"))]),
            n.state("Open", vec![("OnBeginState", append("/open-begin"))]),
        ],
    );
    obj.variables.push(Variable {
        name: n.id("history"),
        ty: n.id("String"),
        default: n.string("start"),
        user_flags: 0,
    });
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    let id = vm.bind(&lib, 10, "Test").unwrap();
    let string = |s: &str| Value::String(s.into());
    assert_eq!(run_function(&lib, &mut vm, id, "GetState", vec![]), string("Closed"));
    assert_eq!(run_function(&lib, &mut vm, id, "History", vec![]), string("start"));
    run_function(&lib, &mut vm, id, "GoToState", vec![string("open")]);
    assert_eq!(run_function(&lib, &mut vm, id, "History", vec![]), string("start/closed-end/open-begin"));
    run_function(&lib, &mut vm, id, "GoToState", vec![string("x")]);
    assert_eq!(run_function(&lib, &mut vm, id, "GetState", vec![]), string("x"));
    assert_eq!(run_function(&lib, &mut vm, id, "History", vec![]), string("start/closed-end/open-begin/default-begin"));
    assert!(vm.errors.is_empty(), "{:?}", vm.errors);
}

#[derive(Default)]
struct WaitingHost {
    calls: Vec<(String, Option<u64>, Vec<Value>, String)>,
}
impl Host for WaitingHost {
    fn call(&mut self, c: &NativeCall, _: &mut NativeArrays<'_>) -> Reply {
        self.calls.push((c.class.to_ascii_lowercase(), c.receiver, c.args.clone(), c.return_type.to_ascii_lowercase()));
        assert!(c.method.eq_ignore_ascii_case("Delay"));
        Reply::Later
    }
}

#[test]
fn budget_and_latent_calls_preserve_frames_and_binding_order() {
    let mut lib = Library::default();
    for (class, marker) in [("Second", 91), ("First", 52)] {
        let n = Names::default();
        let mut native = n.function("Int", &[("arg", "Int")], &[], vec![]);
        native.flags = flags::NATIVE;
        let out = n.var("out");
        let inner = n.function(
            "Int",
            &[],
            &[("out", "Int")],
            vec![
                n.call("Delay", "self", "out", vec![P::Integer(marker)]),
                Op::IAdd { dest: out, left: out, right: P::Integer(marker) },
                Op::Return { value: out },
            ],
        );
        let event = n.function(
            "Int",
            &[],
            &[("out", "Int")],
            vec![n.call("Inner", "self", "out", vec![]), Op::Return { value: out }],
        );
        let obj =
            n.object(class, "", "", vec![n.state("", vec![("Delay", native), ("Inner", inner), ("OnAction", event)])]);
        n.install(&mut lib, obj);
    }
    let mut vm = Vm::default();
    vm.bind(&lib, 8, "Second").unwrap();
    vm.bind(&lib, 8, "First").unwrap();
    vm.bind(&lib, 9, "First").unwrap();
    let stacks = vm.event(&lib, &mut NoNatives, 8, "OnAction", vec![]).unwrap();
    assert_eq!(stacks.len(), 2);
    let mut host = WaitingHost::default();
    assert_eq!(vm.run(&lib, &mut host, 0), 0);
    assert!(host.calls.is_empty());
    assert!(vm.run(&lib, &mut host, 1) <= 1);
    vm.run(&lib, &mut host, 100);
    assert_eq!(
        host.calls,
        [
            ("second".into(), Some(8), vec![Value::Int(91)], "int".into()),
            ("first".into(), Some(8), vec![Value::Int(52)], "int".into()),
        ]
    );
    assert!(stacks.iter().all(|&s| vm.suspended(s) && vm.result(s).is_none()));
    assert_eq!(vm.run(&lib, &mut host, 100), 0);
    vm.resume(&lib, stacks[1], Ok(Value::Int(-2))).unwrap();
    assert!(vm.resume(&lib, stacks[1], Ok(Value::Int(-9))).is_err());
    vm.run(&lib, &mut host, 100);
    assert_eq!(vm.result(stacks[1]), Some(&Value::Int(50)));
    assert!(vm.suspended(stacks[0]));
    vm.resume(&lib, stacks[0], Ok(Value::Int(9))).unwrap();
    vm.run(&lib, &mut host, 100);
    assert_eq!(vm.result(stacks[0]), Some(&Value::Int(100)));
    assert_eq!(host.calls.len(), 2, "resuming replayed a native call");
    assert!(vm.errors.is_empty(), "{:?}", vm.errors);
}

#[test]
fn recoverable_errors_are_reported_and_calls_continue() {
    let n = Names::default();
    let dest = n.var("out");
    let code = vec![
        n.call("Anything", "target", "out", vec![]),
        n.call("Unknown", "self", "out", vec![]),
        Op::PropGet { property: n.id("Missing"), receiver: n.var("self"), dest },
        Op::Cast { dest: n.var("target"), source: P::Integer(2) },
        Op::IDiv { dest, left: P::Integer(5), right: P::Integer(0) },
        Op::IMod { dest, left: P::Integer(5), right: P::Integer(0) },
        Op::FDiv { dest: n.var("f"), left: P::Float(-0.5), right: P::Float(0.0) },
        Op::IAdd { dest, left: n.string("str"), right: P::Integer(2) },
        Op::Return { value: P::Integer(17) },
    ];
    let body = n.function("Int", &[], &[("target", "Test"), ("out", "Int"), ("f", "Float")], code);
    let (vm, value) = program(n, body);
    assert_eq!(value, Value::Int(17));
    let kinds: Vec<_> = vm.errors.iter().map(|e| &e.kind).collect();
    assert_eq!(
        kinds,
        [
            &ErrorKind::NoneReceiver,
            &ErrorKind::MissingMethod,
            &ErrorKind::MissingProperty,
            &ErrorKind::BadCast,
            &ErrorKind::DivideByZero,
            &ErrorKind::DivideByZero,
            &ErrorKind::DivideByZero,
            &ErrorKind::TypeMismatch,
        ]
    );
}

#[test]
fn unbound_inherited_operand_is_identified_at_run_time() {
    // Library::insert allows a child to be supplied before its parent. A caller that
    // skips whole-library validation still gets a diagnostic on the executing stack.
    let n = Names::default();
    let body = n.function(
        "Int",
        &[],
        &[("out", "Int")],
        vec![
            Op::Assign { dest: n.var("out"), source: n.var("MissingInheritedMember") },
            Op::Return { value: P::Integer(9) },
        ],
    );
    let child = n.object("Child", "MissingParent", "", vec![n.state("", vec![("Run", body)])]);
    let mut lib = Library::default();
    n.install(&mut lib, child);
    assert!(lib.validate("Child").is_err());
    let mut vm = Vm::default();
    let id = vm.bind(&lib, 2, "Child").unwrap();
    assert_eq!(run_function(&lib, &mut vm, id, "Run", vec![]), Value::Int(9));
    assert_eq!(vm.errors.len(), 1);
    assert_eq!(vm.errors[0].kind, ErrorKind::InvalidBytecode);
    assert_eq!(vm.errors[0].pc, 0);
    assert!(vm.errors[0].class.eq_ignore_ascii_case("Child"));
    assert_eq!(vm.errors[0].function, "Run");
    assert_eq!(vm.errors[0].state, "");
}

#[test]
fn recursive_calls_report_a_frame_limit_and_can_unwind() {
    let n = Names::default();
    let body = n.function(
        "Int",
        &[],
        &[("out", "Int")],
        vec![n.call("Run", "self", "out", vec![]), Op::Return { value: P::Integer(1) }],
    );
    let (vm, value) = program(n, body);
    assert_eq!(value, Value::Int(1));
    assert_eq!(vm.errors.len(), 1);
    assert_eq!(vm.errors[0].kind, ErrorKind::StackLimit);
}

#[test]
fn casts_and_equality_use_object_identity_and_array_identity() {
    let n = Names::default();
    let mut lib = Library::default();
    let parent = n.object("Parent", "", "", vec![n.state("", vec![])]);
    n.install(&mut lib, parent);
    let n = Names::default();
    let cast = |ret: &str, source: &str| {
        n.function(
            ret,
            &[("value", source)],
            &[("out", ret)],
            vec![Op::Cast { dest: n.var("out"), source: n.var("value") }, Op::Return { value: n.var("out") }],
        )
    };
    let same = |ty| {
        n.function(
            "Bool",
            &[("l", ty), ("r", ty)],
            &[("out", "Bool")],
            vec![
                Op::CmpEq { dest: n.var("out"), left: n.var("l"), right: n.var("r") },
                Op::Return { value: n.var("out") },
            ],
        )
    };
    let child = n.object(
        "Child",
        "Parent",
        "",
        vec![n.state(
            "",
            vec![
                ("Upcast", cast("Parent", "Child")),
                ("Downcast", cast("Child", "Parent")),
                ("ArrayTruth", cast("Bool", "Int[]")),
                ("ArrayType", cast("Float[]", "Int[]")),
                ("SameObject", same("Parent")),
                ("SameArray", same("Int[]")),
            ],
        )],
    );
    n.install(&mut lib, child);
    let mut vm = Vm::default();
    let id = vm.bind(&lib, 1, "Child").unwrap();
    let object = |id, class: &str| Value::Object { id, class: class.into() };
    let parent = run_function(&lib, &mut vm, id, "Upcast", vec![object(1, "Child")]);
    let original = run_function(&lib, &mut vm, id, "Downcast", vec![parent.clone()]);
    let projected = run_function(&lib, &mut vm, id, "Upcast", vec![object(99, "Child")]);
    assert_eq!(run_function(&lib, &mut vm, id, "Downcast", vec![projected]), object(99, "Child"));
    assert_eq!(run_function(&lib, &mut vm, id, "SameObject", vec![parent, original]), Value::Bool(true));
    assert_eq!(run_function(&lib, &mut vm, id, "Downcast", vec![object(7, "Parent")]), Value::None);
    assert!(vm.errors.is_empty(), "object downcasts can be used as predicates");
    let empty = vm.array("Int", vec![]);
    let a = vm.array("Int", vec![Value::Int(1)]);
    let b = vm.array("Int", vec![Value::Int(1)]);
    assert_eq!(run_function(&lib, &mut vm, id, "ArrayTruth", vec![empty]), Value::Bool(false));
    assert_eq!(run_function(&lib, &mut vm, id, "ArrayTruth", vec![a.clone()]), Value::Bool(true));
    assert_eq!(run_function(&lib, &mut vm, id, "SameArray", vec![a.clone(), a.clone()]), Value::Bool(true));
    assert_eq!(run_function(&lib, &mut vm, id, "SameArray", vec![a, b.clone()]), Value::Bool(false));
    assert_eq!(run_function(&lib, &mut vm, id, "ArrayType", vec![b]), Value::None);
    assert_eq!(vm.errors.last().unwrap().kind, ErrorKind::BadCast);
}

#[test]
fn a_native_global_returns_an_object_and_the_host_can_supply_its_actual_type() {
    struct PlayerHost;
    impl Host for PlayerHost {
        fn call(&mut self, c: &NativeCall, _: &mut NativeArrays<'_>) -> Reply {
            assert!(c.receiver.is_none());
            assert!(c.class.eq_ignore_ascii_case("World"));
            assert!(c.method.eq_ignore_ascii_case("Find"));
            assert!(c.return_type.eq_ignore_ascii_case("Form"));
            assert_eq!(c.args, [Value::Int(17)]);
            Reply::Ready(Value::Object { id: 77, class: "Form".into() })
        }
        fn cast_object(&mut self, id: u64, class: &str) -> bool {
            id == 77 && class.eq_ignore_ascii_case("Actor")
        }
    }
    let n = Names::default();
    let mut lib = Library::default();
    let mut native = n.function("Form", &[("id", "Int")], &[], vec![]);
    native.flags = flags::NATIVE | flags::GLOBAL;
    let test = n.function(
        "Actor",
        &[],
        &[("f", "Form"), ("a", "Actor")],
        vec![
            Op::CallStatic {
                class: n.id("World"),
                method: n.id("Find"),
                dest: n.var("f"),
                args: arguments(vec![P::Integer(17)]),
            },
            Op::Cast { dest: n.var("a"), source: n.var("f") },
            Op::Return { value: n.var("a") },
        ],
    );
    let class = n.object("World", "", "", vec![n.state("", vec![("Find", native), ("Run", test)])]);
    n.install(&mut lib, class);
    let mut vm = Vm::default();
    let instance = vm.bind(&lib, 3, "World").unwrap();
    let stack = vm.start(&lib, instance, "Run", vec![]).unwrap();
    vm.run(&lib, &mut PlayerHost, 100);
    assert_eq!(vm.result(stack), Some(&Value::Object { id: 77, class: "Actor".into() }));
    assert!(vm.errors.is_empty());
}

#[test]
fn errors_replace_the_failed_destination_and_leave_read_only_properties_intact() {
    let n = Names::default();
    let mut lib = Library::default();
    let dest = n.var("out");
    let receiver = n.var("self");
    let get = n.function("Int", &[], &[], vec![Op::Return { value: P::Integer(11) }]);
    let run = n.function(
        "Int",
        &[],
        &[("out", "Int"), ("fallback", "Int"), ("missing", "Test")],
        vec![
            Op::PropSet { property: n.id("ReadOnly"), receiver, value: P::Integer(15) },
            Op::Assign { dest: n.var("fallback"), source: P::Integer(999) },
            n.call("MissingOnNone", "missing", "fallback", vec![]),
            Op::PropGet { property: n.id("ReadOnly"), receiver, dest },
            Op::IAdd { dest, left: dest, right: n.var("fallback") },
            Op::Return { value: dest },
        ],
    );
    let mut class = n.object("Test", "", "", vec![n.state("", vec![("Run", run)])]);
    class.properties.push(Property {
        name: n.id("ReadOnly"),
        ty: n.id("Int"),
        doc: n.id(""),
        user_flags: 0,
        flags: flags::READABLE,
        body: PropertyBody::Accessors { get: Some(get), set: None },
    });
    n.install(&mut lib, class);
    let mut vm = Vm::default();
    let instance = vm.bind(&lib, 2, "Test").unwrap();
    assert_eq!(run_function(&lib, &mut vm, instance, "Run", vec![]), Value::Int(11));
    let errors: Vec<_> = vm.errors.iter().map(|e| &e.kind).collect();
    assert_eq!(errors, [&ErrorKind::MissingProperty, &ErrorKind::NoneReceiver]);
}

#[test]
fn natives_can_update_array_arguments_and_return_a_new_array() {
    struct ArrayHost;
    impl Host for ArrayHost {
        fn call(&mut self, c: &NativeCall, arrays: &mut NativeArrays<'_>) -> Reply {
            let source = &c.args[0];
            assert_eq!(arrays.values(source).unwrap(), &[Value::Int(5)]);
            arrays.values_mut(source).unwrap()[0] = Value::Int(7);
            Reply::Ready(arrays.new_array("Int", vec![Value::Int(3)]))
        }
    }
    let n = Names::default();
    let mut lib = Library::default();
    let mut native = n.function("Int[]", &[("array", "Int[]")], &[], vec![]);
    native.flags = flags::NATIVE | flags::GLOBAL;
    let mutate = Op::CallStatic {
        class: n.id("Test"),
        method: n.id("Change"),
        dest: n.var("newArray"),
        args: arguments(vec![n.var("original")]),
    };
    let run = n.function(
        "Int",
        &[("original", "Int[]")],
        &[("newArray", "Int[]"), ("oldValue", "Int"), ("newValue", "Int")],
        vec![
            mutate,
            Op::ArrayGetElement { dest: n.var("oldValue"), array: n.var("original"), index: P::Integer(0) },
            Op::ArrayGetElement { dest: n.var("newValue"), array: n.var("newArray"), index: P::Integer(0) },
            Op::ISub { dest: n.var("oldValue"), left: n.var("oldValue"), right: n.var("newValue") },
            Op::Return { value: n.var("oldValue") },
        ],
    );
    let obj = n.object("Test", "", "", vec![n.state("", vec![("Change", native), ("Run", run)])]);
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    let id = vm.bind(&lib, 1, "Test").unwrap();
    let input = vm.array("Int", vec![Value::Int(5)]);
    let stack = vm.start(&lib, id, "Run", vec![input]).unwrap();
    vm.run(&lib, &mut ArrayHost, 100);
    assert_eq!(vm.result(stack), Some(&Value::Int(4)));
    assert!(vm.errors.is_empty());
}

#[test]
fn fresh_instances_start_in_the_nearest_declared_auto_state() {
    let mut lib = Library::default();
    for (class, parent, auto) in
        [("Base", "", "Idle"), ("Middle", "Base", "Waiting"), ("Child", "Middle", ""), ("Leaf", "Child", "")]
    {
        let n = Names::default();
        let get = n.function("String", &[], &[], vec![Op::Return { value: n.var("::State") }]);
        let handler = n.function("String", &[], &[], vec![Op::Return { value: n.string(class) }]);
        let mut states = vec![n.state("", vec![("GetState", get)])];
        if !auto.is_empty() {
            states.push(n.state(auto, vec![("OnTriggerEnter", handler)]));
        }
        let obj = n.object(class, parent, auto, states);
        n.install(&mut lib, obj);
    }
    let mut vm = Vm::default();
    let i = vm.bind(&lib, 1, "Leaf").unwrap();
    assert_eq!(run_function(&lib, &mut vm, i, "GetState", vec![]), Value::String("Waiting".into()));
    assert_eq!(run_function(&lib, &mut vm, i, "OnTriggerEnter", vec![]), Value::String("Middle".into()));
}

#[test]
fn budget_boundaries_preserve_a_stacks_read_modify_write() {
    let n = Names::default();
    let temp = n.var("temp");
    let count = n.var("count");
    let increment = n.function(
        "Int",
        &[],
        &[("temp", "Int")],
        vec![
            Op::Assign { dest: temp, source: count },
            Op::IAdd { dest: temp, left: temp, right: P::Integer(1) },
            Op::Assign { dest: count, source: temp },
            Op::Return { value: count },
        ],
    );
    let mut obj = n.object("Counter", "", "", vec![n.state("", vec![("Increment", increment)])]);
    obj.variables.push(Variable { name: n.id("count"), ty: n.id("Int"), default: P::Integer(0), user_flags: 0 });
    let mut lib = Library::default();
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    let i = vm.bind(&lib, 1, "Counter").unwrap();
    let first = vm.start(&lib, i, "Increment", vec![]).unwrap();
    let second = vm.start(&lib, i, "Increment", vec![]).unwrap();
    while vm.run(&lib, &mut NoNatives, 1) != 0 {}
    assert_eq!(vm.result(first), Some(&Value::Int(1)));
    assert_eq!(vm.result(second), Some(&Value::Int(2)));
}

#[test]
fn calls_bind_each_argument_in_bytecode_order_to_parameters_in_declaration_order() {
    let n = Names::default();
    let join = n.function(
        "String",
        &[("z", "String"), ("a", "String"), ("m", "String")],
        &[("out", "String")],
        vec![
            Op::StrCat { dest: n.var("out"), left: n.var("z"), right: n.var("a") },
            Op::StrCat { dest: n.var("out"), left: n.var("out"), right: n.var("m") },
            Op::Return { value: n.var("out") },
        ],
    );
    let run = n.function(
        "String",
        &[("first", "String"), ("second", "String")],
        &[("out", "String")],
        vec![
            n.call("Join", "self", "out", vec![n.var("second"), n.string("/"), n.var("first")]),
            Op::Return { value: n.var("out") },
        ],
    );
    let obj = n.object("Test", "", "", vec![n.state("", vec![("Run", run), ("Join", join)])]);
    let mut lib = Library::default();
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    let i = vm.bind(&lib, 1, "Test").unwrap();
    let args = vec![Value::String("north".into()), Value::String("south".into())];
    assert_eq!(run_function(&lib, &mut vm, i, "Run", args), Value::String("south/north".into()));
    assert!(vm.errors.is_empty());
}

#[test]
fn attachment_initialization_reads_editor_values_once_before_the_first_event() {
    struct Editor;
    impl Host for Editor {
        fn call(&mut self, _: &NativeCall, _: &mut NativeArrays) -> Reply {
            unreachable!()
        }
        fn attachments(&mut self, _: u64, _: &mut NativeArrays) -> Result<Vec<kiln_script::Attachment>, String> {
            Ok(vec![kiln_script::Attachment {
                class: "Quest".into(),
                properties: vec![("Start".into(), Value::Int(12))],
            }])
        }
    }
    let n = Names::default();
    let stored = n.var("stored");
    let init = n.function("None", &[], &[], vec![Op::IAdd { dest: stored, left: stored, right: P::Integer(1) }]);
    let get = n.function("Int", &[], &[], vec![Op::Return { value: stored }]);
    let mut obj = n.object("Quest", "", "", vec![n.state("", vec![("OnInit", init), ("OnHit", get)])]);
    obj.variables.push(Variable { name: n.id("stored"), ty: n.id("Int"), default: P::None, user_flags: 0 });
    obj.properties.push(Property {
        name: n.id("Start"),
        ty: n.id("Int"),
        doc: n.id(""),
        user_flags: 0,
        flags: flags::AUTO | flags::READABLE | flags::WRITABLE,
        body: PropertyBody::Auto { backing: n.id("stored") },
    });
    let mut lib = Library::default();
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    for _ in 0..2 {
        let hit = vm.event(&lib, &mut Editor, 1, "OnHit", vec![]).unwrap()[0];
        vm.run(&lib, &mut Editor, 100);
        assert_eq!(vm.take_result(hit), Some(Value::Int(13)));
    }
}

#[test]
fn growing_strings_and_repeated_errors_stay_bounded() {
    let n = Names::default();
    let text = n.var("text");
    let mut code = vec![Op::Assign { dest: text, source: n.string("x") }];
    for _ in 0..usize::BITS {
        code.push(Op::StrCat { dest: text, left: text, right: text });
    }
    let faults = kiln_script::MAX_RECORDED_ERRORS + 10;
    for _ in 0..faults {
        code.push(Op::IDiv { dest: n.var("i"), left: P::Integer(1), right: P::Integer(0) });
    }
    code.push(Op::Return { value: text });
    let body = n.function("String", &[], &[("text", "String"), ("i", "Int")], code);
    let (vm, result) = program(n, body);
    assert_eq!(result, Value::String(String::new()));
    assert_eq!(vm.errors.first().unwrap().kind, ErrorKind::StringLimit);
    assert_eq!(vm.errors.last().unwrap().kind, ErrorKind::ErrorLimit);
    assert!(vm.errors.len() <= kiln_script::MAX_RECORDED_ERRORS);
    assert_eq!(vm.errors.len() - 1 + vm.dropped_errors as usize, faults + 1);
}

#[test]
fn native_failures_and_wrong_answers_are_reported_at_the_declaration() {
    struct Answer(Option<Reply>);
    impl Host for Answer {
        fn call(&mut self, _: &NativeCall, _: &mut NativeArrays<'_>) -> Reply {
            self.0.take().unwrap()
        }
    }
    let n = Names::default();
    let mut answer = n.function("Float", &[], &[], vec![]);
    answer.flags = flags::NATIVE;
    let run = n.function(
        "Float",
        &[],
        &[("out", "Float")],
        vec![
            n.call("Answer", "self", "out", vec![]),
            Op::FAdd { dest: n.var("out"), left: n.var("out"), right: P::Float(1.5) },
            Op::Return { value: n.var("out") },
        ],
    );
    let obj = n.object(
        "Test",
        "",
        "Active",
        vec![n.state("", vec![("Run", run)]), n.state("Active", vec![("Answer", answer)])],
    );
    let mut lib = Library::default();
    n.install(&mut lib, obj);
    for latent in [false, true] {
        for failure in [false, true] {
            let mut vm = Vm::default();
            let id = vm.bind(&lib, 8, "Test").unwrap();
            let stack = vm.start(&lib, id, "Run", vec![]).unwrap();
            let reply = if failure { Reply::Error("unavailable".into()) } else { Reply::Ready(Value::Int(8)) };
            let mut host = Answer(Some(if latent { Reply::Later } else { reply }));
            vm.run(&lib, &mut host, 100);
            if latent {
                assert_eq!(vm.take_result(stack), None);
                let value = if failure { Err("unavailable".into()) } else { Ok(Value::Int(8)) };
                vm.resume(&lib, stack, value).unwrap();
                vm.run(&lib, &mut host, 100);
            }
            assert_eq!(vm.take_result(stack), Some(Value::Float(1.5)));
            assert_eq!(vm.take_result(stack), None);
            assert_eq!(vm.errors.len(), 1);
            let e = &vm.errors[0];
            assert_eq!((&*e.function, &*e.state, e.pc), ("Answer", "Active", 0));
            assert_eq!(e.kind, if failure { ErrorKind::HostError } else { ErrorKind::TypeMismatch });
        }
    }
}

#[test]
fn first_access_supplies_authored_property_values_and_preserves_event_order() {
    struct BindHost(Vec<u64>);
    impl Host for BindHost {
        fn call(&mut self, _: &NativeCall, _: &mut NativeArrays<'_>) -> Reply {
            unreachable!()
        }
        fn attachments(&mut self, id: u64, _: &mut NativeArrays<'_>) -> Result<Vec<kiln_script::Attachment>, String> {
            self.0.push(id);
            Ok([("Second", 42), ("First", 13)]
                .into_iter()
                .map(|(class, value)| kiln_script::Attachment {
                    class: class.into(),
                    properties: vec![("Number".into(), Value::Int(value))],
                })
                .collect())
        }
    }
    let mut lib = Library::default();
    for class in ["First", "Second"] {
        let n = Names::default();
        let get = || n.function("Int", &[], &[], vec![Op::Return { value: n.var("stored") }]);
        let set = n.function(
            "None",
            &[("value", "Int")],
            &[],
            vec![Op::Assign { dest: n.var("stored"), source: n.var("value") }],
        );
        let mut obj = n.object(class, "", "", vec![n.state("", vec![("OnHit", get())])]);
        obj.variables.push(Variable { name: n.id("stored"), ty: n.id("Int"), default: P::None, user_flags: 0 });
        obj.properties.push(Property {
            name: n.id("Number"),
            ty: n.id("Int"),
            doc: n.id(""),
            user_flags: 0,
            flags: flags::WRITABLE | flags::READABLE,
            body: PropertyBody::Accessors { set: Some(set), get: Some(get()) },
        });
        n.install(&mut lib, obj);
    }
    let n = Names::default();
    let read = n.function(
        "Int",
        &[("target", "First")],
        &[("out", "Int")],
        vec![
            Op::PropGet { property: n.id("Number"), receiver: n.var("target"), dest: n.var("out") },
            Op::Return { value: n.var("out") },
        ],
    );
    let obj = n.object("Read", "", "", vec![n.state("", vec![("Read", read)])]);
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    let id = vm.bind(&lib, 8, "Read").unwrap();
    let mut host = BindHost(vec![]);
    let stack = vm.start(&lib, id, "Read", vec![Value::Object { id: 7, class: "First".into() }]).unwrap();
    vm.run(&lib, &mut host, 100);
    assert_eq!(vm.take_result(stack), Some(Value::Int(13)));
    let ids = vm.event(&lib, &mut host, 7, "OnHit", vec![]).unwrap();
    vm.run(&lib, &mut host, 100);
    assert_eq!(ids.into_iter().filter_map(|s| vm.take_result(s)).collect::<Vec<_>>(), [Value::Int(42), Value::Int(13)]);
    assert_eq!(host.0, [7]);
    assert!(vm.errors.is_empty());
}

#[test]
fn queued_events_select_the_handler_when_the_stack_begins() {
    let n = Names::default();
    let hit = n.function(
        "Int",
        &[],
        &[],
        vec![Op::Assign { dest: n.var("::State"), source: n.string("Hit") }, Op::Return { value: P::Integer(1) }],
    );
    let again = n.function("Int", &[], &[], vec![Op::Return { value: P::Integer(2) }]);
    let obj =
        n.object("Target", "", "", vec![n.state("", vec![("OnHit", hit)]), n.state("Hit", vec![("OnHit", again)])]);
    let mut lib = Library::default();
    n.install(&mut lib, obj);
    let mut vm = Vm::default();
    vm.bind(&lib, 1, "Target").unwrap();
    let first = vm.event(&lib, &mut NoNatives, 1, "OnHit", vec![]).unwrap()[0];
    let second = vm.event(&lib, &mut NoNatives, 1, "OnHit", vec![]).unwrap()[0];
    vm.run(&lib, &mut NoNatives, 100);
    assert_eq!(vm.result(first), Some(&Value::Int(1)));
    assert_eq!(vm.result(second), Some(&Value::Int(2)));
}

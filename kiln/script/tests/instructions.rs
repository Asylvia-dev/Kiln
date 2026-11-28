mod support;

use kiln_formats::pex::{Instruction as Op, Value as P};
use kiln_script::{ErrorKind, Value};
use support::*;

#[test]
fn arithmetic_comparisons_and_string_operators() {
    let n = Names::default();
    let dest = n.var("out");
    macro_rules! binary {
        ($op:ident, $left:expr, $right:expr) => {
            Op::$op { dest, left: $left, right: $right }
        };
    }
    let i = P::Integer;
    let f = P::Float;
    let cases = [
        (binary!(IAdd, i(-7), i(3)), "Int", Value::Int(-4)),
        (binary!(ISub, i(-7), i(3)), "Int", Value::Int(-10)),
        (binary!(IMul, i(-7), i(3)), "Int", Value::Int(-21)),
        (binary!(IDiv, i(-7), i(3)), "Int", Value::Int(-2)),
        (binary!(IMod, i(-7), i(3)), "Int", Value::Int(-1)),
        (binary!(IAdd, i(i32::MAX), i(1)), "Int", Value::Int(i32::MIN)),
        (binary!(IDiv, i(i32::MIN), i(-1)), "Int", Value::Int(i32::MIN)),
        (binary!(FAdd, f(-1.5), f(2.0)), "Float", Value::Float(0.5)),
        (binary!(FSub, f(-1.5), f(2.0)), "Float", Value::Float(-3.5)),
        (binary!(FMul, f(-1.5), f(2.0)), "Float", Value::Float(-3.0)),
        (binary!(FDiv, f(-1.5), f(2.0)), "Float", Value::Float(-0.75)),
        (Op::INeg { dest, source: i(-7) }, "Int", Value::Int(7)),
        (Op::FNeg { dest, source: f(1.25) }, "Float", Value::Float(-1.25)),
        (Op::Not { dest, source: P::Bool(1) }, "Bool", Value::Bool(false)),
        (binary!(CmpEq, n.string("RiVeR"), n.string("river")), "Bool", Value::Bool(true)),
        (binary!(CmpEq, i(-1), i(0)), "Bool", Value::Bool(false)),
        (binary!(CmpLt, i(-1), i(0)), "Bool", Value::Bool(true)),
        (binary!(CmpLt, i(1), i(1)), "Bool", Value::Bool(false)),
        (binary!(CmpLte, i(1), i(1)), "Bool", Value::Bool(true)),
        (binary!(CmpLte, i(1), i(-1)), "Bool", Value::Bool(false)),
        (binary!(CmpGt, f(1.5), f(1.0)), "Bool", Value::Bool(true)),
        (binary!(CmpGt, f(1.5), f(1.5)), "Bool", Value::Bool(false)),
        (binary!(CmpGte, f(1.5), f(1.5)), "Bool", Value::Bool(true)),
        (binary!(CmpGte, f(-1.5), f(1.5)), "Bool", Value::Bool(false)),
        (binary!(CmpEq, f(f32::MIN_POSITIVE), f(0.0)), "Bool", Value::Bool(true)),
        (binary!(CmpGt, f(f32::MIN_POSITIVE), f(0.0)), "Bool", Value::Bool(false)),
        (binary!(CmpLte, f(f32::MIN_POSITIVE), f(0.0)), "Bool", Value::Bool(true)),
        (binary!(StrCat, n.string("River"), n.string("wood")), "String", Value::String("Riverwood".into())),
    ];
    let mut methods = vec![];
    let mut answers = vec![];
    for (index, (instruction, ty, result)) in cases.into_iter().enumerate() {
        let label = format!("{}_{index}", instruction.mnemonic());
        methods.push(n.function(ty, &[], &[("out", ty)], vec![instruction, Op::Return { value: dest }]));
        answers.push((label, result));
    }
    let named = answers.iter().zip(methods).map(|((name, _), f)| (name.as_str(), f)).collect();
    let obj = n.object("Test", "", "", vec![n.state("", named)]);
    let mut lib = kiln_script::Library::default();
    n.install(&mut lib, obj);
    let mut vm = kiln_script::Vm::default();
    let instance = vm.bind(&lib, 4, "test").unwrap();
    for (method, expected) in answers {
        assert_eq!(run_function(&lib, &mut vm, instance, &method, vec![]), expected, "{method}");
    }
    assert!(vm.errors.is_empty(), "{:?}", vm.errors);
}

#[test]
fn jumps_count_from_the_opcode_and_accept_a_non_boolean_condition() {
    let n = Names::default();
    let count = n.var("count");
    let code = vec![
        Op::Assign { dest: count, source: P::Integer(3) },
        Op::Nop {},
        Op::ISub { dest: count, left: count, right: P::Integer(1) },
        Op::JumpTrue { condition: count, offset: -2 },
        Op::JumpFalse { condition: n.string(""), offset: 2 },
        Op::Return { value: P::Integer(-1) },
        Op::Jump { offset: 2 },
        Op::Return { value: P::Integer(-2) },
        Op::Return { value: count },
    ];
    let body = n.function("Int", &[], &[("count", "Int")], code);
    let (vm, value) = program(n, body);
    assert_eq!(value, Value::Int(0));
    assert!(vm.errors.is_empty());
    // Every subtraction and taken backward jump must go through the no-op.
    assert_eq!(vm.opcodes[0], vm.opcodes[3]);
    assert!(vm.opcodes[0] > 1);

    let n = Names::default();
    let body = n.function("None", &[], &[], vec![Op::Jump { offset: 2 }, Op::Return { value: P::Integer(9) }]);
    let (vm, value) = program(n, body);
    assert_eq!(value, Value::None);
    assert!(vm.errors.is_empty());
}

#[test]
fn casts_convert_to_the_destinations_declared_type() {
    for (from, ty, expected) in [
        ("negative_float", "Int", Value::Int(-3)),
        ("signed_int", "Float", Value::Float(-23.0)),
        ("prefix", "Int", Value::Int(5)),
        ("decimal", "Float", Value::Float(12.5)),
        ("garbage", "Int", Value::Int(0)),
        ("garbage", "Float", Value::Float(0.0)),
        ("true", "String", Value::String("True".into())),
        ("false", "String", Value::String("False".into())),
        ("signed_int", "String", Value::String("-23".into())),
        ("none", "Bool", Value::Bool(false)),
        ("empty", "Bool", Value::Bool(false)),
        ("garbage", "Bool", Value::Bool(true)),
        ("float_zero", "Bool", Value::Bool(false)),
        ("tiny_float", "Bool", Value::Bool(false)),
        ("negative_float", "Bool", Value::Bool(true)),
        ("signed_int", "Bool", Value::Bool(true)),
        ("zero", "Bool", Value::Bool(false)),
        ("self", "Bool", Value::Bool(true)),
    ] {
        let n = Names::default();
        let source = match from {
            "negative_float" => P::Float(-3.75),
            "float_zero" => P::Float(-0.0),
            "tiny_float" => P::Float(f32::MIN_POSITIVE),
            "signed_int" => P::Integer(-23),
            "prefix" => n.string("5 little dwarves!"),
            "decimal" => n.string("12.5"),
            "garbage" => n.string("wood"),
            "true" => P::Bool(1),
            "false" => P::Bool(0),
            "empty" => n.string(""),
            "none" => P::None,
            "zero" => P::Integer(0),
            "self" => n.var("self"),
            _ => unreachable!(),
        };
        let dest = n.var("out");
        let body = n.function(ty, &[], &[("out", ty)], vec![Op::Cast { dest, source }, Op::Return { value: dest }]);
        let (_, value) = program(n, body);
        assert_eq!(value, expected, "{from} as {ty}");
    }
}

#[test]
fn array_storage_aliases_defaults_length_and_search_direction() {
    let n = Names::default();
    let array = n.var("a");
    let alias = n.var("b");
    let out = n.var("out");
    let i = P::Integer;
    let code = vec![
        Op::ArrayCreate { dest: array, length: i(4) },
        Op::Assign { dest: alias, source: array },
        Op::ArraySetElement { array: alias, index: i(0), value: i(8) },
        Op::ArraySetElement { array, index: i(2), value: i(8) },
        Op::ArrayGetElement { dest: out, array, index: i(0) },
        Op::ArrayGetElement { dest: n.var("default"), array, index: i(1) },
        Op::ArrayLength { dest: n.var("length"), array },
        Op::ArrayFindElement { array, dest: n.var("first"), element: i(8), start: i(1) },
        Op::ArrayRFindElement { array, dest: n.var("last"), element: i(8), start: i(-1) },
        Op::ArrayRFindElement { array, dest: n.var("before"), element: i(8), start: i(1) },
        Op::ArrayFindElement { array, dest: n.var("absent"), element: i(9), start: i(0) },
    ];
    // Inspect each independently computed value by returning an array of observations.
    let fields = ["out", "default", "length", "first", "last", "before", "absent"];
    let mut locals: Vec<_> = fields.iter().map(|&field| (field, "Int")).collect();
    locals.extend([("a", "Int[]"), ("b", "Int[]"), ("results", "Int[]")]);
    let mut code = code;
    let results = n.var("results");
    code.push(Op::ArrayCreate { dest: results, length: i(fields.len() as i32) });
    for (index, field) in fields.iter().enumerate() {
        code.push(Op::ArraySetElement { array: results, index: i(index as i32), value: n.var(field) });
    }
    code.push(Op::Cast { dest: n.var("text"), source: results });
    code.push(Op::Return { value: n.var("text") });
    locals.push(("text", "String"));
    let body = n.function("String", &[], &locals, code);
    let (vm, value) = program(n, body);
    assert_eq!(value, Value::String("[8, 0, 4, 2, 2, 0, -1]".into()));
    assert!(vm.errors.is_empty(), "{:?}", vm.errors);
}

#[test]
fn array_bounds_and_size_errors_allow_the_next_instruction_to_run() {
    let n = Names::default();
    let array = n.var("a");
    let dest = n.var("out");
    let i = P::Integer;
    let code = vec![
        Op::ArrayCreate { dest: array, length: i(0) },
        Op::ArrayCreate { dest: array, length: i(129) },
        Op::ArrayLength { dest, array },
        Op::ArrayCreate { dest: array, length: i(128) },
        Op::ArraySetElement { array, index: i(128), value: i(1) },
        Op::ArrayGetElement { dest, array, index: i(-1) },
        Op::ArraySetElement { array, index: i(127), value: i(12) },
        Op::ArrayGetElement { dest, array, index: i(127) },
        Op::Return { value: dest },
    ];
    let body = n.function("Int", &[], &[("a", "Int[]"), ("out", "Int")], code);
    let (vm, value) = program(n, body);
    assert_eq!(value, Value::Int(12));
    let kinds: Vec<_> = vm.errors.iter().map(|e| &e.kind).collect();
    assert_eq!(kinds, [&ErrorKind::ArraySize, &ErrorKind::ArraySize, &ErrorKind::ArrayBounds, &ErrorKind::ArrayBounds]);

    let n = Names::default();
    let dest = n.var("out");
    let body = n.function(
        "Int",
        &[],
        &[("a", "Int[]"), ("out", "Int")],
        vec![Op::ArrayLength { dest, array: n.var("a") }, Op::Return { value: dest }],
    );
    let (vm, value) = program(n, body);
    assert_eq!(value, Value::Int(0));
    assert!(vm.errors.is_empty());
}

use kiln_formats::pex::{
    flags, Arguments, DebugEvidence, FunctionKind, Instruction, Library, OperandRole, Pex, PropertyBody, StringId,
    Value,
};

// String table slots are fixed so the synthetic bytecode uses the same references as its metadata.
const STRINGS: &[&str] = &[
    "",
    "First",
    "Parent",
    "doc",
    "Busy",
    "Int",
    "member",
    "AutoNumber",
    "Number",
    "Run",
    "argument",
    "local",
    "Flag",
    "Second",
    "ForeignClass",
    "ForeignMethod",
    "ForeignProperty",
    "self",
    "text",
    "LOCAL",
];
const EMPTY: u16 = 0;
const FIRST: u16 = 1;
const PARENT: u16 = 2;
const DOC: u16 = 3;
const BUSY: u16 = 4;
const INT: u16 = 5;
const MEMBER: u16 = 6;
const AUTO_NUMBER: u16 = 7;
const NUMBER: u16 = 8;
const RUN: u16 = 9;
const ARG: u16 = 10;
const LOCAL: u16 = 11;
const FLAG: u16 = 12;
const SECOND: u16 = 13;
const CLASS: u16 = 14;
const METHOD: u16 = 15;
const PROP: u16 = 16;
const SELF: u16 = 17;
const TEXT: u16 = 18;
const UPPER_LOCAL: u16 = 19;
const USER_BITS: u32 = 1 << 31;

fn words(bytes: &mut Vec<u8>, values: &[u16]) {
    bytes.extend(values.iter().flat_map(|v| v.to_be_bytes()));
}

fn string(bytes: &mut Vec<u8>, value: &str) {
    words(bytes, &[value.len().try_into().unwrap()]);
    bytes.extend(value.as_bytes());
}

fn id(slot: u16) -> Vec<u8> {
    let mut bytes = vec![1];
    words(&mut bytes, &[slot]);
    bytes
}

fn integer(value: i32) -> Vec<u8> {
    let mut bytes = vec![3];
    bytes.extend(value.to_be_bytes());
    bytes
}

fn op(opcode: u8, operands: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = vec![opcode];
    bytes.extend(operands.iter().flatten());
    bytes
}

fn code() -> Vec<Vec<u8>> {
    let dest = || id(UPPER_LOCAL);
    let left = || id(ARG);
    let right = || id(MEMBER);
    let mut code = vec![vec![0]];
    for opcode in 1..=9 {
        code.push(op(opcode, &[dest(), left(), right()]));
    }
    for opcode in 10..=14 {
        code.push(op(opcode, &[dest(), left()]));
    }
    for opcode in 15..=19 {
        code.push(op(opcode, &[dest(), left(), right()]));
    }
    code.extend([
        op(20, &[integer(-20)]),
        op(21, &[left(), integer(2)]),
        op(22, &[left(), integer(-1)]),
        op(23, &[id(METHOD), id(SELF), dest(), integer(2), vec![0], left()]),
        op(24, &[id(METHOD), dest(), integer(0)]),
        op(25, &[id(CLASS), id(METHOD), dest(), integer(1), vec![2, 0, TEXT as u8]]),
        op(26, &[vec![4, 0xc0, 0x20, 0, 0]]), // -2.5
        op(27, &[dest(), left(), right()]),
        op(28, &[id(PROP), left(), dest()]),
        op(29, &[id(PROP), left(), vec![5, 0x87]]),
        op(30, &[dest(), integer(4)]),
        op(31, &[dest(), left()]),
        op(32, &[dest(), left(), integer(0)]),
        op(33, &[left(), integer(1), right()]),
        op(34, &[left(), dest(), right(), integer(0)]),
        op(35, &[left(), dest(), right(), integer(-1)]),
    ]);
    code
}

fn function(bytes: &mut Vec<u8>, flags: u8, code: &[Vec<u8>]) -> usize {
    words(bytes, &[INT, DOC]);
    bytes.extend(USER_BITS.to_be_bytes());
    bytes.push(flags);
    words(bytes, &[1, ARG, INT, 1, LOCAL, INT, code.len().try_into().unwrap()]);
    let start = bytes.len();
    bytes.extend(code.iter().flatten());
    start
}

fn object(bytes: &mut Vec<u8>, name: u16, body: &[u8]) -> usize {
    words(bytes, &[name]);
    bytes.extend((body.len() as u32 + 4).to_be_bytes());
    let start = bytes.len();
    bytes.extend(body);
    start
}

fn object_header() -> Vec<u8> {
    let mut bytes = Vec::new();
    words(&mut bytes, &[PARENT, DOC]);
    bytes.extend(USER_BITS.to_be_bytes());
    words(&mut bytes, &[BUSY]);
    bytes
}

struct Fixture {
    bytes: Vec<u8>,
    code_start: usize,
    first_size: u32,
}

fn fixture(code: &[Vec<u8>], debug: bool) -> Fixture {
    let mut bytes = vec![0xfa, 0x57, 0xc0, 0xde, 3, 2, 0, 1];
    bytes.extend(0x0102_0304_0506_0708u64.to_be_bytes());
    for s in ["First.psc", "author", "host"] {
        string(&mut bytes, s);
    }
    words(&mut bytes, &[STRINGS.len() as u16]);
    for s in STRINGS {
        string(&mut bytes, s);
    }
    bytes.push(u8::from(debug));
    if debug {
        bytes.extend(0x1234_5678_9abc_def0u64.to_be_bytes());
        words(&mut bytes, &[5]);
        // All three methods share a name. Their different lengths distinguish both state and object.
        for (obj, state, name, kind, len) in [
            (FIRST, BUSY, RUN, 0, code.len()),
            (FIRST, EMPTY, NUMBER, 1, 1),
            (FIRST, EMPTY, NUMBER, 2, 2),
            (FIRST, EMPTY, RUN, 0, 0),
            (SECOND, BUSY, RUN, 0, 3),
        ] {
            words(&mut bytes, &[obj, state, name]);
            bytes.push(kind);
            words(&mut bytes, &[len as u16]);
            for line in 0..len {
                words(&mut bytes, &[0x4100 + line as u16]);
            }
        }
    }
    words(&mut bytes, &[1, FLAG]);
    bytes.push(31);
    words(&mut bytes, &[2]); // objects
    let mut body = object_header();
    words(&mut body, &[1, MEMBER, INT]);
    body.extend(USER_BITS.to_be_bytes());
    body.extend(integer(-42));
    words(&mut body, &[2, AUTO_NUMBER, INT, DOC]);
    body.extend(USER_BITS.to_be_bytes());
    body.push(7);
    words(&mut body, &[MEMBER, NUMBER, INT, DOC]);
    body.extend(USER_BITS.to_be_bytes());
    body.push(3);
    function(&mut body, 0, &[op(26, &[integer(7)])]);
    function(&mut body, 0, &[vec![0], op(26, &[vec![0]])]);
    words(&mut body, &[2, EMPTY, 1, RUN]);
    function(&mut body, 3, &[]);
    words(&mut body, &[BUSY, 1, RUN]);
    let relative = function(&mut body, 0, code);
    let first_size = body.len() as u32 + 4;
    let code_start = object(&mut bytes, FIRST, &body) + relative;
    let mut other = object_header();
    words(&mut other, &[0, 0, 1, BUSY, 1, RUN]);
    function(&mut other, 0, &[vec![0], vec![0], op(26, &[vec![0]])]);
    object(&mut bytes, SECOND, &other);
    Fixture {
        bytes,
        code_start,
        first_size,
    }
}

#[test]
fn pex_reads_all_sections_objects_accessors_and_trailing_bytes() {
    let mut fixture = fixture(&code(), true);
    fixture.bytes.extend([0xde, 0xad]);
    let p = Pex::parse(&fixture.bytes).unwrap();
    assert_eq!((p.header.major, p.header.minor, p.header.game_id), (3, 2, 1));
    assert_eq!(p.header.compile_time, 0x0102_0304_0506_0708);
    assert_eq!(p.header.source, "First.psc");
    assert_eq!(p.header.user, "author");
    assert_eq!(p.header.machine, "host");
    assert_eq!(p.strings.len(), STRINGS.len());
    for (i, expected) in STRINGS.iter().enumerate() {
        assert_eq!(p.string(StringId(i as u16)).unwrap(), *expected);
    }
    assert!(p.string(StringId(u16::MAX)).is_err());
    let debug = p.debug.as_ref().unwrap();
    assert_eq!(debug.modified, 0x1234_5678_9abc_def0);
    assert_eq!(debug.functions.len(), 5);
    let getter = &debug.functions[1];
    assert_eq!(
        (getter.object, getter.state, getter.name),
        (StringId(FIRST), StringId(EMPTY), StringId(NUMBER))
    );
    assert_eq!(getter.kind, FunctionKind::Getter);
    assert_eq!(getter.lines, [0x4100]);
    assert_eq!(debug.functions[2].kind, FunctionKind::Setter);
    assert_eq!(debug.functions[2].lines, [0x4100, 0x4101]);
    assert_eq!(debug.functions[4].kind, FunctionKind::Method);
    assert_eq!(p.user_flags.len(), 1);
    assert_eq!((p.user_flags[0].name, p.user_flags[0].bit), (StringId(FLAG), 31));
    assert_eq!(p.objects.len(), 2);
    assert_eq!(p.objects[1].name, StringId(SECOND));
    assert_eq!(p.trailing, [0xde, 0xad]);
    let obj = &p.objects[0];
    assert_eq!(obj.size, fixture.first_size);
    assert_eq!(
        (obj.name, obj.parent, obj.doc, obj.auto_state),
        (StringId(FIRST), StringId(PARENT), StringId(DOC), StringId(BUSY))
    );
    assert_eq!(obj.user_flags, USER_BITS);
    let var = &obj.variables[0];
    assert_eq!(
        (var.name, var.ty, var.user_flags, var.default),
        (StringId(MEMBER), StringId(INT), USER_BITS, Value::Integer(-42))
    );
    let prop = &obj.properties[0];
    assert_eq!(
        (prop.name, prop.ty, prop.doc, prop.user_flags),
        (StringId(AUTO_NUMBER), StringId(INT), StringId(DOC), USER_BITS)
    );
    assert_eq!(prop.flags, flags::READABLE | flags::WRITABLE | flags::AUTO);
    assert!(matches!(
        prop.body,
        PropertyBody::Auto {
            backing: StringId(MEMBER)
        }
    ));
    let PropertyBody::Accessors {
        get: Some(get),
        set: Some(set),
    } = &obj.properties[1].body
    else {
        panic!("expected both property accessors")
    };
    assert_eq!((get.instructions.len(), set.instructions.len()), (1, 2));
    assert_eq!(obj.states[0].functions[0].body.flags, flags::GLOBAL | flags::NATIVE);
    let state = &obj.states[1];
    assert_eq!((state.name, state.functions[0].name), (StringId(BUSY), StringId(RUN)));
    let f = &state.functions[0].body;
    assert_eq!(
        (f.return_type, f.doc, f.user_flags, f.flags),
        (StringId(INT), StringId(DOC), USER_BITS, 0)
    );
    assert_eq!((f.params[0].name, f.params[0].ty), (StringId(ARG), StringId(INT)));
    assert_eq!((f.locals[0].name, f.locals[0].ty), (StringId(LOCAL), StringId(INT)));
}

#[test]
fn pex_checks_skyrim_header_and_accepts_omitted_debug_info() {
    let fixture = fixture(&[], false);
    let p = Pex::parse(&fixture.bytes).unwrap();
    assert_eq!(p.header.magic, 0xfa57_c0de);
    assert!(p.debug.is_none());
    assert!(p.trailing.is_empty());
    for byte in [0, 4, 5, 7] {
        let mut bad = fixture.bytes.clone();
        bad[byte] ^= 0xff;
        assert!(
            Pex::parse(&bad).is_err(),
            "accepted invalid header field at byte {byte}"
        );
    }
}

#[test]
fn pex_rejects_truncation_at_every_required_byte() {
    let fixture = fixture(&code(), true);
    for end in 0..fixture.bytes.len() {
        assert!(
            Pex::parse(&fixture.bytes[..end]).is_err(),
            "accepted truncated file at {end}"
        );
    }
}

#[test]
fn pex_checks_declared_object_size_even_when_another_object_follows() {
    let fixture = fixture(&code(), false);
    // The second object begins immediately after the last instruction of the first.
    let second = fixture.code_start + code().iter().map(Vec::len).sum::<usize>();
    let size_at = second - fixture.first_size as usize;
    assert_eq!(fixture.bytes[size_at..size_at + 4], fixture.first_size.to_be_bytes());
    for size in [3, fixture.first_size - 1, fixture.first_size + 6, u32::MAX] {
        let mut bytes = fixture.bytes.clone();
        bytes[size_at..size_at + 4].copy_from_slice(&size.to_be_bytes());
        assert!(Pex::parse(&bytes).is_err(), "accepted incorrect object size {size}");
    }
}

#[test]
fn pex_checks_call_count_type_and_size_before_allocating_arguments() {
    for count in [integer(-1), integer(i32::MAX), vec![0], id(ARG)] {
        let fixture = fixture(&[op(24, &[id(METHOD), id(LOCAL), count])], false);
        assert!(Pex::parse(&fixture.bytes).is_err());
    }
}

#[test]
fn pex_keeps_typed_call_branch_assignment_and_property_operands() {
    let p = Pex::parse(&fixture(&code(), false).bytes).unwrap();
    let ops = &p.objects[0].states[1].functions[0].body.instructions;
    assert_eq!(ops.len(), 36);
    let ident = |i| Value::Identifier(StringId(i));
    let Instruction::Assign { dest, source } = ops[13] else {
        panic!("expected assign")
    };
    assert_eq!((dest, source), (ident(UPPER_LOCAL), ident(ARG)));
    assert!(matches!(ops[20], Instruction::Jump { offset: -20 }));
    let Instruction::CallMethod {
        method,
        receiver,
        dest,
        args,
    } = &ops[23]
    else {
        panic!("expected callmethod")
    };
    assert_eq!(
        (*method, *receiver, *dest),
        (StringId(METHOD), ident(SELF), ident(UPPER_LOCAL))
    );
    assert_eq!(args.count, 2);
    assert_eq!(args.values, [Value::None, ident(ARG)]);
    let Instruction::CallParent { method, dest, args } = &ops[24] else {
        panic!("expected callparent")
    };
    assert_eq!((*method, *dest), (StringId(METHOD), ident(UPPER_LOCAL)));
    assert_eq!(args.count, 0);
    assert!(args.values.is_empty());
    let Instruction::CallStatic {
        class,
        method,
        dest,
        args,
    } = &ops[25]
    else {
        panic!("expected callstatic")
    };
    assert_eq!(
        (*class, *method, *dest),
        (StringId(CLASS), StringId(METHOD), ident(UPPER_LOCAL))
    );
    assert_eq!(args.count, 1);
    assert_eq!(args.values, [Value::String(StringId(TEXT))]);
    let Instruction::PropGet {
        property,
        receiver,
        dest,
    } = ops[28]
    else {
        panic!("expected propget")
    };
    assert_eq!(
        (property, receiver, dest),
        (StringId(PROP), ident(ARG), ident(UPPER_LOCAL))
    );
    let Instruction::PropSet {
        property,
        receiver,
        value,
    } = ops[29]
    else {
        panic!("expected propset")
    };
    assert_eq!(
        (property, receiver, value),
        (StringId(PROP), ident(ARG), Value::Bool(0x87))
    );
}

#[test]
fn pex_preserves_length_prefixed_string_bytes_and_embedded_nul() {
    let mut fixture = fixture(&[], false);
    let offset = fixture.bytes.windows(4).position(|s| s == b"text").unwrap();
    fixture.bytes[offset..offset + 4].copy_from_slice(&[0, 0x80, 0xaf, 0xff]);
    let p = Pex::parse(&fixture.bytes).unwrap();
    assert_eq!(p.string(StringId(TEXT)).unwrap(), "\0\u{80}\u{af}\u{ff}");
}

#[test]
fn pex_visits_each_opcode_in_disk_order_with_typed_roles() {
    use OperandRole::{ArgumentCount as C, JumpOffset as J, Symbol as S, Variable as V};
    let code = code();
    let p = Pex::parse(&fixture(&code, false).bytes).unwrap();
    let ops = &p.objects[0].states[1].functions[0].body.instructions;
    let names = "nop iadd fadd isub fsub imul fmul idiv fdiv imod not ineg fneg assign cast cmp_eq cmp_lt cmp_lte cmp_gt cmp_gte jmp jmpt jmpf callmethod callparent callstatic return strcat propget propset array_create array_length array_getelement array_setelement array_findelement array_rfindelement";
    assert_eq!(
        ops.iter().map(Instruction::mnemonic).collect::<Vec<_>>().join(" "),
        names
    );
    for (index, inst) in ops.iter().enumerate() {
        let mut wire = vec![inst.opcode()];
        let mut roles = Vec::new();
        inst.visit_operands(|role, v| {
            roles.push(role);
            match v {
                Value::None => wire.push(0),
                Value::Identifier(i) => wire.extend(id(i.0)),
                Value::String(i) => {
                    wire.push(2);
                    words(&mut wire, &[i.0]);
                }
                Value::Integer(i) => wire.extend(integer(i)),
                Value::Float(f) => {
                    wire.push(4);
                    wire.extend(f.to_be_bytes());
                }
                Value::Bool(b) => wire.extend([5, b]),
            }
        });
        let expected: &[OperandRole] = match index {
            0 => &[],
            1..=9 | 15..=19 | 27 | 32 | 33 => &[V, V, V],
            10..=14 | 30 | 31 => &[V, V],
            20 => &[J],
            21 | 22 => &[V, J],
            23 => &[S, V, V, C, V, V],
            24 => &[S, V, C],
            25 => &[S, S, V, C, V],
            26 => &[V],
            28 | 29 => &[S, V, V],
            34 | 35 => &[V, V, V, V],
            _ => unreachable!(),
        };
        assert_eq!(roles, expected, "{}", inst.mnemonic());
        assert_eq!(wire, code[index], "{}", inst.mnemonic());
    }
    for i in [34, 35] {
        let (Instruction::ArrayFindElement {
            array,
            dest,
            element,
            start,
        }
        | Instruction::ArrayRFindElement {
            array,
            dest,
            element,
            start,
        }) = ops[i]
        else {
            panic!("expected an array search")
        };
        assert_eq!(array, Value::Identifier(StringId(ARG)));
        assert_eq!(dest, Value::Identifier(StringId(UPPER_LOCAL)));
        assert_eq!(element, Value::Identifier(StringId(MEMBER)));
        assert_eq!(start, Value::Integer(if i == 34 { 0 } else { -1 }));
    }
}

#[test]
fn pex_reports_offending_opcode_or_tag_at_its_absolute_file_offset() {
    for (bad, relative, kind) in [(vec![0xef], 0, "opcode"), (vec![26, 0xef], 1, "value")] {
        let fixture = fixture(&[vec![0], bad], false);
        let byte = fixture.code_start + 1 + relative;
        let message = Pex::parse(&fixture.bytes).unwrap_err().to_string();
        assert!(message.contains("Run"), "{message}");
        assert!(message.contains("instruction 1"), "{message}");
        assert!(message.contains(&format!("byte {byte}")), "{message}");
        assert!(message.to_lowercase().contains(kind), "{message}");
    }
}

fn valid() -> Pex {
    Pex::parse(&fixture(&code(), true).bytes).unwrap()
}

fn main_function(p: &mut Pex) -> &mut kiln_formats::pex::Function {
    &mut p.objects[0].states[1].functions[0].body
}

#[test]
fn pex_validates_variable_operands_in_scope_and_exempts_symbolic_lookups() {
    let mut p = valid();
    // Class, method and property symbols are deliberately absent from every local declaration.
    // The bytecode also refers to self, an object variable, a parameter, and a local in different case.
    p.validate().unwrap();
    let mut property = valid();
    main_function(&mut property).instructions[26] = Instruction::Return {
        value: Value::Identifier(StringId(AUTO_NUMBER)),
    };
    property.validate().unwrap();
    let mut global = valid();
    main_function(&mut global).flags = flags::GLOBAL;
    assert!(global.validate().is_err(), "a global call frame has no self receiver");
    let unknown = Value::Identifier(StringId(TEXT));
    for (index, change) in [
        (13, 0), // Assignment destination
        (23, 1), // Method receiver
        (23, 2), // Method argument
        (23, 3), // Call result
        (29, 4), // Property value
    ] {
        let mut bad = valid();
        let op = &mut main_function(&mut bad).instructions[index];
        let slot = match (change, op) {
            (0, Instruction::Assign { dest, .. }) => dest,
            (1, Instruction::CallMethod { receiver, .. }) => receiver,
            (2, Instruction::CallMethod { args, .. }) => &mut args.values[1],
            (3, Instruction::CallMethod { dest, .. }) => dest,
            (4, Instruction::PropSet { value, .. }) => value,
            _ => unreachable!(),
        };
        *slot = unknown;
        assert!(
            bad.validate().is_err(),
            "accepted unknown identifier at {index}, operand {change}"
        );
    }
    // A member on the first object is unavailable on the second object in the same file.
    p.objects[1].states[0].functions[0].body.instructions[0] = Instruction::Return {
        value: Value::Identifier(StringId(MEMBER)),
    };
    assert!(p.validate().is_err());
    p.validate_with(|object, name| object.name == StringId(SECOND) && name.eq_ignore_ascii_case("member"))
        .unwrap();
    assert!(p
        .validate_with(|object, name| object.name == StringId(FIRST) && name.eq_ignore_ascii_case("member"))
        .is_err());
    assert!(p
        .validate_with(|_, name| name.eq_ignore_ascii_case("some_other_member"))
        .is_err());
}

#[test]
fn pex_validates_table_indices_in_metadata_symbols_values_and_debug_rows() {
    let bad = StringId(u16::MAX);
    for i in 0..13 {
        let mut p = valid();
        match i {
            0 => p.user_flags[0].name = bad,
            1 => p.objects[0].parent = bad,
            2 => p.objects[0].doc = bad,
            3 => p.objects[0].auto_state = bad,
            4 => p.objects[0].variables[0].ty = bad,
            5 => p.objects[0].variables[0].default = Value::String(bad),
            6 => p.objects[0].properties[0].body = PropertyBody::Auto { backing: bad },
            7 => p.objects[0].states[0].name = bad,
            8 => main_function(&mut p).return_type = bad,
            9 => main_function(&mut p).params[0].ty = bad,
            10 => main_function(&mut p).locals[0].name = bad,
            11 => {
                let Instruction::CallStatic { class, .. } = &mut main_function(&mut p).instructions[25] else {
                    unreachable!()
                };
                *class = bad;
            }
            12 => p.debug.as_mut().unwrap().functions[0].object = bad,
            _ => unreachable!(),
        }
        assert!(p.validate().is_err(), "accepted invalid string index in case {i}");
    }
}

#[test]
fn pex_validates_signed_instruction_relative_jump_targets() {
    let mut exit = valid();
    main_function(&mut exit).instructions[20] = Instruction::Jump { offset: 16 };
    exit.validate().unwrap(); // Index 20 + 16 reaches the implicit exit after the 36th instruction.
    for (index, offset) in [(20, -21), (21, i32::MAX), (22, i32::MIN), (20, 17)] {
        let mut p = valid();
        match &mut main_function(&mut p).instructions[index] {
            Instruction::Jump { offset: value }
            | Instruction::JumpTrue { offset: value, .. }
            | Instruction::JumpFalse { offset: value, .. } => *value = offset,
            _ => unreachable!(),
        }
        assert!(p.validate().is_err(), "accepted {index} + {offset}");
    }
}

#[test]
fn pex_checks_declared_arity_against_operands_of_all_call_kinds() {
    for index in 23..=25 {
        let mut p = valid();
        match &mut main_function(&mut p).instructions[index] {
            Instruction::CallMethod { args, .. }
            | Instruction::CallParent { args, .. }
            | Instruction::CallStatic { args, .. } => args.count += 1,
            _ => unreachable!(),
        }
        assert!(
            p.validate().is_err(),
            "accepted mismatched call count in opcode {index}"
        );
    }
}

#[test]
fn pex_recognizes_compiler_state_storage_only_in_its_generated_accesses() {
    let mut p = Pex::parse(&fixture(&[], false).bytes).unwrap();
    let first = p.strings.len() as u16;
    p.strings.extend(
        [
            "::State",
            "GetState",
            "GotoState",
            "::NoneVar",
            "OnEndState",
            "OnBeginState",
        ]
        .map(str::to_owned),
    );
    let storage = Value::Identifier(StringId(first));
    let get = StringId(first + 1);
    let set = StringId(first + 2);
    let state = &mut p.objects[0].states[0].functions[0];
    state.name = get;
    state.body.flags = 0;
    state.body.instructions = vec![Instruction::Return { value: storage }];
    p.validate().unwrap();
    p.objects[0].states[0].functions[0].name = set;
    assert!(p.validate().is_err(), "GotoState reading storage as its return value");
    p.objects[0].states[0].functions[0].body.instructions = vec![Instruction::Assign {
        dest: storage,
        source: Value::Identifier(StringId(ARG)),
    }];
    assert!(p.validate().is_err(), "GotoState containing only an assignment");
    let body = &mut p.objects[0].states[0].functions[0].body;
    let discard = StringId(first + 3);
    body.locals[0].name = discard;
    let event = |method| Instruction::CallMethod {
        method: StringId(method),
        receiver: Value::Identifier(StringId(SELF)),
        dest: Value::Identifier(discard),
        args: Arguments {
            count: 0,
            values: Vec::new(),
        },
    };
    body.instructions.insert(0, event(first + 4));
    body.instructions.push(event(first + 5));
    p.validate().unwrap();
    p.objects[0].states[0].functions[0].name = StringId(RUN);
    assert!(p.validate().is_err(), "arbitrary method writing storage");
    p.objects[0].states[0].functions[0].name = set;
    p.objects[0].states[0].name = StringId(DOC);
    assert!(p.validate().is_err(), "non-default state writing compiler storage");
}

#[test]
fn pex_matches_debug_row_lengths_by_object_state_function_and_accessor_kind() {
    for (i, (entry, count)) in [
        (0, Some(0)),
        (0, Some(3)),
        (1, Some(2)),
        (2, Some(1)),
        (2, None),
        (4, Some(3)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = valid();
        let rows = &mut p.debug.as_mut().unwrap().functions;
        match i {
            0 => rows[0].state = StringId(EMPTY), // Same object and method name, another state.
            1 => rows[0].object = StringId(SECOND), // Same state and method name, another object.
            2 => rows[1].kind = FunctionKind::Setter,
            3 => rows[2].kind = FunctionKind::Getter,
            4 => rows[2].name = StringId(AUTO_NUMBER),
            5 => rows[4].lines.push(0x4103),
            _ => unreachable!(),
        }
        let rows = p.validate().expect("debug line mappings do not prevent execution");
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].entry, rows[0].instructions), (entry, count));
        if i == 0 {
            assert!(
                matches!(&rows[0].evidence, DebugEvidence::NamedStateCandidates(states) if states == &[StringId(BUSY)])
            );
            assert_eq!(p.debug.as_ref().unwrap().functions[entry].state, StringId(EMPTY));
        } else {
            assert!(matches!(rows[0].evidence, DebugEvidence::Unexplained));
        }
    }
}

#[test]
fn pex_rejects_user_flag_bits_beyond_the_mask() {
    let mut p = valid();
    p.user_flags[0].bit = 32;
    assert!(p.validate().is_err());
}

#[test]
fn pex_refuses_literal_storage_receivers_and_array_handles() {
    // Replace a three-byte identifier with a three-byte string literal on the wire.
    // These fixtures all start with zero or more consecutive identifier operands.
    for opcode in 1..36 {
        let slots: &[usize] = match opcode {
            1..=19 | 27 | 30 | 33 => &[0],
            23 | 28 => &[1, 2],
            24 | 29 => &[1],
            25 => &[2],
            31 | 32 | 34 | 35 => &[0, 1],
            _ => &[],
        };
        for &slot in slots {
            let mut ops = code();
            let tag = &mut ops[opcode][1 + 3 * slot];
            assert_eq!(*tag, 1);
            *tag = 2;
            let file = Pex::parse(&fixture(&ops, false).bytes).unwrap();
            assert!(
                file.validate().unwrap_err().to_string().contains("literal string"),
                "opcode {opcode} slot {slot}"
            );
        }
    }
}

#[test]
fn pex_library_checks_winner_names_cycles_and_file_local_symbols() {
    let mut library = Library::new();
    assert!(library.insert("absent", valid()).is_err());
    let mut child = valid();
    child.objects[1].parent = StringId(FIRST);
    child.objects[1].states[0].functions[0].body.instructions = vec![Instruction::Return {
        value: Value::Identifier(StringId(MEMBER)),
    }];
    library.insert("SECOND", child).unwrap();
    assert!(
        library.validate("second").is_err(),
        "inherited member requires a loaded parent"
    );
    library.insert("first", valid()).unwrap();
    library.validate("SECOND").unwrap();
    assert_eq!(library.member_type("SecOnD", "mEMber"), Some("Int"));
    assert_eq!(
        library
            .hierarchy("second")
            .map(|(p, o)| p.string(o.name).unwrap())
            .collect::<Vec<_>>(),
        ["Second", "First"]
    );
    assert!(library.insert("FIRST", valid()).is_err());
    let mut cycle = valid();
    cycle.strings[FIRST as usize] = "Parent".to_owned();
    cycle.objects[0].parent = StringId(SECOND);
    assert!(library.insert("parent", cycle).is_err());
    assert!(library.get("parent").is_none());
    let (file, object) = library.get("First").unwrap();
    let global = &object.states[0].functions[0].body;
    assert!(global.is_global() && global.is_native());
    let ordinary = &object.states[1].functions[0].body;
    assert!(!ordinary.is_global() && !ordinary.is_native());
    assert_eq!(file.string(object.name).unwrap(), "First");
}

#[test]
fn pex_static_fragment_trace_excludes_other_fragments_on_same_script() {
    let mut file = valid();
    let mut state = file.objects[0].states.remove(1);
    state.name = StringId(EMPTY);
    let mut fragment = state.functions.pop().unwrap();
    fragment.body.instructions = vec![Instruction::CallMethod {
        method: StringId(METHOD),
        receiver: Value::Identifier(StringId(SELF)),
        dest: Value::Identifier(StringId(LOCAL)),
        args: Arguments {
            count: 0,
            values: vec![],
        },
    }];
    let mut native = file.objects[0].states[0].functions.pop().unwrap();
    native.name = StringId(METHOD);
    native.body.flags = flags::NATIVE;
    let mut other = file.objects[1].states[0].functions.pop().unwrap();
    other.name = StringId(SECOND);
    state.functions = vec![fragment, native, other];
    file.objects[0].states = vec![state];
    let mut library = Library::new();
    library.insert("first", file).unwrap();
    let mut survey = kiln_formats::pex::survey::Survey::new(&library);
    let natives = survey.fragment_natives("FIRST", "run").unwrap();
    assert_eq!(natives.into_iter().collect::<Vec<_>>(), ["First.ForeignMethod"]);
    assert!(survey.fragment_natives("first", "SECOND").unwrap().is_empty());
    assert!(survey.fragment_natives("first", "missing").is_err());
}

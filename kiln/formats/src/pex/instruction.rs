use super::{
    read::{Reader, Result},
    Error, StringId, Value,
};

#[derive(Debug, PartialEq)]
pub struct Arguments {
    /// The integer operand preceding the variable-length list.
    pub count: i32,
    pub values: Vec<Value>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperandRole {
    /// In these positions an identifier reads or writes a variable.
    Variable,
    /// A method, class, or property name supplied to the VM's lookup.
    Symbol,
    JumpOffset,
    ArgumentCount,
}

trait Operand {
    fn read(r: &mut Reader<'_>) -> Result<Self>
    where
        Self: Sized;
    fn visit(&self, f: &mut impl FnMut(OperandRole, Value));
}
impl Operand for Value {
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        r.value()
    }
    fn visit(&self, f: &mut impl FnMut(OperandRole, Value)) {
        f(OperandRole::Variable, *self);
    }
}
impl Operand for StringId {
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        r.symbol()
    }
    fn visit(&self, f: &mut impl FnMut(OperandRole, Value)) {
        f(OperandRole::Symbol, Value::Identifier(*self));
    }
}
impl Operand for i32 {
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        r.integer()
    }
    fn visit(&self, f: &mut impl FnMut(OperandRole, Value)) {
        f(OperandRole::JumpOffset, Value::Integer(*self));
    }
}
impl Operand for Arguments {
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        r.arguments()
    }
    fn visit(&self, f: &mut impl FnMut(OperandRole, Value)) {
        f(OperandRole::ArgumentCount, Value::Integer(self.count));
        for value in &self.values {
            value.visit(f);
        }
    }
}

// Keep opcode numbers, wire order and operand roles together. In particular, array
// search writes its second operand and a property read writes its third.
macro_rules! check_slot {
    ($value:ident, dest) => { check_identifier($value, "destination")? };
    ($value:ident, receiver) => { check_identifier($value, "receiver")? };
    ($value:ident, array) => { check_identifier($value, "array")? };
    ($value:ident, $other:ident) => { let _ = $value; };
}

fn check_identifier(value: &Value, slot: &str) -> Result<()> {
    if matches!(value, Value::Identifier(_)) {
        Ok(())
    } else {
        Err(Error(format!("literal {} in {slot} slot", value.kind())))
    }
}

macro_rules! instructions {
    ($( $code:literal $mnemonic:ident $variant:ident { $( $field:ident : $ty:ty ),* } );* $(;)?) => {
        #[derive(Debug, PartialEq)]
        pub enum Instruction {
            $( $variant { $( $field: $ty ),* } ),*
        }
        impl Instruction {
            pub(super) fn read(r: &mut Reader<'_>) -> Result<Self> {
                let at = r.at();
                Ok(match r.byte()? {
                    $( $code => Self::$variant { $( $field: <$ty as Operand>::read(r)? ),* } ),*,
                    op => return Err(Error(format!("unknown opcode {op} at byte {at}"))),
                })
            }
            pub const MNEMONICS: &'static [&'static str] = &[$(stringify!($mnemonic)),*];

            pub fn opcode(&self) -> u8 {
                match self { $( Self::$variant { .. } => $code ),* }
            }

            pub fn mnemonic(&self) -> &'static str {
                Self::MNEMONICS[usize::from(self.opcode())]
            }

            pub(super) fn check_slots(&self) -> Result<()> {
                match self {
                    $( Self::$variant { $( $field ),* } => { $( check_slot!($field, $field); )* } ),*
                }
                Ok(())
            }

            /// All tagged values in wire order, including the count on a call.
            pub fn visit_operands(&self, mut visit: impl FnMut(OperandRole, Value)) {
                match self {
                    $( Self::$variant { $( $field ),* } => { $( $field.visit(&mut visit); )* } ),*
                }
            }
        }
    }
}
instructions! {
    0 nop Nop {};
    1 iadd IAdd { dest: Value, left: Value, right: Value };
    2 fadd FAdd { dest: Value, left: Value, right: Value };
    3 isub ISub { dest: Value, left: Value, right: Value };
    4 fsub FSub { dest: Value, left: Value, right: Value };
    5 imul IMul { dest: Value, left: Value, right: Value };
    6 fmul FMul { dest: Value, left: Value, right: Value };
    7 idiv IDiv { dest: Value, left: Value, right: Value };
    8 fdiv FDiv { dest: Value, left: Value, right: Value };
    9 imod IMod { dest: Value, left: Value, right: Value };
    10 not Not { dest: Value, source: Value };
    11 ineg INeg { dest: Value, source: Value };
    12 fneg FNeg { dest: Value, source: Value };
    13 assign Assign { dest: Value, source: Value };
    14 cast Cast { dest: Value, source: Value };
    15 cmp_eq CmpEq { dest: Value, left: Value, right: Value };
    16 cmp_lt CmpLt { dest: Value, left: Value, right: Value };
    17 cmp_lte CmpLte { dest: Value, left: Value, right: Value };
    18 cmp_gt CmpGt { dest: Value, left: Value, right: Value };
    19 cmp_gte CmpGte { dest: Value, left: Value, right: Value };
    20 jmp Jump { offset: i32 };
    21 jmpt JumpTrue { condition: Value, offset: i32 };
    22 jmpf JumpFalse { condition: Value, offset: i32 };
    23 callmethod CallMethod { method: StringId, receiver: Value, dest: Value, args: Arguments };
    24 callparent CallParent { method: StringId, dest: Value, args: Arguments };
    25 callstatic CallStatic { class: StringId, method: StringId, dest: Value, args: Arguments };
    26 return Return { value: Value };
    27 strcat StrCat { dest: Value, left: Value, right: Value };
    28 propget PropGet { property: StringId, receiver: Value, dest: Value };
    29 propset PropSet { property: StringId, receiver: Value, value: Value };
    30 array_create ArrayCreate { dest: Value, length: Value };
    31 array_length ArrayLength { dest: Value, array: Value };
    32 array_getelement ArrayGetElement { dest: Value, array: Value, index: Value };
    33 array_setelement ArraySetElement { array: Value, index: Value, value: Value };
    34 array_findelement ArrayFindElement { array: Value, dest: Value, element: Value, start: Value };
    35 array_rfindelement ArrayRFindElement { array: Value, dest: Value, element: Value, start: Value };
}

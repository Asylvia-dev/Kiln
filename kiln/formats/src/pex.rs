//! Skyrim 3.2 compiled Papyrus scripts (big-endian PEX).
//! Wire layout: <https://github.com/Orvid/Champollion/tree/main/Pex>.
//! Length-prefixed strings use a reversible byte-to-char mapping, including embedded NULs.

/// An index into the enclosing file's string table. Different files have independent tables.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct StringId(pub u16);

#[derive(Debug)]
pub struct Pex {
    pub header: Header,
    pub strings: Vec<String>,
    pub debug: Option<DebugInfo>,
    pub user_flags: Vec<UserFlag>,
    pub objects: Vec<Object>,
    /// Bytes following the last declared object.
    pub trailing: Vec<u8>,
}

#[derive(Debug)]
pub struct Header {
    pub magic: u32,
    pub major: u8,
    pub minor: u8,
    pub game_id: u16,
    pub compile_time: u64,
    pub source: String,
    pub user: String,
    pub machine: String,
}

#[derive(Debug)]
pub struct DebugInfo {
    pub presence_byte: u8,
    pub modified: u64,
    pub functions: Vec<DebugFunction>,
}

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub enum FunctionKind {
    Method,
    Getter,
    Setter,
    Unknown(u8),
}

#[derive(Debug)]
pub struct DebugFunction {
    pub object: StringId,
    pub state: StringId,
    pub name: StringId,
    pub kind: FunctionKind,
    pub lines: Vec<u16>,
}

/// The file supplies the names for the bits of each 32-bit user flag mask.
#[derive(Debug)]
pub struct UserFlag {
    pub name: StringId,
    pub bit: u8,
}

/// VM-defined function and property flags. The raw masks also retain other bits.
pub mod flags {
    pub const GLOBAL: u8 = 0x01;
    pub const NATIVE: u8 = 0x02;

    pub const READABLE: u8 = 0x01;
    pub const WRITABLE: u8 = 0x02;
    pub const AUTO: u8 = 0x04;
}

#[derive(Debug)]
pub struct Object {
    pub name: StringId,
    pub size: u32,
    pub parent: StringId,
    pub doc: StringId,
    pub user_flags: u32,
    pub auto_state: StringId,
    pub variables: Vec<Variable>,
    pub properties: Vec<Property>,
    pub states: Vec<State>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    None,
    Identifier(StringId),
    String(StringId),
    Integer(i32),
    Float(f32),
    /// Zero is false. Retain the byte written by the compiler.
    Bool(u8),
}

impl Value {
    pub fn kind(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Identifier(_) => "identifier",
            Self::String(_) => "string",
            Self::Integer(_) => "integer",
            Self::Float(_) => "float",
            Self::Bool(_) => "bool",
        }
    }
}

#[derive(Debug)]
pub struct Variable {
    pub name: StringId,
    pub ty: StringId,
    pub user_flags: u32,
    pub default: Value,
}

#[derive(Debug)]
pub struct Property {
    pub name: StringId,
    pub ty: StringId,
    pub doc: StringId,
    pub user_flags: u32,
    pub flags: u8,
    pub body: PropertyBody,
}

#[derive(Debug)]
pub enum PropertyBody {
    Auto {
        backing: StringId,
    },
    Accessors {
        get: Option<Function>,
        set: Option<Function>,
    },
}

#[derive(Debug)]
pub struct State {
    pub name: StringId,
    pub functions: Vec<NamedFunction>,
}

#[derive(Debug)]
pub struct NamedFunction {
    pub name: StringId,
    pub body: Function,
}

#[derive(Debug)]
pub struct Function {
    pub return_type: StringId,
    pub doc: StringId,
    pub user_flags: u32,
    pub flags: u8,
    pub params: Vec<Declaration>,
    pub locals: Vec<Declaration>,
    pub instructions: Vec<Instruction>,
}

impl Function {
    pub fn is_native(&self) -> bool {
        self.flags & flags::NATIVE != 0
    }

    pub fn is_global(&self) -> bool {
        self.flags & flags::GLOBAL != 0
    }
}

#[derive(Debug)]
pub struct Declaration {
    pub name: StringId,
    pub ty: StringId,
}

#[derive(Debug, Clone, Copy)]
pub struct FunctionKey {
    pub state: Option<StringId>,
    pub name: StringId,
    pub kind: FunctionKind,
}

impl Object {
    /// Accessors and state methods in file order, with the identity used in debug tables.
    pub fn functions(&self) -> impl Iterator<Item = (FunctionKey, &Function)> {
        let accessors = self.properties.iter().flat_map(|p| {
            let bodies = match &p.body {
                PropertyBody::Auto { .. } => [None, None],
                PropertyBody::Accessors { get, set } => [get.as_ref(), set.as_ref()],
            };
            [FunctionKind::Getter, FunctionKind::Setter]
                .into_iter()
                .zip(bodies)
                .filter_map(move |(kind, body)| {
                    Some((
                        FunctionKey {
                            state: None,
                            name: p.name,
                            kind,
                        },
                        body?,
                    ))
                })
        });
        let methods = self.states.iter().flat_map(|s| {
            s.functions.iter().map(move |f| {
                (
                    FunctionKey {
                        state: Some(s.name),
                        name: f.name,
                        kind: FunctionKind::Method,
                    },
                    &f.body,
                )
            })
        });
        accessors.chain(methods)
    }
}

mod instruction;
pub use instruction::{Arguments, Instruction, OperandRole};
mod read;
pub use read::Error;
mod validate;
pub use validate::{DebugEvidence, DebugMismatch};
mod library;
pub use library::Library;
pub mod survey;

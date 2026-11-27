use super::*;
use crate::bin::{Cur, Eof};
use std::fmt;

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for Error {}
impl From<Eof> for Error {
    fn from(e: Eof) -> Self {
        Self(e.to_string())
    }
}
pub(super) type Result<T> = std::result::Result<T, Error>;

pub(super) struct Reader<'a> {
    cursor: Cur<'a>,
    strings: Vec<String>,
}

impl Pex {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader {
            cursor: Cur::new(bytes),
            strings: Vec::new(),
        };
        let magic = r.u32()?;
        let major = r.byte()?;
        let minor = r.byte()?;
        let game_id = r.word()?;
        if (magic, major, minor, game_id) != (0xfa57c0de, 3, 2, 1) {
            return Err(Error(format!(
                "expected Skyrim PEX 3.2, got {magic:#010x} {major}.{minor} game {game_id}"
            )));
        }
        let header = Header {
            magic,
            major,
            minor,
            game_id,
            compile_time: r.time()?,
            source: r.text()?,
            user: r.text()?,
            machine: r.text()?,
        };
        r.strings = r.list(2, Reader::text)?;
        let presence_byte = r.byte()?;
        let debug = if presence_byte == 0 {
            None
        } else {
            Some(DebugInfo {
                presence_byte,
                modified: r.time()?,
                functions: r.list(9, Reader::debug_function)?,
            })
        };
        let user_flags = r.list(3, |r| {
            Ok(UserFlag {
                name: r.id()?,
                bit: r.byte()?,
            })
        })?;
        let objects = r.list(22, Reader::object)?;
        Ok(Self {
            header,
            strings: r.strings,
            debug,
            user_flags,
            objects,
            trailing: bytes[r.cursor.p..].to_vec(),
        })
    }

    pub fn string(&self, id: StringId) -> Result<&str> {
        self.strings
            .get(usize::from(id.0))
            .map(String::as_str)
            .ok_or_else(|| Error(format!("invalid PEX string index {}", id.0)))
    }
}

impl Reader<'_> {
    pub(super) fn at(&self) -> usize {
        self.cursor.p
    }
    pub(super) fn byte(&mut self) -> Result<u8> {
        Ok(self.cursor.u8()?)
    }
    fn word(&mut self) -> Result<u16> {
        Ok(self.cursor.u16()?.swap_bytes())
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(self.cursor.u32()?.swap_bytes())
    }
    fn time(&mut self) -> Result<u64> {
        Ok(self.cursor.u64()?.swap_bytes())
    }
    fn id(&mut self) -> Result<StringId> {
        Ok(StringId(self.word()?))
    }
    fn text(&mut self) -> Result<String> {
        let len = self.word()?;
        Ok(self
            .cursor
            .bytes(usize::from(len))?
            .iter()
            .map(|&b| char::from(b))
            .collect())
    }
    /// Check the minimum on-disk width before iterating. Grow only as entries succeed.
    fn count(&mut self, width: usize) -> Result<usize> {
        let count = usize::from(self.word()?);
        Ok(self.cursor.check_count(count, width)?)
    }
    fn list<T>(&mut self, width: usize, mut read: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let n = self.count(width)?;
        let mut entries = Vec::new();
        for _ in 0..n {
            entries.push(read(self)?);
        }
        Ok(entries)
    }
    fn debug_function(&mut self) -> Result<DebugFunction> {
        Ok(DebugFunction {
            object: self.id()?,
            state: self.id()?,
            name: self.id()?,
            kind: match self.byte()? {
                0 => FunctionKind::Method,
                1 => FunctionKind::Getter,
                2 => FunctionKind::Setter,
                other => FunctionKind::Unknown(other),
            },
            lines: self.list(2, Self::word)?,
        })
    }
    fn object(&mut self) -> Result<Object> {
        let name = self.id()?;
        let start = self.at();
        // Bethesda's Skyrim compiler measures from the start of the size field.
        let size = self.u32()?;
        let obj = Object {
            name,
            size,
            parent: self.id()?,
            doc: self.id()?,
            user_flags: self.u32()?,
            auto_state: self.id()?,
            variables: self.list(9, |r| {
                Ok(Variable {
                    name: r.id()?,
                    ty: r.id()?,
                    user_flags: r.u32()?,
                    default: r.value()?,
                })
            })?,
            properties: self.list(11, Self::property)?,
            states: self.list(4, |r| {
                Ok(State {
                    name: r.id()?,
                    functions: r.list(17, |r| {
                        let name = r.id()?;
                        Ok(NamedFunction {
                            name,
                            body: r.function(name, "")?,
                        })
                    })?,
                })
            })?,
        };
        let consumed = self.at() - start;
        if consumed != size as usize {
            return Err(Error(format!(
                "declared object size {size}, decoded {consumed} bytes at byte {start}"
            )));
        }
        Ok(obj)
    }
    fn property(&mut self) -> Result<Property> {
        let name = self.id()?;
        let ty = self.id()?;
        let doc = self.id()?;
        let user_flags = self.u32()?;
        let flags = self.byte()?;
        let body = if flags & flags::AUTO != 0 {
            PropertyBody::Auto { backing: self.id()? }
        } else {
            PropertyBody::Accessors {
                get: (flags & flags::READABLE != 0)
                    .then(|| self.function(name, ".get"))
                    .transpose()?,
                set: (flags & flags::WRITABLE != 0)
                    .then(|| self.function(name, ".set"))
                    .transpose()?,
            }
        };
        Ok(Property {
            name,
            ty,
            doc,
            user_flags,
            flags,
            body,
        })
    }
    fn declaration(&mut self) -> Result<Declaration> {
        Ok(Declaration {
            name: self.id()?,
            ty: self.id()?,
        })
    }
    fn function(&mut self, name: StringId, suffix: &str) -> Result<Function> {
        let return_type = self.id()?;
        let doc = self.id()?;
        let user_flags = self.u32()?;
        let flags = self.byte()?;
        let params = self.list(4, Self::declaration)?;
        let locals = self.list(4, Self::declaration)?;
        let count = self.count(1)?;
        let mut instructions = Vec::new();
        for i in 0..count {
            instructions.push(Instruction::read(self).map_err(|e| {
                let label = self
                    .strings
                    .get(usize::from(name.0))
                    .cloned()
                    .unwrap_or_else(|| format!("#{}", name.0));
                Error(format!("function {label}{suffix}, instruction {i}: {e}"))
            })?);
        }
        Ok(Function {
            return_type,
            doc,
            user_flags,
            flags,
            params,
            locals,
            instructions,
        })
    }
    pub(super) fn value(&mut self) -> Result<Value> {
        let at = self.at();
        Ok(match self.byte()? {
            0 => Value::None,
            1 => Value::Identifier(self.id()?),
            2 => Value::String(self.id()?),
            3 => Value::Integer(self.u32()? as i32),
            4 => Value::Float(f32::from_bits(self.u32()?)),
            5 => Value::Bool(self.byte()?),
            tag => return Err(Error(format!("unknown value type {tag} at byte {at}"))),
        })
    }
    pub(super) fn integer(&mut self) -> Result<i32> {
        let at = self.at();
        match self.value()? {
            Value::Integer(n) => Ok(n),
            other => Err(Error(format!("expected integer, got {} at byte {at}", other.kind()))),
        }
    }
    pub(super) fn symbol(&mut self) -> Result<StringId> {
        let at = self.at();
        match self.value()? {
            Value::Identifier(id) => Ok(id),
            other => Err(Error(format!("expected identifier, got {} at byte {at}", other.kind()))),
        }
    }
    pub(super) fn arguments(&mut self) -> Result<Arguments> {
        let at = self.at();
        let count = self.integer()?;
        let n = usize::try_from(count).map_err(|_| Error(format!("negative argument count {count} at byte {at}")))?;
        self.cursor.check_count(n, 1)?;
        let mut values = Vec::new();
        for _ in 0..n {
            values.push(self.value()?);
        }
        Ok(Arguments { count, values })
    }
}

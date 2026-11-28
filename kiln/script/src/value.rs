use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    Int(i32),
    Float(f32),
    Bool(bool),
    String(String),
    /// The host owns the identity. The class selects a script view of that identity.
    Object {
        id: u64,
        class: String,
    },
    /// Index into this machine's array heap. Assignment shares the allocation.
    Array(usize),
}

impl Value {
    pub fn default_for(ty: &str) -> Self {
        match ty.to_ascii_lowercase().as_str() {
            "int" => Self::Int(0),
            "float" => Self::Float(0.0),
            "bool" => Self::Bool(false),
            "string" => Self::String(String::new()),
            _ => Self::None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Array {
    pub ty: String,
    pub values: Vec<Value>,
}

impl super::Vm {
    pub(crate) fn truth(&self, v: &Value) -> bool {
        match v {
            Value::None => false,
            Value::Int(v) => *v != 0,
            Value::Float(v) => !float_equal(*v, 0.0),
            Value::Bool(v) => *v,
            Value::String(v) => !v.is_empty(),
            Value::Object { .. } => true,
            Value::Array(id) => self.arrays.get(*id).is_some_and(|a| !a.values.is_empty()),
        }
    }

    pub(crate) fn append_value(&self, out: &mut String, value: &Value) -> super::Result<()> {
        let append = |out: &mut String, text: &str| {
            if text.len() > super::MAX_STRING_BYTES - out.len() {
                return Err(super::Fault::new(
                    super::ErrorKind::StringLimit,
                    "string exceeds Kiln byte limit",
                ));
            }
            out.push_str(text);
            Ok(())
        };
        match value {
            Value::None => append(out, "None"),
            Value::Int(i) => append(out, &i.to_string()),
            Value::Float(f) => append(out, &format!("{f:.6}")),
            Value::Bool(b) => append(out, if *b { "True" } else { "False" }),
            Value::String(s) => append(out, s),
            Value::Object { class, id } => append(out, &format!("[{class} <{id:08X}>]")),
            Value::Array(id) => {
                let Some(array) = self.arrays.get(*id) else {
                    return append(out, "None");
                };
                append(out, "[")?;
                for (i, element) in array.values.iter().enumerate() {
                    if i != 0 {
                        append(out, ", ")?;
                    }
                    if matches!(element, Value::Array(_)) {
                        append(out, "[...]")?;
                    } else {
                        self.append_value(out, element)?;
                    }
                }
                append(out, "]")
            }
        }
    }

    pub(crate) fn cast(
        &mut self,
        lib: &super::Library,
        host: &mut impl super::Host,
        v: Value,
        ty: &str,
    ) -> super::Result<Value> {
        use super::{ErrorKind::BadCast, Fault};
        use Value::*;
        let target = ty.to_ascii_lowercase();
        let invalid = || Fault::new(BadCast, format!("cannot cast {v:?} to {ty}"));
        Ok(match target.as_str() {
            "none" => None,
            "bool" => Bool(self.truth(&v)),
            "string" => {
                let mut text = std::string::String::new();
                self.append_value(&mut text, &v)?;
                String(text)
            }
            "int" => Int(match &v {
                None => 0,
                Int(i) => *i,
                Float(f) => *f as i32,
                Bool(b) => i32::from(*b),
                String(s) => numeric_prefix(s, false).parse().unwrap_or(0),
                _ => return Err(invalid()),
            }),
            "float" => Float(match &v {
                None => 0.0,
                Int(i) => *i as f32,
                Float(f) => *f,
                Bool(b) => i32::from(*b) as f32,
                String(s) => numeric_prefix(s, true).parse().unwrap_or(0.0),
                _ => return Err(invalid()),
            }),
            _ if v == None => None,
            _ if target.ends_with("[]") => match &v {
                Array(id)
                    if self.arrays.get(*id).is_some_and(|a| {
                        a.ty.eq_ignore_ascii_case(&target[..target.len() - 2])
                    }) =>
                {
                    v
                }
                _ => return Err(invalid()),
            },
            _ => match &v {
                // An upcast preserves virtual dispatch even before this host value is bound.
                Object { class, .. } if super::derives(lib, class, ty) => v,
                Object { id, .. }
                    if self.binding(lib, *id, ty).is_some() || host.cast_object(*id, ty) =>
                {
                    Object {
                        id: *id,
                        class: ty.to_owned(),
                    }
                }
                Object { .. } => None,
                _ => return Err(invalid()),
            },
        })
    }
}

fn numeric_prefix(s: &str, float: bool) -> &str {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let sign = |i: usize| usize::from(matches!(bytes.get(i), Some(b'-' | b'+')));
    let digits = |i: usize| i + bytes[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut end = digits(sign(0));
    if float && bytes.get(end) == Some(&b'.') {
        end = digits(end + 1);
    }
    if float && matches!(bytes.get(end), Some(b'e' | b'E')) {
        let start = end + 1 + sign(end + 1);
        let exp = digits(start);
        if exp > start {
            end = exp;
        }
    }
    &s[..end]
}

// Kiln's unverified tolerance applies to comparison and float truthiness (RULES.md).
fn float_equal(l: f32, r: f32) -> bool {
    l == r || (l - r).abs() < f32::EPSILON
}

pub(crate) fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::String(l), Value::String(r)) => l.eq_ignore_ascii_case(r),
        (Value::Object { id: l, .. }, Value::Object { id: r, .. }) => l == r,
        (Value::Float(l), Value::Float(r)) => float_equal(*l, *r),
        _ => left == right,
    }
}

pub(crate) fn order(left: &Value, right: &Value) -> super::Result<Option<Ordering>> {
    match (left, right) {
        (Value::Int(l), Value::Int(r)) => Ok(l.partial_cmp(r)),
        (Value::Float(l), Value::Float(r)) if float_equal(*l, *r) => Ok(Some(Ordering::Equal)),
        (Value::Float(l), Value::Float(r)) => Ok(l.partial_cmp(r)),
        (Value::String(l), Value::String(r)) => {
            Ok(Some(l.to_ascii_lowercase().cmp(&r.to_ascii_lowercase())))
        }
        _ => Err(super::Fault::new(
            super::ErrorKind::TypeMismatch,
            format!("unordered values {left:?}, {right:?}"),
        )),
    }
}

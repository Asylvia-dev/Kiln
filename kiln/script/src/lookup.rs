use crate::{ErrorKind, Fault, Library, Result};
use kiln_formats::pex::{Function, Object, Pex, Property, PropertyBody, StringId};

pub(crate) fn name(p: &Pex, id: StringId) -> Result<&str> {
    p.string(id)
        .map_err(|e| Fault::new(ErrorKind::InvalidBytecode, e.to_string()))
}

pub(crate) fn derives(lib: &Library, class: &str, ancestor: &str) -> bool {
    class.eq_ignore_ascii_case(ancestor)
        || lib.hierarchy(class).any(|(p, o)| {
            p.string(o.parent)
                .is_ok_and(|s| s.eq_ignore_ascii_case(ancestor))
        })
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Body {
    Method(usize, usize),
    Accessor { index: usize, set: bool },
}

/// Only symbolic class identity and file-local indices are kept on a live stack.
#[derive(Clone, Debug)]
pub(crate) struct FunctionRef {
    pub class: String,
    pub body: Body,
}

pub(crate) struct Definition<'a> {
    pub file: &'a Pex,
    pub object: &'a Object,
    pub state: &'a str,
    pub name: &'a str,
    pub function: &'a Function,
}

impl FunctionRef {
    pub fn get<'a>(&self, lib: &'a Library) -> Result<Definition<'a>> {
        let missing = || {
            Fault::new(
                ErrorKind::InvalidBytecode,
                format!("missing function body in {}", self.class),
            )
        };
        let (file, object) = lib.get(&self.class).ok_or_else(missing)?;
        let (state, key, function) = match self.body {
            Body::Method(s, f) => {
                let state = object.states.get(s).ok_or_else(missing)?;
                let method = state.functions.get(f).ok_or_else(missing)?;
                (name(file, state.name)?, method.name, &method.body)
            }
            Body::Accessor { index, set } => {
                let prop = object.properties.get(index).ok_or_else(missing)?;
                let PropertyBody::Accessors { get, set: write } = &prop.body else {
                    return Err(missing());
                };
                (
                    "",
                    prop.name,
                    if set { write } else { get }.as_ref().ok_or_else(missing)?,
                )
            }
        };
        Ok(Definition {
            file,
            object,
            state,
            name: name(file, key)?,
            function,
        })
    }
}

// Named state implementations throughout the inheritance chain precede empty-state fallback.
pub(crate) fn method(
    lib: &Library,
    class: &str,
    active: &str,
    member: &str,
    global: bool,
) -> Option<FunctionRef> {
    for state in std::iter::once(active).chain((!active.is_empty()).then_some("")) {
        for (p, o) in lib.hierarchy(class) {
            let Some((sidx, s)) = o.states.iter().enumerate().find(|(_, s)| {
                p.string(s.name)
                    .is_ok_and(|v| v.eq_ignore_ascii_case(state))
            }) else {
                continue;
            };
            if let Some(i) = s.functions.iter().position(|f| {
                f.body.is_global() == global
                    && p.string(f.name)
                        .is_ok_and(|v| v.eq_ignore_ascii_case(member))
            }) {
                return Some(FunctionRef {
                    class: p.string(o.name).ok()?.into(),
                    body: Body::Method(sidx, i),
                });
            }
        }
    }
    None
}

pub(crate) struct PropertyRef<'a> {
    pub p: &'a Pex,
    pub owner: &'a str,
    pub property: &'a Property,
    pub index: usize,
}

pub(crate) fn property<'a>(lib: &'a Library, class: &str, member: &str) -> Option<PropertyRef<'a>> {
    for (p, o) in lib.hierarchy(class) {
        if let Some((index, property)) = o.properties.iter().enumerate().find(|(_, v)| {
            p.string(v.name)
                .is_ok_and(|n| n.eq_ignore_ascii_case(member))
        }) {
            return Some(PropertyRef {
                p,
                owner: p.string(o.name).ok()?,
                property,
                index,
            });
        }
    }
    None
}

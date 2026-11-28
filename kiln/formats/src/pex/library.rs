use super::{DebugMismatch, Error, Object, Pex};
use crate::bsa::Assets;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
struct Class {
    file: Pex,
    object: usize,
    parent: String,
    bytes: usize,
}

/// Winning scripts keyed by their case-insensitive file stem. Each class keeps
/// its own string table, including when following a declaration into a parent.
#[derive(Default, Debug)]
pub struct Library {
    classes: BTreeMap<String, Class>,
}

impl Library {
    pub fn new() -> Self {
        Self::default()
    }

    /// Load the active profile's script assets. Validate inherited operands
    /// after indexing every winner, independent of the alphabetic load order.
    pub fn load(assets: &Assets) -> Result<Self, Error> {
        let paths: BTreeSet<_> = assets
            .archives
            .list
            .iter()
            .flat_map(|a| a.names())
            .chain(assets.loose_names())
            .filter_map(|p| {
                let class = p.strip_prefix("scripts\\")?.strip_suffix(".pex")?;
                (!class.contains('\\')).then_some((class, p))
            })
            .collect();
        let mut lib = Self::new();
        for (class, path) in paths {
            let bytes = assets
                .read(path)
                .map_err(|e| Error(format!("{path}: {e}")))?
                .ok_or_else(|| Error(format!("missing winning script {path}")))?;
            let pex = Pex::parse(&bytes).map_err(|e| Error(format!("{path}: {e}")))?;
            lib.add(class, pex, bytes.len())?;
        }
        for class in lib.names() {
            lib.validate(class)?;
        }
        Ok(lib)
    }

    /// Install one decoded class using its file stem. Call `validate` once
    /// all its ancestors are installed to check inherited variable references.
    pub fn insert(&mut self, class: &str, pex: Pex) -> Result<(), Error> {
        pex.validate_with(|_, _| true)?;
        self.add(class, pex, 0)
    }

    fn add(&mut self, class: &str, file: Pex, bytes: usize) -> Result<(), Error> {
        let key = class.to_ascii_lowercase();
        if key.is_empty() || self.classes.contains_key(&key) {
            return Err(Error(format!("empty or duplicate class name {class:?}")));
        }
        let mut matching = None;
        for (index, obj) in file.objects.iter().enumerate() {
            if file.string(obj.name)?.eq_ignore_ascii_case(class) && matching.replace(index).is_some() {
                return Err(Error(format!("multiple PEX objects named {class}")));
            }
        }
        let object = matching.ok_or_else(|| Error(format!("no PEX object named {class}")))?;
        let parent = file.string(file.objects[object].parent)?.to_ascii_lowercase();
        let mut next = parent.as_str();
        while !next.is_empty() {
            if next == key {
                return Err(Error(format!("cyclic PEX parent of {class}")));
            }
            let Some(ancestor) = self.classes.get(next) else { break };
            next = &ancestor.parent;
        }
        self.classes.insert(
            key,
            Class {
                file,
                object,
                parent,
                bytes,
            },
        );
        Ok(())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.classes.keys().map(String::as_str)
    }

    pub fn get(&self, name: &str) -> Option<(&Pex, &Object)> {
        self.hierarchy(name).next()
    }

    /// Visit the receiver first, then its loaded ancestors. A missing parent
    /// is a valid end to the available profile. An insertion cannot close a cycle.
    pub fn hierarchy(&self, name: &str) -> impl Iterator<Item = (&Pex, &Object)> {
        let mut next = self.classes.get(&name.to_ascii_lowercase());
        std::iter::from_fn(move || {
            let class = next?;
            next = self.classes.get(&class.parent);
            Some((&class.file, &class.file.objects[class.object]))
        })
    }

    /// Original byte count of an asset-backed class. In-memory fixtures have no encoded size.
    pub fn byte_len(&self, name: &str) -> Option<usize> {
        Some(self.classes.get(&name.to_ascii_lowercase())?.bytes)
    }

    /// Type of a variable or property on the first declaring class.
    pub fn member_type(&self, class: &str, name: &str) -> Option<&str> {
        self.hierarchy(class).find_map(|(p, obj)| {
            obj.variables
                .iter()
                .map(|v| (v.name, v.ty))
                .chain(obj.properties.iter().map(|v| (v.name, v.ty)))
                .find_map(|(id, ty)| {
                    if p.string(id).ok()?.eq_ignore_ascii_case(name) {
                        p.string(ty).ok()
                    } else {
                        None
                    }
                })
        })
    }

    pub fn validate(&self, class: &str) -> Result<Vec<DebugMismatch>, Error> {
        let (p, _) = self
            .get(class)
            .ok_or_else(|| Error(format!("missing PEX class {class}")))?;
        p.validate_with(|o, name| {
            p.string(o.parent)
                .is_ok_and(|parent| self.member_type(parent, name).is_some())
        })
        .map_err(|e| Error(format!("{class}.pex: {e}")))
    }
}

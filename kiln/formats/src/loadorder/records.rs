use super::{Form, Header, LoadOrder};
use crate::esm::{EsmError, Item, Plugin, RecHeader, G_CELL_CHILDREN, G_WORLD_CHILDREN, REC_IGNORED};
use std::collections::HashMap;

/// A contributor's complete record payload, with its enclosing world and cell mapped in that same file.
#[derive(Debug)]
pub struct Version<'a> {
    pub form: Form<'a>,
    pub contributor: usize,
    pub header: RecHeader,
    pub world: Option<u32>,
    pub cell: Option<u32>,
    pub data: Vec<u8>,
}

#[derive(Default, Debug)]
pub struct History<'a> {
    pub versions: Vec<Version<'a>>,
}

impl<'a> History<'a> {
    /// The final non-ignored contribution, including a deletion tombstone.
    pub fn winner(&self) -> Option<&Version<'a>> {
        self.versions.iter().rev().find(|v| v.header.flags & REC_IGNORED == 0)
    }
}

impl LoadOrder {
    /// Survey record headers in precedence order, keeping payloads only for requested global IDs.
    /// Peak file storage is one plugin. No assumption that the origin supplied the first record
    /// (injection), or that every override sits in the same cell.
    pub fn histories(&self, ids: &[u32]) -> Result<HashMap<u32, History<'_>>, EsmError> {
        let mut histories: HashMap<_, _> = ids.iter().map(|&id| (id, History::default())).collect();
        for (i, entry) in self.plugins.iter().enumerate() {
            let path = self.data.join(&entry.header.name);
            let p = Plugin::open(&path).map_err(|e| EsmError(format!("{}: {e}", path.display())))?;
            if Header::parse(&p)? != entry.header {
                return Err(EsmError(format!("{}: header changed since discovery", p.name)));
            }
            let mut world = None;
            let mut cell = None;
            let mut failure = None;
            p.walk(0, p.data.len(), &mut |item| {
                if failure.is_some() {
                    return false;
                }
                let mut visit = || -> Result<(), EsmError> {
                    match *item {
                        Item::Group { label, kind, end, .. } if matches!(kind, G_WORLD_CHILDREN | G_CELL_CHILDREN) => {
                            let raw = u32::from_le_bytes(label);
                            let parent = self
                                .resolve(i, raw)?
                                .ok_or_else(|| EsmError(format!("{}: null group parent", p.name)))?;
                            let scope = Some((parent.global, end));
                            if kind == G_WORLD_CHILDREN {
                                world = scope;
                            } else {
                                cell = scope;
                            }
                        }
                        Item::Record(h) if h.form != 0 => {
                            let form = self.resolve(i, h.form)?.unwrap();
                            if let Some(history) = histories.get_mut(&form.global) {
                                let enclosing = |scope: Option<(u32, usize)>| {
                                    scope.filter(|&(_, end)| h.offset < end).map(|(id, _)| id)
                                };
                                history.versions.push(Version {
                                    form,
                                    contributor: i,
                                    header: h,
                                    world: enclosing(world),
                                    cell: enclosing(cell),
                                    data: p.record_data(&h)?.into_owned(),
                                });
                            }
                        }
                        _ => {}
                    }
                    Ok(())
                };
                failure = visit().err();
                failure.is_none()
            })?;
            if let Some(e) = failure {
                return Err(e);
            }
        }
        Ok(histories)
    }
}

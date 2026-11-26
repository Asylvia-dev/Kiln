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
            self.collect_versions(i, &p, &mut histories)?;
        }
        Ok(histories)
    }

    fn collect_versions<'a>(
        &'a self,
        i: usize,
        p: &Plugin,
        histories: &mut HashMap<u32, History<'a>>,
    ) -> Result<(), EsmError> {
        if Header::parse(p)? != self.plugins[i].header {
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::esm::REC_DELETED;
    use std::path::Path;

    fn record(tag: &[u8; 4], flags: u32, id: u32, payload: &[u8]) -> Vec<u8> {
        let mut header = vec![0; 24];
        header[..4].copy_from_slice(tag);
        header[4..8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        header[8..12].copy_from_slice(&flags.to_le_bytes());
        header[12..16].copy_from_slice(&id.to_le_bytes());
        header.extend_from_slice(payload);
        header
    }

    fn group(parent: u32, kind: i32, children: &[u8]) -> Vec<u8> {
        let mut bytes = record(b"GRUP", parent, kind as u32, children);
        let size = bytes.len() as u32;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn scoped_overrides_keep_ignored_records_and_winning_deletions() {
        let make = |name: &str, has_master: bool, cell: u32, flags| {
            let mut header = b"HEDR\x0C\0".to_vec();
            header.extend(1.71f32.to_le_bytes());
            header.extend([0; 8]);
            if has_master {
                header.extend(b"MAST\x0B\0Skyrim.esm\0");
            }
            let mut data = record(b"TES4", 0, 0, &header);
            let refs = [record(b"REFR", flags, 0xaaa, &[]), record(b"REFR", flags, 0xbbb, &[])].concat();
            data.extend(group(0x3c, G_WORLD_CHILDREN, &group(cell, G_CELL_CHILDREN, &refs)));
            data.extend(record(b"GLOB", 0, 0xccc, &[]));
            Plugin {
                name: name.into(),
                data,
            }
        };
        let files = [
            make("Skyrim.esm", false, 0x900, 0),
            make("Delete.esp", true, 0x0100_0901, REC_DELETED),
            make("Ignored.esp", true, 0x902, REC_IGNORED),
        ];
        let order = LoadOrder::assemble(
            Path::new(""),
            files.iter().map(|p| (Header::parse(p).unwrap(), false)).collect(),
        )
        .unwrap();
        let mut set = HashMap::from([(0xaaa, History::default()), (0xccc, History::default())]);
        for (i, file) in files.iter().enumerate() {
            order.collect_versions(i, file, &mut set).unwrap();
        }
        let h = &set[&0xaaa];
        assert_eq!(h.versions.len(), 3);
        let v = h.winner().unwrap();
        assert_eq!(
            (v.contributor, v.form.plugin, v.header.flags),
            (1, "Skyrim.esm", REC_DELETED)
        );
        assert_eq!((v.world, v.cell), (Some(0x3c), Some(0x0100_0901)));
        assert!(set[&0xccc]
            .versions
            .iter()
            .all(|v| v.world.is_none() && v.cell.is_none()));
    }
}

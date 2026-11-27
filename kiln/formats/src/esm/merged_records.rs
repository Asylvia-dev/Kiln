use super::{
    decode_record, subrecords, EsmError, Index, Item, Plugin, RecHeader, G_CELL_CHILDREN, G_EXT_BLOCK, G_EXT_SUBBLOCK,
    G_TOP, G_WORLD_CHILDREN, REC_COMPRESSED, REC_DELETED, REC_IGNORED,
};
use crate::loadorder::{Form, Header, LoadOrder};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// Bounds a single record allocation, independently of how many records a plugin contains.
const MAX_RECORD: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct MergedRecord {
    /// Position in LoadOrder::plugins(). All payload links are relative to this contributor.
    pub contributor: usize,
    /// Unmodified on-disk header, including its file-relative FormID and byte offset.
    pub header: RecHeader,
    pub world: Option<u32>,
    pub cell: Option<u32>,
    pub top: [u8; 4],
    pub exterior_block: bool,
    /// More than one non-ignored plugin contributed this form, including tombstones.
    pub overridden: bool,
}

#[derive(Default, Clone, Copy)]
struct Scope {
    top: [u8; 4],
    world: Option<u32>,
    cell: Option<u32>,
    exterior_block: bool,
}

fn payload<'a>(file: &'a Plugin, h: &RecHeader) -> Result<Cow<'a, [u8]>, EsmError> {
    let start = h.offset.checked_add(24).ok_or_else(|| EsmError("record offset overflow".into()))?;
    let raw = file.data.get(start..).and_then(|tail| tail.get(..h.size as usize))
        .ok_or_else(|| EsmError("record outside file".into()))?;
    if raw.len() > MAX_RECORD
        || (h.flags & REC_COMPRESSED != 0 && super::u32_of(raw).is_some_and(|size| size as usize > MAX_RECORD))
    {
        return Err(EsmError("record exceeds 256 MiB".into()));
    }
    decode_record(h.flags, raw, "record")
}

pub(super) fn checked_subrecords(data: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, EsmError> {
    let fields = subrecords(data);
    if !data.is_empty() && fields.last().map(|(_, b)| b.as_ptr_range().end) != Some(data.as_ptr_range().end) {
        return Err(EsmError("truncated subrecord stream".into()));
    }
    Ok(fields)
}

/// A read-only snapshot of the active order. Record and child keys are session-global IDs.
/// The winning header addresses immutable plugin bytes, also shared by streaming workers.
///
/// ```compile_fail,E0616
/// use kiln_formats::esm::{Index, MergedIndex};
/// fn single_file_index<'a>(merged: &'a MergedIndex) -> &'a Index {
///     &merged.index
/// }
/// ```
pub struct MergedIndex {
    pub(super) order: LoadOrder,
    files: Vec<Arc<Plugin>>,
    winners: HashMap<u32, MergedRecord>,
    children: HashMap<u32, Vec<u32>>,
    world_cells: HashMap<u32, Vec<u32>>,
    pub persistent_cells: HashMap<u32, u32>,
    // File-relative offsets in this index are meaningful only inside contributor-aware queries.
    pub(super) index: Index,
    pub issues: Vec<String>,
}

impl MergedIndex {
    pub fn build(order: &LoadOrder) -> Result<Self, EsmError> {
        let mut merged = Self {
            order: order.clone(),
            files: Vec::new(),
            winners: HashMap::new(),
            children: HashMap::new(),
            world_cells: HashMap::new(),
            persistent_cells: HashMap::new(),
            index: Index::default(),
            issues: Vec::new(),
        };
        let mut files = Vec::with_capacity(order.plugins().len());
        for (i, entry) in order.plugins().iter().enumerate() {
            let name = &entry.header.name;
            let plugin = Plugin::open(&order.data_dir().join(name)).map_err(|e| EsmError(format!("{name}: {e}")))?;
            if Header::parse(&plugin)? != entry.header {
                return Err(EsmError(format!("{name}: header changed since discovery")));
            }
            merged.survey(i, &plugin);
            files.push(Arc::new(plugin));
        }

        // Apply winners in file order. This also makes EDID conflicts and child enumeration
        // deterministic, without depending on HashMap iteration order.
        let mut pending = vec![Vec::new(); order.plugins().len()];
        for (&id, rec) in &merged.winners {
            if rec.header.flags & REC_DELETED == 0 {
                pending[rec.contributor].push((rec.header.offset, id));
            }
        }
        for (i, mut records) in pending.into_iter().enumerate() {
            if records.is_empty() {
                continue;
            }
            records.sort_unstable();
            let name = &order.plugins()[i].header.name;
            let plugin = &files[i];
            for (_, id) in records {
                let rec = merged.winners[&id];
                match merged.apply(id, rec, plugin) {
                    Ok(()) => {
                        if let Some(cell) = rec.cell {
                            merged.children.entry(cell).or_default().push(id);
                        }
                        if let (b"CELL", Some(world)) = (&rec.header.tag, rec.world) {
                            merged.world_cells.entry(world).or_default().push(id);
                        }
                    }
                    Err(e) => merged.issues.push(format!(
                        "{name} {} {id:08X} at {}: {e}",
                        crate::bin::latin1(&rec.header.tag),
                        rec.header.offset
                    )),
                }
            }
        }
        merged.files = files;
        Ok(merged)
    }

    fn apply(&mut self, id: u32, rec: MergedRecord, p: &Plugin) -> Result<(), EsmError> {
        let data = payload(p, &rec.header)?;
        let fields = checked_subrecords(&data)?;
        self.index_winner(id, rec, &fields)
    }

    fn survey(&mut self, i: usize, p: &Plugin) {
        // The parent boundary is the first safe recovery point when a child size is broken.
        let mut stack = vec![(p.data.len(), Scope::default())];
        let mut offset = 0;
        while let Some(&(end, scope)) = stack.last() {
            if offset == end {
                stack.pop();
                continue;
            }
            let item = if end - offset < 24 {
                Err(EsmError("short item header".into()))
            } else {
                p.item_at(offset).and_then(|item| match item {
                    Item::Group { end: group_end, .. } if group_end <= end => Ok(item),
                    Item::Record(h) if h.end() <= end => Ok(item),
                    _ => Err(EsmError("item extends past enclosing group".into())),
                })
            };
            let result = match item {
                Ok(Item::Group {
                    label,
                    kind,
                    start,
                    end: group_end,
                }) => {
                    self.index.groups += 1;
                    let mut child = scope;
                    let parent = || {
                        self.order
                            .resolve(i, u32::from_le_bytes(label))?
                            .map(|f| f.global)
                            .ok_or_else(|| EsmError("null group parent".into()))
                    };
                    let result = match kind {
                        G_TOP => {
                            child.top = label;
                            Ok(())
                        }
                        G_WORLD_CHILDREN => parent().map(|id| child.world = Some(id)),
                        G_CELL_CHILDREN => parent().map(|id| child.cell = Some(id)),
                        G_EXT_BLOCK | G_EXT_SUBBLOCK => {
                            child.exterior_block = true;
                            Ok(())
                        }
                        _ => Ok(()),
                    };
                    if result.is_ok() {
                        stack.push((group_end, child));
                        offset = start;
                        continue;
                    }
                    (result, group_end)
                }
                Ok(Item::Record(h)) => {
                    self.index.records += 1;
                    if h.form != 0 && h.flags & REC_IGNORED == 0 {
                        let record = self.order.resolve(i, h.form).map(|form| {
                            let id = form.unwrap().global;
                            let overridden = self
                                .winners
                                .get(&id)
                                .is_some_and(|r| r.contributor != i || r.overridden);
                            self.winners.insert(
                                id,
                                MergedRecord {
                                    contributor: i,
                                    header: h,
                                    world: scope.world,
                                    cell: scope.cell,
                                    exterior_block: scope.exterior_block,
                                    top: scope.top,
                                    overridden,
                                },
                            );
                        });
                        (record, h.end())
                    } else {
                        (Ok(()), h.end())
                    }
                }
                Err(e) => (Err(e), end),
            };
            if let Err(e) = result.0 {
                self.issues.push(format!("{} at {offset}: {e}", p.name));
            }
            offset = result.1;
        }
    }

    pub fn order(&self) -> &LoadOrder {
        &self.order
    }

    /// Share an active plugin's retained bytes with a single-file reader, by filename.
    pub fn plugin(&self, name: &str) -> Option<Arc<Plugin>> {
        let key = name.to_lowercase();
        self.files.iter().find(|file| file.name.to_lowercase() == key).cloned()
    }

    /// Includes deletion tombstones and the provenance of winners whose payload failed to decode.
    pub fn get(&self, global: u32) -> Option<&MergedRecord> {
        self.winners.get(&global)
    }

    pub fn records(&self) -> impl Iterator<Item = (u32, &MergedRecord)> {
        self.winners.iter().map(|(&id, rec)| (id, rec))
    }

    /// Resolve a payload link using the record's contributing plugin. Zero is a null link.
    pub fn resolve(&self, rec: &MergedRecord, raw: u32) -> Result<Option<Form<'_>>, EsmError> {
        self.order.resolve(rec.contributor, raw)
    }

    pub(crate) fn link(&self, rec: &MergedRecord, raw: u32) -> Result<u32, EsmError> {
        Ok(self.resolve(rec, raw)?.map_or(0, |f| f.global))
    }

    pub fn data(&self, rec: &MergedRecord) -> Result<Cow<'_, [u8]>, EsmError> {
        let h = &rec.header;
        let file = self
            .files
            .get(rec.contributor)
            .ok_or_else(|| EsmError("unknown contributor".into()))?;
        payload(file, h)
    }

    /// Live records directly associated with this CELL, including placed actors, LAND and NAVM.
    pub fn children(&self, cell: u32) -> &[u32] {
        self.children.get(&cell).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn world_cells(&self, world: u32) -> &[u32] {
        self.world_cells.get(&world).map(Vec::as_slice).unwrap_or_default()
    }
}

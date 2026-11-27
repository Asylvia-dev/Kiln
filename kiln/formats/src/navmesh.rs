//! Skyrim's navigation meshes: the NVNM data of NAVM records, read exactly.
//!
//! Layout (version 12), settled against every NAVM in the installed Skyrim.esm: each one is
//! consumed to its last byte with every index in range, and every edge flagged as leaving the mesh
//! names an entry of the link list. Internal neighbours share the edge they are named on, all but
//! 87 of 6,178,857 (in 30 meshes): those are listed in [`Navmesh::broken`].
//!
//! ```text
//! u32 version (12), u32 magic (0xA5E9A03C), u32 parent world (0 for an interior)
//! world: i16 grid y, i16 grid x       interior: u32 parent cell
//! u32 n, n × f32[3]                   vertices, game units in the world's frame (z up)
//! u32 n, n × { i16 v[3], i16 edge[3], u16 flags, u16 cover }
//!     edge[k] runs v[k] → v[k+1]. Flag bit k set: the edge leaves this mesh and edge[k] indexes
//!     the link list; clear: edge[k] is the neighbouring triangle, or -1 for none.
//! u32 n, n × { u32 kind, u32 navmesh, i16 triangle }    links (kind 0 meets the other edge)
//! u32 n, n × { i16 triangle, u32 crc, u32 door }        door triangles
//! u32 n, n × i16                                        cover triangles, sorted
//! u32 divisor, f32 max x distance, f32 max y distance, f32[3] min, f32[3] max
//! divisor² × { u32 n, n × i16 }                         triangles in each grid square
//! ```

use crate::bin::Cur;
use crate::esm::{subrecords, EsmError, Item, MergedIndex, MergedRecord, Plugin, REC_DELETED, REC_IGNORED};

pub const VERSION: u32 = 12;
pub const MAGIC: u32 = 0xA5E9_A03C;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Parent {
    /// An exterior mesh: its worldspace and the cell it belongs to.
    Grid { world: u32, x: i16, y: i16 },
    /// An interior mesh: its cell.
    Cell(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tri {
    pub v: [u16; 3],
    pub edge: [i16; 3],
    pub flags: u16,
    pub cover: u16,
}

impl Tri {
    /// Edge `k` (v[k] → v[k+1]) leaves this mesh: `edge[k]` indexes the link list.
    pub fn external(&self, k: usize) -> bool {
        self.flags & (1 << k) != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    /// 0 for an edge that meets the other mesh's edge; 1 and 2 come in pairs well apart (jumps).
    pub kind: u32,
    pub mesh: u32,
    pub tri: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Door {
    pub tri: u16,
    pub crc: u32,
    pub door: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Navmesh {
    pub form: u32,
    pub parent: Parent,
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<Tri>,
    pub links: Vec<Link>,
    pub doors: Vec<Door>,
    pub cover: Vec<u16>,
    pub divisor: u32,
    pub bounds: ([f32; 3], [f32; 3]),
    pub cells: Vec<Vec<u16>>,
    /// Triangle edges whose named neighbour does not share them (bad data in the file): treat
    /// them as having no neighbour.
    pub broken: Vec<(u16, u8)>,
}

fn count(c: &mut Cur, size: usize, what: &str) -> Result<usize, String> {
    let n = c.u32().map_err(|e| format!("{what} count: {e}"))? as usize;
    if n.saturating_mul(size) > c.left() {
        return Err(format!("{n} {what} of {size} bytes need more than the {} left", c.left()));
    }
    Ok(n)
}

fn index(i: i16, n: usize, what: &str) -> Result<u16, String> {
    if i < 0 || i as usize >= n {
        return Err(format!("{what} {i} out of range (0..{n})"));
    }
    Ok(i as u16)
}

impl Navmesh {
    /// One NVNM, read exactly: every byte consumed and every index in range. Internal neighbours
    /// that do not share their edge are listed in `broken`.
    pub fn read(form: u32, b: &[u8]) -> Result<Navmesh, String> {
        let e = |x: crate::bin::Eof| x.to_string();
        let mut c = Cur::new(b);
        let version = c.u32().map_err(e)?;
        let magic = c.u32().map_err(e)?;
        if version != VERSION || magic != MAGIC {
            return Err(format!("version {version}, magic {magic:08x} (expected {VERSION}, {MAGIC:08x})"));
        }
        let world = c.u32().map_err(e)?;
        let parent = if world != 0 {
            let y = c.i16().map_err(e)?;
            let x = c.i16().map_err(e)?;
            Parent::Grid { world, x, y }
        } else {
            Parent::Cell(c.u32().map_err(e)?)
        };
        let nv = count(&mut c, 12, "vertices")?;
        let mut verts = Vec::with_capacity(nv);
        for _ in 0..nv {
            verts.push(c.vec3().map_err(e)?);
        }
        let nt = count(&mut c, 16, "triangles")?;
        let mut raw = Vec::with_capacity(nt);
        for _ in 0..nt {
            let mut v = [0i16; 3];
            let mut edge = [0i16; 3];
            for x in &mut v { *x = c.i16().map_err(e)?; }
            for x in &mut edge { *x = c.i16().map_err(e)?; }
            raw.push((v, edge, c.u16().map_err(e)?, c.u16().map_err(e)?));
        }
        let nl = count(&mut c, 10, "links")?;
        let mut links = Vec::with_capacity(nl);
        for _ in 0..nl {
            let kind = c.u32().map_err(e)?;
            let mesh = c.u32().map_err(e)?;
            let tri = c.i16().map_err(e)?;
            if tri < 0 {
                return Err(format!("link to {mesh:08x} names triangle {tri}"));
            }
            links.push(Link { kind, mesh, tri: tri as u16 });
        }
        let nd = count(&mut c, 10, "door triangles")?;
        let mut doors = Vec::with_capacity(nd);
        for _ in 0..nd {
            let tri = index(c.i16().map_err(e)?, nt, "door triangle")?;
            doors.push(Door { tri, crc: c.u32().map_err(e)?, door: c.u32().map_err(e)? });
        }
        let nc = count(&mut c, 2, "cover triangles")?;
        let mut cover = Vec::with_capacity(nc);
        for _ in 0..nc {
            cover.push(index(c.i16().map_err(e)?, nt, "cover triangle")?);
        }
        if cover.windows(2).any(|w| w[0] > w[1]) {
            return Err("cover triangles out of order".into());
        }
        let divisor = c.u32().map_err(e)?;
        if divisor > 1024 {
            return Err(format!("grid divisor {divisor}"));
        }
        c.skip(8).map_err(e)?;
        let bounds = (c.vec3().map_err(e)?, c.vec3().map_err(e)?);
        let squares = c.check_count((divisor * divisor) as usize, 4).map_err(e)?;
        let mut cells = Vec::with_capacity(squares);
        for _ in 0..squares {
            let n = count(&mut c, 2, "grid triangles")?;
            let mut cell = Vec::with_capacity(n);
            for _ in 0..n {
                cell.push(index(c.i16().map_err(e)?, nt, "grid triangle")?);
            }
            cells.push(cell);
        }
        if c.left() != 0 {
            return Err(format!("{} bytes left over", c.left()));
        }
        let mut tris = Vec::with_capacity(nt);
        for &(v, edge, flags, cov) in &raw {
            let v = [index(v[0], nv, "vertex")?, index(v[1], nv, "vertex")?, index(v[2], nv, "vertex")?];
            tris.push(Tri { v, edge, flags, cover: cov });
        }
        let mut broken = Vec::new();
        for (i, t) in tris.iter().enumerate() {
            for k in 0..3 {
                let n = t.edge[k];
                if t.external(k) {
                    index(n, links.len(), "link")?;
                } else if n >= 0 {
                    let o = &tris[index(n, nt, "neighbour")? as usize];
                    let (a, b) = (t.v[k], t.v[(k + 1) % 3]);
                    if !o.v.contains(&a) || !o.v.contains(&b) {
                        broken.push((i as u16, k as u8));
                    }
                } else if n != -1 {
                    return Err(format!("triangle {i} edge {k} holds {n}"));
                }
            }
        }
        Ok(Navmesh { form, parent, verts, tris, links, doors, cover, divisor, bounds, cells, broken })
    }

    fn from_record(form: u32, data: &[u8]) -> Result<Self, String> {
        let subs = subrecords(data);
        let nvnm = subs.iter().find(|(t, _)| t == b"NVNM").map(|(_, b)| *b).ok_or("no NVNM")?;
        Self::read(form, nvnm)
    }

    fn merged_record(index: &MergedIndex, id: u32, rec: &MergedRecord) -> Result<Self, EsmError> {
        let mut mesh = Self::from_record(id, &index.data(rec)?).map_err(|e| EsmError(format!("NAVM {id:08x}: {e}")))?;
        let parent = match &mut mesh.parent {
            Parent::Grid { world, .. } => world,
            Parent::Cell(cell) => cell,
        };
        *parent = index.link(rec, *parent)?;
        for link in &mut mesh.links { link.mesh = index.link(rec, link.mesh)?; }
        for door in &mut mesh.doors { door.door = index.link(rec, door.door)?; }
        Ok(mesh)
    }

    /// Live winners within a range of global FormIDs. Use `..` for the whole active order.
    pub fn in_merged_range(index: &MergedIndex, range: impl std::ops::RangeBounds<u32>) -> Result<Vec<Self>, EsmError> {
        let mut records: Vec<_> = index.records().filter(|(id, r)| &r.header.tag == b"NAVM"
            && r.header.flags & REC_DELETED == 0 && range.contains(id)).collect();
        records.sort_unstable_by_key(|(_, r)| (r.contributor, r.header.offset));
        records.into_iter().map(|(id, rec)| Self::merged_record(index, id, rec)).collect()
    }

    /// NAVMs in the winning cell-children group, including additions from later plugins.
    pub fn in_merged_cell(index: &MergedIndex, cell: u32) -> Result<Vec<Self>, EsmError> {
        index.children(cell).iter().filter_map(|&id| {
            let rec = index.get(id)?;
            (&rec.header.tag == b"NAVM").then(|| Self::merged_record(index, id, rec))
        }).collect()
    }

    /// The live NAVM records between `start` and `end` (a cell's children group, or the whole
    /// file), each read exactly.
    pub fn in_range(p: &Plugin, start: usize, end: usize) -> Result<Vec<Navmesh>, EsmError> {
        let mut out = Vec::new();
        let mut fail = None;
        p.walk(start, end, &mut |it| {
            if fail.is_some() { return false; }
            if let Item::Record(h) = it {
                if &h.tag == b"NAVM" && h.flags & (REC_DELETED | REC_IGNORED) == 0 {
                    let read = p.record_data(h).map_err(|e| e.to_string()).and_then(|d| Self::from_record(h.form, &d));
                    match read {
                        Ok(m) => out.push(m),
                        Err(e) => fail = Some(EsmError(format!("NAVM {:08x}: {e}", h.form))),
                    }
                }
            }
            true
        })?;
        match fail {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }

    /// The NAVMs of a cell-children group, as [`crate::esm::CellLoc::children`] gives it.
    pub fn in_cell(p: &Plugin, group: (usize, usize)) -> Result<Vec<Navmesh>, EsmError> {
        Navmesh::in_range(p, group.0 + 24, group.1)
    }
}
